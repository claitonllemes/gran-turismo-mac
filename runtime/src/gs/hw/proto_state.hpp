#pragma once

// State shared by the gs-replay --metal prototype's proto*.mm files, and nothing else may include it (#293): the recorded frames
// (Pages, Target, Batch, Pass, Frame), what a batch draws with (DrawKind, Plan, Cached), schedules (Group), encoding (Textures,
// Stats), and the functions and globals one of those files defines for the others. The entry points are in proto.hpp.

#include "proto.hpp"

#import <Metal/Metal.h>
#include <simd/simd.h>

#include <algorithm>
#include <array>
#include <chrono>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <functional>
#include <map>
#include <mutex>
#include <queue>
#include <string>
#include <unordered_map>
#include <vector>

namespace ps2::gs {
void swizzle_tables(std::vector<std::uint32_t> &out);
}

namespace ps2::gs::hwproto::detail {

struct Pages {
    std::uint64_t w[8] = {};
    void set(std::uint32_t p) { w[(p >> 6) & 7] |= 1ull << (p & 63); }
    Pages &operator|=(const Pages &o) {
        for (int i = 0; i < 8; ++i) w[i] |= o.w[i];
        return *this;
    }
    bool meets(const Pages &o) const {
        for (int i = 0; i < 8; ++i)
            if (w[i] & o.w[i]) return true;
        return false;
    }
    template <typename F>
    void each(F f) const {
        for (int i = 0; i < 8; ++i)
            for (std::uint64_t x = w[i]; x; x &= x - 1) f(static_cast<std::uint32_t>(i * 64 + __builtin_ctzll(x)));
    }
};

enum Writer : std::uint8_t { kNone, kUpload, kColor, kDepth };

struct PageInfo {
    Writer writer = kNone;
    int target = -1;
    std::uint64_t stamp = 0, hash = 0, hashed = ~0ull;
};

enum Kind : std::uint32_t { kColor32, kColor16, kZ };

struct Target {
    std::uint32_t page, bw;
    Kind kind;
    int rows = 0, cols = 0;  // extent drawn
};

struct Vtx {
    float x, y, z, q, s, t, fog;
    std::uint32_t rgba;
};

enum Src : int { kSrcNone = 0, kSrcDecoded = 1, kSrcTarget = 2, kSrcView = 3, kSrcIndexed = 4 };

struct Batch {
    std::uint32_t first = 0, count = 0;
    int topo = 0;  // 0 triangles, 1 lines, 2 points
    std::uint64_t prim = 0;
    Context c{};
    std::uint64_t texa = 0, colclamp = 0, pabe = 0, fogcol = 0;
    int color = -1, z = -1;
    bool color_write = true, z_write = false;
    int src = kSrcNone, tex = -1, src_target = -1, clut_target = -1, clut_kind = -1;
    std::uint32_t clut_offset = 0, view = 0;
    int ox = 0, oy = 0;
    Pages r, w;
    int x0 = 0, y0 = 0, x1 = -1, y1 = -1;
    int pass = -1;
    // A strip of the colour LUT loop: the pixels of its box in the CPU renderer's memory right after the batch (the answer the Metal chain is checked against).
    std::vector<std::uint32_t> post;
};

struct Pass {
    int color = -1, z = -1;
    std::vector<int> batches;
    Pages r, w, wz;  // wz: the Z pages it writes (Z buffers are not renamed)
    int x0 = 1 << 30, y0 = 1 << 30, x1 = -1, y1 = -1;
};

struct Frame {
    std::uint64_t number = 0;
    std::vector<Vtx> v;
    std::vector<Batch> b;
    std::vector<Pass> p;
    std::vector<std::uint32_t> clut;
    // GS memory as the CPU renderer had it when the colour LUT loop started (empty when the frame has none), and the scene target the loop works on.
    std::vector<std::uint8_t> pre_lut;
    int lut_scene = -1;
};

struct Decoded {
    std::uint32_t w = 0, h = 0;
    std::vector<std::uint32_t> rgba;
};

struct DrawU {
    simd_float2 scale, target, tex_size, src_size;
    simd_float4 region;
    simd_int2 src_offset;
    std::uint32_t wrap, aref;
    float fix;
    std::uint32_t fogcol, fbmask, ta0, ta1, aem, tbp, tbw, sbp, sbw;
    float src_scale;
    std::uint32_t clut_offset, csa, cpsm16, psm24, pad;
    simd_float2 origin;
    simd_uint2 src_origin, clut_origin;
};
static_assert(sizeof(DrawU) == 160);

// What a batch draws with: the pipeline (function constants and fixed-function state) and the
// depth state. One batch can need two draws (alpha tests whose failing pixels still write part).
struct DrawKind {
    int src = 0, tfx = 0, atst = 1, blend = -1, view = 0, clut = 0;
    bool tcc = false, fge = false, ainv = false, date = false, datm = false, wrap = false, bilinear = false, fba = false, mask = false;
    bool fetch = false, blending = false;
    int op = 0, sf = 1, df = 0;  // fixed-function blend: operation, factors as kFactors indices
    std::uint32_t write = 0xF;
    bool depth = false;
    int zfunc = 7;  // index into MTLCompareFunction
    bool zwrite = false;

