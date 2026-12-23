// The MSL source of every pipeline of the hw renderer, compiled at run time (draw_pipelines.mm).
// Part of hwdraw (draw.hpp); what the draw_*.mm files share is in draw_state.hpp (#261).

#include "draw_state.hpp"

namespace ps2::gs::hwdraw::detail {

// One MSL source. The discrete GS state is function constants (a specialised pipeline per key), the
// values (offset, scale, reference alpha, masks) are in the `Draw` uniforms.
NSString *const kSource = @R"MSL(#include <metal_stdlib>
using namespace metal;

// PS2_HW_DEBUG_VIEW (#308): 1 untextured, 2 texel, 3 wire. The host defines the macro only while the variable is set, so without it every #if block below
// is left out and the pipelines are the ones they always were.
#ifndef PS2_DEBUG_VIEW
#define PS2_DEBUG_VIEW 0
#endif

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
constant uint kScanmsk  [[function_constant(29)]];  // SCANMSK: 0 none, 2 even rows not drawn, 3 odd rows not drawn (#280: no discard in a pipeline without it)
constant uint kAutoMip  [[function_constant(31)]];  // with kMip: 0 the game's levels; else the runtime's (#309, #326), whose level and taps come from the screen derivatives, not from Q and TEX1: 1 manual taps, 2 the hardware sampler (#320) with REPEAT, 3 with CLAMP
constant bool kSnap0    [[function_constant(30)]];  // the GS-pixel-centre offset is zero on both axes (1x, odd whole scales): see shade (#299)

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
    int cdx, cdy;            // a 1:1 copy (kFlagCopy) reads the source this many target pixels away (#347: GT4's jittered renders read from one), else 0
};

constant uint kFlagIip = 1u << 0, kFlagFge = 1u << 1, kFlagAbe = 1u << 2, kFlagPabe = 1u << 3, kFlagColclamp = 1u << 4, kFlagAte = 1u << 5, kFlagFailDraw = 1u << 6,
              kFlagDate = 1u << 7, kFlagDatm = 1u << 8, kFlagFba = 1u << 9, kFlagZwrite = 1u << 10, kFlagRgbOnly = 1u << 11, kFlagTme = 1u << 12, kFlagTcc = 1u << 13,
              kFlagBilinear = 1u << 14, kFlagFst = 1u << 15, kFlagColorWrite = 1u << 16,
              kFlagSpritePoint = 1u << 18,   // a sprite that point-samples (no bilinear, or a direct format): its texel steps of 1 or more per GS pixel are read at the pixel's centre (#60)
              kFlagSnap0 = 1u << 19,         // the ubershader's kSnap0 (#299)
              kFlagGsTexels = 1u << 21,   // a reduction (#156): an in-place read above 1x takes GS texels at their centres, as at 1x, not the target's own pixels
              kFlagColor32 = 1u << 22,    // PS2_HW_COLOR32 (#145): a CT16 display buffer keeps 8 bits per colour channel, without the dither or the 5-bit truncation
              kFlagCopy = 1u << 23,       // a 1:1 copy from a target read in place (#303): target pixel X reads the source's pixel X (copy_texel)
              kFlagEmuFixed = 1u << 17;   // the ubershader rounds the blend as the fixed-function blend of the key's specialised pipeline does (so the swap changes nothing)

