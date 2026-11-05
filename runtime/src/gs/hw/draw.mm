#include "draw.hpp"

#include "metal.hpp"

#import <Foundation/Foundation.h>
#import <Metal/Metal.h>

#include <algorithm>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <map>
#include <unordered_map>
#include <vector>

namespace ps2::gs::hwdraw {

bool g_on = false;

namespace {

// One MSL source. The discrete GS state is function constants (a specialised pipeline per key), the
// values (offset, scale, reference alpha, masks) are in the `Draw` uniforms.
NSString *const kSource = @R"MSL(
#include <metal_stdlib>
using namespace metal;

constant uint kPrim     [[function_constant(0)]];   // 0 point, 1 line, 2 triangle, 3 sprite
constant uint kFpsm     [[function_constant(1)]];   // 0 CT32, 1 CT24, 2 CT16
constant bool kIip      [[function_constant(2)]];
constant bool kFge      [[function_constant(3)]];
constant bool kAbe      [[function_constant(4)]];
constant bool kPabe     [[function_constant(5)]];
constant bool kColclamp [[function_constant(6)]];
constant bool kAte      [[function_constant(7)]];
constant uint kAtst     [[function_constant(8)]];
constant bool kFailDraw [[function_constant(9)]];   // the second draw of an alpha test that still writes on fail
constant bool kDate     [[function_constant(10)]];
constant bool kDatm     [[function_constant(11)]];
constant bool kFba      [[function_constant(12)]];
constant uint kAbcd     [[function_constant(13)]];
constant bool kZ32      [[function_constant(14)]];  // exact slow path: integer Z texture, raster order group
constant uint kZtst     [[function_constant(15)]];  // Z32 path only (the others test in the depth state)
constant bool kZwrite   [[function_constant(16)]];  // Z32 path only
constant bool kRgbOnly  [[function_constant(17)]];  // alpha is not written (AFAIL RGB_ONLY)

struct GsVertex { uint x, y, z, rgba, f; float q, s, t; uint u, v; };

struct Draw {
    float sx, sy, tw, th;
    int ofx, ofy;
    float zmul;
    uint fogcol, aref, fix, fbmsk, scanmsk, zmax, pad0, pad1, pad2;
};

struct VOut {
    float4 position [[position]];
    float4 color [[center_no_perspective]];
    float4 fcolor [[flat]];
    float fog [[center_no_perspective]];
    float zraw [[center_no_perspective]];
};

inline float2 gs_xy(GsVertex v, constant Draw &d) {
    return float2(float(v.x) - float(d.ofx), float(v.y) - float(d.ofy)) / 16.0;
}

inline float4 unpack_rgba(uint c) { return float4(float(c & 255u), float((c >> 8) & 255u), float((c >> 16) & 255u), float(c >> 24)); }

vertex VOut vs(uint vid [[vertex_id]], const device GsVertex *verts [[buffer(0)]], constant Draw &d [[buffer(1)]]) {
    float2 g;
    GsVertex src, last;
    if (kPrim == 2) {
        src = verts[vid];
        last = verts[(vid / 3) * 3 + 2];
        g = gs_xy(src, d);
    } else if (kPrim == 3) {
        // Sprite: the rectangle between the two vertices, colour, Z and fog of the second.
        const uint p = vid / 6, c = vid % 6;
        const GsVertex a = verts[2 * p], b = verts[2 * p + 1];
        const uint k = (c == 0) ? 0 : (c == 1 || c == 4) ? 1 : (c == 2 || c == 3) ? 2 : 3;
        const float2 pa = gs_xy(a, d), pb = gs_xy(b, d);
        g = float2((k & 1) ? max(pa.x, pb.x) : min(pa.x, pb.x), (k & 2) ? max(pa.y, pb.y) : min(pa.y, pb.y));
        src = b;
        last = b;
    } else if (kPrim == 1) {
        // Line: the samples of the CPU renderer's DDA, a pixel wide, as a quad along the major axis.
        const uint p = vid / 6, c = vid % 6;
        const GsVertex a = verts[2 * p], b = verts[2 * p + 1];
        const float2 pa = gs_xy(a, d), pb = gs_xy(b, d);
        const float2 dd = pb - pa;
        const bool xmajor = abs(dd.x) >= abs(dd.y);
        const float major = xmajor ? dd.x : dd.y, minor = xmajor ? dd.y : dd.x;
        const float u = major < 0.0 ? -1.0 : 1.0;
        const float steps = max(floor(max(abs(dd.x), abs(dd.y))), 1.0);
        const float slope = major != 0.0 ? minor / major : 0.0;
        const float am = xmajor ? pa.x : pa.y, an = xmajor ? pa.y : pa.x;
        const uint k = (c == 0) ? 0 : (c == 1 || c == 4) ? 1 : (c == 2 || c == 3) ? 2 : 3;
        const bool at_end = (k & 1) != 0;
        // The DDA rounds half up (lround of .5 goes away from zero), so the cell of a sample is (y - 0.5, y + 0.5]: shift the
        // quad by a sixteenth of a GS subpixel, which the rasteriser keeps (it snaps to 1/256) and the GS grid (1/16) never lands on.
        const float eps = 1.0 / 64.0;
        const float m = am - 0.5 * u + eps + (at_end ? steps * u : 0.0);
        const float n = an + (m - am) * slope + ((k & 2) ? 0.5 : -0.5) + eps;
        g = xmajor ? float2(m, n) : float2(n, m);
        src = at_end ? b : a;
        last = b;
    } else {
        const uint p = vid / 6, c = vid % 6;
        const GsVertex a = verts[p];
        const uint k = (c == 0) ? 0 : (c == 1 || c == 4) ? 1 : (c == 2 || c == 3) ? 2 : 3;
        const float2 pa = trunc(gs_xy(a, d));
        g = pa + float2((k & 1) ? 0.5 : -0.5, (k & 2) ? 0.5 : -0.5);
        src = a;
        last = a;
    }
    VOut o;
    const float2 px = (g + 0.5) * float2(d.sx, d.sy);
    o.position = float4(px.x / d.tw * 2.0 - 1.0, 1.0 - px.y / d.th * 2.0, float(src.z) * d.zmul, 1.0);
    o.color = unpack_rgba(src.rgba);
    o.fcolor = unpack_rgba(last.rgba);
    o.fog = float(src.f);
    o.zraw = float(src.z);
    return o;
}

inline uint pack16(uint v) {
    return ((v >> 3) & 0x1Fu) | (((v >> 11) & 0x1Fu) << 5) | (((v >> 19) & 0x1Fu) << 10) | ((v & 0x80000000u) ? 0x8000u : 0u);
}
inline uint unpack16(uint f) {
    return ((f & 0x1Fu) << 3) | (((f >> 5) & 0x1Fu) << 11) | (((f >> 10) & 0x1Fu) << 19) | ((f & 0x8000u) ? 0x80000000u : 0u);
}

inline int clamp255(int v) { return clamp(v, 0, 255); }

inline bool compare(uint test, uint v, uint ref) {
    switch (test) {
    case 0: return false;
    case 1: return true;
    case 2: return v < ref;
    case 3: return v <= ref;
    case 4: return v == ref;
    case 5: return v >= ref;
    case 6: return v > ref;
    default: return v != ref;
    }
}

// The whole of the GS's per-pixel path for an untextured fragment. `dstf` is the framebuffer fetch (only
// meaningful when `fetch`); returns the colour to store, discards when the GS would not write anything.
inline float4 shade(VOut in, constant Draw &d, float4 dstf, bool fetch) {
    const int gy = int(floor(in.position.y / d.sy));
    if (d.scanmsk == 2u && !(gy & 1)) discard_fragment();
    if (d.scanmsk == 3u && (gy & 1)) discard_fragment();

    const float4 c = kIip ? in.color : in.fcolor;
    // The GS truncates the interpolated value. The rasteriser's float interpolation of equal values (a flat colour on a Gouraud triangle, a sprite)
    // can come out a few millionths under the integer, so a thousandth is added first.
    const float bias = 0.001;
    int r = int(c.r + bias), g = int(c.g + bias), b = int(c.b + bias), a = int(c.a + bias);
    if (kFge) {
        const int f = int(in.fog + bias);
        const int fr = int(d.fogcol & 255u), fg = int((d.fogcol >> 8) & 255u), fb = int((d.fogcol >> 16) & 255u);
        r = (f * r + (255 - f) * fr) >> 8;
        g = (f * g + (255 - f) * fg) >> 8;
        b = (f * b + (255 - f) * fb) >> 8;
    }
    if (kAte) {
        const bool pass = compare(kAtst, uint(a), d.aref);
        if (kFailDraw) { if (pass) discard_fragment(); }
        else if (!pass) discard_fragment();
    }

    uint4 dst = uint4(0);
    uint dstw = 0;
    if (fetch) {
        dst = uint4(dstf * 255.0 + 0.5);
        if (kFpsm == 1) dst.a = 128;
        dstw = dst.r | (dst.g << 8) | (dst.b << 16) | (dst.a << 24);
    }
    if (kDate) {
        const bool bit = (dst.a & 0x80u) != 0;
        if (bit != kDatm) discard_fragment();
    }

    if (kAbe && (!kPabe || (a & 0x80))) {
        const int cd[3] = {int(dst.r), int(dst.g), int(dst.b)};
        const int cs[3] = {r, g, b};
        const uint ka = kAbcd & 3u, kb = (kAbcd >> 2) & 3u, kc = (kAbcd >> 4) & 3u, kd = (kAbcd >> 6) & 3u;
        const int cc = kc == 0 ? a : kc == 1 ? int(dst.a) : int(d.fix);
        int out[3];
        for (int i = 0; i < 3; ++i) {
            const int av = ka == 0 ? cs[i] : ka == 1 ? cd[i] : 0;
            const int bv = kb == 0 ? cs[i] : kb == 1 ? cd[i] : 0;
            const int dv = kd == 0 ? cs[i] : kd == 1 ? cd[i] : 0;
            const int v = (((av - bv) * cc) >> 7) + dv;
            out[i] = kColclamp ? clamp255(v) : (v & 0xFF);
        }
        r = out[0];
        g = out[1];
        b = out[2];
    } else if (!kColclamp) {
        r &= 0xFF;
        g &= 0xFF;
        b &= 0xFF;
    }
    uint out_a = uint(a & 0xFF);
    if (kFba) out_a |= 0x80u;
    uint v = uint(r) | (uint(g) << 8) | (uint(b) << 16) | (out_a << 24);
    uint mask = d.fbmsk;
    if (kRgbOnly) mask |= 0xFF000000u;
    if (kFpsm == 1) {
        mask |= 0xFF000000u;
        v = (v & ~mask) | (dstw & mask);
    } else if (kFpsm == 2) {
        const uint m16 = pack16(mask) | ((mask & 0x80000000u) ? 0x8000u : 0u);
        v = unpack16((pack16(v) & ~m16) | (pack16(dstw) & m16));
    } else {
        v = (v & ~mask) | (dstw & mask);
    }
    if (kFpsm == 1) v = (v & 0x00FFFFFFu) | 0x80000000u;
    return float4(float(v & 255u), float((v >> 8) & 255u), float((v >> 16) & 255u), float(v >> 24)) / 255.0;
}

fragment float4 fs_plain(VOut in [[stage_in]], constant Draw &d [[buffer(1)]],
                         texture2d<uint, access::read_write> zt [[texture(0), raster_order_group(0), function_constant(kZ32)]]) {
    if (kZ32) {
        const uint2 p = uint2(in.position.xy);
        const uint z = uint(clamp(in.zraw, 0.0, 4294967040.0));
        const uint old = zt.read(p).r;
        bool pass;
        switch (kZtst) {
        case 0: pass = false; break;
        case 1: pass = true; break;
        case 2: pass = z >= old; break;
        default: pass = z > old; break;
        }
        if (!pass) discard_fragment();
        const float4 r = shade(in, d, float4(0.0), false);
        if (kZwrite) zt.write(uint4(z), p);
        return r;
    }
    return shade(in, d, float4(0.0), false);
}

fragment float4 fs_fetch(VOut in [[stage_in]], constant Draw &d [[buffer(1)]], float4 dst [[color(0)]],
                         texture2d<uint, access::read_write> zt [[texture(0), raster_order_group(0), function_constant(kZ32)]]) {
    if (kZ32) {
        const uint2 p = uint2(in.position.xy);
        const uint z = uint(clamp(in.zraw, 0.0, 4294967040.0));
        const uint old = zt.read(p).r;
        bool pass;
        switch (kZtst) {
        case 0: pass = false; break;
        case 1: pass = true; break;
        case 2: pass = z >= old; break;
        default: pass = z > old; break;
        }
        if (!pass) discard_fragment();
        const float4 r = shade(in, d, dst, true);
        if (kZwrite) zt.write(uint4(z), p);
        return r;
    }
    return shade(in, d, dst, true);
}
)MSL";

struct HwVertex {
    std::uint32_t x, y, z, rgba, f;
    float q, s, t;
    std::uint32_t u, v;
};
static_assert(sizeof(HwVertex) == 40);

struct DrawUniforms {
    float sx, sy, tw, th;
    std::int32_t ofx, ofy;
    float zmul;
    std::uint32_t fogcol, aref, fix, fbmsk, scanmsk, zmax, pad0, pad1, pad2;
};
static_assert(sizeof(DrawUniforms) == 64);

// The GS state of one untextured primitive, as the CPU renderer reads it.
struct Cfg {
    std::uint32_t prim;
    bool iip, tme, fge, abe, fst;
    std::uint32_t fbp, fbw, fpsm, fbmsk, zbp, zpsm;
    bool zmsk, ate, date, datm, zte;
    int atst, afail, ztst;
    std::uint32_t aref;
    int a, b, c, d;
    std::uint32_t fix;
    bool pabe, colclamp, fba;
    int scax0, scax1, scay0, scay1, ofx, ofy;
    std::uint32_t fogcol;
    int scanmsk;
};

Cfg decode(const State &st) {
    Cfg s{};
    std::uint64_t attr = st.prim;
    if (!(st.prmodecont & 1u)) attr = (st.prim & 7u) | (st.prmode & ~7ull);
    s.prim = static_cast<std::uint32_t>(st.prim) & 7u;
    s.iip = attr & 0x8u;
    s.tme = attr & 0x10u;
    s.fge = attr & 0x20u;
    s.abe = attr & 0x40u;
    s.fst = attr & 0x100u;
    const Context &c = st.ctx[(attr >> 9) & 1u];
    s.fbp = (static_cast<std::uint32_t>(c.frame) & 0x1FFu) * 32u;
    s.fbw = static_cast<std::uint32_t>(c.frame >> 16) & 0x3Fu;
    s.fpsm = static_cast<std::uint32_t>(c.frame >> 24) & 0x3Fu;
    s.fbmsk = static_cast<std::uint32_t>(c.frame >> 32);
    s.zbp = (static_cast<std::uint32_t>(c.zbuf) & 0x1FFu) * 32u;
    s.zpsm = 0x30u | (static_cast<std::uint32_t>(c.zbuf >> 24) & 0xFu);
    s.zmsk = (c.zbuf >> 32) & 1u;
    s.ate = c.test & 1u;
    s.atst = static_cast<int>(c.test >> 1) & 7;
    s.aref = static_cast<std::uint32_t>(c.test >> 4) & 0xFFu;
    s.afail = static_cast<int>(c.test >> 12) & 3;
    s.date = (c.test >> 14) & 1u;
    s.datm = (c.test >> 15) & 1u;
    s.zte = (c.test >> 16) & 1u;
    s.ztst = static_cast<int>(c.test >> 17) & 3;
    s.a = static_cast<int>(c.alpha) & 3;
    s.b = static_cast<int>(c.alpha >> 2) & 3;
    s.c = static_cast<int>(c.alpha >> 4) & 3;
    s.d = static_cast<int>(c.alpha >> 6) & 3;
    s.fix = static_cast<std::uint32_t>(c.alpha >> 32) & 0xFFu;
    s.pabe = st.pabe & 1u;
    s.colclamp = st.colclamp & 1u;
    s.fba = c.fba & 1u;
    s.scax0 = static_cast<int>(c.scissor & 0x7FFu);
    s.scax1 = static_cast<int>((c.scissor >> 16) & 0x7FFu);
    s.scay0 = static_cast<int>((c.scissor >> 32) & 0x7FFu);
    s.scay1 = static_cast<int>((c.scissor >> 48) & 0x7FFu);
    s.ofx = static_cast<int>(c.xyoffset & 0xFFFFu);
    s.ofy = static_cast<int>((c.xyoffset >> 32) & 0xFFFFu);
    s.fogcol = static_cast<std::uint32_t>(st.fogcol) & 0xFFFFFFu;
    s.scanmsk = static_cast<int>(st.scanmsk) & 3;
    return s;
}

int frame_class(std::uint32_t psm) {
    switch (psm) {
    case PSMCT32: return 0;
    case PSMCT24: return 1;
    case PSMCT16: case PSMCT16S: return 2;
    default: return -1;
    }
}

bool z_supported(std::uint32_t psm) { return psm == PSMZ32 || psm == PSMZ24 || psm == PSMZ16 || psm == PSMZ16S; }
std::uint32_t z_max(std::uint32_t psm) { return psm == PSMZ24 ? 0xFFFFFFu : (psm == PSMZ16 || psm == PSMZ16S) ? 0xFFFFu : 0xFFFFFFFFu; }
double z_div(std::uint32_t psm) { return psm == PSMZ24 ? 16777216.0 : 65536.0; }

// A frame pixel as the CPU renderer reads it (raster.cpp read_frame): RGBA8, CT24 with alpha 0x80, CT16
// expanded from 5 bits with alpha 0x80 or 0.
std::uint32_t frame_rgba(std::uint32_t psm, std::uint32_t bp, std::uint32_t bw, std::uint32_t x, std::uint32_t y) {
    const std::uint32_t raw = read_pixel(psm, bp, bw, x, y);
    switch (psm) {
    case PSMCT24: return raw | 0x80000000u;
    case PSMCT16: case PSMCT16S:
        return ((raw & 0x1Fu) << 3) | (((raw >> 5) & 0x1Fu) << 11) | (((raw >> 10) & 0x1Fu) << 19) | ((raw & 0x8000u) ? 0x80000000u : 0u);
    default: return raw;
    }
}

// What a pipeline is made of. Function constants and the attachments; the depth state is its own object.
struct PipeKey {
    std::uint32_t prim = 0, fpsm = 0;
    bool iip = false, fge = false, abe = false, pabe = false, colclamp = false, ate = false;
    std::uint32_t atst = 0;
    bool fail_draw = false, date = false, datm = false, fba = false;
    std::uint32_t abcd = 0;
    bool z32 = false;
    std::uint32_t ztst = 0;
    bool zwrite = false, rgb_only = false, fetch = false, depth = false, color_write = true;