    std::string key() const {
        char s[160];
        std::snprintf(s, sizeof s, "%d.%d.%d.%d.%d.%d|%d%d%d%d%d%d%d%d%d%d%d%d|%d.%d.%d.%u.%d", src, tfx, atst, blend, view, clut, tcc, fge, ainv, date, datm, wrap, bilinear, fba,
                      mask, fetch, blending, depth, op, sf, df, write, 0);
        return s;
    }
};

// The draws of a batch: one, or two for an alpha test whose failing pixels still write part.
struct Plan {
    DrawKind k[2];
    int n = 1;
};

// Plans and pipelines per batch, worked out once so that encoding a frame costs little CPU.
struct Cached {
    Plan pl;
    id<MTLRenderPipelineState> pso[2];
};

struct Group {
    int color = -1, z = -1;
    bool atlas = false;  // each pass writes its own slot of one texture (a small target redrawn whole)
    std::vector<int> passes;  // in capture order
    Pages r, w;
    int x0 = 1 << 30, y0 = 1 << 30, x1 = -1, y1 = -1;
};

struct Textures {
    double scale = 1;
    std::map<std::pair<int, int>, id<MTLTexture>> pool;  // (target, version)
    std::map<int, id<MTLTexture>> copies;                // what a pass reads of its own target
    std::map<std::pair<int, int>, id<MTLTexture>> atlases;  // (target, slots)
    std::map<int, id<MTLTexture>> last;                       // each target as the last encoded frame left it
    std::map<int, simd_uint2> last_at;
};

struct Stats {
    int groups = 0, draws = 0, renames = 0, copies = 0, skipped = 0;
};

// ---- proto_record.mm ----
std::uint32_t bits(std::uint32_t psm);
Pages pages(std::uint32_t bp, std::uint32_t bw, std::uint32_t psm, int x0, int y0, int x1, int y1);
bool drawn(const PageInfo &p);
extern std::vector<Target> g_targets;
extern std::vector<std::uint32_t> g_inverse32;
extern std::vector<Frame> g_frames;
extern std::vector<Decoded> g_decoded;
extern std::uint64_t g_decode_ms_us;
extern double g_record_us, g_check_us;

// ---- proto_shader.mm ----
extern const char *kShader;

// ---- proto_pipelines.mm ----
extern id<MTLDevice> g_device;
extern id<MTLCommandQueue> g_queue;
extern id<MTLLibrary> g_library;
extern id<MTLBuffer> g_tables;
extern id<MTLTexture> g_dummy;
extern id<MTLSamplerState> g_samplers[8];
extern std::map<std::string, id<MTLRenderPipelineState>> g_pipelines;
extern std::vector<id<MTLTexture>> g_decoded_tex;
extern double g_compile_ms;
extern id<MTLRenderPipelineState> g_fill;
id<MTLDepthStencilState> depth_state(int func, bool write);
Plan plan(const Batch &b, bool depth);
const Cached &plan_of(const Batch &b, bool depth);

// ---- proto_schedule.mm ----
std::vector<Group> direct(const Frame &f);
std::vector<Group> reordered(const Frame &f, bool &cycle, bool atlas);

// ---- proto_encode.mm ----
std::uint32_t rows_of(const Target &t);
std::uint32_t cols_of(const Target &t);
id<MTLTexture> texture_of(Textures &tx, int target, int version);
Stats encode(id<MTLCommandBuffer> cb, const Frame &f, const std::vector<Group> &order, Textures &tx, bool rename, bool skip_view, bool lut_only = false);
void setup();

}  // namespace ps2::gs::hwproto::detail