// The discrete state of the draw, resolved once per function: the function constants in a specialised pipeline (so the compiler folds every branch on it) or the
// uniforms in the ubershader. The ubershader's pipelines give every constant a value (zero), which `kUber` then ignores.
struct St {
    uint prim, fpsm, atst, abcd, tfx, wms, wmt, ztst;
    bool iip, fge, abe, pabe, colclamp, ate, fail_draw, date, datm, fba, zwrite, rgb_only, tme, tcc, bilinear, fst, colorwrite, mip;
    uint tsrc, automip;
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
    s.automip = kUber ? (((d.mip >> 9) & 1u) ? (((d.mip >> 15) & 1u) ? 2u + ((d.mip >> 16) & 1u) : 1u) : 0u) : kAutoMip;   // #326: a pipeline of generated levels has no code for the game's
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
#if PS2_DEBUG_VIEW == 3
    float3 bary [[center_no_perspective]];   // the wire view: the corner weights of a triangle (1 elsewhere: no edge)
#endif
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
#if PS2_DEBUG_VIEW == 3
    // Every triangle has its own three vertices in the stream, so the vertex's place in it is its corner.
    o.bary = s.prim == 2 ? float3(vid % 3u == 0u, vid % 3u == 1u, vid % 3u == 2u) : float3(1.0);
#endif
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
    // (#367) Where the four pixels' texels are ones the wrap leaves where they are, direct_px(X) is the pixel X itself, moved by the texture's place in the target (a whole
    // number of target pixels here): X's centre is in its texel, so neither clamp moves it. The plain CT32 case of it, without the arithmetic; the edges go the long way,
    // and so does the ubershader, which it would make far slower to compile. GT4's glow is such a draw: a 64 x 64 target over the whole scene, ~2 ms at 5x.
    constant Src &c = m.w->src[0];
    const float2 move = float2(m.w->dx, m.w->dy) * sc;
    if (!kUber && c.kind == 0u && m.w->tpsm == 0u && s.wms < 3u && s.wmt < 3u && all(move == floor(move))) {
        const int2 t0 = int2(s.wms == 2u ? int(d.minu) : 0, s.wmt == 2u ? int(d.minv) : 0);
        const int2 t1 = int2(s.wms == 2u ? int(d.maxu) : int(d.texw) - 1, s.wmt == 2u ? int(d.maxv) : int(d.texh) - 1);
        const int2 o = int2(move) - int2(c.ox, c.oy);
        const int2 lo = max(int2(ceil(float2(t0) * sc - 0.5)), -o), hi = min(int2(ceil(float2(t1 + 1) * sc - 0.5)) - 1, int2(int(c.w), int(c.h)) - 1 - o);
        if (all(x0 >= lo) && all(x0 < hi)) {
            const uint2 q = uint2(x0 + o);
            const float4 k00 = float4(uint4(m.f[0].read(q) * 255.0 + 0.5)), k10 = float4(uint4(m.f[0].read(q + uint2(1, 0)) * 255.0 + 0.5));
            const float4 k01 = float4(uint4(m.f[0].read(q + uint2(0, 1)) * 255.0 + 0.5)), k11 = float4(uint4(m.f[0].read(q + uint2(1, 1)) * 255.0 + 0.5));
            const float4 kt = k00 + (k10 - k00) * f.x, kb = k01 + (k11 - k01) * f.x;
            return int4(clamp(kt + (kb - kt) * f.y + 0.5, 0.0, 255.0));
        }
    }
    const float4 c00 = float4(direct_px(x0, d, s, m)), c10 = float4(direct_px(x0 + int2(1, 0), d, s, m));
    const float4 c01 = float4(direct_px(x0 + int2(0, 1), d, s, m)), c11 = float4(direct_px(x0 + int2(1, 1), d, s, m));
    const float4 top = c00 + (c10 - c00) * f.x, bottom = c01 + (c11 - c01) * f.x;
    return int4(clamp(top + (bottom - top) * f.y + 0.5, 0.0, 255.0));
}