    std::uint64_t pack() const {
        std::uint64_t k = 0;
        int at = 0;
        const auto put = [&](std::uint64_t v, int bits) { k |= v << at; at += bits; };
        put(prim, 2), put(fpsm, 2), put(iip, 1), put(fge, 1), put(abe, 1), put(pabe, 1), put(colclamp, 1), put(ate, 1), put(atst, 3), put(fail_draw, 1);
        put(date, 1), put(datm, 1), put(fba, 1), put(abcd, 8), put(z32, 1), put(ztst, 2), put(zwrite, 1), put(rgb_only, 1), put(fetch, 1), put(depth, 1), put(color_write, 1);
        return k;
    }
};

struct Target {
    id<MTLTexture> tex = nil;
    std::uint32_t w1 = 0, h1 = 0;  // size in GS pixels
};

// Everything the check needs between before() and after().
struct Pending {
    bool active = false;
    bool checked = false;  // scale 1: the targets were synced and are compared
    Cfg cfg{};
    int x0 = 0, y0 = 0, x1 = -1, y1 = -1;  // rectangle in GS pixels
    std::vector<std::uint32_t> pre, pre_z;
    std::uint64_t color_key = 0, z_key = 0;
    bool has_z = false;
    std::uint64_t index = 0, frame = 0;
    double gpu_ms = 0.0;
    Vertex verts[3]{};
};

struct Totals {
    std::uint64_t draws = 0, textured = 0, unsupported = 0, drawn = 0, checked = 0;
    std::uint64_t by_prim[4] = {};
    std::uint64_t pixels = 0, changed = 0, any_diff = 0, noise = 0, defect = 0, defect_cover = 0, defect_rgb = 0, line_bad = 0, zlsb = 0;
    std::uint64_t line_z = 0, z_aliased = 0, z_pixels = 0, z_diff1 = 0, z_defect = 0, z_noise = 0, draws_bad = 0, draws_z_bad = 0;
    int worst = 0;
    std::uint32_t zworst = 0;
    double gpu_ms = 0.0;
    std::uint64_t pipelines = 0;
    // How many drawn primitives used each piece of state, so the report says what the check covered.
    std::uint64_t f_abe = 0, f_pabe = 0, f_fog = 0, f_ate = 0, f_afail = 0, f_date = 0, f_mask = 0, f_z = 0, f_z32 = 0, f_zlt = 0, f_ct16 = 0, f_ct24 = 0, f_fba = 0, f_noclamp = 0, f_scanmsk = 0, f_flat = 0;
};

struct Draws {
    id<MTLDevice> device = nil;
    id<MTLCommandQueue> queue = nil;
    id<MTLBuffer> ring = nil;
    id<MTLLibrary> lib = nil;
    Options options;
    std::unordered_map<std::uint64_t, id<MTLRenderPipelineState>> pipelines;
    std::map<int, id<MTLDepthStencilState>> depth_states;
    std::unordered_map<std::uint64_t, Target> colors, depths;
    id<MTLBuffer> stage = nil, stage_z = nil, back = nil, back_z = nil;
    Pending pending;
    Totals totals;
    std::FILE *tsv = nullptr;
    std::uint64_t frame = 0;
    std::vector<std::string> worst_lines;
    // The first few draws beyond the tolerance, to read the causes from.
    std::vector<std::string> samples;
    bool failed = false;
};

Draws *g = nullptr;

id<MTLBuffer> scratch(__strong id<MTLBuffer> &buf, std::size_t bytes) {
    if (!buf || buf.length < bytes) buf = [g->device newBufferWithLength:std::max<std::size_t>(bytes, 1 << 20) options:MTLResourceStorageModeShared];
    return buf;
}

std::uint32_t scaled(std::uint32_t n, double s) { return std::max<std::uint32_t>(1, static_cast<std::uint32_t>(std::ceil(n * s))); }

void wait(id<MTLCommandBuffer> cb) {
    [cb commit];
    [cb waitUntilCompleted];
    if (cb.status == MTLCommandBufferStatusError) {
        std::fprintf(stderr, "[hw] command buffer: %s\n", cb.error.localizedDescription.UTF8String);
        g->failed = true;
    }
    const double ms = (cb.GPUEndTime - cb.GPUStartTime) * 1000.0;
    if (ms > 0) g->totals.gpu_ms += ms;
}

// A render target at the scale, private and with only the usage a render target needs: the GPU keeps it
// compressed. Cleared when made; a larger one copies the old contents.
id<MTLTexture> make_target(MTLPixelFormat format, std::uint32_t w1, std::uint32_t h1, id<MTLTexture> old, std::uint32_t old_w1, std::uint32_t old_h1, bool z32) {
    MTLTextureDescriptor *d = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:format width:scaled(w1, g->options.scale_x) height:scaled(h1, g->options.scale_y) mipmapped:false];
    d.usage = z32 ? (MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead | MTLTextureUsageShaderWrite) : MTLTextureUsageRenderTarget;
    d.storageMode = MTLStorageModePrivate;
    id<MTLTexture> t = [g->device newTextureWithDescriptor:d];
    id<MTLCommandBuffer> cb = [g->queue commandBuffer];
    cb.label = @"Target clear";
    MTLRenderPassDescriptor *p = [MTLRenderPassDescriptor renderPassDescriptor];
    if (format == MTLPixelFormatDepth32Float) {
        p.depthAttachment.texture = t;
        p.depthAttachment.loadAction = MTLLoadActionClear;
        p.depthAttachment.clearDepth = 0.0;
        p.depthAttachment.storeAction = MTLStoreActionStore;
    } else {
        p.colorAttachments[0].texture = t;
        p.colorAttachments[0].loadAction = MTLLoadActionClear;
        p.colorAttachments[0].clearColor = MTLClearColorMake(0, 0, 0, 0);
        p.colorAttachments[0].storeAction = MTLStoreActionStore;
    }
    [[cb renderCommandEncoderWithDescriptor:p] endEncoding];
    if (old) {
        id<MTLBlitCommandEncoder> blit = [cb blitCommandEncoder];
        [blit copyFromTexture:old sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(0, 0, 0) sourceSize:MTLSizeMake(old.width, old.height, 1)
                    toTexture:t destinationSlice:0 destinationLevel:0 destinationOrigin:MTLOriginMake(0, 0, 0)];
        [blit endEncoding];
    }
    (void)old_w1;
    (void)old_h1;
    wait(cb);
    return t;
}

