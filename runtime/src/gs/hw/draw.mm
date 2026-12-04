#include "draw.hpp"

#include "metal.hpp"
#include "pages.hpp"
#include "replace.hpp"

#import <Foundation/Foundation.h>
#import <Metal/Metal.h>

#include <algorithm>
#include <atomic>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <chrono>
#include <cstring>
#include <functional>
#include <map>
#include <memory>
#include <mutex>
#include <span>
#include <deque>
#include <filesystem>
#include <tuple>
#include <unordered_map>
#include <unordered_set>
#include <vector>

namespace ps2::gs {
void swizzle_tables(std::vector<std::uint32_t> &out);
}

namespace ps2::gs::hwdraw {

bool g_on = false;

namespace {

// One MSL source. The discrete GS state is function constants (a specialised pipeline per key), the
// values (offset, scale, reference alpha, masks) are in the `Draw` uniforms.
NSString *const kSource = @R"MSL(#include <metal_stdlib>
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
constant bool kTme      [[function_constant(18)]];  // textured
constant uint kTfx      [[function_constant(19)]];  // MODULATE, DECAL, HIGHLIGHT, HIGHLIGHT2
constant bool kTcc      [[function_constant(20)]];
constant bool kBilinear [[function_constant(21)]];
constant bool kFst      [[function_constant(22)]];  // UV (12.4) instead of ST/Q
constant uint kWms      [[function_constant(23)]];  // CLAMP: 0 repeat, 1 clamp, 2 region clamp, 3 region repeat
constant uint kWmt      [[function_constant(24)]];
constant bool kFixed    [[function_constant(25)]];  // the blend is the pipeline's (dual-source): the shader returns the colour and C = As or FIX over 128
constant bool kUber     [[function_constant(26)]];  // the ubershader: the discrete state above is read from the `Draw` uniforms (the constants are given dummy values)
constant bool kMip      [[function_constant(27)]];  // the texture has mipmaps (TEX1.MXL > 0): the level is chosen per pixel from Q
constant uint kTsrc     [[function_constant(28)]];  // where the texels come from (#81, #82): see View

struct GsVertex { uint x, y, z, rgba, f; float q, s, t; uint u, v; };

struct Draw {
    float sx, sy, tw, th;
    int ofx, ofy;
    float zmul;
    uint fogcol, aref, fix, fbmsk, scanmsk, zmax;
    uint texw, texh, minu, maxu, minv, maxv;   // 2^TW, 2^TH and the region of CLAMP
    float mx, my;                              // the viewport reaches this many pixels past the target on each side
    // The discrete state, read only by the ubershader (kUber); a specialised pipeline has it in the function constants.
    uint prim, fpsm, atst, abcd, tfx, wms, wmt, ztst, flags;
    uint blend;   // the pipeline blend a specialised pipeline would use (operation, source and destination factor), for kFlagEmuFixed
    uint mip;     // MXL | MMIN << 3 | LCM << 6 | L << 7 (0 without mipmaps)
    int mipk;     // TEX1.K, signed, in sixteenths
    uint sox, soy;   // where the draw's target starts in the texture it renders into (a slot of the scratch atlas, #90; 0 otherwise): the fragment position minus this is the target pixel
    uint dimx_lo, dimx_hi;   // DIMX when DTHE is set on a CT16 frame, else 0 (#130): rows 0-1 and 2-3, a signed 3-bit value per pixel of the 4 x 4 matrix
};

constant uint kFlagIip = 1u << 0, kFlagFge = 1u << 1, kFlagAbe = 1u << 2, kFlagPabe = 1u << 3, kFlagColclamp = 1u << 4, kFlagAte = 1u << 5, kFlagFailDraw = 1u << 6,
              kFlagDate = 1u << 7, kFlagDatm = 1u << 8, kFlagFba = 1u << 9, kFlagZwrite = 1u << 10, kFlagRgbOnly = 1u << 11, kFlagTme = 1u << 12, kFlagTcc = 1u << 13,
              kFlagBilinear = 1u << 14, kFlagFst = 1u << 15, kFlagColorWrite = 1u << 16,
              kFlagNoSnap = 1u << 19,   // PS2_HW_NO_SNAP: attributes at the fragment centre, without the grid anchored on the GS pixel's centre (#60), for comparisons
              kFlagSpritePoint = 1u << 18,   // a sprite that point-samples (no bilinear, or a direct format): its texel steps of 1 or more per GS pixel are read at the pixel's centre (#60)
              kFlagDitherGs = 1u << 20,   // PS2_HW_DITHER=gs: the DIMX matrix is indexed by the GS pixel instead of the target pixel (#130), for comparisons
              kFlagGsTexels = 1u << 21,   // a reduction (#156): an in-place read above 1x takes GS texels at their centres, as at 1x, not the target's own pixels
              kFlagColor32 = 1u << 22,    // PS2_HW_COLOR32 (#145): a CT16 display buffer keeps 8 bits per colour channel, without the dither or the 5-bit truncation
              kFlagEmuFixed = 1u << 17;   // the ubershader rounds the blend as the fixed-function blend of the key's specialised pipeline does (so the swap changes nothing)

// The discrete state of the draw, resolved once per function: the function constants in a specialised pipeline (so the compiler folds every branch on it) or the
// uniforms in the ubershader. The ubershader's pipelines give every constant a value (zero), which `kUber` then ignores.
struct St {
    uint prim, fpsm, atst, abcd, tfx, wms, wmt, ztst;
    bool iip, fge, abe, pabe, colclamp, ate, fail_draw, date, datm, fba, zwrite, rgb_only, tme, tcc, bilinear, fst, colorwrite, mip;
    uint tsrc;
};

inline St gs_state(constant Draw &d) {
    St s;
    const uint f = d.flags;
    s.prim = kUber ? d.prim : kPrim;
    s.fpsm = kUber ? d.fpsm : kFpsm;
    s.atst = kUber ? d.atst : kAtst;
    s.abcd = kUber ? d.abcd : kAbcd;
    s.tfx = kUber ? d.tfx : kTfx;
    s.wms = kUber ? d.wms : kWms;
    s.wmt = kUber ? d.wmt : kWmt;
    s.ztst = kUber ? d.ztst : kZtst;
    s.iip = kUber ? (f & kFlagIip) != 0 : kIip;
    s.fge = kUber ? (f & kFlagFge) != 0 : kFge;
    s.abe = kUber ? (f & kFlagAbe) != 0 : kAbe;
    s.pabe = kUber ? (f & kFlagPabe) != 0 : kPabe;
    s.colclamp = kUber ? (f & kFlagColclamp) != 0 : kColclamp;
    s.ate = kUber ? (f & kFlagAte) != 0 : kAte;
    s.fail_draw = kUber ? (f & kFlagFailDraw) != 0 : kFailDraw;
    s.date = kUber ? (f & kFlagDate) != 0 : kDate;
    s.datm = kUber ? (f & kFlagDatm) != 0 : kDatm;
    s.fba = kUber ? (f & kFlagFba) != 0 : kFba;
    s.zwrite = kUber ? (f & kFlagZwrite) != 0 : kZwrite;
    s.rgb_only = kUber ? (f & kFlagRgbOnly) != 0 : kRgbOnly;
    s.tme = kUber ? (f & kFlagTme) != 0 : kTme;
    s.tcc = kUber ? (f & kFlagTcc) != 0 : kTcc;
    s.bilinear = kUber ? (f & kFlagBilinear) != 0 : kBilinear;
    s.fst = kUber ? (f & kFlagFst) != 0 : kFst;
    // A specialised pipeline that writes no colour has an empty colour write mask; the ubershader's has all four channels, so it hands the destination back.
    s.colorwrite = kUber ? (f & kFlagColorWrite) != 0 : true;
    s.mip = kUber ? (d.mip & 7u) != 0 : kMip;
    s.tsrc = 0;
    return s;
}

struct VOut {
    float4 position [[position]];
    float4 color [[center_no_perspective]];
    float4 fcolor [[flat]];
    float fog [[center_no_perspective]];
    float zraw [[center_no_perspective]];
    float3 stq [[center_no_perspective]];   // S, T, Q or U, V, 1: linear in screen space, divided per pixel
    float4 cells [[flat]];   // a sprite: the GS pixels it covers (first x, first y, last x, last y), for kFlagSpritePoint
};

inline float2 gs_xy(GsVertex v, constant Draw &d) {
    return float2(float(v.x) - float(d.ofx), float(v.y) - float(d.ofy)) / 16.0;
}

inline float3 vstq(GsVertex v, St s) { return s.fst ? float3(float(v.u), float(v.v), 1.0) : float3(v.s, v.t, v.q); }

inline float4 unpack_rgba(uint c) { return float4(float(c & 255u), float((c >> 8) & 255u), float((c >> 16) & 255u), float(c >> 24)); }

vertex VOut vs(uint vid [[vertex_id]], const device GsVertex *verts [[buffer(0)]], constant Draw &d [[buffer(1)]]) {
    const St s = gs_state(d);
    float2 g;
    GsVertex src, last;
    float3 stq = float3(0.0);
    float4 cells = float4(-1e9, -1e9, 1e9, 1e9);
    if (s.prim == 2) {
        src = verts[vid];
        last = verts[(vid / 3) * 3 + 2];
        g = gs_xy(src, d);
        stq = vstq(src, s);
    } else if (s.prim == 3) {
        // Sprite: the rectangle between the two vertices, colour, Z and fog of the second.
        const uint p = vid / 6, c = vid % 6;
        const GsVertex a = verts[2 * p], b = verts[2 * p + 1];
        const uint k = (c == 0) ? 0 : (c == 1 || c == 4) ? 1 : (c == 2 || c == 3) ? 2 : 3;
        const float2 pa = gs_xy(a, d), pb = gs_xy(b, d);
        // The GS draws whole pixels, so the quad's edges are those of the GS pixels it draws (ceil(edge) - 0.5, the pixel's own edge), not the vertices: above 1x an edge
        // on a whole GS coordinate runs through the middle of that pixel's block of target pixels, and where the block's representative pixel (floor((x + 0.5) * s), where
        // write-backs, reads through GS addresses and CLUT loads take the GS pixel) lies left of or above the edge, the sprite that draws the GS pixel did not draw it (#161:
        // at 3.25x, edges on multiples of 8 left it to the sprite before, and GT4's colour-tile strips read stale indices there, a grid every 32 GS pixels). Half-integer
        // edges (most copies) are unchanged. The UVs are moved to the new edges along the sprite's own gradient, so every target pixel reads what it read before, up to
        // float rounding; at 1x the coverage is the same either way, so an axis at 1x keeps its vertices and its exact UVs.
        const bool2 whole = bool2(d.sx > 1.0, d.sy > 1.0);
        const float2 ea = select(pa, ceil(pa) - 0.5, whole), eb = select(pb, ceil(pb) - 0.5, whole);
        g = float2((k & 1) ? max(ea.x, eb.x) : min(ea.x, eb.x), (k & 2) ? max(ea.y, eb.y) : min(ea.y, eb.y));
        src = b;
        last = b;
        // S and T run from the first vertex to the second across the rectangle; Q is the second's.
        const float3 sa = vstq(a, s), sb = vstq(b, s);
        const bool xa = (k & 1) ? pa.x >= pb.x : pa.x <= pb.x, ya = (k & 2) ? pa.y >= pb.y : pa.y <= pb.y;
        const float2 slope = float2(pb.x != pa.x ? (sb.x - sa.x) / (pb.x - pa.x) : 0.0, pb.y != pa.y ? (sb.y - sa.y) / (pb.y - pa.y) : 0.0);
        stq = float3((xa ? sa.x : sb.x) + (g.x - (xa ? pa.x : pb.x)) * slope.x, (ya ? sa.y : sb.y) + (g.y - (ya ? pa.y : pb.y)) * slope.y, sb.z);
        // The GS draws the pixels whose centres lie in [min, max) on each axis.
        cells = float4(ceil(min(pa, pb)), ceil(max(pa, pb)) - 1.0);
    } else if (s.prim == 1) {
        // Line: the samples of the CPU renderer's DDA, a pixel wide, as a quad along the major axis.
        const uint p = vid / 6, c = vid % 6;
        const GsVertex a = verts[2 * p], b = verts[2 * p + 1];
        const float2 pa = gs_xy(a, d), pb = gs_xy(b, d);
        const float2 dd = pb - pa;
        const bool xmajor = abs(dd.x) >= abs(dd.y);
        const float major = xmajor ? dd.x : dd.y, minor = xmajor ? dd.y : dd.x;
        const float u = major < 0.0 ? -1.0 : 1.0;
        // The DDA plots whole GS pixels: sample i is the pixel lround(a + i * step) on both axes (half up), and a GS pixel is the cell [r - 0.5, r + 0.5) of
        // the sample grid, which is what every scale rasterises as a block of target pixels. So the quad is made of cells, not of the exact line: along the
        // major axis from the first sample's cell to the last one's, and across it the cell of the rounded minor coordinate when the line is axis-aligned
        // (a line at x = 189.5 is the column 190 at any scale, not a band centred on 189.5, which at 2x and 2.5x leaves no target pixel centre inside). A sloped
        // line keeps the band along the exact line, shifted by a sixteenth of a GS subpixel so that the ties of lround land where the DDA puts them (#96).
        const float il = max(floor(max(abs(dd.x), abs(dd.y))), 1.0) - 1.0;   // index of the last sample
        const float steps = il + 1.0;
        const float slope = major != 0.0 ? minor / major : 0.0;
        const float am = xmajor ? pa.x : pa.y, an = xmajor ? pa.y : pa.x;
        const uint k = (c == 0) ? 0 : (c == 1 || c == 4) ? 1 : (c == 2 || c == 3) ? 2 : 3;
        const bool at_end = (k & 1) != 0;
        const float r0 = floor(am + 0.5), r1 = floor(am + major * (il / steps) + 0.5);
        const float lo = (u > 0.0 ? r0 : r1) - 0.5, hi = (u > 0.0 ? r1 : r0) + 0.5;
        const float m = (at_end == (u > 0.0)) ? hi : lo;
        float n;
        if (minor == 0.0) {
            n = floor(an + 0.5) + ((k & 2) ? 0.5 : -0.5);
        } else {
            const float eps = 1.0 / 64.0;
            n = an + (m - am) * slope + ((k & 2) ? 0.5 : -0.5) + eps;
        }
        g = xmajor ? float2(m, n) : float2(n, m);
        src = at_end ? b : a;
        last = b;
        stq = vstq(src, s);
    } else {
        const uint p = vid / 6, c = vid % 6;
        const GsVertex a = verts[p];
        const uint k = (c == 0) ? 0 : (c == 1 || c == 4) ? 1 : (c == 2 || c == 3) ? 2 : 3;
        const float2 pa = trunc(gs_xy(a, d));
        g = pa + float2((k & 1) ? 0.5 : -0.5, (k & 2) ? 0.5 : -0.5);
        src = a;
        last = a;
        stq = vstq(src, s);
    }
    VOut o;
    const float2 px = (g + 0.5) * float2(d.sx, d.sy) + float2(d.mx, d.my);
    o.position = float4(px.x / d.tw * 2.0 - 1.0, 1.0 - px.y / d.th * 2.0, float(src.z) * d.zmul, 1.0);
    o.color = unpack_rgba(src.rgba);
    o.fcolor = unpack_rgba(last.rgba);
    o.fog = float(src.f);
    o.zraw = float(src.z);
    o.stq = stq;
    o.cells = cells;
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

inline int wrap_coord(int v, int size, uint mode, uint mn, uint mx) {
    switch (mode) {
    case 0: return v & (size - 1);
    case 1: return clamp(v, 0, size - 1);
    case 2: return min(max(v, int(mn)), int(mx));
    default: return int((uint(v) & mn) | mx);
    }
}

// ---- Texels (#70, #81, #82) ----
// Where a draw's texels come from (kTsrc; View::tsrc in the ubershader):
//   0  an RGBA texture decoded on the CPU from GS memory (uploaded textures, CLUT from GS memory);
//   1  the CLUT indices decoded on the CPU from GS memory, the palette read here (a CLUT loaded from pages the GPU drew, #82);
//   2  GS memory as the targets hold it (#81): each texel's GS address in the texture's format and swizzle, the target pixel that holds that address (the inverse swizzle
//      of the target's format) read at the scale, then the texture's conversion (TEXA, the byte or nibble of an indexed format, the palette);
//   3  one target read in place: the texture has the target's layout (the same 32-, 16-bit or Z format and width, a whole number of pages in), so the scaled target is sampled
//      at its own resolution.
//   4  the target the draw draws into, each fragment reading its own pixel (#129): a 1:1 point-sampled sprite whose in-place read (3) would land on the fragment's own
//      target pixel at this scale. The texel is the framebuffer fetch (Mem::dst), so the draw needs no copy of the region and does not end the pass.
//   5  a replacement (#240, replace.hpp) over its manifest's region, in src[0] (su[0]: RGBA8 at src[0].sx times the region, width src[0].w, rows src[0].h); the texture of 0
//      everywhere else.
// A source: a target's texture with its GS layout. kind: 0 32-bit colour (CT32, and CT24, whose alpha is GS memory's byte above), 1 CT16, 2 CT16S, 3 Z32 (integer), 4 Z24,
// 5 Z16, 6 Z16S (Depth32Float), 7 a CLUT snapshot (entry i at (i, 0), 1x). (ox, oy) is where the texture starts in the target's scaled pixels (a copy of a region).
struct Src { uint bp, bw, kind, w, h; float sx, sy; int ox, oy; };
struct View {
    Src src[3];       // 0, 1: the texture's targets; 2: the CLUT's
    uint pages[16];   // the GS pages read from src[0] (a set bit), the others from src[1]
    uint tbp, tbw, tpsm, cpsm, csa, ta0, ta1, aem, tsrc, clut_addr;   // clut_addr: the CLUT buffer holds the entries' GS addresses in src[2], not their values
    int dx, dy;       // tsrc 3: the texture's (0, 0) in the target, GS pixels
};
// The swizzle tables (gs.cpp's, the byte offset in a page of each pixel: CT32, Z32, CT16, CT16S, Z16, Z16S, T8, T4 in nibbles) and the inverse ones (x | y << 8 of each
// 32- or 16-bit unit of a page) in one buffer.
constant uint kT32 = 0u, kTZ32 = 2048u, kT16 = 4096u, kT16S = 8192u, kTZ16 = 12288u, kTZ16S = 16384u, kT8 = 20480u, kT4 = 28672u;
constant uint kI32 = 45056u, kIZ32 = 47104u, kI16 = 49152u, kI16S = 53248u, kIZ16 = 57344u, kIZ16S = 61440u;

struct Mem {
    constant View *w;
    const device uint *tab;
    constant uint *clut;
    array<texture2d<float>, 3> f;
    array<texture2d<uint>, 3> u;
    array<depth2d<float>, 3> d;
    float4 dst;   // the framebuffer fetch (fs_fetch only): the texel of kTsrc 4
};

inline bool src16(uint kind) { return kind == 1u || kind == 2u || kind == 5u || kind == 6u; }

// The value GS memory holds for target pixel q (at the scale) of source i: the bytes, CT16 packed again, Z as the integer.
inline uint src_texel(thread const Mem &m, uint i, uint2 q) {
    const uint kind = m.w->src[i].kind;
    if (kind == 3u) return m.u[i].read(q).r;
    if (kind >= 4u && kind <= 6u) return min(uint(floor(m.d[i].read(q) * (kind == 4u ? 16777216.0 : 65536.0) + 0.001)), kind == 4u ? 0xFFFFFFu : 0xFFFFu);
    const uint4 c = uint4(m.f[i].read(q) * 255.0 + 0.5);
    const uint v = c.r | (c.g << 8) | (c.b << 16) | (c.a << 24);
    return src16(kind) ? pack16(v) : v;
}

// kTsrc 4: the fragment's own pixel of the target it draws into, as src_texel reads it there (#129).
inline uint own_texel(thread const Mem &m) {
    const uint4 c = uint4(m.dst * 255.0 + 0.5);
    const uint v = c.r | (c.g << 8) | (c.b << 16) | (c.a << 24);
    return src16(m.w->src[0].kind) ? pack16(v) : v;
}

// GS pixel p of source i, read at its centre at the scale.
inline uint src_at(thread const Mem &m, uint i, uint2 p) {
    constant Src &s = m.w->src[i];
    const int2 q = int2(floor((float2(p) + 0.5) * float2(s.sx, s.sy))) - int2(s.ox, s.oy);
    return src_texel(m, i, uint2(clamp(q, int2(0), int2(int(s.w) - 1, int(s.h) - 1))));
}

// The GS pixel of source i that holds byte address a, and the byte of a in it.
inline uint2 src_pixel(thread const Mem &m, uint i, uint a, thread uint &lane) {
    constant Src &s = m.w->src[i];
    if (s.kind == 7u) {
        lane = 0u;
        return uint2(a & 511u, 0u);
    }
    const uint rel = (a - s.bp * 256u) & 0x3FFFFFu, page = rel >> 13, off = rel & 8191u, per_row = max(1u, s.bw);
    uint xy, ph;
    if (src16(s.kind)) {
        xy = m.tab[(s.kind == 1u ? kI16 : s.kind == 2u ? kI16S : s.kind == 5u ? kIZ16 : kIZ16S) + (off >> 1)];
        lane = off & 1u;
        ph = 64u;
    } else {
        xy = m.tab[(s.kind == 3u || s.kind == 4u ? kIZ32 : kI32) + (off >> 2)];
        lane = off & 3u;
        ph = 32u;
    }
    return uint2((page % per_row) * 64u + (xy & 255u), (page / per_row) * ph + (xy >> 8));
}

// `bytes` (1, 2 or 4) at GS address a, aligned to them, from source i.
inline uint mem_read(thread const Mem &m, uint i, uint a, uint bytes) {
    uint lane;
    const uint v = src_at(m, i, src_pixel(m, i, a, lane));
    if (bytes == 4u && src16(m.w->src[i].kind)) {
        uint unused;
        return (v & 0xFFFFu) | (src_at(m, i, src_pixel(m, i, a + 2u, unused)) << 16);
    }
    if (bytes == 4u) return v;
    return (v >> (lane * 8u)) & (bytes == 2u ? 0xFFFFu : 0xFFu);
}

// The source of GS address a: src[0] for the pages in View::pages, else src[1].
inline uint mem_slot(thread const Mem &m, uint a) {
    const uint p = (a >> 13) & 511u;
    return ((m.w->pages[p >> 5] >> (p & 31u)) & 1u) != 0u ? 0u : 1u;
}

inline uint page_addr(uint bp, uint bw, uint x, uint y, uint pw, uint ph) { return bp * 256u + ((x / pw) + (y / ph) * max(1u, bw * 64u / pw)) * 8192u; }

inline uint4 rgba_bytes(uint v) { return uint4(v & 255u, (v >> 8) & 255u, (v >> 16) & 255u, v >> 24); }

inline uint expand16v(uint c, constant View &w) {
    const uint a = (c & 0x8000u) ? w.ta1 : (w.aem != 0u && (c & 0x7FFFu) == 0u) ? 0u : w.ta0;
    return ((c & 0x1Fu) << 3) | (((c >> 5) & 0x1Fu) << 11) | (((c >> 10) & 0x1Fu) << 19) | (a << 24);
}

// CLUT entry i (#82): its value, or read from the target (or snapshot) that held its GS address when it was loaded, 16, 24 or 32 bits as it was loaded (bit 31 of the address:
// 16, bit 30: 24).
inline uint palette(thread const Mem &m, uint i) {
    constant View &w = *m.w;
    const bool c16 = !(w.cpsm == 0u || w.cpsm == 1u);
    const uint a = m.clut[i];
    const uint e = w.clut_addr != 0u ? mem_read(m, 2u, a & 0x3FFFFFu, (a >> 31) != 0u ? 2u : 4u) & ((a & 0x40000000u) != 0u ? 0xFFFFFFu : ~0u) : a;
    return c16 ? expand16v(e & 0xFFFFu, w) : e;
}

// A raw value of the texture's format as decode_level() makes it a texel: TEXA on 24 and 16 bits, the palette on indices (T8H, T4HL, T4HH: the word's top byte or nibble).
inline uint texel_of(thread const Mem &m, uint raw) {
    constant View &w = *m.w;
    switch (w.tpsm) {
    case 0x01u: case 0x31u: {
        const uint rgb = raw & 0xFFFFFFu;
        return rgb | (((w.aem != 0u && rgb == 0u) ? 0u : w.ta0) << 24);
    }
    case 0x02u: case 0x0Au: case 0x32u: case 0x3Au: return expand16v(raw & 0xFFFFu, w);
    case 0x13u: return palette(m, raw & 255u);
    case 0x1Bu: return palette(m, raw >> 24);
    case 0x14u: return palette(m, ((w.csa & 15u) * 16u + (raw & 15u)) & 511u);
    case 0x24u: return palette(m, ((w.csa & 15u) * 16u + ((raw >> 24) & 15u)) & 511u);
    case 0x2Cu: return palette(m, ((w.csa & 15u) * 16u + (raw >> 28)) & 511u);
    default: return raw;
    }
}

// Texel (x, y) from GS memory as the targets hold it (tsrc 2).
inline uint view_texel(thread const Mem &m, uint x, uint y) {
    constant View &w = *m.w;
    uint a, bytes = 4u;
    switch (w.tpsm) {
    case 0x30u: case 0x31u: a = page_addr(w.tbp, w.tbw, x, y, 64u, 32u) + m.tab[kTZ32 + (y & 31u) * 64u + (x & 63u)]; break;
    case 0x02u: a = page_addr(w.tbp, w.tbw, x, y, 64u, 64u) + m.tab[kT16 + (y & 63u) * 64u + (x & 63u)], bytes = 2u; break;
    case 0x0Au: a = page_addr(w.tbp, w.tbw, x, y, 64u, 64u) + m.tab[kT16S + (y & 63u) * 64u + (x & 63u)], bytes = 2u; break;
    case 0x32u: a = page_addr(w.tbp, w.tbw, x, y, 64u, 64u) + m.tab[kTZ16 + (y & 63u) * 64u + (x & 63u)], bytes = 2u; break;
    case 0x3Au: a = page_addr(w.tbp, w.tbw, x, y, 64u, 64u) + m.tab[kTZ16S + (y & 63u) * 64u + (x & 63u)], bytes = 2u; break;
    case 0x13u: a = page_addr(w.tbp, w.tbw, x, y, 128u, 64u) + m.tab[kT8 + (y & 63u) * 128u + (x & 127u)], bytes = 1u; break;
    case 0x14u: {
        const uint n = m.tab[kT4 + (y & 127u) * 128u + (x & 127u)];
        a = (page_addr(w.tbp, w.tbw, x, y, 128u, 128u) + n / 2u) & 0x3FFFFFu;
        const uint b = mem_read(m, mem_slot(m, a), a, 1u);
        return texel_of(m, (n & 1u) ? b >> 4 : b & 15u);
    }
    default: a = page_addr(w.tbp, w.tbw, x, y, 64u, 32u) + m.tab[kT32 + (y & 31u) * 64u + (x & 63u)]; break;
    }
    a &= 0x3FFFFFu;
    return texel_of(m, mem_read(m, mem_slot(m, a), a, bytes));
}

// Texel (x, y) of a texture in its target's layout (tsrc 3), at the GS pixel's centre.
inline uint direct_texel(thread const Mem &m, int x, int y) { return texel_of(m, src_at(m, 0u, uint2(int2(x, y) + int2(m.w->dx, m.w->dy)))); }

// Texel (x, y) (wrapped) of level lv.
inline uint4 texel_at(texture2d<uint> tex, int x, int y, uint lv, St s, thread const Mem &m) {
    if (s.tsrc == 0u) return tex.read(uint2(x, y), lv);
    if (s.tsrc == 1u) return rgba_bytes(palette(m, tex.read(uint2(x, y), lv).r));
    if (s.tsrc == 2u) return rgba_bytes(view_texel(m, uint(x), uint(y)));
    return rgba_bytes(direct_texel(m, x, y));
}

inline uint4 tex_fetch(texture2d<uint> tex, int x, int y, constant Draw &d, St s, thread const Mem &m) {
    return texel_at(tex, wrap_coord(x, int(d.texw), s.wms, d.minu, d.maxu), wrap_coord(y, int(d.texh), s.wmt, d.minv, d.maxv), 0u, s, m);
}

// tsrc 3 above 1x: the target at its own resolution. Target pixel X belongs to the texel under its centre; the GS's wrap and clamp move that texel, the place in it stays.
// The pixel read is one whose centre lies in the moved texel (#131): at a scale that is not whole, the place carried over can land on the texel's edge, and the pixel there
// belongs to the next texel (2.5x, CLAMP at texel 0: the bilinear neighbour X = -1 sits at 0.8 of texel 0, 0.8 * 2.5 = 2.0 is pixel 2, whose centre is in texel 1). GT4's flare
// table reads its 1 x 1 visibility texel that way and took the uncleared colour of the texel beside it.
inline uint4 direct_px(int2 X, constant Draw &d, St s, thread const Mem &m) {
    constant Src &c = m.w->src[0];
    const float2 sc = float2(c.sx, c.sy);
    const float2 g = (float2(X) + 0.5) / sc;
    const float2 t = floor(g);
    const int2 tw = int2(wrap_coord(int(t.x), int(d.texw), s.wms, d.minu, d.maxu), wrap_coord(int(t.y), int(d.texh), s.wmt, d.minv, d.maxv));
    const float2 at = float2(tw + int2(m.w->dx, m.w->dy));
    const float2 first = ceil(at * sc - 0.5), last = ceil((at + 1.0) * sc - 0.5) - 1.0;   // the target pixels whose centres are in the texel
    const int2 q = int2(clamp(floor((at + (g - t)) * sc), first, last)) - int2(c.ox, c.oy);
    return rgba_bytes(texel_of(m, src_texel(m, 0u, uint2(clamp(q, int2(0), int2(int(c.w) - 1, int(c.h) - 1))))));
}

inline int4 direct_sample(float u, float v, constant Draw &d, St s, thread const Mem &m) {
    const float2 sc = float2(m.w->src[0].sx, m.w->src[0].sy);
    if (!s.bilinear) return int4(direct_px(int2(floor((float2(u, v) + 0.00390625) * sc)), d, s, m));
    const float2 p = float2(u, v) * sc - 0.5;
    const int2 x0 = int2(floor(p));
    const float2 f = p - float2(x0);
    const float4 c00 = float4(direct_px(x0, d, s, m)), c10 = float4(direct_px(x0 + int2(1, 0), d, s, m));
    const float4 c01 = float4(direct_px(x0 + int2(0, 1), d, s, m)), c11 = float4(direct_px(x0 + int2(1, 1), d, s, m));
    const float4 top = c00 + (c10 - c00) * f.x, bottom = c01 + (c11 - c01) * f.x;
    return int4(clamp(top + (bottom - top) * f.y + 0.5, 0.0, 255.0));
}

// The GS's point and bilinear rules, as the CPU renderer does them. A point sample is the texel under (u, v); the interpolated u of a 1:1 sprite
// lands within a few millionths of the integer, so a 256th is added before the floor (a texel boundary is not decided finer than that).
inline int4 tex_sample(texture2d<uint> tex, float u, float v, constant Draw &d, St s, thread const Mem &m) {
    if (s.tsrc == 4u) return int4(rgba_bytes(texel_of(m, own_texel(m))));
    if (s.tsrc == 3u && (m.w->src[0].sx != 1.0 || m.w->src[0].sy != 1.0) && !(d.flags & kFlagGsTexels)) return direct_sample(u, v, d, s, m);
    if (!s.bilinear) return int4(tex_fetch(tex, int(floor(u + 0.00390625)), int(floor(v + 0.00390625)), d, s, m));
    u -= 0.5;
    v -= 0.5;
    const int x0 = int(floor(u)), y0 = int(floor(v));
    const float fx = u - float(x0), fy = v - float(y0);
    const float4 c00 = float4(tex_fetch(tex, x0, y0, d, s, m)), c10 = float4(tex_fetch(tex, x0 + 1, y0, d, s, m));
    const float4 c01 = float4(tex_fetch(tex, x0, y0 + 1, d, s, m)), c11 = float4(tex_fetch(tex, x0 + 1, y0 + 1, d, s, m));
    const float4 top = c00 + (c10 - c00) * fx, bottom = c01 + (c11 - c01) * fx;
    return int4(clamp(top + (bottom - top) * fy + 0.5, 0.0, 255.0));
}

// kTsrc 5 (#240): replacement texel (X, Y), in its own texels (k per texel of the original). The GS's wrap and clamp move the original texel it belongs to, the place in it
// stays; a texel outside the region is the original's (tex).
inline uint4 repl_texel(texture2d<uint> tex, int X, int Y, int k, constant Draw &d, St s, thread const Mem &m) {
    constant Src &r = m.w->src[0];
    const int tx = X >= 0 ? X / k : (X + 1) / k - 1, ty = Y >= 0 ? Y / k : (Y + 1) / k - 1;   // floor division
    const int ux = wrap_coord(tx, int(d.texw), s.wms, d.minu, d.maxu), uy = wrap_coord(ty, int(d.texh), s.wmt, d.minv, d.maxv);
    if (uint(ux) < r.w && uint(uy) < r.h) return m.u[0].read(uint2(uint(ux * k + (X - tx * k)), uint(uy * k + (Y - ty * k))));
    return tex.read(uint2(uint(ux), uint(uy)));
}

// kTsrc 5: a sample whose texel (under (u, v), the UVs of the GS's rules) is outside the region is the original's, read as tsrc 0. Inside, the replacement is read bilinear,
// whatever MMAG asks, at (ru, rv): the UVs at the fragment, never moved to the GS pixel's centre (a sprite's point rule, #60), so the picture keeps its detail above 1x.
inline int4 repl_sample(texture2d<uint> tex, float ru, float rv, float u, float v, constant Draw &d, St s, thread const Mem &m) {
    constant Src &r = m.w->src[0];
    const int ox = wrap_coord(int(floor(u + 0.00390625)), int(d.texw), s.wms, d.minu, d.maxu), oy = wrap_coord(int(floor(v + 0.00390625)), int(d.texh), s.wmt, d.minv, d.maxv);
    if (uint(ox) >= r.w || uint(oy) >= r.h) {
        St o = s;
        o.tsrc = 0u;
        return tex_sample(tex, u, v, d, o, m);
    }
    const int k = int(r.sx);
    const float2 p = float2(ru, rv) * float(k) - 0.5;
    const int2 x0 = int2(floor(p));
    const float2 f = p - float2(x0);
    const float4 c00 = float4(repl_texel(tex, x0.x, x0.y, k, d, s, m)), c10 = float4(repl_texel(tex, x0.x + 1, x0.y, k, d, s, m));
    const float4 c01 = float4(repl_texel(tex, x0.x, x0.y + 1, k, d, s, m)), c11 = float4(repl_texel(tex, x0.x + 1, x0.y + 1, k, d, s, m));
    const float4 top = c00 + (c10 - c00) * f.x, bottom = c01 + (c11 - c01) * f.x;
    return int4(clamp(top + (bottom - top) * f.y + 0.5, 0.0, 255.0));
}

// One level of a mipmapped texture (the texture's level `lv`): the wrap size and the CLAMP region halve with the level, as in the CPU renderer's Level.
inline uint4 tex_fetch_l(texture2d<uint> tex, int x, int y, uint lv, constant Draw &d, St s, thread const Mem &m) {
    const int w = max(int(d.texw) >> lv, 1), h = max(int(d.texh) >> lv, 1);
    return texel_at(tex, wrap_coord(x, w, s.wms, d.minu >> lv, d.maxu >> lv), wrap_coord(y, h, s.wmt, d.minv >> lv, d.maxv >> lv), lv, s, m);
}

// (u, v) are in texels of the base level; those of a level are halved (a power of two, exact).
inline int4 tex_sample_l(texture2d<uint> tex, uint lv, bool linear, float u, float v, constant Draw &d, St s, thread const Mem &m) {
    const int tw = int(ctz(d.texw)), th = int(ctz(d.texh));
    u = ldexp(u, max(tw - int(lv), 0) - tw);
    v = ldexp(v, max(th - int(lv), 0) - th);
    if (!linear) return int4(tex_fetch_l(tex, int(floor(u)), int(floor(v)), lv, d, s, m));
    u -= 0.5;
    v -= 0.5;
    const int x0 = int(floor(u)), y0 = int(floor(v));
    const float fx = u - float(x0), fy = v - float(y0);
    const float4 c00 = float4(tex_fetch_l(tex, x0, y0, lv, d, s, m)), c10 = float4(tex_fetch_l(tex, x0 + 1, y0, lv, d, s, m));
    const float4 c01 = float4(tex_fetch_l(tex, x0, y0 + 1, lv, d, s, m)), c11 = float4(tex_fetch_l(tex, x0 + 1, y0 + 1, lv, d, s, m));
    const float4 top = c00 + (c10 - c00) * fx, bottom = c01 + (c11 - c01) * fx;
    return int4(clamp(top + (bottom - top) * fy + 0.5, 0.0, 255.0));
}

// The GS's texture read with mipmaps, as the CPU renderer's sample_mip: `q` is Q at the PS2 pixel (1 with UV).
inline int4 tex_sample_mip(texture2d<uint> tex, float u, float v, float q, constant Draw &d, St s, thread const Mem &m) {
    const uint mxl = d.mip & 7u, mmin = (d.mip >> 3) & 7u;
    const float kf = float(d.mipk) * 0.0625;
    const float lod = ((d.mip >> 6) & 1u) ? kf : -log2(abs(q)) * float(1u << ((d.mip >> 7) & 3u)) + kf;
    if (!(lod >= 0.0)) return tex_sample_l(tex, 0, s.bilinear, u, v, d, s, m);
    const float l = min(lod, float(mxl));
    switch (mmin) {
    case 1: return tex_sample_l(tex, 0, true, u, v, d, s, m);
    case 2: case 4: return tex_sample_l(tex, uint(floor(l + 0.5)), mmin == 4, u, v, d, s, m);
    case 3: case 5: {
        const uint n = uint(floor(l));
        const bool linear = mmin == 5;
        if (n >= mxl) return tex_sample_l(tex, mxl, linear, u, v, d, s, m);
        const float4 a = float4(tex_sample_l(tex, n, linear, u, v, d, s, m)), b = float4(tex_sample_l(tex, n + 1, linear, u, v, d, s, m));
        return int4(clamp(a + (b - a) * (l - float(n)) + 0.5, 0.0, 255.0));
    }
    default: return tex_sample_l(tex, 0, false, u, v, d, s, m);
    }
}

// The whole of the GS's per-pixel path for a fragment. `dstf` is the framebuffer fetch (only meaningful when `fetch`); returns
// the colour to store, discards when the GS would not write anything. With kFixed the blend and the frame mask are the pipeline's
// (blend equation and colour write mask): the colour is the source colour and `cf` is C.
inline float4 shade(VOut in, constant Draw &d, texture2d<uint> tex, float4 dstf, bool fetch, thread float &cf, thread const Mem &m) {
    St s = gs_state(d);
    s.tsrc = kUber ? m.w->tsrc : kTsrc;
    // Q at the PS2 pixel itself, not at the fragment, so that the level does not change with the scale: Q is linear on the screen, so the screen derivatives carry it from the
    // fragment centre (GS coordinate position / scale - 0.5) to the integer GS pixel the CPU renderer evaluates at. Taken before any discard (derivatives need every lane).
    float lq = 1.0;
    if (s.tme && s.mip && !s.fst) {
        const float q = in.stq.z;
        const float2 gc = in.position.xy / float2(d.sx, d.sy) - 0.5;
        const float2 dg = floor(in.position.xy / float2(d.sx, d.sy)) - gc;
        lq = q + dfdx(q) * d.sx * dg.x + dfdy(q) * d.sy * dg.y;
        if (lq == 0.0) lq = 1.0;
    }
    // Sprite UVs along an axis where the texture steps by a texel or more per GS pixel are those of the GS pixel's centre, not of the fragment's, as the compute renderer
    // has them at any scale. At 1x and odd whole scales a target pixel sits on the centre, so nothing changes there; elsewhere (2x, 2.5x, 4x...) none does, and what is read back
    // through GS addresses (palette entries and indices drawn as colours, #81, #82, #88) came out blended between two texels or two colours (#60). UV is linear in screen space,
    // so the derivatives carry it (taken before any discard, like Q above).
    float3 istq = in.stq;
    float4 gcolor = in.color;
    float gfog = in.fog;
    {
        const float2 gpix = in.position.xy / float2(d.sx, d.sy);
        const float2 centre = (floor(gpix) + 0.5 - gpix) * float2(d.sx, d.sy);   // target pixels from the fragment centre to the GS pixel's centre
        const float3 sx3 = dfdx(in.stq), sy3 = dfdy(in.stq);
        // The sample grid of a GS pixel is anchored on its centre: the target pixel that stands for GS pixel x (the one at floor((x + 0.5) * s), where everything read back through GS
        // addresses is taken) evaluates the attributes at x exactly, as the GS does at 1x, and its neighbours at x + k / s around it. Where no target pixel sits on the centre (2x,
        // 2.5x, 4x...) the grid is moved by fract((x + 0.5) * s) - 0.5 target pixels; the offset is 0 at 1x and at odd whole scales, so nothing changes there. The reference's samples
        // are x + k / s, one of them at x, and so were the texels of point-sampled textures (road and wall grain) and the colours of the 1x picture; with the target pixels
        // symmetric around the centre, none of them was (#60: race 2x, hw against the 1x picture 4.15 -> 2.5 per channel, against the compute renderer 4.49 -> 3.5).
        const float2 snap = (d.flags & kFlagNoSnap) ? float2(0.0) : fract((floor(gpix) + 0.5) * float2(d.sx, d.sy)) - 0.5;
        float2 shift = snap;
        if (d.flags & kFlagSpritePoint) {
            const bool fst = (d.flags & kFlagFst) != 0;
            const float q = in.stq.z != 0.0 ? in.stq.z : 1.0;
            const float ku = fst ? 1.0 / 16.0 : float(d.texw) / q, kv = fst ? 1.0 / 16.0 : float(d.texh) / q;   // S, T to texels (Q is constant across a sprite)
            // The centre of a GS pixel the sprite does not draw is not one of its samples: above 1x a sprite with an edge on a whole GS coordinate also covers the
            // first target pixels of the GS pixel past its far edge (the edge runs through that pixel's centre), and their UVs taken at that centre were the texel
            // past the sprite's last one (#125: GT4's colour-tile strips, 8 texels wide, read texel 8, which wraps, and left thin seams every 8 GS pixels). Those
            // target pixels take the centre of the last GS pixel the sprite draws. Since #161 the quad's edges are whole GS pixels, so a covered target pixel is always
            // in one the sprite draws and this clamp only guards the derivative lanes past the edges.
            const float2 at = floor((in.position.xy - float2(d.sox, d.soy)) / float2(d.sx, d.sy));   // the GS pixel, in the draw's own coordinates (an atlas slot starts at sox, soy)
            const float2 inside = centre + (clamp(at, in.cells.xy, in.cells.zw) - at) * float2(d.sx, d.sy);
            if (abs(sx3.x * ku) * d.sx >= 0.999) shift.x = inside.x;
            if (abs(sy3.y * kv) * d.sy >= 0.999) shift.y = inside.y;
        }
        istq += sx3 * shift.x + sy3 * shift.y;
        const float4 cx = dfdx(in.color), cy = dfdy(in.color);
        gcolor = in.color + cx * snap.x + cy * snap.y;
        gfog = in.fog + dfdx(in.fog) * snap.x + dfdy(in.fog) * snap.y;
    }
    const int gy = int(floor(in.position.y / d.sy));
    if (d.scanmsk == 2u && !(gy & 1)) discard_fragment();
    if (d.scanmsk == 3u && (gy & 1)) discard_fragment();

    const float4 c = s.iip ? gcolor : in.fcolor;
    // The GS truncates the interpolated value. The rasteriser's float interpolation of equal values (a flat colour on a Gouraud triangle, a sprite)
    // can come out a few millionths under the integer, so a thousandth is added first.
    const float bias = 0.001;
    int r = int(c.r + bias), g = int(c.g + bias), b = int(c.b + bias), a = int(c.a + bias);
    if (s.tme) {
        float u, v;
        float ru = 0.0, rv = 0.0;   // kTsrc 5: the UVs at the fragment itself (in.stq, not moved)
        if (s.fst) {
            u = istq.x / 16.0;
            v = istq.y / 16.0;
            ru = in.stq.x / 16.0;
            rv = in.stq.y / 16.0;
        } else {
            const float q = istq.z != 0.0 ? istq.z : 1.0;
            u = istq.x / q * float(d.texw);
            v = istq.y / q * float(d.texh);
            const float rq = in.stq.z != 0.0 ? in.stq.z : 1.0;
            ru = in.stq.x / rq * float(d.texw);
            rv = in.stq.y / rq * float(d.texh);
        }
        const int4 t = s.mip ? tex_sample_mip(tex, u, v, lq, d, s, m) : s.tsrc == 5u ? repl_sample(tex, ru, rv, u, v, d, s, m) : tex_sample(tex, u, v, d, s, m);
        if (s.tfx == 0) {
            r = clamp255((t.r * r) >> 7);
            g = clamp255((t.g * g) >> 7);
            b = clamp255((t.b * b) >> 7);
            a = s.tcc ? clamp255((t.a * a) >> 7) : a;
        } else if (s.tfx == 1) {
            r = t.r, g = t.g, b = t.b;
            a = s.tcc ? t.a : a;
        } else {
            r = clamp255(((t.r * r) >> 7) + a);
            g = clamp255(((t.g * g) >> 7) + a);
            b = clamp255(((t.b * b) >> 7) + a);
            a = s.tfx == 2 ? (s.tcc ? clamp255(t.a + a) : a) : (s.tcc ? t.a : a);
        }
    }
    if (s.fge) {
        const int f = int(gfog + bias);
        const int fr = int(d.fogcol & 255u), fg = int((d.fogcol >> 8) & 255u), fb = int((d.fogcol >> 16) & 255u);
        r = (f * r + (255 - f) * fr) >> 8;
        g = (f * g + (255 - f) * fg) >> 8;
        b = (f * b + (255 - f) * fb) >> 8;
    }
    if (s.ate) {
        const bool pass = compare(s.atst, uint(a), d.aref);
        if (s.fail_draw) { if (pass) discard_fragment(); }
        else if (!pass) discard_fragment();
    }

    if (kFixed) cf = float(((s.abcd >> 4) & 3u) == 0u ? uint(a) : d.fix) / 128.0;
    uint4 dst = uint4(0);
    uint dstw = 0;
    uint dst_a = 0x80u;   // CT24: the target's alpha is GS memory's byte above the pixel (#81), which the draw keeps; the GS reads the pixel's alpha as 0x80
    if (fetch) {
        dst = uint4(dstf * 255.0 + 0.5);
        dst_a = dst.a;
        if (s.fpsm == 1) dst.a = 128;
        dstw = dst.r | (dst.g << 8) | (dst.b << 16) | (dst.a << 24);
    }
    if (s.date) {
        const bool bit = (dst.a & 0x80u) != 0;
        if (bit != s.datm) discard_fragment();
    }

    if (kFixed) {
        // The pipeline blends: As and FIX are at most 0x80 here (the host checked), the colour is already in range.
    } else if (s.abe && (!s.pabe || (a & 0x80))) {
        const int cd[3] = {int(dst.r), int(dst.g), int(dst.b)};
        const int cs[3] = {r, g, b};
        const uint ka = s.abcd & 3u, kb = (s.abcd >> 2) & 3u, kc = (s.abcd >> 4) & 3u, kd = (s.abcd >> 6) & 3u;
        const int cc = kc == 0 ? a : kc == 1 ? int(dst.a) : int(d.fix);
        int out[3];
        const bool emu = kUber && (d.flags & kFlagEmuFixed) != 0;
        const float cfl = float(cc) / 128.0;
        const uint bop = d.blend & 3u, bsf = (d.blend >> 2) & 3u, bdf = (d.blend >> 4) & 3u;
        const float fs = bsf == 0 ? 0.0 : bsf == 1 ? 1.0 : bsf == 2 ? cfl : 1.0 - cfl;
        const float fd = bdf == 0 ? 0.0 : bdf == 1 ? 1.0 : bdf == 2 ? cfl : 1.0 - cfl;
        for (int i = 0; i < 3; ++i) {
            if (emu) {
                // What the pipeline's blend does: source * fs and destination * fd in float, summed or subtracted, saturated and rounded to the nearest of 255.
                const float sc = float(cs[i]) * (1.0 / 255.0), dc = float(cd[i]) * (1.0 / 255.0);
                const float res = bop == 0 ? fma(dc, fd, sc * fs) : bop == 1 ? fma(-dc, fd, sc * fs) : fma(-sc, fs, dc * fd);
                out[i] = int(floor(clamp(res, 0.0, 1.0) * 255.0 + 0.5));
                continue;
            }
            const int av = ka == 0 ? cs[i] : ka == 1 ? cd[i] : 0;
            const int bv = kb == 0 ? cs[i] : kb == 1 ? cd[i] : 0;
            const int dv = kd == 0 ? cs[i] : kd == 1 ? cd[i] : 0;
            out[i] = (((av - bv) * cc) >> 7) + dv;
        }
        r = out[0];
        g = out[1];
        b = out[2];
    }
    // Dithering (#130): on a CT16 frame with DTHE the DIMX value of the pixel is added before the clamp (or wrap) and the 16-bit truncation. The matrix is indexed by
    // the target pixel: at 1x that is the GS pixel; above it, indexed by the GS pixel the 4 x 4 pattern grows with the scale and showed as horizontal bands across the
    // race's sky at 2.5x (cells of 2 and 3 target pixels), while per target pixel it stays a 4-pixel grain. A write-back then takes the value of the target pixel at the
    // GS pixel's centre, one 5-bit step from the GS's on some pixels. PS2_HW_DITHER=gs indexes it by the GS pixel, for comparisons.
    if (s.fpsm == 2 && (d.flags & kFlagColor32) == 0u) {
        const float2 tp = in.position.xy - float2(d.sox, d.soy);
        const uint2 p = (d.flags & kFlagDitherGs) ? uint2(floor(tp / float2(d.sx, d.sy))) : uint2(tp);
        const uint sh = (p.y & 1u) * 16u + (p.x & 3u) * 4u;
        const int dm = int(((((p.y & 2u) != 0u ? d.dimx_hi : d.dimx_lo) >> sh) & 7u) ^ 4u) - 4;
        r += dm;
        g += dm;
        b += dm;
    }
    if (s.colclamp) {
        r = clamp255(r);
        g = clamp255(g);
        b = clamp255(b);
    } else {
        r &= 0xFF;
        g &= 0xFF;
        b &= 0xFF;
    }
    uint out_a = uint(a & 0xFF);
    if (s.fba) out_a |= 0x80u;
    uint v = uint(r) | (uint(g) << 8) | (uint(b) << 16) | (out_a << 24);
    // Without fetch the masks that remain are whole channels, in the colour write mask.
    uint mask = fetch ? d.fbmsk : 0u;
    if (s.rgb_only && fetch) mask |= 0xFF000000u;
    if (s.fpsm == 1) {
        mask |= 0xFF000000u;
        v = (v & ~mask) | (dstw & mask);
    } else if (s.fpsm == 2) {
        const uint m16 = pack16(mask) | ((mask & 0x80000000u) ? 0x8000u : 0u);
        if ((d.flags & kFlagColor32) != 0u) {
            // #145: the colour keeps its 8 bits; a masked 5-bit field keeps the destination's bits, the lowest one with the 3 below it; the alpha stays CT16's one bit.
            uint m8 = unpack16(m16);
            m8 |= ((m8 >> 3) & 0x010101u) * 7u;
            v = ((v & 0x80FFFFFFu) & ~m8) | (dstw & m8);
        } else {
            v = unpack16((pack16(v) & ~m16) | (pack16(dstw) & m16));
        }
    } else {
        v = (v & ~mask) | (dstw & mask);
    }
    if (s.fpsm == 1) v = (v & 0x00FFFFFFu) | (dst_a << 24);   // without the fetch the colour write mask keeps the alpha
    if (!s.colorwrite) return dstf;
    return float4(float(v & 255u), float((v >> 8) & 255u), float((v >> 16) & 255u), float(v >> 24)) / 255.0;
}

#define MEM_ARGS constant View &w [[buffer(2)]], const device uint *tab [[buffer(3)]], constant uint *clut [[buffer(4)]], \
    array<texture2d<float>, 3> sf [[texture(2)]], array<texture2d<uint>, 3> su [[texture(5)]], array<depth2d<float>, 3> sd [[texture(8)]]
#define MEM_MAKE const Mem m{&w, tab, clut, sf, su, sd, float4(0.0)};
#define MEM_MAKE_DST const Mem m{&w, tab, clut, sf, su, sd, dst};

struct DualOut {
    float4 color [[color(0), index(0)]];
    float4 factor [[color(0), index(1)]];
};

fragment DualOut fs_dual(VOut in [[stage_in]], constant Draw &d [[buffer(1)]], texture2d<uint> tex [[texture(1)]], MEM_ARGS,
                         texture2d<uint, access::read_write> zt [[texture(0), raster_order_group(0), function_constant(kZ32)]]) {
    MEM_MAKE
    float cf = 0.0;
    DualOut o;
    const St s = gs_state(d);
    if (kZ32) {
        const uint2 p = uint2(in.position.xy) - uint2(d.sox, d.soy);
        const uint z = uint(clamp(in.zraw, 0.0, 4294967040.0));
        const uint old = zt.read(p).r;
        bool pass;
        switch (s.ztst) {
        case 0: pass = false; break;
        case 1: pass = true; break;
        case 2: pass = z >= old; break;
        default: pass = z > old; break;
        }
        if (!pass) discard_fragment();
        o.color = shade(in, d, tex, float4(0.0), false, cf, m);
        if (s.zwrite) zt.write(uint4(z), p);
    } else {
        o.color = shade(in, d, tex, float4(0.0), false, cf, m);
    }
    o.factor = float4(cf);
    return o;
}

fragment float4 fs_plain(VOut in [[stage_in]], constant Draw &d [[buffer(1)]], texture2d<uint> tex [[texture(1)]], MEM_ARGS,
                         texture2d<uint, access::read_write> zt [[texture(0), raster_order_group(0), function_constant(kZ32)]]) {
    MEM_MAKE
    float unused = 0.0;
    const St s = gs_state(d);
    if (kZ32) {
        const uint2 p = uint2(in.position.xy) - uint2(d.sox, d.soy);
        const uint z = uint(clamp(in.zraw, 0.0, 4294967040.0));
        const uint old = zt.read(p).r;
        bool pass;
        switch (s.ztst) {
        case 0: pass = false; break;
        case 1: pass = true; break;
        case 2: pass = z >= old; break;
        default: pass = z > old; break;
        }
        if (!pass) discard_fragment();
        const float4 r = shade(in, d, tex, float4(0.0), false, unused, m);
        if (s.zwrite) zt.write(uint4(z), p);
        return r;
    }
    return shade(in, d, tex, float4(0.0), false, unused, m);
}

fragment float4 fs_fetch(VOut in [[stage_in]], constant Draw &d [[buffer(1)]], texture2d<uint> tex [[texture(1)]], float4 dst [[color(0)]], MEM_ARGS,
                         texture2d<uint, access::read_write> zt [[texture(0), raster_order_group(0), function_constant(kZ32)]]) {
    MEM_MAKE_DST
    float unused = 0.0;
    const St s = gs_state(d);
    if (kZ32) {
        const uint2 p = uint2(in.position.xy) - uint2(d.sox, d.soy);
        const uint z = uint(clamp(in.zraw, 0.0, 4294967040.0));
        const uint old = zt.read(p).r;
        bool pass;
        switch (s.ztst) {
        case 0: pass = false; break;
        case 1: pass = true; break;
        case 2: pass = z >= old; break;
        default: pass = z > old; break;
        }
        if (!pass) discard_fragment();
        const float4 r = shade(in, d, tex, dst, true, unused, m);
        if (s.zwrite) zt.write(uint4(z), p);
        return r;
    }
    return shade(in, d, tex, dst, true, unused, m);
}

// Pages of GS memory loaded into a target at its scale (#80): a triangle over the whole target, cut to each page by the scissor; every target pixel reads the 1x pixel it
// belongs to (the GS pixel floor(position / scale)) from the staging bytes (one uint per pixel, `stride` to a row, in the frame's arena), whose origin is `origin` in GS pixels.
struct Load { float2 scale; uint2 origin; uint stride; uint pad; };
struct LoadOut { float4 position [[position]]; };
vertex LoadOut vs_load(uint vid [[vertex_id]]) {
    const float2 p = float2(float((vid << 1) & 2u), float(vid & 2u));
    return { float4(p * 2.0 - 1.0, 0.0, 1.0) };
}
inline uint load_at(LoadOut in, constant Load &l, device const uint *buf) {
    const uint2 p = uint2(floor(in.position.xy / l.scale)) - l.origin;
    return buf[p.y * l.stride + p.x];
}
fragment float4 fs_load_color(LoadOut in [[stage_in]], constant Load &l [[buffer(0)]], device const uint *buf [[buffer(1)]]) { return unpack_unorm4x8_to_float(load_at(in, l, buf)); }
fragment uint4 fs_load_uint(LoadOut in [[stage_in]], constant Load &l [[buffer(0)]], device const uint *buf [[buffer(1)]]) { return uint4(load_at(in, l, buf), 0u, 0u, 1u); }
// GT4's colour-tile loop as one pass (#128): every target pixel of the tiles takes each colour channel through the loop's 256-entry palette (a GS word per entry), as the loop's
// scratch sprites and strips do per GS pixel; the pipeline's write mask keeps the alpha. A triangle over the target, cut to the tiles by the scissor.
// Channel k = sum over the pixel's bytes j of min(255, pal[byte j].k * W[j].k >> 7) (the scratch sprites' modulate), clamped or wrapped as their Cs + Cd blend (Draws::Tone).
fragment float4 fs_tone(LoadOut in [[stage_in]], constant uint *pal [[buffer(1)]], constant uint4 &mix [[buffer(2)]], float4 old [[color(0)]]) {
    const uint3 c = uint3(old.rgb * 255.0 + 0.5);
    uint3 sum = uint3(0u);
    for (uint j = 0; j < 3; ++j) {
        const uint p = pal[c[j]], w = mix[j];
        sum += min((uint3(p & 255u, (p >> 8) & 255u, (p >> 16) & 255u) * uint3(w & 255u, (w >> 8) & 255u, (w >> 16) & 255u)) >> 7, uint3(255u));
    }
    sum = mix.w != 0u ? sum & 255u : min(sum, uint3(255u));
    return float4(float3(sum), 255.0) / 255.0;
}
// The integer Z of Z32 (R32Uint) takes its pages with a compute dispatch (#92): a render pass would load and store the whole 2048-row target for a page. Thread (x, y) of the dispatch
// writes target pixel `rect.xy + (x, y)`, which reads the same GS pixel as fs_load_uint.
kernel void cs_load_uint(constant Load &l [[buffer(0)]], device const uint *buf [[buffer(1)]], constant uint4 &rect [[buffer(2)]], texture2d<uint, access::write> dst [[texture(0)]],
                         uint2 gid [[thread_position_in_grid]]) {
    if (gid.x >= rect.z || gid.y >= rect.w) return;
    const uint2 pix = rect.xy + gid;
    const uint2 p = uint2(floor((float2(pix) + 0.5) / l.scale)) - l.origin;
    dst.write(uint4(buf[p.y * l.stride + p.x], 0u, 0u, 1u), pix);
}
// The same page load inside a draw pass (#92): the integer Z is a texture the draw shaders read and write at their own fragment position (raster order group 0), so a fragment that writes
// the pixel it sits on is ordered with the draws before and after it. A colour attachment with no write only sets the pass's pixel grid.
fragment void fs_load_z32(LoadOut in [[stage_in]], constant Load &l [[buffer(0)]], device const uint *buf [[buffer(1)]], texture2d<uint, access::write> zt [[texture(0), raster_order_group(0)]]) {
    zt.write(uint4(load_at(in, l, buf), 0u, 0u, 1u), uint2(in.position.xy));
}
struct LoadDepth { float depth [[depth(any)]]; };
fragment LoadDepth fs_load_depth(LoadOut in [[stage_in]], constant Load &l [[buffer(0)]], device const uint *buf [[buffer(1)]]) { return { as_type<float>(load_at(in, l, buf)) }; }

// Pages another target owns, converted into this one (#81): target pixel X belongs to GS pixel floor((X + 0.5) / scale), whose GS address in this target's format is read in
// the source (the View's src[0]) and written in this target's representation. A source with this target's layout (base, width and pixel layout) is read at the same scaled
// pixel, so the scale's detail is kept.
// hi (#101): src[0] is a Z24 target, which keeps no byte above its 24 bits; that byte is GS memory's, from the high-byte buffer (`hb`: 512 page-to-slot words, slot + 1 or 0,
// then 512 words per slot, four bytes to a word, one per 32-bit word of the page), as a write-back would have left it.
struct Conv { float sx, sy; uint bp, bw, psm, same, hi, pad; };
inline uint high_byte(const device uint *hb, uint a) {
    const uint slot = hb[(a >> 13) & 511u], w = (a & 8191u) >> 2;
    return slot == 0u ? 0u : (hb[512u + (slot - 1u) * 512u + (w >> 2)] >> ((w & 3u) * 8u)) & 255u;
}
inline uint conv_raw(LoadOut in, constant Conv &c, thread const Mem &m, const device uint *hb) {
    if (c.same != 0u) {
        constant Src &s = m.w->src[0];
        return src_texel(m, 0u, uint2(clamp(int2(in.position.xy) - int2(s.ox, s.oy), int2(0), int2(int(s.w) - 1, int(s.h) - 1))));
    }
    const uint2 p = uint2(floor(in.position.xy / float2(c.sx, c.sy)));
    const uint x = p.x, y = p.y;
    uint a, bytes = 2u;
    switch (c.psm) {
    case 0x02u: a = page_addr(c.bp, c.bw, x, y, 64u, 64u) + m.tab[kT16 + (y & 63u) * 64u + (x & 63u)]; break;
    case 0x0Au: a = page_addr(c.bp, c.bw, x, y, 64u, 64u) + m.tab[kT16S + (y & 63u) * 64u + (x & 63u)]; break;
    case 0x32u: a = page_addr(c.bp, c.bw, x, y, 64u, 64u) + m.tab[kTZ16 + (y & 63u) * 64u + (x & 63u)]; break;
    case 0x3Au: a = page_addr(c.bp, c.bw, x, y, 64u, 64u) + m.tab[kTZ16S + (y & 63u) * 64u + (x & 63u)]; break;
    case 0x30u: case 0x31u: a = page_addr(c.bp, c.bw, x, y, 64u, 32u) + m.tab[kTZ32 + (y & 31u) * 64u + (x & 63u)], bytes = 4u; break;
    default: a = page_addr(c.bp, c.bw, x, y, 64u, 32u) + m.tab[kT32 + (y & 31u) * 64u + (x & 63u)], bytes = 4u; break;
    }
    a &= 0x3FFFFFu;
    if (c.hi != 0u) {
        const uint wa = a & ~3u, v = (mem_read(m, 0u, wa, 4u) & 0xFFFFFFu) | (high_byte(hb, wa) << 24);
        return bytes == 4u ? v : (v >> ((a & 3u) * 8u)) & 0xFFFFu;
    }
    return mem_read(m, 0u, a, bytes);
}
#define HB_ARG const device uint *hb [[buffer(6)]]
fragment float4 fs_conv_color(LoadOut in [[stage_in]], constant Conv &c [[buffer(0)]], MEM_ARGS, HB_ARG) {
    MEM_MAKE
    const uint v = conv_raw(in, c, m, hb);
    if (c.psm == 0x02u || c.psm == 0x0Au) return float4(rgba_bytes(unpack16(v))) / 255.0;
    return float4(rgba_bytes(v)) / 255.0;
}
fragment uint4 fs_conv_uint(LoadOut in [[stage_in]], constant Conv &c [[buffer(0)]], MEM_ARGS, HB_ARG) {
    MEM_MAKE
    return uint4(conv_raw(in, c, m, hb));
}
// The conversion into the integer Z32 inside the colour-tile loop's strip pass (#101), as fs_load_z32 writes a load there (#92).
fragment void fs_conv_z32(LoadOut in [[stage_in]], constant Conv &c [[buffer(0)]], MEM_ARGS, HB_ARG,
                          texture2d<uint, access::write> zt [[texture(0), raster_order_group(0)]]) {
    MEM_MAKE
    zt.write(uint4(conv_raw(in, c, m, hb), 0u, 0u, 1u), uint2(in.position.xy));
}
fragment LoadDepth fs_conv_depth(LoadOut in [[stage_in]], constant Conv &c [[buffer(0)]], MEM_ARGS, HB_ARG) {
    MEM_MAKE
    const uint v = conv_raw(in, c, m, hb);
    return {c.psm == 0x31u ? float(v & 0xFFFFFFu) / 16777216.0 : float(v & 0xFFFFu) / 65536.0};
}

// A CLUT snapshot (#82): the 512 entries in a 512 x 1 texture, as their raw GS values. Entry x: snap[x] says what (0 none in this draw, 1 the value snap[512 + x], 2 or 3 the
// 16-, 32- or 24-bit value (2, 3, 4) at GS address snap[512 + x] in src[2]); one draw per source.
fragment float4 fs_clut_snap(LoadOut in [[stage_in]], constant uint *snap [[buffer(5)]], MEM_ARGS) {
    MEM_MAKE
    const uint x = uint(in.position.x), tag = snap[x], arg = snap[512u + x];
    if (tag == 0u) discard_fragment();
    const uint v = tag == 1u ? arg : mem_read(m, 2u, arg & 0x3FFFFFu, tag == 2u ? 2u : 4u) & (tag == 4u ? 0xFFFFFFu : ~0u);
    return float4(rgba_bytes(v)) / 255.0;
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
    std::uint32_t fogcol, aref, fix, fbmsk, scanmsk, zmax;
    std::uint32_t texw, texh, minu, maxu, minv, maxv;
    float mx, my;
    // The discrete state for the ubershader (kUber), see the MSL's St.
    std::uint32_t prim, fpsm, atst, abcd, tfx, wms, wmt, ztst, flags;
    std::uint32_t blend;
    std::uint32_t mip;
    std::int32_t mipk;
    std::uint32_t sox, soy;
    std::uint32_t dimx_lo, dimx_hi;
};
static_assert(sizeof(DrawUniforms) == 148);

// The MSL's Src and View (#81, #82): where a draw's texels and CLUT come from.
struct SrcUniforms {
    std::uint32_t bp, bw, kind, w, h;
    float sx, sy;
    std::int32_t ox, oy;
};
struct ViewUniforms {
    SrcUniforms src[3];
    std::uint32_t pages[16];
    std::uint32_t tbp, tbw, tpsm, cpsm, csa, ta0, ta1, aem, tsrc, clut_addr;
    std::int32_t dx, dy;
};
static_assert(sizeof(ViewUniforms) == 220);

enum : std::uint32_t {
    kFlagIip = 1u << 0, kFlagFge = 1u << 1, kFlagAbe = 1u << 2, kFlagPabe = 1u << 3, kFlagColclamp = 1u << 4, kFlagAte = 1u << 5, kFlagFailDraw = 1u << 6,
    kFlagDate = 1u << 7, kFlagDatm = 1u << 8, kFlagFba = 1u << 9, kFlagZwrite = 1u << 10, kFlagRgbOnly = 1u << 11, kFlagTme = 1u << 12, kFlagTcc = 1u << 13,
    kFlagBilinear = 1u << 14, kFlagFst = 1u << 15, kFlagColorWrite = 1u << 16, kFlagEmuFixed = 1u << 17, kFlagSpritePoint = 1u << 18, kFlagNoSnap = 1u << 19,
    kFlagDitherGs = 1u << 20, kFlagGsTexels = 1u << 21, kFlagColor32 = 1u << 22,
};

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
    std::uint64_t dimx;   // DIMX when DTHE is set and the frame is CT16 / CT16S, else 0 (raster.cpp make_setup)
    int scax0, scax1, scay0, scay1, ofx, ofy;
    std::uint32_t fogcol;
    int scanmsk;
    // Texture (TEX0, TEX1, CLAMP, TEXA).
    std::uint32_t tbp, tbw, tpsm, tw, th, cpsm, csa, minu, maxu, minv, maxv, ta0, ta1;
    bool tcc, bilinear, aem;
    int tfx, wms, wmt;
    // Mipmaps, as the CPU renderer reads them (raster.cpp make_setup): MXL 0 is the base level only.
    std::uint32_t mxl, mmin, lshift;
    bool lcm;
    int k;
    std::uint32_t lvtbp[7], lvtbw[7];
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
    // A Z test that always passes with Z writes masked neither reads nor writes the Z buffer: the draw has none (#119). GT4's car select points ZBUF at the frame buffer
    // (Z32 over CT24 at bp 0) with ZTST ALWAYS and ZMSK, and kept the Z target's pages current for nothing: ~190 page conversions per frame, each a pass of its own.
    if (s.zte && s.ztst == 1 && s.zmsk) s.zte = false;
    s.a = static_cast<int>(c.alpha) & 3;
    s.b = static_cast<int>(c.alpha >> 2) & 3;
    s.c = static_cast<int>(c.alpha >> 4) & 3;
    s.d = static_cast<int>(c.alpha >> 6) & 3;
    s.fix = static_cast<std::uint32_t>(c.alpha >> 32) & 0xFFu;
    s.pabe = st.pabe & 1u;
    s.colclamp = st.colclamp & 1u;
    s.fba = c.fba & 1u;
    s.dimx = ((st.dthe & 1u) && (s.fpsm == PSMCT16 || s.fpsm == PSMCT16S)) ? st.dimx : 0u;
    s.scax0 = static_cast<int>(c.scissor & 0x7FFu);
    s.scax1 = static_cast<int>((c.scissor >> 16) & 0x7FFu);
    s.scay0 = static_cast<int>((c.scissor >> 32) & 0x7FFu);
    s.scay1 = static_cast<int>((c.scissor >> 48) & 0x7FFu);
    s.ofx = static_cast<int>(c.xyoffset & 0xFFFFu);
    s.ofy = static_cast<int>((c.xyoffset >> 32) & 0xFFFFu);
    s.fogcol = static_cast<std::uint32_t>(st.fogcol) & 0xFFFFFFu;
    s.scanmsk = static_cast<int>(st.scanmsk) & 3;
    s.tbp = static_cast<std::uint32_t>(c.tex0) & 0x3FFFu;
    s.tbw = static_cast<std::uint32_t>(c.tex0 >> 14) & 0x3Fu;
    s.tpsm = static_cast<std::uint32_t>(c.tex0 >> 20) & 0x3Fu;
    s.tw = std::min<std::uint32_t>(static_cast<std::uint32_t>(c.tex0 >> 26) & 0xFu, 10u);
    s.th = std::min<std::uint32_t>(static_cast<std::uint32_t>(c.tex0 >> 30) & 0xFu, 10u);
    s.tcc = (c.tex0 >> 34) & 1u;
    s.tfx = static_cast<int>(c.tex0 >> 35) & 3;
    s.cpsm = static_cast<std::uint32_t>(c.tex0 >> 51) & 0xFu;
    s.csa = static_cast<std::uint32_t>(c.tex0 >> 56) & 0x1Fu;
    s.bilinear = (c.tex1 >> 5) & 1u;
    {
        const std::uint32_t mxl = std::min<std::uint32_t>(static_cast<std::uint32_t>(c.tex1 >> 2) & 7u, 6u);
        s.mxl = (mxl && !((c.tex1 >> 9) & 1u)) ? mxl : 0u;
        s.mmin = static_cast<std::uint32_t>(c.tex1 >> 6) & 7u;
        s.lcm = c.tex1 & 1u;
        s.lshift = static_cast<std::uint32_t>(c.tex1 >> 19) & 3u;
        s.k = static_cast<int>(static_cast<std::int16_t>(static_cast<std::uint16_t>((c.tex1 >> 32) & 0xFFFu) << 4) >> 4);
        s.lvtbp[0] = s.tbp, s.lvtbw[0] = s.tbw;
        for (std::uint32_t n = 1; n <= s.mxl; ++n) {
            const std::uint64_t reg = n <= 3 ? c.miptbp1 : c.miptbp2;
            const std::uint32_t at = ((n - 1) % 3) * 20;
            s.lvtbp[n] = static_cast<std::uint32_t>(reg >> at) & 0x3FFFu;
            s.lvtbw[n] = static_cast<std::uint32_t>(reg >> (at + 14)) & 0x3Fu;
        }
    }
    s.wms = static_cast<int>(c.clamp) & 3;
    s.wmt = static_cast<int>(c.clamp >> 2) & 3;
    s.minu = static_cast<std::uint32_t>(c.clamp >> 4) & 0x3FFu;
    s.maxu = static_cast<std::uint32_t>(c.clamp >> 14) & 0x3FFu;
    s.minv = static_cast<std::uint32_t>(c.clamp >> 24) & 0x3FFu;
    s.maxv = static_cast<std::uint32_t>(c.clamp >> 34) & 0x3FFu;
    s.ta0 = static_cast<std::uint32_t>(st.texa) & 0xFFu;
    s.aem = (st.texa >> 15) & 1u;
    s.ta1 = static_cast<std::uint32_t>(st.texa >> 32) & 0xFFu;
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

// A frame pixel as a colour target holds it: frame_rgba, except CT24, whose alpha is GS memory's byte above the pixel (#81). A CT24 draw does not write it, so a 32-bit or
// indexed view of the target reads what GS memory has there; the shader reads the pixel's alpha as 0x80.
std::uint32_t target_rgba(std::uint32_t psm, std::uint32_t bp, std::uint32_t bw, std::uint32_t x, std::uint32_t y) {
    return psm == PSMCT24 ? read_pixel(PSMCT32, bp, bw, x, y) : frame_rgba(psm, bp, bw, x, y);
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
    bool tme = false, tcc = false, bilinear = false, fst = false, mip = false;
    std::uint32_t tfx = 0, wms = 0, wmt = 0;
    std::uint32_t tsrc = 0;  // where the texels come from (#81, #82): the MSL's kTsrc
    // The blend in the pipeline (dual-source, #71): the equation as a blend operation and two factors (0 zero, 1 one, 2 C, 3 1 - C), and the colour write mask (R, G, B, A bits).
    bool fixed = false;
    std::uint32_t bop = 0, bsf = 0, bdf = 0, wmask = 15;
    // The ubershader (#72): only what the pipeline state cannot take from the uniforms is in the key (z32 and depth: the attachments); everything else is zero.
    bool uber = false;

    std::uint64_t pack() const {
        std::uint64_t k = 0;
        int at = 0;
        const auto put = [&](std::uint64_t v, int bits) { k |= v << at; at += bits; };
        put(prim, 2), put(fpsm, 2), put(iip, 1), put(fge, 1), put(abe, 1), put(pabe, 1), put(colclamp, 1), put(ate, 1), put(atst, 3), put(fail_draw, 1);
        put(date, 1), put(datm, 1), put(fba, 1), put(abcd, 8), put(z32, 1), put(ztst, 2), put(zwrite, 1), put(rgb_only, 1), put(fetch, 1), put(depth, 1), put(color_write, 1);
        put(tme, 1), put(tcc, 1), put(bilinear, 1), put(fst, 1), put(tfx, 2), put(wms, 2), put(wmt, 2);
        put(fixed, 1), put(bop, 2), put(bsf, 2), put(bdf, 2), put(wmask, 4), put(uber, 1), put(mip, 1), put(tsrc, 3);
        return k;
    }

    // pack() undone, for the keys recorded in a past run (#62). The same fields in the same order.
    static PipeKey unpack(std::uint64_t k) {
        PipeKey p;
        int at = 0;
        const auto get = [&](int bits) { const std::uint64_t v = (k >> at) & ((1ull << bits) - 1); at += bits; return v; };
        const auto u = [&](std::uint32_t &f, int bits) { f = static_cast<std::uint32_t>(get(bits)); };
        const auto b = [&](bool &f) { f = get(1) != 0; };
        u(p.prim, 2), u(p.fpsm, 2), b(p.iip), b(p.fge), b(p.abe), b(p.pabe), b(p.colclamp), b(p.ate), u(p.atst, 3), b(p.fail_draw);
        b(p.date), b(p.datm), b(p.fba), u(p.abcd, 8), b(p.z32), u(p.ztst, 2), b(p.zwrite), b(p.rgb_only), b(p.fetch), b(p.depth), b(p.color_write);
        b(p.tme), b(p.tcc), b(p.bilinear), b(p.fst), u(p.tfx, 2), u(p.wms, 2), u(p.wmt, 2);
        b(p.fixed), u(p.bop, 2), u(p.bsf, 2), u(p.bdf, 2), u(p.wmask, 4), b(p.uber), b(p.mip), u(p.tsrc, 3);
        return p;
    }
};

// The layout of pack() in the recorded keys' file name (#62). Bump it whenever pack() changes: a file of keys packed another way is then not read
// (its keys would decode to pipelines no draw uses, compiled for nothing).
constexpr int kKeyLayout = 2;

using hwpages::PageSet;
using hwpages::kPages;

// A render target in the table (#80): a colour or Z buffer of the GS at (bp, bw, psm), as a texture at the scale.
//   pages   every page its w1 x h1 GS pixels cover in GS memory (read_pixel's layout);
//   valid   the pages whose current contents the texture holds: drawn here, or loaded from GS memory, and not written since by anything else (another target, an upload, a
//           local copy, a draw left to the CPU renderer). The rest of `pages` is loaded from GS memory before a draw touches it.
// The newest contents of a page are in `Draws::owner`: the target a draw last wrote it in (GS memory is behind it in a real run), or null when GS memory is current. A page owned by
// a target is valid in it and in no other. #81-#88 read this: sampling and CLUTs from owned pages, local copies and downloads of them, present and save states.
using BufferRef = id<MTLBuffer>;  // (Target has a member named `id`)
using TextureRef = id<MTLTexture>;

struct Target {
    id<MTLTexture> tex = nil;
    std::uint32_t w1 = 0, h1 = 0;  // size in GS pixels
    std::uint32_t id = 0;
    bool depth = false;
    std::uint32_t bp = 0, bw = 0, psm = 0;  // base block (FBP or ZBP in blocks), width in 64-pixel units, format
    PageSet pages, valid;
    std::uint64_t used = 0;  // the last frame a draw went into it
    bool bottom = false;     // its last draw was offset as the bottom field: XYOFFSET's OFY a half GS row or more past the whole row (#126)
    mutable std::uint32_t snaps = 0;     // CLUT snapshots made because it was about to be drawn over
    mutable std::uint32_t clut_reads = 0;  // CLUT loads that took entries from it: a small target drawn over between such loads is a palette scratch (#90, step 3)
    // (#105) A small target written back for a CPU read before: every frame command buffer that writes it copies its texture into a shared buffer as its last work (one per arena
    // slot), so the next write-back reads that copy instead of a GPU round trip.
    bool eager = false;
    struct Copy {
        BufferRef buf = nil;
        TextureRef tex = nil;  // the texture copied (a grown target has a new one)
        std::uint64_t seq = 0;     // the command buffer that copies it
    } copies[6];
};

// GS memory as 256-byte blocks (16384 of them), for the schedule's hazards (#90, step 3). A page set is too coarse there: the scene buffer and the palette scratch start at a base
// that is not a whole page, so every 64x32 tile spans two physical pages and neighbouring tiles share one. A tile's logical page is 32 whole blocks.
struct BlockSet {
    static constexpr std::uint32_t kBlocks = kPages * 32;
    std::uint64_t w[kBlocks / 64] = {};
    // f(word, mask) for the blocks [first, first + n), wrapping at the end of memory, a word at a time; f returns true to stop.
    template <typename F> static bool words(std::uint32_t first, std::uint32_t n, F f) {
        first %= kBlocks;
        while (n) {
            const std::uint32_t bit = first & 63u, take = std::min(n, 64u - bit);
            const std::uint64_t mask = (take == 64 ? ~0ull : (1ull << take) - 1) << bit;
            if (f(first >> 6, mask)) return true;
            n -= take, first = (first + take) % kBlocks;
        }
        return false;
    }
    void set_run(std::uint32_t first, std::uint32_t n) {
        words(first, n, [&](std::uint32_t i, std::uint64_t m) { w[i] |= m; return false; });
    }
    bool any_run(std::uint32_t first, std::uint32_t n) const {
        return words(first, n, [&](std::uint32_t i, std::uint64_t m) { return (w[i] & m) != 0; });
    }
    bool any() const {
        for (std::uint64_t v : w)
            if (v) return true;
        return false;
    }
};

// The blocks of the logical pages a pixel rectangle of a buffer touches, tested against a set or added to one. No set is built for a footprint: a BlockSet is 2 KB, and building,
// zeroing and OR-ing them per primitive was 11% of the drawing thread (#100).
bool rect_hits(const BlockSet &s, std::uint32_t psm, std::uint32_t bp, std::uint32_t bw, std::uint32_t x0, std::uint32_t y0, std::uint32_t x1, std::uint32_t y1) {
    if (x1 < x0 || y1 < y0) return false;
    bool hit = false;
    hwpages::each_logical(psm, bw, bp, x0, y0, x1, y1, [&](std::uint32_t logical, std::uint32_t) { hit = hit || s.any_run(bp + 32u * logical, 32); });
    return hit;
}

void rect_mark(BlockSet &s, std::uint32_t psm, std::uint32_t bp, std::uint32_t bw, std::uint32_t x0, std::uint32_t y0, std::uint32_t x1, std::uint32_t y1) {
    if (x1 < x0 || y1 < y0) return;
    hwpages::each_logical(psm, bw, bp, x0, y0, x1, y1, [&](std::uint32_t logical, std::uint32_t) { s.set_run(bp + 32u * logical, 32); });
}

// Whether any block of whole pages is in a set.
bool pages_hit(const BlockSet &s, const PageSet &pages) {
    bool hit = false;
    pages.each([&](std::uint32_t p) { hit = hit || s.any_run(p * 32u, 32); });
    return hit;
}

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
    // The texture as decoded for this draw (checked runs only), for the exact model.
    std::shared_ptr<const std::vector<std::uint32_t>> tex_pixels;
    std::uint32_t tex_w = 0, tex_h = 0;
    // The draw reads pages the GPU drew (#81: 1 its texture, 2 its own target's pages through a copy) or a CLUT loaded from them (#82): its pixels are also counted apart.
    int reads = 0;
    bool clut_drawn = false;
    std::string plan;  // where the texels and the CLUT came from, for the samples
    // A listed cause for a texture read from the targets: the texture's pages are pages the draw writes (in any target: the CPU renderer reads the pixels it wrote earlier in
    // the primitive, the GPU the pages as they were before it).
    bool loop = false;
};

struct Totals {
    std::uint64_t draws = 0, textured = 0, unsupported = 0, drawn = 0, checked = 0, fast = 0;  // fast: primitives of a run (#103)
    std::uint64_t by_prim[4] = {};
    std::uint64_t pixels = 0, changed = 0, any_diff = 0, noise = 0, defect = 0, defect_cover = 0, defect_rgb = 0, line_bad = 0, zlsb = 0;
    std::uint64_t line_z = 0, z_aliased = 0, z_pixels = 0, z_diff1 = 0, z_defect = 0, z_noise = 0, draws_bad = 0, draws_z_bad = 0;
    int worst = 0;
    std::uint32_t zworst = 0;
    double gpu_ms = 0.0;
    std::uint64_t pipelines = 0;
    // Pipelines (#72): the draws that used the ubershader because the key's specialised pipeline was not ready, the ones that used it, and the draws (and time) that had to wait for a
    // compile on the drawing thread (only the `sync` mode does that).
    std::uint64_t draws_uber = 0, draws_spec = 0, stalls = 0;
    double stall_ms = 0.0, uber_build_ms = 0.0;
    // The A/B check (compare mode): pixels and Z values that differ between the ubershader and the specialised pipeline of the same draw, by whether that pipeline blends in fixed function.
    std::uint64_t ab_draws = 0, ab_pixels = 0, ab_diff[2] = {}, ab_draws_diff[2] = {}, ab_z_diff = 0, ab_draws_z_diff = 0;
    int ab_worst[2] = {};
    // How many drawn primitives used each piece of state, so the report says what the check covered.
    std::uint64_t f_tex = 0, f_bilinear = 0, f_fst = 0, f_tcc = 0, f_tfx[4] = {}, f_wms[4] = {}, f_wmt[4] = {};
    // Mipmapped draws (#73): drawn, left to the CPU renderer (levels that are not an MTLTexture's), and against the CPU renderer's pixels (the exact model reads the base level only).
    std::uint64_t mip_draws = 0, mip_left = 0, mip_pixels = 0, mip_changed = 0, mip_over = 0, mip_aref = 0, mip_z_over = 0;
    int mip_worst = 0;
    // Texture time on the drawing thread (#74), in ns: building the key (hashing the pages), the CPU decode loops, and the upload (blit and wait); per frame as well.
    std::uint64_t tex_key_ns = 0, tex_loop_ns = 0, tex_up_ns = 0, tex_loop_px = 0;
    struct TexFrame { std::uint64_t frame, key_ns, loop_ns, up_ns, hits, misses, px; };
    std::vector<TexFrame> tex_frames;
    std::uint64_t repl_hashed = 0, repl_matched = 0, repl_draws = 0;  // #240: textures whose region was hashed, those that matched an entry, draws that read a replacement
    std::uint64_t tex_hits = 0, tex_misses = 0, tex_decode_us = 0, feedback = 0, uv_edge = 0, tex_bytes_max = 0, z_interp = 0, z_uv = 0, interp_edge = 0;
    std::map<std::uint32_t, std::uint64_t> by_tpsm;
    std::uint64_t f_abe = 0, f_pabe = 0, f_fog = 0, f_ate = 0, f_afail = 0, f_date = 0, f_mask = 0, f_z = 0, f_z32 = 0, f_zlt = 0, f_ct16 = 0, f_ct24 = 0, f_fba = 0, f_noclamp = 0, f_scanmsk = 0, f_flat = 0;
    // Colour draws by how they blend and mask (#71): the pipeline's blend, framebuffer fetch (and why), neither.
    std::uint64_t v_fixed = 0, v_fetch = 0, v_fetch_blend = 0, v_fetch_date = 0, v_fetch_mask = 0, v_plain = 0, v_wmask = 0, why[6] = {};
    std::map<std::uint64_t, std::uint64_t> mask_fetch;  // frame (format << 32 | FBMSK) of colour draws whose mask needs the destination
    // The target table (#80). Targets made, grown, dropped and the most alive at once; pages written by GPU draws, and the targets' valid pages those draws took from another
    // target; GS memory writes (host uploads, local copies, draws left to the CPU renderer) and the valid target pages they invalidated; pages loaded from GS memory into a
    // target before a draw (of which the newest contents were in another target: a conversion that #81 does on the GPU); local copies and downloads that read pages a target owns
    // (#83, #84); textured draws whose texture reads pages a target owns (#81).
    std::uint64_t t_made = 0, t_grown = 0, t_dropped = 0, t_max = 0, t_draw_pages = 0, t_taken = 0;
    std::uint64_t t_uploads = 0, t_upload_pages = 0, t_uploads_over = 0, t_copies = 0, t_copy_pages = 0, t_copies_over = 0, t_cpu_draws = 0, t_cpu_pages = 0, t_cpu_over = 0, t_invalidated = 0;
    std::uint64_t z_inpass = 0, z_compute = 0;  // Z32 page rectangles written inside a draw pass / by a compute dispatch (#92)
    std::uint64_t t_loads = 0, t_loaded = 0, t_loaded_other = 0, t_copies_from = 0, t_downloads = 0, t_downloads_from = 0, t_tex_from = 0;
    // Texture contents (#80): versions recomputed because a page changed, by kind (a content hash of pages that only GS memory wrote, or the write serial of pages a target drew).
    std::uint64_t v_hashes = 0, v_hash_pages = 0, v_serials = 0;
    // Pages written back from the targets into GS memory (#84, #88): for downloads and state saves (times, pages), the time in all; gs-replay --hw-states's comparisons with the
    // CPU renderer's memory (colour pixels exact / within after()'s tolerance / beyond, the worst channel; the same for Z).
    std::uint64_t b_downloads = 0, b_download_pages = 0, b_states = 0, b_state_pages = 0, b_ns = 0, b_compares = 0, b_compare_pages = 0, b_reads = 0, b_read_pages = 0, stale_reads = 0;
    std::uint64_t b_drained = 0, b_own_queue = 0, b_waited_writer = 0, b_writer_ns = 0, b_own_ns = 0, b_copies = 0, b_copy_bytes = 0, b_from_copy = 0, b_copy_waited = 0, b_dl_deferred = 0, b_dl_waited = 0;  // write-backs that waited for all recorded work, that read on their own queue, and of those that waited for the writer (#105)
    std::uint64_t b_px = 0, b_exact = 0, b_near = 0, b_far = 0, b_z_px = 0, b_z_exact = 0, b_z_near = 0, b_z_far = 0;
    int b_worst = 0;
    // --hw-check-targets: GS memory compared page by page with a shadow copy at every event (draw, transfer, vblank). Pages the reference changed, the ones no event marked
    // (MISSED), marked but unchanged, and the changed pages whose owner afterwards is not what the event says (a draw on the GPU: its target; anything else: GS memory, in no
    // target's valid set). Before each 1x draw, the target is read back over the rectangle where GS memory is current and compared with it exactly. Each texture cache hit is
    // decoded again and compared with the cached pixels (base level).
    std::uint64_t k_points = 0, k_changed = 0, k_missed = 0, k_over = 0, k_owner = 0, k_px = 0, k_px_bad = 0, k_draws_bad = 0, k_hits = 0, k_stale = 0;
    struct TableFrame { std::uint64_t frame, targets, draw_pages, uploads, uploads_over, invalidated, loaded, cpu_pages, hashes, serials, tex_from; };
    // Textures and CLUTs from pages the GPU drew (#81, #82). Textured draws by where their texels came from: read in place from one target (the same layout), read through GS
    // addresses from one or two targets, of them reading the target they draw into (through a copy of the region); CPU-decoded indices with the palette on the GPU; draws left to
    // the CPU renderer (mipmaps over drawn pages, more than two targets, pages no target covers). CLUT loads, how many took entries from a target, the snapshots made because the
    // target was about to be drawn over while its entries were live, and pages reseeded from GS memory in checked runs (each draw's input as the CPU renderer had it).
    std::uint64_t x_direct = 0, x_view = 0, x_view2 = 0, x_copy = 0, x_copy_px = 0, x_indexed = 0, x_left_mip = 0, x_left_many = 0, x_left_cover = 0, x_cover_back = 0, x_uv_box = 0, x_uv_merged = 0, x_self = 0;
    std::uint64_t x_z24_pages = 0, x_z24_tex = 0, x_z24_clut = 0, x_conv_pages = 0, x_conv_same = 0, x_conv_passes = 0, x_loop_px = 0, x_clut_bad = 0, x_cluts = 0, x_clut_from = 0, x_snaps = 0, x_seeded = 0, x_clut_seeded = 0;
    // How textures read from targets and page conversions were done, by a packed key (formats, depth flags, layout; see plan_texture, convert_pages), named at the report:
    // formatting a string per draw was 3% of the drawing thread (#100).
    std::unordered_map<std::uint32_t, std::uint64_t> x_kinds, x_conv_kinds;
    // The checked draws among them, counted apart: draws, pixels, pixels the CPU renderer changed, beyond the tolerance, of those not explained (DEFECTS), worst; by what they read.
    struct Reads { std::uint64_t draws = 0, pixels = 0, changed = 0, beyond = 0, defects = 0, z_defects = 0; int worst = 0; };
    Reads r_tex, r_self, r_clut;
    std::vector<TableFrame> table_frames;
};

struct Draws {
    id<MTLDevice> device = nil;
    id<MTLCommandQueue> queue = nil;
    id<MTLBuffer> ring = nil;
    id<MTLLibrary> lib = nil;
    Options options;
    // The vertical scale asked for at start, and whether the targets are at the field mode's (#126: up to twice that, in interlaced field mode above 1x).
    double base_y = 1.0;
    bool field_rows = false;
    // Specialised pipelines (#72): built on worker threads, looked up by the drawing thread. state: 0 building, 1 ready, 2 failed.
    struct Spec {
        id<MTLRenderPipelineState> pso = nil;
        int state = 0;
        double ms = 0.0;
        bool archive_hit = false;
    };
    std::mutex spec_mutex;
    std::unordered_map<std::uint64_t, Spec> specs;
    dispatch_group_t building = nullptr;
    dispatch_queue_t build_queue = nullptr;
    id<MTLRenderPipelineState> uber[3] = {nil, nil, nil};  // by depth kind: none, Depth32Float, Z32 (an integer texture)
    struct Seen {
        PipeKey key;
        std::uint64_t draws = 0;
    };
    std::map<std::uint64_t, Seen> seen;  // the keys of the drawn primitives, for the precompile (#62)
    // The recorded keys (#62, Options::keys): every specialised key a game run asked for, in Caches/GT4/hw-keys-v<kKeyLayout>.txt, kept across runs and across shader
    // changes. A game run builds them all at start on worker threads, so a new archive (a changed MSL source) is filled before the draws that need it, not while they wait.
    NSURL *keys_url = nil;
    std::unordered_set<std::uint64_t> keys_known;  // in the file, under spec_mutex
    dispatch_group_t prebuilding = nullptr;
    std::size_t prebuild_count = 0;
    std::chrono::steady_clock::time_point prebuild_t0;
    std::atomic<std::int64_t> prebuild_us{0};  // from prebuild_t0 to the end of the last build done so far
    // Set by save_archive at a run's end: builds not started yet are skipped (their keys stay recorded, the next run builds them), the ones in flight are waited for.
    std::atomic<bool> closing{false};
    id<MTLBinaryArchive> archive = nil;
    NSURL *archive_url = nil;
    std::mutex archive_mutex;
    std::atomic<int> archive_added{0};
    int archive_saved = 0;  // archive_added when the archive was last written, under archive_mutex
    std::atomic<int> archive_hits{0};
    std::map<int, id<MTLDepthStencilState>> depth_states;
    std::unordered_map<std::uint64_t, Target> colors, depths;
    // Every target, colours then depths in map order (each_target): walking the two maps' nodes per drawn primitive was most of `drawn`'s 4% (#100). Rebuilt when a target is
    // made or dropped (the maps' nodes do not move).
    std::vector<Target *> all;
    bool all_stale = true;
    // The page table (#80): the target that holds each page's newest contents (null: GS memory), the serial of each page's last write, the clock those serials come from.
    Target *owner[kPages] = {};
    std::uint64_t serial[kPages] = {};
    std::uint64_t clock = 0;
    // Pages a target owns whose GS memory copy is current too: written back at 1x for a download or a state save (#84, #88). The owner keeps them (its texture holds them at
    // the scale); the next write anywhere takes them out of this set.
    PageSet synced;
    const char *why_read = "";  // what the write-back for a CPU read is for (PS2_HW_STALE's log)
    id<MTLBuffer> back_pages = nil;  // the write-back's staging buffer
    std::uint32_t next_target = 1;
    bool drew = false;  // the current primitive was drawn on the GPU (its pages are marked as the targets')
    // The contents of the pages one texture level reads, keyed by (format, base, width, size): `seen` is the newest serial of its pages when `version` was taken.
    struct Source {
        PageSet pages;
        std::uint64_t seen = ~0ull, version = 0;
        bool drawn = false;  // a target owned one of its pages then
    };
    std::unordered_map<std::uint64_t, Source> sources;
    // The CLUT entries a texture reads (16 at CSA for T4, 256 for T8) and their hash, re-hashed only when they differ.
    struct ClutSlot {
        bool ok = false;
        std::uint32_t e[256];
        std::uint64_t hash = 0;
    };
    ClutSlot clut_slots[17];
    // Loading pages of GS memory into a target (#80): pipelines by attachment (colour, the integer Z of Z32, Depth32Float), the 1x staging texture of each, the staging buffer.
    id<MTLRenderPipelineState> load_pso[3] = {nil, nil, nil};
    id<MTLBuffer> load_buf = nil;
    // --hw-check-targets: GS memory as of the last check, the pages marked since, which of them by a GPU draw and into which target.
    std::vector<std::uint8_t> shadow;
    PageSet marked, marked_gpu;
    Target *expect[kPages] = {};
    std::string event;
    struct TexEntry {
        id<MTLTexture> tex = nil;
        std::shared_ptr<const std::vector<std::uint32_t>> pixels;
        std::uint32_t w = 0, h = 0;
        std::uint32_t max_alpha = 0;  // the largest texel alpha, to know whether As can pass 0x80 (a fixed-function blend needs C <= 1)
        const hwreplace::Replacement *repl = nullptr;  // #240: the replacement whose keys this texture has; drawn with it (kTsrc 5) once its file is loaded
    };
    std::unordered_map<std::uint64_t, TexEntry> textures;
    std::size_t texture_bytes = 0;
    id<MTLTexture> dummy_tex = nil;
    // #81, #82: the swizzle tables and their inverses (the MSL's kT* and kI*), on both sides; dummies for the unused source bindings; a copy of a region of a target that a
    // draw reads and writes (by pixel format: RGBA8Unorm, R32Uint, Depth32Float).
    id<MTLBuffer> tables = nil;
    id<MTLBuffer> no_clut = nil;  // 2 KB of zeros: the CLUT of a batch that reads no palette, bound instead of copied into the command stream per draw call (#100)
    std::vector<std::uint32_t> host_tables;
    id<MTLTexture> dummy_f = nil, dummy_d = nil;
    id<MTLTexture> copies[3] = {nil, nil, nil};
    // The CLUT as the GS holds it (#82), entry by entry: the value (loaded from GS memory) or the GS address it was loaded from in a source (a target's texture, or a snapshot).
    // Entries keep their source until the next load over them; a source is drawn over (before_write) only after its live entries were copied into a snapshot.
    struct ClutSrc {
        id<MTLTexture> tex = nil;
        std::uint32_t bp = 0, bw = 0, kind = 0;
        std::int32_t ox = 0, oy = 0;  // as Src::ox / oy: negative for a slot of the scratch atlas (the source's pixel (0, 0) is at (-ox, -oy) in the texture)
    };
    struct ClutEntry {
        int src = -1;           // -1: v is the value
        std::uint32_t v = 0;    // value, or GS byte address
        bool half = false;      // a 16-bit entry (CPSM CT16/CT16S)
        bool rgb = false;       // a 24-bit entry (CPSM CT24, as read_pixel reads it)
    };
    std::vector<ClutSrc> clut_srcs;
    std::vector<int> clut_map;       // compact_clut's scratch (no allocation per CLUT load, #100)
    bool clut_compact = true;        // clut_srcs is as compact_clut leaves it (no unused source, numbered in entry order): compacting again would change nothing
    std::vector<ClutSrc> clut_kept;
    ClutEntry clut[512];
    std::uint32_t clut_values[512] = {};   // the values of the value entries (for the CPU decode and its key)
    // CLUT loads' entry lists by TEX0 / TEXCLUT (#104): the slots, GS addresses and pages of a load depend on its registers only, and the race repeats ~1600 loads per frame
    // over a few dozen keys. Direct-mapped, the full key compared.
    struct ClutPlan {
        std::uint64_t key = ~0ull;
        std::uint32_t n = 0;
        std::uint16_t slot[256];
        std::uint32_t a[256];
        PageSet pages;
    };
    std::array<ClutPlan, 64> clut_plans;
    id<MTLRenderPipelineState> snap_pso = nil;
    id<MTLRenderPipelineState> load_pso_d = nil, conv_pso_d = nil;  // the colour kinds inside a draw pass that has a depth attachment (#86)
    id<MTLRenderPipelineState> load_pso_z = nil, conv_pso_z = nil;  // the depth kind inside a draw pass (a colour attachment with no write)
    id<MTLTexture> hint_depth = nil, hint_color = nil;                                // the depth attachment of the draw being prepared, so that its page loads join its pass
    id<MTLRenderPipelineState> conv_pso[3] = {nil, nil, nil};  // converting pages from another target (#81), by attachment like load_pso
    id<MTLBuffer> stage = nil, stage_z = nil, back = nil, back_z = nil;
    Pending pending;
    Totals totals;
    std::FILE *tsv = nullptr;
    std::uint64_t frame = 0;
    std::vector<std::string> worst_lines;
    // The first few draws beyond the tolerance, to read the causes from.
    std::vector<std::string> samples;
    std::vector<std::string> table_samples;  // the first findings of --hw-check-targets
    bool failed = false;
    // Frame recording (#86): the work of a frame goes into one command buffer, committed at vblank (or earlier when the CPU needs a result) and never waited for. Consecutive draws
    // into the same colour and depth attachments share one render pass. CPU-written staging (texture uploads, pages loaded from GS memory) comes from an arena per
    // command buffer in flight, so the CPU never overwrites bytes the GPU has yet to read.
    id<MTLCommandBuffer> rec_cb = nil;
    id<MTLRenderCommandEncoder> rec_enc = nil;
    id<MTLBlitCommandEncoder> rec_blit = nil;
    // Texture uploads (#95) go to a command buffer of their own, committed ahead of the frame's: a texture is made once under its key and never written again, so nothing orders its
    // copy against the pass sequence, and it no longer ends the draw pass that is open.
    id<MTLCommandBuffer> up_cb = nil;
    id<MTLBlitCommandEncoder> up_blit = nil;
    bool no_up_cb = false;  // PS2_HW_NO_UPCB=1: uploads back in the pass sequence (blit_enc)
    bool replace = false;   // #240: PS2_HW_REPLACE=<folder> has a manifest (PS2_HW_NO_REPLACE=1 off)
    std::vector<std::uint8_t> repl_indices;  // #240: a region's indices, reused
    id<MTLComputeCommandEncoder> rec_comp = nil;  // page loads of the integer Z (#92)
    id<MTLComputePipelineState> load_cs = nil;
    id<MTLRenderPipelineState> load_pso_zi = nil;  // Z32 pages written from a fragment inside a draw pass (#92)
    id<MTLRenderPipelineState> conv_pso_zi = nil;  // ... converted from another target there (#101)
    bool hint_atlas = false;                       // the draw being prepared goes into a slot of the atlas: its fragment positions are not target pixels
    std::vector<std::function<void()>> tail;  // work for the end of the settle in progress (#92)
    // The last item of `tail` when it is a conversion pass over the rectangles the strips' pass cannot reach (#111): the next such conversion into the same texture joins it, so a
    // settle writes them all in one pass instead of one pass each (119 per frame in the grid).
    std::shared_ptr<void> tail_conv;
    id<MTLTexture> tail_conv_tex = nil;
    std::size_t tail_conv_idx = 0;
    bool defer_z = false;                          // preparing a strip: Z32 pages it needs are loaded with its work, in its pass (#92)
    id<MTLTexture> rec_color = nil, rec_depth = nil;  // the attachments of rec_enc when it is a draw pass (nil for the other passes)
    dispatch_semaphore_t inflight = nullptr;
    // Command buffers in flight, each with an arena of its own (#99: early commits make more of them per frame). 12 instead of 6 gave the same fps in the windowed grid
    // (52.6 against 52.7, three interleaved rounds, +20 MB; needs `Target::copies` to match): the semaphore wait is a GPU that is behind, not a shallow queue (#61).
    static constexpr int kSlots = 6;
    static_assert(kSlots == sizeof(Target::copies) / sizeof(Target::copies[0]));
    id<MTLBuffer> arena[kSlots] = {};
    std::size_t arena_off = 0;
    unsigned slot = 0;
    // Per-encoder GPU timestamps (#94, PS2_HW_ETIME=1): every encoder of the frame's command buffers samples the GPU clock at the stage boundaries (start of vertex, end of fragment for
    // render passes; start and end of the encoder for compute and blit), the completion handler resolves them, and the report splits the frame by encoder kind and by pass key.
    struct ETime {
        static constexpr std::size_t kCap = 1024;  // encoders sampled per command buffer: four samples each, a sample buffer is at most 32 KB
        enum Kind : std::uint8_t { Draw, Pass, Compute, Blit };
        struct Enc { Kind kind; std::string key; };
        struct Rec { Kind kind; std::string key; std::uint64_t t[4]; };  // start of vertex, end of vertex, start of fragment, end of fragment (compute and blit: start, -, -, end)
        struct Cb { std::uint64_t no; double cb_ms; std::uint64_t t0, t1; std::size_t encoders; };
        bool on = false;
        id<MTLCounterSampleBuffer> buf[kSlots] = {};  // by arena slot
        std::vector<Enc> encs[kSlots];                              // the encoders recorded in the slot's command buffer, in sample order
        std::unordered_map<std::uint64_t, std::vector<Rec>> frames;  // by frame_no, filled by completion handlers (under rec_mutex)
        std::vector<Cb> cbs;
        std::uint64_t cpu0 = 0, gpu0 = 0;
        std::uint64_t unsampled = 0;
    } et;
    std::uint64_t frame_no = 0;  // counts vblanks, the key of the per-frame records below
    struct FrameRec { std::uint64_t no = 0, draw_passes = 0, other_passes = 0, blits = 0, draws = 0, cbs = 0, calls = 0, draw_ld = 0, draw_st = 0, other_ld = 0, other_st = 0; double gpu_ms = 0.0; };  // *_ld, *_st: bytes of attachments loaded / stored by the passes (#92)
    FrameRec cur{};
    // (#99) Draw calls recorded since the last commit, and how many make an early commit (0: only vblank, a wait or a full arena commits): the GPU starts on a frame's work
    // while the CPU still encodes the rest, so a wait for a readback finds little left to run.
    // Committing at the next pass break instead of in the middle of a pass was tried (#109): passes 97.6 -> 77.6 per frame in the grid, command buffers 31 -> 14, but GPU busy 13.8 -> 14.1 ms
    // (grid) and 12.1 -> 16.2 ms (race), first start to last end 22.7 -> 23.9 and 20.1 -> 26.2 ms: the early, small command buffers are what keeps the GPU fed. Not kept.
    // Tried in the windowed grid (2.5x, two interleaved rounds, mean fps): 40 gives 49.5 / 53.1, 120 gives 52.5 / 51.8 (within the noise), 0 gives 42.9 / 42.7 (worse). Keep 40.
    // Headless GPU busy falls as commits get more frequent, but through the GPU's clock, not less work (#237, Tokyo R246 at 2.5x with pairs in groups: 40 / 24 / 16 give
    // 8.7 / 7.6 / 6.5 ms busy in 34 / 54 / 74 command buffers, and the colour-only scene passes, the same work in all three, 2.66 / 2.20 / 1.75 ms of fragment time). Kept 40.
    std::uint64_t since_commit = 0, early_calls = 40;
    // Write-backs that wait only for what they read (#105). Each frame command buffer has a number (`cb_seq` is the open one's, or the last one's when none is open); `wrote_at`
    // keeps, per texture, the number of the last command buffer that recorded a write into it (render passes, compute, blits into targets). A write-back of a target written in
    // a committed buffer waits for that buffer only, and reads on `back_queue`: the work queued after it keeps running. Buffers kSlots behind the open one are complete (the
    // in-flight semaphore), so an entry older than that needs no wait and is pruned.
    std::uint64_t cb_seq = 0;
    std::deque<std::pair<std::uint64_t, id<MTLCommandBuffer>>> recent;  // committed frame command buffers, the newest kSlots
    std::unordered_map<const void *, std::uint64_t> wrote_at;
    id<MTLCommandQueue> back_queue = nil;
    // A download's pages (#105): noted at TRXDIR (dl_src), then written back (download_now) or copied on the GPU for a later read (download_defer: dl_buf, made in dl_seq).
    PageSet dl_src;
    struct DlPiece {
        std::uint32_t psm, bp, bw, x0, y0, x1, y1, X0, Y0, W, tw, th;
        bool depth, ct24;
        std::size_t at;
        std::uint32_t page;
    };
    std::vector<DlPiece> dl_pieces;
    id<MTLBuffer> dl_buf = nil;
    std::uint64_t dl_seq = 0;
    std::vector<std::uint8_t> dl_save;  // GS memory's pages while the copy stands in for them
    std::map<std::string, std::pair<std::uint64_t, std::uint64_t>> traffic;  // (#92) pass label, size and attachment kind -> passes, bytes loaded + stored
    std::uint64_t brk[6] = {};  // draw passes ended by: another colour target, a depth attachment change, a blit (upload, region copy, clear copy), another pass (snapshot, page kinds), a submit
    const char *blit_why = "blit";
    std::vector<FrameRec> frame_recs;
    // The pending batch (#91): consecutive primitives with the same state are one draw call. Everything else that records GPU work flushes it first (`flush_batch`).
    struct Batch {
        id<MTLTexture> color = nil, depth = nil, zsrc = nil, tex = nil;
        __strong id<MTLTexture> srcs[3] = {nil, nil, nil};
        id<MTLRenderPipelineState> pso = nil;
        id<MTLDepthStencilState> dstate = nil;
        ViewUniforms view{};
        // The CLUT bytes (an indexed texture's palette, values or GS addresses), valid only with has_clut: other batches bind zeros. Left uninitialised, and the batch is reused in
        // place (flush_batch), because zeroing, copying and comparing 2 KB per primitive was ~5% of the drawing thread (#100).
        bool has_clut = false;
        std::uint32_t clut_lo = 0, clut_n = 0;  // the entries that are the batch's (TexPlan); the others are stale and never read
        std::uint32_t clut[512];
        DrawUniforms v{};
        double mgx = 0, mgy = 0;
        std::uint32_t sc[4] = {};
        std::uint32_t per = 0;  // GS vertices per primitive
        std::uint32_t vcount = 0;  // draw vertices per primitive
        std::uint32_t prims = 0;
        std::vector<HwVertex> verts;
        // Schedule (#90, step 3). A draw into a slot of the scratch atlas has the atlas as `color` and the slot's origin here (scaled pixels, added to the viewport and scissor);
        // the viewport's size stays the target's (vw x vh). `defer` batches wait in `deferred` for the pass over their target.
        std::int32_t ox = 0, oy = 0;
        double vw = 0, vh = 0;
        bool defer = false;
        // A primitive whose failed alpha test still writes (AFAIL, #124) is two draws: the pass variant, then the fail variant. A batch of them (`two`) keeps the fail variant's
        // pipeline, depth state and uniforms here and records both draws primitive by primitive, so every pixel sees the writes in the order of one draw call per variant.
        bool two = false;
        id<MTLRenderPipelineState> pso2 = nil;
        id<MTLDepthStencilState> dstate2 = nil;
        DrawUniforms v2{};
    } batch;
    bool recording = false;  // flush_batch is recording `batch` in place
    // A run of primitives with one GS setup (#103): most primitives (88% in the race) differ from the one before only in their vertices. After a primitive took the full path
    // with nothing that depends on its vertices beyond its rectangle, the next one with the same setup (gs.cpp's g_setup_generation) and nothing else in between (`epoch`) only
    // checks what its vertices change (rectangle, pages, the alpha bound of a fixed-function blend) and appends them to the batch. Cleared by flush_batch and every other event.
    struct Run {
        bool live = false;
        std::uint32_t setup = 0;
        std::uint64_t epoch = 0;
        Cfg c{};
        Target *color = nullptr, *zt = nullptr;
        int nverts = 0;
        bool sched = false, zwrite = false, atlas = false;  // atlas: draws of the palette scratch into its atlas slot (#90)
        PageSet cpages, zpages, tex;  // pages the run drew into its colour and Z targets; every page its texture reads (all levels)
        bool alpha_key = false, fixed = false;  // the fixed-function blend depends on the vertices' alpha (alpha_bound), and what it was
        std::uint32_t tex_alpha = 0;
    } run;
    std::uint64_t epoch = 0;  // bumped by every hwdraw event other than a primitive the Metal path drew
    // The palette scratch atlas and the deferred strips (#90, step 3). The colour-tile loop draws, per tile, a 64x32 palette scratch (48 sprites reading the scene tile through a
    // palette), loads 8 CLUTs from it and draws 8 strips into the scene tile with them. Every tile's scratch goes to its own slot of one atlas texture, so that the CLUT entries
    // never need a snapshot and consecutive tiles' scratch draws are one render pass; the strips (and the conversions of the pages they draw into) wait in `deferred` and are
    // recorded together afterwards, in the order of the stream, in one pass over the scene. Anything that touches what the waiting work reads or writes records it first (`settle`).
    struct Atlas {
        bool enabled = true;
        id<MTLTexture> tex = nil;
        std::uint32_t slot_w = 0, slot_h = 0, cols = 0, rows = 0;  // a slot is the scratch's 64 x 32 GS pixels at the scale
        std::uint32_t cur = 0;                                     // the current slot
        std::uint32_t tid = 0;                                     // Target::id of the target drawn into the atlas (0: none)
        Target *target = nullptr;                                  // valid between a draw and the next vblank
        bool slot_valid = false, slot_read = false;                // a slot is current; its palettes were loaded from it
        PageSet dirty;                                             // pages whose newest contents are in the atlas, not in the target's texture
        std::uint64_t cov[32] = {};                                // GS pixels of the current slot written by a draw that overwrote them whole (a row per word, bit x)
        std::uint32_t cov_n = 0;
        std::uint64_t epochs = 0, slots = 0, wraps = 0, strips = 0, convs = 0, settles = 0, uncovered = 0, copy_backs = 0, ineligible = 0;
        std::map<std::string, std::uint64_t> why;                  // settles by reason
    } atlas;
    // GT4's colour-tile loop as one pass at the scale (#128, the code before before()). The first tile of a run is drawn as usual and recorded; tone_prove() then checks, pixel
    // by pixel with the CPU renderer's sprite rules, that every scene pixel of that tile ends up with each colour channel k = sum over its bytes j of
    // min(255, pal[byte j].k * W[j].k >> 7), clamped (or wrapped) as the scratch sprites' blend does: W[j] is the vertex colour of the scratch sprites that read byte j. The
    // race's loop has W = 0x80 on the diagonal (R' = pal[R].r, G' = pal[G].g, B' = pal[B].b); the License tests mix the three bytes (#247; the result screen's grey replay
    // has the luma weights 0x26, 0x4B, 0x0E in every channel). The tiles after it are only compared with it, event by event (the texture base one page on, the strips moved
    // by that page), and are not drawn: when the run ends, fs_tone does the mix on every target pixel of their pages, and the last tile's palette scratch and CLUT loads are
    // drawn again so that the scratch and the CLUT are left as the loop leaves them. PS2_HW_NO_TONE=1 draws the loop tile by tile.
    struct Tone {
        bool on = false;
        enum class Phase { Idle, Record, Run } phase = Phase::Idle;
        enum class Kind : std::uint8_t { Scratch, Load, Strip };
        struct Regs {
            std::uint64_t g[10];  // the registers decode() reads outside the drawing context
            std::uint64_t c[12];  // the drawing context's (TEX2 left out: it is part of TEX0)
        };
        struct Item {
            Kind kind = Kind::Load;
            std::uint64_t tex0 = 0, texclut = 0, key = 0;  // a CLUT load (key: its ClutPlan key)
            Regs regs{};
            Cfg c{};
            Vertex v[2]{};
        };
        std::vector<Item> items;              // the first tile's events: scratch sprites, then CLUT loads from the scratch and strips
        bool strip_seen = false;
        PageSet scratch_pages;                // what the scratch sprites of the first tile write
        std::uint32_t pal[256] = {};          // the palette the scratch sprites read (CT32 values)
        std::uint32_t mix[4] = {};            // fs_tone's weights: W[j] (r | g << 8 | b << 16) of the scratch sprites that read scene byte j; mix[3] = 1: the sums wrap (COLCLAMP 0)
        bool pal_known = false;               // a palette load was seen and checked: later ones with its key load the same values
        std::uint64_t pal_key = 0, pal_tex0 = 0, pal_texclut = 0;
        std::uint32_t s_fbp = 0, s_fbw = 0, t_fbp = 0, t_fbw = 0, tbp0 = 0;  // scratch, scene, the first tile's texture base
        int tx0 = 0, ty0 = 0;                 // the first tile's origin in the scene, GS pixels
        struct Tile {
            std::uint32_t tbp = 0;
            int tx = 0, ty = 0;
        };
        std::size_t pos = 0;                  // events of the tile in progress
        bool pre = false;                     // the palette load before the tile in progress was taken
        Tile cur;
        std::vector<Tile> tiles;              // complete tiles the pass has yet to do
        std::vector<std::uint8_t> taken;      // by tile index (ty / 32) * fbw + tx / 64: no tile twice in a run
        Target *target = nullptr;             // the scene's colour target, which owns every tile's pages
        PageSet pages;                        // the tiles' pages
        std::uint64_t reject_frame = ~0ull;   // a first tile failed the proof in this frame: no other attempt until the next
        id<MTLRenderPipelineState> pso = nil;
        std::uint64_t runs = 0, done = 0, passes = 0, rejects = 0, breaks = 0, replayed = 0, lost = 0, events = 0;
        std::map<std::string, std::uint64_t> why;  // proofs that failed, by reason
    } tone;
    std::vector<std::function<void()>> deferred;                   // work that records GPU work, in stream order
    BlockSet def_w, def_r, def_cw;                                 // what the deferred work writes and reads (blocks); def_cw: pages converted into def_cw_tex
    id<MTLTexture> def_cw_tex = nil;
    bool defer_ctx = false;                                        // preparing a draw whose work will be deferred: conversions into its target are deferred too
    bool to_atlas = false;                                         // preparing a draw that renders into a slot of the atlas: its attachment is the atlas, not its target's texture
    std::uint64_t brk_calls = 0;
    // PS2_HW_BATCHES=1 (#237): what ended each batch (one draw call), by reason. A primitive whose state differs from the batch counts the first field that differs
    // ("state: first ..."), "state: only ..." when no other one does, and the whole set; any other event that records GPU work counts its own reason.
    std::map<std::string, std::uint64_t> flushes;
    std::vector<std::uint32_t> pair_ends;  // record_batch's groups of a two-variant batch (#237), kept to reuse its storage
    std::mutex rec_mutex;
    std::unordered_map<std::uint64_t, double> gpu_by_frame;  // written by completion handlers
    std::unordered_map<std::uint64_t, std::vector<std::pair<double, double>>> gpu_iv;  // (#95) GPUStartTime / GPUEndTime of each command buffer of a frame; the frame's GPU time is their union
    bool async_failed = false;
};

Draws *g = nullptr;

id<MTLBuffer> scratch(__strong id<MTLBuffer> &buf, std::size_t bytes) {
    if (!buf || buf.length < bytes) buf = [g->device newBufferWithLength:std::max<std::size_t>(bytes, 1 << 20) options:MTLResourceStorageModeShared];
    return buf;
}

// ---- Frame recording (#86) ----
constexpr std::size_t kArenaBytes = 48u << 20;
void flush_batch(const char *why = "other");
void settle(const char *why);

void end_encoders() {
    Draws &D = *g;
    if (D.rec_enc) [D.rec_enc endEncoding], D.rec_enc = nil;
    if (D.rec_blit) [D.rec_blit endEncoding], D.rec_blit = nil;
    if (D.rec_comp) [D.rec_comp endEncoding], D.rec_comp = nil;
    D.rec_color = nil, D.rec_depth = nil;
}

// PS2_HW_WAITS=1: every wait of the drawing thread on a command buffer (and on the in-flight semaphore), counted by reason with its wall time (#99).
struct WaitStat {
    std::uint64_t n = 0, ns = 0, own_ns = 0, wb_ns = 0;
    double gpu_ms = 0;
};
const bool g_trace_waits = std::getenv("PS2_HW_WAITS") != nullptr;
// PS2_HW_BATCHES=1 (#237): what ends the batches (draw calls) of a game run, printed at exit (Draws::flushes).
const bool g_batch_census = std::getenv("PS2_HW_BATCHES") != nullptr;
std::map<std::string, WaitStat> g_wait_stats;
std::string g_wait_reason;
double g_wait_frame_ms = 0;
std::uint64_t g_wait_frame_n = 0;
std::vector<std::pair<double, std::uint64_t>> g_wait_per_frame;
// Running totals in microseconds for the speed line (`wait_totals`), read from another thread.
std::atomic<std::uint64_t> g_wait_total_us{0}, g_sema_total_us{0};
void add_wait(double ms) {
    g_wait_frame_ms += ms;
    g_wait_total_us.fetch_add(static_cast<std::uint64_t>(ms * 1000.0), std::memory_order_relaxed);
}

// The frame's command buffer; starting one waits for the one that used the same arena slot three buffers ago.
id<MTLCommandBuffer> cmd() {
    Draws &D = *g;
    if (!D.rec_cb) {
        if (g_trace_waits) {
            const auto t0 = std::chrono::steady_clock::now();
            dispatch_semaphore_wait(D.inflight, DISPATCH_TIME_FOREVER);
            WaitStat &w = g_wait_stats["semaphore: 3 command buffers in flight"];
            ++w.n;
            w.ns += std::chrono::duration_cast<std::chrono::nanoseconds>(std::chrono::steady_clock::now() - t0).count();
            const double waited_ms = std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - t0).count();
            add_wait(waited_ms);
            g_sema_total_us.fetch_add(static_cast<std::uint64_t>(waited_ms * 1000.0), std::memory_order_relaxed);
        } else {
            dispatch_semaphore_wait(D.inflight, DISPATCH_TIME_FOREVER);
        }
        D.slot = (D.slot + 1) % Draws::kSlots;
        D.arena_off = 0;
        D.rec_cb = [D.queue commandBuffer];
        D.rec_cb.label = @"GS frame";
        ++D.cb_seq;
        D.et.encs[D.slot].clear();
        ++D.cur.cbs;
    }
    return D.rec_cb;
}

// ---- Per-encoder timestamps (#94) ----
// Reserves four samples (vertex start and end, fragment start and end) for the encoder about to be made in the current command buffer; -1 when sampling is off or the buffer is full.
int et_next(Draws::ETime::Kind kind, std::string key) {
    Draws &D = *g;
    if (!D.et.on) return -1;
    auto &v = D.et.encs[D.slot];
    if (v.size() >= Draws::ETime::kCap) return ++D.et.unsampled, -1;
    v.push_back({kind, std::move(key)});
    return static_cast<int>((v.size() - 1) * 4);
}

void et_render(MTLRenderPassDescriptor *pass, Draws::ETime::Kind kind, std::string key) {
    const int i = et_next(kind, std::move(key));
    if (i < 0) return;
    MTLRenderPassSampleBufferAttachmentDescriptor *a = pass.sampleBufferAttachments[0];
    a.sampleBuffer = g->et.buf[g->slot];
    a.startOfVertexSampleIndex = static_cast<NSUInteger>(i);
    a.endOfVertexSampleIndex = static_cast<NSUInteger>(i + 1);
    a.startOfFragmentSampleIndex = static_cast<NSUInteger>(i + 2);
    a.endOfFragmentSampleIndex = static_cast<NSUInteger>(i + 3);
}

void eager_copies();

// Commits what is recorded. `wait_done`: the CPU needs the results.
void submit(bool wait_done) {
    Draws &D = *g;
    flush_batch("submit");
    D.brk[4] += D.rec_color != nil;
    end_encoders();
    D.since_commit = 0;
    if (D.up_cb) {
        // Ahead of the frame's own command buffer: the queue runs them in commit order.
        if (D.up_blit) [D.up_blit endEncoding], D.up_blit = nil;
        id<MTLCommandBuffer> ucb = D.up_cb;
        D.up_cb = nil;
        Draws *d = &D;
        const std::uint64_t uno = D.frame_no;
        [ucb addCompletedHandler:^(id<MTLCommandBuffer> b) {
            std::lock_guard<std::mutex> lock(d->rec_mutex);
            if (b.GPUEndTime > b.GPUStartTime) d->gpu_iv[uno].push_back({b.GPUStartTime * 1000.0, b.GPUEndTime * 1000.0});
            if (b.status == MTLCommandBufferStatusError) {
                std::fprintf(stderr, "[hw] upload command buffer: %s\n", b.error.localizedDescription.UTF8String);
                d->async_failed = true;
            }
        }];
        [ucb commit];
    }
    if (!D.rec_cb) return;
    eager_copies();
    id<MTLCommandBuffer> cb = D.rec_cb;
    D.rec_cb = nil;
    Draws *d = &D;
    const std::uint64_t no = D.frame_no;
    std::vector<Draws::ETime::Enc> encs;
    id<MTLCounterSampleBuffer> sbuf = nil;
    if (D.et.on) encs = std::move(D.et.encs[D.slot]), D.et.encs[D.slot].clear(), sbuf = D.et.buf[D.slot];
    [cb addCompletedHandler:^(id<MTLCommandBuffer> b) {
        {
            std::lock_guard<std::mutex> lock(d->rec_mutex);
            const double ms = (b.GPUEndTime - b.GPUStartTime) * 1000.0;
            if (ms > 0) d->gpu_by_frame[no] += ms, d->gpu_iv[no].push_back({b.GPUStartTime * 1000.0, b.GPUEndTime * 1000.0});
            if (!encs.empty() && sbuf) {
                // Resolved here, before the slot's semaphore is signalled, so the next command buffer of the slot cannot overwrite the samples.
                NSData *data = [sbuf resolveCounterRange:NSMakeRange(0, encs.size() * 4)];
                const auto *ts = data ? static_cast<const MTLCounterResultTimestamp *>(data.bytes) : nullptr;
                auto &out = d->et.frames[no];
                std::uint64_t lo = ~0ull, hi = 0;
                const auto bad = [](std::uint64_t v) { return v == MTLCounterErrorValue || v == 0; };
                for (std::size_t i = 0; ts && i < encs.size(); ++i) {
                    std::uint64_t t[4] = {ts[4 * i].timestamp, ts[4 * i + 1].timestamp, ts[4 * i + 2].timestamp, ts[4 * i + 3].timestamp};
                    if (bad(t[0]) || bad(t[3]) || t[3] < t[0]) continue;
                    if (encs[i].kind == Draws::ETime::Draw || encs[i].kind == Draws::ETime::Pass) {
                        if (bad(t[1])) t[1] = t[0];
                        if (bad(t[2])) t[2] = t[0];
                    } else {
                        t[1] = t[0], t[2] = t[0];
                    }
                    out.push_back({encs[i].kind, encs[i].key, {t[0], t[1], t[2], t[3]}});
                    lo = std::min(lo, t[0]), hi = std::max(hi, t[3]);
                }
                if (hi) d->et.cbs.push_back({no, ms, lo, hi, encs.size()});
            }
            if (b.status == MTLCommandBufferStatusError) {
                std::fprintf(stderr, "[hw] command buffer: %s\n", b.error.localizedDescription.UTF8String);
                d->async_failed = true;
            }
        }
        dispatch_semaphore_signal(d->inflight);
    }];
    [cb commit];
    D.recent.push_back({D.cb_seq, cb});
    while (D.recent.size() > static_cast<std::size_t>(Draws::kSlots)) D.recent.pop_front();
    if (wait_done) [cb waitUntilCompleted];
}

// The open command buffer records a write into `tex` (#105).
void wrote(id<MTLTexture> tex) {
    if (tex) g->wrote_at[(__bridge const void *)tex] = g->cb_seq;
}

struct Staged {
    id<MTLBuffer> buf = nil;
    std::size_t off = 0;
    std::uint8_t *ptr = nullptr;
};
// CPU-written bytes for a blit or a draw of the frame's command buffer.
Staged stage_alloc(std::size_t bytes, bool flush = true) {
    Draws &D = *g;
    if (flush) flush_batch("staging copy");  // (a full arena submits, which flushes the batch itself)
    cmd();
    bytes = (bytes + 255) & ~static_cast<std::size_t>(255);
    Staged s;
    if (bytes <= kArenaBytes) {
        if (D.arena_off + bytes > kArenaBytes) {
            // Full: what is recorded goes now, and the next command buffer takes another slot.
            submit(false);
            cmd();
        }
        __strong id<MTLBuffer> &a = D.arena[D.slot];
        if (!a) a = [D.device newBufferWithLength:kArenaBytes options:MTLResourceStorageModeShared];
        s.buf = D.arena[D.slot], s.off = D.arena_off;
        D.arena_off += bytes;
    } else {
        s.buf = [D.device newBufferWithLength:bytes options:MTLResourceStorageModeShared];
    }
    s.ptr = static_cast<std::uint8_t *>(s.buf.contents) + s.off;
    return s;
}

id<MTLBlitCommandEncoder> blit_enc(const char *why = "blit") {
    Draws &D = *g;
    flush_batch(why);
    if (D.rec_blit) return D.rec_blit;
    D.brk[2] += D.rec_color != nil;
    end_encoders();
    id<MTLCommandBuffer> cb = cmd();
    if (const int i = et_next(Draws::ETime::Blit, std::string("blit: ") + why); i >= 0) {
        MTLBlitPassDescriptor *bp = [MTLBlitPassDescriptor blitPassDescriptor];
        bp.sampleBufferAttachments[0].sampleBuffer = D.et.buf[D.slot];
        bp.sampleBufferAttachments[0].startOfEncoderSampleIndex = static_cast<NSUInteger>(i);
        bp.sampleBufferAttachments[0].endOfEncoderSampleIndex = static_cast<NSUInteger>(i + 3);
        D.rec_blit = [cb blitCommandEncoderWithDescriptor:bp];
    } else {
        D.rec_blit = [cb blitCommandEncoder];
    }
    ++D.cur.blits;
    return D.rec_blit;
}

// The blit encoder of the frame's upload command buffer (#95): it does not end the open pass and is closed and committed by `submit`, ahead of the frame's command buffer. `cmd()` is
// called first so the sample slot of the timestamps is the frame's.
id<MTLBlitCommandEncoder> upload_enc() {
    Draws &D = *g;
    if (D.no_up_cb) return blit_enc("texture upload");
    if (D.up_blit) return D.up_blit;
    cmd();
    if (!D.up_cb) {
        D.up_cb = [D.queue commandBuffer];
        D.up_cb.label = @"GS texture uploads";
        ++D.cur.cbs;
    }
    if (const int i = et_next(Draws::ETime::Blit, "blit: texture upload (own command buffer)"); i >= 0) {
        MTLBlitPassDescriptor *bp = [MTLBlitPassDescriptor blitPassDescriptor];
        bp.sampleBufferAttachments[0].sampleBuffer = D.et.buf[D.slot];
        bp.sampleBufferAttachments[0].startOfEncoderSampleIndex = static_cast<NSUInteger>(i);
        bp.sampleBufferAttachments[0].endOfEncoderSampleIndex = static_cast<NSUInteger>(i + 3);
        D.up_blit = [D.up_cb blitCommandEncoderWithDescriptor:bp];
    } else {
        D.up_blit = [D.up_cb blitCommandEncoder];
    }
    ++D.cur.blits;
    return D.up_blit;
}

// Bytes of the attachments a pass loads (`load`) or stores (every format of the targets is 4 bytes a pixel): Metal moves the whole attachment, scissor or not (#92).
std::uint64_t attachment_bytes(MTLRenderPassDescriptor *pass, bool load) {
    std::uint64_t n = 0;
    const auto add = [&](MTLRenderPassAttachmentDescriptor *a) {
        if (!a.texture) return;
        const bool hit = load ? a.loadAction == MTLLoadActionLoad : a.storeAction == MTLStoreActionStore;
        if (hit) n += static_cast<std::uint64_t>(a.texture.width) * a.texture.height * 4;
    };
    add(pass.colorAttachments[0]);
    add(pass.depthAttachment);
    return n;
}

std::string pass_key(MTLRenderPassDescriptor *pass, const std::string &label) {
    id<MTLTexture> c = pass.colorAttachments[0].texture, z = pass.depthAttachment.texture;
    std::string k = label + ": ";
    if (c) k += "colour " + std::to_string(c.width) + "x" + std::to_string(c.height);
    if (c && z) k += " + ";
    if (z) k += "depth " + std::to_string(z.width) + "x" + std::to_string(z.height);
    return k;
}

void note_traffic(MTLRenderPassDescriptor *pass, const std::string &label, std::uint64_t bytes) {
    const std::string k = pass_key(pass, label);
    auto &e = g->traffic[k];
    ++e.first, e.second += bytes;
}

// A compute encoder (page loads that write a region of a target without a pass over it); a later encoder ends it.
id<MTLComputeCommandEncoder> comp_enc() {
    Draws &D = *g;
    flush_batch("compute");
    if (D.rec_comp) return D.rec_comp;
    D.brk[3] += D.rec_color != nil;
    end_encoders();
    id<MTLCommandBuffer> cb = cmd();
    if (const int i = et_next(Draws::ETime::Compute, "compute: Z32 pages from GS memory"); i >= 0) {
        MTLComputePassDescriptor *cp = [MTLComputePassDescriptor computePassDescriptor];
        cp.sampleBufferAttachments[0].sampleBuffer = D.et.buf[D.slot];
        cp.sampleBufferAttachments[0].startOfEncoderSampleIndex = static_cast<NSUInteger>(i);
        cp.sampleBufferAttachments[0].endOfEncoderSampleIndex = static_cast<NSUInteger>(i + 3);
        D.rec_comp = [cb computeCommandEncoderWithDescriptor:cp];
    } else {
        D.rec_comp = [cb computeCommandEncoder];
    }
    D.rec_comp.label = @"Z32 pages from GS memory";
    ++D.cur.other_passes;
    return D.rec_comp;
}

// A render pass other than a draw pass (clears, page loads, conversions, snapshots); a later pass ends it.
id<MTLRenderCommandEncoder> pass_enc(MTLRenderPassDescriptor *pass, NSString *label) {
    Draws &D = *g;
    flush_batch("other pass");
    D.brk[3] += D.rec_color != nil;
    end_encoders();
    id<MTLCommandBuffer> cb = cmd();
    if (D.et.on) et_render(pass, Draws::ETime::Pass, pass_key(pass, label ? std::string([label UTF8String]) : std::string("pass")));
    D.rec_enc = [cb renderCommandEncoderWithDescriptor:pass];
    D.rec_enc.label = label;
    wrote(pass.colorAttachments[0].texture), wrote(pass.depthAttachment.texture);
    ++D.cur.other_passes;
    D.cur.other_ld += attachment_bytes(pass, true), D.cur.other_st += attachment_bytes(pass, false);
    note_traffic(pass, label ? std::string([label UTF8String]) : std::string("pass"), attachment_bytes(pass, true) + attachment_bytes(pass, false));
    return D.rec_enc;
}

// The pass draws go into: the same encoder while the attachments stay the same.
id<MTLRenderCommandEncoder> draw_enc_raw(id<MTLTexture> color, id<MTLTexture> depth) {
    Draws &D = *g;
    if (D.rec_enc && D.rec_color == color && D.rec_depth == depth) return D.rec_enc;
    if (D.rec_color) ++D.brk[D.rec_color != color ? 0 : 1];
    end_encoders();
    MTLRenderPassDescriptor *pass = [MTLRenderPassDescriptor renderPassDescriptor];
    pass.colorAttachments[0].texture = color;
    pass.colorAttachments[0].loadAction = MTLLoadActionLoad;
    pass.colorAttachments[0].storeAction = MTLStoreActionStore;
    if (depth) {
        pass.depthAttachment.texture = depth;
        pass.depthAttachment.loadAction = MTLLoadActionLoad;
        pass.depthAttachment.storeAction = MTLStoreActionStore;
    }
    id<MTLCommandBuffer> cb = cmd();
    if (D.et.on) et_render(pass, Draws::ETime::Draw, pass_key(pass, "draw pass"));
    D.rec_enc = [cb renderCommandEncoderWithDescriptor:pass];
    D.rec_enc.label = @"GS draws";
    wrote(color), wrote(depth);
    D.rec_color = color, D.rec_depth = depth;
    ++D.cur.draw_passes;
    D.cur.draw_ld += attachment_bytes(pass, true), D.cur.draw_st += attachment_bytes(pass, false);
    note_traffic(pass, "GS draws", attachment_bytes(pass, true) + attachment_bytes(pass, false));
    return D.rec_enc;
}

// Loads and conversions that join a draw pass come through here: the pending batch is recorded first, so the order of the stream holds.
id<MTLRenderCommandEncoder> draw_enc(id<MTLTexture> color, id<MTLTexture> depth) {
    flush_batch("page load or conversion");
    return draw_enc_raw(color, depth);
}

std::uint64_t mix(std::uint64_t h, std::uint64_t v) {
    h ^= v + 0x9E3779B97F4A7C15ull + (h << 6) + (h >> 2);
    h ^= h >> 31;
    h *= 0xBF58476D1CE4E5B9ull;
    return h ^ (h >> 29);
}

bool indexed(std::uint32_t psm) { return psm == PSMT8 || psm == PSMT4 || psm == PSMT8H || psm == PSMT4HL || psm == PSMT4HH; }

std::uint32_t expand16(std::uint32_t c, std::uint32_t ta0, std::uint32_t ta1, bool aem) {
    const std::uint32_t r = (c & 0x1Fu) << 3, g = ((c >> 5) & 0x1Fu) << 3, b = ((c >> 10) & 0x1Fu) << 3;
    const std::uint32_t a = (c & 0x8000u) ? ta1 : (aem && !(c & 0x7FFFu)) ? 0u : ta0;
    return r | (g << 8) | (b << 16) | (a << 24);
}

using hwpages::page_dims;

// A content hash of a set of pages of GS memory.
std::uint64_t hash_pages(const PageSet &pages) {
    const std::uint8_t *m = memory();
    std::uint64_t h = 0x84222325CBF29CE4ull;
    pages.each([&](std::uint32_t p) {
        h = mix(h, p);
        const std::uint8_t *at = m + static_cast<std::size_t>(p) * 8192;
        for (std::size_t i = 0; i < 8192; i += 8) {
            std::uint64_t v;
            std::memcpy(&v, at + i, 8);
            h = (h ^ v) * 0x100000001B3ull;
            h ^= h >> 29;
        }
    });
    return h;
}

// The part of the texture the CLAMP modes can reach: the whole 2^TW x 2^TH, or the region (which may run past it).
std::uint32_t texture_extent(std::uint32_t log2, int mode, std::uint32_t mn, std::uint32_t mx) {
    switch (mode) {
    case 2: return std::min<std::uint32_t>(mx + 1, 1024u);
    case 3: return std::min<std::uint32_t>((mn | mx) + 1, 1024u);
    default: return 1u << log2;
    }
}

// A mipmapped texture is drawn when its levels are what an MTLTexture's are: level n is the base halved n times (CLAMP regions included) and the texture has that many levels.
// The draws that are not (a region that does not halve, a small texture with a deep MXL) are left to the CPU renderer and counted.
bool mip_supported(const Cfg &c) {
    const std::uint32_t w0 = texture_extent(c.tw, c.wms, c.minu, c.maxu), h0 = texture_extent(c.th, c.wmt, c.minv, c.maxv);
    for (std::uint32_t n = 1; n <= c.mxl; ++n) {
        const std::uint32_t wn = texture_extent(c.tw > n ? c.tw - n : 0u, c.wms, c.minu >> n, c.maxu >> n), hn = texture_extent(c.th > n ? c.th - n : 0u, c.wmt, c.minv >> n, c.maxv >> n);
        if (wn != std::max(w0 >> n, 1u) || hn != std::max(h0 >> n, 1u)) return false;
    }
    std::uint32_t natural = 1;
    for (std::uint32_t m = std::max(w0, h0); m > 1; m >>= 1) ++natural;
    return c.mxl < natural;
}

// Level n of a texture as the CPU renderer's fetch() reads it (CLUT, TEXA and AEM applied), decoded from GS memory; `max_alpha` takes the largest texel alpha. `clut` is the
// CLUT's 512 values. With `indices` an indexed format keeps the CLUT index (CSA applied) in the red byte: the palette is read on the GPU (#82).
std::shared_ptr<std::vector<std::uint32_t>> decode_level(const Cfg &c, std::uint32_t n, std::uint32_t lw, std::uint32_t lh, std::uint32_t &max_alpha, const std::uint32_t *clut, bool indices) {
    const bool clut16 = !(c.cpsm == PSMCT32 || c.cpsm == PSMCT24);
    const std::uint32_t tbp = c.lvtbp[n], tbw = c.lvtbw[n];
    auto pixels = std::make_shared<std::vector<std::uint32_t>>(static_cast<std::size_t>(lw) * lh);
    for (std::uint32_t y = 0; y < lh; ++y)
        for (std::uint32_t x = 0; x < lw; ++x) {
            const std::uint32_t raw = read_pixel(c.tpsm, tbp, tbw, x, y);
            std::uint32_t out;
            switch (c.tpsm) {
            case PSMCT32: case PSMZ32: out = raw; break;
            case PSMCT24: case PSMZ24: out = (raw & 0xFFFFFFu) | (((c.aem && !(raw & 0xFFFFFFu)) ? 0u : c.ta0) << 24); break;
            case PSMCT16: case PSMCT16S: case PSMZ16: case PSMZ16S: out = expand16(raw, c.ta0, c.ta1, c.aem); break;
            case PSMT8: case PSMT8H: {
                const std::uint32_t i = raw & 255u;
                out = indices ? i : clut16 ? expand16(clut[i], c.ta0, c.ta1, c.aem) : clut[i];
                break;
            }
            case PSMT4: case PSMT4HL: case PSMT4HH: {
                const std::uint32_t i = ((c.csa & 15u) * 16u + (raw & 15u)) & 511u;
                out = indices ? i : clut16 ? expand16(clut[i], c.ta0, c.ta1, c.aem) : clut[i];
                break;
            }
            default: out = raw; break;
            }
            (*pixels)[static_cast<std::size_t>(y) * lw + x] = out;
            max_alpha = std::max(max_alpha, out >> 24);
        }
    return pixels;
}

// The version of the contents of the pages a w x h texture level at (bp, bw, psm) reads (#80). It changes only when one of its pages is written, which the page serials say
// without reading memory. Then: pages that only GS memory wrote (host uploads, local copies) get a content hash, so a texture uploaded again with the same bytes keeps its decode
// (#50); pages a target owns get the newest serial, since their bytes are the GPU's (#81 samples them there). `drawn` says which.
std::uint64_t source_version(std::uint32_t psm, std::uint32_t bp, std::uint32_t bw, std::uint32_t w, std::uint32_t h, bool &drawn) {
    Draws &D = *g;
    if (D.sources.size() > (1u << 16)) D.sources.clear();
    const std::uint64_t key = mix(psm | (static_cast<std::uint64_t>(bp) << 8) | (static_cast<std::uint64_t>(bw) << 24), w | (static_cast<std::uint64_t>(h) << 16));
    auto [it, fresh] = D.sources.try_emplace(key);
    Draws::Source &s = it->second;
    if (fresh) s.pages = hwpages::pages_exact(psm, bp, bw, 0, 0, w - 1, h - 1);
    std::uint64_t newest = 0;
    s.pages.each([&](std::uint32_t p) { newest = std::max(newest, D.serial[p]); });
    if (newest != s.seen) {
        s.seen = newest;
        s.drawn = false;
        s.pages.each([&](std::uint32_t p) { s.drawn = s.drawn || D.owner[p]; });
        if (s.drawn) {
            s.version = mix(0x5E41A1ull, newest);
            ++D.totals.v_serials;
        } else {
            s.version = hash_pages(s.pages);
            ++D.totals.v_hashes;
            D.totals.v_hash_pages += s.pages.count();
        }
    }
    drawn = s.drawn;
    return s.version;
}

// The replacement for a texture made from GS memory (#240, replace.hpp), or null: an entry with the texture's PSM, TW, TH and CLUT key (16 CT32 entries of a PSMT4 texture, 256 of a
// PSMT8 one: the GT Mode map's tiles) whose region key is the XXH3-64 of the texture's indices over the region. Called once per new texture key, and the indices are read only
// when the CLUT key matches.
const hwreplace::Replacement *replacement_for(const Cfg &c, const std::uint32_t *clut) {
    Draws &D = *g;
    const bool t8 = c.tpsm == PSMT8;
    if ((c.tpsm != PSMT4 && !t8) || c.cpsm != PSMCT32 || c.mxl || !hwreplace::sized(c.tpsm, c.tw, c.th)) return nullptr;
    const std::uint32_t *entries = t8 ? clut : clut + (c.csa & 15u) * 16u, n = t8 ? 256u : 16u;
    const auto cands = hwreplace::candidates(c.tpsm, c.tw, c.th, hwreplace::xxh3_64(entries, n * 4));
    std::vector<std::uint8_t> &idx = D.repl_indices;
    std::uint32_t width = 0, rows = 0;
    for (hwreplace::Replacement *r : cands) {
        if (r->e.width != width || r->e.rows > rows) {
            // The indices over the widest region of the candidates with this width (one read for entries that share a texture size and width, #242).
            width = r->e.width;
            rows = 0;
            for (const hwreplace::Replacement *o : cands)
                if (o->e.width == width) rows = std::max(rows, o->e.rows);
            idx.resize(static_cast<std::size_t>(width) * rows);
            for (std::uint32_t y = 0; y < rows; ++y)
                for (std::uint32_t x = 0; x < width; ++x)
                    idx[static_cast<std::size_t>(y) * width + x] = static_cast<std::uint8_t>(read_pixel(c.tpsm, c.tbp, c.tbw, x, y) & (t8 ? 255u : 15u));
            ++D.totals.repl_hashed;
        }
        const std::uint64_t key = hwreplace::xxh3_64(idx.data(), static_cast<std::size_t>(width) * r->e.rows);
        if (key == r->e.region_key) {
            ++D.totals.repl_matched;
            if (!r->said_match) std::fprintf(stderr, "[hw] replacement %s: matched (TBP %X)\n", r->e.file.c_str(), c.tbp);
            r->said_match = true;
            hwreplace::request(r);
            return r;
        }
        if (!r->said_miss) std::fprintf(stderr, "[hw] replacement %s: the CLUT matches, the region key is %016llx (TBP %X)\n", r->e.file.c_str(), static_cast<unsigned long long>(key), c.tbp);
        r->said_miss = true;
    }
    return nullptr;
}

// The texture as the CPU renderer's fetch() reads it (CLUT, TEXA and AEM applied), decoded from GS memory and cached by TEX0, TEXA, the CLUT and the contents of its pages.
// With mipmaps (c.mxl > 0) every level is decoded from its own place (MIPTBP1/2) into the texture's levels. Returns null when the texture could not be made.
// `clut`: the 512 CLUT values to apply. `indices`: the CLUT indices instead, for a palette read on the GPU (#82; the key then has no CLUT). `upload` false keeps only the pixels
// (the exact model's copy of a texture the GPU reads from the targets, decoded from the reference's GS memory and CLUT in checked runs only): no Metal texture.
Draws::TexEntry *texture_for(const Cfg &c, bool keep_pixels, const std::uint32_t *clut, bool indices = false, bool upload = true) {
    Draws &D = *g;
    // The key's time (#74) is for replays: a game run (no CPU rasteriser) takes the clock only with PS2_HW_WAITS (two clock reads per textured draw were 0.8% of its thread, #100).
    const bool timed = !D.options.cpu_off || g_trace_waits;
    const auto tk0 = timed ? std::chrono::steady_clock::now() : std::chrono::steady_clock::time_point{};
    const std::uint32_t levels = c.mxl + 1;
    const std::uint32_t w = texture_extent(c.tw, c.wms, c.minu, c.maxu), h = texture_extent(c.th, c.wmt, c.minv, c.maxv);
    std::uint64_t key = mix(mix(c.tpsm | (static_cast<std::uint64_t>(c.tbp) << 8) | (static_cast<std::uint64_t>(c.tbw) << 24), w | (static_cast<std::uint64_t>(h) << 16)),
                            c.ta0 | (c.aem ? 0x100u : 0u) | (static_cast<std::uint64_t>(c.ta1) << 9));
    const bool idx = indexed(c.tpsm);
    if (indices || !upload) key = mix(key, (indices ? 0x1D1CE5ull : 0) | (upload ? 0 : 0x30DE1ull << 24));
    if (idx) key = mix(key, c.csa & 15u);
    if (idx && !indices) {
        key = mix(key, c.cpsm | (c.csa << 8));
        // The CLUT entries the texture reads, hashed again only when they differ from the last ones hashed for this CSA (a compare of 64 or 1024 bytes per draw).
        const bool eight = c.tpsm == PSMT8 || c.tpsm == PSMT8H;
        const std::uint32_t lo = eight ? 0u : (c.csa & 15u) * 16u, n = eight ? 256u : 16u;
        Draws::ClutSlot &cs = D.clut_slots[eight ? 16u : c.csa & 15u];
        if (!cs.ok || std::memcmp(cs.e, clut + lo, n * 4) != 0) {
            std::memcpy(cs.e, clut + lo, n * 4);
            cs.hash = 0;
            for (std::uint32_t i = 0; i < n; ++i) cs.hash = mix(cs.hash, cs.e[i]);
            cs.ok = true;
        }
        key = mix(key, cs.hash);
    }
    const auto level_w = [&](std::uint32_t n) { return std::max(w >> n, 1u); };
    const auto level_h = [&](std::uint32_t n) { return std::max(h >> n, 1u); };
    // The contents of each level's pages by their write serials: no hashing on a draw, only when GS memory wrote them since the last look (#80).
    bool from_targets = false;
    for (std::uint32_t n = 0; n < levels; ++n) {
        if (n) key = mix(key, c.lvtbp[n] | (static_cast<std::uint64_t>(c.lvtbw[n]) << 16) | (static_cast<std::uint64_t>(n) << 24));
        bool drawn = false;
        key = mix(key, source_version(c.tpsm, c.lvtbp[n], c.lvtbw[n], level_w(n), level_h(n), drawn));
        from_targets = from_targets || drawn;
    }
    D.totals.t_tex_from += from_targets;
    auto it = D.textures.find(key);
    std::chrono::steady_clock::time_point tk1{};
    if (timed) {
        tk1 = std::chrono::steady_clock::now();
        D.totals.tex_key_ns += std::chrono::duration_cast<std::chrono::nanoseconds>(tk1 - tk0).count();
    }
    const bool check = D.options.check_targets;
    if (it != D.textures.end() && (!(keep_pixels || check) || it->second.pixels)) {
        ++D.totals.tex_hits;
        if (check && it->second.pixels) {
            // The cached decode against a fresh one from GS memory (the reference's): a difference is a write the page table missed.
            std::uint32_t unused = 0;
            ++D.totals.k_hits;
            if (*decode_level(c, 0, level_w(0), level_h(0), unused, clut, indices) != *it->second.pixels) {
                ++D.totals.k_stale;
                if (D.table_samples.size() < 40)
                    D.table_samples.push_back("stale texture hit: TBP " + std::to_string(c.tbp) + " PSM " + std::to_string(c.tpsm) + " " + std::to_string(w) + "x" + std::to_string(h));
            }
        }
        return &it->second;
    }
    ++D.totals.tex_misses;
    const auto t0 = timed ? tk1 : std::chrono::steady_clock::now();
    std::uint32_t max_alpha = 0;
    std::vector<std::shared_ptr<std::vector<std::uint32_t>>> level_pixels;
    for (std::uint32_t n = 0; n < levels; ++n) level_pixels.push_back(decode_level(c, n, level_w(n), level_h(n), max_alpha, clut, indices));
    if (indices) max_alpha = 255;  // the palette's alphas are not known here
    const auto t1 = std::chrono::steady_clock::now();
    D.totals.tex_loop_ns += std::chrono::duration_cast<std::chrono::nanoseconds>(t1 - t0).count();
    for (const auto &lp : level_pixels) D.totals.tex_loop_px += lp->size();
    if (!upload) {
        Draws::TexEntry &e = D.textures[key];
        e.w = w, e.h = h, e.max_alpha = max_alpha, e.pixels = level_pixels[0];
        return &e;
    }
    // Private, shader-read only, filled by blits: the GPU keeps it compressed (#63).
    MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Uint width:w height:h mipmapped:false];
    td.mipmapLevelCount = levels;
    td.usage = MTLTextureUsageShaderRead;
    td.storageMode = MTLStorageModePrivate;
    id<MTLTexture> t = [D.device newTextureWithDescriptor:td];
    std::size_t bytes = 0;
    for (std::uint32_t n = 0; n < levels; ++n) bytes += static_cast<std::size_t>(level_w(n)) * level_h(n) * 4;
    for (std::uint32_t n = 0; n < levels; ++n) {
        const std::uint32_t lw = level_w(n), lh = level_h(n);
        const Staged up = stage_alloc(level_pixels[n]->size() * 4, D.no_up_cb);
        std::memcpy(up.ptr, level_pixels[n]->data(), level_pixels[n]->size() * 4);
        id<MTLBlitCommandEncoder> blit = upload_enc();
        [blit copyFromBuffer:up.buf sourceOffset:up.off sourceBytesPerRow:lw * 4 sourceBytesPerImage:static_cast<NSUInteger>(lw) * lh * 4 sourceSize:MTLSizeMake(lw, lh, 1)
                    toTexture:t destinationSlice:0 destinationLevel:n destinationOrigin:MTLOriginMake(0, 0, 0)];
    }
    if (!t) {
        std::fprintf(stderr, "[hw] texture upload: no texture\n");
        D.failed = true;
        return nullptr;
    }
    if (D.texture_bytes > (512u << 20)) {
        D.textures.clear();
        D.texture_bytes = 0;
    }
    D.texture_bytes += bytes;
    D.totals.tex_bytes_max = std::max<std::uint64_t>(D.totals.tex_bytes_max, D.texture_bytes);
    Draws::TexEntry &e = D.textures[key];
    e.tex = t;
    e.w = w;
    e.h = h;
    e.max_alpha = max_alpha;
    if (keep_pixels || check) e.pixels = level_pixels[0];
    else if (D.replace && !indices) e.repl = replacement_for(c, clut);
    D.totals.tex_up_ns += std::chrono::duration_cast<std::chrono::nanoseconds>(std::chrono::steady_clock::now() - t1).count();
    D.totals.tex_decode_us += static_cast<std::uint64_t>(std::chrono::duration<double, std::micro>(std::chrono::steady_clock::now() - t0).count());
    return &e;
}

std::uint32_t scaled(std::uint32_t n, double s) { return std::max<std::uint32_t>(1, static_cast<std::uint32_t>(std::ceil(n * s))); }

void wait(id<MTLCommandBuffer> cb) {
    const auto t0 = std::chrono::steady_clock::now();
    submit(false);  // what is recorded goes first
    const auto t1 = std::chrono::steady_clock::now();
    [cb commit];
    [cb waitUntilCompleted];
    if (g_trace_waits) {
        const auto t2 = std::chrono::steady_clock::now();
        WaitStat &w = g_wait_stats[g_wait_reason.empty() ? "other" : g_wait_reason];
        ++w.n;
        w.ns += std::chrono::duration_cast<std::chrono::nanoseconds>(t2 - t0).count();
        w.own_ns += std::chrono::duration_cast<std::chrono::nanoseconds>(t2 - t1).count();
        w.gpu_ms += (cb.GPUEndTime - cb.GPUStartTime) * 1000.0;
        add_wait(std::chrono::duration<double, std::milli>(t2 - t0).count());
        ++g_wait_frame_n;
    }
    if (cb.status == MTLCommandBufferStatusError) {
        std::fprintf(stderr, "[hw] command buffer: %s\n", cb.error.localizedDescription.UTF8String);
        g->failed = true;
    }
    const double ms = (cb.GPUEndTime - cb.GPUStartTime) * 1000.0;
    if (ms > 0) g->totals.gpu_ms += ms;
}

// A render target at the scale, private and without ShaderWrite or PixelFormatView: the GPU keeps it
// compressed. Cleared when made; a larger one copies the old contents.
id<MTLTexture> make_target(MTLPixelFormat format, std::uint32_t w1, std::uint32_t h1, id<MTLTexture> old, std::uint32_t old_w1, std::uint32_t old_h1, bool z32) {
    if (old) settle("grow");  // work waiting for the old texture is recorded before its contents are copied
    MTLTextureDescriptor *d = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:format width:scaled(w1, g->options.scale_x) height:scaled(h1, g->options.scale_y) mipmapped:false];
    // Colour and depth targets are also read by a shader: presenting reads the picture out of them (#87), textures and CLUTs are read from them (#81, #82). ShaderRead keeps the
    // lossless compression; ShaderWrite would not.
    d.usage = z32 ? (MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead | MTLTextureUsageShaderWrite) : (MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead);
    d.storageMode = MTLStorageModePrivate;
    id<MTLTexture> t = [g->device newTextureWithDescriptor:d];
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
    pass_enc(p, @"Target clear");
    if (old) {
        id<MTLBlitCommandEncoder> blit = blit_enc("target grow copy");
        [blit copyFromTexture:old sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(0, 0, 0) sourceSize:MTLSizeMake(old.width, old.height, 1)
                    toTexture:t destinationSlice:0 destinationLevel:0 destinationOrigin:MTLOriginMake(0, 0, 0)];
        wrote(t);
    }
    (void)old_w1;
    (void)old_h1;
    return t;
}

// The target for (base, width, format) with at least `rows` rows: made on first use, grown (the old contents copied) when a draw reaches past it.
Target &target_for(std::unordered_map<std::uint64_t, Target> &map, std::uint64_t key, MTLPixelFormat format, bool depth, std::uint32_t bp, std::uint32_t bw, std::uint32_t psm,
                   std::uint32_t rows, bool z32) {
    Draws &D = *g;
    Target &t = map[key];
    const std::uint32_t w1 = bw * 64;
    // Whole pages of the format (64 rows for the 16-bit ones): a page the target holds is all in its texture, where textures read it (#81).
    std::uint32_t pw, ph;
    hwpages::page_dims(psm, pw, ph);
    rows = std::min<std::uint32_t>((rows + ph - 1) / ph * ph, 4096);
    if (!t.tex || t.h1 < rows) {
        if (!t.tex) {
            t.id = D.next_target++;
            D.all_stale = true;
            t.depth = depth, t.bp = bp, t.bw = bw, t.psm = psm;
            ++D.totals.t_made;
            D.totals.t_max = std::max<std::uint64_t>(D.totals.t_max, D.colors.size() + D.depths.size());
        } else {
            ++D.totals.t_grown;
        }
        t.tex = make_target(format, w1, std::max(rows, t.h1), t.tex, t.w1, t.h1, z32);
        t.w1 = w1;
        t.h1 = std::max(rows, t.h1);
        t.pages = hwpages::pages_of(psm, bp, bw, 0, 0, t.w1 - 1, t.h1 - 1);
    }
    t.used = D.frame;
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

// ---- The target table (#80) ----

template <typename F> void each_target(F f) {
    Draws &D = *g;
    if (D.all_stale) {
        D.all.clear();
        for (auto &kv : D.colors) D.all.push_back(&kv.second);
        for (auto &kv : D.depths) D.all.push_back(&kv.second);
        D.all_stale = false;
    }
    for (Target *t : D.all) f(*t);
}

// The open command buffer's last work (#105): the eager targets it wrote are copied into their buffer of its arena slot. A slot's buffer is written again only by a command
// buffer that waited, through the in-flight semaphore, for the one before it in that slot.
constexpr std::size_t kEagerBytes = 4u << 20;
void eager_copies() {
    Draws &D = *g;
    id<MTLBlitCommandEncoder> blit = nil;
    each_target([&](Target &t) {
        if (!t.eager || !t.tex) return;
        const auto it = D.wrote_at.find((__bridge const void *)t.tex);
        if (it == D.wrote_at.end() || it->second != D.cb_seq) return;
        const NSUInteger w = t.tex.width, h = t.tex.height, bytes = w * h * 4;
        Target::Copy &c = t.copies[D.slot];
        if (!c.buf || c.buf.length < bytes) c.buf = [D.device newBufferWithLength:bytes options:MTLResourceStorageModeShared];
        if (!blit) blit = [D.rec_cb blitCommandEncoder], blit.label = @"Write-back copies";
        [blit copyFromTexture:t.tex sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(0, 0, 0) sourceSize:MTLSizeMake(w, h, 1) toBuffer:c.buf destinationOffset:0
            destinationBytesPerRow:w * 4 destinationBytesPerImage:bytes];
        c.tex = t.tex, c.seq = D.cb_seq;
        ++D.totals.b_copies, D.totals.b_copy_bytes += bytes;
    });
    if (blit) [blit endEncoding];
}

void bump(const PageSet &pages) {
    Draws &D = *g;
    pages.each([&](std::uint32_t p) { D.serial[p] = ++D.clock; });
}

// GS memory and the shadow copy compared page by page (--hw-check-targets): every page that changed since the last check must have been marked by the event in between (one per
// interval: a primitive, a transfer, a vblank), and its owner must be what that event made it.
void checkpoint() {
    Draws &D = *g;
    if (!D.options.check_targets || D.shadow.empty()) return;
    Totals &T = D.totals;
    const std::uint8_t *m = memory();
    PageSet changed;
    for (std::uint32_t p = 0; p < kPages; ++p) {
        const std::size_t at = static_cast<std::size_t>(p) * 8192;
        if (std::memcmp(m + at, D.shadow.data() + at, 8192) != 0) {
            changed.set(p);
            std::memcpy(D.shadow.data() + at, m + at, 8192);
        }
    }
    ++T.k_points;
    T.k_changed += changed.count();
    T.k_over += D.marked.without(changed).count();
    const PageSet missed = changed.without(D.marked);
    T.k_missed += missed.count();
    if (missed.any() && D.table_samples.size() < 40) {
        std::string pages;
        missed.each([&](std::uint32_t p) { if (pages.size() < 80) pages += " " + std::to_string(p); });
        D.table_samples.push_back("pages changed by " + D.event + " that no event marked:" + pages);
    }
    (changed & D.marked).each([&](std::uint32_t p) {
        bool ok;
        if (D.marked_gpu.test(p)) {
            const Target *e = D.expect[p];
            ok = e && D.owner[p] == e && e->valid.test(p) && e->pages.test(p);
        } else {
            ok = !D.owner[p];
            each_target([&](Target &t) { ok = ok && !t.valid.test(p); });
        }
        if (!ok) {
            ++T.k_owner;
            if (D.table_samples.size() < 40) D.table_samples.push_back("page " + std::to_string(p) + " changed by " + D.event + " has the wrong owner afterwards");
        }
    });
    D.marked = PageSet{};
    D.marked_gpu = PageSet{};
}

// A draw on the GPU wrote `pages` in `t`: they are its now, and every other target loses them.
void drawn(Target &t, const PageSet &pages) {
    Draws &D = *g;
    std::uint64_t taken = 0;
    each_target([&](Target &u) {
        if (&u == &t) return;
        for (std::uint32_t i = 0; i < kPages / 64; ++i) {
            const std::uint64_t x = u.valid.w[i] & pages.w[i];
            taken += static_cast<std::uint64_t>(std::popcount(x));
            u.valid.w[i] &= ~x;
        }
    });
    D.totals.t_taken += taken;
    t.valid |= pages;
    pages.each([&](std::uint32_t p) { D.owner[p] = &t; });
    D.synced.remove(pages);
    bump(pages);
    D.totals.t_draw_pages += pages.count();
    if (D.options.check_targets) {
        D.marked |= pages;
        D.marked_gpu |= pages;
        pages.each([&](std::uint32_t p) { D.expect[p] = &t; });
    }
}

// GS memory took a write the targets do not have (a host upload, a local copy, a draw left to the CPU renderer): the pages are GS memory's again and no target holds them.
// Returns how many valid target pages that invalidated.
std::uint64_t memory_write(const PageSet &pages) {
    Draws &D = *g;
    std::uint64_t lost = 0;
    each_target([&](Target &u) {
        for (std::uint32_t i = 0; i < kPages / 64; ++i) {
            const std::uint64_t x = u.valid.w[i] & pages.w[i];
            lost += static_cast<std::uint64_t>(std::popcount(x));
            u.valid.w[i] &= ~x;
        }
    });
    pages.each([&](std::uint32_t p) { D.owner[p] = nullptr; });
    D.synced.remove(pages);
    bump(pages);
    D.totals.t_invalidated += lost;
    if (D.options.check_targets) {
        D.marked |= pages;
        D.marked_gpu.remove(pages);
    }
    return lost;
}

struct LoadArgs {
    float sx, sy;
    std::uint32_t ox, oy;
    std::uint32_t stride, pad;
};

struct ConvArgs {
    float sx, sy;
    std::uint32_t bp, bw, psm, same, hi, pad;  // hi: the MSL's Conv::hi (#101)
};

void convert_pages(Target &t, const PageSet &pages);

// What a write-back is for: a download reads the pages (#84), a state save takes all of GS memory (#88), gs-replay --hw-states compares them with the CPU renderer's memory, and
// Read (#97) gives GS memory the pages a Z24 target owns before something reads them there (the target does not keep the byte above its 24 bits).
enum class Back { Download, State, Compare, Read };
std::uint32_t write_back(const PageSet &want, Back why);

// A Z24 target does not keep GS memory's byte above its 24 bits (Depth32Float), which GT4 reads back through other formats (the Z buffer at page 0 as Z32, CT32 and CT16 in the
// race: 0x80 and 0x84 there). Its pages are read from GS memory as before #81 (current while the CPU renderer draws too), not from the target; counted.
bool keeps_no_high_byte(const Target *t) { return t && t->depth && t->psm == PSMZ24; }

// With the CPU rasteriser out of the game path (#97) GS memory holds a page a target owns only as of the last write-back. The pages of `pages` that a Z24 target owns and GS memory
// does not have are written back first (a GPU round trip, once: they are `synced` until a draw writes them again), so the CPU read that follows sees the Z the target drew and the
// byte above it that GS memory kept. A replay with the CPU rasteriser has them already.
// PS2_HW_STALE=1 (#97): a read of GS memory for pages a target owns and GS memory does not have (other than `self`, which loads them) is logged, the first 60 with their owner.
void check_stale(const PageSet &pages, const char *what, const Target *self = nullptr) {
    static const bool on = std::getenv("PS2_HW_STALE") != nullptr;
    if (!on) return;
    Draws &D = *g;
    static int logged = 0;
    pages.each([&](std::uint32_t p) {
        const Target *o = D.owner[p];
        if (!o || o == self || D.synced.test(p)) return;
        ++D.totals.stale_reads;
        if (logged++ < 60)
            std::fprintf(stderr, "[hw] STALE read of page %u (%s): owned by a %s target bp %X bw %u psm %02X, frame %llu draw %llu\n", p, what, o->depth ? "depth" : "colour", o->bp, o->bw, o->psm,
                         static_cast<unsigned long long>(D.frame), static_cast<unsigned long long>(D.totals.draws));
    });
}

// `all` false: only the pages a Z24 target owns (the others a draw converts on the GPU). A texture that has one Z24 page is decoded whole from GS memory, so it takes all (#97).
void z24_to_memory(const PageSet &pages, bool all = false) {
    Draws &D = *g;
    if (!D.options.cpu_off) return;
    PageSet need;
    std::vector<const Target *> z24s;
    pages.each([&](std::uint32_t p) {
        const Target *o = D.owner[p];
        if (!o || !(all || keeps_no_high_byte(o)) || D.synced.test(p)) return;
        need.set(p);
        if (keeps_no_high_byte(o) && std::find(z24s.begin(), z24s.end(), o) == z24s.end()) z24s.push_back(o);
    });
    if (!need.any()) return;
    // The colour-tile loop and its like read a Z24 target's pages one draw at a time, hundreds a frame, and each write-back is a wait for the GPU: the target's other pages that
    // GS memory lacks come along (one wait; the Z buffer is not drawn again until the next scene).
    if (!z24s.empty())
        for (std::uint32_t p = 0; p < kPages; ++p)
            if (!D.synced.test(p) && std::find(z24s.begin(), z24s.end(), D.owner[p]) != z24s.end()) need.set(p);
    const bool own = !*D.why_read;
    if (own) D.why_read = "Z24 pages of a texture or palette";
    write_back(need, Back::Read);
    if (own) D.why_read = "";
}

// Loads `want` (pages of `t` it does not hold) from GS memory into its texture at the scale: their pixels are decoded at 1x the way a checked draw stages them (frame_rgba, Z as
// the depth attachment holds it) into a staging texture, and one pass draws each page under its own scissor, every target pixel reading the GS pixel it belongs to.
void before_write(Target &t, const PageSet &pages);

// `count` false: a checked run's reseed (seed), not the table's load.
void load_pages(Target &t, const PageSet &all, bool count = true) {
    Draws &D = *g;
    before_write(t, all);
    // Pages another target owns are converted from it on the GPU (#81); GS memory's are loaded from it.
    PageSet want, other;
    all.each([&](std::uint32_t p) {
        const Target *o = D.owner[p];
        // A Z24 owner's pages go across on the GPU too: into a Z24 destination as they are (#99), into one that keeps the byte above its 24 bits with GS memory's (#101).
        (o && o != &t ? other : want).set(p);
    });
    if (other.any()) convert_pages(t, other);
    if (!want.any()) return;
    {
        // The destination is named only for PS2_HW_STALE's log (the waits report cuts the reason at " into "): no string is formatted per load otherwise (#100).
        static const bool stale_log = std::getenv("PS2_HW_STALE") != nullptr;
        char why[96] = "Z24 pages for a load";
        if (stale_log) std::snprintf(why, sizeof why, "Z24 pages for a load into %s bp %X psm %02X", t.depth ? "depth" : "colour", t.bp, t.psm);
        g->why_read = why;
        z24_to_memory(want);
        g->why_read = "";
    }
    check_stale(want, "page load", &t);
    if (!D.deferred.empty() || D.atlas.dirty.any()) {
        // Pages loaded from GS memory are written now: not over pages that waiting work reads or writes, nor the scratch the atlas holds.
        if (pages_hit(D.def_w, want) || pages_hit(D.def_r, want) || pages_hit(D.def_cw, want) || want.intersects(D.atlas.dirty)) settle("load");
    }
    const int kind = !t.depth ? 0 : t.psm == PSMZ32 ? 1 : 2;
    static const bool no_zdefer_env = std::getenv("PS2_HW_NO_ZDEFER") != nullptr, no_zcompute_env = std::getenv("PS2_HW_NO_ZCOMPUTE") != nullptr;
    std::uint32_t pw, ph;
    page_dims(t.psm, pw, ph);
    const std::uint32_t pr = hwpages::per_row(t.bw, pw);
    struct R { std::uint32_t x0, y0, x1, y1; };
    std::vector<R> rects;
    std::uint32_t bx0 = ~0u, by0 = ~0u, bx1 = 0, by1 = 0;
    hwpages::each_logical(t.psm, t.bw, t.bp, 0, 0, t.w1 - 1, t.h1 - 1, [&](std::uint32_t logical, std::uint32_t p) {
        if (!want.test(p)) return;
        const std::uint32_t x0 = (logical % pr) * pw, y0 = (logical / pr) * ph;
        const R r{x0, y0, std::min(x0 + pw, t.w1) - 1, std::min(y0 + ph, t.h1) - 1};
        rects.push_back(r);
        bx0 = std::min(bx0, r.x0), by0 = std::min(by0, r.y0), bx1 = std::max(bx1, r.x1), by1 = std::max(by1, r.y1);
    });
    if (rects.empty()) return;
    const std::uint32_t bw = bx1 - bx0 + 1, bh = by1 - by0 + 1;
    if (kind == 1 && D.defer_z && D.load_pso_zi && D.load_cs && D.hint_color && !D.hint_atlas && !no_zdefer_env) {
        // A strip of the colour-tile loop (#90): its work waits for the pass over its target, so its Z pages are written there too, at settle(), instead of ending the pass now. The
        // pixels are decoded now (GS memory is current now) into a buffer of their own, rectangle after rectangle, and go into the arena when the work is recorded.
        struct ZR { std::uint32_t gx, gy, gw, off, X0, Y0, W, H; };
        auto data = std::make_shared<std::vector<std::uint32_t>>();
        auto zr = std::make_shared<std::vector<ZR>>();
        const double dsx = D.options.scale_x, dsy = D.options.scale_y;
        const std::uint32_t dzmax = z_max(t.psm);
        for (const R &r : rects) {
            const auto lo = [](std::uint32_t v, double s) { return static_cast<std::uint32_t>(std::max(0.0, std::ceil(v * s - 0.5))); };
            const std::uint32_t X0 = lo(r.x0, dsx), Y0 = lo(r.y0, dsy);
            const std::uint32_t X1 = std::min<std::uint32_t>(lo(r.x1 + 1, dsx), static_cast<std::uint32_t>(t.tex.width)), Y1 = std::min<std::uint32_t>(lo(r.y1 + 1, dsy), static_cast<std::uint32_t>(t.tex.height));
            if (X1 <= X0 || Y1 <= Y0) continue;
            const std::uint32_t gw = r.x1 - r.x0 + 1;
            zr->push_back({r.x0, r.y0, gw, static_cast<std::uint32_t>(data->size()), X0, Y0, X1 - X0, Y1 - Y0});
            for (std::uint32_t y = r.y0; y <= r.y1; ++y)
                for (std::uint32_t x = r.x0; x <= r.x1; ++x) data->push_back(read_pixel(t.psm, t.bp, t.bw, x, y) & dzmax);
        }
        want.each([&](std::uint32_t p) { D.def_w.set_run(p * 32u, 32); });  // whoever reads or writes these Z pages before the strips are recorded settles first
        id<MTLTexture> ttex = t.tex, colour = D.hint_color;
        D.deferred.push_back([data, zr, ttex, colour] {
            Draws &D = *g;
            @autoreleasepool {
                const std::size_t words = data->size();
                const Staged st = stage_alloc(words * 4);  // may submit: nothing is open yet
                std::memcpy(st.ptr, data->data(), words * 4);
                const double sx = D.options.scale_x, sy = D.options.scale_y;
                const std::uint32_t cw = static_cast<std::uint32_t>(colour.width), ch = static_cast<std::uint32_t>(colour.height);
                id<MTLRenderCommandEncoder> enc = nil;
                std::vector<const ZR *> outside;
                for (const ZR &z : *zr) {
                    if (z.X0 + z.W > cw || z.Y0 + z.H > ch) {
                        outside.push_back(&z);
                        continue;
                    }
                    if (!enc) {
                        enc = draw_enc(colour, nil);
                        [enc setViewport:MTLViewport{0.0, 0.0, double(cw), double(ch), 0.0, 1.0}];
                        [enc setDepthClipMode:MTLDepthClipModeClamp];
                        [enc setRenderPipelineState:D.load_pso_zi];
                        [enc setFragmentTexture:ttex atIndex:0];
                        wrote(ttex);  // written by the shader (#105)
                    }
                    const LoadArgs args{static_cast<float>(sx), static_cast<float>(sy), z.gx, z.gy, z.gw, 0};
                    [enc setFragmentBytes:&args length:sizeof args atIndex:0];
                    [enc setFragmentBuffer:st.buf offset:st.off + static_cast<std::size_t>(z.off) * 4 atIndex:1];
                    [enc setScissorRect:MTLScissorRect{z.X0, z.Y0, z.W, z.H}];
                    [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
                    ++D.totals.z_inpass;
                }
                // The rectangles no pass of the strips can reach (copies of a page elsewhere in the target) are written at the end of this settle, all in one compute encoder.
                if (!outside.empty()) {
                    std::vector<ZR> out;
                    for (const ZR *z : outside) out.push_back(*z);
                    D.tail.push_back([data, out, ttex] {
                        Draws &D = *g;
                        @autoreleasepool {
                            const Staged st = stage_alloc(data->size() * 4);
                            std::memcpy(st.ptr, data->data(), data->size() * 4);
                            const double sx = D.options.scale_x, sy = D.options.scale_y;
                            id<MTLComputeCommandEncoder> ce = comp_enc();
                            [ce setComputePipelineState:D.load_cs];
                            [ce setTexture:ttex atIndex:0];
                            wrote(ttex);
                            for (const ZR &z : out) {
                                const LoadArgs args{static_cast<float>(sx), static_cast<float>(sy), z.gx, z.gy, z.gw, 0};
                                [ce setBytes:&args length:sizeof args atIndex:0];
                                [ce setBuffer:st.buf offset:st.off + static_cast<std::size_t>(z.off) * 4 atIndex:1];
                                const std::uint32_t rect[4] = {z.X0, z.Y0, z.W, z.H};
                                [ce setBytes:rect length:sizeof rect atIndex:2];
                                [ce dispatchThreads:MTLSizeMake(z.W, z.H, 1) threadsPerThreadgroup:MTLSizeMake(16, 16, 1)];
                                ++D.totals.z_compute;
                            }
                        }
                    });
                }
            }
        });
        if (count) ++D.totals.t_loads, D.totals.t_loaded += want.count();
        return;
    }
    const Staged load = stage_alloc(static_cast<std::size_t>(bw) * bh * 4);
    std::uint32_t *dst = reinterpret_cast<std::uint32_t *>(load.ptr);
    const std::uint32_t zmax = z_max(t.psm);
    const double zdiv = z_div(t.psm);
    for (const R &r : rects)
        for (std::uint32_t y = r.y0; y <= r.y1; ++y)
            for (std::uint32_t x = r.x0; x <= r.x1; ++x) {
                std::uint32_t v;
                if (kind == 0) v = target_rgba(t.psm, t.bp, t.bw, x, y);
                else {
                    const std::uint32_t z = read_pixel(t.psm, t.bp, t.bw, x, y) & zmax;
                    if (kind == 1) v = z;
                    else {
                        const float f = static_cast<float>(z / zdiv);
                        std::memcpy(&v, &f, 4);
                    }
                }
                dst[static_cast<std::size_t>(y - by0) * bw + (x - bx0)] = v;
            }
    if (kind == 1 && D.load_cs && !no_zcompute_env) {
        D.totals.z_compute += rects.size();
        id<MTLComputeCommandEncoder> ce = comp_enc();
        [ce setComputePipelineState:D.load_cs];
        const double csx = D.options.scale_x, csy = D.options.scale_y;
        const LoadArgs cargs{static_cast<float>(csx), static_cast<float>(csy), bx0, by0, bw, 0};
        [ce setBytes:&cargs length:sizeof cargs atIndex:0];
        [ce setBuffer:load.buf offset:load.off atIndex:1];
        [ce setTexture:t.tex atIndex:0];
        wrote(t.tex);
        for (const R &r : rects) {
            const auto lo = [](std::uint32_t v, double s) { return static_cast<std::uint32_t>(std::max(0.0, std::ceil(v * s - 0.5))); };
            const std::uint32_t X0 = lo(r.x0, csx), Y0 = lo(r.y0, csy);
            const std::uint32_t X1 = std::min<std::uint32_t>(lo(r.x1 + 1, csx), static_cast<std::uint32_t>(t.tex.width)), Y1 = std::min<std::uint32_t>(lo(r.y1 + 1, csy), static_cast<std::uint32_t>(t.tex.height));
            if (X1 <= X0 || Y1 <= Y0) continue;
            const std::uint32_t rect[4] = {X0, Y0, X1 - X0, Y1 - Y0};
            [ce setBytes:rect length:sizeof rect atIndex:2];
            [ce dispatchThreads:MTLSizeMake(X1 - X0, Y1 - Y0, 1) threadsPerThreadgroup:MTLSizeMake(16, 16, 1)];
        }
        if (!count) return;
        ++D.totals.t_loads;
        D.totals.t_loaded += want.count();
        return;
    }
    // A colour target's loads join the draw pass that follows them (same attachments); the others are passes of their own.
    id<MTLRenderCommandEncoder> enc;
    id<MTLRenderPipelineState> pso = D.load_pso[kind];
    if (kind == 0) {
        enc = draw_enc(t.tex, D.hint_depth);
        if (D.hint_depth) pso = D.load_pso_d, [enc setDepthStencilState:depth_state(MTLCompareFunctionAlways, false)];
    } else if (kind == 2 && D.hint_depth == t.tex && D.hint_color) {
        enc = draw_enc(D.hint_color, t.tex);  // the draw's own depth target: its pass has both attachments
        pso = D.load_pso_z;
    } else {
        MTLRenderPassDescriptor *pass = [MTLRenderPassDescriptor renderPassDescriptor];
        if (kind == 2) {
            pass.depthAttachment.texture = t.tex;
            pass.depthAttachment.loadAction = MTLLoadActionLoad;
            pass.depthAttachment.storeAction = MTLStoreActionStore;
        } else {
            pass.colorAttachments[0].texture = t.tex;
            pass.colorAttachments[0].loadAction = MTLLoadActionLoad;
            pass.colorAttachments[0].storeAction = MTLStoreActionStore;
        }
        enc = pass_enc(pass, @"Pages from GS memory");
    }
    [enc setViewport:MTLViewport{0.0, 0.0, double(t.tex.width), double(t.tex.height), 0.0, 1.0}];
    [enc setDepthClipMode:MTLDepthClipModeClamp];
    [enc setRenderPipelineState:pso];
    if (kind == 2) [enc setDepthStencilState:depth_state(MTLCompareFunctionAlways, true)];
    [enc setFragmentBuffer:load.buf offset:load.off atIndex:1];
    const double sx = D.options.scale_x, sy = D.options.scale_y;
    const LoadArgs args{static_cast<float>(sx), static_cast<float>(sy), bx0, by0, bw, 0};
    [enc setFragmentBytes:&args length:sizeof args atIndex:0];
    for (const R &r : rects) {
        // Target pixel X belongs to GS pixel floor((X + 0.5) / scale).
        const auto lo = [](std::uint32_t v, double s) { return static_cast<std::uint32_t>(std::max(0.0, std::ceil(v * s - 0.5))); };
        const std::uint32_t X0 = lo(r.x0, sx), Y0 = lo(r.y0, sy);
        const std::uint32_t X1 = std::min<std::uint32_t>(lo(r.x1 + 1, sx), static_cast<std::uint32_t>(t.tex.width)), Y1 = std::min<std::uint32_t>(lo(r.y1 + 1, sy), static_cast<std::uint32_t>(t.tex.height));
        if (X1 <= X0 || Y1 <= Y0) continue;
        [enc setScissorRect:MTLScissorRect{X0, Y0, X1 - X0, Y1 - Y0}];
        [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
    }
    if (!count) return;
    ++D.totals.t_loads;
    D.totals.t_loaded += want.count();
}

// Before a draw touches `touched` in `t`: the pages it does not hold are loaded from GS memory. Where another target owns one, the newest contents are that target's: GS memory
// has them in a replay (the CPU renderer drew them too), a real run converts them on the GPU (#81); counted.
void ensure(Target &t, const PageSet &touched) {
    Draws &D = *g;
    const PageSet need = (touched & t.pages).without(t.valid);
    if (!need.any()) return;
    need.each([&](std::uint32_t p) { D.totals.t_loaded_other += D.owner[p] && D.owner[p] != &t; });
    load_pages(t, need);
    t.valid |= need;
}

// ---- Pages back into GS memory (#84, #88) ----

std::atomic<std::uint64_t> g_readbacks{0};


// The target pixel GS pixel x is read back from at scale s: the one at its centre, floor((x + 0.5) * s). load_pages maps that pixel back to x, so a page loaded from GS memory
// and written back unchanged comes out the same at any scale. At 1x and odd scales it is the GS pixel's own sample; at 2x and 2.5x no target pixel samples the centre, so
// textures and edges differ from what the GS draws at 1x whatever is read back (gs-replay --hw-states, pixels beyond the tolerance: menu 2x 41%, 2.5x 21%, 3x 0.9%; a bilinear
// value at the centre gave 31%, 20% and 0.9% on the menu but 13% against 12% on the race at 2.5x, and the average of the pixels 30% at 3x, so neither was kept).
std::uint32_t back_at(std::uint32_t x, double s, std::uint32_t size) {
    return std::min<std::uint32_t>(size - 1, static_cast<std::uint32_t>(std::floor((x + 0.5) * s)));
}

// The value GS memory holds for a target texel, as write_pixel takes it: the inverse of target_rgba (CT24 is the whole word: the target keeps GS memory's byte above the pixel
// as its alpha, #81, and write_back writes it with PSMCT32; CT16 packs the 5-bit values) and of load_pages's Z (Depth32Float is Z / z_div, rounded down the way after()
// compares it; Z32 is the integer itself).
std::uint32_t memory_value(const Target &t, std::uint32_t texel) {
    if (!t.depth) {
        switch (t.psm) {
        case PSMCT16: case PSMCT16S:
            return ((texel >> 3) & 0x1Fu) | (((texel >> 11) & 0x1Fu) << 5) | (((texel >> 19) & 0x1Fu) << 10) | ((texel & 0x80000000u) ? 0x8000u : 0u);
        default: return texel;
        }
    }
    if (t.psm == PSMZ32) return texel;
    float f;
    std::memcpy(&f, &texel, 4);
    return std::min<std::uint32_t>(z_max(t.psm), static_cast<std::uint32_t>(std::max(0.0, std::floor(static_cast<double>(f) * z_div(t.psm) + 0.001))));
}

// Writes the pages of `want` that a target owns, and that GS memory does not have yet, back into GS memory at 1x. One blit per page from the target's texture at the scale into a
// shared buffer, one wait, then each GS pixel takes the target pixel at its centre (back_at) through write_pixel. The owner keeps the pages (its texture still has them at the
// scale; #81/#83 read them there) and they become `synced`: the next download of them reads GS memory with no GPU wait until a draw writes them again. Compare writes nothing and
// counts how the pixels differ from GS memory (in gs-replay the CPU renderer keeps it current). Returns the pages read back.
std::uint32_t write_back(const PageSet &want, Back why) {
    Draws &D = *g;
    Totals &T = D.totals;
    settle("write back");
    std::vector<Target *> owners;
    want.each([&](std::uint32_t p) {
        Target *t = D.owner[p];
        if (t && !D.synced.test(p) && std::find(owners.begin(), owners.end(), t) == owners.end()) owners.push_back(t);
    });
    if (owners.empty()) return 0;
    const auto t0 = std::chrono::steady_clock::now();
    const double sx = D.options.scale_x, sy = D.options.scale_y;
    struct Piece {
        Target *t;
        std::uint32_t x0, y0, x1, y1;  // GS pixels, inclusive
        std::uint32_t X0, Y0, W, H;    // the texture's rectangle
        std::size_t at;
        std::uint32_t page;
        const std::uint32_t *src = nullptr;  // the rectangle's first texel and the row stride in texels: in the read-back buffer, or in the target's eager copy (#105)
        std::uint32_t stride = 0;
    };
    std::vector<Piece> pieces;
    std::size_t bytes = 0;
    PageSet done;
    for (Target *t : owners) {
        std::uint32_t pw, ph;
        page_dims(t->psm, pw, ph);
        const std::uint32_t pr = hwpages::per_row(t->bw, pw), tw = static_cast<std::uint32_t>(t->tex.width), th = static_cast<std::uint32_t>(t->tex.height);
        hwpages::each_logical(t->psm, t->bw, t->bp, 0, 0, t->w1 - 1, t->h1 - 1, [&](std::uint32_t logical, std::uint32_t p) {
            if (!want.test(p) || D.owner[p] != t || D.synced.test(p)) return;
            Piece c{t, (logical % pr) * pw, (logical / pr) * ph, 0, 0, 0, 0, 0, 0, bytes, p};
            c.x1 = std::min(c.x0 + pw, t->w1) - 1, c.y1 = std::min(c.y0 + ph, t->h1) - 1;
            c.X0 = back_at(c.x0, sx, tw), c.Y0 = back_at(c.y0, sy, th);
            c.W = back_at(c.x1, sx, tw) - c.X0 + 1, c.H = back_at(c.y1, sy, th) - c.Y0 + 1;
            bytes += static_cast<std::size_t>(c.W) * c.H * 4;
            pieces.push_back(c);
            done.set(p);
        });
    }
    if (pieces.empty()) return 0;
    @autoreleasepool {
        id<MTLBuffer> buf = scratch(D.back_pages, bytes);
        if (g_trace_waits) {
            g_wait_reason = why == Back::Read ? std::string("read: ") + std::string(D.why_read, std::strstr(D.why_read, " into ") ? std::strstr(D.why_read, " into ") - D.why_read : std::strlen(D.why_read))
                                              : why == Back::Download ? "download" : why == Back::State ? "state" : "compare";
        }
        // (#105) The newest frame command buffer that wrote a texture read here. Written in the open one: what is recorded is committed and the read waits for all of it, as
        // before. Written in a committed one: only that buffer is waited for (none if it is done), and the read goes on its own queue, so the work after it keeps running.
        std::uint64_t need = 0;
        for (const Piece &c : pieces)
            if (const auto it = D.wrote_at.find((__bridge const void *)c.t->tex); it != D.wrote_at.end()) need = std::max(need, it->second);
        const bool open = D.rec_cb && need == D.cb_seq;
        // Every target read has an eager copy made after its last write: wait for the newest of those copies (if not done) and read them, no GPU work.
        std::uint64_t copied = 0;
        bool from_copies = !open;
        for (Piece &c : pieces) {
            if (!from_copies) break;
            const auto it = D.wrote_at.find((__bridge const void *)c.t->tex);
            const std::uint64_t last = it == D.wrote_at.end() ? 0 : it->second;
            const Target::Copy *best = nullptr;
            for (const Target::Copy &k : c.t->copies)
                if (k.buf && k.tex == c.t->tex && k.seq >= last && (!best || k.seq < best->seq)) best = &k;
            if (!best) {
                from_copies = false;
                break;
            }
            const std::uint32_t tw = static_cast<std::uint32_t>(c.t->tex.width);
            c.src = static_cast<const std::uint32_t *>(best->buf.contents) + static_cast<std::size_t>(c.Y0) * tw + c.X0, c.stride = tw;
            copied = std::max(copied, best->seq);
        }
        for (Target *t : owners)
            if (why == Back::Read || why == Back::Download) t->eager = t->eager || static_cast<std::size_t>(t->tex.width) * t->tex.height * 4 <= kEagerBytes;
        const auto record = [&](id<MTLCommandBuffer> cb) {
            cb.label = @"Write back";
            id<MTLBlitCommandEncoder> blit = [cb blitCommandEncoder];
            for (const Piece &c : pieces)
                [blit copyFromTexture:c.t->tex sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(c.X0, c.Y0, 0) sourceSize:MTLSizeMake(c.W, c.H, 1) toBuffer:buf
                    destinationOffset:c.at destinationBytesPerRow:c.W * 4 destinationBytesPerImage:static_cast<NSUInteger>(c.W) * c.H * 4];
            [blit endEncoding];
        };
        if (from_copies) {
            const auto w0 = std::chrono::steady_clock::now();
            for (const auto &r : D.recent)
                if (r.first >= copied) {
                    if (r.second.status < MTLCommandBufferStatusCompleted) [r.second waitUntilCompleted], ++T.b_copy_waited;
                    break;
                }
            ++T.b_from_copy;
            if (g_trace_waits) {
                const auto w1 = std::chrono::steady_clock::now();
                WaitStat &w = g_wait_stats[g_wait_reason.empty() ? "other" : g_wait_reason];
                ++w.n;
                w.ns += std::chrono::duration_cast<std::chrono::nanoseconds>(w1 - w0).count();
                w.own_ns += std::chrono::duration_cast<std::chrono::nanoseconds>(w1 - w0).count();
                add_wait(std::chrono::duration<double, std::milli>(w1 - w0).count());
                ++g_wait_frame_n;
            }
        } else if (open) {
            id<MTLCommandBuffer> cb = [D.queue commandBuffer];
            record(cb);
            wait(cb);
            ++T.b_drained;
        } else {
            const auto w0 = std::chrono::steady_clock::now();
            for (const auto &r : D.recent)
                if (r.first >= need) {
                    if (r.second.status < MTLCommandBufferStatusCompleted) [r.second waitUntilCompleted], ++T.b_waited_writer;
                    break;
                }
            const auto wm = std::chrono::steady_clock::now();
            T.b_writer_ns += std::chrono::duration_cast<std::chrono::nanoseconds>(wm - w0).count();
            id<MTLCommandBuffer> cb = [D.back_queue commandBuffer];
            record(cb);
            [cb commit];
            [cb waitUntilCompleted];
            ++T.b_own_queue;
            T.b_own_ns += std::chrono::duration_cast<std::chrono::nanoseconds>(std::chrono::steady_clock::now() - wm).count();
            if (cb.status == MTLCommandBufferStatusError) {
                std::fprintf(stderr, "[hw] write-back command buffer: %s\n", cb.error.localizedDescription.UTF8String);
                D.failed = true;
            }
            if (g_trace_waits) {
                const auto w1 = std::chrono::steady_clock::now();
                WaitStat &w = g_wait_stats[g_wait_reason.empty() ? "other" : g_wait_reason];
                ++w.n;
                w.ns += std::chrono::duration_cast<std::chrono::nanoseconds>(w1 - w0).count();
                w.own_ns += std::chrono::duration_cast<std::chrono::nanoseconds>(w1 - w0).count();
                w.gpu_ms += (cb.GPUEndTime - cb.GPUStartTime) * 1000.0;
                add_wait(std::chrono::duration<double, std::milli>(w1 - w0).count());
                ++g_wait_frame_n;
            }
        }
    }
    const std::uint8_t *base = static_cast<const std::uint8_t *>(D.back_pages.contents);
    for (Piece &c : pieces)
        if (!c.src) c.src = reinterpret_cast<const std::uint32_t *>(base + c.at), c.stride = c.W;
    for (const Piece &c : pieces) {
        const Target &t = *c.t;
        const std::uint32_t tw = static_cast<std::uint32_t>(t.tex.width), th = static_cast<std::uint32_t>(t.tex.height);
        const bool ct16 = !t.depth && (t.psm == PSMCT16 || t.psm == PSMCT16S), z32 = t.depth && t.psm == PSMZ32;
        std::uint32_t page_far = 0, page_diff = 0;
        int page_worst = 0;
        for (std::uint32_t y = c.y0; y <= c.y1; ++y) {
            const std::uint32_t *row = c.src + static_cast<std::size_t>(back_at(y, sy, th) - c.Y0) * c.stride;
            for (std::uint32_t x = c.x0; x <= c.x1; ++x) {
                const std::uint32_t texel = row[back_at(x, sx, tw) - c.X0];
                if (why != Back::Compare) {
                    write_pixel(!t.depth && t.psm == PSMCT24 ? PSMCT32 : t.psm, t.bp, t.bw, x, y, memory_value(t, texel));
                    continue;
                }
                // Against the CPU renderer's GS memory, with after()'s tolerances: 2 per channel (8 for CT16's 5-bit channels, alpha not for CT24), Z within 1 (512 for Z32).
                int d = 0;
                if (!t.depth) {
                    const std::uint32_t ref = frame_rgba(t.psm, t.bp, t.bw, x, y);
                    for (int ch = 0; ch < (t.psm == PSMCT24 ? 24 : 32); ch += 8)
                        d = std::max(d, std::abs(static_cast<int>((texel >> ch) & 255u) - static_cast<int>((ref >> ch) & 255u)));
                    ++T.b_px;
                    T.b_exact += d == 0, T.b_near += d > 0 && d <= (ct16 ? 8 : 2), T.b_far += d > (ct16 ? 8 : 2);
                    T.b_worst = std::max(T.b_worst, d);
                    page_diff += d != 0, page_far += d > (ct16 ? 8 : 2), page_worst = std::max(page_worst, d);
                } else {
                    const std::uint32_t ref = read_pixel(t.psm, t.bp, t.bw, x, y) & z_max(t.psm), v = memory_value(t, texel);
                    const std::uint32_t dz = v > ref ? v - ref : ref - v;
                    ++T.b_z_px;
                    T.b_z_exact += dz == 0, T.b_z_near += dz && dz <= (z32 ? 512u : 1u), T.b_z_far += dz > (z32 ? 512u : 1u);
                    page_diff += dz != 0, page_far += dz > (z32 ? 512u : 1u), page_worst = std::max<int>(page_worst, static_cast<int>(std::min<std::uint32_t>(dz, 1u << 30)));
                }
            }
        }
        if (why == Back::Compare && page_diff && std::getenv("PS2_HW_COMPARE_LOG"))
            std::fprintf(stderr, "[hw] frame %llu page %u (%s bp %X bw %u psm %02X): %u pixels differ, %u beyond the tolerance, worst %d\n", static_cast<unsigned long long>(g->frame), c.page,
                         t.depth ? "depth" : "colour", t.bp, t.bw, t.psm, page_diff, page_far, page_worst);
    }
    const std::uint32_t n = done.count();
    T.b_ns += static_cast<std::uint64_t>(std::chrono::duration<double, std::nano>(std::chrono::steady_clock::now() - t0).count());
    if (why == Back::Compare) {
        ++T.b_compares, T.b_compare_pages += n;
        return n;
    }
    D.synced |= done;
    if (g_trace_waits) g_wait_stats[g_wait_reason.empty() ? "other" : g_wait_reason].wb_ns += std::chrono::duration_cast<std::chrono::nanoseconds>(std::chrono::steady_clock::now() - t0).count();
    if (why == Back::Download) ++T.b_downloads, T.b_download_pages += n;
    else if (why == Back::Read) {
        ++T.b_reads, T.b_read_pages += n;
        static const bool log = std::getenv("PS2_HW_STALE") != nullptr;
        if (log) {
            std::string list;
            done.each([&](std::uint32_t p) { if (list.size() < 90) list += " " + std::to_string(p); });
            std::fprintf(stderr, "[hw] write-back for a CPU read, frame %llu draw %llu: %u pages%s (%s)\n", static_cast<unsigned long long>(D.frame), static_cast<unsigned long long>(T.draws), n, list.c_str(), D.why_read);
        }
    }
    else ++T.b_states, T.b_state_pages += n;
    g_readbacks.fetch_add(1, std::memory_order_relaxed);
    // The pages changed by the write-back (the GPU's pixels where they differ from the CPU renderer's) are no event's for --hw-check-targets.
    if (D.options.check_targets && !D.shadow.empty()) done.each([&](std::uint32_t p) { std::memcpy(D.shadow.data() + static_cast<std::size_t>(p) * 8192, memory() + static_cast<std::size_t>(p) * 8192, 8192); });
    return n;
}

// At vblank: targets whose pages all went elsewhere (page overlap) and that were not drawn in the frame, and targets that own no page (GS memory has all they hold) and were not
// drawn for a second, are dropped.
void drop_targets() {
    Draws &D = *g;
    for (auto *map : {&D.colors, &D.depths})
        for (auto it = map->begin(); it != map->end();) {
            Target &t = it->second;
            bool owns = false;
            for (std::uint32_t p = 0; p < kPages && !owns; ++p) owns = D.owner[p] == &t;
            if (t.used != D.frame && (!t.valid.any() || (!owns && t.used + 60 < D.frame))) {
                ++D.totals.t_dropped;
                it = map->erase(it);
                D.all_stale = true;
            } else {
                ++it;
            }
        }
}

// ---- Textures and CLUTs from pages the GPU drew (#81, #82) ----
//
// The texels and CLUT entries of a draw are read where their newest contents are. Pages GS memory has (uploads) are decoded on the CPU as before; pages a target owns are read in
// that target by the shader, through GS addresses (the texture's swizzle, then the inverse swizzle of the target's format), at the scale, with the conversions of the texture's
// format (32 to 16 bits, the bytes and nibbles of T8/T4/T8H/T4HL/T4HH, TEXA) and the palette in the same pass: no decode pass, no copy, no CPU round trip (the #75 spike's design,
// which the pass count favours over a compute decode into a staging texture). A CLUT load from pages a target owns keeps each entry's GS address in that target, and the shader
// reads the entry there; only when the target is about to be drawn over while those entries are live are they copied into a 512 x 1 snapshot (before_write). A draw that reads
// the target it draws into reads a copy of the region it reads, made in its command buffer before the pass.

// The MSL's source kind of a target.
std::uint32_t src_kind(const Target &t) {
    if (!t.depth) return t.psm == PSMCT16 ? 1u : t.psm == PSMCT16S ? 2u : 0u;
    switch (t.psm) {
    case PSMZ32: return 3u;
    case PSMZ24: return 4u;
    case PSMZ16: return 5u;
    default: return 6u;
    }
}

SrcUniforms src_of(const Target &t) {
    return {t.bp, t.bw, src_kind(t), static_cast<std::uint32_t>(t.tex.width), static_cast<std::uint32_t>(t.tex.height), static_cast<float>(g->options.scale_x),
            static_cast<float>(g->options.scale_y), 0, 0};
}

// The bindings of the three sources (the MSL's sf, su and sd arrays): each texture in the array of its kind, dummies elsewhere.
void bind_sources(id<MTLRenderCommandEncoder> enc, const SrcUniforms *src, const __strong id<MTLTexture> *tex) {
    Draws &D = *g;
    for (int i = 0; i < 3; ++i) {
        const std::uint32_t k = src[i].kind;
        const bool z = k >= 4 && k <= 6;
        [enc setFragmentTexture:(tex[i] && k != 3 && !z) ? tex[i] : D.dummy_f atIndex:2 + i];
        [enc setFragmentTexture:(tex[i] && k == 3) ? tex[i] : D.dummy_tex atIndex:5 + i];
        [enc setFragmentTexture:(tex[i] && z) ? tex[i] : D.dummy_d atIndex:8 + i];
    }
}

// ---- Pairs drawn group by group (#237) ----
//
// A batch of two-variant primitives (#124) draws the pass variant, then the fail variant, primitive by primitive, because where two primitives cover one sample the writes
// must come in stream order. Primitives that cover no sample in common need no order between them, and the two variants of one primitive cover disjoint samples (a fragment
// passes the alpha test or fails it). So consecutive primitives no two of which share a sample are one group: its pass variants in one draw call, then its fail variants in
// another, with the same picture. Tokyo R246 draws ~1730 such primitives per frame (RGB_ONLY triangle strips), ~3460 draw calls of its ~4290.
//
// Whether two primitives share a sample is decided on their GS coordinates (integers, 1/16 of a GS pixel) and conservatively: they are apart only when a line separates them
// with every vertex not on it at least one GS subpixel from it, and the only vertices on the line are ones both primitives have (a strip's neighbours share an edge or a
// vertex). The draw maps GS coordinates to the target by one affine transform without snapping (MSL `vs`, triangles), so the margin, far larger than the rasteriser's
// subpixel precision, keeps the primitives apart in the target, and the rasteriser's tie rule never gives one sample to two primitives that only touch. A triangle with two
// equal vertices covers nothing; one whose vertices are on a line, or that is thinner than a subpixel, is drawn alone. Sprites are apart when the GS pixel cells they draw
// are (MSL `vs`: whole cells above 1x, the same cells at 1x); lines and points are drawn one by one, as before.
struct PairShape {
    std::int64_t x[3], y[3];
    std::int64_t x0, y0, x1, y1;  // bounding box (triangles: of the vertices; sprites: of the GS pixel cells, inclusive)
    bool empty = false;           // covers no sample
};

inline std::int64_t orient(std::int64_t ax, std::int64_t ay, std::int64_t bx, std::int64_t by, std::int64_t cx, std::int64_t cy) {
    return (bx - ax) * (cy - ay) - (by - ay) * (cx - ax);
}

// Whether the line through edge (i, j) of triangle t, whose third vertex is k, keeps every vertex of u on the other side, by the rules above.
bool edge_separates(const PairShape &t, int i, int j, int k, const PairShape &u) {
    const std::int64_t px = t.x[i], py = t.y[i], qx = t.x[j], qy = t.y[j];
    const std::int64_t dx = qx - px, dy = qy - py;
    const __int128 len2 = static_cast<__int128>(dx) * dx + static_cast<__int128>(dy) * dy;
    const std::int64_t side = orient(px, py, qx, qy, t.x[k], t.y[k]);
    if (static_cast<__int128>(side) * side < len2) return false;  // t is thinner than a subpixel across this edge
    for (int n = 0; n < 3; ++n) {
        const std::int64_t o = orient(px, py, qx, qy, u.x[n], u.y[n]);
        if (o == 0) {
            if (!((u.x[n] == px && u.y[n] == py) || (u.x[n] == qx && u.y[n] == qy))) return false;
            continue;
        }
        if ((o > 0) == (side > 0) || static_cast<__int128>(o) * o < len2) return false;
    }
    return true;
}

bool pair_apart(const PairShape &a, const PairShape &b, bool sprite) {
    if (a.empty || b.empty) return true;
    if (a.x1 < b.x0 || b.x1 < a.x0 || a.y1 < b.y0 || b.y1 < a.y0) return true;  // (sprites: cells; triangles: a gap of at least a subpixel)
    if (sprite) return false;
    static constexpr int e[3][3] = {{0, 1, 2}, {1, 2, 0}, {2, 0, 1}};
    for (const auto &k : e)
        if (edge_separates(a, k[0], k[1], k[2], b) || edge_separates(b, k[0], k[1], k[2], a)) return true;
    return false;
}

// The ends (exclusive) of the groups of a two-variant batch's primitives, in order.
void pair_groups(const Draws::Batch &b, std::vector<std::uint32_t> &ends) {
    ends.clear();
    const bool tri = b.v.prim == 2u && b.per == 3, sprite = b.v.prim == 3u && b.per == 2;
    if (!tri && !sprite) {
        for (std::uint32_t i = 1; i <= b.prims; ++i) ends.push_back(i);
        return;
    }
    static constexpr std::uint32_t kMax = 64;  // primitives per group: bounds the tests at kMax per primitive
    PairShape group[kMax];
    std::uint32_t n = 0;
    const auto shape = [&](std::uint32_t i, PairShape &s) -> bool {  // false: draw it alone
        const HwVertex *v = b.verts.data() + static_cast<std::size_t>(i) * b.per;
        if (sprite) {
            // The cells [ceil(min), ceil(max) - 1] on each axis, in GS pixels (the offset moves both primitives alike).
            const auto cell_lo = [](std::int64_t a) { return a >= 0 ? (a + 15) / 16 : -((-a) / 16); };
            const std::int64_t ax = std::int64_t(v[0].x) - b.v.ofx, bx = std::int64_t(v[1].x) - b.v.ofx, ay = std::int64_t(v[0].y) - b.v.ofy, by = std::int64_t(v[1].y) - b.v.ofy;
            s.x0 = cell_lo(std::min(ax, bx)), s.x1 = cell_lo(std::max(ax, bx)) - 1;
            s.y0 = cell_lo(std::min(ay, by)), s.y1 = cell_lo(std::max(ay, by)) - 1;
            s.empty = s.x1 < s.x0 || s.y1 < s.y0;
            return true;
        }
        for (int k = 0; k < 3; ++k) s.x[k] = v[k].x, s.y[k] = v[k].y;
        const bool same = (s.x[0] == s.x[1] && s.y[0] == s.y[1]) || (s.x[1] == s.x[2] && s.y[1] == s.y[2]) || (s.x[0] == s.x[2] && s.y[0] == s.y[2]);
        if (same) {
            s.empty = true;
            return true;
        }
        s.empty = false;
        if (orient(s.x[0], s.y[0], s.x[1], s.y[1], s.x[2], s.y[2]) == 0) return false;
        s.x0 = std::min({s.x[0], s.x[1], s.x[2]}), s.x1 = std::max({s.x[0], s.x[1], s.x[2]});
        s.y0 = std::min({s.y[0], s.y[1], s.y[2]}), s.y1 = std::max({s.y[0], s.y[1], s.y[2]});
        return true;
    };
    for (std::uint32_t i = 0; i < b.prims; ++i) {
        PairShape s;
        const bool ok = shape(i, s);
        bool fits = ok && n < kMax;
        for (std::uint32_t m = 0; fits && m < n; ++m) fits = pair_apart(group[m], s, sprite);
        if (!fits && n) ends.push_back(i), n = 0;
        if (!ok) {
            ends.push_back(i + 1);  // alone
            continue;
        }
        group[n++] = s;
    }
    if (n) ends.push_back(b.prims);
}

// Records a batch (#91): its vertices into the frame's arena, one draw call for all its primitives (two-variant batches: two per group, #237).
void record_batch(Draws::Batch &b) {
    Draws &D = *g;
    const Staged vs = stage_alloc(b.verts.size() * sizeof(HwVertex));  // may submit: the batch is already out of the way
    std::memcpy(vs.ptr, b.verts.data(), b.verts.size() * sizeof(HwVertex));
    id<MTLRenderCommandEncoder> enc = draw_enc_raw(b.color, b.depth);
    std::vector<std::uint32_t> &ends = D.pair_ends;
    if (b.two) pair_groups(b, ends);
    const std::uint32_t calls = b.two ? 2 * static_cast<std::uint32_t>(ends.size()) : 1;  // (the early commits of #99 count draw calls)
    D.cur.calls += calls;
    D.since_commit += calls;
    if (g_batch_census && b.two) D.flushes["two-variant batches"] += 1, D.flushes["two-variant primitives"] += b.prims, D.flushes["two-variant groups"] += ends.size();
    // A slot of the scratch atlas (#90) moves the viewport and the scissor; the viewport keeps the size of the target the draw belongs to.
    [enc setViewport:MTLViewport{-b.mgx + b.ox, -b.mgy + b.oy, b.vw + 2 * b.mgx, b.vh + 2 * b.mgy, 0.0, 1.0}];
    [enc setDepthClipMode:MTLDepthClipModeClamp];
    [enc setScissorRect:MTLScissorRect{static_cast<NSUInteger>(static_cast<std::int64_t>(b.sc[0]) + b.ox), static_cast<NSUInteger>(static_cast<std::int64_t>(b.sc[1]) + b.oy), b.sc[2], b.sc[3]}];
    [enc setVertexBuffer:vs.buf offset:vs.off atIndex:0];
    if (b.zsrc) [enc setFragmentTexture:b.zsrc atIndex:0], wrote(b.zsrc);  // the integer Z32 target, written by the shader (#105)
    [enc setFragmentTexture:b.tex ? b.tex : D.dummy_tex atIndex:1];
    [enc setFragmentBytes:&b.view length:sizeof b.view atIndex:2];
    [enc setFragmentBuffer:D.tables offset:0 atIndex:3];
    if (b.has_clut) [enc setFragmentBytes:b.clut length:sizeof b.clut atIndex:4];
    else [enc setFragmentBuffer:D.no_clut offset:0 atIndex:4];
    bind_sources(enc, b.view.src, b.srcs);
    [enc setVertexBytes:&b.v length:sizeof b.v atIndex:1];
    [enc setFragmentBytes:&b.v length:sizeof b.v atIndex:1];
    [enc setRenderPipelineState:b.pso];
    if (b.dstate) [enc setDepthStencilState:b.dstate];
    if (!b.two) {
        [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:static_cast<NSUInteger>(b.prims) * b.vcount];
        return;
    }
    // Pass then fail variant (#124), group by group (#237).
    std::uint32_t i0 = 0;
    for (const std::uint32_t i1 : ends) {
        if (i0) {
            [enc setVertexBytes:&b.v length:sizeof b.v atIndex:1];
            [enc setFragmentBytes:&b.v length:sizeof b.v atIndex:1];
            [enc setRenderPipelineState:b.pso];
            if (b.dstate) [enc setDepthStencilState:b.dstate];
        }
        const NSUInteger start = static_cast<NSUInteger>(i0) * b.vcount, count = static_cast<NSUInteger>(i1 - i0) * b.vcount;
        [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:start vertexCount:count];
        [enc setVertexBytes:&b.v2 length:sizeof b.v2 atIndex:1];
        [enc setFragmentBytes:&b.v2 length:sizeof b.v2 atIndex:1];
        [enc setRenderPipelineState:b.pso2];
        if (b.dstate2) [enc setDepthStencilState:b.dstate2];
        [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:start vertexCount:count];
        i0 = i1;
    }
}

// Records the pending batch, or, when it is a strip of the colour-tile loop, queues it behind the others (#90, step 3).
void flush_batch(const char *why) {
    if (!g || !g->batch.prims || g->recording) return;  // (record_batch's stage_alloc flushes: the batch being recorded is already out of the way)
    if (g_batch_census) ++g->flushes[why];
    g->run.live = false;
    Draws::Batch &B = g->batch;
    if (B.defer) {
        g->deferred.push_back([b = std::make_shared<Draws::Batch>(B)] { record_batch(*b); });
    } else {
        g->recording = true;
        record_batch(B);
        g->recording = false;
    }
    // Emptied in place: the vertex storage stays, the other fields are set when the next primitive starts a batch (B.prims is 0 until then).
    B.prims = 0;
    B.verts.clear();
    B.color = B.depth = B.zsrc = B.tex = nil;
    B.srcs[0] = B.srcs[1] = B.srcs[2] = nil;
    B.pso = B.pso2 = nil;
    B.dstate = B.dstate2 = nil;
}

// Records the work that waited (in the order of the stream) and the atlas slot's contents into the scratch target's own texture, so that whoever reads what was deferred, or the
// scratch target, finds it in place. Called before anything that may touch the pages they read or write, and by every event that reads the targets (vblank, present, transfers).
void settle(const char *why) {
    Draws &D = *g;
    Draws::Atlas &A = D.atlas;
    flush_batch("settle");
    if (D.deferred.empty() && !A.dirty.any()) return;
    ++A.settles;
    ++A.why[why];
    std::vector<std::function<void()>> work = std::move(D.deferred);
    D.deferred.clear();
    D.def_w = BlockSet{};
    D.def_r = BlockSet{};
    D.def_cw = BlockSet{};
    D.def_cw_tex = nil;
    for (auto &f : work) f();
    {
        std::vector<std::function<void()>> tl = std::move(D.tail);
        D.tail.clear();
        D.tail_conv = nullptr, D.tail_conv_tex = nil;
        for (auto &f : tl) f();
    }
    if (A.dirty.any() && A.target && A.slot_valid) {
        if (A.cov_n != 64u * 32u) ++A.uncovered;
        id<MTLBlitCommandEncoder> blit = blit_enc("atlas copy-back");
        [blit copyFromTexture:A.tex sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake((A.cur % A.cols) * A.slot_w, (A.cur / A.cols) * A.slot_h, 0) sourceSize:MTLSizeMake(A.slot_w, A.slot_h, 1)
                    toTexture:A.target->tex destinationSlice:0 destinationLevel:0 destinationOrigin:MTLOriginMake(0, 0, 0)];
        wrote(A.target->tex);
        ++A.copy_backs;
    }
    A.dirty = PageSet{};
}

// Checked runs check each draw against the CPU renderer from the same input (the staged rectangle). Pages a draw or a CLUT load reads from the targets are loaded again from GS
// memory first for the same reason: the scene's small differences would otherwise spread through a palette (#75), and the comparison would no longer be the draw's own.
bool checked_run() { return g->options.check && g->options.scale_x == 1.0 && g->options.scale_y == 1.0; }

// The GS byte address of pixel (x, y) of a 32- or 16-bit buffer, as read_pixel addresses it.
std::uint32_t pixel_address(std::uint32_t psm, std::uint32_t bp, std::uint32_t bw, std::uint32_t x, std::uint32_t y) {
    const std::uint32_t *T = g->host_tables.data();
    const auto page = [&](std::uint32_t pw, std::uint32_t ph) { return bp * 256 + ((x / pw) + (y / ph) * std::max<std::uint32_t>(1, bw * 64 / pw)) * 8192; };
    std::uint32_t a;
    switch (psm) {
    case PSMCT16: a = page(64, 64) + T[4096 + (y & 63) * 64 + (x & 63)]; break;
    case PSMCT16S: a = page(64, 64) + T[8192 + (y & 63) * 64 + (x & 63)]; break;
    case PSMZ16: a = page(64, 64) + T[12288 + (y & 63) * 64 + (x & 63)]; break;
    case PSMZ16S: a = page(64, 64) + T[16384 + (y & 63) * 64 + (x & 63)]; break;
    case PSMZ32: case PSMZ24: a = page(64, 32) + T[2048 + (y & 31) * 64 + (x & 63)]; break;
    default: a = page(64, 32) + T[(y & 31) * 64 + (x & 63)]; break;
    }
    return a & (kMemorySize - 1);
}

// Copies CLUT entries into a new snapshot (a 512 x 1 texture of their raw values, the MSL's source kind 7) and points them there: those from source `which`, or with `all` every
// entry (values too). One small pass, drawn once per source read.
void snapshot_clut(int which, bool all) {
    Draws &D = *g;
    std::vector<int> srcs;
    for (const Draws::ClutEntry &e : D.clut)
        if (e.src >= 0 && (all || e.src == which) && std::find(srcs.begin(), srcs.end(), e.src) == srcs.end()) srcs.push_back(e.src);
    if (srcs.empty() && !all) return;
    if (D.def_w.any()) {
        // Entries read from pages that deferred work writes: that work is recorded first.
        bool read = false;
        for (const Draws::ClutEntry &e : D.clut)
            read = read || (e.src >= 0 && (all || e.src == which) && D.clut_srcs[static_cast<std::size_t>(e.src)].tex != D.atlas.tex && D.clut_srcs[static_cast<std::size_t>(e.src)].kind != 7 &&
                            D.def_w.any_run(e.v >> 8, 1));
        if (read) settle("snapshot");
    }
    @autoreleasepool {
        MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm width:512 height:1 mipmapped:false];
        td.usage = MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead;
        td.storageMode = MTLStorageModePrivate;
        id<MTLTexture> snap = [D.device newTextureWithDescriptor:td];
        MTLRenderPassDescriptor *pass = [MTLRenderPassDescriptor renderPassDescriptor];
        pass.colorAttachments[0].texture = snap;
        pass.colorAttachments[0].loadAction = MTLLoadActionClear;
        pass.colorAttachments[0].clearColor = MTLClearColorMake(0, 0, 0, 0);
        pass.colorAttachments[0].storeAction = MTLStoreActionStore;
        id<MTLRenderCommandEncoder> enc = pass_enc(pass, @"CLUT snapshot");
        [enc setViewport:MTLViewport{0.0, 0.0, 512.0, 1.0, 0.0, 1.0}];
        [enc setRenderPipelineState:D.snap_pso];
        [enc setFragmentBuffer:D.tables offset:0 atIndex:3];
        const std::uint32_t zero[4] = {};
        [enc setFragmentBytes:zero length:sizeof zero atIndex:4];
        const std::size_t draws = std::max<std::size_t>(srcs.size(), 1);
        for (std::size_t n = 0; n < draws; ++n) {
            std::vector<std::uint32_t> tags(1024, 0);
            for (std::uint32_t x = 0; x < 512; ++x) {
                const Draws::ClutEntry &e = D.clut[x];
                if (!srcs.empty() && e.src == srcs[n]) tags[x] = e.half ? 2u : e.rgb ? 4u : 3u, tags[512 + x] = e.v;
                else if (all && n == 0 && e.src < 0) tags[x] = 1u, tags[512 + x] = e.v;
            }
            ViewUniforms w{};
            id<MTLTexture> tex[3] = {nil, nil, nil};
            if (!srcs.empty()) {
                const Draws::ClutSrc &cs = D.clut_srcs[static_cast<std::size_t>(srcs[n])];
                const bool one = cs.kind == 7;
                w.src[2] = {cs.bp, cs.bw, cs.kind, static_cast<std::uint32_t>(cs.tex.width), static_cast<std::uint32_t>(cs.tex.height),
                            one ? 1.0f : static_cast<float>(D.options.scale_x), one ? 1.0f : static_cast<float>(D.options.scale_y), cs.ox, cs.oy};
                tex[2] = cs.tex;
            }
            [enc setFragmentBytes:&w length:sizeof w atIndex:2];
            [enc setFragmentBytes:tags.data() length:tags.size() * 4 atIndex:5];
            bind_sources(enc, w.src, tex);
            [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
        }
        const int at = static_cast<int>(D.clut_srcs.size());
        D.clut_srcs.push_back({snap, 0, 0, 7});
        D.clut_compact = false;
        for (std::uint32_t x = 0; x < 512; ++x) {
            Draws::ClutEntry &e = D.clut[x];
            if ((e.src >= 0 && std::find(srcs.begin(), srcs.end(), e.src) != srcs.end()) || (all && e.src < 0)) e.src = at, e.v = x;
        }
    }
    ++D.totals.x_snaps;
}

// Before anything draws into `t` over `pages`: CLUT entries that live there are copied out first (#82).
void before_write(Target &t, const PageSet &pages) {
    Draws &D = *g;
    if (!t.tex) return;
    for (std::size_t s = 0; s < D.clut_srcs.size(); ++s) {
        if (D.clut_srcs[s].tex != t.tex) continue;
        bool hit = false;
        for (const Draws::ClutEntry &e : D.clut) hit = hit || (e.src == static_cast<int>(s) && pages.test((e.v >> 13) % kPages));
        if (hit) snapshot_clut(static_cast<int>(s), false), ++t.snaps;
    }
}

// Sources no entry uses any more are released (indices kept stable by compacting).
void compact_clut() {
    Draws &D = *g;
    std::vector<int> &map = D.clut_map;
    std::vector<Draws::ClutSrc> &kept = D.clut_kept;
    map.assign(D.clut_srcs.size(), -1);
    kept.clear();
    for (Draws::ClutEntry &e : D.clut) {
        if (e.src < 0) continue;
        int &m = map[static_cast<std::size_t>(e.src)];
        if (m < 0) m = static_cast<int>(kept.size()), kept.push_back(std::move(D.clut_srcs[static_cast<std::size_t>(e.src)]));  // (moved: no retain of its texture)
        e.src = m;
    }
    D.clut_srcs.swap(kept);
    kept.clear();  // (the sources no entry uses: their snapshots are released now)
    D.clut_compact = true;
}

// The CLUT as GS memory has it (a state load, a reset, the start): every entry a value.
void clut_from_state() {
    Draws &D = *g;
    for (std::uint32_t i = 0; i < 512; ++i) D.clut[i] = {-1, g_state.clut[i], false, false}, D.clut_values[i] = g_state.clut[i];
    D.clut_srcs.clear();
    D.clut_compact = true;
}

// Pages of `t` loaded again from GS memory in a checked run (see checked_run).
void seed(Target &t, const PageSet &pages, bool clut) {
    if (!pages.any()) return;
    load_pages(t, pages, false);
    (clut ? g->totals.x_clut_seeded : g->totals.x_seeded) += pages.count();
}


// The pixel layout class of a target: targets of one class at the same base and width hold each GS pixel at the same place.
int layout_class(const Target &t) {
    switch (t.psm) {
    case PSMCT16: return 1;
    case PSMCT16S: return 2;
    case PSMZ32: case PSMZ24: return 3;
    case PSMZ16: return 4;
    case PSMZ16S: return 5;
    default: return 0;
    }
}

// Pages that other targets own, converted into `t` from them on the GPU (#81): one pass, a draw per page under its scissor, each target pixel reading its GS pixel's address in
// the owner. In a checked run the owners' pages are loaded again from GS memory first, so that --hw-check-targets compares the conversion itself.
// One owner's part of a page conversion (#81): its source binding, the scissor rectangles in the destination, and for a Z24 owner GS memory's bytes above (#101).
struct ConvPer {
    ViewUniforms w{};
    ConvArgs a{};
    __strong id<MTLTexture> tex = nil;
    std::vector<MTLScissorRect> rects;
    std::shared_ptr<std::vector<std::uint32_t>> hb;  // the MSL's high-byte buffer (Conv::hi)
};

// Records a conversion: into `ttex` in a pass of its own or the draw pass being prepared (hint_depth / hint_color), or (`strip_pass`, a Z32 destination) inside the strips' pass
// over `hint_color`, writing the integer Z from the fragment as fs_load_z32 does.
void record_conv(const std::vector<ConvPer> &per, int kind, id<MTLTexture> ttex, id<MTLTexture> hint_depth, id<MTLTexture> hint_color, bool strip_pass) {
    Draws &D = *g;
    @autoreleasepool {
        // The high bytes go into the arena first: staging may submit, and nothing is open yet.
        std::vector<Staged> st(per.size());
        for (std::size_t i = 0; i < per.size(); ++i)
            if (per[i].hb) {
                st[i] = stage_alloc(per[i].hb->size() * 4);
                std::memcpy(st[i].ptr, per[i].hb->data(), per[i].hb->size() * 4);
            }
        id<MTLRenderCommandEncoder> enc;
        id<MTLRenderPipelineState> pso = D.conv_pso[kind];
        double vw = ttex.width, vh = ttex.height;
        if (strip_pass) {
            enc = draw_enc(hint_color, nil);
            pso = D.conv_pso_zi;
            vw = hint_color.width, vh = hint_color.height;
            [enc setFragmentTexture:ttex atIndex:0];
            wrote(ttex);  // written by the shader (#105)
        } else if (kind == 0) {
            enc = draw_enc(ttex, hint_depth);
            if (hint_depth) pso = D.conv_pso_d, [enc setDepthStencilState:depth_state(MTLCompareFunctionAlways, false)];
        } else if (kind == 2 && hint_depth == ttex && hint_color) {
            enc = draw_enc(hint_color, ttex);
            pso = D.conv_pso_z;
        } else {
            MTLRenderPassDescriptor *pass = [MTLRenderPassDescriptor renderPassDescriptor];
            if (kind == 2) {
                pass.depthAttachment.texture = ttex;
                pass.depthAttachment.loadAction = MTLLoadActionLoad;
                pass.depthAttachment.storeAction = MTLStoreActionStore;
            } else {
                pass.colorAttachments[0].texture = ttex;
                pass.colorAttachments[0].loadAction = MTLLoadActionLoad;
                pass.colorAttachments[0].storeAction = MTLStoreActionStore;
            }
            enc = pass_enc(pass, @"Pages from another target");
        }
        [enc setViewport:MTLViewport{0.0, 0.0, vw, vh, 0.0, 1.0}];
        [enc setDepthClipMode:MTLDepthClipModeClamp];
        [enc setRenderPipelineState:pso];
        if (kind == 2) [enc setDepthStencilState:depth_state(MTLCompareFunctionAlways, true)];
        [enc setFragmentBuffer:D.tables offset:0 atIndex:3];
        const std::uint32_t zero[4] = {};
        [enc setFragmentBytes:zero length:sizeof zero atIndex:4];
        for (std::size_t i = 0; i < per.size(); ++i) {
            const ConvPer &u = per[i];
            if (u.rects.empty()) continue;
            ViewUniforms w = u.w;
            __strong id<MTLTexture> tex[3] = {u.tex, nil, nil};
            [enc setFragmentBytes:&w length:sizeof w atIndex:2];
            [enc setFragmentBytes:&u.a length:sizeof u.a atIndex:0];
            if (u.hb) [enc setFragmentBuffer:st[i].buf offset:st[i].off atIndex:6];
            else [enc setFragmentBuffer:D.no_clut offset:0 atIndex:6];  // (any buffer: Conv::hi is 0, it is not read)
            bind_sources(enc, w.src, tex);
            for (const MTLScissorRect &rc : u.rects) {
                [enc setScissorRect:rc];
                [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
                D.totals.z_inpass += strip_pass;
            }
        }
    }
}

// Queues a conversion pass for the end of the settle; right after another one into the same texture it is added to that pass (the sources are other targets' textures and the
// rectangles are drawn in the order they were queued, so the picture is the same).
void tail_conv_add(std::vector<ConvPer> outside, id<MTLTexture> ttex) {
    Draws &D = *g;
    if (D.tail_conv && D.tail_conv_tex == ttex && !D.tail.empty() && D.tail_conv_idx == D.tail.size() - 1) {
        auto v = std::static_pointer_cast<std::vector<ConvPer>>(D.tail_conv);
        for (ConvPer &u : outside) v->push_back(std::move(u));
        return;
    }
    auto v = std::make_shared<std::vector<ConvPer>>(std::move(outside));
    D.tail_conv = v, D.tail_conv_tex = ttex, D.tail_conv_idx = D.tail.size();
    D.tail.push_back([v, ttex] { record_conv(*v, 1, ttex, nil, nil, false); });
}

void convert_pages(Target &t, const PageSet &pages) {
    Draws &D = *g;
    Totals &T = D.totals;
    std::vector<Target *> owners;
    pages.each([&](std::uint32_t p) {
        if (std::find(owners.begin(), owners.end(), D.owner[p]) == owners.end()) owners.push_back(D.owner[p]);
    });
    if (checked_run())
        for (Target *o : owners) {
            PageSet mine;
            pages.each([&](std::uint32_t p) { if (D.owner[p] == o) mine.set(p); });
            seed(*o, mine, false);
        }
    const int kind = !t.depth ? 0 : t.psm == PSMZ32 ? 1 : 2;
    if (!(D.defer_ctx && kind == 0 && !D.hint_depth) && (!D.deferred.empty() || D.atlas.dirty.any())) {
        if (pages_hit(D.def_w, pages) || pages_hit(D.def_r, pages) || pages_hit(D.def_cw, pages) || pages.intersects(D.atlas.dirty)) settle("convert");
    }
    // The colour-tile loop's Z32 pages (a strip's integer Z, #92): converted inside the strips' pass when they wait for it, as loads are (#101).
    static const bool no_zdefer_env = std::getenv("PS2_HW_NO_ZDEFER") != nullptr;
    const bool zpass = kind == 1 && D.defer_z && D.conv_pso_zi && D.hint_color && !D.hint_atlas && !no_zdefer_env;
    std::uint32_t pw, ph;
    page_dims(t.psm, pw, ph);
    const std::uint32_t pr = hwpages::per_row(t.bw, pw);
    const double sx = D.options.scale_x, sy = D.options.scale_y;
    const std::uint8_t *mem = memory();
    // The pass is planned here, in the order of the stream (owners as they are now), and recorded now or, for the colour-tile loop's strips, with the work deferred behind them (#90).
    std::vector<ConvPer> per, outside;  // outside: rectangles of an in-pass conversion that the strips' colour attachment does not reach
    std::vector<std::uint32_t> runs;  // the first block of each logical page written (only a deferred conversion marks them)
    const std::uint32_t cw = zpass ? static_cast<std::uint32_t>(D.hint_color.width) : 0, ch = zpass ? static_cast<std::uint32_t>(D.hint_color.height) : 0;
    for (Target *o : owners) {
        ConvPer u;
        for (SrcUniforms &s : u.w.src) s = {0, 0, 0, 1, 1, 1.0f, 1.0f, 0, 0};
        u.w.src[0] = src_of(*o);
        u.tex = o->tex;
        // From a Z24 owner the pixels are read where the write-back would have taken them (the GS pixel's centre), so the result is what the load from GS memory made.
        const bool same = layout_class(*o) == layout_class(t) && o->bp == t.bp && o->bw == t.bw && !keeps_no_high_byte(o);
        // A Z24 owner has no byte above its 24 bits: a destination that keeps one takes GS memory's (#101), as GS memory has it now, which is what a write-back would have left.
        const bool hi = keeps_no_high_byte(o) && !keeps_no_high_byte(&t);
        u.a = ConvArgs{static_cast<float>(sx), static_cast<float>(sy), t.bp, t.bw, t.psm, same ? 1u : 0u, hi ? 1u : 0u, 0u};
        if (hi) {
            u.hb = std::make_shared<std::vector<std::uint32_t>>(512, 0u);
            std::vector<std::uint32_t> &hb = *u.hb;
            std::uint32_t slots = 0;
            pages.each([&](std::uint32_t p) {
                if (D.owner[p] != o) return;
                hb[p] = ++slots;
                const std::uint8_t *pg = mem + static_cast<std::size_t>(p) * 8192;
                for (std::uint32_t w = 0; w < 2048; w += 4)
                    hb.push_back(pg[w * 4 + 3] | (pg[w * 4 + 7] << 8) | (pg[w * 4 + 11] << 16) | (static_cast<std::uint32_t>(pg[w * 4 + 15]) << 24));
            });
            T.x_z24_pages += slots;
        }
        ConvPer away = u;
        std::uint32_t n = 0;
        hwpages::each_logical(t.psm, t.bw, t.bp, 0, 0, t.w1 - 1, t.h1 - 1, [&](std::uint32_t logical, std::uint32_t p) {
            if (!pages.test(p) || D.owner[p] != o) return;
            const std::uint32_t x0 = (logical % pr) * pw, y0 = (logical / pr) * ph, x1 = std::min(x0 + pw, t.w1) - 1, y1 = std::min(y0 + ph, t.h1) - 1;
            const auto lo = [](std::uint32_t v, double s) { return static_cast<std::uint32_t>(std::max(0.0, std::ceil(v * s - 0.5))); };
            const std::uint32_t X0 = lo(x0, sx), Y0 = lo(y0, sy);
            const std::uint32_t X1 = std::min<std::uint32_t>(lo(x1 + 1, sx), static_cast<std::uint32_t>(t.tex.width)), Y1 = std::min<std::uint32_t>(lo(y1 + 1, sy), static_cast<std::uint32_t>(t.tex.height));
            if (X1 <= X0 || Y1 <= Y0) return;
            const MTLScissorRect rc{X0, Y0, X1 - X0, Y1 - Y0};
            (zpass && (X1 > cw || Y1 > ch) ? away : u).rects.push_back(rc);
            runs.push_back(t.bp + 32u * logical);
            ++n;
        });
        T.x_conv_pages += n;
        T.x_conv_same += same ? n : 0;
        T.x_conv_kinds[t.psm | (o->psm << 8) | (t.depth ? 1u << 16 : 0u) | (o->depth ? 1u << 17 : 0u) | (same ? 1u << 18 : 0u)] += n;
        if (!away.rects.empty()) outside.push_back(std::move(away));
        per.push_back(std::move(u));
    }
    ++T.x_conv_passes;
    id<MTLTexture> ttex = t.tex, hint_depth = D.hint_depth, hint_color = D.hint_color;
    if (D.defer_ctx && kind == 0 && !hint_depth) {
        // It reads the owners' pages and writes pages of `t` that no draw reads until the strips own them (they are drawn from the owner's texture until then).
        for (const std::uint32_t b : runs) D.def_r.set_run(b, 32), D.def_cw.set_run(b, 32);
        D.def_cw_tex = ttex;
        ++D.atlas.convs;
        D.deferred.push_back([per = std::move(per), ttex, hint_depth, hint_color] { record_conv(per, 0, ttex, hint_depth, hint_color, false); });
    } else if (zpass) {
        // Whoever reads or writes these Z pages before the strips are recorded settles first (as for a load, #92). Rectangles the strips' pass cannot reach (aliases of a page
        // elsewhere in the target) are converted in a pass of their own at the end of the settle.
        pages.each([&](std::uint32_t p) { D.def_w.set_run(p * 32u, 32); });
        D.deferred.push_back([per = std::move(per), outside = std::move(outside), ttex, hint_color] {
            record_conv(per, 1, ttex, nil, hint_color, true);
            if (!outside.empty()) tail_conv_add(outside, ttex);
        });
    } else {
        record_conv(per, kind, ttex, hint_depth, hint_color, false);
    }
}

// kTsrc 5 (#240): a replacement read over its region, the texture decoded from GS memory elsewhere. It reads no target.
constexpr std::uint32_t kTsrcReplace = 5;

// Where a textured draw's texels come from.
struct TexPlan {
    std::uint32_t tsrc = 0;            // the MSL's kTsrc
    Draws::TexEntry *tex = nullptr;    // tsrc 0 and 1
    ViewUniforms view{};
    // plan_clut filled clut[clut_lo, clut_lo + clut_n) (an indexed texture), the only entries the shader reads (texel_of: CSA * 16 + a 4-bit index, or an 8-bit index);
    // otherwise the draw reads no palette and binds zeros.
    bool has_clut = false;
    std::uint32_t clut_lo = 0, clut_n = 0;
    std::uint32_t clut[512];
    __strong id<MTLTexture> srcs[3] = {nil, nil, nil};
    bool clut_drawn = false;
    bool loop = false;                 // see Pending
    bool uv_box = false;               // the texture's pages are those its vertices' UVs reach (#98): the next primitive may reach others, so no run starts from it
    bool by_uv = false;                // the plan was decided by the vertices' UVs (the UV box tried, taken or not; read in place because the UVs stay inside the target): no run
    int reads = 0;                     // 1: targets; 2: also the target it draws into
    // Copies of the regions of the targets the draw writes that it reads, made in its command buffer before the pass (scaled pixels).
    struct Copy {
        id<MTLTexture> from = nil, to = nil;
        std::uint32_t x = 0, y = 0, w = 0, h = 0;
    };
    std::vector<Copy> copies;
};

// The CLUT entries an indexed texture reads for the shader: their values, or their GS addresses in one source (a snapshot is made first when they come from several, or some are
// values). Returns whether any came from a target.
// The compute renderer's rule for a sprite (gs.wgsl, shade_at): a sprite that point-samples (no bilinear, or a texture in a direct format) reads its texel at the GS pixel's
// centre along an axis where the texture steps by at least a texel per GS pixel; magnified, or filtered from a palette, it reads at the sample (#60).
bool no_snap() {
    static const bool off = std::getenv("PS2_HW_NO_SNAP") != nullptr;
    return off;
}

// PS2_HW_COLOR32=1 (#145, off by default): the CT16 display buffers keep 8 bits per colour channel. GT4's races reach the PCRTC through the CT16 buffers 0x0 / 0x1180
// (the CT32 scene at 0x1A40 copied into them, the HUD drawn over it, all dithered), and at 2.5x-5x their 5-bit channels show as banding and the dither's grain in skies and
// paint gradients; the menus, the title and the car select show a CT24 buffer and do not change. The targets are RGBA8 textures already, so a draw into a CT16 buffer the
// PCRTC has read out skips the dither (#130) and the truncation, and the read-out shows the 8 bits. The HUD stays where and as it is drawn, and GS memory's layout does not
// change. The alpha stays one bit, a frame mask keeps whole 5-bit fields, and what leaves the target in GS formats (write-back, reads through GS addresses) is packed to
// 16 bits as before. Other CT16 targets (the race's 0x34C0 / 0x39E0) are untouched.
bool color32() {
    static const bool on = [] {
        const char *e = std::getenv("PS2_HW_COLOR32");
        return e && *e && std::strcmp(e, "0") != 0;
    }();
    return on;
}

// The frame buffers the PCRTC read out lately (#145): a game double-buffers, so the buffer drawn into is the one shown the frame before. Bases in blocks, ~0 for none.
std::uint32_t g_shown[4] = {~0u, ~0u, ~0u, ~0u};

void note_shown(const DisplayRegs &r) {
    for (int i = 0; i < 2; ++i) {
        if (!((r.pmode >> i) & 1u)) continue;
        const std::uint32_t bp = (static_cast<std::uint32_t>(r.dispfb[i]) & 0x1FFu) * 32u;
        if (std::find(std::begin(g_shown), std::end(g_shown), bp) != std::end(g_shown)) continue;
        std::move(g_shown + 1, std::end(g_shown), g_shown);
        g_shown[3] = bp;
    }
}

bool shown(std::uint32_t fbp) { return std::find(std::begin(g_shown), std::end(g_shown), fbp) != std::end(g_shown); }

// PS2_HW_DITHER=gs: the DIMX matrix indexed by the GS pixel instead of the target pixel (#130), for comparisons above 1x.
bool dither_gs() {
    static const bool on = [] {
        const char *e = std::getenv("PS2_HW_DITHER");
        return e && std::strcmp(e, "gs") == 0;
    }();
    return on;
}

// A reduction (#156): a bilinear FST sprite that reads the target it draws into in place above 1x (`self_read`) and takes more than one texel per GS pixel on both axes.
// GT4 measures how visible each light is that way: a 10 x 10 square of the scene's alpha copied into a 64 x 64 target, then halved into itself 10 -> 5 -> 4 -> 2 -> 1,
// and the one texel left read into the flare table the EE downloads. At the target's own pixels a 2:1 bilinear read averages two target pixels, not two GS texels:
// with the sample grid's snap (#60) it lands on one pixel at 2x and between the wrong pair at 2.5x, the error grows over the four halvings, and partly occluded lamps
// flared brighter or dimmer than at 1x (alpha mean |d| 41 at 2x, 17 at 2.5x). Such a draw takes the GS texels at their centres (the pixel `src_at` reads, where
// write-backs are taken) and its UV at the GS pixel's centre, so every target pixel of a GS pixel holds the 1x value and a later read at any target pixel of it
// (the table's bilinear read of texel 0, CLAMP) gets that value. The output of a reduction has no detail a GS pixel cannot hold. Not taken: the grid and replay labels'
// self-reads halve one axis only (picture), and the car select's 2:1 copy of the scene reads another target (picture, read once, no chain). STQ sprites are not taken
// (none reduces in the captures). PS2_HW_NO_REDUCE=1 reads them at the target's pixels again, for comparisons.
bool reduction(const Cfg &c, const Vertex *v, bool self_read) {
    static const bool off = std::getenv("PS2_HW_NO_REDUCE") != nullptr;
    if (off || !self_read || c.prim != 6 || !c.tme || !c.bilinear || !c.fst) return false;
    const auto span = [](std::uint32_t a, std::uint32_t b) { return a > b ? a - b : b - a; };
    const std::uint32_t dx = span(v[0].x, v[1].x), dy = span(v[0].y, v[1].y), du = span(v[0].u, v[1].u), dv = span(v[0].v, v[1].v);   // 12.4 and 14.4 / 16: both 1/16
    return dx && dy && du > dx && dv > dy;
}

bool sprite_point(const Cfg &c) {
    const bool direct = c.tpsm == 0x00 || c.tpsm == 0x01 || c.tpsm == 0x02 || c.tpsm == 0x0A || c.tpsm >= 0x30;
    return c.prim == 6 && c.tme && (!c.bilinear || direct);
}

// Whether a sprite's in-place read (kTsrc 3) of the target it draws into lands, for every target pixel it covers, on that pixel itself (#129), along one axis: `a0`, `a1`
// are the vertices' coordinates (GS 12.4, the offset taken off), `t0`, `t1` their FST texel coordinates (12.4), `s` the scale. The shader's arithmetic, at the fragment of
// target pixel X in GS pixel p = floor((X + 0.5) / s): u = (X + 0.5 + snap(p)) / s + d, with d the texture's offset from the pixel's own coordinate (a 1:1 sprite drawn
// as GS draws it, u = x + 0.5 at the pixel centre, has d = 0), and the texel is target pixel floor(u * s + s / 256) = floor(X + 0.5 + snap + d * s + s / 256). It is X
// when 0 <= 0.5 + snap + d * s + s / 256 < 1, which depends on the scale: the 12.4 offsets are coarse, and above 1x half a GS texel off is a neighbouring target pixel,
// so the test runs on the scaled grid, GS pixel by GS pixel. The texel the GS reads, p, must also be one the wrap mode leaves where it is.
bool own_axis(std::int32_t a0, std::int32_t a1, std::uint32_t t0, std::uint32_t t1, double s, int wrap, std::uint32_t size, std::uint32_t mn, std::uint32_t mx, std::uint32_t limit) {
    if (static_cast<std::int64_t>(t0) - a0 != static_cast<std::int64_t>(t1) - a1 || a0 == a1 || wrap == 3) return false;
    const double d = (static_cast<double>(static_cast<std::int64_t>(t0) - a0) - 8.0) / 16.0;
    // Target pixels whose centre lies in the sprite, ties on both edges included: a superset of what the rasteriser covers. The vertex shader puts the edges where it does:
    // at ceil(GS coordinate) in gpix above 1x (whole GS pixels, #161), at the GS coordinate + 0.5 at 1x.
    const double lo = s > 1.0 ? std::ceil(std::min(a0, a1) / 16.0) : std::min(a0, a1) / 16.0 + 0.5;
    const double hi = s > 1.0 ? std::ceil(std::max(a0, a1) / 16.0) : std::max(a0, a1) / 16.0 + 0.5;
    const long X0 = static_cast<long>(std::ceil(lo * s - 0.5)), X1 = static_cast<long>(std::floor(hi * s - 0.5));
    if (X1 < X0) return false;
    const long p0 = static_cast<long>(std::floor((X0 + 0.5) / s)), p1 = static_cast<long>(std::floor((X1 + 0.5) / s));
    const long tlo = wrap == 2 ? static_cast<long>(mn) : 0, thi = wrap == 2 ? static_cast<long>(mx) : static_cast<long>(size) - 1;
    if (p0 < std::max(tlo, 0l) || p1 > std::min(thi, static_cast<long>(limit) - 1)) return false;
    const float sf = static_cast<float>(s);
    const bool snap = !no_snap();
    for (long p = p0; p <= p1; ++p) {
        float sn = 0.0f;
        if (snap) {
            const float f = (static_cast<float>(p) + 0.5f) * sf;
            sn = f - std::floor(f) - 0.5f;
        }
        const double at = 0.5 + sn + d * s + s / 256.0;
        if (at < 1.0 / 1024 || at > 1.0 - 1.0 / 64) return false;   // margins for the shader's float arithmetic
    }
    return true;
}

bool plan_clut(const Cfg &c, TexPlan &pl, const Target &color, const Target *zt) {
    Draws &D = *g;
    const bool eight = c.tpsm == PSMT8 || c.tpsm == PSMT8H;
    const std::uint32_t lo = eight ? 0u : (c.csa & 15u) * 16u, n = eight ? 256u : 16u;
    const auto scan = [&](int &src, bool &values, bool &many) {
        src = -1, values = false, many = false;
        for (std::uint32_t i = lo; i < lo + n; ++i) {
            const Draws::ClutEntry &e = D.clut[i & 511u];
            if (e.src < 0) values = true;
            else if (src < 0) src = e.src;
            else many = many || src != e.src;
        }
    };
    int src;
    bool values, many;
    scan(src, values, many);
    pl.has_clut = true, pl.clut_lo = lo, pl.clut_n = n;
    if (src < 0) {
        std::memcpy(pl.clut + lo, D.clut_values + lo, n * 4);
        return false;
    }
    if (values || many) {
        snapshot_clut(-1, true);
        scan(src, values, many);
    }
    // Entries in a target the draw draws into are copied out first: a pass cannot sample its own attachments (a draw into the scratch atlas has the atlas as its attachment).
    {
        const id<MTLTexture> t = D.clut_srcs[static_cast<std::size_t>(src)].tex;
        const bool own = D.to_atlas ? t == D.atlas.tex : t == color.tex;
        if (own || (zt && t == zt->tex)) {
            snapshot_clut(src, false);
            ++color.snaps;
            scan(src, values, many);
        }
    }
    const Draws::ClutSrc &cs = D.clut_srcs[static_cast<std::size_t>(src)];
    const bool one = cs.kind == 7;
    pl.view.clut_addr = 1;
    pl.view.src[2] = {cs.bp, cs.bw, cs.kind, static_cast<std::uint32_t>(cs.tex.width), static_cast<std::uint32_t>(cs.tex.height), one ? 1.0f : static_cast<float>(D.options.scale_x),
                      one ? 1.0f : static_cast<float>(D.options.scale_y), cs.ox, cs.oy};
    pl.srcs[2] = cs.tex;
    for (std::uint32_t i = lo; i < lo + n; ++i) pl.clut[i] = D.clut[i].src == src ? D.clut[i].v | (D.clut[i].half ? 0x80000000u : 0u) | (D.clut[i].rgb ? 0x40000000u : 0u) : 0u;
    return true;
}

// A scratch texture for copies, by pixel format.
id<MTLTexture> copy_texture(id<MTLTexture> like, std::uint32_t w, std::uint32_t h) {
    Draws &D = *g;
    const int k = like.pixelFormat == MTLPixelFormatR32Uint ? 1 : like.pixelFormat == MTLPixelFormatDepth32Float ? 2 : 0;
    __strong id<MTLTexture> &t = D.copies[k];
    if (!t || t.width < w || t.height < h) {
        MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:like.pixelFormat width:std::max<NSUInteger>(w, t ? t.width : 0)
                                                                                     height:std::max<NSUInteger>(h, t ? t.height : 0) mipmapped:false];
        td.usage = MTLTextureUsageShaderRead;
        td.storageMode = MTLStorageModePrivate;
        t = [D.device newTextureWithDescriptor:td];
    }
    return t;
}

// PS2_HW_STALE=1 (#97): why a textured draw went to the CPU renderer.
void note_left(const char *why, const Cfg &c, const PageSet &tp) {
    static const bool on = std::getenv("PS2_HW_STALE") != nullptr;
    if (!on) return;
    static int n = 0;
    if (n++ >= 40) return;
    std::fprintf(stderr, "[hw] draw %llu left to the CPU renderer: %s (texture bp %X bw %u psm %02X %ux%u, %u pages)\n", static_cast<unsigned long long>(g->totals.draws - 1), why, c.tbp, c.tbw, c.tpsm,
                 1u << c.tw, 1u << c.th, tp.count());
}

// The pages of a draw's texture its vertices' UVs reach (#98): the texels a point sample (floor(u)) or a bilinear one (floor(u - 0.5) and the next) can read from the UV range,
// through the wrap mode (repeat wraps the range around, in at most two parts per axis); false when that is the whole extent anyway (region repeat, a Q that is not positive,
// a range as wide as the texture). FST: u / 16. STQ: s / q * 2^TW over every pair of a vertex's s and q (a sprite takes its Q from one vertex), which holds the
// perspective-correct interpolation of any point of the primitive, with one more texel each side for float rounding. uv_texels gives the texel ranges per axis
// (xs[i] = {lo, hi}, nx of them), uv_box_pages the pages they cover.
bool uv_texels(const Cfg &c, const Vertex *v, int nverts, std::uint32_t tw, std::uint32_t th, long xs[2][2], int &nx, long ys[2][2], int &ny) {
    if (nverts <= 0) return false;
    double u0 = 1e30, u1 = -1e30, v0 = 1e30, v1 = -1e30;
    double slack = 0.0;
    if (c.fst) {
        for (int k = 0; k < nverts; ++k)
            u0 = std::min(u0, v[k].u / 16.0), u1 = std::max(u1, v[k].u / 16.0), v0 = std::min(v0, v[k].v / 16.0), v1 = std::max(v1, v[k].v / 16.0);
    } else {
        double s0 = 1e30, s1 = -1e30, t0 = 1e30, t1 = -1e30, q0 = 1e30, q1 = -1e30;
        for (int k = 0; k < nverts; ++k) {
            if (!std::isfinite(v[k].s) || !std::isfinite(v[k].t) || !std::isfinite(v[k].q) || !(v[k].q > 0.0f)) return false;
            s0 = std::min(s0, static_cast<double>(v[k].s)), s1 = std::max(s1, static_cast<double>(v[k].s));
            t0 = std::min(t0, static_cast<double>(v[k].t)), t1 = std::max(t1, static_cast<double>(v[k].t));
            q0 = std::min(q0, static_cast<double>(v[k].q)), q1 = std::max(q1, static_cast<double>(v[k].q));
        }
        const double W = static_cast<double>(1u << c.tw), H = static_cast<double>(1u << c.th);
        u0 = std::min({s0 / q0, s0 / q1, s1 / q0, s1 / q1}) * W, u1 = std::max({s0 / q0, s0 / q1, s1 / q0, s1 / q1}) * W;
        v0 = std::min({t0 / q0, t0 / q1, t1 / q0, t1 / q1}) * H, v1 = std::max({t0 / q0, t0 / q1, t1 / q0, t1 / q1}) * H;
        slack = 1.0;
    }
    struct Range { long lo, hi; };
    // The texel ranges of one axis, inside [0, size).
    const auto ranges = [&](double a, double b, int mode, std::uint32_t size, std::uint32_t mn, std::uint32_t mx, Range out_r[2], int &n) {
        if (!(a > -1e9 && b < 1e9)) return false;
        long l = c.bilinear ? static_cast<long>(std::floor(a - 0.5)) : static_cast<long>(std::floor(a));
        // A sprite's far edge is exclusive (its pixels' UVs stay below it); other primitives can reach a vertex's UV at a pixel centre.
        const bool open = c.prim == 6 && b > a;
        long h = c.bilinear ? static_cast<long>(std::floor(b - 0.5)) + 1 : open ? static_cast<long>(std::ceil(b)) - 1 : static_cast<long>(std::floor(b));
        l -= static_cast<long>(slack), h += static_cast<long>(slack);
        const long sz = static_cast<long>(size);
        n = 1;
        switch (mode) {
        case 0:
            if (h - l + 1 >= sz) return false;
            {
                const long lw = ((l % sz) + sz) % sz, hw = lw + (h - l);
                if (hw < sz) out_r[0] = {lw, hw};
                else out_r[0] = {lw, sz - 1}, out_r[1] = {0, hw - sz}, n = 2;
            }
            return true;
        case 1: l = std::max(l, 0l), h = std::min(h, sz - 1); break;
        case 2: l = std::max(l, static_cast<long>(mn)), h = std::min(h, static_cast<long>(mx)); break;
        default: return false;
        }
        if (h < l) l = h = std::clamp(l, 0l, sz - 1);  // (a range clamped away: the edge texel)
        out_r[0] = {std::clamp(l, 0l, sz - 1), std::clamp(h, 0l, sz - 1)};
        return true;
    };
    Range xr[2], yr[2];
    if (!ranges(u0, u1, c.wms, tw, c.minu, c.maxu, xr, nx) || !ranges(v0, v1, c.wmt, th, c.minv, c.maxv, yr, ny)) return false;
    for (int i = 0; i < nx; ++i) xs[i][0] = xr[i].lo, xs[i][1] = xr[i].hi;
    for (int i = 0; i < ny; ++i) ys[i][0] = yr[i].lo, ys[i][1] = yr[i].hi;
    return true;
}

bool uv_box_pages(const Cfg &c, const Vertex *v, int nverts, std::uint32_t tw, std::uint32_t th, PageSet &out) {
    long xr[2][2], yr[2][2];
    int nx = 0, ny = 0;
    if (!uv_texels(c, v, nverts, tw, th, xr, nx, yr, ny)) return false;
    out = PageSet{};
    for (int i = 0; i < nx; ++i)
        for (int j = 0; j < ny; ++j)
            out |= hwpages::pages_of(c.tpsm, c.tbp, c.tbw, static_cast<std::uint32_t>(xr[i][0]), static_cast<std::uint32_t>(yr[j][0]), static_cast<std::uint32_t>(xr[i][1]),
                                     static_cast<std::uint32_t>(yr[j][1]));
    return true;
}

// The source of each page of a textured draw's texture, and how the shader reads it. False leaves the draw to the CPU renderer (counted).
bool plan_texture(const Cfg &c, Target &color, Target *zt, bool checked, TexPlan &pl, const Vertex *v, int nverts) {
    Draws &D = *g;
    Totals &T = D.totals;
    ViewUniforms &w = pl.view;
    w.tbp = c.tbp, w.tbw = c.tbw, w.tpsm = c.tpsm, w.cpsm = c.cpsm, w.csa = c.csa, w.ta0 = c.ta0, w.ta1 = c.ta1, w.aem = c.aem ? 1u : 0u;
    for (SrcUniforms &s : w.src) s = {0, 0, 0, 1, 1, 1.0f, 1.0f, 0, 0};
    const std::uint32_t tw = texture_extent(c.tw, c.wms, c.minu, c.maxu), th = texture_extent(c.th, c.wmt, c.minv, c.maxv);
    // To the block (#121): a texture at a base inside a page does not take the next page's owner unless it reads it. A mipmapped one also reads its levels.
    PageSet tp = hwpages::pages_exact(c.tpsm, c.tbp, c.tbw, 0, 0, tw - 1, th - 1);
    for (std::uint32_t n = 1; n <= c.mxl; ++n) tp |= hwpages::pages_exact(c.tpsm, c.lvtbp[n], c.lvtbw[n], 0, 0, std::max(tw >> n, 1u) - 1, std::max(th >> n, 1u) - 1);
    std::vector<Target *> owners;
    bool z24 = false;
    tp.each([&](std::uint32_t p) {
        Target *o = D.owner[p];
        if (keeps_no_high_byte(o)) {
            z24 = true;  // GS memory has these pages (the target does not keep the byte above its 24 bits): they are loaded from it like pages nobody owns
            return;
        }
        if (o && std::find(owners.begin(), owners.end(), o) == owners.end()) owners.push_back(o);
    });
    if (z24) {
        ++T.x_z24_tex;
        // With nothing else owning a page of it the texture is decoded whole from GS memory, so every page it has there must be current. Otherwise its Z24 pages are loaded into a
        // source target below, which converts them on the GPU (#101): no write-back.
        if (owners.empty()) z24_to_memory(tp, true);
    }
    if (owners.empty()) check_stale(tp, "texture decode");
    const bool idx = indexed(c.tpsm);
    if (idx && checked) {
        // The hardware path's CLUT values against the CPU renderer's (they are loaded side by side): a difference is a load the mirror missed.
        const bool eight = c.tpsm == PSMT8 || c.tpsm == PSMT8H;
        const std::uint32_t lo = eight ? 0u : (c.csa & 15u) * 16u, n = eight ? 256u : 16u;
        for (std::uint32_t i = lo; i < lo + n; ++i) T.x_clut_bad += D.clut[i & 511u].src < 0 && D.clut[i & 511u].v != g_state.clut[i & 511u];
    }
    // GS memory has every page the texture reads: decoded on the CPU; with a CLUT from drawn pages, the indices only and the palette on the GPU.
    const auto from_memory = [&] {
        pl.clut_drawn = idx && plan_clut(c, pl, color, zt);
        pl.tsrc = pl.clut_drawn ? 1u : 0u;
        pl.tex = texture_for(c, checked, D.clut_values, pl.clut_drawn);
        T.x_indexed += pl.clut_drawn;
        if (pl.tex && pl.tex->repl && !checked && pl.tex->repl->ready.load(std::memory_order_acquire)) {
            // #240: the replacement over its region, the decoded texture elsewhere (kTsrc 5).
            const hwreplace::Entry &e = pl.tex->repl->e;
            pl.tsrc = kTsrcReplace;
            pl.srcs[0] = pl.tex->repl->tex;
            w.src[0] = {0, 0, 3, e.width, e.rows, static_cast<float>(e.scale), static_cast<float>(e.scale), 0, 0};
            ++T.repl_draws;
        }
        w.tsrc = pl.tsrc;
        return pl.tex != nullptr;
    };
    if (owners.empty()) return from_memory();
    if (c.mxl) {
        ++T.x_left_mip;
        note_left("mipmapped", c, tp);
        return false;
    }
    {
        // Pages that GS memory has and no source could load (outside every owner's pages), or more than one owner: the texture is limited to what the vertices' UVs reach, when
        // that leaves none and at most two owners (#98: the race's CT16 1024 x 1024 reads of the scene buffer at bp 0; #119: the car select's CT32 1024 x 1024 reads at bp 0x2700,
        // over three targets), or one owner instead of two (#152: the race copies its 640 x 448 CT32 scene at 0x1A40 to the CT16 display buffers as a 1024 x 512 texture whose
        // lower rows are the 256 x 256 target at 0x2BC0; with two sources it is read through GS addresses, one target pixel per texel, so the display got 1x pixels at any scale).
        PageSet cover;
        for (const Target *o : owners) cover |= o->pages;
        bool uncovered = false;
        tp.each([&](std::uint32_t p) { uncovered = uncovered || ((!D.owner[p] || keeps_no_high_byte(D.owner[p])) && !cover.test(p)); });
        PageSet box;
        if ((uncovered || owners.size() > 1) && uv_box_pages(c, v, nverts, tw, th, box)) {
            pl.by_uv = true;
            std::vector<Target *> in_box;
            box.each([&](std::uint32_t p) {
                Target *o = D.owner[p];
                if (o && !keeps_no_high_byte(o) && std::find(in_box.begin(), in_box.end(), o) == in_box.end()) in_box.push_back(o);
            });
            // Two targets of one layout at the same base and width hold each GS pixel at the same place (#153: the scene at 0x1A40 is drawn as CT32 and as CT24, and the CT24
            // target owns its first page, so the copy's strips x 0-63 had two sources and went through GS addresses at 1x). The pages the smaller owner has in the box are
            // converted into the other, a copy at the scale, and the texture is read from that one alone.
            if (in_box.size() == 2) {
                PageSet mine[2];
                box.each([&](std::uint32_t p) { mine[D.owner[p] == in_box[1]].set(p); });
                const int a = mine[1].count() > mine[0].count() ? 1 : 0;
                Target *ta = in_box[a], *tb = in_box[1 - a];
                if (layout_class(*ta) == layout_class(*tb) && ta->bp == tb->bp && ta->bw == tb->bw && ta->depth == tb->depth && (box & ta->pages) == box) {
                    ensure(*ta, mine[1 - a]);
                    in_box = {ta};
                    ++T.x_uv_merged;
                }
            }
            if (!in_box.empty() && in_box.size() <= 2 && (uncovered || in_box.size() < owners.size())) tp = box, owners = std::move(in_box), pl.uv_box = true, ++T.x_uv_box;
            // The UVs reach no target's page (#256: the License FAIL replay's PSMT4 texture at 0x343F spans five pages, the last owned by a 64 x 192 CT32 target at 0x34A0
            // that its UVs never reach; with that target alive the draw went to the CPU renderer, at 1x, with a write-back each time): GS memory has every page they read.
            else if (in_box.empty()) {
                tp = box, owners.clear(), pl.uv_box = true, ++T.x_uv_box;
                if (z24) z24_to_memory(tp, true);
                check_stale(tp, "texture decode");
                return from_memory();
            }
        }
    }
    if (owners.size() > 2) {
        ++T.x_left_many;
        note_left("over more than two targets", c, tp);
        return false;
    }
    // Pages no target owns (GS memory has them) and no source holds: loaded into a source that covers them.
    PageSet rest;
    tp.each([&](std::uint32_t p) {
        if (D.owner[p] && !keeps_no_high_byte(D.owner[p])) return;
        bool held = false;
        for (const Target *o : owners) held = held || o->valid.test(p);
        if (!held) rest.set(p);
    });
    for (Target *o : owners) {
        const PageSet mine = rest & o->pages;
        if (!mine.any()) continue;
        ensure(*o, mine);
        rest.remove(mine);
    }
    if (rest.any()) {
        // Pages of a target and pages GS memory has that no source covers (#256: the License FAIL replay's PSMT4 texture at 0x343F over a 64 x 192 CT32 target at 0x34A0 and
        // three pages nobody owns). Left to the CPU renderer, the draw wrote back its frame too and gave the scene's pages to GS memory, which the scene target then reloaded at
        // 1x: blocks in the picture and a wait per draw. The texture's target pages are written back instead (skipped while synced) and the whole texture is decoded from GS
        // memory, as when nobody owns it; the draw stays on the GPU at the scale.
        PageSet held;
        tp.each([&](std::uint32_t p) {
            if (D.owner[p] && !keeps_no_high_byte(D.owner[p])) held.set(p);
        });
        g->why_read = "texture over target pages and pages no target covers";
        write_back(held, Back::Read);
        if (z24) z24_to_memory(tp, true);
        ++T.x_cover_back;
        return from_memory();
    }
    Target *s0 = owners[0], *s1 = owners.size() > 1 ? owners[1] : nullptr;
    bool bad = false;
    PageSet in0, in1;
    tp.each([&](std::uint32_t p) {
        if (s0->valid.test(p)) w.pages[p >> 5] |= 1u << (p & 31u), in0.set(p);
        else if (s1 && s1->valid.test(p)) in1.set(p);
        else bad = true;
    });
    if (bad) {
        ++T.x_left_cover;
        note_left("a page held by neither source", c, tp);
        return false;
    }
    if (checked) {
        for (Target *o : owners) {
            PageSet own;
            tp.each([&](std::uint32_t p) { if (D.owner[p] == o) own.set(p); });
            seed(*o, own, false);
        }
    }
    if (idx) pl.clut_drawn = plan_clut(c, pl, color, zt);
    // Read in place when the texture has the target's layout: the same format class and page width, a whole number of pages in, inside the target. A texture whose
    // 2^TW x 2^TH extent is larger than the target but whose UVs reach only texels inside it (one range per axis, no wrap) is read in place too (#125): the car select
    // copies its 640 x 224 scene at 0x2700 as a 1024 x 1024 CT32 texture, which through GS addresses read the target at 1x.
    bool direct = false;
    if (!s1) {
        const std::uint32_t kind = src_kind(*s0);
        const bool same = ((c.tpsm == PSMCT32 || c.tpsm == PSMCT24) && kind == 0) || (c.tpsm == PSMCT16 && kind == 1) || (c.tpsm == PSMCT16S && kind == 2) ||
                          ((c.tpsm == PSMZ32 || c.tpsm == PSMZ24) && (kind == 3 || kind == 4)) || (c.tpsm == PSMZ16 && kind == 5) || (c.tpsm == PSMZ16S && kind == 6);
        std::uint32_t pw, ph;
        page_dims(s0->psm, pw, ph);
        const std::uint32_t pr = hwpages::per_row(s0->bw, pw);
        if (same && hwpages::per_row(c.tbw, pw) == pr && c.tbp >= s0->bp && (c.tbp - s0->bp) % 32 == 0) {
            const std::uint32_t dp = (c.tbp - s0->bp) / 32;
            w.dx = static_cast<std::int32_t>((dp % pr) * pw), w.dy = static_cast<std::int32_t>((dp / pr) * ph);
            direct = static_cast<std::uint32_t>(w.dx) + tw <= pr * pw && static_cast<std::uint32_t>(w.dy) + th <= s0->h1;
            long xr[2][2], yr[2][2];
            int nx = 0, ny = 0;
            if (!direct && uv_texels(c, v, nverts, tw, th, xr, nx, yr, ny) && nx == 1 && ny == 1 && xr[0][0] >= 0 && yr[0][0] >= 0) {
                direct = static_cast<std::uint32_t>(w.dx) + static_cast<std::uint32_t>(xr[0][1]) < pr * pw && static_cast<std::uint32_t>(w.dy) + static_cast<std::uint32_t>(yr[0][1]) < s0->h1;
                pl.by_uv = pl.by_uv || direct;
            }
        }
        if (!direct) w.dx = w.dy = 0;
    }
    // A 1:1 point-sampled sprite over the target it draws into reads every pixel at the pixel itself: the framebuffer fetch is the texel (kTsrc 4, #129), no region copy.
    // GT4's depth pass over the scene (FBMSK all ones, the alpha test of the frame's own alpha decides the Z write: 20 strips of 32 x 448 per frame) is one.
    static const bool no_self = std::getenv("PS2_HW_NO_SELF") != nullptr;
    if (!no_self && direct && !s1 && s0 == &color && !D.to_atlas && w.dx == 0 && w.dy == 0 && c.prim == 6 && nverts == 2 && c.fst && !c.bilinear &&
        own_axis(static_cast<std::int32_t>(v[0].x) - c.ofx, static_cast<std::int32_t>(v[1].x) - c.ofx, v[0].u, v[1].u, D.options.scale_x, c.wms, 1u << c.tw, c.minu, c.maxu, s0->w1) &&
        own_axis(static_cast<std::int32_t>(v[0].y) - c.ofy, static_cast<std::int32_t>(v[1].y) - c.ofy, v[0].v, v[1].v, D.options.scale_y, c.wmt, 1u << c.th, c.minv, c.maxv, s0->h1)) {
        w.src[0] = src_of(*s0);
        pl.srcs[0] = nil;   // an attachment of the pass: never bound as a texture
        pl.tsrc = 4u;
        w.tsrc = pl.tsrc;
        pl.reads = 2;
        ++T.x_direct, ++T.x_self;
        ++T.x_kinds[c.tpsm | (s0->psm << 8) | (s0->depth ? 1u << 16 : 0u) | (1u << 18)];
        return true;
    }
    Target *srcs[2] = {s0, s1};
    const PageSet *assigned[2] = {&in0, &in1};
    for (int i = 0; i < 2; ++i) {
        Target *s = srcs[i];
        if (!s) continue;
        w.src[i] = src_of(*s);
        pl.srcs[i] = s->tex;
        // A pass cannot sample its own attachments (the Z buffer too, even with ZMSK).
        if (s != &color && s != zt) continue;
        // The draw reads the target it draws into: the region it reads is copied first, and read there. In GS pixels of the target: the texels the UVs reach for a texture read
        // in place, else the pages it reads.
        std::uint32_t x0 = ~0u, y0 = ~0u, x1 = 0, y1 = 0;
        if (direct && c.fst) {
            float u0 = 1e9f, u1 = -1e9f, v0 = 1e9f, v1 = -1e9f;
            for (int k = 0; k < nverts; ++k) {
                u0 = std::min(u0, v[k].u / 16.0f), u1 = std::max(u1, v[k].u / 16.0f), v0 = std::min(v0, v[k].v / 16.0f), v1 = std::max(v1, v[k].v / 16.0f);
            }
            const auto span = [](float a, float b, int mode, std::uint32_t size, std::uint32_t mn, std::uint32_t mx, std::uint32_t &lo, std::uint32_t &hi) {
                long l = static_cast<long>(std::floor(a)) - 1, h = static_cast<long>(std::ceil(b)) + 1;
                if (mode == 1) l = std::max(l, 0l), h = std::min(h, static_cast<long>(size) - 1);
                else if (mode == 2) l = std::max(l, static_cast<long>(mn)), h = std::min(h, static_cast<long>(mx));
                else l = 0, h = static_cast<long>(size) - 1;
                lo = static_cast<std::uint32_t>(std::max(l, 0l)), hi = static_cast<std::uint32_t>(std::max(h, 0l));
            };
            span(u0, u1, c.wms, tw, c.minu, c.maxu, x0, x1);
            span(v0, v1, c.wmt, th, c.minv, c.maxv, y0, y1);
            x0 += w.dx, x1 += w.dx, y0 += w.dy, y1 += w.dy;
        } else {
            std::uint32_t pw, ph;
            page_dims(s->psm, pw, ph);
            const std::uint32_t pr = hwpages::per_row(s->bw, pw);
            hwpages::each_logical(s->psm, s->bw, s->bp, 0, 0, s->w1 - 1, s->h1 - 1, [&](std::uint32_t logical, std::uint32_t p) {
                if (!assigned[i]->test(p)) return;
                const std::uint32_t px = (logical % pr) * pw, py = (logical / pr) * ph;
                x0 = std::min(x0, px), y0 = std::min(y0, py), x1 = std::max(x1, px + pw - 1), y1 = std::max(y1, py + ph - 1);
            });
        }
        x1 = std::min(x1, s->w1 - 1), y1 = std::min(y1, s->h1 - 1);
        if (x1 < x0 || y1 < y0) x0 = y0 = x1 = y1 = 0;
        const double sx = D.options.scale_x, sy = D.options.scale_y;
        const std::uint32_t W = static_cast<std::uint32_t>(s->tex.width), H = static_cast<std::uint32_t>(s->tex.height);
        const std::uint32_t X0 = std::min<std::uint32_t>(W - 1, static_cast<std::uint32_t>(std::floor(x0 * sx))), Y0 = std::min<std::uint32_t>(H - 1, static_cast<std::uint32_t>(std::floor(y0 * sy)));
        const std::uint32_t X1 = std::min<std::uint32_t>(W, static_cast<std::uint32_t>(std::ceil((x1 + 1) * sx))), Y1 = std::min<std::uint32_t>(H, static_cast<std::uint32_t>(std::ceil((y1 + 1) * sy)));
        TexPlan::Copy cp;
        cp.from = s->tex, cp.x = X0, cp.y = Y0, cp.w = std::max<std::uint32_t>(X1 - X0, 1), cp.h = std::max<std::uint32_t>(Y1 - Y0, 1);
        cp.to = copy_texture(s->tex, cp.w, cp.h);
        for (const TexPlan::Copy &o : pl.copies)
            if (o.to == cp.to) {
                ++T.x_left_many;  // both sources would need the same scratch texture
                note_left("both sources need the same scratch texture", c, tp);
                return false;
            }
        pl.copies.push_back(cp);
        pl.srcs[i] = cp.to;
        w.src[i].ox = static_cast<std::int32_t>(X0), w.src[i].oy = static_cast<std::int32_t>(Y0), w.src[i].w = cp.w, w.src[i].h = cp.h;
        T.x_copy_px += static_cast<std::uint64_t>(cp.w) * cp.h;
    }
    pl.tsrc = direct ? 3u : 2u;
    w.tsrc = pl.tsrc;
    pl.reads = pl.copies.empty() ? 1 : 2;
    ++(direct ? T.x_direct : s1 ? T.x_view2 : T.x_view);
    T.x_copy += !pl.copies.empty();
    ++T.x_kinds[c.tpsm | (s0->psm << 8) | (s0->depth ? 1u << 16 : 0u) | (s1 ? 1u << 17 : 0u) | (direct ? 1u << 18 : 0u)];
    return true;
}

// A CLUT load (CLD, #82), after gs.cpp decided that it loads: each entry is the value GS memory has, or, where a target owns the page, its GS address there.
// The entry list of a CLUT load (slot and GS address of each entry) and its pages, from the plan cache (#104).
Draws::ClutPlan &clut_plan(std::uint64_t tex0, std::uint64_t texclut) {
    Draws &D = *g;
    const std::uint32_t cbp = static_cast<std::uint32_t>(tex0 >> 37) & 0x3FFFu, psm = static_cast<std::uint32_t>(tex0 >> 20) & 0x3Fu;
    const std::uint32_t cpsm = static_cast<std::uint32_t>(tex0 >> 51) & 0xFu, csm = static_cast<std::uint32_t>(tex0 >> 55) & 1u, csa = static_cast<std::uint32_t>(tex0 >> 56) & 0x1Fu;
    const std::uint32_t cformat = cpsm == 0 ? PSMCT32 : cpsm;
    const bool eight = psm == PSMT8 || psm == PSMT8H;
    const std::uint32_t tc = static_cast<std::uint32_t>(texclut), cbw = tc & 0x3Fu, cou = (tc >> 6) & 0x3Fu, cov = (tc >> 12) & 0x3FFu;
    const std::uint64_t key = cbp | (static_cast<std::uint64_t>(cformat) << 14) | (static_cast<std::uint64_t>(csm) << 18) | (static_cast<std::uint64_t>(csa) << 19) |
                              (static_cast<std::uint64_t>(eight) << 24) | (csm ? static_cast<std::uint64_t>(tc & 0x3FFFFFu) << 25 : 0ull);
    Draws::ClutPlan &P = D.clut_plans[(key ^ (key >> 17) ^ (key >> 31)) % D.clut_plans.size()];
    if (P.key != key) {
        const std::uint32_t entries = eight ? 256u : 16u;
        P.key = key, P.n = entries, P.pages = PageSet{};
        for (std::uint32_t i = 0; i < entries; ++i) {
            std::uint32_t x, y, bw, slot;
            if (csm) {
                x = cou * 16 + i, y = cov, bw = cbw, slot = (csa * 16 + i) & 511u;
            } else {
                if (eight) {
                    const std::uint32_t j = (i & ~0x18u) | ((i & 0x08u) << 1) | ((i & 0x10u) >> 1);
                    x = j & 15u, y = j >> 4;
                } else {
                    x = i & 7u, y = i >> 3;
                }
                bw = 1, slot = eight ? i : ((csa & 15u) * 16u + i) & 255u;
            }
            P.slot[i] = static_cast<std::uint16_t>(slot);
            P.a[i] = pixel_address(cformat, cbp, bw, x, y);
            P.pages.set((P.a[i] >> 13) % kPages);
        }
    }
    return P;
}

void clut_load_impl(std::uint64_t tex0, std::uint64_t texclut) {
    Draws &D = *g;
    Totals &T = D.totals;
    const std::uint32_t cpsm = static_cast<std::uint32_t>(tex0 >> 51) & 0xFu, cformat = cpsm == 0 ? PSMCT32 : cpsm;
    const bool half = cformat == PSMCT16 || cformat == PSMCT16S, rgb = cformat == PSMCT24;
    Draws::ClutPlan &P = clut_plan(tex0, texclut);
    const std::uint32_t n = P.n;
    ++T.x_cluts;
    // The entries this load replaces are dead from here: nothing copies them out when their pages are drawn over.
    // Compacted only when that changes something: an entry that pointed at a source died, or something left the sources uncompacted (#100: two compactions per load, ~1600
    // loads per race frame).
    bool killed = false;
    for (std::uint32_t i = 0; i < n; ++i) {
        Draws::ClutEntry &c = D.clut[P.slot[i]];
        killed = killed || c.src >= 0;
        c = {-1, 0u, half, rgb};
    }
    if (killed || !D.clut_compact) compact_clut();
    if (checked_run()) {
        // The reference's entries (see checked_run): the owned pages it reads loaded again from GS memory.
        std::vector<std::pair<Target *, PageSet>> by;
        for (std::uint32_t i = 0; i < n; ++i) {
            const std::uint32_t p = (P.a[i] >> 13) % kPages;
            Target *o = D.owner[p];
            if (!o || keeps_no_high_byte(o)) continue;
            auto it = std::find_if(by.begin(), by.end(), [&](const auto &b) { return b.first == o; });
            if (it == by.end()) by.push_back({o, PageSet{}}), it = by.end() - 1;
            it->second.set(p);
        }
        for (auto &[o, pages] : by) seed(*o, pages, true);
    }
    z24_to_memory(P.pages);
    bool from = false;
    // The source found last: consecutive entries mostly come from the same one, and the list only grows here, so the first match stays the first match.
    // (Unretained: ARC retained and released the texture per entry otherwise. The sources keep it alive.)
    __unsafe_unretained id<MTLTexture> last_tex = nil;
    std::int32_t last_ox = 0, last_oy = 0;
    int last_at = -1;
    const auto find_src = [&](__unsafe_unretained id<MTLTexture> tex, std::int32_t ox, std::int32_t oy) {
        if (last_at >= 0 && last_tex == tex && last_ox == ox && last_oy == oy) return last_at;
        int at = -1;
        for (std::size_t s = 0; s < D.clut_srcs.size() && at < 0; ++s)
            if (D.clut_srcs[s].tex == tex && D.clut_srcs[s].ox == ox && D.clut_srcs[s].oy == oy) at = static_cast<int>(s);
        if (at >= 0) last_tex = tex, last_ox = ox, last_oy = oy, last_at = at;
        return at;
    };
    const std::uint8_t *mem = memory();
    Draws::Atlas &A = D.atlas;
    // The owner of the page the entries are in, resolved once per page (consecutive entries share it).
    std::uint32_t cur_p = ~0u;
    Target *o = nullptr;
    std::uint32_t kind = 0, slot_lo = 0;
    bool atlas_owner = false, z24 = false;
    Target *page_o = nullptr;
    for (std::uint32_t i = 0; i < n; ++i) {
        const std::uint32_t a = P.a[i], p = (a >> 13) % kPages;
        Draws::ClutEntry &c = D.clut[P.slot[i]];
        if (p != cur_p) {
            cur_p = p;
            page_o = o = D.owner[p];
            z24 = keeps_no_high_byte(o);
            if (z24) o = nullptr;
            if (o) {
                kind = src_kind(*o);
                slot_lo = o->bp * 256u;  // the scratch's own 64 x 32 pixels: the first logical page
                atlas_owner = A.tid && o->id == A.tid && A.slot_valid && A.dirty.test(p);
            }
        }
        T.x_z24_clut += z24;
        o = page_o && !z24 ? page_o : nullptr;
        if (!o) {
            // The value GS memory has, as read_pixel reads it at this address (16 bits for CT16 / CT16S, 24 for CT24, else 32).
            std::uint32_t v;
            if (half) {
                std::uint16_t h;
                std::memcpy(&h, mem + a, 2);
                v = h;
            } else {
                std::memcpy(&v, mem + a, 4);
                if (rgb) v &= 0xFFFFFFu;
            }
            c = {-1, v, half, rgb};
            D.clut_values[P.slot[i]] = v;
            continue;
        }
        from = true;
        int at = -1;
        if (atlas_owner && a >= slot_lo && a < slot_lo + 8192u) {
            // The scratch's newest contents are in the current slot of the atlas (#90, step 3): the entries are read there, and nothing copies them out when the next tile's scratch is drawn.
            const std::int32_t ox = -static_cast<std::int32_t>((A.cur % A.cols) * A.slot_w), oy = -static_cast<std::int32_t>((A.cur / A.cols) * A.slot_h);
            at = find_src(A.tex, ox, oy);
            if (at < 0) at = static_cast<int>(D.clut_srcs.size()), D.clut_srcs.push_back({A.tex, o->bp, o->bw, kind, ox, oy});
            if (!A.slot_read) {
                A.slot_read = true;
                A.uncovered += A.cov_n != 64u * 32u;
            }
        } else {
            ++o->clut_reads;
            at = find_src(o->tex, 0, 0);
            if (at < 0) at = static_cast<int>(D.clut_srcs.size()), D.clut_srcs.push_back({o->tex, o->bp, o->bw, kind});
        }
        c = {at, a, half, rgb};
    }
    T.x_clut_from += from;
    if (from) compact_clut();  // (entries set to values only leave the sources as compact as they were)
}

// The ubershader's key for a depth attachment kind (none, Depth32Float, an integer Z texture).
PipeKey uber_key(int kind) {
    PipeKey k;
    k.uber = true, k.fetch = true, k.z32 = kind == 2, k.depth = kind == 1;
    return k;
}

// The pipeline descriptor of a key (no binary archive listed), or nil with `error` set.
// The ubershader (`k.uber`) gives every discrete-state constant a dummy value and sets kUber: the shader then reads the state from the uniforms.
MTLRenderPipelineDescriptor *pipeline_descriptor(const PipeKey &k, NSError **error) {
    Draws &D = *g;
    const std::uint64_t key = k.pack();
    MTLFunctionConstantValues *fc = [[MTLFunctionConstantValues alloc] init];
    const auto u = [&](std::uint32_t v, int at) { [fc setConstantValue:&v type:MTLDataTypeUInt atIndex:at]; };
    const auto b = [&](bool v, int at) { [fc setConstantValue:&v type:MTLDataTypeBool atIndex:at]; };
    if (k.uber) {
        for (int i = 0; i < 26; ++i) {
            // The constants of the bool kind are 2..7, 9..12, 16..18, 20..22; the others are uints.
            const bool is_bool = (i >= 2 && i <= 7) || (i >= 9 && i <= 12) || (i >= 16 && i <= 18) || (i >= 20 && i <= 22) || i == 14 || i == 25;
            if (is_bool) b(i == 14 ? k.z32 : false, i);
            else u(0, i);
        }
        b(true, 26);
        b(false, 27);
        u(0, 28);
    } else {
        u(k.prim, 0), u(k.fpsm, 1), b(k.iip, 2), b(k.fge, 3), b(k.abe, 4), b(k.pabe, 5), b(k.colclamp, 6), b(k.ate, 7), u(k.atst, 8), b(k.fail_draw, 9);
        b(k.date, 10), b(k.datm, 11), b(k.fba, 12), u(k.abcd, 13), b(k.z32, 14), u(k.ztst, 15), b(k.zwrite, 16), b(k.rgb_only, 17);
        b(k.tme, 18), u(k.tfx, 19), b(k.tcc, 20), b(k.bilinear, 21), b(k.fst, 22), u(k.wms, 23), u(k.wmt, 24), b(k.fixed, 25), b(false, 26), b(k.mip, 27), u(k.tsrc, 28);
    }
    id<MTLFunction> vs = [D.lib newFunctionWithName:@"vs" constantValues:fc error:error];
    id<MTLFunction> fs = vs ? [D.lib newFunctionWithName:k.fixed ? @"fs_dual" : k.fetch ? @"fs_fetch" : @"fs_plain" constantValues:fc error:error] : nil;
    if (!vs || !fs) return nil;
    MTLRenderPipelineDescriptor *d = [[MTLRenderPipelineDescriptor alloc] init];
    d.vertexFunction = vs;
    d.fragmentFunction = fs;
    d.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
    d.colorAttachments[0].writeMask = k.color_write ? static_cast<MTLColorWriteMask>(((k.wmask & 1) ? MTLColorWriteMaskRed : 0) | ((k.wmask & 2) ? MTLColorWriteMaskGreen : 0) |
                                                                                       ((k.wmask & 4) ? MTLColorWriteMaskBlue : 0) | ((k.wmask & 8) ? MTLColorWriteMaskAlpha : 0))
                                                      : MTLColorWriteMaskNone;
    if (k.fixed) {
        // (A - B) * C + D as source * sf (+|-) destination * df; C is the shader's second output. The alpha channel is the source alpha as it is.
        const MTLBlendFactor factors[4] = {MTLBlendFactorZero, MTLBlendFactorOne, MTLBlendFactorSource1Color, MTLBlendFactorOneMinusSource1Color};
        const MTLBlendOperation ops[3] = {MTLBlendOperationAdd, MTLBlendOperationSubtract, MTLBlendOperationReverseSubtract};
        MTLRenderPipelineColorAttachmentDescriptor *ca = d.colorAttachments[0];
        ca.blendingEnabled = YES;
        ca.rgbBlendOperation = ops[k.bop];
        ca.sourceRGBBlendFactor = factors[k.bsf];
        ca.destinationRGBBlendFactor = factors[k.bdf];
        ca.alphaBlendOperation = MTLBlendOperationAdd;
        ca.sourceAlphaBlendFactor = MTLBlendFactorOne;
        ca.destinationAlphaBlendFactor = MTLBlendFactorZero;
    }
    if (k.depth) d.depthAttachmentPixelFormat = MTLPixelFormatDepth32Float;
    d.label = [NSString stringWithFormat:@"GS %@ %016llx", k.uber ? @"uber" : @"draw", static_cast<unsigned long long>(key)];
    return d;
}

// The pipeline for a key, made on whatever thread calls this. The binary archive is asked first (a hit costs no compile); a miss compiles and adds the result to the archive.
id<MTLRenderPipelineState> make_pipeline(const PipeKey &k, double *ms, bool *hit) {
    Draws &D = *g;
    id<MTLRenderPipelineState> pso = nil;
    @autoreleasepool {
        const auto t0 = std::chrono::steady_clock::now();
        const std::uint64_t key = k.pack();
        NSError *error = nil;
        if (MTLRenderPipelineDescriptor *d = pipeline_descriptor(k, &error)) {
            bool from_archive = false;
            if (D.archive) {
                d.binaryArchives = @[ D.archive ];
                std::lock_guard<std::mutex> lock(D.archive_mutex);
                pso = [D.device newRenderPipelineStateWithDescriptor:d options:MTLPipelineOptionFailOnBinaryArchiveMiss reflection:nil error:&error];
                from_archive = pso != nil;
            }
            if (!pso) {
                error = nil;
                pso = [D.device newRenderPipelineStateWithDescriptor:d error:&error];
                if (pso && D.archive) {
                    std::lock_guard<std::mutex> lock(D.archive_mutex);
                    NSError *add_error = nil;
                    if ([D.archive addRenderPipelineFunctionsWithDescriptor:d error:&add_error]) ++D.archive_added;
                    else std::fprintf(stderr, "[hw] archive add %016llx: %s\n", static_cast<unsigned long long>(key), add_error.localizedDescription.UTF8String);
                }
            }
            if (from_archive) ++D.archive_hits;
            if (hit) *hit = from_archive;
        }
        if (!pso) std::fprintf(stderr, "[hw] pipeline %016llx: %s\n", static_cast<unsigned long long>(key), error ? error.localizedDescription.UTF8String : "no function");
        if (ms) *ms = std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - t0).count();
    }
    return pso;
}

void store_spec(std::uint64_t key, id<MTLRenderPipelineState> pso, double ms, bool hit) {
    std::lock_guard<std::mutex> lock(g->spec_mutex);
    Draws::Spec &sp = g->specs[key];
    sp.pso = pso;
    sp.state = pso ? 1 : 2;
    sp.ms = ms;
    sp.archive_hit = hit;
}

// The specialised pipeline of a key. It is not there the first time the key is seen: `block` false starts its build on a worker thread and returns null (the caller draws with the
// ubershader and asks again on the next draw); `block` true builds it on this thread and waits (the old behaviour, a stall in a frame).
id<MTLRenderPipelineState> specialised(const PipeKey &k, bool block) {
    Draws &D = *g;
    const std::uint64_t key = k.pack();
    {
        std::lock_guard<std::mutex> lock(D.spec_mutex);
        auto [it, fresh] = D.specs.try_emplace(key);
        if (!fresh) return it->second.state == 1 ? it->second.pso : nil;  // building or failed: the ubershader
        ++D.totals.pipelines;
    }
    if (block) {
        double ms = 0.0;
        bool hit = false;
        id<MTLRenderPipelineState> pso = make_pipeline(k, &ms, &hit);
        store_spec(key, pso, ms, hit);
        ++D.totals.stalls;
        D.totals.stall_ms += ms;
        return pso;
    }
    const PipeKey kc = k;
    dispatch_group_async(D.building, D.build_queue, ^{
        if (g->closing.load()) return;
        double ms = 0.0;
        bool hit = false;
        id<MTLRenderPipelineState> pso = make_pipeline(kc, &ms, &hit);
        store_spec(key, pso, ms, hit);
    });
    return nil;
}

// The GS blend (A - B) * C + D with A, B, D one of Cs (0), Cd (1) or zero, as a fixed-function blend. Each of Cs and Cd gets a coefficient k0 + k1 * C; one that is 0, 1, C,
// 1 - C or -C is a blend factor (the minus is the operation), anything else (1 + C: Cs + (Cs - Cd) * C) is not and the draw uses framebuffer fetch.
struct FixedBlend {
    bool ok = false;
    std::uint32_t op = 0, sf = 0, df = 0;  // op: 0 add, 1 source - destination, 2 destination - source
};

FixedBlend fixed_blend(int a, int b, int d) {
    const auto form = [&](int x) {
        const int k0 = d == x, k1 = (a == x) - (b == x);
        if (k0 == 0 && k1 == 0) return 0;
        if (k0 == 1 && k1 == 0) return 1;
        if (k0 == 0 && k1 == 1) return 2;
        if (k0 == 1 && k1 == -1) return 3;
        if (k0 == 0 && k1 == -1) return 4;
        return -1;
    };
    const int s = form(0), t = form(1);
    FixedBlend f;
    if (s < 0 || t < 0) return f;
    f.ok = true;
    if (s == 4 && t == 4) f.sf = f.df = 0;  // both negative: clamps to zero
    else if (s == 4) f.op = 2, f.sf = 2, f.df = static_cast<std::uint32_t>(t);
    else if (t == 4) f.op = 1, f.sf = static_cast<std::uint32_t>(s), f.df = 2;
    else f.sf = static_cast<std::uint32_t>(s), f.df = static_cast<std::uint32_t>(t);
    return f;
}

// The largest source alpha the draw can produce (after the texture function), to know that C = As stays within 0x80.
std::uint32_t alpha_bound(const Cfg &c, std::uint32_t vertex_max, std::uint32_t texel_max) {
    if (!c.tme || !c.tcc) return vertex_max;
    switch (c.tfx) {
    case 0: return std::min<std::uint32_t>(255, (texel_max * vertex_max) >> 7);
    case 2: return std::min<std::uint32_t>(255, texel_max + vertex_max);
    default: return texel_max;
    }
}

struct Rect {
    int x0, y0, x1, y1;
    bool empty() const { return x1 < x0 || y1 < y0; }
    int w() const { return x1 - x0 + 1; }
    int h() const { return y1 - y0 + 1; }
};

// PS2_HW_ETIME=1 (#110): the rectangles of the drawn primitives by frame buffer, in GS pixels (the bounding box: triangles count more than they cover), with how many of them blend,
// sample a texture, test alpha, test Z or test DATE. Tells how much fill the fragment time of a scene buffer is spent on.
struct PxStat {
    std::uint64_t draws = 0, px = 0, abe = 0, tme = 0, ate = 0, zte = 0, date = 0;
};
std::map<std::uint32_t, PxStat> g_px;
void px_note(const Cfg &c, const Rect &r) {
    if (!g->et.on) return;
    const std::uint64_t px = static_cast<std::uint64_t>(r.w()) * static_cast<std::uint64_t>(r.h());
    PxStat &s = g_px[static_cast<std::uint32_t>(c.fbp)];
    ++s.draws, s.px += px;
    s.abe += c.abe ? px : 0, s.tme += c.tme ? px : 0, s.ate += c.ate ? px : 0, s.zte += c.zte ? px : 0, s.date += c.date ? px : 0;
}

MTLCompareFunction depth_compare(int ztst) {
    switch (ztst) {
    case 0: return MTLCompareFunctionNever;
    case 1: return MTLCompareFunctionAlways;
    case 2: return MTLCompareFunctionGreaterEqual;
    default: return MTLCompareFunctionGreater;
    }
}

}

namespace {

// Adds the specialised keys asked for since the last write to the recorded keys' file (#62); nothing when there are none.
void save_keys() {
    if (!g || !g->keys_url) return;
    std::vector<std::uint64_t> all;
    {
        std::lock_guard<std::mutex> lock(g->spec_mutex);
        std::size_t added = 0;
        for (const auto &kv : g->specs)
            if (kv.second.state != 2) added += g->keys_known.insert(kv.first).second;
        if (!added) return;
        all.assign(g->keys_known.begin(), g->keys_known.end());
    }
    std::sort(all.begin(), all.end());
    const std::string path = g->keys_url.path.UTF8String, partial = path + ".partial";
    std::FILE *f = std::fopen(partial.c_str(), "w");
    if (!f) {
        std::fprintf(stderr, "[hw] cannot write %s\n", partial.c_str());
        return;
    }
    for (const std::uint64_t k : all) std::fprintf(f, "%016llx\n", static_cast<unsigned long long>(k));
    const bool ok = std::fclose(f) == 0;
    if (!ok || std::rename(partial.c_str(), path.c_str()) != 0) std::fprintf(stderr, "[hw] cannot write %s\n", path.c_str());
}

// Reads the recorded keys and builds each one's specialised pipeline on the worker threads, a few at a time so the game keeps most of the cores (#62).
// Each key is in `specs` as building from now on: a draw that meets one first uses the ubershader, as it would for a key seen for the first time.
void prebuild() {
    Draws &D = *g;
    NSArray<NSURL *> *dirs = [[NSFileManager defaultManager] URLsForDirectory:NSCachesDirectory inDomains:NSUserDomainMask];
    if (!dirs.count) return;
    NSURL *dir = [dirs.firstObject URLByAppendingPathComponent:@"GT4" isDirectory:true];
    [[NSFileManager defaultManager] createDirectoryAtURL:dir withIntermediateDirectories:true attributes:nil error:nil];
    D.keys_url = [dir URLByAppendingPathComponent:[NSString stringWithFormat:@"hw-keys-v%d.txt", kKeyLayout]];
    std::vector<std::uint64_t> keys;
    if (std::FILE *f = std::fopen(D.keys_url.path.UTF8String, "r")) {
        unsigned long long k = 0;
        while (std::fscanf(f, "%llx", &k) == 1) keys.push_back(k);
        std::fclose(f);
    }
    std::vector<std::uint64_t> fresh;
    {
        std::lock_guard<std::mutex> lock(D.spec_mutex);
        for (const std::uint64_t k : keys) {
            if (PipeKey::unpack(k).uber || PipeKey::unpack(k).pack() != k) continue;  // not a key this layout makes
            D.keys_known.insert(k);
            if (D.specs.try_emplace(k).second) fresh.push_back(k);
        }
    }
    if (fresh.empty()) return;
    D.prebuild_count = fresh.size();
    D.prebuild_t0 = std::chrono::steady_clock::now();
    D.prebuilding = dispatch_group_create();
    // Expected, not measured: a third of the cores (4 on an M3 Pro) leaves the EE, the audio and the drawing thread theirs while a cold archive is filled.
    const long width = std::max<long>(2, static_cast<long>([NSProcessInfo processInfo].activeProcessorCount) / 3);
    dispatch_semaphore_t slots = dispatch_semaphore_create(width);
    dispatch_queue_t feeder = dispatch_queue_create("ps2.gs.prebuild", dispatch_queue_attr_make_with_qos_class(DISPATCH_QUEUE_SERIAL, QOS_CLASS_UTILITY, 0));
    std::fprintf(stderr, "[hw] building %zu recorded draw pipelines, %ld at a time\n", fresh.size(), width);
    dispatch_group_t group = D.prebuilding;
    dispatch_queue_t workers = D.build_queue;
    dispatch_group_async(group, feeder, ^{
        for (const std::uint64_t key : fresh) {
            dispatch_semaphore_wait(slots, DISPATCH_TIME_FOREVER);
            dispatch_group_async(group, workers, ^{
                if (g->closing.load()) {
                    dispatch_semaphore_signal(slots);
                    return;
                }
                double ms = 0.0;
                bool hit = false;
                id<MTLRenderPipelineState> pso = make_pipeline(PipeKey::unpack(key), &ms, &hit);
                store_spec(key, pso, ms, hit);
                const std::int64_t us = std::chrono::duration_cast<std::chrono::microseconds>(std::chrono::steady_clock::now() - g->prebuild_t0).count();
                for (std::int64_t at = g->prebuild_us.load(); at < us && !g->prebuild_us.compare_exchange_weak(at, us);) {}
                dispatch_semaphore_signal(slots);
            });
        }
    });
    // When the last one is ready (#127): until then the draws of a recorded key not built yet go to the ubershader.
    const std::size_t count = fresh.size();
    dispatch_group_notify(group, feeder, ^{
        std::fprintf(stderr, "[hw] %zu recorded draw pipelines ready %.2f s after the start of the build\n", count, static_cast<double>(g->prebuild_us.load()) / 1e6);
    });
}

}

void wait_prebuild() {
    if (!g || !g->prebuilding) return;
    dispatch_group_wait(g->prebuilding, DISPATCH_TIME_FOREVER);
    std::size_t ready = 0, hits = 0;
    {
        std::lock_guard<std::mutex> lock(g->spec_mutex);
        for (const auto &kv : g->specs) ready += kv.second.state == 1, hits += kv.second.archive_hit;
    }
    const double s = static_cast<double>(g->prebuild_us.load()) / 1e6;
    std::fprintf(stderr, "[hw] %zu recorded draw pipelines built in %.1f s; %zu specialised pipelines ready, %zu of them from the archive\n", g->prebuild_count, s, ready, hits);
}

// Writes the archive. Nothing may be compiling a pipeline that lists the archive meanwhile: Metal then writes a file with a pipeline's fragment stage missing and fails
// ("expecting 'fragment' stage in pipeline no. N", #144), so every pipeline added in that run is lost.
void write_archive() {
    save_keys();
    if (!g || !g->archive || !g->archive_url) return;
    std::lock_guard<std::mutex> lock(g->archive_mutex);
    const int added = g->archive_added.load();
    if (added == g->archive_saved) return;
    NSError *error = nil;
    if ([g->archive serializeToURL:g->archive_url error:&error]) {
        g->archive_saved = added;
        return;
    }
    // #127: an archive loaded from its file, with pipelines added since, fails to write now and then with the same error even when nothing is compiling (short runs from
    // the 2.5x grid state: 14 of 16 failed, the failing pipeline's number moving between runs; an archive made from nothing in the run was written in 8 of 8). The loaded file
    // stays as it was, so the pipelines added are lost in every later run too. The archive is then made again from nothing with every pipeline this run has (the
    // ubershaders and the specialised pipelines ready), and that one is written instead; a recorded key not built in this run is built and added by the next. Each
    // descriptor lists the archive file opened again, then the archive that failed (this run's additions), so the binaries are copied, not compiled (#157). Without the
    // file opened again a pipeline that came from it was compiled unless Metal's compiler cache had it (the archive that failed to write no longer answers lookups), and
    // a game started from the app (its own compiler cache, where the ubershaders were never compiled) spent minutes at quit on the ubershaders (72 s for the first), with
    // the window unable to close. Measured 2026-11-20, app bundles with an empty compiler cache, grid state: 168 pipelines in 0.6 s in 3 of 3 runs (171 s before).
    std::fprintf(stderr, "[hw] archive save: %s\n", error.localizedDescription.UTF8String);
    const auto t0 = std::chrono::steady_clock::now();
    std::vector<PipeKey> keys{uber_key(0), uber_key(1), uber_key(2)};
    {
        std::lock_guard<std::mutex> lock(g->spec_mutex);
        for (const auto &kv : g->specs)
            if (kv.second.state == 1) keys.push_back(PipeKey::unpack(kv.first));
    }
    MTLBinaryArchiveDescriptor *ad = [[MTLBinaryArchiveDescriptor alloc] init];
    error = nil;
    id<MTLBinaryArchive> fresh = [g->device newBinaryArchiveWithDescriptor:ad error:&error];
    // The file as it was loaded (a failed write leaves it as it is), opened again: the archive that failed to write is listed after it, for this run's additions.
    NSArray<id<MTLBinaryArchive>> *from = @[ g->archive ];
    if ([[NSFileManager defaultManager] fileExistsAtPath:g->archive_url.path]) {
        MTLBinaryArchiveDescriptor *od = [[MTLBinaryArchiveDescriptor alloc] init];
        od.url = g->archive_url;
        if (id<MTLBinaryArchive> file = [g->device newBinaryArchiveWithDescriptor:od error:nil]) from = @[ file, g->archive ];
    }
    int put = 0;
    for (const PipeKey &k : keys) {
        @autoreleasepool {
            NSError *e = nil;
            MTLRenderPipelineDescriptor *d = fresh ? pipeline_descriptor(k, &e) : nil;
            if (d) d.binaryArchives = from;  // the binaries come from the archives, not from a compile (above)
            put += d && [fresh addRenderPipelineFunctionsWithDescriptor:d error:&e];
        }
    }
    if (fresh && [fresh serializeToURL:g->archive_url error:&error]) {
        g->archive = fresh;  // later additions (the write after the ubershaders is the only one before a run's end) go to an archive not loaded from a file
        g->archive_saved = added;
        std::fprintf(stderr, "[hw] archive written again from nothing: %d of %zu pipelines in %.1f s\n", put, keys.size(),
                     std::chrono::duration<double>(std::chrono::steady_clock::now() - t0).count());
    } else {
        std::fprintf(stderr, "[hw] archive written again from nothing: failed too (%s)\n", error ? error.localizedDescription.UTF8String : "no archive");
    }
}

void save_archive() {
    if (!g) return;
    // The run is over: no new build starts, and the ones in flight (a game run quits with recorded keys still building, #144) end before the archive is written.
    g->closing = true;
    if (g->prebuilding) dispatch_group_wait(g->prebuilding, DISPATCH_TIME_FOREVER);
    if (g->building) dispatch_group_wait(g->building, DISPATCH_TIME_FOREVER);
    write_archive();
}

void pipeline_report() {
    if (!g) return;
    const Totals &T = g->totals;
    std::fprintf(stderr, "[hw] draws by pipeline: %llu specialised, %llu ubershader (the key's pipeline was not ready); %llu draws waited for a compile on the drawing thread (%.0f ms)\n",
                 static_cast<unsigned long long>(T.draws_spec), static_cast<unsigned long long>(T.draws_uber), static_cast<unsigned long long>(T.stalls), T.stall_ms);
    if (g->replace)
        std::fprintf(stderr, "[hw] replacements (#240): %llu texture regions hashed, %llu textures matched, %llu draws read a replacement\n", static_cast<unsigned long long>(T.repl_hashed),
                     static_cast<unsigned long long>(T.repl_matched), static_cast<unsigned long long>(T.repl_draws));
}

// Where the pipelines' binary archive lives (Caches/GT4/hw-draw-<hash of the MSL source>.archive), or nil without a caches folder.
NSURL *archive_file_url(bool create_dir) {
    std::uint64_t h = 0xCBF29CE484222325ull;
    for (const char *c = kSource.UTF8String; *c; ++c) h = (h ^ static_cast<unsigned char>(*c)) * 0x100000001B3ull;
    NSArray<NSURL *> *dirs = [[NSFileManager defaultManager] URLsForDirectory:NSCachesDirectory inDomains:NSUserDomainMask];
    if (!dirs.count) return nil;
    NSURL *dir = [dirs.firstObject URLByAppendingPathComponent:@"GT4" isDirectory:true];
    if (create_dir) [[NSFileManager defaultManager] createDirectoryAtURL:dir withIntermediateDirectories:true attributes:nil error:nil];
    return [dir URLByAppendingPathComponent:[NSString stringWithFormat:@"hw-draw-%016llx.archive", static_cast<unsigned long long>(h)]];
}

bool pipelines_cached() {
    if (std::getenv("PS2_HW_NO_ARCHIVE")) return true;  // nothing is kept, so nothing to warn about
    @autoreleasepool {
        NSURL *url = archive_file_url(false);
        return !url || [[NSFileManager defaultManager] fileExistsAtPath:url.path];
    }
}

bool start(const Options &o) {
    if (g) return true;
    if (!hwmetal::active()) return false;
    @autoreleasepool {
        auto *d = new Draws;
        std::memset(d->batch.clut, 0, sizeof d->batch.clut);  // left uninitialised by Batch (only a range of it is written per batch): what the GPU gets stays deterministic
        d->options = o;
        d->base_y = o.scale_y;
        d->device = hwmetal::device();
        d->queue = hwmetal::queue();
        d->back_queue = [d->device newCommandQueue];
        d->back_queue.label = @"GS write-backs";
        d->ring = hwmetal::vertex_ring_buffer();
        d->inflight = dispatch_semaphore_create(Draws::kSlots);
        d->no_up_cb = std::getenv("PS2_HW_NO_UPCB") != nullptr;
        // Texture replacement (#240): the launcher's "Sharp text" sets PS2_HW_REPLACE to the folder `prep fonts` wrote (#242).
        if (const char *e = std::getenv("PS2_HW_REPLACE"); e && *e && !std::getenv("PS2_HW_NO_REPLACE")) d->replace = hwreplace::start(d->device, e);
        if (const char *e = std::getenv("PS2_HW_EARLY")) d->early_calls = std::strtoull(e, nullptr, 10);
        if (std::getenv("PS2_HW_ETIME")) {
            // Per-encoder GPU timestamps (#94): the report is printed by finish().
            id<MTLCounterSet> set = nil;
            if ([d->device supportsCounterSampling:MTLCounterSamplingPointAtStageBoundary])
                for (id<MTLCounterSet> cs in d->device.counterSets)
                    if ([cs.name isEqualToString:MTLCommonCounterSetTimestamp]) set = cs;
            bool ok = set != nil;
            for (int i = 0; ok && i < Draws::kSlots; ++i) {
                MTLCounterSampleBufferDescriptor *sd = [[MTLCounterSampleBufferDescriptor alloc] init];
                sd.counterSet = set;
                sd.storageMode = MTLStorageModeShared;
                sd.sampleCount = 4 * Draws::ETime::kCap;
                sd.label = @"GS encoder timestamps";
                NSError *serr = nil;
                d->et.buf[i] = [d->device newCounterSampleBufferWithDescriptor:sd error:&serr];
                if (!d->et.buf[i]) std::fprintf(stderr, "[hw] encoder timestamps: %s\n", serr.localizedDescription.UTF8String), ok = false;
            }
            if (ok) {
                MTLTimestamp cpu = 0, gpu = 0;
                [d->device sampleTimestamps:&cpu gpuTimestamp:&gpu];
                d->et.cpu0 = cpu, d->et.gpu0 = gpu, d->et.on = true;
            } else {
                std::fprintf(stderr, "[hw] PS2_HW_ETIME: stage-boundary timestamp sampling is not available on this device\n");
            }
        }
        NSError *error = nil;
        // Exact maths: the GS's rules are integer and the reference is float, so no reciprocal approximations or reassociation.
        MTLCompileOptions *opts = [[MTLCompileOptions alloc] init];
        if (@available(macOS 15.0, *)) opts.mathMode = MTLMathModeSafe;
        else {
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
            opts.fastMathEnabled = NO;
#pragma clang diagnostic pop
        }
        d->lib = [d->device newLibraryWithSource:kSource options:opts error:&error];
        if (!d->lib) {
            std::fprintf(stderr, "[hw] MSL: %s\n", error.localizedDescription.UTF8String);
            delete d;
            return false;
        }
        g = d;
        d->building = dispatch_group_create();
        d->build_queue = dispatch_queue_create("ps2.gs.pipelines", dispatch_queue_attr_make_with_qos_class(DISPATCH_QUEUE_CONCURRENT, QOS_CLASS_UTILITY, 0));
        if (!std::getenv("PS2_HW_NO_ARCHIVE")) {
            // The pipelines' binary archive, named by a hash of the MSL source: a changed shader never meets an archive built from the old one (metal.mm does the same).
            d->archive_url = archive_file_url(true);
            if (d->archive_url) {
                const bool existed = [[NSFileManager defaultManager] fileExistsAtPath:d->archive_url.path];
                MTLBinaryArchiveDescriptor *ad = [[MTLBinaryArchiveDescriptor alloc] init];
                if (existed) ad.url = d->archive_url;
                d->archive = [d->device newBinaryArchiveWithDescriptor:ad error:&error];
                if (!d->archive && existed) {
                    ad.url = nil;
                    d->archive = [d->device newBinaryArchiveWithDescriptor:ad error:&error];
                }
            }
        }
        {
            // The ubershaders, one per depth attachment (none, Depth32Float, an integer Z texture): they draw any key at once, so they are made before the first draw, not on demand.
            const auto t0 = std::chrono::steady_clock::now();
            for (int kind = 0; kind < 3; ++kind) {
                d->uber[kind] = make_pipeline(uber_key(kind), nullptr, nullptr);
                if (!d->uber[kind]) {
                    g = nullptr;
                    delete d;
                    return false;
                }
            }
            d->totals.uber_build_ms = std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - t0).count();
        }
        {
            // Loading pages of GS memory into a target (#80): one pipeline per attachment kind, small and made before the first draw like the ubershaders.
            id<MTLFunction> vs = [d->lib newFunctionWithName:@"vs_load"];
            NSString *const names[3] = {@"fs_load_color", @"fs_load_uint", @"fs_load_depth"};
            for (int kind = 0; kind < 3; ++kind) {
                MTLRenderPipelineDescriptor *pd = [[MTLRenderPipelineDescriptor alloc] init];
                pd.vertexFunction = vs;
                pd.fragmentFunction = [d->lib newFunctionWithName:names[kind]];
                if (kind == 0) pd.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
                else if (kind == 1) pd.colorAttachments[0].pixelFormat = MTLPixelFormatR32Uint;
                else pd.depthAttachmentPixelFormat = MTLPixelFormatDepth32Float;
                pd.label = names[kind];
                d->load_pso[kind] = pd.fragmentFunction ? [d->device newRenderPipelineStateWithDescriptor:pd error:&error] : nil;
                if (!d->load_pso[kind]) {
                    std::fprintf(stderr, "[hw] load pipeline %s: %s\n", names[kind].UTF8String, error ? error.localizedDescription.UTF8String : "no function");
                    g = nullptr;
                    delete d;
                    return false;
                }
            }
            {
                MTLRenderPipelineDescriptor *pd = [[MTLRenderPipelineDescriptor alloc] init];
                pd.vertexFunction = vs;
                pd.fragmentFunction = [d->lib newFunctionWithName:@"fs_tone"];
                pd.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
                pd.colorAttachments[0].writeMask = MTLColorWriteMaskRed | MTLColorWriteMaskGreen | MTLColorWriteMaskBlue;
                pd.label = @"fs_tone";
                d->tone.pso = pd.fragmentFunction ? [d->device newRenderPipelineStateWithDescriptor:pd error:&error] : nil;
                if (!d->tone.pso) std::fprintf(stderr, "[hw] colour-tile pass pipeline: %s (the loop is drawn tile by tile)\n", error ? error.localizedDescription.UTF8String : "no function");
                d->tone.on = d->tone.pso && !std::getenv("PS2_HW_NO_TONE");
            }
            {
                MTLRenderPipelineDescriptor *pd = [[MTLRenderPipelineDescriptor alloc] init];
                pd.vertexFunction = vs;
                pd.fragmentFunction = [d->lib newFunctionWithName:@"fs_load_z32"];
                pd.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
                pd.colorAttachments[0].writeMask = MTLColorWriteMaskNone;
                pd.label = @"fs_load_z32";
                d->load_pso_zi = pd.fragmentFunction ? [d->device newRenderPipelineStateWithDescriptor:pd error:&error] : nil;
                if (!d->load_pso_zi) std::fprintf(stderr, "[hw] Z32 load pipeline in a draw pass: %s\n", error ? error.localizedDescription.UTF8String : "no function");
                pd.fragmentFunction = [d->lib newFunctionWithName:@"fs_conv_z32"];
                pd.label = @"fs_conv_z32";
                d->conv_pso_zi = pd.fragmentFunction ? [d->device newRenderPipelineStateWithDescriptor:pd error:&error] : nil;
                if (!d->conv_pso_zi) std::fprintf(stderr, "[hw] Z32 conversion pipeline in a draw pass: %s\n", error ? error.localizedDescription.UTF8String : "no function");
            }
            {
                id<MTLFunction> cf = [d->lib newFunctionWithName:@"cs_load_uint"];
                d->load_cs = cf ? [d->device newComputePipelineStateWithFunction:cf error:&error] : nil;
                if (!d->load_cs) std::fprintf(stderr, "[hw] compute load pipeline: %s (Z32 pages load with a render pass)\n", error ? error.localizedDescription.UTF8String : "no function");
            }
            {
                MTLRenderPipelineDescriptor *pd = [[MTLRenderPipelineDescriptor alloc] init];
                pd.vertexFunction = vs;
                pd.fragmentFunction = [d->lib newFunctionWithName:names[0]];
                pd.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
                pd.depthAttachmentPixelFormat = MTLPixelFormatDepth32Float;
                d->load_pso_d = pd.fragmentFunction ? [d->device newRenderPipelineStateWithDescriptor:pd error:&error] : nil;
                if (!d->load_pso_d) {
                    std::fprintf(stderr, "[hw] load pipeline with depth: %s\n", error ? error.localizedDescription.UTF8String : "no function");
                    g = nullptr;
                    delete d;
                    return false;
                }
            }
            {
                MTLRenderPipelineDescriptor *pd = [[MTLRenderPipelineDescriptor alloc] init];
                pd.vertexFunction = vs;
                pd.fragmentFunction = [d->lib newFunctionWithName:names[2]];
                pd.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
                pd.colorAttachments[0].writeMask = MTLColorWriteMaskNone;
                pd.depthAttachmentPixelFormat = MTLPixelFormatDepth32Float;
                d->load_pso_z = pd.fragmentFunction ? [d->device newRenderPipelineStateWithDescriptor:pd error:&error] : nil;
                if (!d->load_pso_z) {
                    std::fprintf(stderr, "[hw] load pipeline (depth in a draw pass): %s\n", error ? error.localizedDescription.UTF8String : "no function");
                    g = nullptr;
                    delete d;
                    return false;
                }
            }
            if (o.check_targets) d->shadow.assign(memory(), memory() + kMemorySize);
        }
        {
            // #81, #82: the swizzle tables with their inverses (x | y << 8 of each 32- or 16-bit unit of a page, for CT32, Z32, CT16, CT16S, Z16, Z16S), the dummy sources,
            // the CLUT snapshot pipeline, and the CLUT as GS memory has it.
            std::vector<std::uint32_t> t;
            swizzle_tables(t);
            struct Layout { std::uint32_t at, w, h, unit; };
            for (const Layout &l : {Layout{0, 64, 32, 4}, Layout{2048, 64, 32, 4}, Layout{4096, 64, 64, 2}, Layout{8192, 64, 64, 2}, Layout{12288, 64, 64, 2}, Layout{16384, 64, 64, 2}}) {
                std::vector<std::uint32_t> inv(8192 / l.unit);
                for (std::uint32_t y = 0; y < l.h; ++y)
                    for (std::uint32_t x = 0; x < l.w; ++x) inv[t[l.at + y * l.w + x] / l.unit] = x | (y << 8);
                t.insert(t.end(), inv.begin(), inv.end());
            }
            if (t.size() != 65536) {
                std::fprintf(stderr, "[hw] swizzle tables: %zu entries\n", t.size());
                g = nullptr;
                delete d;
                return false;
            }
            d->host_tables = t;
            d->tables = [d->device newBufferWithBytes:t.data() length:t.size() * 4 options:MTLResourceStorageModeShared];
            MTLTextureDescriptor *fd = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm width:1 height:1 mipmapped:false];
            fd.usage = MTLTextureUsageShaderRead;
            fd.storageMode = MTLStorageModePrivate;
            d->dummy_f = [d->device newTextureWithDescriptor:fd];
            MTLTextureDescriptor *dd = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatDepth32Float width:1 height:1 mipmapped:false];
            dd.usage = MTLTextureUsageShaderRead;
            dd.storageMode = MTLStorageModePrivate;
            d->dummy_d = [d->device newTextureWithDescriptor:dd];
            MTLRenderPipelineDescriptor *pd = [[MTLRenderPipelineDescriptor alloc] init];
            pd.vertexFunction = [d->lib newFunctionWithName:@"vs_load"];
            pd.fragmentFunction = [d->lib newFunctionWithName:@"fs_clut_snap"];
            pd.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
            pd.label = @"fs_clut_snap";
            d->snap_pso = pd.fragmentFunction ? [d->device newRenderPipelineStateWithDescriptor:pd error:&error] : nil;
            if (!d->snap_pso) {
                std::fprintf(stderr, "[hw] CLUT snapshot pipeline: %s\n", error ? error.localizedDescription.UTF8String : "no function");
                g = nullptr;
                delete d;
                return false;
            }
            NSString *const conv[3] = {@"fs_conv_color", @"fs_conv_uint", @"fs_conv_depth"};
            for (int kind = 0; kind < 3; ++kind) {
                MTLRenderPipelineDescriptor *cd = [[MTLRenderPipelineDescriptor alloc] init];
                cd.vertexFunction = [d->lib newFunctionWithName:@"vs_load"];
                cd.fragmentFunction = [d->lib newFunctionWithName:conv[kind]];
                if (kind == 0) cd.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
                else if (kind == 1) cd.colorAttachments[0].pixelFormat = MTLPixelFormatR32Uint;
                else cd.depthAttachmentPixelFormat = MTLPixelFormatDepth32Float;
                cd.label = conv[kind];
                d->conv_pso[kind] = cd.fragmentFunction ? [d->device newRenderPipelineStateWithDescriptor:cd error:&error] : nil;
                if (!d->conv_pso[kind]) {
                    std::fprintf(stderr, "[hw] conversion pipeline %s: %s\n", conv[kind].UTF8String, error ? error.localizedDescription.UTF8String : "no function");
                    g = nullptr;
                    delete d;
                    return false;
                }
            }
            {
                MTLRenderPipelineDescriptor *cd = [[MTLRenderPipelineDescriptor alloc] init];
                cd.vertexFunction = [d->lib newFunctionWithName:@"vs_load"];
                cd.fragmentFunction = [d->lib newFunctionWithName:conv[0]];
                cd.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
                cd.depthAttachmentPixelFormat = MTLPixelFormatDepth32Float;
                d->conv_pso_d = cd.fragmentFunction ? [d->device newRenderPipelineStateWithDescriptor:cd error:&error] : nil;
                if (!d->conv_pso_d) {
                    std::fprintf(stderr, "[hw] conversion pipeline with depth: %s\n", error ? error.localizedDescription.UTF8String : "no function");
                    g = nullptr;
                    delete d;
                    return false;
                }
            }
            {
                MTLRenderPipelineDescriptor *cd = [[MTLRenderPipelineDescriptor alloc] init];
                cd.vertexFunction = [d->lib newFunctionWithName:@"vs_load"];
                cd.fragmentFunction = [d->lib newFunctionWithName:conv[2]];
                cd.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
                cd.colorAttachments[0].writeMask = MTLColorWriteMaskNone;
                cd.depthAttachmentPixelFormat = MTLPixelFormatDepth32Float;
                d->conv_pso_z = cd.fragmentFunction ? [d->device newRenderPipelineStateWithDescriptor:cd error:&error] : nil;
                if (!d->conv_pso_z) {
                    std::fprintf(stderr, "[hw] conversion pipeline (depth in a draw pass): %s\n", error ? error.localizedDescription.UTF8String : "no function");
                    g = nullptr;
                    delete d;
                    return false;
                }
            }
            clut_from_state();
        }
        {
            MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Uint width:1 height:1 mipmapped:false];
            td.usage = MTLTextureUsageShaderRead;
            td.storageMode = MTLStorageModePrivate;
            d->dummy_tex = [d->device newTextureWithDescriptor:td];  // bound to untextured draws, never read
            d->no_clut = [d->device newBufferWithLength:512 * 4 options:MTLResourceStorageModeShared];  // zeroed by Metal
        }
        if (!o.out.empty()) {
            d->tsv = std::fopen(o.out.c_str(), "w");
            if (d->tsv)
                std::fputs("draw\tframe\tprim\tx0\ty0\tx1\ty1\tfpsm\tabe\tate\tzte\tchanged\tany\tnoise\tdefect\tline\tmax\tz_noise\tz_defect\tz_max\ttme\ttpsm\tuv_edge\n", d->tsv);
        }
        g = d;
        g_on = true;
        // The ubershaders are minutes of compile on a cold cache (#120): written now, so a game closed or killed
        // before its end still keeps them, and the next launch makes them from the archive. No build is in flight yet (prebuild starts below).
        write_archive();
        if (o.keys && o.pipelines == Options::Pipelines::Async && !std::getenv("PS2_HW_NO_PREBUILD")) prebuild();
    }
    std::fprintf(stderr, "[hw] draw pipelines: scale %gx%g\n", o.scale_x, o.scale_y);
    return true;
}

// The GS pixel rectangle a primitive can touch: its vertices' bounding box with a pixel of margin, cut by the scissor and the frame's width.
Rect draw_rect(const Cfg &c, const Vertex *v, int nverts) {
    float fx0 = 1e9f, fy0 = 1e9f, fx1 = -1e9f, fy1 = -1e9f;
    for (int i = 0; i < nverts; ++i) {
        const float gx = (static_cast<float>(v[i].x) - static_cast<float>(c.ofx)) / 16.0f, gy = (static_cast<float>(v[i].y) - static_cast<float>(c.ofy)) / 16.0f;
        fx0 = std::min(fx0, gx), fx1 = std::max(fx1, gx), fy0 = std::min(fy0, gy), fy1 = std::max(fy1, gy);
    }
    const std::uint32_t w1 = c.fbw * 64;
    Rect r{std::max(c.scax0, static_cast<int>(std::floor(fx0)) - 1), std::max(c.scay0, static_cast<int>(std::floor(fy0)) - 1),
           std::min({c.scax1, static_cast<int>(w1) - 1, static_cast<int>(std::ceil(fx1)) + 1}), std::min({c.scay1, 4095, static_cast<int>(std::ceil(fy1)) + 1})};
    r.x0 = std::max(r.x0, 0), r.y0 = std::max(r.y0, 0);
    return r;
}

// The pages a draw left to the CPU renderer can write (its frame and, with a Z write, its Z buffer over the rectangle): GS memory's again (#80).
void cpu_draw(const State &st, const Vertex *v, int count) {
    const Cfg c = decode(st);
    if (c.prim == 7 || (c.prim >= 3 && c.prim <= 5 && count < 3)) return;
    const int nverts = c.prim == 0 ? 1 : (c.prim == 1 || c.prim == 2 || c.prim == 6) ? 2 : 3;
    // A width of 0 still addresses memory (one page per row), as read_pixel does.
    Cfg cw = c;
    if (!cw.fbw) cw.fbw = 1;
    const Rect r = draw_rect(cw, v, nverts);
    if (r.empty()) return;
    PageSet pages = hwpages::pages_of(c.fpsm, c.fbp, c.fbw, static_cast<std::uint32_t>(r.x0), static_cast<std::uint32_t>(r.y0), static_cast<std::uint32_t>(r.x1), static_cast<std::uint32_t>(r.y1));
    if (c.zte && !c.zmsk)
        pages |= hwpages::pages_of(c.zpsm, c.zbp, c.fbw, static_cast<std::uint32_t>(r.x0), static_cast<std::uint32_t>(r.y0), static_cast<std::uint32_t>(r.x1), static_cast<std::uint32_t>(r.y1));
    // The CPU renderer reads these pages (the frame and Z it blends and tests against, the texture) from GS memory, which has a target's pixels only after a write-back (#97). The
    // palette it loaded at TEX0 was read from GS memory when it was loaded; a palette in a drawn page is not handled.
    if (g->options.cpu_off) {
        PageSet reads = pages;
        if (c.tme) {
            const std::uint32_t tw = texture_extent(c.tw, c.wms, c.minu, c.maxu), th = texture_extent(c.th, c.wmt, c.minv, c.maxv);
            for (std::uint32_t n = 0; n <= c.mxl; ++n)
                reads |= hwpages::pages_of(c.tpsm, c.lvtbp[n], c.lvtbw[n], 0, 0, std::max(tw >> n, 1u) - 1, std::max(th >> n, 1u) - 1);
        }
        g->why_read = "draw left to the CPU renderer";
        write_back(reads, Back::Read);
    }
    Totals &T = g->totals;
    ++T.t_cpu_draws;
    T.t_cpu_pages += pages.count();
    T.t_cpu_over += memory_write(pages) != 0;
}

// ---- The schedule of the colour-tile loop (#90, step 3) ----

struct Route {
    bool atlas = false;           // the draw goes into a slot of the scratch atlas
    bool init = false;            // ... the first of an epoch: the slots start as the scratch's texture is (after its pages are loaded)
    bool strip = false;           // a strip of the loop: the draw, and the conversions of the pages it draws into, wait in the deferred list
    std::int32_t ox = 0, oy = 0;  // the slot's origin in the atlas (scaled pixels)
};

constexpr std::uint32_t kAtlasCols = 16, kAtlasRows = 10;  // 160 slots: a progressive frame has 140 tiles

bool atlas_make() {
    Draws &D = *g;
    Draws::Atlas &A = D.atlas;
    if (A.tex) return true;
    A.cols = kAtlasCols, A.rows = kAtlasRows;
    A.slot_w = scaled(64, D.options.scale_x), A.slot_h = scaled(32, D.options.scale_y);
    if (A.cols * A.slot_w > 16384 || A.rows * A.slot_h > 16384) {
        A.enabled = false;
        return false;
    }
    MTLTextureDescriptor *d = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm width:A.cols * A.slot_w height:A.rows * A.slot_h mipmapped:false];
    d.usage = MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead;
    d.storageMode = MTLStorageModePrivate;
    A.tex = [D.device newTextureWithDescriptor:d];
    return true;
}

// Every slot starts as the scratch's texture is: what a tile's draws leave alone (the scratch's alpha, which GT4 masks) is the same for every tile.
void atlas_init(const Target &t) {
    Draws::Atlas &A = g->atlas;
    id<MTLBlitCommandEncoder> blit = blit_enc("atlas init");
    for (std::uint32_t i = 0; i < A.cols * A.rows; ++i)
        [blit copyFromTexture:t.tex sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(0, 0, 0) sourceSize:MTLSizeMake(A.slot_w, A.slot_h, 1) toTexture:A.tex destinationSlice:0 destinationLevel:0
                 destinationOrigin:MTLOriginMake((i % A.cols) * A.slot_w, (i / A.cols) * A.slot_h, 0)];
}

// The next slot. Palettes still live in it (a lap of the atlas) are copied out first, and the strips waiting for it are recorded.
void atlas_advance() {
    Draws &D = *g;
    Draws::Atlas &A = D.atlas;
    const std::uint32_t cap = A.cols * A.rows;
    const std::uint32_t next = A.slot_valid ? (A.cur + 1) % cap : 0;
    if (A.slot_valid && next == 0) {
        ++A.wraps;
        if (!D.deferred.empty()) settle("wrap");
    }
    const std::int32_t ox = -static_cast<std::int32_t>((next % A.cols) * A.slot_w), oy = -static_cast<std::int32_t>((next / A.cols) * A.slot_h);
    const std::size_t n = D.clut_srcs.size();
    for (std::size_t i = 0; i < n; ++i) {
        if (D.clut_srcs[i].tex != A.tex || D.clut_srcs[i].ox != ox || D.clut_srcs[i].oy != oy) continue;
        bool live = false;
        for (const Draws::ClutEntry &e : D.clut) live = live || e.src == static_cast<int>(i);
        if (live) snapshot_clut(static_cast<int>(i), false);
    }
    A.cur = next;
    ++A.slots;
    A.slot_valid = true, A.slot_read = false;
    std::memset(A.cov, 0, sizeof A.cov);
    A.cov_n = 0;
}

// What the draw does to the current slot, in GS pixels of the scratch: reading pixels no draw has overwritten whole yet is counted (`uncovered`; a slot starts as the scratch's
// texture was when the epoch began, not as the previous tile left it, so the schedule is exact only when every tile's draws cover its colour before reading it, as the loop's do).
void atlas_cover(const Cfg &c, const Rect &r) {
    Draws::Atlas &A = g->atlas;
    // The rectangle's columns in a row (it lies in the 64 x 32 slot: atlas eligibility).
    const std::uint32_t wd = static_cast<std::uint32_t>(r.x1 - r.x0 + 1);
    const std::uint64_t row = (wd >= 64 ? ~0ull : (1ull << wd) - 1) << r.x0;
    const bool rgb_masked = (c.fbmsk & 0x00FFFFFFu) != 0;
    if (c.abe || rgb_masked || c.date || (c.zte && c.ztst != 1)) {  // reads the destination (blend, mask) or may keep it (tests that can fail)
        bool miss = false;
        for (int y = r.y0; y <= r.y1; ++y) miss = miss || (A.cov[y] & row) != row;
        A.uncovered += miss;
    }
    if (rgb_masked || c.ate || c.date || (c.zte && c.ztst != 1)) return;
    for (int y = r.y0; y <= r.y1; ++y) {
        A.cov_n += static_cast<std::uint32_t>(std::popcount(row & ~A.cov[y]));
        A.cov[y] |= row;
    }
}

// Before a draw is prepared: records the waiting work it would conflict with, finds out whether it is a strip of the loop (its work waits) or a draw of the palette scratch
// (it goes to a slot of the atlas), and moves to the next slot when the current one's palettes were read. `tight`: r is the exact footprint of a sprite with whole-pixel corners.
Route schedule_pre(const Cfg &c, Target &color, Target *zt, const Rect &r, bool tight, const PageSet &color_pages, const PageSet &z_pages) {
    Draws &D = *g;
    Draws::Atlas &A = D.atlas;
    Route rt;
    const std::uint32_t rx0 = static_cast<std::uint32_t>(r.x0), ry0 = static_cast<std::uint32_t>(r.y0), rx1 = static_cast<std::uint32_t>(r.x1), ry1 = static_cast<std::uint32_t>(r.y1);
    const std::uint32_t tw = c.tme ? texture_extent(c.tw, c.wms, c.minu, c.maxu) : 1, th = c.tme ? texture_extent(c.th, c.wmt, c.minv, c.maxv) : 1;
    const bool scratch = A.tid && color.id == A.tid;
    const bool z32 = c.zte && c.zpsm == PSMZ32;
    const bool z_ok = !zt || (z32 && c.zmsk);  // no depth attachment and nothing written to Z: a Z32 target is only read
    const bool eight = c.tpsm == PSMT8 || c.tpsm == PSMT8H;
    const std::uint32_t clo = eight ? 0u : (c.csa & 15u) * 16u, cn = eight ? 256u : 16u;
    // A strip: an indexed texture with every palette entry in the atlas, drawn into a target that is not the scratch.
    if (A.tex && c.tme && !c.mxl && indexed(c.tpsm) && z_ok && !scratch) {
        bool all = true;
        for (std::uint32_t i = clo; i < clo + cn && all; ++i) {
            const Draws::ClutEntry &e = D.clut[i & 511u];
            all = e.src >= 0 && D.clut_srcs[static_cast<std::size_t>(e.src)].tex == A.tex;
        }
        rt.strip = all;
    }
    if (!D.deferred.empty() || A.dirty.any()) {
        const char *why = nullptr;
        if (!D.deferred.empty() && !rt.strip) {
            // Written: the frame, and Z unless masked. Read: Z when masked, the texture and the CLUT entries it reads in targets.
            const bool zw = zt && !c.zmsk, zr = zt && c.zmsk;
            const auto writes = [&](const BlockSet &s) {
                return rect_hits(s, c.fpsm, c.fbp, c.fbw, rx0, ry0, rx1, ry1) || (zw && rect_hits(s, c.zpsm, c.zbp, c.fbw, rx0, ry0, rx1, ry1));
            };
            if (writes(D.def_w) || writes(D.def_r) || (color.tex == D.def_cw_tex && writes(D.def_cw))) {
                why = "write over deferred";
            } else {
                bool rd = zr && rect_hits(D.def_w, c.zpsm, c.zbp, c.fbw, rx0, ry0, rx1, ry1);
                if (!rd && c.tme) {
                    rd = rect_hits(D.def_w, c.tpsm, c.tbp, c.tbw, 0, 0, tw - 1, th - 1);
                    if (indexed(c.tpsm))
                        for (std::uint32_t i = clo; i < clo + cn && !rd; ++i) {
                            const Draws::ClutEntry &e = D.clut[i & 511u];
                            rd = e.src >= 0 && D.clut_srcs[static_cast<std::size_t>(e.src)].tex != A.tex && D.clut_srcs[static_cast<std::size_t>(e.src)].kind != 7 && D.def_w.any_run(e.v >> 8, 1);
                        }
                }
                if (rd) why = "read of deferred";
            }
        }
        if (!why && A.dirty.any()) {
            const PageSet tp = c.tme ? hwpages::pages_of(c.tpsm, c.tbp, c.tbw, 0, 0, tw - 1, th - 1) : PageSet{};
            if (scratch ? tp.intersects(A.dirty) : (color_pages.intersects(A.dirty) || (zt && !c.zmsk && z_pages.intersects(A.dirty)) || tp.intersects(A.dirty))) why = "scratch pages";
        }
        if (why) settle(why);
    }
    // The palette scratch: a small CT32 target, only its colour written, that is drawn over while palettes loaded from it are live (it was snapshotted before, every few draws).
    const bool eligible = A.enabled && tight && !rt.strip && z_ok && c.fpsm == PSMCT32 && (c.fbmsk >> 24) == 0xFFu && !c.fba && !c.date && c.scanmsk < 2 && !(c.tme && c.mxl) && r.x0 >= 0 && r.y0 >= 0 &&
                          r.x1 <= 63 && r.y1 <= 31;
    if (eligible && (scratch || color.clut_reads >= 8) && atlas_make()) {
        if (!scratch) {
            if (A.tid && A.dirty.any()) settle("scratch switch");
            A.tid = color.id, A.target = &color, A.slot_valid = false;
            rt.init = true;
            ++A.epochs;
            // Every slot is about to be written over: palettes still live in one (the last tile of the epoch before) are copied out.
            const std::size_t n = D.clut_srcs.size();
            for (std::size_t i = 0; i < n; ++i) {
                if (D.clut_srcs[i].tex != A.tex) continue;
                bool live = false;
                for (const Draws::ClutEntry &e : D.clut) live = live || e.src == static_cast<int>(i);
                if (live) snapshot_clut(static_cast<int>(i), false);
            }
        }
        if (!A.slot_valid || A.slot_read) atlas_advance();
        rt.atlas = true;
        rt.ox = static_cast<std::int32_t>((A.cur % A.cols) * A.slot_w), rt.oy = static_cast<std::int32_t>((A.cur / A.cols) * A.slot_h);
    } else if (scratch) {
        // The epoch's target is drawn some other way: its newest contents go back into its texture first.
        settle("scratch other");
        A.tid = 0, A.target = nullptr, A.slot_valid = false;
        ++A.ineligible;
    }
    return rt;
}

// PS2_HW_BATCHES=1 (#237): why a primitive did not join the pending batch. Counts the first field that differs ("state ...") and, when no other field differs,
// "only ..."; uniforms by member, so that a census shows what a cheaper batch key would have to leave out.
void batch_why(const Draws::Batch &B, id<MTLTexture> color, std::int32_t ox, std::int32_t oy, double vw, double vh, bool defer, id<MTLTexture> depth, id<MTLTexture> zsrc,
               id<MTLTexture> tex, id<MTLRenderPipelineState> pso, id<MTLDepthStencilState> ds, std::uint32_t per, double mgx, double mgy, std::uint32_t sx, std::uint32_t sy,
               std::uint32_t sw, std::uint32_t sh, const TexPlan &plan, const DrawUniforms &va, bool pair, id<MTLRenderPipelineState> pso2, id<MTLDepthStencilState> ds2,
               const DrawUniforms &v2) {
    static const char *const kDraw[37] = {"sx", "sy", "tw", "th", "ofx", "ofy", "zmul", "fogcol", "aref", "fix", "fbmsk", "scanmsk", "zmax", "texw", "texh", "minu",
                                          "maxu", "minv", "maxv", "mx", "my", "prim", "fpsm", "atst", "abcd", "tfx", "wms", "wmt", "ztst", "flags", "blend", "mip",
                                          "mipk", "sox", "soy", "dimx_lo", "dimx_hi"};
    static const char *const kView[13] = {"tbp", "tbw", "tpsm", "cpsm", "csa", "ta0", "ta1", "aem", "tsrc", "clut_addr", "dx", "dy", "?"};
    std::vector<std::string> d;
    if (B.color != color || B.ox != ox || B.oy != oy || B.vw != vw || B.vh != vh) d.push_back("colour target");
    if (B.defer != defer) d.push_back("deferred");
    if (B.depth != depth || B.zsrc != zsrc) d.push_back("depth target");
    if (B.tex != tex) d.push_back("texture");
    if (B.srcs[0] != plan.srcs[0] || B.srcs[1] != plan.srcs[1] || B.srcs[2] != plan.srcs[2]) d.push_back("source textures");
    if (B.pso != pso) d.push_back("pipeline");
    if (B.dstate != ds) d.push_back("depth state");
    if (B.per != per) d.push_back("vertices per primitive");
    if (B.mgx != mgx || B.mgy != mgy) d.push_back("margin");
    if (B.sc[0] != sx || B.sc[1] != sy || B.sc[2] != sw || B.sc[3] != sh) d.push_back("scissor");
    {
        std::uint32_t a[37], b[37];
        std::memcpy(a, &B.v, sizeof a), std::memcpy(b, &va, sizeof b);
        for (int i = 0; i < 37; ++i)
            if (a[i] != b[i]) {
                if (i == 29) {  // flags: by bit
                    const std::uint32_t x = a[i] ^ b[i];
                    d.push_back("uniform flags bit " + std::to_string(__builtin_ctz(x)));
                } else {
                    d.push_back(std::string("uniform ") + kDraw[i]);
                }
            }
    }
    {
        std::uint32_t a[55], b[55];
        std::memcpy(a, &B.view, sizeof a), std::memcpy(b, &plan.view, sizeof b);
        for (int i = 0; i < 55; ++i)
            if (a[i] != b[i]) {
                if (i < 27) d.push_back("view src");
                else if (i < 43) d.push_back("view pages");
                else d.push_back(std::string("view ") + kView[i - 43]);
            }
    }
    if (B.has_clut != plan.has_clut || (plan.has_clut && (B.clut_lo != plan.clut_lo || B.clut_n != plan.clut_n ||
                                                          std::memcmp(B.clut + plan.clut_lo, plan.clut + plan.clut_lo, plan.clut_n * 4) != 0)))
        d.push_back("clut");
    if (B.two != pair || (pair && (B.pso2 != pso2 || B.dstate2 != ds2 || std::memcmp(&B.v2, &v2, sizeof v2) != 0))) d.push_back("fail variant");
    std::sort(d.begin() + (d.empty() ? 0 : 1), d.end());
    d.erase(std::unique(d.begin(), d.end()), d.end());
    if (d.empty()) d.push_back("nothing");
    ++g->flushes["state: first " + d[0]];
    if (d.size() == 1) ++g->flushes["state: only " + d[0]];
    std::string all;
    for (const std::string &x : d) all += (all.empty() ? "" : " + ") + x;
    ++g->flushes["state set: " + all];
}

bool draw_metal(const Cfg &c, const std::uint32_t *ref_clut, const Vertex *v, int count) {
    Draws &D = *g;
    Totals &T = D.totals;
    ++T.draws;
    D.pending.active = false;
    if (c.tme) ++T.textured;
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
        HwVertex ring[3];
        for (int i = 0; i < nverts; ++i) {
            const Vertex &s = v[i];
            ring[i] = HwVertex{s.x, s.y, s.z, static_cast<std::uint32_t>(s.r) | (static_cast<std::uint32_t>(s.g) << 8) | (static_cast<std::uint32_t>(s.b) << 16) |
                                                   (static_cast<std::uint32_t>(s.a) << 24),
                               s.f, s.q, s.s, s.t, s.u, s.v};
        }
        static const char *const trace_env = std::getenv("PS2_HW_TRACE");  // (getenv walks the environment: it was 3.7% of a game run's samples when called per primitive, #99)
        if (const char *t = trace_env; t && std::strtoull(t, nullptr, 10) == T.draws - 1) {
            std::fprintf(stderr, "[hw] trace draw %llu: prim %u fba %d pabe %d colclamp %d fix %02X fogcol %06X fge %d fbmsk %08X fpsm %02X aref %02X atst %d afail %d\n", static_cast<unsigned long long>(T.draws - 1), c.prim, c.fba, c.pabe, c.colclamp, c.fix, c.fogcol, c.fge, c.fbmsk, c.fpsm, c.aref, c.atst, c.afail);
            for (int i = 0; i < nverts; ++i)
                std::fprintf(stderr, "[hw]   v%d x %.4f y %.4f z %08X rgba %02X%02X%02X%02X f %02X\n", i, (v[i].x - c.ofx) / 16.0, (v[i].y - c.ofy) / 16.0, v[i].z, v[i].r, v[i].g, v[i].b, v[i].a, v[i].f);
        }
        Rect r = draw_rect(c, v, nverts);
        if (r.empty()) return false;
        if (c.tme && c.mxl && !mip_supported(c)) {
            ++T.mip_left;
            return false;
        }
        // The schedule of the colour-tile loop (#90, step 3) needs to know which blocks of GS memory a draw reads and writes, and the pages it claims. A sprite with whole-pixel corners
        // covers exactly [x0, x1) x [y0, y1) (the rectangle above, a pixel wider on every side, would claim the neighbouring tiles' pages as well).
        static const bool no_atlas_env = std::getenv("PS2_HW_NO_ATLAS") != nullptr;
        const bool sched = D.atlas.enabled && !checked_run() && !D.options.check_targets && D.options.pipelines != Options::Pipelines::Compare && !no_atlas_env;
        bool tight = false;
        const Rect r_margin = r;  // what ensure() loads: a scaled sprite spills half a GS pixel past its rectangle, onto pages the margin covers (they must be loaded before it is drawn)
        if (sched && c.prim == 6) {
            const std::int32_t x0 = static_cast<std::int32_t>(v[0].x) - c.ofx, x1 = static_cast<std::int32_t>(v[1].x) - c.ofx, y0 = static_cast<std::int32_t>(v[0].y) - c.ofy,
                               y1 = static_cast<std::int32_t>(v[1].y) - c.ofy;
            if (((x0 | x1 | y0 | y1) & 15) == 0) {
                const Rect t{std::max(std::min(x0, x1) / 16, r.x0), std::max(std::min(y0, y1) / 16, r.y0), std::min(std::max(x0, x1) / 16 - 1, r.x1), std::min(std::max(y0, y1) / 16 - 1, r.y1)};
                if (!t.empty() && std::min(x0, x1) >= 0 && std::min(y0, y1) >= 0) r = t, tight = true;
            }
        }

        const bool z32 = c.zte && c.zpsm == PSMZ32;
        const bool depth = c.zte && !z32;
        std::uint32_t vertex_alpha_max = 0;
        for (int i = 0; i < nverts; ++i) vertex_alpha_max = std::max<std::uint32_t>(vertex_alpha_max, v[i].a);
        const std::uint32_t rows = static_cast<std::uint32_t>(std::max(c.scay1 + 1, r.y1 + 1));
        const std::uint64_t ckey = (static_cast<std::uint64_t>(c.fbp) << 20) | (c.fbw << 8) | c.fpsm;
        Target &color = target_for(D.colors, ckey, MTLPixelFormatRGBA8Unorm, false, c.fbp, c.fbw, c.fpsm, rows, false);
        Target *zt = nullptr;
        std::uint64_t zkey = 0;
        if (c.zte) {
            zkey = (static_cast<std::uint64_t>(c.zbp) << 20) | (c.fbw << 8) | c.zpsm;
            zt = &target_for(D.depths, zkey, z32 ? MTLPixelFormatR32Uint : MTLPixelFormatDepth32Float, true, c.zbp, c.fbw, c.zpsm, rows, z32);
        }
        // Page loads and conversions for this draw join its pass: they draw with its depth attachment.
        D.hint_depth = depth ? zt->tex : nil;
        D.hint_color = color.tex;
        struct HintGuard { ~HintGuard() { g->hint_depth = nil, g->hint_color = nil, g->hint_atlas = false, g->defer_z = false; } } hint_guard;
        // The pages the draw touches, loaded from GS memory where the targets do not hold them (#80).
        const PageSet color_pages = hwpages::pages_of(c.fpsm, c.fbp, c.fbw, static_cast<std::uint32_t>(r.x0), static_cast<std::uint32_t>(r.y0), static_cast<std::uint32_t>(r.x1), static_cast<std::uint32_t>(r.y1));
        const PageSet z_pages = zt ? hwpages::pages_of(c.zpsm, c.zbp, c.fbw, static_cast<std::uint32_t>(r.x0), static_cast<std::uint32_t>(r.y0), static_cast<std::uint32_t>(r.x1), static_cast<std::uint32_t>(r.y1)) : PageSet{};
        // The schedule of the colour-tile loop (#90, step 3): the work waiting that this draw conflicts with is recorded; the draw is a strip (it and the conversions it needs wait),
        // a draw of the palette scratch (it goes into a slot of the atlas), or neither.
        Route rt;
        if (sched) rt = schedule_pre(c, color, zt, r, tight, color_pages, z_pages);
        else if (!D.deferred.empty() || D.atlas.dirty.any()) settle("unscheduled draw");
        D.defer_ctx = rt.strip;
        D.hint_atlas = rt.atlas;
        const auto pages_m = [&](std::uint32_t psm, std::uint32_t bp) {
            return hwpages::pages_of(psm, bp, c.fbw, static_cast<std::uint32_t>(r_margin.x0), static_cast<std::uint32_t>(r_margin.y0), static_cast<std::uint32_t>(r_margin.x1), static_cast<std::uint32_t>(r_margin.y1));
        };
        ensure(color, tight ? pages_m(c.fpsm, c.fbp) : color_pages);
        D.defer_ctx = false;
        if (rt.init) atlas_init(color);
        D.defer_z = rt.strip;
        if (zt) ensure(*zt, tight ? pages_m(c.zpsm, c.zbp) : z_pages);
        D.defer_z = false;
        // CLUT entries that live where the draw writes are copied out first (#82).
        before_write(color, color_pages);
        if (zt && !c.zmsk) before_write(*zt, z_pages);
        // After a draw on the GPU, its pages are the targets'.
        const auto mark = [&] {
            drawn(color, color_pages);
            if (zt && !c.zmsk) drawn(*zt, z_pages);
            if (rt.atlas) D.atlas.dirty |= color_pages;
            D.drew = true;
        };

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
        p.checked = D.options.check && D.options.scale_x == 1.0 && D.options.scale_y == 1.0;
        // Where the texels come from (#81, #82): GS memory decoded on the CPU, or the targets that own the pages, with the CLUT's entries where they were loaded from.
        TexPlan plan;
        Draws::TexEntry *tex = nullptr;
        if (c.tme) {
            D.to_atlas = rt.atlas;
            const bool planned = plan_texture(c, color, zt, p.checked, plan, v, nverts);
            D.to_atlas = false;
            if (!planned) {
                p.active = false;
                return false;
            }
            tex = plan.tex;
            if (p.checked) {
                char b[160];
                std::snprintf(b, sizeof b, " [texels %u, sources %u/%u (bp %X bw %u), %u, CLUT %s kind %u, %zu copies]", plan.tsrc, plan.view.src[0].kind, plan.view.src[1].kind, plan.view.src[0].bp, plan.view.src[0].bw,
                              plan.srcs[1] ? 2u : plan.srcs[0] ? 1u : 0u, plan.view.clut_addr ? "addresses" : "values", plan.view.src[2].kind, plan.copies.size());
                p.plan = b;
            }
            p.reads = plan.reads;
            p.clut_drawn = plan.clut_drawn;
            if (plan.tsrc >= 2 && plan.tsrc != kTsrcReplace) {
                PageSet written = color_pages;
                if (zt && !c.zmsk) written |= z_pages;
                const std::uint32_t tw = texture_extent(c.tw, c.wms, c.minu, c.maxu), th = texture_extent(c.th, c.wmt, c.minv, c.maxv);
                p.loop = hwpages::pages_of(c.tpsm, c.tbp, c.tbw, 0, 0, tw - 1, th - 1).intersects(written);
            }
            // The exact model's texture: when the GPU reads the targets, decoded from the reference's GS memory and CLUT (checked runs only, never the hardware path's input).
            const Draws::TexEntry *model = plan.tsrc == 0 ? tex : p.checked ? texture_for(c, true, ref_clut, false, false) : nullptr;
            if (model) {
                p.tex_pixels = c.mxl ? nullptr : model->pixels;  // the exact model reads the base level only: mipmapped draws are counted apart
                p.tex_w = model->w;
                p.tex_h = model->h;
            }
        }
        ++T.drawn;
        T.f_abe += c.abe, T.f_pabe += c.abe && c.pabe, T.f_fog += c.fge, T.f_ate += c.ate, T.f_afail += c.ate && c.afail != 0, T.f_date += c.date;
        T.f_mask += c.fbmsk != 0, T.f_z += c.zte, T.f_z32 += c.zte && c.zpsm == PSMZ32, T.f_zlt += c.zte && c.ztst >= 2 && !c.zmsk, T.f_ct16 += fclass == 2;
        T.f_ct24 += fclass == 1, T.f_fba += c.fba, T.f_noclamp += !c.colclamp, T.f_scanmsk += c.scanmsk >= 2, T.f_flat += !c.iip;
        if (c.tme) {
            ++T.f_tex, T.f_bilinear += c.bilinear, T.f_fst += c.fst, T.f_tcc += c.tcc, ++T.f_tfx[c.tfx], ++T.f_wms[c.wms], ++T.f_wmt[c.wmt];
            ++T.by_tpsm[c.tpsm];
        }
        ++T.by_prim[klass];

        const std::size_t npx = static_cast<std::size_t>(r.w()) * r.h();
        if (p.checked && D.options.check_targets) {
            // The table against the reference (#80): over the rectangle, wherever the newest contents are not this target's own drawing, the target must equal GS memory
            // exactly (pages loaded after an upload, a copy or a CPU draw, or never written since a load). Where it drew last, its pixels are the GPU's (compared after the draw).
            id<MTLCommandBuffer> rb = [D.queue commandBuffer];
            id<MTLBlitCommandEncoder> blit = [rb blitCommandEncoder];
            [blit copyFromTexture:color.tex sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(r.x0, r.y0, 0) sourceSize:MTLSizeMake(r.w(), r.h(), 1)
                         toBuffer:scratch(D.back, npx * 4) destinationOffset:0 destinationBytesPerRow:r.w() * 4 destinationBytesPerImage:npx * 4];
            if (zt)
                [blit copyFromTexture:zt->tex sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(r.x0, r.y0, 0) sourceSize:MTLSizeMake(r.w(), r.h(), 1)
                             toBuffer:scratch(D.back_z, npx * 4) destinationOffset:0 destinationBytesPerRow:r.w() * 4 destinationBytesPerImage:npx * 4];
            [blit endEncoding];
            g_wait_reason = "checked draw (targets)";
            wait(rb);
            const auto page_at = [](const Target &t, int x, int y) {
                std::uint32_t pw, ph;
                page_dims(t.psm, pw, ph);
                return static_cast<std::uint32_t>((t.bp / 32 + x / pw + (y / ph) * hwpages::per_row(t.bw, pw)) % kPages);
            };
            std::uint64_t bad = 0;
            const std::uint32_t *back = static_cast<const std::uint32_t *>(D.back.contents);
            const std::uint32_t *back_z = zt ? static_cast<const std::uint32_t *>(D.back_z.contents) : nullptr;
            const std::uint32_t zmax = z_max(c.zpsm);
            for (int y = r.y0; y <= r.y1; ++y)
                for (int x = r.x0; x <= r.x1; ++x) {
                    const std::size_t i = static_cast<std::size_t>(y - r.y0) * r.w() + (x - r.x0);
                    if (D.owner[page_at(color, x, y)] != &color) {
                        ++T.k_px;
                        bad += back[i] != target_rgba(c.fpsm, c.fbp, c.fbw, x, y);
                    }
                    if (zt && D.owner[page_at(*zt, x, y)] != zt) {
                        const std::uint32_t z = read_pixel(c.zpsm, c.zbp, c.fbw, x, y) & zmax;
                        std::uint32_t want = z;
                        if (!z32) {
                            const float f = static_cast<float>(z / z_div(c.zpsm));
                            std::memcpy(&want, &f, 4);
                        }
                        ++T.k_px;
                        bad += back_z[i] != want;
                    }
                }
            T.k_px_bad += bad;
            if (bad) {
                ++T.k_draws_bad;
                if (D.table_samples.size() < 40) D.table_samples.push_back("draw " + std::to_string(T.draws - 1) + ": " + std::to_string(bad) + " target pixels differ from GS memory before it");
            }
        }
        if (p.checked) {
            // The targets start from GS memory as the CPU renderer has it before the primitive.
            p.pre.resize(npx);
            std::uint32_t *dst = static_cast<std::uint32_t *>(scratch(D.stage, npx * 4).contents);
            for (int y = r.y0; y <= r.y1; ++y)
                for (int x = r.x0; x <= r.x1; ++x) {
                    const std::size_t i = static_cast<std::size_t>(y - r.y0) * r.w() + (x - r.x0);
                    p.pre[i] = frame_rgba(c.fpsm, c.fbp, c.fbw, x, y);
                    dst[i] = target_rgba(c.fpsm, c.fbp, c.fbw, x, y);
                }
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
            }
        }
        // The staged rectangle into the targets (a draw can be run twice on the same input: the A/B check).
        const auto blit_stage = [&]() {
            id<MTLBlitCommandEncoder> blit = blit_enc("staged rectangle (checked)");
            [blit copyFromBuffer:D.stage sourceOffset:0 sourceBytesPerRow:r.w() * 4 sourceBytesPerImage:npx * 4 sourceSize:MTLSizeMake(r.w(), r.h(), 1)
                       toTexture:color.tex destinationSlice:0 destinationLevel:0 destinationOrigin:MTLOriginMake(r.x0, r.y0, 0)];
            if (zt)
                [blit copyFromBuffer:D.stage_z sourceOffset:0 sourceBytesPerRow:r.w() * 4 sourceBytesPerImage:npx * 4 sourceSize:MTLSizeMake(r.w(), r.h(), 1)
                           toTexture:zt->tex destinationSlice:0 destinationLevel:0 destinationOrigin:MTLOriginMake(r.x0, r.y0, 0)];
            wrote(color.tex);
            if (zt) wrote(zt->tex);
        };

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

        // A strip's work waits for the pass over its target; anything else that would be a strip is recorded now, after the work that waited before it.
        const bool defer_this = rt.strip && plan.view.clut_addr && plan.srcs[2] == D.atlas.tex && plan.copies.empty() && !depth && variants.size() == 1;
        if (rt.strip && !defer_this) settle("strip fallback");
        // What a deferred strip writes (its frame) and reads (Z, a texture read from the targets), marked in the hazard sets when it is queued.
        const auto mark_strip = [&] {
            const std::uint32_t rx0 = static_cast<std::uint32_t>(r.x0), ry0 = static_cast<std::uint32_t>(r.y0), rx1 = static_cast<std::uint32_t>(r.x1), ry1 = static_cast<std::uint32_t>(r.y1);
            rect_mark(D.def_w, c.fpsm, c.fbp, c.fbw, rx0, ry0, rx1, ry1);
            if (zt) rect_mark(D.def_r, c.zpsm, c.zbp, c.fbw, rx0, ry0, rx1, ry1);
            if (plan.tsrc >= 2 && plan.tsrc != kTsrcReplace) rect_mark(D.def_r, c.tpsm, c.tbp, c.tbw, 0, 0, texture_extent(c.tw, c.wms, c.minu, c.maxu) - 1, texture_extent(c.th, c.wmt, c.minv, c.maxv) - 1);
        };

        const double sx = D.options.scale_x, sy = D.options.scale_y;
        // The viewport reaches past the target by a margin (GS vertices lie anywhere in +-2048 and a triangle half off the screen is common: UI quads, floors). The rasteriser clips
        // a triangle that leaves its viewport and rebuilds edges and attributes in float on the cut, which moves an edge pixel and the Z (by thousands of units on a long thin one).
        // With the margin those triangles stay whole. Metal's limit is 16384 a side.
        const double mgx = std::max(0.0, std::min(std::ceil(1024 * sx), std::floor((16384.0 - color.tex.width) / 2))), mgy = std::max(0.0, std::min(std::ceil(1024 * sy), std::floor((16384.0 - color.tex.height) / 2)));
        const std::uint32_t sc_x0 = static_cast<std::uint32_t>(std::floor(c.scax0 * sx)), sc_y0 = static_cast<std::uint32_t>(std::floor(c.scay0 * sy));
        std::uint32_t sc_x1 = std::min<std::uint32_t>(static_cast<std::uint32_t>(color.tex.width), static_cast<std::uint32_t>(std::ceil((c.scax1 + 1) * sx)));
        std::uint32_t sc_y1 = std::min<std::uint32_t>(static_cast<std::uint32_t>(color.tex.height), static_cast<std::uint32_t>(std::ceil((c.scay1 + 1) * sy)));
        if (rt.atlas) sc_x1 = std::min(sc_x1, D.atlas.slot_w), sc_y1 = std::min(sc_y1, D.atlas.slot_h);  // the slot is the scratch's 64 x 32 pixels
        if (sc_x1 <= sc_x0 || sc_y1 <= sc_y0) return true;
        if (rt.atlas) atlas_cover(c, r);
        DrawUniforms u{};
        const bool wide16 = fclass == 2 && color32() && shown(c.fbp);   // #145
        u.sx = static_cast<float>(sx), u.sy = static_cast<float>(sy);
        u.tw = static_cast<float>(color.tex.width + 2 * mgx), u.th = static_cast<float>(color.tex.height + 2 * mgy);
        u.mx = static_cast<float>(mgx), u.my = static_cast<float>(mgy);
        u.ofx = c.ofx, u.ofy = c.ofy;
        color.bottom = (c.ofy & 15) >= 8;
        u.sox = static_cast<std::uint32_t>(rt.ox), u.soy = static_cast<std::uint32_t>(rt.oy);
        u.dimx_lo = static_cast<std::uint32_t>(c.dimx), u.dimx_hi = static_cast<std::uint32_t>(c.dimx >> 32);
        u.zmul = c.zte && !z32 ? static_cast<float>(1.0 / z_div(c.zpsm)) : 0.5f;
        u.fogcol = c.fogcol, u.aref = c.aref, u.fix = c.fix, u.fbmsk = c.fbmsk, u.scanmsk = static_cast<std::uint32_t>(c.scanmsk), u.zmax = z_max(c.zpsm);
        u.texw = 1u << c.tw, u.texh = 1u << c.th, u.minu = c.minu, u.maxu = c.maxu, u.minv = c.minv, u.maxv = c.maxv;
        if (c.tme && c.mxl) u.mip = c.mxl | (c.mmin << 3) | ((c.lcm ? 1u : 0u) << 6) | (c.lshift << 7), u.mipk = c.k;

        // The pipeline keys of the draws, and the counts of how each blends (once per primitive, whichever pipeline draws it).
        std::vector<PipeKey> keys;
        for (const Variant &var : variants) {
            PipeKey k;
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
            // Whole-channel masks are the colour write mask; bits of a channel (and CT16, which packs to 5 bits in the shader) need the destination, so the framebuffer fetch.
            const auto byte_ok = [&](int sh) { const std::uint32_t m = (c.fbmsk >> sh) & 255u; return m == 0 || m == 255u; };
            const bool mask_ok = fclass == 2 ? c.fbmsk == 0 : (byte_ok(0) && byte_ok(8) && byte_ok(16) && (fclass == 1 || byte_ok(24)));
            // The blend is the pipeline's when the equation is exact there: no C = Ad, no PABE, no wrap, not CT16, and As / FIX within 0x80.
            FixedBlend fb;
            if (c.abe && !c.pabe && c.colclamp && fclass != 2 && c.c != 1) {
                fb = fixed_blend(c.a, c.b, c.d);
                if (fb.ok && c.c == 0) fb.ok = alpha_bound(c, vertex_alpha_max, tex ? tex->max_alpha : c.tme ? 255u : 0u) <= 0x80;
                if (fb.ok && c.c != 0) fb.ok = c.fix <= 0x80;
            }
            const bool other_fetch = c.date || !mask_ok || plan.tsrc == 4u;   // kTsrc 4 reads its texel from the framebuffer fetch (#129)
            k.fixed = var.color && c.abe && fb.ok && !other_fetch;
            k.fetch = (var.color && (other_fetch || (c.abe && !k.fixed))) || c.date || plan.tsrc == 4u;
            if (var.color && !c.date && !mask_ok) ++D.totals.mask_fetch[(static_cast<std::uint64_t>(c.fpsm) << 32) | c.fbmsk];
            if (var.color && c.abe && !other_fetch && !k.fixed)
                ++D.totals.why[c.c == 1 ? 0 : c.pabe ? 1 : !c.colclamp ? 2 : fclass == 2 ? 3 : !fixed_blend(c.a, c.b, c.d).ok ? 4 : 5];
            if (var.color && mask_ok && !k.fetch) {
                std::uint32_t wm = ((c.fbmsk & 0xFFu) ? 0u : 1u) | ((c.fbmsk & 0xFF00u) ? 0u : 2u) | ((c.fbmsk & 0xFF0000u) ? 0u : 4u) | ((c.fbmsk & 0xFF000000u) || var.rgb_only ? 0u : 8u);
                if (fclass == 1) wm &= ~8u;  // CT24 keeps the byte above the pixel (#81)
                k.wmask = wm;
            }
            if (k.fixed) k.bop = fb.op, k.bsf = fb.sf, k.bdf = fb.df;
            if (var.color) {
                Totals &V = D.totals;
                (k.fixed ? V.v_fixed : k.fetch ? V.v_fetch : V.v_plain) += 1;
                if (k.fetch) V.v_fetch_date += c.date, V.v_fetch_mask += !c.date && !mask_ok, V.v_fetch_blend += !c.date && mask_ok && c.abe;
                V.v_wmask += !k.fetch && k.wmask != 15;
            }
            k.depth = depth;
            k.color_write = var.color;
            if (c.tme) {
                k.tme = true;
                k.tfx = static_cast<std::uint32_t>(c.tfx);
                k.tcc = c.tcc;
                k.bilinear = c.bilinear;
                k.fst = c.fst;
                k.wms = static_cast<std::uint32_t>(c.wms);
                k.wmt = static_cast<std::uint32_t>(c.wmt);
                k.mip = c.mxl != 0;
                k.tsrc = plan.tsrc;
            }
            if (!k.abe) k.abcd = 0;
            if (k.fixed) k.abcd = static_cast<std::uint32_t>((c.c == 0 ? 0 : 2) << 4);  // only the source of C reaches the shader
            if (!k.ate) k.atst = 0;
            keys.push_back(k);
            ++D.seen[k.pack()].draws;
            D.seen[k.pack()].key = k;
        }

        // `how`: which pipelines draw the primitive. Auto is the configured mode: the specialised pipeline when it is ready, else the ubershader (async); the specialised one built on
        // this thread (sync); the ubershader only (uber).
        enum class How { Auto, Uber, Specialised };
        bool used_uber = false;
        const auto encode = [&](How how) -> bool {
            if (p.checked) blit_stage();  // the staged rectangle is 1x data from GS memory: only checked runs have it (D.stage is null at other scales)
            if (!plan.copies.empty()) {
                // The regions of its own targets that the draw reads, as they are before it (#81).
                id<MTLBlitCommandEncoder> blit = blit_enc("region copy (render to texture)");
                for (const TexPlan::Copy &cp : plan.copies)
                    [blit copyFromTexture:cp.from sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(cp.x, cp.y, 0) sourceSize:MTLSizeMake(cp.w, cp.h, 1) toTexture:cp.to
                         destinationSlice:0 destinationLevel:0 destinationOrigin:MTLOriginMake(0, 0, 0)];
            }
            bool ok = true;
            // Two variants are one batch entry (#124), except in checked runs, which read every draw back.
            const bool pair = variants.size() == 2 && !p.checked && !D.options.check_targets;
            id<MTLRenderPipelineState> pso0 = nil;
            id<MTLDepthStencilState> ds0 = nil;
            DrawUniforms v0{};
            const bool reduces = c.tme && plan.tsrc == 3u && (D.options.scale_x != 1.0 || D.options.scale_y != 1.0) && reduction(c, v, plan.reads == 2);
            for (std::size_t vi = 0; vi < variants.size() && ok; ++vi) {
                const Variant &var = variants[vi];
                const PipeKey &k = keys[vi];
                id<MTLRenderPipelineState> pso = nil;
                bool uber = how == How::Uber || (how == How::Auto && D.options.pipelines == Options::Pipelines::Uber);
                if (how == How::Specialised) {
                    pso = specialised(k, true);
                } else if (how == How::Auto && !uber) {
                    pso = specialised(k, D.options.pipelines == Options::Pipelines::Sync);
                    uber = !pso;
                }
                if (uber) pso = D.uber[z32 ? 2 : depth ? 1 : 0];
                if (!pso) {
                    ok = false;
                    break;
                }
                if (how == How::Auto) ++(uber ? D.totals.draws_uber : D.totals.draws_spec);
                used_uber = used_uber || uber;
                // The discrete state, for the ubershader (a specialised pipeline has it in its function constants and ignores these).
                DrawUniforms v = u;
                // A texture read in place above 1x has a texel per target pixel, not per GS pixel: a sprite reads it at the fragment, so a 1:1 copy keeps the scaled picture.
                // Moved to the GS pixel's centre (#60), every target pixel of a GS pixel read the same texel, and the car select's scene, copied twice by such sprites before
                // the display, came out at 1x at every scale (#125).
                const bool scaled_in_place = c.tme && plan.tsrc == 3u && (D.options.scale_x != 1.0 || D.options.scale_y != 1.0);
                v.prim = k.prim, v.fpsm = static_cast<std::uint32_t>(fclass), v.atst = static_cast<std::uint32_t>(c.atst);
                v.abcd = static_cast<std::uint32_t>(c.a | (c.b << 2) | (c.c << 4) | (c.d << 6));
                v.tfx = static_cast<std::uint32_t>(c.tfx), v.wms = static_cast<std::uint32_t>(c.wms), v.wmt = static_cast<std::uint32_t>(c.wmt), v.ztst = z32 ? static_cast<std::uint32_t>(c.ztst) : 0;
                v.flags = (c.iip ? kFlagIip : 0u) | (c.fge ? kFlagFge : 0u) | (c.abe ? kFlagAbe : 0u) | (c.pabe ? kFlagPabe : 0u) | (c.colclamp ? kFlagColclamp : 0u) | (c.ate ? kFlagAte : 0u) |
                          (var.fail_draw ? kFlagFailDraw : 0u) | (c.date ? kFlagDate : 0u) | (c.datm ? kFlagDatm : 0u) | (c.fba ? kFlagFba : 0u) | (z32 && var.zwrite ? kFlagZwrite : 0u) |
                          (var.rgb_only ? kFlagRgbOnly : 0u) | (c.tme ? kFlagTme : 0u) | (c.tme && c.tcc ? kFlagTcc : 0u) | (c.tme && c.bilinear ? kFlagBilinear : 0u) | (c.tme && c.fst ? kFlagFst : 0u) |
                          (var.color ? kFlagColorWrite : 0u) | (k.fixed ? kFlagEmuFixed : 0u) | ((sprite_point(c) && !scaled_in_place) || reduces ? kFlagSpritePoint : 0u) |
                          (no_snap() ? kFlagNoSnap : 0u) | (dither_gs() ? kFlagDitherGs : 0u) | (reduces ? kFlagGsTexels : 0u) | (wide16 ? kFlagColor32 : 0u);
                v.blend = k.bop | (k.bsf << 2) | (k.bdf << 4);
                // Joins the pending batch when everything the draw call binds is the same; else the batch is recorded and this primitive starts the next (#91).
                Draws::Batch &B = D.batch;
                id<MTLDepthStencilState> ds = depth ? depth_state(depth_compare(c.ztst), var.zwrite) : nil;
                if (pair && vi == 0) {
                    pso0 = pso, ds0 = ds, v0 = v;
                    continue;
                }
                // The batch's first draw: the pass variant of a pair (this one is then its fail variant), else this one.
                id<MTLRenderPipelineState> pso_a = pair ? pso0 : pso;
                id<MTLDepthStencilState> ds_a = pair ? ds0 : ds;
                const DrawUniforms &va = pair ? v0 : v;
                id<MTLTexture> zsrc = z32 ? zt->tex : nil;
                id<MTLTexture> ttex = tex ? tex->tex : nil;
                const std::uint32_t per = static_cast<std::uint32_t>(nverts);
                id<MTLTexture> bcolor = rt.atlas ? D.atlas.tex : color.tex;
                const double vw = color.tex.width, vh = color.tex.height;
                const bool same = B.prims && B.color == bcolor && B.ox == rt.ox && B.oy == rt.oy && B.vw == vw && B.vh == vh && B.defer == defer_this &&
                                  B.depth == (depth ? zt->tex : nil) && B.zsrc == zsrc && B.tex == ttex && B.pso == pso_a && B.dstate == ds_a && B.per == per &&
                                  B.mgx == mgx && B.mgy == mgy && B.sc[0] == sc_x0 && B.sc[1] == sc_y0 && B.sc[2] == sc_x1 - sc_x0 && B.sc[3] == sc_y1 - sc_y0 &&
                                  B.srcs[0] == plan.srcs[0] && B.srcs[1] == plan.srcs[1] && B.srcs[2] == plan.srcs[2] && std::memcmp(&B.v, &va, sizeof va) == 0 &&
                                  std::memcmp(&B.view, &plan.view, sizeof plan.view) == 0 && B.has_clut == plan.has_clut &&
                                  (!plan.has_clut || (B.clut_lo == plan.clut_lo && B.clut_n == plan.clut_n &&
                                                      std::memcmp(B.clut + plan.clut_lo, plan.clut + plan.clut_lo, plan.clut_n * 4) == 0)) &&
                                  B.two == pair && (!pair || (B.pso2 == pso && B.dstate2 == ds && std::memcmp(&B.v2, &v, sizeof v) == 0));
                if (!same) {
                    if (g_batch_census && B.prims) batch_why(B, bcolor, rt.ox, rt.oy, vw, vh, defer_this, depth ? zt->tex : nil, zsrc, ttex, pso_a, ds_a, per, mgx, mgy,
                                                      sc_x0, sc_y0, sc_x1 - sc_x0, sc_y1 - sc_y0, plan, va, pair, pso, ds, v);
                    flush_batch("state");
                    B.color = bcolor, B.depth = depth ? zt->tex : nil, B.zsrc = zsrc, B.tex = ttex, B.pso = pso_a, B.dstate = ds_a, B.per = per;
                    B.two = pair, B.pso2 = pair ? pso : nil, B.dstate2 = pair ? ds : nil;
                    if (pair) B.v2 = v;
                    B.ox = rt.ox, B.oy = rt.oy, B.vw = vw, B.vh = vh, B.defer = defer_this;
                    B.vcount = c.prim == 3 || c.prim == 4 || c.prim == 5 ? 3 : 6;
                    B.mgx = mgx, B.mgy = mgy, B.sc[0] = sc_x0, B.sc[1] = sc_y0, B.sc[2] = sc_x1 - sc_x0, B.sc[3] = sc_y1 - sc_y0;
                    for (int si = 0; si < 3; ++si) B.srcs[si] = plan.srcs[si];
                    B.v = va, B.view = plan.view;
                    B.has_clut = plan.has_clut, B.clut_lo = plan.clut_lo, B.clut_n = plan.clut_n;
                    if (plan.has_clut) std::memcpy(B.clut + plan.clut_lo, plan.clut + plan.clut_lo, plan.clut_n * 4);
                }
                B.verts.insert(B.verts.end(), ring, ring + nverts);
                ++B.prims;
                ++D.cur.draws;
                px_note(c, r);
                if (pair) ++D.cur.draws, px_note(c, r);
                if (defer_this) mark_strip(), ++D.atlas.strips;
                // A checked draw is read back next, a second variant outside a pair must follow the first in order, and a region copy is overwritten by the next one.
                if (p.checked || D.options.check_targets || (variants.size() > 1 && !pair) || !plan.copies.empty() || B.verts.size() >= 65536) flush_batch("checked, unpaired variant, region copy or full");
                if (D.early_calls && D.since_commit >= D.early_calls) {
                    if (g_batch_census) ++D.flushes["early commit"];
                    submit(false);
                }
            }
            if (p.checked || D.options.check_targets) submit(true);  // a checked draw is read back next
            return ok;
        };

        if (p.checked && D.options.pipelines == Options::Pipelines::Compare) {
            // The same draw twice from the same input, ubershader then the specialised pipeline (built here, waited for), and the two results compared bit for bit. The second stays in the
            // targets, for the comparison with the CPU renderer.
            const auto read_rect = [&](std::vector<std::uint32_t> &col, std::vector<std::uint32_t> &zv) {
                id<MTLCommandBuffer> rb = [D.queue commandBuffer];
                id<MTLBlitCommandEncoder> blit = [rb blitCommandEncoder];
                [blit copyFromTexture:color.tex sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(r.x0, r.y0, 0) sourceSize:MTLSizeMake(r.w(), r.h(), 1)
                             toBuffer:scratch(D.back, npx * 4) destinationOffset:0 destinationBytesPerRow:r.w() * 4 destinationBytesPerImage:npx * 4];
                if (zt)
                    [blit copyFromTexture:zt->tex sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(r.x0, r.y0, 0) sourceSize:MTLSizeMake(r.w(), r.h(), 1)
                                 toBuffer:scratch(D.back_z, npx * 4) destinationOffset:0 destinationBytesPerRow:r.w() * 4 destinationBytesPerImage:npx * 4];
                [blit endEncoding];
                wait(rb);
                col.assign(static_cast<const std::uint32_t *>(D.back.contents), static_cast<const std::uint32_t *>(D.back.contents) + npx);
                if (zt) zv.assign(static_cast<const std::uint32_t *>(D.back_z.contents), static_cast<const std::uint32_t *>(D.back_z.contents) + npx);
            };
            std::vector<std::uint32_t> ca, za, cb2, zb;
            if (!encode(How::Uber)) return true;
            read_rect(ca, za);
            if (!encode(How::Specialised)) return true;
            read_rect(cb2, zb);
            Totals &V = D.totals;
            // The pipeline blends in fixed function (rounds to nearest where the ubershader truncates, as the GS does) in the draws whose key says so.
            bool fixed = false;
            for (const PipeKey &k : keys) fixed = fixed || k.fixed;
            const int kind = fixed ? 1 : 0;
            ++V.ab_draws;
            V.ab_pixels += npx;
            int worst = 0;
            std::uint64_t diff = 0, zdiff = 0;
            for (std::size_t i = 0; i < npx; ++i) {
                if (ca[i] != cb2[i]) {
                    ++diff;
                    for (int ch = 0; ch < 32; ch += 8) worst = std::max(worst, std::abs(static_cast<int>((ca[i] >> ch) & 255u) - static_cast<int>((cb2[i] >> ch) & 255u)));
                }
                if (zt && za[i] != zb[i]) ++zdiff;
            }
            V.ab_diff[kind] += diff;
            V.ab_draws_diff[kind] += diff != 0;
            V.ab_worst[kind] = std::max(V.ab_worst[kind], worst);
            V.ab_z_diff += zdiff;
            V.ab_draws_z_diff += zdiff != 0;
            mark();
            return true;
        }
        if (!encode(How::Auto)) return true;
        mark();
        // The run this primitive starts or continues (#103): only when nothing of the full path depends on its vertices beyond the rectangle and the alpha bound.
        Draws::Run &R = D.run;
        const bool zwrite = zt && !c.zmsk;
        // A draw of the palette scratch into its atlas slot is a run of its own (rt.atlas); any other draw into a target that could become one is not.
        bool simple = !p.checked && !D.options.check_targets && D.options.pipelines != Options::Pipelines::Compare && (variants.size() == 1 || D.batch.two) && plan.copies.empty() && !plan.uv_box && !plan.by_uv && plan.tsrc != 4u && !rt.strip &&
                      !defer_this && D.batch.prims && (rt.atlas || (color.id != D.atlas.tid && color.clut_reads < 8)) && (!used_uber || D.options.pipelines == Options::Pipelines::Uber);
        // before_write is a no-op on any page only while no CLUT entry lives in these targets.
        for (std::size_t i = 0; i < D.clut_srcs.size() && simple; ++i) simple = D.clut_srcs[i].tex != color.tex && (!zt || D.clut_srcs[i].tex != zt->tex);
        if (!simple) {
            R.live = false;
            return true;
        }
        const bool more = R.live && R.setup == g_setup_generation && R.epoch == D.epoch && R.color == &color && R.zt == zt && R.atlas == rt.atlas;
        if (!more) {
            R.cpages = PageSet{}, R.zpages = PageSet{}, R.tex = PageSet{};
            if (c.tme) {
                const std::uint32_t tw = texture_extent(c.tw, c.wms, c.minu, c.maxu), th = texture_extent(c.th, c.wmt, c.minv, c.maxv);
                for (std::uint32_t n = 0; n <= c.mxl; ++n)
                    R.tex |= hwpages::pages_of(c.tpsm, c.lvtbp[n], c.lvtbw[n], 0, 0, std::max(tw >> n, 1u) - 1, std::max(th >> n, 1u) - 1);
            }
        }
        R.cpages |= color_pages;
        if (zwrite) R.zpages |= z_pages;
        // A texture over pages the run writes is planned differently once they are written (ownership, feedback copies).
        if (R.tex.intersects(R.cpages) || R.tex.intersects(R.zpages)) {
            R.live = false;
            return true;
        }
        R.live = true, R.setup = g_setup_generation, R.epoch = D.epoch, R.c = c, R.color = &color, R.zt = zt, R.nverts = nverts, R.sched = sched, R.zwrite = zwrite, R.atlas = rt.atlas;
        R.alpha_key = c.abe && !c.pabe && c.colclamp && fclass != 2 && c.c == 0 && fixed_blend(c.a, c.b, c.d).ok;
        R.tex_alpha = tex ? tex->max_alpha : c.tme ? 255u : 0u;
        R.fixed = R.alpha_key && alpha_bound(c, vertex_alpha_max, R.tex_alpha) <= 0x80;
    }
    return true;
}

// The next primitive of a run (#103), when what its vertices change keeps it in the run: the same as the full path would record, without planning it again.
bool draw_fast(const Vertex *v, int count) {
    Draws &D = *g;
    Draws::Run &R = D.run;
    if (!R.live || R.setup != g_setup_generation || R.epoch != D.epoch || !D.batch.prims) return false;
    const Cfg &c = R.c;
    if (c.prim >= 3 && c.prim <= 5 && count < 3) return false;
    const int nverts = R.nverts;
    Rect r = draw_rect(c, v, nverts);
    if (r.empty()) return false;
    const Rect r_margin = r;
    bool tight = false;
    if (R.sched && c.prim == 6) {
        const std::int32_t x0 = static_cast<std::int32_t>(v[0].x) - c.ofx, x1 = static_cast<std::int32_t>(v[1].x) - c.ofx, y0 = static_cast<std::int32_t>(v[0].y) - c.ofy,
                           y1 = static_cast<std::int32_t>(v[1].y) - c.ofy;
        if (((x0 | x1 | y0 | y1) & 15) == 0) {
            const Rect t{std::max(std::min(x0, x1) / 16, r.x0), std::max(std::min(y0, y1) / 16, r.y0), std::min(std::max(x0, x1) / 16 - 1, r.x1), std::min(std::max(y0, y1) / 16 - 1, r.y1)};
            if (!t.empty() && std::min(x0, x1) >= 0 && std::min(y0, y1) >= 0) r = t, tight = true;
        }
    }
    Target &color = *R.color;
    Target *zt = R.zt;
    // target_for would grow a target the rectangle reaches past.
    const auto fits = [&](const Target &t) {
        std::uint32_t pw, ph;
        hwpages::page_dims(t.psm, pw, ph);
        const std::uint32_t rows = static_cast<std::uint32_t>(std::max(c.scay1 + 1, r.y1 + 1));
        return std::min<std::uint32_t>((rows + ph - 1) / ph * ph, 4096) <= t.h1;
    };
    if (!fits(color) || (zt && !fits(*zt))) return false;
    const std::uint32_t rx0 = static_cast<std::uint32_t>(r.x0), ry0 = static_cast<std::uint32_t>(r.y0), rx1 = static_cast<std::uint32_t>(r.x1), ry1 = static_cast<std::uint32_t>(r.y1);
    const PageSet color_pages = hwpages::pages_of(c.fpsm, c.fbp, c.fbw, rx0, ry0, rx1, ry1);
    // Pages the run has not drawn yet are drawn the full way below (owner, the other targets' copies), unless the run's texture reads them (planned differently then).
    const PageSet new_color = color_pages.without(R.cpages);
    if (new_color.intersects(R.tex)) return false;
    // schedule_pre's part that depends on the rectangle (the rest is the setup's: the texture and CLUT reads, which nothing in a run changes): writes over waiting work, pages
    // whose newest contents are in the atlas, and for a draw into the atlas slot the slot's bounds.
    if (R.atlas && !(tight && r.x0 >= 0 && r.y0 >= 0 && r.x1 <= 63 && r.y1 <= 31)) return false;
    if (!D.deferred.empty()) {
        const auto writes = [&](const BlockSet &s) {
            return rect_hits(s, c.fpsm, c.fbp, c.fbw, rx0, ry0, rx1, ry1) || (R.zwrite && rect_hits(s, c.zpsm, c.zbp, c.fbw, rx0, ry0, rx1, ry1));
        };
        if (writes(D.def_w) || writes(D.def_r) || (color.tex == D.def_cw_tex && writes(D.def_cw))) return false;
        if (zt && !R.zwrite && rect_hits(D.def_w, c.zpsm, c.zbp, c.fbw, rx0, ry0, rx1, ry1)) return false;
    }
    const auto held = [&](const Target &t, std::uint32_t psm, std::uint32_t bp, const PageSet &pages) {  // ensure() would load nothing
        const PageSet touched = tight ? hwpages::pages_of(psm, bp, c.fbw, static_cast<std::uint32_t>(r_margin.x0), static_cast<std::uint32_t>(r_margin.y0), static_cast<std::uint32_t>(r_margin.x1),
                                                          static_cast<std::uint32_t>(r_margin.y1))
                                      : pages;
        return !(touched & t.pages).without(t.valid).any();
    };
    if (!held(color, c.fpsm, c.fbp, color_pages)) return false;
    PageSet z_pages;
    if (zt) {
        z_pages = hwpages::pages_of(c.zpsm, c.zbp, c.fbw, rx0, ry0, rx1, ry1);
        if ((R.zwrite && z_pages.without(R.zpages).intersects(R.tex)) || !held(*zt, c.zpsm, c.zbp, z_pages)) return false;
    }
    if (!R.atlas && D.atlas.dirty.any() && (color_pages.intersects(D.atlas.dirty) || (R.zwrite && z_pages.intersects(D.atlas.dirty)))) return false;
    std::uint32_t vertex_alpha_max = 0;
    for (int i = 0; i < nverts; ++i) vertex_alpha_max = std::max<std::uint32_t>(vertex_alpha_max, v[i].a);
    if (R.alpha_key && (alpha_bound(c, vertex_alpha_max, R.tex_alpha) <= 0x80) != R.fixed) return false;
    // What the full path records for it: its vertices in the batch, its pages drawn (already the run's: only their serials move).
    Draws::Batch &B = D.batch;
    for (int i = 0; i < nverts; ++i) {
        const Vertex &s = v[i];
        B.verts.push_back(HwVertex{s.x, s.y, s.z, static_cast<std::uint32_t>(s.r) | (static_cast<std::uint32_t>(s.g) << 8) | (static_cast<std::uint32_t>(s.b) << 16) | (static_cast<std::uint32_t>(s.a) << 24),
                                   s.f, s.q, s.s, s.t, s.u, s.v});
    }
    ++B.prims;
    ++D.cur.draws;
    px_note(c, r);
    if (B.two) ++D.cur.draws, px_note(c, r);  // the fail variant's draw (#124)
    Totals &T = D.totals;
    ++T.draws, ++T.drawn, ++T.fast;
    D.pending.active = false;
    if (R.atlas) atlas_cover(c, r);
    // drawn(), cheaper on the run's pages: they are this target's already and no other target holds them.
    const auto mark = [&](Target &t, const PageSet &pages, const PageSet &fresh, PageSet &run_pages) {
        if (fresh.any()) {
            drawn(t, pages);
            run_pages |= fresh;
            return;
        }
        bump(pages);
        D.synced.remove(pages);
        T.t_draw_pages += pages.count();
    };
    mark(color, color_pages, new_color, R.cpages);
    if (R.zwrite) mark(*zt, z_pages, z_pages.without(R.zpages), R.zpages);
    if (R.atlas) D.atlas.dirty |= color_pages;
    D.drew = true;
    if (B.verts.size() >= 65536) flush_batch("full");
    return true;
}

namespace {

// ---- GT4's colour-tile loop as one pass at the scale (#128) ----
//
// Per 64 x 32 tile of the scene (140 tiles cover a 640 x 448 frame), the loop draws 48 sprites into a 64 x 32 CT32 palette scratch: a PSMT8 view of the tile's page through
// the loop's palette, one colour channel per sprite (vertex colour 0x80 in that channel, the others added with Cs + Cd), so the scratch holds eight 256-entry palettes made of
// the tile's own bytes. Then eight 8 x 32 CT24 strips write the tile back, each through one of those palettes loaded as the CLUT, with a fixed index texture. tone_prove()
// follows every byte of the first tile through that chain; the pass then does what it proved: each channel of each pixel through the palette, alpha kept.

using Tone = Draws::Tone;

int tone_ctx(const State &st) {
    std::uint64_t attr = st.prim;
    if (!(st.prmodecont & 1u)) attr = (st.prim & 7u) | (st.prmode & ~7ull);
    return static_cast<int>((attr >> 9) & 1u);
}

Tone::Regs tone_regs(const State &st) {
    Tone::Regs r;
    const std::uint64_t g0[10] = {st.prim, (st.prmodecont & 1u) ? 0ull : st.prmode, st.prmodecont, st.texa, st.fogcol, st.scanmsk, st.colclamp, st.pabe, st.dthe, st.dimx};
    std::memcpy(r.g, g0, sizeof r.g);
    const Context &c = st.ctx[tone_ctx(st)];
    const std::uint64_t c0[12] = {c.tex0, c.clamp, c.tex1, c.xyoffset, c.miptbp1, c.miptbp2, c.scissor, c.alpha, c.test, c.fba, c.frame, c.zbuf};
    std::memcpy(r.c, c0, sizeof r.c);
    return r;
}

// A draw that can be a scratch sprite of the loop: a textured sprite with UVs, PSMT8 over CT32 with the alpha masked. Cheap: it runs on every primitive while no run is open.
bool tone_scratch_like(const State &st) {
    if ((st.prim & 7u) != 6) return false;
    std::uint64_t attr = st.prim;
    if (!(st.prmodecont & 1u)) attr = (st.prim & 7u) | (st.prmode & ~7ull);
    if (!(attr & 0x10u) || !(attr & 0x100u)) return false;
    const Context &c = st.ctx[(attr >> 9) & 1u];
    return ((c.frame >> 24) & 0x3Fu) == PSMCT32 && (c.frame >> 32) == 0xFF000000ull && ((c.tex0 >> 20) & 0x3Fu) == PSMT8;
}

// The pixels of a sprite and the texel each samples, as raster.cpp's sprite() and sample() (point sampling) compute them: f(x, y, u, v) with u, v wrapped.
template <typename F> void tone_sprite(const Cfg &c, const Vertex *v, F f) {
    const Vertex &p = v[0], &q = v[1];
    const float x0 = (static_cast<float>(p.x) - static_cast<float>(c.ofx)) / 16.0f, y0 = (static_cast<float>(p.y) - static_cast<float>(c.ofy)) / 16.0f;
    const float x1 = (static_cast<float>(q.x) - static_cast<float>(c.ofx)) / 16.0f, y1 = (static_cast<float>(q.y) - static_cast<float>(c.ofy)) / 16.0f;
    const float as = static_cast<float>(p.u), at = static_cast<float>(p.v), bs = static_cast<float>(q.u), bt = static_cast<float>(q.v);
    const float left = std::min(x0, x1), right = std::max(x0, x1), top = std::min(y0, y1), bottom = std::max(y0, y1);
    const int minx = std::max(c.scax0, static_cast<int>(std::ceil(left))), maxx = std::min(c.scax1, static_cast<int>(std::ceil(right)) - 1);
    const int miny = std::max(c.scay0, static_cast<int>(std::ceil(top))), maxy = std::min(c.scay1, static_cast<int>(std::ceil(bottom)) - 1);
    const float dx = x1 - x0, dy = y1 - y0;
    const auto wrap = [](int t, int size, int mode, std::uint32_t mn, std::uint32_t mx) {
        switch (mode) {
        case 0: return t & (size - 1);
        case 1: return std::clamp(t, 0, size - 1);
        case 2: return std::clamp(t, static_cast<int>(mn), static_cast<int>(mx));
        default: return static_cast<int>((static_cast<std::uint32_t>(t) & mn) | mx);
        }
    };
    for (int y = miny; y <= maxy; ++y) {
        const float ty = dy != 0.0f ? (static_cast<float>(y) - y0) / dy : 0.0f;
        const float t = at + (bt - at) * ty;
        for (int x = minx; x <= maxx; ++x) {
            const float tx = dx != 0.0f ? (static_cast<float>(x) - x0) / dx : 0.0f;
            const float s = as + (bs - as) * tx;
            const int u = wrap(static_cast<int>(std::floor(s / 16.0f)), 1 << c.tw, c.wms, c.minu, c.maxu);
            const int w = wrap(static_cast<int>(std::floor(t / 16.0f)), 1 << c.th, c.wmt, c.minv, c.maxv);
            f(x, y, static_cast<std::uint32_t>(u), static_cast<std::uint32_t>(w));
        }
    }
}

// The pixel rectangle of a sprite before the scissor, inclusive (empty when x1 < x0).
void tone_extent(const Cfg &c, const Vertex *v, int &x0, int &y0, int &x1, int &y1) {
    const float ax = (static_cast<float>(v[0].x) - static_cast<float>(c.ofx)) / 16.0f, bx = (static_cast<float>(v[1].x) - static_cast<float>(c.ofx)) / 16.0f;
    const float ay = (static_cast<float>(v[0].y) - static_cast<float>(c.ofy)) / 16.0f, by = (static_cast<float>(v[1].y) - static_cast<float>(c.ofy)) / 16.0f;
    x0 = static_cast<int>(std::ceil(std::min(ax, bx))), x1 = static_cast<int>(std::ceil(std::max(ax, bx))) - 1;
    y0 = static_cast<int>(std::ceil(std::min(ay, by))), y1 = static_cast<int>(std::ceil(std::max(ay, by))) - 1;
}

// What a draw of the loop must be besides its role: a point-sampled PSMT8 sprite with UVs and a CT32 palette, no fog, mipmaps, Z, alpha or destination alpha test.
bool tone_plain(const Cfg &c) {
    return c.prim == 6 && c.tme && c.fst && !c.fge && !c.bilinear && !c.mxl && c.tpsm == PSMT8 && (c.cpsm == 0 || c.cpsm == PSMCT32) && !c.zte && (!c.ate || c.atst == 1) &&
           !c.date && !c.fba && c.scanmsk < 2;
}

// The palette load between two tiles: 256 CT32 entries read from GS memory (no target owns their pages) that are the palette the first tile's scratch sprites read.
bool tone_pal_check(std::uint64_t tex0, std::uint64_t texclut) {
    Draws &D = *g;
    const std::uint32_t cpsm = static_cast<std::uint32_t>(tex0 >> 51) & 0xFu;
    if (cpsm != 0 && cpsm != PSMCT32) return false;
    const Draws::ClutPlan &P = clut_plan(tex0, texclut);
    if (P.n != 256) return false;
    const std::uint8_t *mem = memory();
    bool seen[256] = {};
    for (std::uint32_t i = 0; i < 256; ++i) {
        if (P.slot[i] >= 256 || D.owner[(P.a[i] >> 13) % kPages]) return false;
        std::uint32_t val;
        std::memcpy(&val, mem + (P.a[i] & (kMemorySize - 4)), 4);
        if (val != D.tone.pal[P.slot[i]]) return false;
        seen[P.slot[i]] = true;
    }
    for (bool b : seen)
        if (!b) return false;
    return true;
}

// The proof over the first tile's recorded events (see Draws::Tone). Sets the scene, its tile and the scratch; false (with the reason counted) when the tile is not the loop.
bool tone_prove() {
    Draws &D = *g;
    Tone &K = D.tone;
    const auto fail = [&](const char *why) {
        ++K.why[why];
        static const bool log = std::getenv("PS2_HW_TONE_LOG") != nullptr;
        if (log) std::fprintf(stderr, "[hw] colour-tile loop not taken, frame %llu: %s (%zu events)\n", static_cast<unsigned long long>(D.frame), why, K.items.size());
        return false;
    };
    // Per scratch pixel (by its GS address): the texels summed into it, each a GS byte address with the vertex colour that modulated it (r | g << 8 | b << 16). `n` < 0: unknown
    // (summed onto a pixel no sprite of the tile wrote, or more than three terms).
    struct Sum {
        int n = -1;
        std::int64_t a[3] = {};
        std::uint32_t w[3] = {};
    };
    std::unordered_map<std::uint32_t, Sum> scratch;
    int wrap = -1;                 // the scratch sprites' COLCLAMP, inverted (-1: no blended sprite yet)
    std::uint32_t mix[3] = {};     // W[j] by scene byte j, from the first strip pixel
    bool mixed = false;
    std::int64_t entry[256];
    std::fill(std::begin(entry), std::end(entry), -1);
    bool loaded = false, strips = false;
    std::unordered_map<std::uint32_t, int> written;  // scene pixels the strips wrote (x | y << 16)
    int bx0 = 1 << 20, by0 = 1 << 20, bx1 = -1, by1 = -1;
    const std::uint8_t *mem = memory();
    bool first = true;
    for (const Tone::Item &it : K.items) {
        const Cfg &c = it.c;
        if (it.kind == Tone::Kind::Load) {
            const std::uint32_t cpsm = static_cast<std::uint32_t>(it.tex0 >> 51) & 0xFu;
            if (cpsm != 0 && cpsm != PSMCT32) return fail("a CLUT load from the scratch that is not CT32");
            const Draws::ClutPlan &P = clut_plan(it.tex0, it.texclut);
            if (P.n != 256) return fail("a CLUT load from the scratch that is not 256 entries");
            for (std::uint32_t i = 0; i < 256; ++i) {
                if (P.slot[i] >= 256) return fail("a CLUT load from the scratch past entry 255");
                entry[P.slot[i]] = P.a[i];
            }
            loaded = true;
            continue;
        }
        if (!tone_plain(c)) return fail("a draw that is not a point-sampled PSMT8 sprite");
        if (it.kind == Tone::Kind::Scratch) {
            if (loaded) return fail("a scratch sprite after the strips started");
            if (first) K.s_fbp = c.fbp, K.s_fbw = c.fbw, K.tbp0 = c.tbp, first = false;
            if (c.fbp != K.s_fbp || c.fbw != K.s_fbw || c.fpsm != PSMCT32 || c.fbmsk != 0xFF000000u) return fail("a scratch sprite into another target");
            if (c.tbp != K.tbp0 || c.tfx != 0) return fail("a scratch sprite over another texture or not modulated");
            // Flat colour (a sprite takes its second vertex's), so one weight per channel for the whole sprite.
            const std::uint32_t col = it.v[1].r | (it.v[1].g << 8) | (it.v[1].b << 16);
            if (c.abe && (c.pabe || c.a != 0 || c.b != 2 || c.c != 2 || c.d != 1 || c.fix != 0x80u)) return fail("a scratch sprite blended other than Cs + Cd");
            if (c.abe) {
                if (wrap >= 0 && wrap != (c.colclamp ? 0 : 1)) return fail("scratch sprites with different COLCLAMP");
                wrap = c.colclamp ? 0 : 1;
            }
            tone_sprite(c, it.v, [&](int x, int y, std::uint32_t u, std::uint32_t w) {
                std::uint32_t a, bytes, bits;
                gs::pixel_bits(PSMT8, c.tbp, c.tbw, u, w, a, bytes, bits);
                auto ins = scratch.try_emplace(pixel_address(PSMCT32, K.s_fbp, K.s_fbw, static_cast<std::uint32_t>(x), static_cast<std::uint32_t>(y)));
                Sum &e = ins.first->second;
                if (!c.abe) e.n = 1, e.a[0] = a, e.w[0] = col;
                else if (ins.second || e.n < 0 || e.n == 3) e.n = -1;
                else e.a[e.n] = a, e.w[e.n] = col, ++e.n;
            });
            continue;
        }
        // A strip.
        if (!loaded) return fail("a strip before a CLUT load from the scratch");
        if (!strips) K.t_fbp = c.fbp, K.t_fbw = c.fbw, strips = true;
        if (c.fbp != K.t_fbp || c.fbw != K.t_fbw || c.fpsm != PSMCT24 || (c.fbmsk & 0xFFFFFFu) || c.abe || c.tfx != 1) return fail("a strip that is not a CT24 decal into the scene");
        int x0, y0, x1, y1;
        tone_extent(c, it.v, x0, y0, x1, y1);
        if (x0 < c.scax0 || x1 > c.scax1 || y0 < c.scay0 || y1 > c.scay1) return fail("a strip the scissor cuts");
        bool bad = false;
        const char *why = "";
        tone_sprite(c, it.v, [&](int x, int y, std::uint32_t u, std::uint32_t w) {
            if (bad) return;
            std::uint32_t a, bytes, bits;
            gs::pixel_bits(PSMT8, c.tbp, c.tbw, u, w, a, bytes, bits);
            if (D.owner[(a >> 13) % kPages]) {
                bad = true, why = "an index texture a target owns";
                return;
            }
            const std::uint32_t raw = mem[a & (kMemorySize - 1)];
            if (entry[raw] < 0) {
                bad = true, why = "a strip index with no CLUT entry from the scratch";
                return;
            }
            const auto e = scratch.find(static_cast<std::uint32_t>(entry[raw]));
            const std::uint32_t at = pixel_address(PSMCT32, K.t_fbp, K.t_fbw, static_cast<std::uint32_t>(x), static_cast<std::uint32_t>(y));
            // The entry must sum the pixel's own three colour bytes, each once, with the weights every other pixel of the tile has.
            std::uint32_t wt[3] = {};
            bool seen[3] = {};
            if (e == scratch.end() || e->second.n != 3) bad = true;
            for (int i = 0; i < 3 && !bad; ++i) {
                const std::int64_t j = e->second.a[i] - static_cast<std::int64_t>(at);
                if (j < 0 || j > 2 || seen[j]) bad = true;
                else seen[j] = true, wt[j] = e->second.w[i];
            }
            if (bad) {
                why = "a scene pixel that is not a sum of its own three colour bytes";
                return;
            }
            if (!mixed) std::copy(wt, wt + 3, mix), mixed = true;
            else if (!std::equal(wt, wt + 3, mix)) bad = true, why = "scene pixels mixed with different weights";
            if (++written[static_cast<std::uint32_t>(x) | (static_cast<std::uint32_t>(y) << 16)] > 1) bad = true, why = "a scene pixel written twice";
            bx0 = std::min(bx0, x), by0 = std::min(by0, y), bx1 = std::max(bx1, x), by1 = std::max(by1, y);
        });
        if (bad) return fail(why);
    }
    if (!strips) return fail("no strip");
    if (written.size() != 2048 || bx1 - bx0 != 63 || by1 - by0 != 31 || bx0 % 64 || by0 % 32) return fail("the strips do not cover one 64 x 32 tile");
    if (K.t_fbw == 0) return fail("a scene of width 0");
    const PageSet tile = hwpages::pages_of(PSMCT32, K.t_fbp, K.t_fbw, static_cast<std::uint32_t>(bx0), static_cast<std::uint32_t>(by0), static_cast<std::uint32_t>(bx1), static_cast<std::uint32_t>(by1));
    if (tile.intersects(K.scratch_pages)) return fail("the scratch in the scene's pages");
    if (wrap < 0) return fail("no blended scratch sprite");
    K.tx0 = bx0, K.ty0 = by0;
    std::copy(mix, mix + 3, K.mix), K.mix[3] = static_cast<std::uint32_t>(wrap);
    return true;
}

// Where tile `tbp` is, and whether the pass can do it: one page on from the first tile per 32 blocks, owned by the scene's colour target, inside it and inside every strip's
// scissor, not done yet in this run.
bool tone_tile(std::uint32_t tbp, Tone::Tile &t) {
    Draws &D = *g;
    Tone &K = D.tone;
    const std::int64_t delta = static_cast<std::int64_t>(tbp) - static_cast<std::int64_t>(K.tbp0);
    if (delta % 32) return false;
    const std::int64_t i = (K.ty0 / 32) * static_cast<std::int64_t>(K.t_fbw) + K.tx0 / 64 + delta / 32;
    if (i < 0 || i >= static_cast<std::int64_t>(K.t_fbw) * 64) return false;
    t.tbp = tbp, t.tx = static_cast<int>(i % K.t_fbw) * 64, t.ty = static_cast<int>(i / K.t_fbw) * 32;
    if (t.ty + 31 > 2047 || K.taken[static_cast<std::size_t>(i)]) return false;
    const int dx = t.tx - K.tx0, dy = t.ty - K.ty0;
    for (const Tone::Item &it : K.items) {
        if (it.kind != Tone::Kind::Strip) continue;
        int x0, y0, x1, y1;
        tone_extent(it.c, it.v, x0, y0, x1, y1);
        if (x0 + dx < it.c.scax0 || x1 + dx > it.c.scax1 || y0 + dy < it.c.scay0 || y1 + dy > it.c.scay1) return false;
    }
    const PageSet pages = hwpages::pages_of(PSMCT32, K.t_fbp, K.t_fbw, static_cast<std::uint32_t>(t.tx), static_cast<std::uint32_t>(t.ty), static_cast<std::uint32_t>(t.tx + 63),
                                            static_cast<std::uint32_t>(t.ty + 31));
    if (pages.intersects(K.scratch_pages)) return false;
    Target *owner = nullptr;
    bool ok = true;
    pages.each([&](std::uint32_t p) {
        Target *o = D.owner[p];
        if (!o || (owner && o != owner)) ok = false;
        owner = o;
    });
    if (!ok || !owner || owner->depth || !owner->tex || owner->bp != K.t_fbp || owner->bw != K.t_fbw || (owner->psm != PSMCT32 && owner->psm != PSMCT24)) return false;
    if (static_cast<std::uint32_t>(t.tx + 64) > owner->w1 || static_cast<std::uint32_t>(t.ty + 32) > owner->h1) return false;
    if (K.target && K.target != owner) return false;
    K.target = owner;
    return true;
}

// Whether a draw is the pattern's event `it` for tile `t`: the same registers (a scratch sprite's texture base at the tile) and vertices (a strip's moved by the tile).
bool tone_match(const Tone::Item &it, const State &st, const Vertex *v, int count, const Tone::Tile &t) {
    const Tone &K = g->tone;
    if (it.kind == Tone::Kind::Load || count != 2) return false;
    const Tone::Regs r = tone_regs(st);
    if (std::memcmp(r.g, it.regs.g, sizeof r.g) != 0 || std::memcmp(r.c + 1, it.regs.c + 1, sizeof r.c - sizeof r.c[0]) != 0) return false;
    const bool scratch = it.kind == Tone::Kind::Scratch;
    if (scratch ? ((r.c[0] ^ it.regs.c[0]) & ~0x3FFFull) != 0 || (r.c[0] & 0x3FFFu) != t.tbp : r.c[0] != it.regs.c[0]) return false;
    const std::uint32_t dx = scratch ? 0u : static_cast<std::uint32_t>(t.tx - K.tx0) * 16u, dy = scratch ? 0u : static_cast<std::uint32_t>(t.ty - K.ty0) * 16u;
    for (int i = 0; i < 2; ++i) {
        const Vertex &a = v[i], &b = it.v[i];
        if (a.x != b.x + dx || a.y != b.y + dy || a.z != b.z || a.r != b.r || a.g != b.g || a.b != b.b || a.a != b.a || a.u != b.u || a.v != b.v || a.f != b.f) return false;
    }
    return true;
}

// Draws the pattern's events of tile `t` again on the usual path: the first `n`, strips only with `strips`, after the palette load with `palette`.
void tone_replay(const Tone::Tile &t, std::size_t n, bool strips, bool palette) {
    Draws &D = *g;
    Tone &K = D.tone;
    if (palette && K.pal_known) ++D.epoch, clut_load_impl(K.pal_tex0, K.pal_texclut);
    for (std::size_t i = 0; i < n && i < K.items.size(); ++i) {
        const Tone::Item &it = K.items[i];
        ++D.epoch;
        if (it.kind == Tone::Kind::Load) {
            clut_load_impl(it.tex0, it.texclut);
            continue;
        }
        if (it.kind == Tone::Kind::Strip && !strips) continue;
        Cfg c = it.c;
        Vertex v[2] = {it.v[0], it.v[1]};
        if (it.kind == Tone::Kind::Scratch) {
            c.tbp = c.lvtbp[0] = t.tbp;
        } else {
            for (Vertex &x : v) x.x += static_cast<std::uint32_t>(t.tx - K.tx0) * 16u, x.y += static_cast<std::uint32_t>(t.ty - K.ty0) * 16u;
        }
        D.drew = false;
        draw_metal(c, nullptr, v, 2);
        if (D.drew) ++K.replayed;
        else {
            ++K.lost;
            static bool told = false;
            if (!told) std::fprintf(stderr, "[hw] colour-tile loop: a draw replayed at the end of a run was not taken by the Metal path (it is lost)\n"), told = true;
        }
    }
    ++D.epoch;
}

// The pass: every target pixel of the run's tiles through the palette, per channel (fs_tone), in one render pass on the scene's target.
void tone_emit() {
    Draws &D = *g;
    Tone &K = D.tone;
    Target &t = *K.target;
    const PageSet &pages = K.pages;
    if (!D.deferred.empty() || D.atlas.dirty.any()) {
        if (pages_hit(D.def_w, pages) || pages_hit(D.def_r, pages) || pages_hit(D.def_cw, pages) || pages.intersects(D.atlas.dirty)) settle("colour-tile pass");
    }
    before_write(t, pages);  // CLUT entries that live in these pages are copied out first
    // Boxes of GS pixels: tiles merged into runs along a row, then rows with the same runs merged.
    std::vector<Tone::Tile> ts = K.tiles;
    std::sort(ts.begin(), ts.end(), [](const Tone::Tile &a, const Tone::Tile &b) { return a.ty != b.ty ? a.ty < b.ty : a.tx < b.tx; });
    struct Box { int x0, y0, x1, y1; };  // inclusive
    std::vector<Box> rows;
    for (const Tone::Tile &a : ts) {
        if (!rows.empty() && rows.back().y0 == a.ty && rows.back().x1 + 1 == a.tx) rows.back().x1 = a.tx + 63;
        else rows.push_back({a.tx, a.ty, a.tx + 63, a.ty + 31});
    }
    std::vector<Box> boxes;
    for (const Box &r : rows) {
        bool merged = false;
        for (Box &b : boxes)
            if (b.x0 == r.x0 && b.x1 == r.x1 && b.y1 + 1 == r.y0) b.y1 = r.y1, merged = true;
        if (!merged) boxes.push_back(r);
    }
    const double sx = D.options.scale_x, sy = D.options.scale_y;
    id<MTLRenderCommandEncoder> enc = draw_enc(t.tex, nil);
    [enc setViewport:MTLViewport{0.0, 0.0, double(t.tex.width), double(t.tex.height), 0.0, 1.0}];
    [enc setRenderPipelineState:K.pso];
    [enc setFragmentBytes:K.pal length:sizeof K.pal atIndex:1];
    [enc setFragmentBytes:K.mix length:sizeof K.mix atIndex:2];
    for (const Box &b : boxes) {
        // Target pixel X belongs to GS pixel floor((X + 0.5) / scale), as in load_pages.
        const auto lo_px = [](int v, double s) { return static_cast<std::uint32_t>(std::max(0.0, std::ceil(v * s - 0.5))); };
        const std::uint32_t X0 = lo_px(b.x0, sx), Y0 = lo_px(b.y0, sy);
        const std::uint32_t X1 = std::min<std::uint32_t>(lo_px(b.x1 + 1, sx), static_cast<std::uint32_t>(t.tex.width)), Y1 = std::min<std::uint32_t>(lo_px(b.y1 + 1, sy), static_cast<std::uint32_t>(t.tex.height));
        if (X1 <= X0 || Y1 <= Y0) continue;
        [enc setScissorRect:MTLScissorRect{X0, Y0, X1 - X0, Y1 - Y0}];
        [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
    }
    drawn(t, pages);
    t.used = D.frame;
    ++K.passes, K.done += K.tiles.size();
}

// The run ends (an event that is not the loop's, or any other hwdraw event): the last tile's scratch and CLUT loads are drawn again, the pass is recorded, and a tile left half
// way is drawn on the usual path. With `drop` (GS memory was replaced) nothing is drawn.
void tone_end(bool drop = false) {
    if (!g) return;
    Draws &D = *g;
    Tone &K = D.tone;
    if (K.phase == Tone::Phase::Record) K.phase = Tone::Phase::Idle;  // the first tile was drawn as usual
    if (K.phase != Tone::Phase::Run) return;
    K.phase = Tone::Phase::Idle;
    if (!drop) {
        if (!K.tiles.empty()) {
            tone_replay(K.tiles.back(), K.items.size(), false, true);
            tone_emit();
        }
        if (K.pos || K.pre) ++K.breaks, tone_replay(K.cur, K.pos, true, K.pre);
    }
    for (const Tone::Tile &t : K.tiles) K.taken[static_cast<std::size_t>((t.ty / 32) * static_cast<int>(K.t_fbw) + t.tx / 64)] = 0;
    K.tiles.clear(), K.pages = PageSet{}, K.target = nullptr, K.pos = 0, K.pre = false;
    ++D.epoch;
}

// One event of the stream (a draw, or a CLUT load when `st` is null) through the loop's state machine. True when it is a tile's and the pass will do it (not drawn).
bool tone_take(const State *st, const Vertex *v, int count, std::uint64_t tex0, std::uint64_t texclut) {
    Draws &D = *g;
    Tone &K = D.tone;
    if (!K.on) return false;
    if (K.phase == Tone::Phase::Idle) {
        if (!st || K.reject_frame == D.frame || !tone_scratch_like(*st) || count != 2) return false;
        if (checked_run() || D.options.check_targets || D.options.pipelines == Options::Pipelines::Compare) return false;
        // The palette the scratch sprites read: 256 CT32 values in the CLUT.
        for (std::uint32_t i = 0; i < 256; ++i) {
            const Draws::ClutEntry &e = D.clut[i];
            if (e.src != -1 || e.half || e.rgb) return false;
            K.pal[i] = e.v;
        }
        K.items.clear(), K.strip_seen = false, K.scratch_pages = PageSet{}, K.pal_known = false;
        K.phase = Tone::Phase::Record;
    }
    if (K.phase == Tone::Phase::Record) {
        // The first tile, drawn as usual: its events are kept until the next tile starts (a palette load or a scratch sprite after the strips).
        const Tone::Item *s0 = K.items.empty() ? nullptr : &K.items.front();
        const bool scratch = st && tone_scratch_like(*st) && [&] {
            if (!s0) return true;
            const std::uint64_t frame = st->ctx[tone_ctx(*st)].frame;
            return (static_cast<std::uint32_t>(frame) & 0x1FFu) * 32u == s0->c.fbp && (static_cast<std::uint32_t>(frame >> 16) & 0x3Fu) == s0->c.fbw;
        }();
        bool scratch_load = false;
        if (!st) {
            const Draws::ClutPlan &P = clut_plan(tex0, texclut);
            scratch_load = P.pages.any() && !P.pages.without(K.scratch_pages).any();
        }
        if (K.strip_seen && (scratch || (!st && !scratch_load))) {
            if (!tone_prove()) {
                K.phase = Tone::Phase::Idle, K.reject_frame = D.frame, ++K.rejects;
                return false;
            }
            K.phase = Tone::Phase::Run, K.pos = 0, K.pre = false, K.tiles.clear(), K.pages = PageSet{}, K.target = nullptr, ++K.runs;
            K.taken.assign(static_cast<std::size_t>(K.t_fbw) * 64, 0);
            // The first tile was drawn as usual (its strips leave its pages to a CT24 view of the scene): it only counts as taken.
            K.taken[static_cast<std::size_t>((K.ty0 / 32) * static_cast<int>(K.t_fbw) + K.tx0 / 64)] = 1;
        } else {
            if (K.items.size() >= 256) {
                K.phase = Tone::Phase::Idle, K.reject_frame = D.frame, ++K.rejects, ++K.why["no second tile after 256 events"];
                return false;
            }
            const bool any_load = std::any_of(K.items.begin(), K.items.end(), [](const Tone::Item &x) { return x.kind == Tone::Kind::Load; });
            if ((st && count != 2) || (!st && K.items.empty()) || (st && !scratch && !any_load)) {  // not the loop
                K.phase = Tone::Phase::Idle;
                return false;
            }
            Tone::Item it;
            if (st) {
                it.c = decode(*st), it.regs = tone_regs(*st), it.v[0] = v[0], it.v[1] = v[1];
                it.kind = scratch && !K.strip_seen && (K.items.empty() || K.items.back().kind == Tone::Kind::Scratch) ? Tone::Kind::Scratch : Tone::Kind::Strip;
                if (it.kind == Tone::Kind::Strip) K.strip_seen = true;
                else {
                    int x0, y0, x1, y1;
                    tone_extent(it.c, it.v, x0, y0, x1, y1);
                    if (x0 < 0 || y0 < 0 || x1 < x0 || y1 < y0 || !it.c.fbw) {
                        K.phase = Tone::Phase::Idle;
                        return false;
                    }
                    K.scratch_pages |= hwpages::pages_of(PSMCT32, it.c.fbp, it.c.fbw, static_cast<std::uint32_t>(x0), static_cast<std::uint32_t>(y0), static_cast<std::uint32_t>(x1), static_cast<std::uint32_t>(y1));
                }
            } else {
                if (!scratch_load) {  // a palette load among the scratch sprites
                    K.phase = Tone::Phase::Idle;
                    return false;
                }
                it.kind = Tone::Kind::Load, it.tex0 = tex0, it.texclut = texclut, it.key = clut_plan(tex0, texclut).key;
            }
            K.items.push_back(it);
            return false;
        }
    }
    // A run: between tiles a palette load, then the pattern's events one by one.
    ++K.events;
    if (K.pos == 0) {
        if (!st) {
            if (!K.pre && (K.pal_known ? clut_plan(tex0, texclut).key == K.pal_key : tone_pal_check(tex0, texclut))) {
                if (!K.pal_known) K.pal_known = true, K.pal_key = clut_plan(tex0, texclut).key, K.pal_tex0 = tex0, K.pal_texclut = texclut;
                K.pre = true;
                return true;
            }
        } else if (K.pre && count == 2 && tone_scratch_like(*st)) {
            Tone::Tile t;
            const std::uint32_t tbp = static_cast<std::uint32_t>(st->ctx[tone_ctx(*st)].tex0) & 0x3FFFu;
            if (tone_tile(tbp, t) && tone_match(K.items[0], *st, v, count, t)) {
                K.cur = t, K.pos = 1;
                return true;
            }
        }
    } else {
        const Tone::Item &it = K.items[K.pos];
        const bool ok = st ? tone_match(it, *st, v, count, K.cur) : it.kind == Tone::Kind::Load && clut_plan(tex0, texclut).key == it.key;
        if (ok) {
            if (++K.pos == K.items.size()) {
                const Tone::Tile &t = K.cur;
                K.tiles.push_back(t);
                K.taken[static_cast<std::size_t>((t.ty / 32) * static_cast<int>(K.t_fbw) + t.tx / 64)] = 1;
                K.pages |= hwpages::pages_of(PSMCT32, K.t_fbp, K.t_fbw, static_cast<std::uint32_t>(t.tx), static_cast<std::uint32_t>(t.ty), static_cast<std::uint32_t>(t.tx + 63),
                                             static_cast<std::uint32_t>(t.ty + 31));
                K.pos = 0, K.pre = false;
            }
            return true;
        }
    }
    tone_end();
    return tone_take(st, v, count, tex0, texclut);  // Idle now: the event may start the next run's first tile
}

// PS2_HW_DUMP_TEXTURES=<dir> (#241): a survey of what textured primitives read, for epic #243 (where the menus' text comes from). Every texture a primitive reads from GS
// memory is written once as PNG, named by a hash of its decoded texels (CLUT indices for indexed formats, before the CLUT; the whole 2^TW x 2^TH extent), with its TEX0
// in textures.tsv; each CLUT an indexed texture is drawn with is written as `<id>_<clut>.png` and listed in cluts.tsv; per frame, the bounding area each texture covers in
// each frame buffer goes to areas.tsv (with MMAG), and host uploads to uploads.tsv. A texture over pages a target owns (a picture drawn at run time) is not decoded: it
// is listed with its owner. Diagnostic only, on the drawing thread: a per-primitive page check and a decode per new content; nothing when the variable is unset.
struct TexDump {
    std::string dir;
    std::FILE *textures = nullptr, *cluts = nullptr, *areas = nullptr, *uploads = nullptr;
    struct Seen {
        PageSet pages;
        std::uint64_t version = ~0ull, id = 0;
        bool target = false;
    };
    std::unordered_map<std::uint64_t, Seen> by_tex;  // by TEX0's base, width, format and size
    std::unordered_set<std::uint64_t> ids, variants;
    struct Area {
        double px = 0;
        std::uint64_t prims = 0;
        int x0 = 1 << 20, y0 = 1 << 20, x1 = -(1 << 20), y1 = -(1 << 20);  // bounding box in GS pixels, offset taken off
    };
    std::map<std::tuple<std::uint32_t, std::uint64_t, std::uint64_t, std::uint32_t>, Area> frame;  // (FBP, texture, CLUT, MMAG)
    std::size_t files = 0;
};

TexDump *texdump() {
    static TexDump *d = [] () -> TexDump * {
        const char *e = std::getenv("PS2_HW_DUMP_TEXTURES");
        if (!e || !*e) return nullptr;
        auto *t = new TexDump;
        t->dir = e;
        std::error_code ec;
        std::filesystem::create_directories(t->dir, ec);
        const auto open = [&](const char *name, const char *head) {
            std::FILE *f = std::fopen((t->dir + "/" + name).c_str(), "w");
            if (f) std::fputs(head, f);
            return f;
        };
        t->textures = open("textures.tsv", "id\tkind\tfirst_frame\ttbp\ttbw\tpsm\tw\th\towner_bp\towner_psm\towner_w\towner_h\n");
        t->cluts = open("cluts.tsv", "id\tclut\tfirst_frame\tcpsm\tcsa\tcbp\tentries\n");
        t->areas = open("areas.tsv", "frame\tfbp\tid\tclut\tmmag\tprims\tarea\tx0\ty0\tx1\ty1\n");
        t->uploads = open("uploads.tsv", "frame\tdbp\tdbw\tdpsm\tx\ty\tw\th\n");
        if (!t->textures || !t->cluts || !t->areas || !t->uploads) {
            std::fprintf(stderr, "[hw] PS2_HW_DUMP_TEXTURES: cannot write in %s\n", e);
            return nullptr;
        }
        std::fprintf(stderr, "[hw] texture dump (#241) into %s\n", e);
        return t;
    }();
    return d;
}

// A PNG with stored (uncompressed) deflate blocks: no zlib in the runtime's link line, and the files are diagnostics.
void write_png(const std::string &path, std::uint32_t w, std::uint32_t h, bool gray, const std::vector<std::uint8_t> &px) {
    static std::uint32_t crc_table[256];
    static const bool init = [] {
        for (std::uint32_t n = 0; n < 256; ++n) {
            std::uint32_t c = n;
            for (int k = 0; k < 8; ++k) c = c & 1u ? 0xEDB88320u ^ (c >> 1) : c >> 1;
            crc_table[n] = c;
        }
        return true;
    }();
    (void)init;
    std::FILE *f = std::fopen(path.c_str(), "wb");
    if (!f) return;
    const auto be32 = [](std::vector<std::uint8_t> &o, std::uint32_t v) {
        for (int s = 24; s >= 0; s -= 8) o.push_back(static_cast<std::uint8_t>(v >> s));
    };
    const auto chunk = [&](const char *type, const std::vector<std::uint8_t> &data) {
        std::vector<std::uint8_t> o;
        be32(o, static_cast<std::uint32_t>(data.size()));
        o.insert(o.end(), type, type + 4);
        o.insert(o.end(), data.begin(), data.end());
        std::uint32_t c = ~0u;
        for (std::size_t i = 4; i < o.size(); ++i) c = crc_table[(c ^ o[i]) & 255u] ^ (c >> 8);
        be32(o, ~c);
        std::fwrite(o.data(), 1, o.size(), f);
    };
    static const std::uint8_t sig[8] = {0x89, 'P', 'N', 'G', '\r', '\n', 0x1A, '\n'};
    std::fwrite(sig, 1, 8, f);
    std::vector<std::uint8_t> ihdr;
    be32(ihdr, w), be32(ihdr, h);
    ihdr.insert(ihdr.end(), {8, static_cast<std::uint8_t>(gray ? 0 : 6), 0, 0, 0});
    chunk("IHDR", ihdr);
    const std::size_t row = static_cast<std::size_t>(w) * (gray ? 1 : 4);
    std::vector<std::uint8_t> raw;
    raw.reserve((row + 1) * h);
    for (std::uint32_t y = 0; y < h; ++y) {
        raw.push_back(0);
        raw.insert(raw.end(), px.begin() + static_cast<std::ptrdiff_t>(y * row), px.begin() + static_cast<std::ptrdiff_t>((y + 1) * row));
    }
    std::vector<std::uint8_t> z = {0x78, 0x01};
    std::uint32_t a = 1, b = 0;
    for (std::uint8_t v : raw) a = (a + v) % 65521u, b = (b + a) % 65521u;
    for (std::size_t at = 0; at < raw.size() || at == 0; at += 65535) {
        const std::size_t n = std::min<std::size_t>(65535, raw.size() - at);
        const bool last = at + n >= raw.size();
        z.insert(z.end(), {static_cast<std::uint8_t>(last), static_cast<std::uint8_t>(n), static_cast<std::uint8_t>(n >> 8), static_cast<std::uint8_t>(~n), static_cast<std::uint8_t>(~n >> 8)});
        z.insert(z.end(), raw.begin() + static_cast<std::ptrdiff_t>(at), raw.begin() + static_cast<std::ptrdiff_t>(at + n));
        if (last) break;
    }
    be32(z, (b << 16) | a);
    chunk("IDAT", z);
    chunk("IEND", {});
    std::fclose(f);
}

std::uint8_t png_alpha(std::uint32_t a) { return static_cast<std::uint8_t>(std::min<std::uint32_t>(255, a * 2)); }

// PS2_HW_DUMP_HIDE=fonts drops the primitives that read a font atlas (a 128- or 256-texel-wide PSMT4 texture 512 or 1024 rows high), so a frame dump shows what text is
// left that is not drawn from a font. Returns whether to drop the primitive.
bool texdump_prim(TexDump &T, const State &st, const Vertex *v, int count) {
    const Cfg c = decode(st);
    if (!c.tme || count < 2) return false;
    Draws &D = *g;
    const std::uint32_t w = 1u << c.tw, h = 1u << c.th;
    const std::uint64_t tkey = c.tbp | (static_cast<std::uint64_t>(c.tbw) << 14) | (static_cast<std::uint64_t>(c.tpsm) << 20) | (static_cast<std::uint64_t>(c.tw) << 26) |
                               (static_cast<std::uint64_t>(c.th) << 30);
    auto [it, fresh] = T.by_tex.try_emplace(tkey);
    TexDump::Seen &s = it->second;
    if (fresh) s.pages = hwpages::pages_exact(c.tpsm, c.tbp, c.tbw, 0, 0, w - 1, h - 1);
    std::uint64_t newest = 0;
    const Target *owner = nullptr;
    s.pages.each([&](std::uint32_t p) {
        newest = std::max(newest, D.serial[p]);
        if (D.owner[p] && !D.synced.test(p) && !owner) owner = D.owner[p];
    });
    const std::uint64_t version = mix(newest, owner ? reinterpret_cast<std::uintptr_t>(owner) : 0);
    const bool idx = indexed(c.tpsm);
    if (version != s.version) {
        s.version = version;
        s.target = owner != nullptr;
        if (owner) {
            s.id = mix(mix(0xD7A47ull, owner->bp | (static_cast<std::uint64_t>(owner->psm) << 16)), tkey);
            if (T.ids.insert(s.id).second)
                std::fprintf(T.textures, "%016llx\ttarget\t%llu\t%X\t%u\t%02X\t%u\t%u\t%X\t%02X\t%u\t%u\n", static_cast<unsigned long long>(s.id), static_cast<unsigned long long>(D.frame), c.tbp,
                             c.tbw, c.tpsm, w, h, owner->bp, owner->psm, owner->w1, owner->h1);
        } else {
            std::vector<std::uint32_t> raw(static_cast<std::size_t>(w) * h);
            std::uint64_t id = mix(c.tpsm, w | (static_cast<std::uint64_t>(h) << 16));
            for (std::uint32_t y = 0; y < h; ++y)
                for (std::uint32_t x = 0; x < w; ++x) {
                    std::uint32_t r = read_pixel(c.tpsm, c.tbp, c.tbw, x, y);
                    if (idx) r &= (c.tpsm == PSMT8 || c.tpsm == PSMT8H) ? 255u : 15u;
                    raw[static_cast<std::size_t>(y) * w + x] = r;
                    id = mix(id, r);
                }
            s.id = id;
            if (T.ids.insert(id).second && T.files < 40000) {
                std::fprintf(T.textures, "%016llx\t%s\t%llu\t%X\t%u\t%02X\t%u\t%u\t\t\t\t\n", static_cast<unsigned long long>(id), idx ? "indexed" : "direct",
                             static_cast<unsigned long long>(D.frame), c.tbp, c.tbw, c.tpsm, w, h);
                char name[64];
                std::snprintf(name, sizeof name, "/%016llx.png", static_cast<unsigned long long>(id));
                if (idx) {
                    std::vector<std::uint8_t> g8(raw.size());
                    const bool four = !(c.tpsm == PSMT8 || c.tpsm == PSMT8H);
                    for (std::size_t i = 0; i < raw.size(); ++i) g8[i] = static_cast<std::uint8_t>(four ? raw[i] * 17u : raw[i]);
                    write_png(T.dir + name, w, h, true, g8);
                } else {
                    std::vector<std::uint8_t> rgba(raw.size() * 4);
                    for (std::size_t i = 0; i < raw.size(); ++i) {
                        std::uint32_t p = raw[i];
                        if (c.tpsm == PSMCT24 || c.tpsm == PSMZ24) p = (p & 0xFFFFFFu) | (0x80u << 24);
                        else if (c.tpsm != PSMCT32 && c.tpsm != PSMZ32) p = expand16(p, c.ta0, c.ta1, c.aem);
                        rgba[i * 4] = p & 255u, rgba[i * 4 + 1] = (p >> 8) & 255u, rgba[i * 4 + 2] = (p >> 16) & 255u, rgba[i * 4 + 3] = png_alpha(p >> 24);
                    }
                    write_png(T.dir + name, w, h, false, rgba);
                }
                ++T.files;
            }
        }
    }
    std::uint64_t clut = 0;
    if (idx && !s.target) {
        const bool eight = c.tpsm == PSMT8 || c.tpsm == PSMT8H;
        const std::uint32_t lo = eight ? 0u : (c.csa & 15u) * 16u, n = eight ? 256u : 16u;
        clut = mix(c.cpsm, lo);
        for (std::uint32_t i = 0; i < n; ++i) clut = mix(clut, st.clut[(lo + i) & 511u]);
        if (T.variants.insert(mix(s.id, clut)).second && T.variants.size() < 20000) {
            const Context &cx = st.ctx[(((st.prmodecont & 1u) ? st.prim : st.prmode) >> 9) & 1u];
            std::fprintf(T.cluts, "%016llx\t%016llx\t%llu\t%02X\t%u\t%X\t", static_cast<unsigned long long>(s.id), static_cast<unsigned long long>(clut), static_cast<unsigned long long>(D.frame), c.cpsm,
                         c.csa, static_cast<std::uint32_t>(cx.tex0 >> 37) & 0x3FFFu);
            for (std::uint32_t i = 0; i < n; ++i) std::fprintf(T.cluts, "%s%08X", i ? "," : "", st.clut[(lo + i) & 511u]);
            std::fputc('\n', T.cluts);
            // The colour picture of this variant, for looking at.
            const std::uint32_t mw = 1u << c.tw, mh = 1u << c.th;
            std::vector<std::uint8_t> rgba(static_cast<std::size_t>(mw) * mh * 4);
            const bool clut16 = !(c.cpsm == PSMCT32 || c.cpsm == PSMCT24);
            for (std::uint32_t y = 0; y < mh; ++y)
                for (std::uint32_t x = 0; x < mw; ++x) {
                    const std::uint32_t i = read_pixel(c.tpsm, c.tbp, c.tbw, x, y) & (eight ? 255u : 15u);
                    std::uint32_t p = st.clut[(lo + i) & 511u];
                    if (clut16) p = expand16(p, c.ta0, c.ta1, c.aem);
                    const std::size_t o = (static_cast<std::size_t>(y) * mw + x) * 4;
                    rgba[o] = p & 255u, rgba[o + 1] = (p >> 8) & 255u, rgba[o + 2] = (p >> 16) & 255u, rgba[o + 3] = png_alpha(p >> 24);
                }
            char name[80];
            std::snprintf(name, sizeof name, "/%016llx_%08llx.png", static_cast<unsigned long long>(s.id), static_cast<unsigned long long>(clut & 0xFFFFFFFFull));
            write_png(T.dir + name, mw, mh, false, rgba);
        }
    }
    // The primitive's bounding area in GS pixels (sprites: the rectangle; triangles: half the cross product).
    double area = 0;
    if (c.prim == 6) {
        const double dx = std::fabs(static_cast<double>(v[1].x) - v[0].x) / 16.0, dy = std::fabs(static_cast<double>(v[1].y) - v[0].y) / 16.0;
        area = dx * dy;
    } else if (c.prim >= 3 && count >= 3) {
        const double x0 = v[0].x / 16.0, y0 = v[0].y / 16.0, x1 = v[1].x / 16.0, y1 = v[1].y / 16.0, x2 = v[2].x / 16.0, y2 = v[2].y / 16.0;
        area = std::fabs((x1 - x0) * (y2 - y0) - (x2 - x0) * (y1 - y0)) / 2.0;
    }
    TexDump::Area &a = T.frame[{c.fbp, s.id, clut, c.bilinear ? 1u : 0u}];
    a.px += area, ++a.prims;
    for (int i = 0; i < std::min(count, 3); ++i) {
        const int x = (static_cast<int>(v[i].x) - c.ofx) / 16, y = (static_cast<int>(v[i].y) - c.ofy) / 16;
        a.x0 = std::min(a.x0, x), a.y0 = std::min(a.y0, y), a.x1 = std::max(a.x1, x), a.y1 = std::max(a.y1, y);
    }
    static const bool hide = [] {
        const char *e = std::getenv("PS2_HW_DUMP_HIDE");
        return e && std::strcmp(e, "fonts") == 0;
    }();
    return hide && c.tpsm == PSMT4 && (c.tw == 7 || c.tw == 8) && c.th >= 9;
}

void texdump_vblank(TexDump &T) {
    for (const auto &[k, a] : T.frame)
        std::fprintf(T.areas, "%llu\t%X\t%016llx\t%016llx\t%u\t%llu\t%.0f\t%d\t%d\t%d\t%d\n", static_cast<unsigned long long>(g->frame), std::get<0>(k),
                     static_cast<unsigned long long>(std::get<1>(k)), static_cast<unsigned long long>(std::get<2>(k)), std::get<3>(k), static_cast<unsigned long long>(a.prims), a.px,
                     a.x0, a.y0, a.x1, a.y1);
    T.frame.clear();
    for (std::FILE *f : {T.textures, T.cluts, T.areas, T.uploads}) std::fflush(f);
}

}  // namespace

bool before(const State &st, const Vertex *v, int count) {
    if (!g) return false;
    if (TexDump *td = texdump(); td && texdump_prim(*td, st, v, count)) return true;
    checkpoint();
    if (g->options.check_targets) g->event = "primitive " + std::to_string(g->totals.draws);
    g->drew = false;
    if (tone_take(&st, v, count, 0, 0)) return true;
    static const bool no_fast = std::getenv("PS2_HW_NO_FAST") != nullptr;
    if (!no_fast && draw_fast(v, count)) return true;
    const bool taken = draw_metal(decode(st), st.clut, v, count);
    if (!g->drew) {
        ++g->epoch;
        settle("cpu draw");  // pages the CPU renderer writes are GS memory's again: the work waiting on them is recorded first
        cpu_draw(st, v, count);
    }
    return taken;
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
    // A point-sampled texel decided within a 64th of a texel of its boundary, or an alpha test decided by a value within 1 of its threshold: the hardware path and the model
    // may take neighbouring texels or a neighbouring alpha, and the GS's own interpolation is not exact at that scale either.
    bool uv_edge = false;
    std::uint32_t color = 0, z = 0;
};

// `biased`: colour, alpha and fog are interpolated as the shader does, truncating after a thousandth is added (a value within a thousandth under an integer rounds up).
Model model(const Pending &p, int x, int y, std::uint32_t pre_color, std::uint32_t pre_z, bool biased = false) {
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
    double stq[3] = {0.0, 0.0, 1.0};  // S, T, Q (or U, V, 1), interpolated exactly
    const auto vertex_st = [&](const Vertex &v, double *o) {
        o[0] = c.fst ? static_cast<double>(v.u) : static_cast<double>(v.s);
        o[1] = c.fst ? static_cast<double>(v.v) : static_cast<double>(v.t);
        o[2] = c.fst ? 1.0 : static_cast<double>(v.q);
    };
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
            if (biased && k < 5) {
                i128 n = num * 1000 + area, d = static_cast<i128>(area) * 1000;
                if (d < 0) n = -n, d = -d;
                at[k] = static_cast<i64>(n >= 0 ? n / d : -((-n + d - 1) / d));
            }
        }
        if (!c.iip) at[0] = a2[0], at[1] = a2[1], at[2] = a2[2], at[3] = a2[3];
        double s0[3], s1[3], s2[3];
        vertex_st(V[0], s0), vertex_st(V[1], s1), vertex_st(V[2], s2);
        for (int k = 0; k < 3; ++k)
            stq[k] = (s0[k] * static_cast<double>(e[0]) + s1[k] * static_cast<double>(e[1]) + s2[k] * static_cast<double>(e[2])) / static_cast<double>(area);
    } else if (c.prim == 6) {
        const i64 x0 = static_cast<i64>(V[0].x) - c.ofx, x1 = static_cast<i64>(V[1].x) - c.ofx, y0 = static_cast<i64>(V[0].y) - c.ofy, y1 = static_cast<i64>(V[1].y) - c.ofy;
        const i64 px = static_cast<i64>(x) * 16, py = static_cast<i64>(y) * 16;
        if (px < std::min(x0, x1) || px >= std::max(x0, x1) || py < std::min(y0, y1) || py >= std::max(y0, y1)) return m;
        vertex_attrs(V[1], at);
        // S and T run from the first vertex to the second over the rectangle (the CPU renderer's tx, ty); Q is the second's.
        double sa[3], sb[3];
        vertex_st(V[0], sa), vertex_st(V[1], sb);
        const double fx0 = static_cast<double>(x0) / 16.0, fy0 = static_cast<double>(y0) / 16.0, dx = static_cast<double>(x1 - x0) / 16.0, dy = static_cast<double>(y1 - y0) / 16.0;
        const double tx = dx != 0.0 ? (x - fx0) / dx : 0.0, ty = dy != 0.0 ? (y - fy0) / dy : 0.0;
        stq[0] = sa[0] + (sb[0] - sa[0]) * tx;
        stq[1] = sa[1] + (sb[1] - sa[1]) * ty;
        stq[2] = sb[2];
    } else if (c.prim == 0) {
        const i64 px = (static_cast<i64>(V[0].x) - c.ofx) / 16, py = (static_cast<i64>(V[0].y) - c.ofy) / 16;
        if (px != x || py != y) return m;
        vertex_attrs(V[0], at);
        vertex_st(V[0], stq);
    } else {
        return m;
    }
    m.covered = true;
    const std::uint32_t zmax = z_max(c.zpsm);
    const std::uint32_t z = static_cast<std::uint32_t>(std::clamp<i64>(at[5], 0, zmax));
    if (c.scanmsk == 2 && !(y & 1)) return m;
    if (c.scanmsk == 3 && (y & 1)) return m;
    int r = static_cast<int>(at[0]), g = static_cast<int>(at[1]), b = static_cast<int>(at[2]), a = static_cast<int>(at[3]);
    if (c.tme && p.tex_pixels) {
        double u, v;
        if (c.fst) {
            u = stq[0] / 16.0;
            v = stq[1] / 16.0;
        } else {
            const double q = stq[2] != 0.0 ? stq[2] : 1.0;
            u = stq[0] / q * static_cast<double>(1u << c.tw);
            v = stq[1] / q * static_cast<double>(1u << c.th);
        }
        const auto wrap = [](long long coord, long long size, int mode, std::uint32_t mn, std::uint32_t mx) -> long long {
            switch (mode) {
            case 0: return coord & (size - 1);
            case 1: return std::clamp<long long>(coord, 0, size - 1);
            case 2: return std::clamp<long long>(coord, mn, mx);
            default: return static_cast<long long>((static_cast<std::uint32_t>(coord) & mn) | mx);
            }
        };
        const auto texel = [&](long long x, long long y) {
            x = std::min<long long>(wrap(x, 1ll << c.tw, c.wms, c.minu, c.maxu), p.tex_w - 1);
            y = std::min<long long>(wrap(y, 1ll << c.th, c.wmt, c.minv, c.maxv), p.tex_h - 1);
            return (*p.tex_pixels)[static_cast<std::size_t>(y) * p.tex_w + static_cast<std::size_t>(x)];
        };
        std::uint32_t t;
        if (!c.bilinear) {
            const double fu = std::floor(u), fv = std::floor(v);
            const double eu = u - fu, ev = v - fv;
            m.uv_edge = eu < 1.0 / 64 || eu > 1.0 - 1.0 / 64 || ev < 1.0 / 64 || ev > 1.0 - 1.0 / 64;
            t = texel(static_cast<long long>(fu), static_cast<long long>(fv));
        } else {
            u -= 0.5;
            v -= 0.5;
            const double fu = std::floor(u), fv = std::floor(v);
            const double fx = u - fu, fy = v - fv;
            const std::uint32_t c00 = texel(static_cast<long long>(fu), static_cast<long long>(fv)), c10 = texel(static_cast<long long>(fu) + 1, static_cast<long long>(fv));
            const std::uint32_t c01 = texel(static_cast<long long>(fu), static_cast<long long>(fv) + 1), c11 = texel(static_cast<long long>(fu) + 1, static_cast<long long>(fv) + 1);
            t = 0;
            for (int ch = 0; ch < 32; ch += 8) {
                const double ca = (c00 >> ch) & 0xFFu, cb = (c10 >> ch) & 0xFFu, cc = (c01 >> ch) & 0xFFu, cd = (c11 >> ch) & 0xFFu;
                const double top = ca + (cb - ca) * fx, bottom = cc + (cd - cc) * fx;
                t |= static_cast<std::uint32_t>(std::clamp(top + (bottom - top) * fy + 0.5, 0.0, 255.0)) << ch;
            }
        }
        const int tr = static_cast<int>(t & 0xFFu), tg = static_cast<int>((t >> 8) & 0xFFu), tb = static_cast<int>((t >> 16) & 0xFFu), ta = static_cast<int>(t >> 24);
        const auto cl = [](int x) { return std::clamp(x, 0, 255); };
        switch (c.tfx) {
        case 0: r = cl((tr * r) >> 7), g = cl((tg * g) >> 7), b = cl((tb * b) >> 7), a = c.tcc ? cl((ta * a) >> 7) : a; break;
        case 1: r = tr, g = tg, b = tb, a = c.tcc ? ta : a; break;
        case 2: r = cl(((tr * r) >> 7) + a), g = cl(((tg * g) >> 7) + a), b = cl(((tb * b) >> 7) + a), a = c.tcc ? cl(ta + a) : a; break;
        default: r = cl(((tr * r) >> 7) + a), g = cl(((tg * g) >> 7) + a), b = cl(((tb * b) >> 7) + a), a = c.tcc ? ta : a; break;
        }
    }
    if (c.ate && c.tme && std::abs(a - static_cast<int>(c.aref)) <= 1) m.uv_edge = true;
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
                out[i] = (((av - bv) * cc) >> 7) + dv;
            }
            r = out[0], g = out[1], b = out[2];
        }
        if (c.dimx) {
            const int dv = static_cast<int>((c.dimx >> ((y & 3) * 16 + (x & 3) * 4)) & 7u), dm = (dv ^ 4) - 4;
            r += dm, g += dm, b += dm;
        }
        if (c.colclamp) r = std::clamp(r, 0, 255), g = std::clamp(g, 0, 255), b = std::clamp(b, 0, 255);
        else r &= 0xFF, g &= 0xFF, b &= 0xFF;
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
        // A CT24 target holds GS memory's byte above the pixel as its alpha (#81); the GS reads the pixel with alpha 0x80, as frame_rgba does.
        const std::uint32_t alpha_or = c.fpsm == PSMCT24 ? 0x80000000u : 0u, alpha_and = c.fpsm == PSMCT24 ? 0x00FFFFFFu : 0xFFFFFFFFu;
        const bool line = c.prim == 1 || c.prim == 2;
        // A Z buffer on top of the frame (the title screen sets ZBP = FBP with ZMSK, then draws): the CPU renderer's colour writes change the "Z" it reads back, so
        // there is nothing to compare there.
        const std::uint32_t frame_blocks = c.fbw * ((static_cast<std::uint32_t>(c.scay1) + 32u) / 32u) * 32u;
        const bool z_alias = p.has_z && c.zbp < c.fbp + frame_blocks && c.fbp < c.zbp + frame_blocks;
        if (z_alias) ++D.totals.z_aliased;
        const bool use_z = p.has_z && !z_alias;
        std::uint32_t z_range = 0;
        {
            const int nv = c.prim == 0 ? 1 : (c.prim == 1 || c.prim == 2 || c.prim == 6) ? 2 : 3;
            std::uint32_t lo = ~0u, hi = 0;
            for (int i = 0; i < nv; ++i) lo = std::min(lo, p.verts[i].z), hi = std::max(hi, p.verts[i].z);
            z_range = hi - lo;
        }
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
        const bool mip_draw = c.tme && c.mxl;
        std::uint64_t mip_changed = 0, mip_over = 0, mip_aref = 0, mip_z_over = 0;
        int mip_worst = 0;
        std::uint64_t over = 0, self_loop = 0;
        std::uint64_t interp_edge = 0, z_uv = 0, z_interp = 0, uv_edge = 0, changed = 0, any = 0, noise = 0, defect = 0, defect_cover = 0, defect_rgb = 0, line_bad = 0, zlsb = 0, z_defect = 0, z_noise = 0, z_diff1 = 0, line_z = 0;
        int worst = 0;
        std::uint32_t z_worst = 0;
        int bad_x = -1, bad_y = -1;
        std::uint32_t bad_cpu = 0, bad_hw = 0, bad_pre = 0, bad_model = 0;
        static const char *const trace_env = std::getenv("PS2_HW_TRACE");
        const bool trace = trace_env && std::strtoull(trace_env, nullptr, 10) == p.index;
        int zb_x = -1, zb_y = -1;
        std::uint32_t zb_cpu = 0, zb_hw = 0, zb_pre = 0, zb_model = 0;
        for (int y = r.y0; y <= r.y1; ++y)
            for (int x = r.x0; x <= r.x1; ++x) {
                const std::size_t i = static_cast<std::size_t>(y - r.y0) * r.w() + (x - r.x0);
                const std::uint32_t cpu = frame_rgba(c.fpsm, c.fbp, c.fbw, x, y), h = (hw[i] & alpha_and) | alpha_or, pre = p.pre[i];
                const bool cpu_changed = cpu != pre, hw_changed = h != pre;
                changed += cpu_changed;
                int m_rgb = 0;
                const int m = distance(cpu, h, m_rgb);
                over += m > tolerance;
                if (m) ++any;
                worst = std::max(worst, m);
                const std::uint32_t pre_z = use_z ? p.pre_z[i] : 0;
                Model mod;
                if (!line && (m > tolerance || use_z)) mod = model(p, x, y, pre, pre_z);
                bool biased_agrees = false;
                if (!line && m > tolerance) {
                    int unused_b;
                    if (distance(mod.color, h, unused_b) > tolerance) biased_agrees = distance(model(p, x, y, pre, pre_z, true).color, h, unused_b) <= tolerance;
                }
                if (mip_draw) {
                    mip_changed += cpu_changed;
                    mip_worst = std::max(mip_worst, m);
                    if (m > tolerance) {
                        // One path wrote the pixel and the other did not, and the alpha that was written is within 1 of AREF: the alpha test was decided by a rounding unit of the
                        // filtered texel alpha (the CPU renderer filters in float, the shader fuses the multiply-add). Anything else is counted as over.
                        const std::uint32_t written = hw_changed ? h : cpu;
                        if (c.ate && cpu_changed != hw_changed && std::abs(static_cast<int>(written >> 24) - static_cast<int>(c.aref)) <= 1) ++mip_aref;
                        else ++mip_over;
                    }
                } else if (m > tolerance) {
                    if (line) {
                        ++line_bad;
                    } else {
                        int unused;
                        if (distance(mod.color, h, unused) <= tolerance) {
                            ++noise;
                        } else if (mod.z_edge) {
                            ++zlsb;
                        } else if (mod.uv_edge) {
                            ++uv_edge;
                        } else if (biased_agrees) {
                            ++interp_edge;
                        } else if (p.loop) {
                            ++self_loop;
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
                    if (dz > z_tolerance && mip_draw) {
                        // The same pixels as above (a written pixel moves its Z): counted with them when the colour is the alpha test's threshold.
                        const bool at_aref = c.ate && std::abs(static_cast<int>(h >> 24) - static_cast<int>(c.aref)) <= 1;
                        if (!at_aref) ++mip_z_over;
                    } else if (dz > z_tolerance) {
                        if (line) {
                            ++line_z;
                        } else {
                            const std::uint32_t dm = mod.z > zh ? mod.z - zh : zh - mod.z;
                            if (dm <= z_tolerance) {
                                ++z_noise;
                            } else if (mod.uv_edge) {
                                // The alpha test decided by a texel at its boundary (the same cause as in colour): the pixel is written by one path and not the other.
                                ++z_uv;
                            } else if (dm <= std::max<std::uint32_t>(z_tolerance * 4, z_range / 1000)) {
                                // The rasteriser evaluates Z with its own precision, which is relative to the span of Z across the triangle: on a sliver taller than the screen (a tall UI quad, a floor) it is off
                                // by up to a thousandth of that span.
                                ++z_interp;
                            } else if (p.loop) {
                                ++self_loop;  // the alpha test decided by a texel the CPU renderer had just written (see Pending::loop)
                            } else {
                                ++z_defect;
                                if (zb_x < 0) zb_x = x, zb_y = y, zb_cpu = zc, zb_hw = zh, zb_pre = pre_z, zb_model = mod.z;
                            }
                        }
                    }
                }
            }
        Totals &T = D.totals;
        if (mip_draw) ++T.mip_draws, T.mip_pixels += npx, T.mip_changed += mip_changed, T.mip_over += mip_over, T.mip_aref += mip_aref, T.mip_z_over += mip_z_over, T.mip_worst = std::max(T.mip_worst, mip_worst);
        ++T.checked;
        T.pixels += npx;
        T.changed += changed, T.any_diff += any, T.noise += noise, T.uv_edge += uv_edge, T.z_interp += z_interp, T.z_uv += z_uv, T.interp_edge += interp_edge, T.defect += defect, T.defect_cover += defect_cover, T.defect_rgb += defect_rgb, T.line_bad += line_bad, T.zlsb += zlsb;
        T.worst = std::max(T.worst, worst);
        if (use_z) T.z_pixels += npx, T.z_diff1 += z_diff1, T.z_defect += z_defect, T.z_noise += z_noise, T.line_z += line_z, T.zworst = std::max(T.zworst, z_worst), T.draws_z_bad += z_defect != 0;
        T.draws_bad += defect != 0;
        if (p.reads || p.clut_drawn) {
            // Draws that read pages the GPU drew (#81) or a CLUT loaded from them (#82), counted apart as well.
            for (Totals::Reads *R : {p.reads == 1 ? &T.r_tex : nullptr, p.reads == 2 ? &T.r_self : nullptr, p.clut_drawn ? &T.r_clut : nullptr})
                if (R) ++R->draws, R->pixels += npx, R->changed += changed, R->beyond += over, R->defects += defect, R->z_defects += z_defect, R->worst = std::max(R->worst, worst);
            T.x_loop_px += self_loop;
        }
        if (D.tsv)
            std::fprintf(D.tsv, "%llu\t%llu\t%u\t%d\t%d\t%d\t%d\t%02X\t%d\t%d\t%d\t%llu\t%llu\t%llu\t%llu\t%llu\t%d\t%llu\t%llu\t%u\t%d\t%02X\t%llu\n", static_cast<unsigned long long>(p.index),
                         static_cast<unsigned long long>(p.frame), c.prim, r.x0, r.y0, r.x1, r.y1, c.fpsm, c.abe, c.ate, c.zte, static_cast<unsigned long long>(changed),
                         static_cast<unsigned long long>(any), static_cast<unsigned long long>(noise), static_cast<unsigned long long>(defect), static_cast<unsigned long long>(line_bad), worst,
                         static_cast<unsigned long long>(z_noise), static_cast<unsigned long long>(z_defect), z_worst, c.tme, c.tme ? c.tpsm : 0u,
                         static_cast<unsigned long long>(uv_edge));
        if ((defect || z_defect) && D.samples.size() < 40) {
            char text[800];
            std::snprintf(text, sizeof text,
                          "draw %llu frame %llu prim %u fpsm %02X tex %d (psm %02X tfx %d tcc %d bilinear %d fst %d wrap %d/%d) abe %d (A%d B%d C%d D%d) ate %d (ATST %d AFAIL %d) zte %d (ZTST %d zmsk %d psm %02X) fge %d date %d fbmsk %08X iip %d: %llu defects "
                          "(%llu coverage, %llu colour), first at %d,%d cpu %08X hw %08X model %08X pre %08X; Z defects %llu (first at %d,%d cpu %08X hw %08X model %08X pre %08X)",
                          static_cast<unsigned long long>(p.index), static_cast<unsigned long long>(p.frame), c.prim, c.fpsm, c.tme, c.tpsm, c.tfx, c.tcc, c.bilinear, c.fst, c.wms, c.wmt, c.abe, c.a, c.b, c.c, c.d, c.ate, c.atst, c.afail, c.zte, c.ztst, c.zmsk,
                          c.zpsm, c.fge, c.date, c.fbmsk, c.iip, static_cast<unsigned long long>(defect), static_cast<unsigned long long>(defect_cover), static_cast<unsigned long long>(defect_rgb), bad_x,
                          bad_y, bad_cpu, bad_hw, bad_model, bad_pre, static_cast<unsigned long long>(z_defect), zb_x, zb_y, zb_cpu, zb_hw, zb_model, zb_pre);
            std::string line = text + p.plan;
            const int nv = c.prim == 0 ? 1 : (c.prim == 1 || c.prim == 2 || c.prim == 6) ? 2 : 3;
            for (int i = 0; i < nv; ++i) {
                char vb[96];
                std::snprintf(vb, sizeof vb, " v%d (%.4f, %.4f z %X)", i, (static_cast<double>(p.verts[i].x) - c.ofx) / 16.0, (static_cast<double>(p.verts[i].y) - c.ofy) / 16.0, p.verts[i].z);
                line += vb;
            }
            D.samples.push_back(line);
        }
    }
}

void flush() {
    if (!g) return;
    tone_end();
    ++g->epoch;
    settle("present");
    submit(false);
}

namespace {

// The vertical scale of the targets in a display mode (#126): in interlaced field mode above 1x, twice the scale asked for, within a budget of 12.5 target pixels per GS
// pixel (2.5x5) and 8 rows per GS row (Metal's 16384 texels for a 2048-row target), never below the scale asked for; the scale asked for otherwise. The budget is the car
// select's GPU time (2026-11-20, headless, 300 frames from the frame gate's car-select state, GPU busy per frame): 2.5x 9.5 -> 12.7 ms at 2.5x5, but 3.25x 11.1 -> 20.0 ms
// at 3.25x6.5 and 15.9 at 3.25x5, its full-screen passes being fragment-bound. PS2_NO_FIELD_SCALE=1 keeps the scale asked for in both modes.
double field_scale(bool field) {
    const Draws &D = *g;
    static const bool off = std::getenv("PS2_NO_FIELD_SCALE") != nullptr;
    if (!field || off || (D.options.scale_x == 1.0 && D.base_y == 1.0)) return D.base_y;
    return std::max(D.base_y, std::min({2.0 * D.base_y, 12.5 / D.options.scale_x, 8.0}));
}

// The targets go to vertical scale `sy` (#126). Every page a target owns is written back into GS memory at 1x (a game run; gs-replay's GS memory is the CPU renderer's and
// already current), CLUT entries held in targets are copied into a snapshot, and the targets are dropped: draws make them again at the new scale and load their pages from
// GS memory, as after a state load. Costs one GPU wait; the game changes mode between scenes (menus to race and back), not within one.
void rescale(double sy, bool field) {
    Draws &D = *g;
    tone_end();
    ++D.epoch;
    settle("rescale");
    if (D.options.cpu_off) {
        PageSet all;
        for (std::uint32_t p = 0; p < kPages; ++p) all.set(p);
        write_back(all, Back::State);
    }
    bool held = false;
    for (const Draws::ClutEntry &e : D.clut) held = held || (e.src >= 0 && D.clut_srcs[static_cast<std::size_t>(e.src)].kind != 7);
    if (held) snapshot_clut(-1, true);
    compact_clut();
    submit(false);
    for (std::uint32_t p = 0; p < kPages; ++p) D.owner[p] = nullptr, D.expect[p] = nullptr, D.serial[p] = ++D.clock;
    D.synced = PageSet{};
    D.dl_src = PageSet{}, D.dl_pieces.clear();
    D.colors.clear(), D.depths.clear();
    D.all_stale = true;
    Draws::Atlas &A = D.atlas;
    A.tex = nil, A.enabled = true, A.tid = 0, A.target = nullptr, A.slot_valid = false, A.slot_read = false, A.dirty = PageSet{}, A.cov_n = 0;
    std::memset(A.cov, 0, sizeof A.cov);
    D.options.scale_y = sy;
    D.field_rows = field && sy != D.base_y;
    static const bool log = std::getenv("PS2_HW_FIELD_LOG") != nullptr;  // one line per switch
    if (log) std::fprintf(stderr, "[hw] frame %llu: %s mode, targets at %gx%g\n", static_cast<unsigned long long>(D.frame), field ? "field" : "frame", D.options.scale_x, sy);
}

}  // namespace

void display_mode(bool field) {
    if (!g) return;
    if (const double sy = field_scale(field); sy != g->options.scale_y) rescale(sy, field);
}

void vblank(std::uint64_t frame, const DisplayRegs &regs) {
    if (!g) return;
    if (TexDump *td = texdump()) texdump_vblank(*td);
    if (color32()) note_shown(regs);
    display_mode((regs.smode2 & 3u) == 3u);
    tone_end();
    ++g->epoch;
    Totals &T = g->totals;
    settle("vblank");
    g->atlas.tid = 0, g->atlas.target = nullptr, g->atlas.slot_valid = false;  // the targets may be dropped below: the next frame's loop starts over
    submit(false);
    if (g_trace_waits) g_wait_per_frame.push_back({g_wait_frame_ms, g_wait_frame_n}), g_wait_frame_ms = 0, g_wait_frame_n = 0;
    g->cur.no = g->frame_no++;
    if ((g->frame_no & 255u) == 0) {
        // Entries older than the buffers in flight are complete; a live target's stays (its eager copies are checked against it, #105).
        std::unordered_set<const void *> live;
        each_target([&](Target &t) { if (t.tex) live.insert((__bridge const void *)t.tex); });
        std::erase_if(g->wrote_at, [&](const auto &e) { return e.second + Draws::kSlots < g->cb_seq && !live.count(e.first); });
    }
    if (g->frame_recs.size() < 200000 && (g->cur.draws || g->cur.cbs)) g->frame_recs.push_back(g->cur);
    g->cur = {};
    checkpoint();
    if (g->options.check_targets) g->event = "vblank";
    drop_targets();
    g->frame = frame;
    // PS2_HW_COMPARE=<first frame> (#97, with PS2_HW_CPU=1 at 1x): from that frame on, the owned pages are compared with the CPU renderer's memory at every vblank (PS2_HW_COMPARE_LOG lists the pages).
    static const char *cmp = std::getenv("PS2_HW_COMPARE");
    if (cmp && !g->options.cpu_off && frame >= std::strtoull(cmp, nullptr, 10)) compare_memory();
    if (!g->options.check) return;  // a game run keeps no per-frame report
    T.tex_frames.push_back({g->frame, T.tex_key_ns, T.tex_loop_ns, T.tex_up_ns, T.tex_hits, T.tex_misses, T.tex_loop_px});
    T.table_frames.push_back({g->frame, g->colors.size() + g->depths.size(), T.t_draw_pages, T.t_uploads, T.t_uploads_over, T.t_invalidated, T.t_loaded, T.t_cpu_pages, T.v_hashes,
                              T.v_serials, T.t_tex_from});
}

bool cpu_left_out() { return g && g->options.cpu_off; }

void scale(double &x, double &y) {
    x = g ? g->options.scale_x : 1.0;
    y = g ? g->options.scale_y : 1.0;
}

bool field_rows() { return g && g->field_rows; }

bool page_target(std::uint32_t page, PageTarget &out) {
    if (!g) return false;
    tone_end();
    ++g->epoch;
    settle("present");
    const Target *t = g->owner[page % kPages];
    if (!t || t->depth || !t->tex) return false;
    out = PageTarget{t->tex, t->bp, t->bw, t->psm, t->w1, t->h1, t->bottom};
    return true;
}

void transfer(const State &s, std::uint64_t dir) {
    if (!g) return;
    tone_end();
    ++g->epoch;
    Draws &D = *g;
    Totals &T = D.totals;
    settle("transfer");
    checkpoint();
    dir &= 3u;
    const std::uint64_t buf = s.bitbltbuf, pos = s.trxpos, reg = s.trxreg;
    const std::uint32_t sbp = static_cast<std::uint32_t>(buf) & 0x3FFFu, sbw = static_cast<std::uint32_t>(buf >> 16) & 0x3Fu, spsm = static_cast<std::uint32_t>(buf >> 24) & 0x3Fu;
    const std::uint32_t dbp = static_cast<std::uint32_t>(buf >> 32) & 0x3FFFu, dbw = static_cast<std::uint32_t>(buf >> 48) & 0x3Fu, dpsm = static_cast<std::uint32_t>(buf >> 56) & 0x3Fu;
    const std::uint32_t ssax = static_cast<std::uint32_t>(pos) & 0x7FFu, ssay = static_cast<std::uint32_t>(pos >> 16) & 0x7FFu;
    const std::uint32_t dsax = static_cast<std::uint32_t>(pos >> 32) & 0x7FFu, dsay = static_cast<std::uint32_t>(pos >> 48) & 0x7FFu;
    const std::uint32_t rrw = static_cast<std::uint32_t>(reg) & 0xFFFu, rrh = static_cast<std::uint32_t>(reg >> 32) & 0xFFFu;
    if (D.options.check_targets) D.event = dir == 0 ? "host upload" : dir == 1 ? "download" : "local copy";
    if (TexDump *td = texdump(); td && dir == 0)
        std::fprintf(td->uploads, "%llu\t%X\t%u\t%02X\t%u\t%u\t%u\t%u\n", static_cast<unsigned long long>(D.frame), dbp, dbw, dpsm, dsax, dsay, rrw, rrh);
    if (dir == 1 || dir == 2) {
        // Reads of pages a target owns: a real run needs them from the GPU (local copies #83, downloads #84).
        const PageSet src = hwpages::transfer_pages(spsm, sbp, sbw, ssax, ssay, rrw, rrh);
        bool from = false;
        src.each([&](std::uint32_t p) { from = from || D.owner[p]; });
        if (dir == 1) ++T.t_downloads, T.t_downloads_from += from;
        else ++T.t_copies, T.t_copies_from += from;
        // A download of pages a target drew since they were last written back (#84): the one synchronous readback, before render_read_image reads GS memory. The emulation
        // thread waits for it only on a miss of the #48 cache; a hit's refresh runs it on this thread.
        if (dir == 1 && from) {
            if (D.options.cpu_off) D.dl_src = src;  // written back (or copied) when the download is read (#105)
            else write_back(src, Back::Download);
        }
        // A local copy is read by the CPU renderer from GS memory, which the owner's pages reach only through a write-back (#97).
        if (dir == 2 && from && D.options.cpu_off) D.why_read = "local copy source", write_back(src, Back::Read);
    }
    if (dir == 0 || dir == 2) {
        const PageSet dst = hwpages::transfer_pages(dpsm, dbp, dbw, dsax, dsay, rrw, rrh);
        // What the transfer leaves of a page a target owns is GS memory's from here on: the target's pixels go back first (#97).
        if (D.options.cpu_off) {
            // Pages the rectangle covers whole need nothing back; the rest of a page it only partly writes is GS memory's from here on, so the target's pixels go back first.
            PageSet partial = dst;
            std::uint32_t pw, ph;
            page_dims(dpsm, pw, ph);
            const std::uint32_t X0 = (dsax + pw - 1) / pw * pw, Y0 = (dsay + ph - 1) / ph * ph, X1 = (dsax + rrw) / pw * pw, Y1 = (dsay + rrh) / ph * ph;
            if (dsax + rrw <= dbw * 64u && X1 > X0 && Y1 > Y0) partial = dst.without(hwpages::pages_of(dpsm, dbp, dbw, X0, Y0, X1 - 1, Y1 - 1));
            D.why_read = "transfer destination";
            static const bool dbg = std::getenv("PS2_HW_STALE") != nullptr;
            if (dbg) {
                std::string own;
                partial.each([&](std::uint32_t p) {
                    if (const Target *t = D.owner[p]; t && !D.synced.test(p) && own.size() < 200) {
                        char b[96];
                        std::snprintf(b, sizeof b, " p%u:%s bp %X bw %u psm %02X %ux%u", p, t->depth ? "z" : "c", t->bp, t->bw, t->psm, t->w1, t->h1);
                        own += b;
                    }
                });
                if (!own.empty())
                    std::fprintf(stderr, "[hw] transfer written back: dir %llu frame %llu dbp %X dbw %u dpsm %02X at %u,%u %ux%u, owners%s\n", static_cast<unsigned long long>(dir),
                                 static_cast<unsigned long long>(D.frame), dbp, dbw, dpsm, dsax, dsay, rrw, rrh, own.c_str());
            }
            write_back(partial, Back::Read);
        }
        const bool over = memory_write(dst) != 0;
        if (dir == 0) ++T.t_uploads, T.t_upload_pages += dst.count(), T.t_uploads_over += over;
        else T.t_copy_pages += dst.count(), T.t_copies_over += over;
    }
}

void clut_load(std::uint64_t tex0, std::uint64_t texclut) {
    if (!g) return;
    if (tone_take(nullptr, nullptr, 0, tex0, texclut)) return;
    ++g->epoch, clut_load_impl(tex0, texclut);
}

void memory_loaded() {
    if (!g) return;
    tone_end(true);  // GS memory was replaced: the tiles taken belong to the frame that was
    ++g->epoch;
    Draws &D = *g;
    settle("memory");
    D.atlas.tid = 0, D.atlas.target = nullptr, D.atlas.slot_valid = false;
    D.dl_src = PageSet{}, D.dl_pieces.clear();
    clut_from_state();
    each_target([](Target &t) { t.valid = PageSet{}; });
    for (std::uint32_t p = 0; p < kPages; ++p) D.owner[p] = nullptr, D.serial[p] = ++D.clock;
    D.synced = PageSet{};
    if (D.options.check_targets) {
        D.shadow.assign(memory(), memory() + kMemorySize);
        D.marked = PageSet{};
        D.marked_gpu = PageSet{};
    }
}

void download_now() {
    if (!g || !g->dl_src.any()) return;
    tone_end();
    const PageSet src = g->dl_src;
    g->dl_src = PageSet{};
    ++g->epoch;
    write_back(src, Back::Download);
}

bool download_defer() {
    if (!g || !g->dl_src.any()) return false;
    Draws &D = *g;
    tone_end();
    const PageSet want = D.dl_src;
    D.dl_src = PageSet{};
    ++D.epoch;
    settle("download");
    D.dl_pieces.clear();
    const double sx = D.options.scale_x, sy = D.options.scale_y;
    std::size_t bytes = 0;
    std::vector<Target *> owners;
    want.each([&](std::uint32_t p) {
        Target *t = D.owner[p];
        if (t && !D.synced.test(p) && std::find(owners.begin(), owners.end(), t) == owners.end()) owners.push_back(t);
    });
    std::vector<std::pair<Target *, std::size_t>> src;  // the target of each piece, for the copy
    for (Target *t : owners) {
        std::uint32_t pw, ph;
        page_dims(t->psm, pw, ph);
        const std::uint32_t pr = hwpages::per_row(t->bw, pw), tw = static_cast<std::uint32_t>(t->tex.width), th = static_cast<std::uint32_t>(t->tex.height);
        hwpages::each_logical(t->psm, t->bw, t->bp, 0, 0, t->w1 - 1, t->h1 - 1, [&](std::uint32_t logical, std::uint32_t p) {
            if (!want.test(p) || D.owner[p] != t || D.synced.test(p)) return;
            Draws::DlPiece c{};
            c.psm = t->psm, c.bp = t->bp, c.bw = t->bw, c.depth = t->depth, c.ct24 = !t->depth && t->psm == PSMCT24, c.tw = tw, c.th = th, c.page = p, c.at = bytes;
            c.x0 = (logical % pr) * pw, c.y0 = (logical / pr) * ph;
            c.x1 = std::min(c.x0 + pw, t->w1) - 1, c.y1 = std::min(c.y0 + ph, t->h1) - 1;
            c.X0 = back_at(c.x0, sx, tw), c.Y0 = back_at(c.y0, sy, th);
            c.W = back_at(c.x1, sx, tw) - c.X0 + 1;
            const std::uint32_t H = back_at(c.y1, sy, th) - c.Y0 + 1;
            bytes += static_cast<std::size_t>(c.W) * H * 4;
            D.dl_pieces.push_back(c);
            src.push_back({t, H});
        });
    }
    if (D.dl_pieces.empty()) return false;
    @autoreleasepool {
        id<MTLBuffer> buf = scratch(D.dl_buf, bytes);
        id<MTLBlitCommandEncoder> blit = blit_enc("download copy");
        for (std::size_t i = 0; i < D.dl_pieces.size(); ++i) {
            const Draws::DlPiece &c = D.dl_pieces[i];
            const std::uint32_t H = static_cast<std::uint32_t>(src[i].second);
            [blit copyFromTexture:src[i].first->tex sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(c.X0, c.Y0, 0) sourceSize:MTLSizeMake(c.W, H, 1) toBuffer:buf
                destinationOffset:c.at destinationBytesPerRow:c.W * 4 destinationBytesPerImage:static_cast<NSUInteger>(c.W) * H * 4];
        }
        submit(false);
    }
    D.dl_seq = D.cb_seq;
    ++D.totals.b_dl_deferred;
    return true;
}

void download_resolve_begin() {
    if (!g || g->dl_pieces.empty()) return;
    Draws &D = *g;
    tone_end();
    const auto w0 = std::chrono::steady_clock::now();
    for (const auto &r : D.recent)
        if (r.first >= D.dl_seq) {
            if (r.second.status < MTLCommandBufferStatusCompleted) [r.second waitUntilCompleted], ++D.totals.b_dl_waited;
            break;
        }
    if (g_trace_waits) {
        const auto w1 = std::chrono::steady_clock::now();
        WaitStat &w = g_wait_stats["download (copy made at the download, read at vblank)"];
        ++w.n;
        w.ns += std::chrono::duration_cast<std::chrono::nanoseconds>(w1 - w0).count();
        w.own_ns += std::chrono::duration_cast<std::chrono::nanoseconds>(w1 - w0).count();
        add_wait(std::chrono::duration<double, std::milli>(w1 - w0).count());
        ++g_wait_frame_n;
    }
    D.dl_save.resize(D.dl_pieces.size() * 8192);
    std::uint8_t *mem = memory();
    for (std::size_t i = 0; i < D.dl_pieces.size(); ++i) std::memcpy(D.dl_save.data() + i * 8192, mem + static_cast<std::size_t>(D.dl_pieces[i].page) * 8192, 8192);
    const std::uint8_t *base = static_cast<const std::uint8_t *>(D.dl_buf.contents);
    const double sx = D.options.scale_x, sy = D.options.scale_y;
    Target as;  // memory_value reads the format only
    for (const Draws::DlPiece &c : D.dl_pieces) {
        as.depth = c.depth, as.psm = c.psm;
        const std::uint32_t *px = reinterpret_cast<const std::uint32_t *>(base + c.at);
        for (std::uint32_t y = c.y0; y <= c.y1; ++y) {
            const std::uint32_t *row = px + static_cast<std::size_t>(back_at(y, sy, c.th) - c.Y0) * c.W;
            for (std::uint32_t x = c.x0; x <= c.x1; ++x) write_pixel(c.ct24 ? PSMCT32 : c.psm, c.bp, c.bw, x, y, memory_value(as, row[back_at(x, sx, c.tw) - c.X0]));
        }
    }
}

void download_resolve_end() {
    if (!g || g->dl_pieces.empty()) return;
    Draws &D = *g;
    std::uint8_t *mem = memory();
    // Every saved page was taken before any piece was written: each is GS memory's own.
    for (std::size_t i = D.dl_pieces.size(); i-- > 0;) std::memcpy(mem + static_cast<std::size_t>(D.dl_pieces[i].page) * 8192, D.dl_save.data() + i * 8192, 8192);
    D.dl_pieces.clear();
}

void save_memory() {
    if (!g) return;
    tone_end();
    ++g->epoch;
    PageSet all;
    for (std::uint32_t p = 0; p < kPages; ++p) all.set(p);
    write_back(all, Back::State);
}

void compare_memory() {
    if (!g) return;
    PageSet all;
    for (std::uint32_t p = 0; p < kPages; ++p) all.set(p);
    write_back(all, Back::Compare);
}

std::uint64_t readbacks() { return g_readbacks.load(std::memory_order_relaxed); }

// One line per key seen: the packed key, the draws that used it, how long its specialised pipeline took to be ready and the decoded state.
void write_keys(const char *path) {
    std::FILE *f = std::fopen(path, "w");
    if (!f) {
        std::fprintf(stderr, "[hw] cannot write %s\n", path);
        return;
    }
    std::fputs("# key\tdraws\tbuild_ms\tarchive\tstate\n", f);
    std::vector<std::pair<std::uint64_t, const Draws::Seen *>> order;
    for (const auto &kv : g->seen) order.push_back({kv.first, &kv.second});
    std::sort(order.begin(), order.end(), [](const auto &a, const auto &b) { return a.second->draws > b.second->draws; });
    for (const auto &[key, seen] : order) {
        const PipeKey &k = seen->key;
        const auto it = g->specs.find(key);
        const double ms = it != g->specs.end() ? it->second.ms : 0.0;
        const bool hit = it != g->specs.end() && it->second.archive_hit;
        const char *kind = k.fixed ? "dual-source blend" : k.fetch ? "fetch" : "plain";
        std::fprintf(f, "%016llx\t%llu\t%.1f\t%s\t%s prim %u fpsm %u iip %d fge %d abe %d pabe %d colclamp %d ate %d atst %u fail_draw %d date %d datm %d fba %d abcd %02X z32 %d ztst %u zwrite %d rgb_only %d "
                     "depth %d color_write %d wmask %X tme %d tcc %d bilinear %d fst %d tfx %u wms %u wmt %u blend op %u sf %u df %u\n",
                     static_cast<unsigned long long>(key), static_cast<unsigned long long>(seen->draws), ms, hit ? "hit" : "compiled", kind, k.prim, k.fpsm, k.iip, k.fge, k.abe, k.pabe, k.colclamp,
                     k.ate, k.atst, k.fail_draw, k.date, k.datm, k.fba, k.abcd, k.z32, k.ztst, k.zwrite, k.rgb_only, k.depth, k.color_write, k.wmask, k.tme, k.tcc, k.bilinear, k.fst, k.tfx, k.wms, k.wmt,
                     k.bop, k.bsf, k.bdf);
    }
    std::fclose(f);
}

// ---- Per-encoder timestamps report (#94) ----
// Per frame with 50+ draws: the encoders are sorted by the end of their last stage, and each is charged the time from the previous encoder's end (or the frame's first start) to its own
// end, so the charges add up to the frame's GPU time exactly. Apple GPUs overlap the vertex work of later passes with the fragment work of earlier ones, so a span from the start of
// the vertex stage to the end of the fragment stage includes waiting; the fragment span (start to end of the fragment stage) is the nearest to the pass's own cost, and is printed apart.
void et_report() {
    Draws &D = *g;
    if (!D.et.on) return;
    MTLTimestamp cpu1 = 0, gpu1 = 0;
    [D.device sampleTimestamps:&cpu1 gpuTimestamp:&gpu1];
    // The CPU timestamp of sampleTimestamps is already in nanoseconds on this GPU (not mach ticks): checked against GPUEndTime - GPUStartTime below.
    const double ns_per_tick = gpu1 > D.et.gpu0 ? static_cast<double>(cpu1 - D.et.cpu0) / static_cast<double>(gpu1 - D.et.gpu0) : 0.0;
    if (ns_per_tick <= 0) {
        std::fprintf(stderr, "[hw] encoder timestamps (#94): the GPU clock did not advance, no report\n");
        return;
    }
    const double ms_per_tick = ns_per_tick * 1e-6;
    struct Agg { Draws::ETime::Kind kind = Draws::ETime::Draw; double n = 0, charge = 0, frag = 0, vert = 0; };
    std::map<std::string, Agg> by_key;
    Agg by_kind[4];
    double frames = 0, window = 0;
    std::lock_guard<std::mutex> lock(D.rec_mutex);
    for (const Draws::FrameRec &f : D.frame_recs) {
        if (f.draws < 50) continue;
        const auto it = D.et.frames.find(f.no);
        if (it == D.et.frames.end() || it->second.empty()) continue;
        std::vector<const Draws::ETime::Rec *> recs;
        std::uint64_t first = ~0ull;
        for (const Draws::ETime::Rec &r : it->second) recs.push_back(&r), first = std::min(first, r.t[0]);
        std::sort(recs.begin(), recs.end(), [](const auto *a, const auto *b) { return a->t[3] < b->t[3]; });
        std::uint64_t prev = first;
        for (const Draws::ETime::Rec *r : recs) {
            const double charge = r->t[3] > prev ? static_cast<double>(r->t[3] - prev) * ms_per_tick : 0.0;
            const double frag = static_cast<double>(r->t[3] - r->t[2]) * ms_per_tick, vert = static_cast<double>(r->t[1] - r->t[0]) * ms_per_tick;
            for (Agg *a : {&by_key[r->key], &by_kind[r->kind]}) a->n += 1, a->charge += charge, a->frag += frag, a->vert += vert;
            by_key[r->key].kind = r->kind;
            prev = std::max(prev, r->t[3]);
        }
        window += static_cast<double>(prev - first) * ms_per_tick;
        frames += 1;
    }
    if (frames == 0) {
        std::fprintf(stderr, "[hw] encoder timestamps (#94): no frame with 50+ draws was sampled\n");
        return;
    }
    double cb_ms = 0, cb_span = 0, cb_n = 0;
    for (const Draws::ETime::Cb &c : D.et.cbs) cb_ms += c.cb_ms, cb_span += static_cast<double>(c.t1 - c.t0) * ms_per_tick, cb_n += 1;
    std::fprintf(stderr, "[hw] encoder timestamps (#94): %.0f frames, first start to last end %.2f ms per frame; per command buffer GPUEndTime - GPUStartTime %.2f ms against first start to last end %.2f ms (%.0f command buffers); "
                         "%llu encoders beyond the sample buffer; GPU clock %.3f ns per tick\n",
                 frames, window / frames, cb_n ? cb_ms / cb_n : 0.0, cb_n ? cb_span / cb_n : 0.0, cb_n, static_cast<unsigned long long>(D.et.unsampled), ns_per_tick);
    const char *kind_names[4] = {"draw passes", "other render passes", "compute", "blit encoders"};
    for (int k = 0; k < 4; ++k)
        std::fprintf(stderr, "[hw]   %-22s %6.1f per frame, charged %6.2f ms, fragment spans %6.2f ms, vertex spans %6.2f ms\n", kind_names[k], by_kind[k].n / frames, by_kind[k].charge / frames, by_kind[k].frag / frames, by_kind[k].vert / frames);
    std::vector<std::pair<std::string, Agg>> rows(by_key.begin(), by_key.end());
    std::sort(rows.begin(), rows.end(), [](const auto &a, const auto &b) { return a.second.charge > b.second.charge; });
    for (std::size_t i = 0; i < rows.size() && i < 24; ++i)
        std::fprintf(stderr, "[hw]   %-62s %6.1f per frame, charged %6.2f ms, fragment %6.2f ms, vertex %6.2f ms\n", rows[i].first.c_str(), rows[i].second.n / frames, rows[i].second.charge / frames, rows[i].second.frag / frames, rows[i].second.vert / frames);
}

void wait_totals(double &all_ms, double &semaphore_ms) {
    all_ms = static_cast<double>(g_wait_total_us.load(std::memory_order_relaxed)) / 1000.0;
    semaphore_ms = static_cast<double>(g_sema_total_us.load(std::memory_order_relaxed)) / 1000.0;
}

void waits_report() {
    if (!g) return;
    if (g_trace_waits)
        std::fprintf(stderr, "[waits] primitives drawn %llu, %llu of them the next of a run with one setup (#103: not planned again)\n", static_cast<unsigned long long>(g->totals.drawn),
                     static_cast<unsigned long long>(g->totals.fast));
    if (g_trace_waits)
        std::fprintf(stderr, "[waits] write-backs (#105): %llu waited for all recorded work, %llu read on their own queue (%llu of them waited for the buffer that wrote the target: %.0f ms; the reads themselves %.0f ms), %llu read eager copies (%llu waited for the copy); %llu copies, %.1f MB per frame; %llu download refreshes put off to vblank (%llu waited there)\n",
                     static_cast<unsigned long long>(g->totals.b_drained), static_cast<unsigned long long>(g->totals.b_own_queue), static_cast<unsigned long long>(g->totals.b_waited_writer), g->totals.b_writer_ns / 1e6, g->totals.b_own_ns / 1e6,
                     static_cast<unsigned long long>(g->totals.b_from_copy), static_cast<unsigned long long>(g->totals.b_copy_waited), static_cast<unsigned long long>(g->totals.b_copies),
                     g->totals.b_copy_bytes / 1048576.0 / std::max<double>(1.0, static_cast<double>(g_wait_per_frame.size())),
                     static_cast<unsigned long long>(g->totals.b_dl_deferred), static_cast<unsigned long long>(g->totals.b_dl_waited));
    if (g_trace_waits) {
        const double frames = std::max<double>(1.0, static_cast<double>(g_wait_per_frame.size()));
        std::fprintf(stderr, "[waits] drawing thread waits on the GPU, per reason (%zu frames): count/frame, wall ms/frame (all of wait(): commit what is recorded, then the buffer), ms/frame after the commit, GPU ms/frame of the waited buffer itself\n", g_wait_per_frame.size());
        std::vector<std::pair<std::string, WaitStat>> rows(g_wait_stats.begin(), g_wait_stats.end());
        std::sort(rows.begin(), rows.end(), [](const auto &a, const auto &b) { return a.second.ns > b.second.ns; });
        double tn = 0, tms = 0;
        for (const auto &r : rows) {
            std::fprintf(stderr, "[waits]   %-56s %7.2f  %7.3f ms  %7.3f ms  %6.3f ms   write_back in all %6.3f ms\n", r.first.c_str(), r.second.n / frames, r.second.ns / 1e6 / frames, r.second.own_ns / 1e6 / frames, r.second.gpu_ms / frames, r.second.wb_ns / 1e6 / frames);
            tn += r.second.n, tms += r.second.ns / 1e6;
        }
        std::fprintf(stderr, "[waits]   total %.2f waits and %.3f ms per frame\n", tn / frames, tms / frames);
        {
            // The GPU's busy time: the union of the command buffers' intervals (the frames' and the uploads'), plus the waited buffers' own time.
            submit(true);
            std::vector<std::pair<double, double>> all;
            {
                std::lock_guard<std::mutex> lock(g->rec_mutex);
                for (const auto &kv : g->gpu_iv) all.insert(all.end(), kv.second.begin(), kv.second.end());
            }
            std::sort(all.begin(), all.end());
            double busy = 0, end = -1, first = all.empty() ? 0 : all.front().first, last = 0;
            for (const auto &iv : all) {
                busy += iv.second - std::max(iv.first, end) > 0 ? iv.second - std::max(iv.first, end) : 0;
                end = std::max(end, iv.second);
                last = std::max(last, iv.second);
            }
            std::fprintf(stderr, "[waits]   GPU busy %.2f ms per frame in %.1f command buffers per frame (%.0f ms between the first start and the last end), plus %.2f ms per frame in the waited buffers\n", busy / frames, all.size() / frames,
                         last - first, g->totals.gpu_ms / frames);
        }
        std::vector<double> ms;
        for (const auto &f : g_wait_per_frame) ms.push_back(f.first);
        std::sort(ms.begin(), ms.end());
        if (!ms.empty()) std::fprintf(stderr, "[waits]   wait ms per frame: p50 %.2f p90 %.2f max %.2f\n", ms[ms.size() / 2], ms[ms.size() * 9 / 10], ms.back());
    }
    // PS2_HW_ETIME=1 in a game run (#108): the per-encoder table of the frames drawn, as gs-replay prints it (`gs-replay --hw-game` matches the game's GPU time since #117).
    if (g->et.on) {
        settle("exit");
        submit(true);
        et_report();
        const double n = std::max<double>(1.0, static_cast<double>(g->frame_recs.size()));
        {
            std::vector<std::pair<std::uint32_t, PxStat>> rows(g_px.begin(), g_px.end());
            std::sort(rows.begin(), rows.end(), [](const auto &a, const auto &b) { return a.second.px > b.second.px; });
            const double sc = g->options.scale_x * g->options.scale_y;
            std::fprintf(stderr, "[hw] primitive rectangles by frame buffer, per frame (GS pixels, bounding boxes; x%.2f at the scale): draws, Mpx, share that blends / textures / tests alpha / tests Z / tests DATE\n", sc);
            for (std::size_t i = 0; i < rows.size() && i < 6; ++i) {
                const PxStat &s = rows[i].second;
                const double px = std::max<double>(1.0, static_cast<double>(s.px));
                std::fprintf(stderr, "[hw]   fbp %03X  %7.0f draws  %7.2f Mpx   %3.0f%% %3.0f%% %3.0f%% %3.0f%% %3.0f%%\n", rows[i].first / 32, s.draws / n, s.px / n / 1e6, 100.0 * s.abe / px, 100.0 * s.tme / px,
                             100.0 * s.ate / px, 100.0 * s.zte / px, 100.0 * s.date / px);
            }
        }
        std::fprintf(stderr, "[hw] draw passes ended by, per frame (%.0f frames): another colour target %.1f, depth attachment change %.1f, blit %.1f, another pass %.1f, submit (early commit, vblank, wait) %.1f\n", n,
                     g->brk[0] / n, g->brk[1] / n, g->brk[2] / n, g->brk[3] / n, g->brk[4] / n);
    }
    if (g_batch_census) {
        if (!g->et.on) settle("exit"), submit(true);
        const double n = std::max<double>(1.0, static_cast<double>(g->frame_recs.size()));
        std::vector<std::pair<std::string, std::uint64_t>> rows(g->flushes.begin(), g->flushes.end());
        std::sort(rows.begin(), rows.end(), [](const auto &a, const auto &b) { return a.second > b.second; });
        double calls = 0, draws = 0, cbs = 0;
        for (const Draws::FrameRec &f : g->frame_recs) calls += f.calls, draws += f.draws, cbs += f.cbs;
        std::fprintf(stderr, "[hw] PS2_HW_BATCHES: draws %.1f, draw calls %.1f, command buffers %.1f per frame (%.0f frames); batches ended by, per frame:\n", draws / n, calls / n, cbs / n, n);
        std::size_t sets = 0;
        for (const auto &r : rows) {
            if (r.first.rfind("state set: ", 0) == 0 && ++sets > 25) continue;
            std::fprintf(stderr, "[hw]   %8.1f  %s\n", r.second / n, r.first.c_str());
        }
    }
}

int finish() {
    if (!g) return 1;
    tone_end();
    Totals &T = g->totals;
    if (g->tsv) std::fclose(g->tsv);
    // The pipelines still building: the replay is over, so this is no frame's wait.
    if (g->building) dispatch_group_wait(g->building, DISPATCH_TIME_FOREVER);
    {
        std::uint64_t ready = 0, failed = 0, hits = 0;
        double total_ms = 0.0, max_ms = 0.0;
        for (const auto &kv : g->specs) {
            ready += kv.second.state == 1, failed += kv.second.state == 2, hits += kv.second.archive_hit;
            total_ms += kv.second.ms, max_ms = std::max(max_ms, kv.second.ms);
        }
        const char *mode = g->options.pipelines == Options::Pipelines::Uber ? "uber" : g->options.pipelines == Options::Pipelines::Sync ? "sync" : g->options.pipelines == Options::Pipelines::Compare ? "compare" : "async";
        std::fprintf(stderr, "[hw] pipelines (%s): ubershaders ready before the first draw in %.0f ms; %llu keys seen, %llu specialised pipelines built (%llu from the archive, %llu failed), %.0f ms of compile in all, "
                             "longest %.0f ms\n",
                     mode, T.uber_build_ms, static_cast<unsigned long long>(g->seen.size()), static_cast<unsigned long long>(ready), static_cast<unsigned long long>(hits), static_cast<unsigned long long>(failed),
                     total_ms, max_ms);
        std::fprintf(stderr, "[hw] draws by pipeline: %llu specialised, %llu ubershader (the key's pipeline was not ready); %llu draws waited for a compile on the drawing thread (%.0f ms)\n",
                     static_cast<unsigned long long>(T.draws_spec), static_cast<unsigned long long>(T.draws_uber), static_cast<unsigned long long>(T.stalls), T.stall_ms);
        if (T.ab_draws) {
            std::fprintf(stderr,
                         "[hw] ubershader against the specialised pipeline, same input, %llu draws, %llu pixels: pipeline blends in the colour output: %llu pixels differ (%llu draws, worst %d per channel); "
                         "pipeline blends in fixed function: %llu pixels differ (%llu draws, worst %d); Z values that differ: %llu (%llu draws)\n",
                         static_cast<unsigned long long>(T.ab_draws), static_cast<unsigned long long>(T.ab_pixels), static_cast<unsigned long long>(T.ab_diff[0]), static_cast<unsigned long long>(T.ab_draws_diff[0]),
                         T.ab_worst[0], static_cast<unsigned long long>(T.ab_diff[1]), static_cast<unsigned long long>(T.ab_draws_diff[1]), T.ab_worst[1], static_cast<unsigned long long>(T.ab_z_diff),
                         static_cast<unsigned long long>(T.ab_draws_z_diff));
        }
        save_archive();
        if (!g->options.keys_out.empty()) write_keys(g->options.keys_out.c_str());
    }
    std::fprintf(stderr, "[hw] %llu primitives: %llu drawn with Metal (%llu points, %llu lines, %llu triangles, %llu sprites), %llu textured, %llu unsupported\n",
                 static_cast<unsigned long long>(T.draws), static_cast<unsigned long long>(T.drawn), static_cast<unsigned long long>(T.by_prim[0]),
                 static_cast<unsigned long long>(T.by_prim[1]), static_cast<unsigned long long>(T.by_prim[2]), static_cast<unsigned long long>(T.by_prim[3]),
                 static_cast<unsigned long long>(T.textured), static_cast<unsigned long long>(T.unsupported));
    {
        const auto u = [](std::uint64_t v) { return static_cast<unsigned long long>(v); };
        std::fprintf(stderr, "[hw] textures from drawn pages (#81): %llu draws read one target in place (its layout), %llu through GS addresses from one target, %llu from two; %llu of them read the target they draw into "
                             "(a copy of the region first, %.1f Mpixels copied) and %llu their own pixels (framebuffer fetch, #129), %llu limited to their UV box (#98) (%llu after a second owner's pages of the same layout were converted into the first, #153); %llu decoded from GS memory after a write-back of their targets' pages (pages no target covers, #256); left to the CPU renderer: %llu mipmapped, %llu over more than two targets\n",
                     u(T.x_direct), u(T.x_view), u(T.x_view2), u(T.x_copy), T.x_copy_px / 1e6, u(T.x_self), u(T.x_uv_box), u(T.x_uv_merged), u(T.x_cover_back), u(T.x_left_mip), u(T.x_left_many));
        // Printed by name, in name order.
        const auto named = [&](const std::unordered_map<std::uint32_t, std::uint64_t> &m, bool conv) {
            std::map<std::string, std::uint64_t> out;
            for (const auto &[k, n] : m) {
                char b[96];
                const std::uint32_t a = k & 0xFFu, o = (k >> 8) & 0xFFu;
                const bool ad = (k >> 16) & 1u, od = (k >> 17) & 1u, f = (k >> 18) & 1u;
                if (conv) std::snprintf(b, sizeof b, "%s %02X from %s %02X%s", ad ? "Z" : "colour", a, od ? "Z" : "colour", o, f ? " (same layout)" : "");
                else std::snprintf(b, sizeof b, "PSM %02X from %s %02X%s, %s", a, ad ? "Z" : "colour", o, od ? " and another target" : "", f ? "in place" : "through GS addresses");
                out[b] += n;
            }
            for (const auto &[k, n] : out) std::fprintf(stderr, "[hw]   %s: %llu\n", k.c_str(), u(n));
        };
        named(T.x_kinds, false);
        std::fprintf(stderr, "[hw] pages a draw needs that another target owns (#81): %llu converted on the GPU in %llu passes, %llu of them from a target with the same layout (read at the scale); "
                             "%llu converted from a Z24 target with GS memory's byte above its 24 bits (#101); %llu textures and %llu CLUT entries over a Z24 target's pages\n",
                     u(T.x_conv_pages), u(T.x_conv_passes), u(T.x_conv_same), u(T.x_z24_pages), u(T.x_z24_tex), u(T.x_z24_clut));
        named(T.x_conv_kinds, true);
        std::fprintf(stderr, "[hw] CLUTs (#82): %llu loads, %llu with entries in a target (read there by the shader); %llu snapshots (entries copied out before their target was drawn over, or gathered "
                             "from several places); %llu draws with GS memory's indices and a palette from a target; %llu value entries read by checked draws DIFFER from the CPU renderer's CLUT\n",
                     u(T.x_cluts), u(T.x_clut_from), u(T.x_snaps), u(T.x_indexed), u(T.x_clut_bad));
        if (g->options.scale_x == 1.0 && g->options.scale_y == 1.0)
            std::fprintf(stderr, "[hw] checked runs reload the drawn pages a draw reads from GS memory first, so each is compared from the reference's input: %llu pages for textures, %llu for CLUT loads\n",
                         u(T.x_seeded), u(T.x_clut_seeded));
        const auto line = [&](const char *what, const Totals::Reads &R) {
            if (R.draws)
                std::fprintf(stderr, "[hw]   %s: %llu checked draws, %llu pixels, %llu changed by the CPU renderer, %llu beyond the tolerance, %llu DEFECTS, %llu Z DEFECTS; worst %d\n", what, u(R.draws),
                             u(R.pixels), u(R.changed), u(R.beyond), u(R.defects), u(R.z_defects), R.worst);
        };
        std::fprintf(stderr, "[hw]   listed cause there: %llu pixels of draws whose texture is pages they write (the CPU renderer reads its own earlier pixels, the GPU the pages before the draw)\n",
                     u(T.x_loop_px));
        line("textures from targets", T.r_tex);
        line("textures from the target drawn into", T.r_self);
        line("CLUT from a target", T.r_clut);
    }
    if (T.f_tex) {
        std::fprintf(stderr, "[hw] textured draws drawn: %llu (bilinear %llu, UV %llu, TCC %llu); TFX modulate/decal/highlight/highlight2 %llu/%llu/%llu/%llu; CLAMP S repeat/clamp/region clamp/region repeat %llu/%llu/%llu/%llu, T %llu/%llu/%llu/%llu\n",
                     static_cast<unsigned long long>(T.f_tex), static_cast<unsigned long long>(T.f_bilinear), static_cast<unsigned long long>(T.f_fst), static_cast<unsigned long long>(T.f_tcc),
                     static_cast<unsigned long long>(T.f_tfx[0]), static_cast<unsigned long long>(T.f_tfx[1]), static_cast<unsigned long long>(T.f_tfx[2]), static_cast<unsigned long long>(T.f_tfx[3]),
                     static_cast<unsigned long long>(T.f_wms[0]), static_cast<unsigned long long>(T.f_wms[1]), static_cast<unsigned long long>(T.f_wms[2]), static_cast<unsigned long long>(T.f_wms[3]),
                     static_cast<unsigned long long>(T.f_wmt[0]), static_cast<unsigned long long>(T.f_wmt[1]), static_cast<unsigned long long>(T.f_wmt[2]), static_cast<unsigned long long>(T.f_wmt[3]));
        std::string formats;
        for (const auto &kv : T.by_tpsm) formats += (formats.empty() ? "" : ", ") + std::string("PSM ") + [&] { char b[16]; std::snprintf(b, sizeof b, "%02X", kv.first); return std::string(b); }() + " " + std::to_string(kv.second);
        std::fprintf(stderr, "[hw] texture formats: %s\n", formats.c_str());
        std::fprintf(stderr, "[hw] texture cache: %llu hits, %llu decoded (%.0f ms on the CPU, peak %.0f MB)\n", static_cast<unsigned long long>(T.tex_hits), static_cast<unsigned long long>(T.tex_misses),
                     T.tex_decode_us / 1000.0, T.tex_bytes_max / 1048576.0);
    }
    if (!T.tex_frames.empty()) {
        std::fprintf(stderr, "[hw] texture time on the drawing thread per frame (#74), cumulative counters differenced: key (CLUT and page versions, #80; a hash of the pages on every draw before it) / decode loops / upload+wait, ms; hits, decodes, Mpixels decoded\n");
        Totals::TexFrame prev{};
        for (const auto &f : T.tex_frames) {
            std::fprintf(stderr, "[hw]   frame %llu: key %.2f  loops %.2f  upload %.2f  hits %llu  decodes %llu  %.2f Mpx\n", static_cast<unsigned long long>(f.frame), (f.key_ns - prev.key_ns) / 1e6,
                         (f.loop_ns - prev.loop_ns) / 1e6, (f.up_ns - prev.up_ns) / 1e6, static_cast<unsigned long long>(f.hits - prev.hits), static_cast<unsigned long long>(f.misses - prev.misses), (f.px - prev.px) / 1e6);
            prev = f;
        }
    }
    {
        // The target table (#80).
        const auto u = [](std::uint64_t v) { return static_cast<unsigned long long>(v); };
        std::fprintf(stderr, "[hw] target table (#80): %llu targets made, %llu grown, %llu dropped, at most %llu at once; GPU draws wrote %llu pages and took %llu valid pages from other targets\n",
                     u(T.t_made), u(T.t_grown), u(T.t_dropped), u(T.t_max), u(T.t_draw_pages), u(T.t_taken));
        std::fprintf(stderr, "[hw] GS memory writes: %llu host uploads (%llu pages, %llu over a target), %llu local copies (%llu pages, %llu over a target), %llu draws left to the CPU renderer (%llu pages, %llu over a target); "
                             "%llu valid target pages invalidated; %llu pages loaded from GS memory into targets in %llu passes (%llu whose newest contents were in another target: a GPU conversion in a real run, #81)\n",
                     u(T.t_uploads), u(T.t_upload_pages), u(T.t_uploads_over), u(T.t_copies), u(T.t_copy_pages), u(T.t_copies_over), u(T.t_cpu_draws), u(T.t_cpu_pages), u(T.t_cpu_over),
                     u(T.t_invalidated), u(T.t_loaded), u(T.t_loads), u(T.t_loaded_other));
        std::fprintf(stderr, "[hw] reads of pages a target owns: %llu of %llu local copies (#83), %llu of %llu downloads (#84), %llu textured draws (#81); texture contents versioned again %llu times by a content hash (%llu pages hashed), %llu by a draw's serial\n",
                     u(T.t_copies_from), u(T.t_copies), u(T.t_downloads_from), u(T.t_downloads), u(T.t_tex_from), u(T.v_hashes), u(T.v_hash_pages), u(T.v_serials));
        std::fprintf(stderr, "[hw] written back from the targets into GS memory (#84, #88): %llu downloads (%llu pages), %llu state saves (%llu pages), %llu reads for the CPU (#97: Z24 pages, local copies, transfers over drawn pages, draws left to the CPU renderer; %llu pages), %.1f ms in all with "
                             "%llu comparisons (%llu pages)\n",
                     u(T.b_downloads), u(T.b_download_pages), u(T.b_states), u(T.b_state_pages), u(T.b_reads), u(T.b_read_pages), T.b_ns / 1e6, u(T.b_compares), u(T.b_compare_pages));
        if (T.b_compares)
            std::fprintf(stderr, "[hw] written-back pages against the CPU renderer's memory: colour %llu pixels, %llu exact, %llu within the tolerance, %llu beyond (worst %d per channel); "
                                 "Z %llu values, %llu exact, %llu within the tolerance, %llu beyond\n",
                         u(T.b_px), u(T.b_exact), u(T.b_near), u(T.b_far), T.b_worst, u(T.b_z_px), u(T.b_z_exact), u(T.b_z_near), u(T.b_z_far));
        Totals::TableFrame prev{};
        for (const auto &f : T.table_frames) {
            std::fprintf(stderr, "[hw]   frame %llu: %llu targets, %llu pages drawn, %llu uploads (%llu over a target), %llu target pages invalidated, %llu loaded, %llu written by CPU draws, %llu hashes, %llu serial versions, %llu draws reading target pages\n",
                         u(f.frame), u(f.targets), u(f.draw_pages - prev.draw_pages), u(f.uploads - prev.uploads), u(f.uploads_over - prev.uploads_over), u(f.invalidated - prev.invalidated),
                         u(f.loaded - prev.loaded), u(f.cpu_pages - prev.cpu_pages), u(f.hashes - prev.hashes), u(f.serials - prev.serials), u(f.tex_from - prev.tex_from));
            prev = f;
        }
        std::vector<const Target *> live;
        each_target([&](Target &t) { live.push_back(&t); });
        std::sort(live.begin(), live.end(), [](const Target *a, const Target *b) { return a->id < b->id; });
        std::fprintf(stderr, "[hw] targets at the end: id, kind, base page, width, format, GS pixels, pages covered / valid / owned, last frame drawn\n");
        for (const Target *t : live) {
            std::uint32_t owned = 0;
            for (std::uint32_t p = 0; p < kPages; ++p) owned += g->owner[p] == t;
            std::fprintf(stderr, "[hw]   %u %s %03X %u %02X %ux%u %u/%u/%u %llu\n", t->id, t->depth ? "Z" : "colour", t->bp / 32, t->bw, t->psm, t->w1, t->h1, t->pages.count(), t->valid.count(), owned,
                         u(t->used));
        }
        if (g->options.check_targets) {
            checkpoint();
            std::fprintf(stderr, "[hw] target table against the reference (--hw-check-targets): %llu checks, %llu pages changed in GS memory, %llu MISSED by the table, %llu marked but unchanged, %llu with the WRONG OWNER; "
                                 "%llu target pixels compared with GS memory before 1x draws, %llu DIFFER (%llu draws); %llu texture cache hits decoded again, %llu STALE\n",
                         u(T.k_points), u(T.k_changed), u(T.k_missed), u(T.k_over), u(T.k_owner), u(T.k_px), u(T.k_px_bad), u(T.k_draws_bad), u(T.k_hits), u(T.k_stale));
            for (const std::string &line : g->table_samples) std::fprintf(stderr, "[hw]   %s\n", line.c_str());
        }
    }
    if (T.mip_draws || T.mip_left)
        std::fprintf(stderr, "[hw] mipmapped draws (#73): %llu drawn, %llu left to the CPU renderer (levels that are not an MTLTexture's); of %llu pixels in their rectangles the CPU renderer changed %llu, "
                             "%llu differ by more than the tolerance, all but %llu of them at the alpha test's threshold (listed cause); worst %d; %llu Z values differ by more than 1 away from it\n",
                     static_cast<unsigned long long>(T.mip_draws), static_cast<unsigned long long>(T.mip_left), static_cast<unsigned long long>(T.mip_pixels), static_cast<unsigned long long>(T.mip_changed),
                     static_cast<unsigned long long>(T.mip_over + T.mip_aref), static_cast<unsigned long long>(T.mip_over), T.mip_worst, static_cast<unsigned long long>(T.mip_z_over));
    {
        settle("finish");
        submit(true);
        for (const Draws::FrameRec &f : g->frame_recs) {
            // The union of the frame's command buffers' busy intervals (the upload command buffer may overlap the frame's, #95).
            auto it = g->gpu_iv.find(f.no);
            if (it == g->gpu_iv.end()) continue;
            std::sort(it->second.begin(), it->second.end());
            double total = 0, end = -1;
            for (const auto &iv : it->second) {
                const double a = std::max(iv.first, end);
                if (iv.second > a) total += iv.second - a;
                end = std::max(end, iv.second);
            }
            g->frame_recs[&f - g->frame_recs.data()].gpu_ms = total;
        }
        std::vector<double> ms;
        double passes = 0, other = 0, blits = 0, draws = 0, cbs = 0, calls = 0, dld = 0, dst = 0, old = 0, ost = 0;
        for (const Draws::FrameRec &f : g->frame_recs) {
            if (f.draws < 50) continue;  // frames that drew almost nothing are not the scene
            ms.push_back(f.gpu_ms), passes += f.draw_passes, other += f.other_passes, blits += f.blits, draws += f.draws, cbs += f.cbs, calls += f.calls, dld += f.draw_ld, dst += f.draw_st, old += f.other_ld, ost += f.other_st;
        }
        et_report();
        std::fprintf(stderr, "[hw] Z32 page rectangles (#92): %llu written inside a draw pass with the strips, %llu by a compute dispatch\n", static_cast<unsigned long long>(g->totals.z_inpass), static_cast<unsigned long long>(g->totals.z_compute));
        if (!ms.empty()) {
            std::sort(ms.begin(), ms.end());
            double sum = 0;
            for (double v : ms) sum += v;
            const double n = static_cast<double>(ms.size());
            std::fprintf(stderr, "[hw] frame recording (#86, #91): %zu frames with 50+ draws, per frame %.0f draws in %.0f draw calls, %.0f draw passes + %.0f other passes + %.0f blit encoders, %.2f command buffers; "
                                 "draw passes ended by: target switch %.0f, depth change %.0f, blit %.0f, other pass %.0f per frame; GPU time per frame mean %.2f ms, median %.2f, p95 %.2f, max %.2f (scale %.2gx%.2g)%s\n",
                         ms.size(), draws / n, calls / n, passes / n, other / n, blits / n, cbs / n, g->brk[0] / n, g->brk[1] / n, g->brk[2] / n, g->brk[3] / n, sum / n, ms[ms.size() / 2], ms[static_cast<std::size_t>((ms.size() - 1) * 0.95)], ms.back(), g->options.scale_x,
                         g->options.scale_y, g->failed || g->async_failed ? ", WITH ERRORS" : "");
            std::fprintf(stderr, "[hw] attachment traffic per frame (#92): draw passes load %.0f MB / store %.0f MB, other passes load %.0f MB / store %.0f MB; %.0f MB in all\n", dld / n / 1e6, dst / n / 1e6, old / n / 1e6, ost / n / 1e6,
                         (dld + dst + old + ost) / n / 1e6);
            std::vector<std::pair<std::string, std::pair<std::uint64_t, std::uint64_t>>> rows(g->traffic.begin(), g->traffic.end());
            std::sort(rows.begin(), rows.end(), [](const auto &a, const auto &b) { return a.second.second > b.second.second; });
            double tot_frames = static_cast<double>(g->frame_recs.size());
            for (std::size_t i = 0; i < rows.size() && i < 8; ++i)
                std::fprintf(stderr, "[hw]   %-60s %7.1f passes, %8.1f MB per frame\n", rows[i].first.c_str(), rows[i].second.first / tot_frames, rows[i].second.second / tot_frames / 1e6);
        }
        {
            const Draws::Atlas &A = g->atlas;
            const double nf = std::max<double>(1.0, static_cast<double>(g->frame_recs.size()));
            std::string why;
            for (const auto &kv : A.why) why += " " + kv.first + " " + std::to_string(kv.second) + ",";
            std::fprintf(stderr, "[hw] colour-tile loop schedule (#90, step 3)%s: %llu scratch slots in %llu epochs (%llu laps of the atlas), %llu strips and %llu conversions deferred, %llu scratch draws left "
                                 "out of the atlas, %llu pixels read before a draw covered them; %llu settles (%.1f per frame) by:%s %llu copies of the atlas slot back into the scratch\n",
                         A.enabled && !std::getenv("PS2_HW_NO_ATLAS") ? "" : " OFF", static_cast<unsigned long long>(A.slots), static_cast<unsigned long long>(A.epochs), static_cast<unsigned long long>(A.wraps),
                         static_cast<unsigned long long>(A.strips), static_cast<unsigned long long>(A.convs), static_cast<unsigned long long>(A.ineligible), static_cast<unsigned long long>(A.uncovered),
                         static_cast<unsigned long long>(A.settles), static_cast<double>(A.settles) / nf, why.c_str(), static_cast<unsigned long long>(A.copy_backs));
        }
        {
            const Draws::Tone &K = g->tone;
            std::string why;
            for (const auto &kv : K.why) why += " " + kv.first + " " + std::to_string(kv.second) + ",";
            std::fprintf(stderr, "[hw] colour-tile loop as one pass (#128)%s: %llu runs, %llu tiles in %llu passes (%llu events not drawn), %llu runs ended half way through a tile, %llu draws "
                                 "replayed (%llu lost); %llu first tiles rejected:%s\n",
                         K.on ? "" : " OFF", static_cast<unsigned long long>(K.runs), static_cast<unsigned long long>(K.done), static_cast<unsigned long long>(K.passes),
                         static_cast<unsigned long long>(K.events), static_cast<unsigned long long>(K.breaks), static_cast<unsigned long long>(K.replayed), static_cast<unsigned long long>(K.lost),
                         static_cast<unsigned long long>(K.rejects), why.c_str());
        }
        std::fprintf(stderr, "[hw] %llu pipelines, %.1f ms GPU in command buffers that were waited for (checks, readbacks)%s\n", static_cast<unsigned long long>(T.pipelines), T.gpu_ms,
                     g->failed || g->async_failed ? ", WITH ERRORS" : "");
    }
    std::fprintf(stderr,
                 "[hw] state in the drawn primitives: blend %llu (PABE %llu), fog %llu, alpha test %llu (write on fail %llu), DATE %llu, frame mask %llu, Z test %llu (Z32 %llu, Z written %llu), "
                 "CT16 %llu, CT24 %llu, FBA %llu, no colour clamp %llu, SCANMSK %llu, flat shading %llu\n",
                 static_cast<unsigned long long>(T.f_abe), static_cast<unsigned long long>(T.f_pabe), static_cast<unsigned long long>(T.f_fog), static_cast<unsigned long long>(T.f_ate),
                 static_cast<unsigned long long>(T.f_afail), static_cast<unsigned long long>(T.f_date), static_cast<unsigned long long>(T.f_mask), static_cast<unsigned long long>(T.f_z),
                 static_cast<unsigned long long>(T.f_z32), static_cast<unsigned long long>(T.f_zlt), static_cast<unsigned long long>(T.f_ct16), static_cast<unsigned long long>(T.f_ct24),
                 static_cast<unsigned long long>(T.f_fba), static_cast<unsigned long long>(T.f_noclamp), static_cast<unsigned long long>(T.f_scanmsk), static_cast<unsigned long long>(T.f_flat));
    std::fprintf(stderr, "[hw] blends left to framebuffer fetch, by first cause (no DATE or frame mask): C = Ad %llu, PABE %llu, wrap %llu, CT16 %llu, equation with 1 + C %llu, As or FIX above 0x80 %llu\n",
                 static_cast<unsigned long long>(T.why[0]), static_cast<unsigned long long>(T.why[1]), static_cast<unsigned long long>(T.why[2]), static_cast<unsigned long long>(T.why[3]),
                 static_cast<unsigned long long>(T.why[4]), static_cast<unsigned long long>(T.why[5]));
    for (const auto &[key, n] : T.mask_fetch)
        if (n * 20 >= T.v_fetch_mask) std::fprintf(stderr, "[hw] frame mask with fetch: PSM %02X FBMSK %08X: %llu draws\n", static_cast<unsigned>(key >> 32), static_cast<unsigned>(key & 0xFFFFFFFFu), static_cast<unsigned long long>(n));
    std::fprintf(stderr, "[hw] colour draws: %llu blend in the pipeline (dual-source), %llu with framebuffer fetch (%llu for DATE, %llu for a frame mask the colour write mask cannot do, %llu for a blend it cannot do), %llu with neither; %llu use a colour write mask for a whole-channel FBMSK or RGB_ONLY\n",
                 static_cast<unsigned long long>(T.v_fixed), static_cast<unsigned long long>(T.v_fetch), static_cast<unsigned long long>(T.v_fetch_date), static_cast<unsigned long long>(T.v_fetch_mask),
                 static_cast<unsigned long long>(T.v_fetch_blend), static_cast<unsigned long long>(T.v_plain), static_cast<unsigned long long>(T.v_wmask));
    if (T.checked) {
        std::fprintf(stderr,
                     "[hw] checked %llu draws at 1x: %llu pixels in the rectangles, %llu changed by the CPU renderer; %llu pixels differ at all, %llu beyond 2 per channel (8 on CT16): "
                     "%llu where the hardware path agrees with the exact integer model (the CPU renderer's float rounding), %llu where the Z test is decided by a unit of Z (listed cause), %llu where a point-sampled texel is decided within 1/64 texel of its boundary, or the alpha test by a value within 1 of its threshold (listed cause), %llu where an interpolated colour, alpha or fog value sits within a thousandth under an integer and the shader's rounding takes the next one (listed cause), %llu DEFECTS (%llu coverage, %llu colour) in %llu draws; worst %d\n",
                     static_cast<unsigned long long>(T.checked), static_cast<unsigned long long>(T.pixels), static_cast<unsigned long long>(T.changed), static_cast<unsigned long long>(T.any_diff),
                     static_cast<unsigned long long>(T.noise + T.zlsb + T.uv_edge + T.interp_edge + T.defect), static_cast<unsigned long long>(T.noise), static_cast<unsigned long long>(T.zlsb), static_cast<unsigned long long>(T.uv_edge), static_cast<unsigned long long>(T.interp_edge), static_cast<unsigned long long>(T.defect),
                     static_cast<unsigned long long>(T.defect_cover), static_cast<unsigned long long>(T.defect_rgb), static_cast<unsigned long long>(T.draws_bad), T.worst);
        std::fprintf(stderr, "[hw] lines (a quad per line against the CPU renderer's DDA, no model): %llu pixels beyond the tolerance, %llu Z values\n", static_cast<unsigned long long>(T.line_bad),
                     static_cast<unsigned long long>(T.line_z));
        std::fprintf(stderr, "[hw] Z: %llu draws with the Z buffer on the frame, not compared; %llu pixels compared, %llu differ from the CPU renderer, beyond the tolerance (1; 512 for Z32): %llu agree with the model, %llu within 4 units, or a thousandth of the Z span of the triangle (rasteriser Z precision on slivers, listed cause), %llu decided by a texel at its boundary or the alpha test at its threshold (listed cause), %llu DEFECTS in %llu draws; worst %u\n",
                     static_cast<unsigned long long>(T.z_aliased), static_cast<unsigned long long>(T.z_pixels), static_cast<unsigned long long>(T.z_diff1), static_cast<unsigned long long>(T.z_noise),
                     static_cast<unsigned long long>(T.z_interp), static_cast<unsigned long long>(T.z_uv), static_cast<unsigned long long>(T.z_defect), static_cast<unsigned long long>(T.draws_z_bad), T.zworst);
        for (const std::string &s : g->samples) std::fprintf(stderr, "[hw]   %s\n", s.c_str());
    } else {
        std::fprintf(stderr, "[hw] scale %gx%g: no comparison (the targets are not synced from GS memory off 1x)\n", g->options.scale_x, g->options.scale_y);
    }
    return g->failed ? 1 : (T.defect || T.z_defect || T.k_missed || T.k_owner || T.k_px_bad || T.k_stale) ? 2 : 0;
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
    memory_loaded();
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
        // Textures: every format (and the Z formats read back as colour), all four CLAMP modes, point and bilinear, all TFX, TCC, TEXA and AEM, ST/Q and UV.
        const bool tme = pick(5) < 3, fst = pick(3) == 0;
        std::uint32_t tw_log = 3 + pick(6), th_log = 3 + pick(6);
        if (tme) {
            static const std::uint32_t psms[] = {PSMCT32, PSMCT24, PSMCT16, PSMCT16S, PSMT8, PSMT4, PSMT8H, PSMT4HL, PSMT4HH, PSMZ32, PSMZ24, PSMZ16, PSMZ16S};
            static const std::uint32_t cpsms[] = {PSMCT32, PSMCT24, PSMCT16, PSMCT16S};
            const std::uint32_t tpsm = psms[pick(13)];
            // A third of the textures read pages the draws wrote (#81): the frame's (at 0) or the Z buffer's (page 256), at a page or not.
            const std::uint32_t where = pick(6);
            const std::uint64_t tbp = where == 0 ? pick(15) * 32 + (pick(3) == 0 ? pick(32) : 0) : where == 1 ? 8192 + pick(15) * 32 : 1024 + pick(4096);
            const std::uint64_t tex0 = tbp | (static_cast<std::uint64_t>(1 + pick(8)) << 14) | (static_cast<std::uint64_t>(tpsm) << 20) | (static_cast<std::uint64_t>(tw_log) << 26) |
                                       (static_cast<std::uint64_t>(th_log) << 30) | (static_cast<std::uint64_t>(pick(2)) << 34) | (static_cast<std::uint64_t>(pick(4)) << 35) |
                                       (static_cast<std::uint64_t>(cpsms[pick(4)]) << 51) | (static_cast<std::uint64_t>(pick(32)) << 56);
            gs::write(0x06, tex0);
            const std::uint32_t wms = pick(4), wmt = pick(4);
            const auto region = [&](std::uint32_t mode, std::uint32_t log2, std::uint64_t &mn, std::uint64_t &mx) {
                const std::uint32_t size = 1u << log2;
                if (mode == 2) {
                    mn = pick(size), mx = mn + pick(size - mn);
                } else {
                    mn = (size - 1) & ~static_cast<std::uint32_t>(pick(size)), mx = pick(size) & ~static_cast<std::uint32_t>(mn);
                }
            };
            std::uint64_t minu = 0, maxu = 0, minv = 0, maxv = 0;
            region(wms, tw_log, minu, maxu);
            region(wmt, th_log, minv, maxv);
            gs::write(0x08, wms | (static_cast<std::uint64_t>(wmt) << 2) | (minu << 4) | (maxu << 14) | (minv << 24) | (maxv << 34));
            gs::write(0x14, pick(2) ? 0x20ull : 0ull);
            gs::write(0x3B, pick(256) | (static_cast<std::uint64_t>(pick(2)) << 15) | (static_cast<std::uint64_t>(pick(256)) << 32));
            for (std::uint32_t &e : g_state.clut) e = static_cast<std::uint32_t>(next() >> 20);
            clut_from_state();  // written directly, not through a CLD
            if (pick(3) == 0) {
                // A CLUT load (#82) from the frame's pages, which draws may have written: CSM1 or CSM2, a 32- or 16-bit CLUT, through TEX2 (the CLUT fields of TEX0 only).
                gs::write(0x1C, pick(5) | (static_cast<std::uint64_t>(pick(16)) << 6) | (static_cast<std::uint64_t>(pick(90)) << 12));
                const std::uint64_t cbp = pick(15) * 32 + pick(32) * (pick(2) ? 1 : 0), cpsm = cpsms[pick(4)];
                gs::write(0x16, (static_cast<std::uint64_t>(tpsm) << 20) | (cbp << 37) | (cpsm << 51) |
                                    (static_cast<std::uint64_t>(pick(2)) << 55) | (static_cast<std::uint64_t>(pick(32)) << 56) | (1ull << 61));
            }
        }
        gs::write(0x00, prim | (iip ? 0x8u : 0u) | (tme ? 0x10u : 0u) | (fge ? 0x20u : 0u) | (abe ? 0x40u : 0u) | (fst ? 0x100u : 0u));
        const int need = prim == 0 ? 1 : (prim == 1 || prim == 6) ? 2 : 3;
        const int sends = (prim == 4 || prim == 5) ? 4 : need;
        const std::uint32_t zmax = zfmt == 0 ? 0xFFFFFFFFu : zfmt == 1 ? 0xFFFFFFu : 0xFFFFu;
        const std::uint64_t zbase = next() % (static_cast<std::uint64_t>(zmax) + 1);
        const std::uint32_t margin = pick(4) == 0 ? 24 : 0;
        const std::uint32_t span_x = prim == 6 || prim == 1 || pick(2) ? 40 + pick(kWidth) : 8 + pick(30), span_y = prim == 6 || prim == 1 || pick(2) ? 20 + pick(kRows - 16) : 8 + pick(20);
        const std::uint32_t ox = pick(kWidth - 20), oy = pick(kRows - 8);
        for (int i = 0; i < sends; ++i) {
            // RGBAQ: a random colour, and Q a float in [0.25, 4) (the divisor of S and T).
            const float qf = 0.25f + static_cast<float>(pick(3750)) / 1000.0f;
            std::uint32_t qbits;
            std::memcpy(&qbits, &qf, 4);
            gs::write(0x01, (next() & 0xFFFFFFFFull) | (static_cast<std::uint64_t>(qbits) << 32));
            if (tme) {
                const float sf = -0.5f + static_cast<float>(pick(3000)) / 1000.0f, tf = -0.5f + static_cast<float>(pick(3000)) / 1000.0f;
                std::uint32_t sb, tb;
                std::memcpy(&sb, &sf, 4);
                std::memcpy(&tb, &tf, 4);
                gs::write(0x02, sb | (static_cast<std::uint64_t>(tb) << 32));
                gs::write(0x03, pick((1u << tw_log) * 16 + 64) | (static_cast<std::uint64_t>(pick((1u << th_log) * 16 + 64)) << 16));
            }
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