// kFlagCopy (#303): a point-sampled sprite reading a target in place at the target's scale, whose texel for GS pixel x is x on both axes (the UVs step by one texel per GS
// pixel, and their offset and the texture's place in the target cancel, inside the texture: the host checks). direct_px then reads the pixel under the fragment: GS pixel x is
// floor((X + 0.5) / s) for target pixel X, the texel is x, and the pixel of the texel at X's place in it is X. Read here without the UV arithmetic (0.22 ms of Tokyo's display
// buffer pass at 2.5x).
inline int4 copy_texel(float2 pos, constant Draw &d, thread const Mem &m) {
    constant Src &c = m.w->src[0];
    const int2 q = int2(pos) - int2(int(d.sox), int(d.soy)) - int2(c.ox, c.oy) + int2(d.cdx, d.cdy);
    return int4(rgba_bytes(texel_of(m, src_texel(m, 0u, uint2(clamp(q, int2(0), int2(int(c.w) - 1, int(c.h) - 1)))))));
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

// #309 (PS2_HW_AUTOMIP): a texture whose levels the runtime built from level 0. `al` = (level from the screen derivatives, taps along the major axis or 0 where the texture is not
// minified, major axis in texels of level 0 per target pixel). Not minified: the GS's own read. Otherwise trilinear, averaged over the taps spread along the major axis.
inline int4 tex_sample_auto(texture2d<uint> tex, float u, float v, float4 al, float4 grad, texture2d<float> htex, sampler hs0, sampler hs1, constant Draw &d, St s, thread const Mem &m) {
    if (al.y < 1.0) return tex_sample_l(tex, 0, s.bilinear, u, v, d, s, m);
    if (s.automip >= 2u) {
        // #320 (PS2_HW_AUTOMIP_HW): the hardware's trilinear, anisotropic read of the generated chain, in the same texel units: REPEAT or CLAMP on both axes (the host checks), the centre of
        // a texel at +0.5 as the manual taps have it. The gradients are the screen derivatives of the texels of level 0 taken before any discard (grad = d/dx, d/dy).
        const float2 sz = float2(float(d.texw), float(d.texh));
        const float2 uv = float2(u, v) / sz;
        const float4 c = s.automip == 3u ? htex.sample(hs1, uv, gradient2d(grad.xy / sz, grad.zw / sz)) : htex.sample(hs0, uv, gradient2d(grad.xy / sz, grad.zw / sz));
        return int4(clamp(c * 255.0 + 0.5, 0.0, 255.0));
    }
    const uint mxl = d.mip & 7u;
    const float l = clamp(al.x, 0.0, float(mxl));
    const uint lv = uint(floor(l));
    const float fr = l - float(lv);
    const uint n = uint(al.y);
    float4 acc = float4(0.0);
    for (uint i = 0; i < n; ++i) {
        const float t = (float(i) + 0.5) / float(n) - 0.5;
        const float uu = u + al.z * t, vv = v + al.w * t;
        float4 a = float4(tex_sample_l(tex, lv, true, uu, vv, d, s, m));
        if (fr > 0.0 && lv < mxl) a += (float4(tex_sample_l(tex, lv + 1, true, uu, vv, d, s, m)) - a) * fr;
        acc += a;
    }
    return int4(clamp(acc / float(n) + 0.5, 0.0, 255.0));
}

// The GS's texture read with mipmaps, as the CPU renderer's sample_mip: `q` is Q at the PS2 pixel (1 with UV).
inline int4 tex_sample_mip(texture2d<uint> tex, float u, float v, float q, float4 al, float4 grad, texture2d<float> htex, sampler hs0, sampler hs1, constant Draw &d, St s, thread const Mem &m) {
    if (s.automip != 0u) return tex_sample_auto(tex, u, v, al, grad, htex, hs0, hs1, d, s, m);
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
inline float4 shade(VOut in, constant Draw &d, texture2d<uint> tex, texture2d<float> htex, sampler hs0, sampler hs1, float4 dstf, bool fetch, thread float &cf, thread const Mem &m) {
    St s = gs_state(d);
    s.tsrc = kUber ? m.w->tsrc : kTsrc;
    // Q at the PS2 pixel itself, not at the fragment, so that the level does not change with the scale: Q is linear on the screen, so the screen derivatives carry it from the
    // fragment centre (GS coordinate position / scale - 0.5) to the integer GS pixel the CPU renderer evaluates at. Taken before any discard (derivatives need every lane).
    float lq = 1.0;
    if (s.tme && s.mip && s.automip == 0u && !s.fst) {
        const float q = in.stq.z;
        const float2 gc = in.position.xy / float2(d.sx, d.sy) - 0.5;
        const float2 dg = floor(in.position.xy / float2(d.sx, d.sy)) - gc;
        lq = q + dfdx(q) * d.sx * dg.x + dfdy(q) * d.sy * dg.y;
        if (lq == 0.0) lq = 1.0;
    }
    // #309: the level and the taps from the screen derivatives (in target pixels, so a larger target is minified less). Taken before any discard; the bit is uniform per draw.
    float4 alod = float4(0.0), agrad = float4(0.0);
    if (s.tme && s.mip && s.automip != 0u) {
        const float dq = in.stq.z != 0.0 ? in.stq.z : 1.0;
        const float2 uv = s.fst ? in.stq.xy / 16.0 : in.stq.xy / dq * float2(d.texw, d.texh);
        const float2 px = dfdx(uv), py = dfdy(uv);
        const float lx = length(px), ly = length(py), pmax = max(lx, ly), pmin = max(min(lx, ly), 1e-6);
        const float n = clamp(ceil(pmax / pmin), 1.0, float(max((d.mip >> 10) & 31u, 1u)));
        alod = float4(log2(max(pmax / n, 1e-6)), pmax > 1.0 ? n : 0.0, lx >= ly ? px : py);
        agrad = float4(px, py);
    }
#if PS2_DEBUG_VIEW
    // The views change only draws textured from what the game uploaded (its own pictures: kTsrc 0, 1 and 5), never a draw that reads a target (copies,
    // reductions, the colour-tile loop), which would otherwise lose the scene it carries. Their derivatives are taken here, before any discard.
    const bool dbg_asset = s.tme && (s.tsrc == 0u || s.tsrc == 1u || s.tsrc == 5u);
#if PS2_DEBUG_VIEW == 2
    // Target pixels per texel of the texture's level 0, along the axis where the texture is read most densely.
    float dbg_ppt = 0.0;
    if (dbg_asset) {
        const float dq = in.stq.z != 0.0 ? in.stq.z : 1.0;
        const float2 uv = s.fst ? in.stq.xy / 16.0 : in.stq.xy / dq * float2(d.texw, d.texh);
        const float texels = max(length(dfdx(uv)), length(dfdy(uv)));
        dbg_ppt = texels > 0.0 ? 1.0 / texels : 1e9;
    }
#elif PS2_DEBUG_VIEW == 3
    // How far the fragment is inside its triangle's nearest edge, in target pixels: 0 on the edge.
    const float3 dbg_w = fwidth(in.bary);
    const float dbg_edge = min3(in.bary.x / max(dbg_w.x, 1e-6), in.bary.y / max(dbg_w.y, 1e-6), in.bary.z / max(dbg_w.z, 1e-6));
#endif
#endif
    // Sprite UVs along an axis where the texture steps by a texel or more per GS pixel are those of the GS pixel's centre, not of the fragment's, as the compute renderer
    // has them at any scale. At 1x and odd whole scales a target pixel sits on the centre, so nothing changes there; elsewhere (2x, 2.5x, 4x...) none does, and what is read back
    // through GS addresses (palette entries and indices drawn as colours, #81, #82, #88) came out blended between two texels or two colours (#60). UV is linear in screen space,
    // so the derivatives carry it (taken before any discard, like Q above).
    // At 1x and odd whole scales (snap zero on both axes, kSnap0) the block moves nothing but a point-sampled sprite's UVs, so it is left out there (#299: 2.54 ms of
    // scene fragment time per frame on Tokyo at 5x). Uniform per draw, so the derivatives inside stay in uniform control flow.
    float3 istq = in.stq;
    float4 gcolor = in.color;
    float gfog = in.fog;
    const bool snap0 = kUber ? (d.flags & kFlagSnap0) != 0 : kSnap0;
    // A 1:1 copy (kFlagCopy) reads no UV, and a sprite's colour and fog are flat: the block moves nothing it uses. Only an in-place read can be one, so a specialised
    // pipeline of any other kTsrc has no copy path at all (as a uniform test in every pipeline it cost Tokyo's scene pass 0.4 ms at 5x).
    const bool copy = s.tme && s.tsrc == 3u && (d.flags & kFlagCopy) != 0u;
    if ((!snap0 || (d.flags & kFlagSpritePoint)) && !copy) {
        const float2 gpix = in.position.xy / float2(d.sx, d.sy);
        const float2 centre = (floor(gpix) + 0.5 - gpix) * float2(d.sx, d.sy);   // target pixels from the fragment centre to the GS pixel's centre
        const float3 sx3 = dfdx(in.stq), sy3 = dfdy(in.stq);
        // The sample grid of a GS pixel is anchored on its centre: the target pixel that stands for GS pixel x (the one at floor((x + 0.5) * s), where everything read back through GS
        // addresses is taken) evaluates the attributes at x exactly, as the GS does at 1x, and its neighbours at x + k / s around it. Where no target pixel sits on the centre (2x,
        // 2.5x, 4x...) the grid is moved by fract((x + 0.5) * s) - 0.5 target pixels; the offset is 0 at 1x and at odd whole scales, so nothing changes there. The reference's samples
        // are x + k / s, one of them at x, and so were the texels of point-sampled textures (road and wall grain) and the colours of the 1x picture; with the target pixels
        // symmetric around the centre, none of them was (#60: race 2x, hw against the 1x picture 4.15 -> 2.5 per channel, against the compute renderer 4.49 -> 3.5).
        const float2 snap = fract((floor(gpix) + 0.5) * float2(d.sx, d.sy)) - 0.5;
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
        if (!snap0) {
            const float4 cx = dfdx(in.color), cy = dfdy(in.color);
            gcolor = in.color + cx * snap.x + cy * snap.y;
            gfog = in.fog + dfdx(in.fog) * snap.x + dfdy(in.fog) * snap.y;
        }
    }
    // The scanline mask is a function constant (#280): a specialised pipeline without one has no discard here, so an opaque draw keeps hidden-surface removal.
    const uint scanmsk = kUber ? d.scanmsk : kScanmsk;
    if (scanmsk >= 2u) {
        const int gy = int(floor(in.position.y / d.sy));
        if ((scanmsk == 2u) != ((gy & 1) != 0)) discard_fragment();
    }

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
#if PS2_DEBUG_VIEW == 1
        // The untextured view: every texel is 0x80 (1.0 to MODULATE), so the colour is the vertex colour and nothing is cut out by the texture's alpha.
        const int4 t = dbg_asset      ? int4(0x80)
                       : copy         ? copy_texel(in.position.xy, d, m)
#else
        const int4 t = copy         ? copy_texel(in.position.xy, d, m)
#endif
                       : s.mip        ? tex_sample_mip(tex, u, v, lq, alod, agrad, htex, hs0, hs1, d, s, m)
                       : s.tsrc == 5u ? repl_sample(tex, ru, rv, u, v, d, s, m)
                                      : tex_sample(tex, u, v, d, s, m);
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
#if PS2_DEBUG_VIEW == 2
    // The texel view: the picture's brightness in the colour of how much its texture is magnified (red 2x and more, yellow 1x to 2x, green 1x to 1/2x, blue below:
    // minified). The alpha is the game's, so alpha tests and blends still decide what shows. No fog over it, which would wash the colours out with distance.
    if (dbg_asset) {
        const float lum = (0.299 * float(clamp255(r)) + 0.587 * float(clamp255(g)) + 0.114 * float(clamp255(b))) / 255.0;
        const float3 band = dbg_ppt >= 2.0 ? float3(255, 40, 40) : dbg_ppt >= 1.0 ? float3(255, 210, 0) : dbg_ppt > 0.5 ? float3(40, 220, 60) : float3(50, 110, 255);
        const int3 c3 = int3(band * (0.3 + 0.7 * lum));
        r = c3.r, g = c3.g, b = c3.b;
        s.fge = false;
    }
#endif
    if (s.fge) {
        const int f = int(gfog + bias);
        const int fr = int(d.fogcol & 255u), fg = int((d.fogcol >> 8) & 255u), fb = int((d.fogcol >> 16) & 255u);
        r = (f * r + (255 - f) * fr) >> 8;
        g = (f * g + (255 - f) * fg) >> 8;
        b = (f * b + (255 - f) * fb) >> 8;
    }
#if PS2_DEBUG_VIEW == 3
    // The wire view: the edges of every triangle, yellow on a draw textured from the game's pictures, cyan on an untextured one. A draw that reads a target keeps its
    // picture (it carries the edges drawn into that target).
    if (s.prim == 2 && (!s.tme || dbg_asset)) {
        const float k = 1.0 - smoothstep(0.5, 1.5, dbg_edge);
        const float3 ec = dbg_asset ? float3(255, 220, 0) : float3(0, 220, 255);
        const int3 c3 = int3(mix(float3(clamp255(r), clamp255(g), clamp255(b)), ec, k));
        r = c3.r, g = c3.g, b = c3.b;
    }
#endif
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
    // GS pixel's centre, one 5-bit step from the GS's on some pixels.
    if (s.fpsm == 2 && (d.flags & kFlagColor32) == 0u) {
        const float2 tp = in.position.xy - float2(d.sox, d.soy);
        const uint2 p = uint2(tp);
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

fragment DualOut fs_dual(VOut in [[stage_in]], constant Draw &d [[buffer(1)]], texture2d<uint> tex [[texture(1)]], texture2d<float> htex [[texture(11)]], sampler hs0 [[sampler(0)]], sampler hs1 [[sampler(1)]], MEM_ARGS,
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
        o.color = shade(in, d, tex, htex, hs0, hs1, float4(0.0), false, cf, m);
        if (s.zwrite) zt.write(uint4(z), p);
    } else {
        o.color = shade(in, d, tex, htex, hs0, hs1, float4(0.0), false, cf, m);
    }
    o.factor = float4(cf);
    return o;
}

fragment float4 fs_plain(VOut in [[stage_in]], constant Draw &d [[buffer(1)]], texture2d<uint> tex [[texture(1)]], texture2d<float> htex [[texture(11)]], sampler hs0 [[sampler(0)]], sampler hs1 [[sampler(1)]], MEM_ARGS,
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
        const float4 r = shade(in, d, tex, htex, hs0, hs1, float4(0.0), false, unused, m);
        if (s.zwrite) zt.write(uint4(z), p);
        return r;
    }
    return shade(in, d, tex, htex, hs0, hs1, float4(0.0), false, unused, m);
}

fragment float4 fs_fetch(VOut in [[stage_in]], constant Draw &d [[buffer(1)]], texture2d<uint> tex [[texture(1)]], texture2d<float> htex [[texture(11)]], sampler hs0 [[sampler(0)]], sampler hs1 [[sampler(1)]], float4 dst [[color(0)]], MEM_ARGS,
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
        const float4 r = shade(in, d, tex, htex, hs0, hs1, dst, true, unused, m);
        if (s.zwrite) zt.write(uint4(z), p);
        return r;
    }
    return shade(in, d, tex, htex, hs0, hs1, dst, true, unused, m);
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
// (#346) Pages a host upload wrote in part, loaded back into the colour target that owned them while GS memory still owes them its pixels (Draws::Owed): the bits set in `keep`
// stay as the target has them, the others are GS memory's. RGBA8Unorm read as float and packed again is the same byte.
fragment float4 fs_load_keep(LoadOut in [[stage_in]], constant Load &l [[buffer(0)]], device const uint *buf [[buffer(1)]], device const uint *keep [[buffer(2)]],
                             float4 old [[color(0)]]) {
    const uint k = load_at(in, l, keep);
    return unpack_unorm4x8_to_float((load_at(in, l, buf) & ~k) | (pack_float_to_unorm4x8(old) & k));
}
// The colour-tile loop's atlas (#90, #302): every slot starts as the scratch target's first 64 x 32 GS pixels are. A triangle over the atlas; each pixel reads the scratch pixel
// at its position within its slot (`slot`: a slot's size in pixels). RGBA8Unorm read as float and written back is the same byte (the blit it replaces copied the bytes).
fragment float4 fs_atlas_fill(LoadOut in [[stage_in]], texture2d<float> src [[texture(0)]], constant uint2 &slot [[buffer(0)]]) { return src.read(uint2(in.position.xy) % slot); }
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


}  // namespace ps2::gs::hwdraw::detail