// The target for (base, width, format) with at least `rows` rows.
Target &target_for(std::unordered_map<std::uint64_t, Target> &map, std::uint64_t key, MTLPixelFormat format, std::uint32_t w1, std::uint32_t rows, bool z32) {
    Target &t = map[key];
    rows = std::min<std::uint32_t>((rows + 31) / 32 * 32, 4096);
    if (!t.tex || t.h1 < rows) {
        t.tex = make_target(format, w1, std::max(rows, t.h1), t.tex, t.w1, t.h1, z32);
        t.w1 = w1;
        t.h1 = std::max(rows, t.h1);
    }
    return t;
}

id<MTLDepthStencilState> depth_state(MTLCompareFunction fn, bool write) {
    const int key = static_cast<int>(fn) * 2 + write;
    __strong id<MTLDepthStencilState> &s = g->depth_states[key];
    if (!s) {
        MTLDepthStencilDescriptor *d = [[MTLDepthStencilDescriptor alloc] init];
        d.depthCompareFunction = fn;
        d.depthWriteEnabled = write;
        s = [g->device newDepthStencilStateWithDescriptor:d];
    }
    return s;
}

id<MTLRenderPipelineState> pipeline(const PipeKey &k) {
    const std::uint64_t key = k.pack();
    auto it = g->pipelines.find(key);
    if (it != g->pipelines.end()) return it->second;
    MTLFunctionConstantValues *fc = [[MTLFunctionConstantValues alloc] init];
    const auto u = [&](std::uint32_t v, int at) { [fc setConstantValue:&v type:MTLDataTypeUInt atIndex:at]; };
    const auto b = [&](bool v, int at) { [fc setConstantValue:&v type:MTLDataTypeBool atIndex:at]; };
    u(k.prim, 0), u(k.fpsm, 1), b(k.iip, 2), b(k.fge, 3), b(k.abe, 4), b(k.pabe, 5), b(k.colclamp, 6), b(k.ate, 7), u(k.atst, 8), b(k.fail_draw, 9);
    b(k.date, 10), b(k.datm, 11), b(k.fba, 12), u(k.abcd, 13), b(k.z32, 14), u(k.ztst, 15), b(k.zwrite, 16), b(k.rgb_only, 17);
    NSError *error = nil;
    id<MTLFunction> vs = [g->lib newFunctionWithName:@"vs" constantValues:fc error:&error];
    id<MTLFunction> fs = vs ? [g->lib newFunctionWithName:k.fetch ? @"fs_fetch" : @"fs_plain" constantValues:fc error:&error] : nil;
    id<MTLRenderPipelineState> pso = nil;
    if (vs && fs) {
        MTLRenderPipelineDescriptor *d = [[MTLRenderPipelineDescriptor alloc] init];
        d.vertexFunction = vs;
        d.fragmentFunction = fs;
        d.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
        d.colorAttachments[0].writeMask = k.color_write ? MTLColorWriteMaskAll : MTLColorWriteMaskNone;
        if (k.depth) d.depthAttachmentPixelFormat = MTLPixelFormatDepth32Float;
        d.label = [NSString stringWithFormat:@"GS draw %016llx", static_cast<unsigned long long>(key)];
        pso = [g->device newRenderPipelineStateWithDescriptor:d error:&error];
    }
    if (!pso) {
        std::fprintf(stderr, "[hw] pipeline %016llx: %s\n", static_cast<unsigned long long>(key), error ? error.localizedDescription.UTF8String : "no function");
        g->failed = true;
    }
    g->pipelines[key] = pso;
    ++g->totals.pipelines;
    return pso;
}

struct Rect {
    int x0, y0, x1, y1;
    bool empty() const { return x1 < x0 || y1 < y0; }
    int w() const { return x1 - x0 + 1; }
    int h() const { return y1 - y0 + 1; }
};

MTLCompareFunction depth_compare(int ztst) {
    switch (ztst) {
    case 0: return MTLCompareFunctionNever;
    case 1: return MTLCompareFunctionAlways;
    case 2: return MTLCompareFunctionGreaterEqual;
    default: return MTLCompareFunctionGreater;
    }
}

}

bool start(const Options &o) {
    if (g) return true;
    if (!hwmetal::active()) return false;
    @autoreleasepool {
        auto *d = new Draws;
        d->options = o;
        d->device = hwmetal::device();
        d->queue = hwmetal::queue();
        d->ring = hwmetal::vertex_ring_buffer();
        NSError *error = nil;
        d->lib = [d->device newLibraryWithSource:kSource options:[[MTLCompileOptions alloc] init] error:&error];
        if (!d->lib) {
            std::fprintf(stderr, "[hw] MSL: %s\n", error.localizedDescription.UTF8String);
            delete d;
            return false;
        }
        if (!o.out.empty()) {
            d->tsv = std::fopen(o.out.c_str(), "w");
            if (d->tsv)
                std::fputs("draw\tframe\tprim\tx0\ty0\tx1\ty1\tfpsm\tabe\tate\tzte\tchanged\tany\tnoise\tdefect\tline\tmax\tz_noise\tz_defect\tz_max\n", d->tsv);
        }
        g = d;
        g_on = true;
    }
    std::fprintf(stderr, "[hw] draw pipelines: scale %gx%g\n", o.scale_x, o.scale_y);
    return true;
}

bool before(const State &st, const Vertex *v, int count) {
    if (!g) return false;
    Draws &D = *g;
    Totals &T = D.totals;
    ++T.draws;
    D.pending.active = false;
    const Cfg c = decode(st);
    if (c.tme) {
        ++T.textured;
        return false;
    }
    const int fclass = frame_class(c.fpsm);
    if (fclass < 0 || (c.zte && !z_supported(c.zpsm)) || !c.fbw || c.prim == 7 || (c.prim >= 3 && c.prim <= 5 && count < 3)) {
        ++T.unsupported;
        return false;
    }
    @autoreleasepool {
        const int nverts = c.prim == 0 ? 1 : (c.prim == 1 || c.prim == 2 || c.prim == 6) ? 2 : 3;
        const int klass = c.prim == 0 ? 0 : (c.prim == 1 || c.prim == 2) ? 1 : c.prim == 6 ? 3 : 2;  // the MSL's kPrim: point, line, triangle, sprite
        (void)klass;
        // Vertices: raw GS values in the ring.
        HwVertex *ring = static_cast<HwVertex *>(D.ring.contents);
        float fx0 = 1e9f, fy0 = 1e9f, fx1 = -1e9f, fy1 = -1e9f;
        for (int i = 0; i < nverts; ++i) {
            const Vertex &s = v[i];
            ring[i] = HwVertex{s.x, s.y, s.z, static_cast<std::uint32_t>(s.r) | (static_cast<std::uint32_t>(s.g) << 8) | (static_cast<std::uint32_t>(s.b) << 16) |
                                                   (static_cast<std::uint32_t>(s.a) << 24),
                               s.f, s.q, s.s, s.t, s.u, s.v};
            const float gx = (static_cast<float>(s.x) - static_cast<float>(c.ofx)) / 16.0f, gy = (static_cast<float>(s.y) - static_cast<float>(c.ofy)) / 16.0f;
            fx0 = std::min(fx0, gx), fx1 = std::max(fx1, gx), fy0 = std::min(fy0, gy), fy1 = std::max(fy1, gy);
        }
        if (const char *t = std::getenv("PS2_HW_TRACE"); t && std::strtoull(t, nullptr, 10) == T.draws - 1) {
            std::fprintf(stderr, "[hw] trace draw %llu: prim %u fba %d pabe %d colclamp %d fix %02X fogcol %06X fge %d fbmsk %08X fpsm %02X aref %02X atst %d afail %d\n", static_cast<unsigned long long>(T.draws - 1), c.prim, c.fba, c.pabe, c.colclamp, c.fix, c.fogcol, c.fge, c.fbmsk, c.fpsm, c.aref, c.atst, c.afail);
            for (int i = 0; i < nverts; ++i)
                std::fprintf(stderr, "[hw]   v%d x %.4f y %.4f z %08X rgba %02X%02X%02X%02X f %02X\n", i, (v[i].x - c.ofx) / 16.0, (v[i].y - c.ofy) / 16.0, v[i].z, v[i].r, v[i].g, v[i].b, v[i].a, v[i].f);
        }
        const std::uint32_t w1 = c.fbw * 64;
        Rect r{std::max(c.scax0, static_cast<int>(std::floor(fx0)) - 1), std::max(c.scay0, static_cast<int>(std::floor(fy0)) - 1),
               std::min({c.scax1, static_cast<int>(w1) - 1, static_cast<int>(std::ceil(fx1)) + 1}), std::min({c.scay1, 4095, static_cast<int>(std::ceil(fy1)) + 1})};
        r.x0 = std::max(r.x0, 0), r.y0 = std::max(r.y0, 0);
        if (r.empty()) return false;
        ++T.drawn;
        T.f_abe += c.abe, T.f_pabe += c.abe && c.pabe, T.f_fog += c.fge, T.f_ate += c.ate, T.f_afail += c.ate && c.afail != 0, T.f_date += c.date;
        T.f_mask += c.fbmsk != 0, T.f_z += c.zte, T.f_z32 += c.zte && c.zpsm == PSMZ32, T.f_zlt += c.zte && c.ztst >= 2 && !c.zmsk, T.f_ct16 += fclass == 2;
        T.f_ct24 += fclass == 1, T.f_fba += c.fba, T.f_noclamp += !c.colclamp, T.f_scanmsk += c.scanmsk >= 2, T.f_flat += !c.iip;
        ++T.by_prim[klass];

        const bool z32 = c.zte && c.zpsm == PSMZ32;
        const bool depth = c.zte && !z32;
        const std::uint32_t rows = static_cast<std::uint32_t>(std::max(c.scay1 + 1, r.y1 + 1));
        const std::uint64_t ckey = (static_cast<std::uint64_t>(c.fbp) << 20) | (c.fbw << 8) | c.fpsm;
        Target &color = target_for(D.colors, ckey, MTLPixelFormatRGBA8Unorm, w1, rows, false);
        Target *zt = nullptr;
        std::uint64_t zkey = 0;
        if (c.zte) {
            zkey = (static_cast<std::uint64_t>(c.zbp) << 20) | (c.fbw << 8) | c.zpsm;
            zt = &target_for(D.depths, zkey, z32 ? MTLPixelFormatR32Uint : MTLPixelFormatDepth32Float, w1, rows, z32);
        }

        Pending &p = D.pending;
        p = Pending{};
        p.active = true;
        p.cfg = c;
        p.x0 = r.x0, p.y0 = r.y0, p.x1 = r.x1, p.y1 = r.y1;
        p.color_key = ckey;
        p.z_key = zkey;
        p.has_z = c.zte;
        for (int i = 0; i < nverts; ++i) p.verts[i] = v[i];
        p.index = T.draws - 1;
        p.frame = D.frame;
        p.checked = D.options.scale_x == 1.0 && D.options.scale_y == 1.0;

        id<MTLCommandBuffer> cb = [D.queue commandBuffer];
        cb.label = @"GS untextured draw";
        const std::size_t npx = static_cast<std::size_t>(r.w()) * r.h();
        if (p.checked) {
            // The targets start from GS memory as the CPU renderer has it before the primitive.
            p.pre.resize(npx);
            std::uint32_t *dst = static_cast<std::uint32_t *>(scratch(D.stage, npx * 4).contents);
            for (int y = r.y0; y <= r.y1; ++y)
                for (int x = r.x0; x <= r.x1; ++x) dst[static_cast<std::size_t>(y - r.y0) * r.w() + (x - r.x0)] = p.pre[static_cast<std::size_t>(y - r.y0) * r.w() + (x - r.x0)] = frame_rgba(c.fpsm, c.fbp, c.fbw, x, y);
            id<MTLBlitCommandEncoder> blit = [cb blitCommandEncoder];
            [blit copyFromBuffer:D.stage sourceOffset:0 sourceBytesPerRow:r.w() * 4 sourceBytesPerImage:npx * 4 sourceSize:MTLSizeMake(r.w(), r.h(), 1)
                       toTexture:color.tex destinationSlice:0 destinationLevel:0 destinationOrigin:MTLOriginMake(r.x0, r.y0, 0)];
            if (zt) {
                p.pre_z.resize(npx);
                float *zf = static_cast<float *>(scratch(D.stage_z, npx * 4).contents);
                std::uint32_t *zi = static_cast<std::uint32_t *>(scratch(D.stage_z, npx * 4).contents);
                const std::uint32_t zmax = z_max(c.zpsm);
                for (int y = r.y0; y <= r.y1; ++y)
                    for (int x = r.x0; x <= r.x1; ++x) {
                        const std::size_t i = static_cast<std::size_t>(y - r.y0) * r.w() + (x - r.x0);
                        const std::uint32_t z = read_pixel(c.zpsm, c.zbp, c.fbw, x, y) & zmax;
                        p.pre_z[i] = z;
                        if (z32) zi[i] = z;
                        else zf[i] = static_cast<float>(z / z_div(c.zpsm));
                    }
                [blit copyFromBuffer:D.stage_z sourceOffset:0 sourceBytesPerRow:r.w() * 4 sourceBytesPerImage:npx * 4 sourceSize:MTLSizeMake(r.w(), r.h(), 1)
                           toTexture:zt->tex destinationSlice:0 destinationLevel:0 destinationOrigin:MTLOriginMake(r.x0, r.y0, 0)];
            }
            [blit endEncoding];
        }

        // The draws: one, or two when an alpha test fail still writes something.
        struct Variant { bool fail_draw, color, zwrite, rgb_only; };
        std::vector<Variant> variants;
        const bool zwrite_ok = c.zte && !c.zmsk;
        variants.push_back({false, true, zwrite_ok, false});
        if (c.ate && c.afail != 0) {
            switch (c.afail) {
            case 1: variants.push_back({true, true, false, false}); break;       // FB_ONLY
            case 2: variants.push_back({true, false, zwrite_ok, false}); break;  // ZB_ONLY
            default: variants.push_back({true, true, false, true}); break;       // RGB_ONLY
            }
        }

        MTLRenderPassDescriptor *pass = [MTLRenderPassDescriptor renderPassDescriptor];
        pass.colorAttachments[0].texture = color.tex;
        pass.colorAttachments[0].loadAction = MTLLoadActionLoad;
        pass.colorAttachments[0].storeAction = MTLStoreActionStore;
        if (depth) {
            pass.depthAttachment.texture = zt->tex;
            pass.depthAttachment.loadAction = MTLLoadActionLoad;
            pass.depthAttachment.storeAction = MTLStoreActionStore;
        }
        id<MTLRenderCommandEncoder> enc = [cb renderCommandEncoderWithDescriptor:pass];
        enc.label = @"Untextured draw";
        const double sx = D.options.scale_x, sy = D.options.scale_y;
        [enc setViewport:MTLViewport{0, 0, double(color.tex.width), double(color.tex.height), 0.0, 1.0}];
        [enc setDepthClipMode:MTLDepthClipModeClamp];
        const std::uint32_t sc_x0 = static_cast<std::uint32_t>(std::floor(c.scax0 * sx)), sc_y0 = static_cast<std::uint32_t>(std::floor(c.scay0 * sy));
        const std::uint32_t sc_x1 = std::min<std::uint32_t>(static_cast<std::uint32_t>(color.tex.width), static_cast<std::uint32_t>(std::ceil((c.scax1 + 1) * sx)));
        const std::uint32_t sc_y1 = std::min<std::uint32_t>(static_cast<std::uint32_t>(color.tex.height), static_cast<std::uint32_t>(std::ceil((c.scay1 + 1) * sy)));
        if (sc_x1 <= sc_x0 || sc_y1 <= sc_y0) {
            [enc endEncoding];
            wait(cb);
            return true;
        }
        [enc setScissorRect:MTLScissorRect{sc_x0, sc_y0, sc_x1 - sc_x0, sc_y1 - sc_y0}];
        DrawUniforms u{};
        u.sx = static_cast<float>(sx), u.sy = static_cast<float>(sy);
        u.tw = static_cast<float>(color.tex.width), u.th = static_cast<float>(color.tex.height);
        u.ofx = c.ofx, u.ofy = c.ofy;
        u.zmul = c.zte && !z32 ? static_cast<float>(1.0 / z_div(c.zpsm)) : 0.5f;
        u.fogcol = c.fogcol, u.aref = c.aref, u.fix = c.fix, u.fbmsk = c.fbmsk, u.scanmsk = static_cast<std::uint32_t>(c.scanmsk), u.zmax = z_max(c.zpsm);
        [enc setVertexBuffer:D.ring offset:0 atIndex:0];
        [enc setVertexBytes:&u length:sizeof u atIndex:1];
        [enc setFragmentBytes:&u length:sizeof u atIndex:1];
        if (z32) [enc setFragmentTexture:zt->tex atIndex:0];
        for (const Variant &var : variants) {
            PipeKey k;
            k.prim = static_cast<std::uint32_t>(klass == 1 ? 2 : klass == 2 ? 2 : klass == 3 ? 3 : 0);
            k.prim = c.prim == 0 ? 0 : c.prim == 1 || c.prim == 2 ? 1 : c.prim == 6 ? 3 : 2;
            k.fpsm = static_cast<std::uint32_t>(fclass);
            k.iip = c.iip, k.fge = c.fge, k.abe = c.abe, k.pabe = c.pabe, k.colclamp = c.colclamp;
            k.ate = c.ate, k.atst = static_cast<std::uint32_t>(c.atst), k.fail_draw = var.fail_draw;
            k.date = c.date, k.datm = c.datm, k.fba = c.fba;
            k.abcd = static_cast<std::uint32_t>(c.a | (c.b << 2) | (c.c << 4) | (c.d << 6));
            k.z32 = z32;
            k.ztst = z32 ? static_cast<std::uint32_t>(c.ztst) : 0;
            k.zwrite = z32 ? var.zwrite : false;
            k.rgb_only = var.rgb_only;
            const bool partial_mask = c.fbmsk != 0;
            k.fetch = (var.color && (c.abe || partial_mask || var.rgb_only)) || c.date;
            k.depth = depth;
            k.color_write = var.color;
            if (!k.abe) k.abcd = 0;
            if (!k.ate) k.atst = 0;
            id<MTLRenderPipelineState> pso = pipeline(k);
            if (!pso) {
                [enc endEncoding];
                wait(cb);
                return true;
            }
            [enc setRenderPipelineState:pso];
            if (depth) [enc setDepthStencilState:depth_state(depth_compare(c.ztst), var.zwrite)];
            [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:c.prim == 3 || c.prim == 4 || c.prim == 5 ? 3 : 6];
        }
        [enc endEncoding];
        wait(cb);
    }
    return true;
}

// What the GS does to one pixel of an untextured primitive, in exact integer arithmetic: the edge functions and the attribute interpolation are done on the
// 12.4 coordinates in 64-bit (the pixel samples at an integer), so a flat colour or a ramp has no float rounding. The CPU renderer interpolates in float and truncates,
// which loses a unit on some pixels (a flat alpha of 0x80 that becomes 127.99999, a fog value at a rounding boundary); a mask, a CT16 bit or a wrapped blend turns that
// unit into a large difference. A difference between the two renderers where the hardware path agrees with this model is the reference's rounding; where it does not, it is
// a defect of the hardware path, and is reported as such. Lines have no model (a DDA with rounding ties: they are counted apart).
struct Model {
    bool covered = false, wrote_fb = false, wrote_z = false;
    // The Z test was decided by one unit or less: the hardware depth keeps the fraction of the interpolated Z, the GS (and the CPU renderer) truncate it.
    bool z_edge = false;
    std::uint32_t color = 0, z = 0;
};

Model model(const Pending &p, int x, int y, std::uint32_t pre_color, std::uint32_t pre_z) {
    using i64 = std::int64_t;
    using i128 = __int128;
    const Cfg &c = p.cfg;
    Model m;
    m.color = pre_color;
    m.z = pre_z;
    if (x < c.scax0 || x > c.scax1 || y < c.scay0 || y > c.scay1) return m;
    const Vertex *V = p.verts;
    // Source attributes at the pixel: {r, g, b, a, f, z}.
    i64 at[6];
    const auto vertex_attrs = [&](const Vertex &v, i64 *out) { out[0] = v.r, out[1] = v.g, out[2] = v.b, out[3] = v.a, out[4] = v.f, out[5] = v.z; };
    if (c.prim == 3 || c.prim == 4 || c.prim == 5) {
        i64 X[3], Y[3];
        for (int i = 0; i < 3; ++i) X[i] = static_cast<i64>(V[i].x) - c.ofx, Y[i] = static_cast<i64>(V[i].y) - c.ofy;
        const i64 area = (X[1] - X[0]) * (Y[2] - Y[0]) - (X[2] - X[0]) * (Y[1] - Y[0]);
        if (area == 0) return m;
        const i64 px = static_cast<i64>(x) * 16, py = static_cast<i64>(y) * 16;
        const i64 e[3] = {(X[1] - px) * (Y[2] - py) - (X[2] - px) * (Y[1] - py), (X[2] - px) * (Y[0] - py) - (X[0] - px) * (Y[2] - py), (X[0] - px) * (Y[1] - py) - (X[1] - px) * (Y[0] - py)};
        const i64 sg = area > 0 ? 1 : -1;
        const auto edge_in = [](i64 v, i64 gx, i64 gy) { return v > 0 || (v == 0 && (gx > 0 || (gx == 0 && gy > 0))); };
        if (!edge_in(e[0] * sg, (Y[1] - Y[2]) * sg, (X[2] - X[1]) * sg) || !edge_in(e[1] * sg, (Y[2] - Y[0]) * sg, (X[0] - X[2]) * sg) ||
            !edge_in(e[2] * sg, (Y[0] - Y[1]) * sg, (X[1] - X[0]) * sg))
            return m;
        i64 a0[6], a1[6], a2[6];
        vertex_attrs(V[0], a0), vertex_attrs(V[1], a1), vertex_attrs(V[2], a2);
        for (int k = 0; k < 6; ++k) {
            const i128 num = static_cast<i128>(a0[k]) * e[0] + static_cast<i128>(a1[k]) * e[1] + static_cast<i128>(a2[k]) * e[2];
            at[k] = static_cast<i64>(num / area);
        }
        if (!c.iip) at[0] = a2[0], at[1] = a2[1], at[2] = a2[2], at[3] = a2[3];
    } else if (c.prim == 6) {
        const i64 x0 = static_cast<i64>(V[0].x) - c.ofx, x1 = static_cast<i64>(V[1].x) - c.ofx, y0 = static_cast<i64>(V[0].y) - c.ofy, y1 = static_cast<i64>(V[1].y) - c.ofy;
        const i64 px = static_cast<i64>(x) * 16, py = static_cast<i64>(y) * 16;
        if (px < std::min(x0, x1) || px >= std::max(x0, x1) || py < std::min(y0, y1) || py >= std::max(y0, y1)) return m;
        vertex_attrs(V[1], at);
    } else if (c.prim == 0) {
        const i64 px = (static_cast<i64>(V[0].x) - c.ofx) / 16, py = (static_cast<i64>(V[0].y) - c.ofy) / 16;
        if (px != x || py != y) return m;
        vertex_attrs(V[0], at);
    } else {
        return m;
    }
    m.covered = true;
    const std::uint32_t zmax = z_max(c.zpsm);
    const std::uint32_t z = static_cast<std::uint32_t>(std::clamp<i64>(at[5], 0, zmax));
    if (c.scanmsk == 2 && !(y & 1)) return m;
    if (c.scanmsk == 3 && (y & 1)) return m;
    int r = static_cast<int>(at[0]), g = static_cast<int>(at[1]), b = static_cast<int>(at[2]), a = static_cast<int>(at[3]);
    if (c.fge) {
        const int f = static_cast<int>(at[4]);
        const int fr = c.fogcol & 255, fg = (c.fogcol >> 8) & 255, fb = (c.fogcol >> 16) & 255;
        r = (f * r + (255 - f) * fr) >> 8;
        g = (f * g + (255 - f) * fg) >> 8;
        b = (f * b + (255 - f) * fb) >> 8;
    }
    bool write_fb = true, write_z = !c.zmsk, write_alpha = true;
    if (c.ate) {
        const std::uint32_t av = static_cast<std::uint32_t>(a);
        bool pass;
        switch (c.atst) {
        case 0: pass = false; break;
        case 1: pass = true; break;
        case 2: pass = av < c.aref; break;
        case 3: pass = av <= c.aref; break;
        case 4: pass = av == c.aref; break;
        case 5: pass = av >= c.aref; break;
        case 6: pass = av > c.aref; break;
        default: pass = av != c.aref; break;
        }
        if (!pass) {
            switch (c.afail) {
            case 0: return m;
            case 1: write_z = false; break;
            case 2: write_fb = false; break;
            default: write_z = false, write_alpha = false; break;
            }
        }
    }
    std::uint32_t dst = pre_color;
    if (c.date && (((dst >> 31) & 1u) != 0) != c.datm) return m;
    if (c.zte) {
        bool pass;
        switch (c.ztst) {
        case 0: pass = false; break;
        case 1: pass = true; break;
        case 2: pass = z >= pre_z; break;
        default: pass = z > pre_z; break;
        }
        m.z_edge = (c.ztst >= 2) && (z > pre_z ? z - pre_z : pre_z - z) <= (c.zpsm == PSMZ32 ? 512u : 1u);
        if (!pass) return m;
    }
    m.color = pre_color;
    if (write_fb) {
        if (c.abe && (!c.pabe || (a & 0x80))) {
            const int cd[3] = {static_cast<int>(dst & 255u), static_cast<int>((dst >> 8) & 255u), static_cast<int>((dst >> 16) & 255u)};
            const int cs[3] = {r, g, b};
            const int ad = static_cast<int>(dst >> 24);
            const int cc = c.c == 0 ? a : c.c == 1 ? ad : static_cast<int>(c.fix);
            int out[3];
            for (int i = 0; i < 3; ++i) {
                const int av = c.a == 0 ? cs[i] : c.a == 1 ? cd[i] : 0;
                const int bv = c.b == 0 ? cs[i] : c.b == 1 ? cd[i] : 0;
                const int dv = c.d == 0 ? cs[i] : c.d == 1 ? cd[i] : 0;
                const int v = (((av - bv) * cc) >> 7) + dv;
                out[i] = c.colclamp ? std::clamp(v, 0, 255) : (v & 0xFF);
            }
            r = out[0], g = out[1], b = out[2];
        } else if (!c.colclamp) {
            r &= 0xFF, g &= 0xFF, b &= 0xFF;
        }
        std::uint32_t out_a = static_cast<std::uint32_t>(a & 0xFF);
        if (c.fba) out_a |= 0x80u;
        std::uint32_t v = static_cast<std::uint32_t>(r) | (static_cast<std::uint32_t>(g) << 8) | (static_cast<std::uint32_t>(b) << 16) | (out_a << 24);
        std::uint32_t mask = c.fbmsk;
        if (!write_alpha) mask |= 0xFF000000u;
        const auto pack = [](std::uint32_t q) { return ((q >> 3) & 0x1Fu) | (((q >> 11) & 0x1Fu) << 5) | (((q >> 19) & 0x1Fu) << 10) | ((q & 0x80000000u) ? 0x8000u : 0u); };
        const auto unpack = [](std::uint32_t f) { return ((f & 0x1Fu) << 3) | (((f >> 5) & 0x1Fu) << 11) | (((f >> 10) & 0x1Fu) << 19) | ((f & 0x8000u) ? 0x80000000u : 0u); };
        if (c.fpsm == PSMCT24) {
            mask |= 0xFF000000u;
            v = (v & ~mask) | (dst & mask);
        } else if (c.fpsm == PSMCT16 || c.fpsm == PSMCT16S) {
            const std::uint32_t m16 = pack(mask) | ((mask & 0x80000000u) ? 0x8000u : 0u);
            v = unpack((pack(v) & ~m16) | (pack(dst) & m16));
        } else {
            v = (v & ~mask) | (dst & mask);
        }
        m.color = v;
        m.wrote_fb = true;
    }
    m.z = pre_z;
    if (write_z && c.zte) m.z = z, m.wrote_z = true;
    return m;
}

void after() {
    if (!g || !g->pending.active) return;
    Draws &D = *g;
    Pending &p = D.pending;
    p.active = false;
    if (!p.checked) return;
    const Cfg &c = p.cfg;
    @autoreleasepool {
        const Rect r{p.x0, p.y0, p.x1, p.y1};
        const std::size_t npx = static_cast<std::size_t>(r.w()) * r.h();
        const bool z32 = c.zte && c.zpsm == PSMZ32;
        id<MTLCommandBuffer> cb = [D.queue commandBuffer];
        cb.label = @"Read back";
        id<MTLBlitCommandEncoder> blit = [cb blitCommandEncoder];
        [blit copyFromTexture:D.colors[p.color_key].tex sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(r.x0, r.y0, 0) sourceSize:MTLSizeMake(r.w(), r.h(), 1)
                     toBuffer:scratch(D.back, npx * 4) destinationOffset:0 destinationBytesPerRow:r.w() * 4 destinationBytesPerImage:npx * 4];
        if (p.has_z)
            [blit copyFromTexture:D.depths[p.z_key].tex sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(r.x0, r.y0, 0) sourceSize:MTLSizeMake(r.w(), r.h(), 1)
                         toBuffer:scratch(D.back_z, npx * 4) destinationOffset:0 destinationBytesPerRow:r.w() * 4 destinationBytesPerImage:npx * 4];
        [blit endEncoding];
        wait(cb);

        const std::uint32_t *hw = static_cast<const std::uint32_t *>(D.back.contents);
        const bool alpha_matters = c.fpsm != PSMCT24;
        const bool line = c.prim == 1 || c.prim == 2;
        // A Z buffer on top of the frame (the title screen sets ZBP = FBP with ZMSK, then draws): the CPU renderer's colour writes change the "Z" it reads back, so
        // there is nothing to compare there.
        const std::uint32_t frame_blocks = c.fbw * ((static_cast<std::uint32_t>(c.scay1) + 32u) / 32u) * 32u;
        const bool z_alias = p.has_z && c.zbp < c.fbp + frame_blocks && c.fbp < c.zbp + frame_blocks;
        if (z_alias) ++D.totals.z_aliased;
        const bool use_z = p.has_z && !z_alias;
        const float *hz = use_z ? static_cast<const float *>(D.back_z.contents) : nullptr;
        const std::uint32_t *hzi = use_z ? static_cast<const std::uint32_t *>(D.back_z.contents) : nullptr;
        const std::uint32_t zmax = z_max(c.zpsm);
        const std::uint32_t z_tolerance = z32 ? 512u : 1u;
        // A CT16 channel has 5 bits: a unit of rounding that flips one is 8 in 8-bit terms.
        const int tolerance = (c.fpsm == PSMCT16 || c.fpsm == PSMCT16S) ? 8 : 2;
        const auto distance = [&](std::uint32_t a, std::uint32_t b, int &rgb) {
            int m = 0;
            rgb = 0;
            for (int ch = 0; ch < (alpha_matters ? 32 : 24); ch += 8) {
                const int dc = std::abs(static_cast<int>((a >> ch) & 255u) - static_cast<int>((b >> ch) & 255u));
                m = std::max(m, dc);
                if (ch < 24) rgb = std::max(rgb, dc);
            }
            return m;
        };
        std::uint64_t changed = 0, any = 0, noise = 0, defect = 0, defect_cover = 0, defect_rgb = 0, line_bad = 0, zlsb = 0, z_defect = 0, z_noise = 0, z_diff1 = 0, line_z = 0;
        int worst = 0;
        std::uint32_t z_worst = 0;
        int bad_x = -1, bad_y = -1;
        std::uint32_t bad_cpu = 0, bad_hw = 0, bad_pre = 0, bad_model = 0;
        const bool trace = [&] { const char *t = std::getenv("PS2_HW_TRACE"); return t && std::strtoull(t, nullptr, 10) == p.index; }();
        int zb_x = -1, zb_y = -1;
        std::uint32_t zb_cpu = 0, zb_hw = 0, zb_pre = 0, zb_model = 0;
        for (int y = r.y0; y <= r.y1; ++y)
            for (int x = r.x0; x <= r.x1; ++x) {
                const std::size_t i = static_cast<std::size_t>(y - r.y0) * r.w() + (x - r.x0);
                const std::uint32_t cpu = frame_rgba(c.fpsm, c.fbp, c.fbw, x, y), h = hw[i], pre = p.pre[i];
                const bool cpu_changed = cpu != pre, hw_changed = h != pre;
                changed += cpu_changed;
                int m_rgb = 0;
                const int m = distance(cpu, h, m_rgb);
                if (m) ++any;
                worst = std::max(worst, m);
                const std::uint32_t pre_z = use_z ? p.pre_z[i] : 0;
                Model mod;
                if (!line && (m > tolerance || use_z)) mod = model(p, x, y, pre, pre_z);
                if (m > tolerance) {
                    if (line) {
                        ++line_bad;
                    } else {
                        int unused;
                        if (distance(mod.color, h, unused) <= tolerance) {
                            ++noise;
                        } else if (mod.z_edge) {
                            ++zlsb;
                        } else {
                            ++defect;
                            (m_rgb <= 2 ? defect_rgb : cpu_changed != hw_changed ? defect_cover : defect_rgb) += 1;
                            if (bad_x < 0) bad_x = x, bad_y = y, bad_cpu = cpu, bad_hw = h, bad_pre = pre, bad_model = mod.color;
                            if (trace) std::fprintf(stderr, "[hw]   defect at %d,%d cpu %08X hw %08X model %08X pre %08X\n", x, y, cpu, h, mod.color, pre);
                        }
                    }
                }
                if (use_z) {
                    const std::uint32_t zc = read_pixel(c.zpsm, c.zbp, c.fbw, x, y) & zmax;
                    const std::uint32_t zh = z32 ? hzi[i] : std::min<std::uint32_t>(zmax, static_cast<std::uint32_t>(std::floor(static_cast<double>(hz[i]) * z_div(c.zpsm) + 0.001)));
                    const std::uint32_t dz = zc > zh ? zc - zh : zh - zc;
                    if (dz) ++z_diff1;
                    z_worst = std::max(z_worst, dz);
                    if (dz > z_tolerance) {
                        if (line) {
                            ++line_z;
                        } else {
                            const std::uint32_t dm = mod.z > zh ? mod.z - zh : zh - mod.z;
                            if (dm <= z_tolerance) {
                                ++z_noise;
                            } else {
                                ++z_defect;
                                if (zb_x < 0) zb_x = x, zb_y = y, zb_cpu = zc, zb_hw = zh, zb_pre = pre_z, zb_model = mod.z;
                            }
                        }
                    }
                }
            }
        Totals &T = D.totals;
        ++T.checked;
        T.pixels += npx;
        T.changed += changed, T.any_diff += any, T.noise += noise, T.defect += defect, T.defect_cover += defect_cover, T.defect_rgb += defect_rgb, T.line_bad += line_bad, T.zlsb += zlsb;
        T.worst = std::max(T.worst, worst);
        if (use_z) T.z_pixels += npx, T.z_diff1 += z_diff1, T.z_defect += z_defect, T.z_noise += z_noise, T.line_z += line_z, T.zworst = std::max(T.zworst, z_worst), T.draws_z_bad += z_defect != 0;
        T.draws_bad += defect != 0;
        if (D.tsv)
            std::fprintf(D.tsv, "%llu\t%llu\t%u\t%d\t%d\t%d\t%d\t%02X\t%d\t%d\t%d\t%llu\t%llu\t%llu\t%llu\t%llu\t%d\t%llu\t%llu\t%u\n", static_cast<unsigned long long>(p.index),
                         static_cast<unsigned long long>(p.frame), c.prim, r.x0, r.y0, r.x1, r.y1, c.fpsm, c.abe, c.ate, c.zte, static_cast<unsigned long long>(changed),
                         static_cast<unsigned long long>(any), static_cast<unsigned long long>(noise), static_cast<unsigned long long>(defect), static_cast<unsigned long long>(line_bad), worst,
                         static_cast<unsigned long long>(z_noise), static_cast<unsigned long long>(z_defect), z_worst);
        if ((defect || z_defect) && D.samples.size() < 40) {
            char text[640];
            std::snprintf(text, sizeof text,
                          "draw %llu frame %llu prim %u fpsm %02X abe %d (A%d B%d C%d D%d) ate %d (ATST %d AFAIL %d) zte %d (ZTST %d zmsk %d psm %02X) fge %d date %d fbmsk %08X iip %d: %llu defects "
                          "(%llu coverage, %llu colour), first at %d,%d cpu %08X hw %08X model %08X pre %08X; Z defects %llu (first at %d,%d cpu %08X hw %08X model %08X pre %08X)",
                          static_cast<unsigned long long>(p.index), static_cast<unsigned long long>(p.frame), c.prim, c.fpsm, c.abe, c.a, c.b, c.c, c.d, c.ate, c.atst, c.afail, c.zte, c.ztst, c.zmsk,
                          c.zpsm, c.fge, c.date, c.fbmsk, c.iip, static_cast<unsigned long long>(defect), static_cast<unsigned long long>(defect_cover), static_cast<unsigned long long>(defect_rgb), bad_x,
                          bad_y, bad_cpu, bad_hw, bad_model, bad_pre, static_cast<unsigned long long>(z_defect), zb_x, zb_y, zb_cpu, zb_hw, zb_model, zb_pre);
            D.samples.push_back(text);
        }
    }
}

void vblank(std::uint64_t frame) {
    if (g) g->frame = frame;
}

int finish() {
    if (!g) return 1;
    Totals &T = g->totals;
    if (g->tsv) std::fclose(g->tsv);
    std::fprintf(stderr, "[hw] %llu primitives: %llu drawn with Metal (%llu points, %llu lines, %llu triangles, %llu sprites), %llu textured (not here), %llu unsupported\n",
                 static_cast<unsigned long long>(T.draws), static_cast<unsigned long long>(T.drawn), static_cast<unsigned long long>(T.by_prim[0]),
                 static_cast<unsigned long long>(T.by_prim[1]), static_cast<unsigned long long>(T.by_prim[2]), static_cast<unsigned long long>(T.by_prim[3]),
                 static_cast<unsigned long long>(T.textured), static_cast<unsigned long long>(T.unsupported));
    std::fprintf(stderr, "[hw] %llu pipelines, %.1f ms GPU in the draw command buffers (one wait per draw, not a frame time)%s\n", static_cast<unsigned long long>(T.pipelines),
                 T.gpu_ms, g->failed ? ", WITH ERRORS" : "");
    std::fprintf(stderr,
                 "[hw] state in the drawn primitives: blend %llu (PABE %llu), fog %llu, alpha test %llu (write on fail %llu), DATE %llu, frame mask %llu, Z test %llu (Z32 %llu, Z written %llu), "
                 "CT16 %llu, CT24 %llu, FBA %llu, no colour clamp %llu, SCANMSK %llu, flat shading %llu\n",
                 static_cast<unsigned long long>(T.f_abe), static_cast<unsigned long long>(T.f_pabe), static_cast<unsigned long long>(T.f_fog), static_cast<unsigned long long>(T.f_ate),
                 static_cast<unsigned long long>(T.f_afail), static_cast<unsigned long long>(T.f_date), static_cast<unsigned long long>(T.f_mask), static_cast<unsigned long long>(T.f_z),
                 static_cast<unsigned long long>(T.f_z32), static_cast<unsigned long long>(T.f_zlt), static_cast<unsigned long long>(T.f_ct16), static_cast<unsigned long long>(T.f_ct24),
                 static_cast<unsigned long long>(T.f_fba), static_cast<unsigned long long>(T.f_noclamp), static_cast<unsigned long long>(T.f_scanmsk), static_cast<unsigned long long>(T.f_flat));
    if (T.checked) {
        std::fprintf(stderr,
                     "[hw] checked %llu draws at 1x: %llu pixels in the rectangles, %llu changed by the CPU renderer; %llu pixels differ at all, %llu beyond 2 per channel (8 on CT16): "
                     "%llu where the hardware path agrees with the exact integer model (the CPU renderer's float rounding), %llu where the Z test is decided by a unit of Z (listed cause), %llu DEFECTS (%llu coverage, %llu colour) in %llu draws; worst %d\n",
                     static_cast<unsigned long long>(T.checked), static_cast<unsigned long long>(T.pixels), static_cast<unsigned long long>(T.changed), static_cast<unsigned long long>(T.any_diff),
                     static_cast<unsigned long long>(T.noise + T.zlsb + T.defect), static_cast<unsigned long long>(T.noise), static_cast<unsigned long long>(T.zlsb), static_cast<unsigned long long>(T.defect),
                     static_cast<unsigned long long>(T.defect_cover), static_cast<unsigned long long>(T.defect_rgb), static_cast<unsigned long long>(T.draws_bad), T.worst);
        std::fprintf(stderr, "[hw] lines (a quad per line against the CPU renderer's DDA, no model): %llu pixels beyond the tolerance, %llu Z values\n", static_cast<unsigned long long>(T.line_bad),
                     static_cast<unsigned long long>(T.line_z));
        std::fprintf(stderr, "[hw] Z: %llu draws with the Z buffer on the frame, not compared; %llu pixels compared, %llu differ from the CPU renderer, beyond the tolerance (1; 512 for Z32): %llu agree with the model, %llu DEFECTS in %llu draws; worst %u\n",
                     static_cast<unsigned long long>(T.z_aliased), static_cast<unsigned long long>(T.z_pixels), static_cast<unsigned long long>(T.z_diff1), static_cast<unsigned long long>(T.z_noise),
                     static_cast<unsigned long long>(T.z_defect), static_cast<unsigned long long>(T.draws_z_bad), T.zworst);
        for (const std::string &s : g->samples) std::fprintf(stderr, "[hw]   %s\n", s.c_str());
    } else {
        std::fprintf(stderr, "[hw] scale %gx%g: no comparison (the targets are not synced from GS memory off 1x)\n", g->options.scale_x, g->options.scale_y);
    }
    return g->failed ? 1 : (T.defect || T.z_defect) ? 2 : 0;
}


// A seeded random walk over the GS state space, to reach what the captures do not: Z32 writes, DATE, PABE, FBA, no colour clamp, SCANMSK, partial masks on every frame format, all
// alpha equations, every alpha test and fail mode. Each primitive is checked as in a replay (same Metal draw, same comparison against the CPU renderer), with random memory behind it.
int selftest(unsigned count, std::uint32_t seed, const Options &o) {
    setenv("PS2_GS_RENDERER", "hw", 1);
    gs::init();
    if (!start(o)) return 1;
    std::uint64_t rng = 0x9E3779B97F4A7C15ull ^ (static_cast<std::uint64_t>(seed) << 17 | seed);
    const auto next = [&]() {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        return rng;
    };
    const auto pick = [&](std::uint32_t n) { return static_cast<std::uint32_t>((next() >> 11) % n); };
    std::uint8_t *mem = gs::memory();
    for (std::size_t i = 0; i < gs::kMemorySize; ++i) mem[i] = static_cast<std::uint8_t>(next() >> 24);
    constexpr std::uint32_t kWidth = 320, kRows = 96;
    gs::write(0x1A, 1);  // PRMODECONT: the attributes come from PRIM
    for (unsigned it = 0; it < count; ++it) {
        const std::uint32_t fpsm = pick(3) == 0 ? PSMCT24 : pick(2) ? PSMCT32 : PSMCT16;
        const std::uint32_t zfmt = pick(3);  // 0 Z32, 1 Z24, 2 Z16
        const std::uint32_t zpsm = zfmt == 0 ? PSMZ32 : zfmt == 1 ? PSMZ24 : PSMZ16;
        const std::uint32_t fbmsk = pick(4) == 0 ? static_cast<std::uint32_t>(next()) : pick(8) == 0 ? 0xFF000000u : 0u;
        gs::write(0x4C, (0ull << 0) | (static_cast<std::uint64_t>(kWidth / 64) << 16) | (static_cast<std::uint64_t>(fpsm) << 24) | (static_cast<std::uint64_t>(fbmsk) << 32));
        gs::write(0x4E, 256ull | (static_cast<std::uint64_t>(zpsm & 0xF) << 24) | (static_cast<std::uint64_t>(pick(4) == 0) << 32));
        gs::write(0x40, 0ull | (static_cast<std::uint64_t>(kWidth - 1) << 16) | (0ull << 32) | (static_cast<std::uint64_t>(kRows - 1) << 48));
        gs::write(0x18, 0);
        const std::uint32_t ztst = pick(4), atst = pick(8), afail = pick(4);
        const std::uint64_t test = (pick(3) != 0 ? 1ull : 0ull) | (static_cast<std::uint64_t>(atst) << 1) | (static_cast<std::uint64_t>(pick(256)) << 4) | (static_cast<std::uint64_t>(afail) << 12) |
                                   (static_cast<std::uint64_t>(pick(5) == 0) << 14) | (static_cast<std::uint64_t>(pick(2)) << 15) | (static_cast<std::uint64_t>(pick(4) != 0) << 16) |
                                   (static_cast<std::uint64_t>(ztst) << 17);
        gs::write(0x47, test);
        gs::write(0x42, pick(3) | (static_cast<std::uint64_t>(pick(3)) << 2) | (static_cast<std::uint64_t>(pick(3)) << 4) | (static_cast<std::uint64_t>(pick(3)) << 6) |
                            (static_cast<std::uint64_t>(pick(256)) << 32));
        gs::write(0x46, pick(4) != 0);
        gs::write(0x49, pick(3) == 0);
        gs::write(0x4A, pick(4) == 0);
        gs::write(0x3D, next() & 0xFFFFFF);
        gs::write(0x22, pick(6) == 0 ? 2 + pick(2) : 0);
        const std::uint32_t prims[] = {0, 1, 1, 3, 3, 3, 4, 5, 6, 6};
        const std::uint32_t prim = prims[pick(10)];
        const bool iip = pick(2), fge = pick(3) == 0, abe = pick(3) != 0;
        gs::write(0x00, prim | (iip ? 0x8u : 0u) | (fge ? 0x20u : 0u) | (abe ? 0x40u : 0u));
        const int need = prim == 0 ? 1 : (prim == 1 || prim == 6) ? 2 : 3;
        const int sends = (prim == 4 || prim == 5) ? 4 : need;
        const std::uint32_t zmax = zfmt == 0 ? 0xFFFFFFFFu : zfmt == 1 ? 0xFFFFFFu : 0xFFFFu;
        const std::uint64_t zbase = next() % (static_cast<std::uint64_t>(zmax) + 1);
        const std::uint32_t margin = pick(4) == 0 ? 24 : 0;
        const std::uint32_t span_x = prim == 6 || prim == 1 || pick(2) ? 40 + pick(kWidth) : 8 + pick(30), span_y = prim == 6 || prim == 1 || pick(2) ? 20 + pick(kRows - 16) : 8 + pick(20);
        const std::uint32_t ox = pick(kWidth - 20), oy = pick(kRows - 8);
        for (int i = 0; i < sends; ++i) {
            gs::write(0x01, next());
            gs::write(0x0A, static_cast<std::uint64_t>(pick(256)) << 56);
            const std::uint32_t x = std::min<std::uint32_t>(ox + pick(span_x) + margin, 0xFFFFu / 16 - 1), y = std::min<std::uint32_t>(oy + pick(span_y), 0xFFFFu / 16 - 1);
            // Z gradients of a real scene (tens per pixel), around a base that sometimes needs the clamp.
            const std::uint64_t zr = zbase + pick(512);
            const std::uint32_t z = static_cast<std::uint32_t>(std::min<std::uint64_t>(zr, zmax + zmax / 8));
            gs::write(0x05, static_cast<std::uint64_t>(x * 16 + pick(16)) | (static_cast<std::uint64_t>(y * 16 + pick(16)) << 16) | (static_cast<std::uint64_t>(z) << 32));
        }
    }
    return finish();
}

}
