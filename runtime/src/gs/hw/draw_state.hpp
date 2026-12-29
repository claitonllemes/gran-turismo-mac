#pragma once

// State shared by the hw renderer's draw_*.mm files, and nothing else may include it (#261): the uniforms' layouts, the decoded GS
// state (Cfg), pipeline keys, targets, the renderer's state (Draws, `g`) and the functions one of those files defines for the others.
// What was file-local to the old draw.mm is in hwdraw::detail; hwdraw's own entry points are in draw.hpp.

#include "draw.hpp"
#include "metal.hpp"
#include "meters.hpp"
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

namespace ps2::gs::hwdraw::detail {

// One MSL source for every pipeline (draw_shaders.mm).
extern NSString *const kSource;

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
    std::int32_t cdx, cdy;  // a 1:1 copy (kFlagCopy) reads the source this many target pixels away (#347), else 0
};
static_assert(sizeof(DrawUniforms) == 156);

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
    kFlagIip = 1u << 0,
    kFlagFge = 1u << 1,
    kFlagAbe = 1u << 2,
    kFlagPabe = 1u << 3,
    kFlagColclamp = 1u << 4,
    kFlagAte = 1u << 5,
    kFlagFailDraw = 1u << 6,
    kFlagDate = 1u << 7,
    kFlagDatm = 1u << 8,
    kFlagFba = 1u << 9,
    kFlagZwrite = 1u << 10,
    kFlagRgbOnly = 1u << 11,
    kFlagTme = 1u << 12,
    kFlagTcc = 1u << 13,
    kFlagBilinear = 1u << 14,
    kFlagFst = 1u << 15,
    kFlagColorWrite = 1u << 16,
    kFlagEmuFixed = 1u << 17,
    kFlagSpritePoint = 1u << 18,
    kFlagSnap0 = 1u << 19,
    kFlagGsTexels = 1u << 21,
    kFlagColor32 = 1u << 22,
    kFlagCopy = 1u << 23,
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

inline Cfg decode(const State &st) {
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

inline int frame_class(std::uint32_t psm) {
    switch (psm) {
    case PSMCT32: return 0;
    case PSMCT24: return 1;
    case PSMCT16:
    case PSMCT16S: return 2;
    default: return -1;
    }
}

inline bool z_supported(std::uint32_t psm) { return psm == PSMZ32 || psm == PSMZ24 || psm == PSMZ16 || psm == PSMZ16S; }
inline std::uint32_t z_max(std::uint32_t psm) { return psm == PSMZ24 ? 0xFFFFFFu : (psm == PSMZ16 || psm == PSMZ16S) ? 0xFFFFu : 0xFFFFFFFFu; }
inline double z_div(std::uint32_t psm) { return psm == PSMZ24 ? 16777216.0 : 65536.0; }

// A frame pixel as the CPU renderer reads it (raster.cpp read_frame): RGBA8, CT24 with alpha 0x80, CT16
// expanded from 5 bits with alpha 0x80 or 0.
inline std::uint32_t frame_rgba(std::uint32_t psm, std::uint32_t bp, std::uint32_t bw, std::uint32_t x, std::uint32_t y) {
    const std::uint32_t raw = read_pixel(psm, bp, bw, x, y);
    switch (psm) {
    case PSMCT24: return raw | 0x80000000u;
    case PSMCT16:
    case PSMCT16S: return ((raw & 0x1Fu) << 3) | (((raw >> 5) & 0x1Fu) << 11) | (((raw >> 10) & 0x1Fu) << 19) | ((raw & 0x8000u) ? 0x80000000u : 0u);
    default: return raw;
    }
}

// A frame pixel as a colour target holds it: frame_rgba, except CT24, whose alpha is GS memory's byte above the pixel (#81). A CT24 draw does not write it, so a 32-bit or
// indexed view of the target reads what GS memory has there; the shader reads the pixel's alpha as 0x80.
inline std::uint32_t target_rgba(std::uint32_t psm, std::uint32_t bp, std::uint32_t bw, std::uint32_t x, std::uint32_t y) {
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
    std::uint32_t scanmsk = 0;  // SCANMSK 0, 2 or 3 (1 is 0): the MSL's kScanmsk (#280)
    bool snap0 = false;  // both scales are odd whole numbers (1x, 3x, 5x): the MSL's kSnap0 (#299)
    // With mip: 0 the game's levels, 1 the runtime's (#309) read by manual taps, 2 and 3 by the hardware sampler (REPEAT, CLAMP, #320): the MSL's kAutoMip (#326).
    std::uint32_t automip = 0;
    // The blend in the pipeline (dual-source, #71): the equation as a blend operation and two factors (0 zero, 1 one, 2 C, 3 1 - C), and the colour write mask (R, G, B, A bits).
    bool fixed = false;
    std::uint32_t bop = 0, bsf = 0, bdf = 0, wmask = 15;
    // The ubershader (#72): only what the pipeline state cannot take from the uniforms is in the key (z32 and depth: the attachments); everything else is zero.
    bool uber = false;

    std::uint64_t pack() const {
        std::uint64_t k = 0;
        int at = 0;
        const auto put = [&](std::uint64_t v, int bits) {
            k |= v << at;
            at += bits;
        };
        put(prim, 2), put(fpsm, 2), put(iip, 1), put(fge, 1), put(abe, 1), put(pabe, 1), put(colclamp, 1), put(ate, 1), put(atst, 3), put(fail_draw, 1);
        put(date, 1), put(datm, 1), put(fba, 1), put(abcd, 8), put(z32, 1), put(ztst, 2), put(zwrite, 1), put(rgb_only, 1), put(fetch, 1), put(depth, 1), put(color_write, 1);
        put(tme, 1), put(tcc, 1), put(bilinear, 1), put(fst, 1), put(tfx, 2), put(wms, 2), put(wmt, 2);
        put(fixed, 1), put(bop, 2), put(bsf, 2), put(bdf, 2), put(wmask, 4), put(uber, 1), put(mip, 1), put(tsrc, 3), put(scanmsk, 2), put(snap0, 1), put(automip, 2);
        return k;
    }

    // pack() undone, for the keys recorded in a past run (#62). The same fields in the same order.
    static PipeKey unpack(std::uint64_t k) {
        PipeKey p;
        int at = 0;
        const auto get = [&](int bits) {
            const std::uint64_t v = (k >> at) & ((1ull << bits) - 1);
            at += bits;
            return v;
        };
        const auto u = [&](std::uint32_t &f, int bits) { f = static_cast<std::uint32_t>(get(bits)); };
        const auto b = [&](bool &f) { f = get(1) != 0; };
        u(p.prim, 2), u(p.fpsm, 2), b(p.iip), b(p.fge), b(p.abe), b(p.pabe), b(p.colclamp), b(p.ate), u(p.atst, 3), b(p.fail_draw);
        b(p.date), b(p.datm), b(p.fba), u(p.abcd, 8), b(p.z32), u(p.ztst, 2), b(p.zwrite), b(p.rgb_only), b(p.fetch), b(p.depth), b(p.color_write);
        b(p.tme), b(p.tcc), b(p.bilinear), b(p.fst), u(p.tfx, 2), u(p.wms, 2), u(p.wmt, 2);
        b(p.fixed), u(p.bop, 2), u(p.bsf, 2), u(p.bdf, 2), u(p.wmask, 4), b(p.uber), b(p.mip), u(p.tsrc, 3), u(p.scanmsk, 2), b(p.snap0), u(p.automip, 2);
        return p;
    }
};

// The layout of pack() in the recorded keys' file name (#62). Bump it whenever pack() changes: a file of keys packed another way is then not read
// (its keys would decode to pipelines no draw uses, compiled for nothing). A field appended above the others whose zero is the old pipeline keeps the old
// keys meaningful and needs no bump (snap0, #299; automip, #326: 0 is the shader as it was).
constexpr int kKeyLayout = 3;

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
    bool bottom = false;  // its last draw was offset as the bottom field: XYOFFSET's OFY a half GS row or more past the whole row (#126)
    mutable std::uint32_t snaps = 0;  // CLUT snapshots made because it was about to be drawn over
    mutable std::uint32_t clut_reads = 0;  // CLUT loads that took entries from it: a small target drawn over between such loads is a palette scratch (#90, step 3)
    // (#105) A small target written back for a CPU read before: every frame command buffer that writes it copies its texture into a shared buffer as its last work (one per arena
    // slot), so the next write-back reads that copy instead of a GPU round trip.
    bool tall = false;  // (#318) taller than GS memory: its logical pages repeat every 512 (GT4's 640x2048 views); set when it is made or grown
    bool eager = false;
    struct Copy {
        BufferRef buf = nil;
        TextureRef tex = nil;  // the texture copied (a grown target has a new one)
        std::uint64_t seq = 0;  // the command buffer that copies it
    } copies[6];
};

// A rectangle of a target in GS pixels, inclusive: what load_rects loads from GS memory.
struct PixRect {
    std::uint32_t x0, y0, x1, y1;
};

// GS memory as 256-byte blocks (16384 of them), for the schedule's hazards (#90, step 3). A page set is too coarse there: the scene buffer and the palette scratch start at a base
// that is not a whole page, so every 64x32 tile spans two physical pages and neighbouring tiles share one. A tile's logical page is 32 whole blocks.
struct BlockSet {
    static constexpr std::uint32_t kBlocks = kPages * 32;
    std::uint64_t w[kBlocks / 64] = {};
    // f(word, mask) for the blocks [first, first + n), wrapping at the end of memory, a word at a time; f returns true to stop.
    template <typename F>
    static bool words(std::uint32_t first, std::uint32_t n, F f) {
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
        words(first, n, [&](std::uint32_t i, std::uint64_t m) {
            w[i] |= m;
            return false;
        });
    }
    void clear_run(std::uint32_t first, std::uint32_t n) {
        words(first, n, [&](std::uint32_t i, std::uint64_t m) {
            w[i] &= ~m;
            return false;
        });
    }
    bool test(std::uint32_t block) const { return (w[(block % kBlocks) >> 6] >> (block & 63u)) & 1u; }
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
inline bool rect_hits(const BlockSet &s, std::uint32_t psm, std::uint32_t bp, std::uint32_t bw, std::uint32_t x0, std::uint32_t y0, std::uint32_t x1, std::uint32_t y1) {
    if (x1 < x0 || y1 < y0) return false;
    bool hit = false;
    hwpages::each_logical(psm, bw, bp, x0, y0, x1, y1, [&](std::uint32_t logical, std::uint32_t) { hit = hit || s.any_run(bp + 32u * logical, 32); });
    return hit;
}

inline void rect_mark(BlockSet &s, std::uint32_t psm, std::uint32_t bp, std::uint32_t bw, std::uint32_t x0, std::uint32_t y0, std::uint32_t x1, std::uint32_t y1) {
    if (x1 < x0 || y1 < y0) return;
    hwpages::each_logical(psm, bw, bp, x0, y0, x1, y1, [&](std::uint32_t logical, std::uint32_t) { s.set_run(bp + 32u * logical, 32); });
}

// Whether any block of whole pages is in a set.
inline bool pages_hit(const BlockSet &s, const PageSet &pages) {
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
    struct TexFrame {
        std::uint64_t frame, key_ns, loop_ns, up_ns, hits, misses, px;
    };
    std::vector<TexFrame> tex_frames;
    std::uint64_t repl_hashed = 0, repl_matched = 0, repl_draws = 0;  // #240: textures whose region was hashed, those that matched an entry, draws that read a replacement
    std::uint64_t tex_hits = 0, tex_misses = 0, tex_decode_us = 0, feedback = 0, uv_edge = 0, tex_bytes_max = 0, tex_evicted = 0, tex_clears = 0, z_interp = 0, z_uv = 0,
                  interp_edge = 0;
    std::uint64_t by_tpsm[64] = {};  // by TEX0.PSM (6 bits)
    std::uint64_t f_abe = 0, f_pabe = 0, f_fog = 0, f_ate = 0, f_afail = 0, f_date = 0, f_mask = 0, f_z = 0, f_z32 = 0, f_zlt = 0, f_ct16 = 0, f_ct24 = 0, f_fba = 0, f_noclamp = 0,
                  f_scanmsk = 0, f_flat = 0;
    // Colour draws by how they blend and mask (#71): the pipeline's blend, framebuffer fetch (and why), neither.
    std::uint64_t v_fixed = 0, v_fetch = 0, v_fetch_blend = 0, v_fetch_date = 0, v_fetch_mask = 0, v_plain = 0, v_wmask = 0, why[6] = {};
    std::unordered_map<std::uint64_t, std::uint64_t> mask_fetch;  // frame (format << 32 | FBMSK) of colour draws whose mask needs the destination
    // The target table (#80). Targets made, grown, dropped and the most alive at once; pages written by GPU draws, and the targets' valid pages those draws took from another
    // target; GS memory writes (host uploads, local copies, draws left to the CPU renderer) and the valid target pages they invalidated; pages loaded from GS memory into a
    // target before a draw (of which the newest contents were in another target: a conversion that #81 does on the GPU); local copies and downloads that read pages a target owns
    // (#83, #84); textured draws whose texture reads pages a target owns (#81).
    std::uint64_t t_made = 0, t_grown = 0, t_dropped = 0, t_max = 0, t_draw_pages = 0, t_taken = 0;
    std::uint64_t t_uploads = 0, t_upload_pages = 0, t_uploads_over = 0, t_copies = 0, t_copy_pages = 0, t_copies_over = 0, t_cpu_draws = 0, t_cpu_pages = 0, t_cpu_over = 0,
                  t_invalidated = 0;
    // (#314) Host uploads a target took on the GPU instead of a write-back (times, pages, rectangles loaded), and those loaded before the upload had all its pixels.
    std::uint64_t t_up_gpu = 0, t_up_gpu_pages = 0, t_up_gpu_rects = 0, t_up_early = 0;
    std::uint64_t z_inpass = 0, z_compute = 0;  // Z32 page rectangles written inside a draw pass / by a compute dispatch (#92)
    std::uint64_t t_loads = 0, t_loaded = 0, t_loaded_other = 0, t_copies_from = 0, t_downloads = 0, t_downloads_from = 0;
    // Texture contents (#80, #365): versions taken again because a page changed, and the blocks hashed for them.
    std::uint64_t v_hashes = 0, v_blocks = 0;
    // Pages written back from the targets into GS memory (#84, #88): for downloads and state saves (times, pages), the time in all; gs-replay --hw-states's comparisons with the
    // CPU renderer's memory (colour pixels exact / within after()'s tolerance / beyond, the worst channel; the same for Z).
    std::uint64_t b_downloads = 0, b_download_pages = 0, b_states = 0, b_state_pages = 0, b_ns = 0, b_compares = 0, b_compare_pages = 0, b_reads = 0, b_read_pages = 0,
                  stale_reads = 0;
    std::uint64_t b_drained = 0, b_own_queue = 0, b_waited_writer = 0, b_writer_ns = 0, b_own_ns = 0, b_copies = 0, b_copy_bytes = 0, b_from_copy = 0, b_copy_waited = 0,
                  b_dl_deferred = 0,
                  b_dl_waited = 0;  // write-backs that waited for all recorded work, that read on their own queue, and of those that waited for the writer (#105)
    // (#346) Host uploads over part of an owned page whose write-back was put off (pages), owner reloads that kept its pixels, debts settled by a read, ended by a draw.
    std::uint64_t b_owed = 0, b_owed_pages = 0, b_owed_kept = 0, b_owed_settled = 0, b_owed_dropped = 0;
    std::uint64_t b_px = 0, b_exact = 0, b_near = 0, b_far = 0, b_z_px = 0, b_z_exact = 0, b_z_near = 0, b_z_far = 0;
    int b_worst = 0;
    // --hw-check-targets: GS memory compared page by page with a shadow copy at every event (draw, transfer, vblank). Pages the reference changed, the ones no event marked
    // (MISSED), marked but unchanged, and the changed pages whose owner afterwards is not what the event says (a draw on the GPU: its target; anything else: GS memory, in no
    // target's valid set). Before each 1x draw, the target is read back over the rectangle where GS memory is current and compared with it exactly. Each texture cache hit is
    // decoded again and compared with the cached pixels (base level).
    std::uint64_t k_points = 0, k_changed = 0, k_missed = 0, k_over = 0, k_owner = 0, k_px = 0, k_px_bad = 0, k_draws_bad = 0, k_hits = 0, k_stale = 0;
    struct TableFrame {
        std::uint64_t frame, targets, draw_pages, uploads, uploads_over, invalidated, loaded, cpu_pages, hashes;
    };
    // Textures and CLUTs from pages the GPU drew (#81, #82). Textured draws by where their texels came from: read in place from one target (the same layout), read through GS
    // addresses from one or two targets, of them reading the target they draw into (through a copy of the region); CPU-decoded indices with the palette on the GPU; draws left to
    // the CPU renderer (mipmaps over drawn pages, more than two targets, pages no target covers). CLUT loads, how many took entries from a target, the snapshots made because the
    // target was about to be drawn over while its entries were live, and pages reseeded from GS memory in checked runs (each draw's input as the CPU renderer had it).
    std::uint64_t x_direct = 0, x_view = 0, x_view2 = 0, x_copy = 0, x_copy_px = 0, x_indexed = 0, x_left_mip = 0, x_left_many = 0, x_left_cover = 0, x_cover_back = 0,
                  x_uv_box = 0, x_uv_merged = 0, x_self = 0;
    std::uint64_t x_z24_pages = 0, x_z24_tex = 0, x_z24_clut = 0, x_conv_pages = 0, x_conv_same = 0, x_conv_passes = 0, x_loop_px = 0, x_clut_bad = 0, x_cluts = 0,
                  x_clut_skips = 0, x_clut_from = 0, x_snaps = 0, x_seeded = 0, x_clut_seeded = 0, x_conv_held = 0, x_conv_dropped = 0, x_conv_partial = 0;
    // How textures read from targets and page conversions were done, by a packed key (formats, depth flags, layout; see plan_texture, convert_pages), named at the report:
    // formatting a string per draw was 3% of the drawing thread (#100).
    std::unordered_map<std::uint32_t, std::uint64_t> x_kinds, x_conv_kinds;
    // The checked draws among them, counted apart: draws, pixels, pixels the CPU renderer changed, beyond the tolerance, of those not explained (DEFECTS), worst; by what they read.
    struct Reads {
        std::uint64_t draws = 0, pixels = 0, changed = 0, beyond = 0, defects = 0, z_defects = 0;
        int worst = 0;
    };
    Reads r_tex, r_self, r_clut;
    std::vector<TableFrame> table_frames;
};

struct HeldConv;  // draw_targets.mm (#303)

struct Draws {
    id<MTLDevice> device = nil;
    id<MTLCommandQueue> queue = nil;
    id<MTLBuffer> ring = nil;
    id<MTLLibrary> lib = nil;
    Options options;
    // The vertical scale asked for at start, and whether the targets are at the field mode's (#126: up to twice that, in interlaced field mode above 1x).
    double base_y = 1.0;
    bool field_rows = false;
    // Specialised pipelines (#72): built on worker threads, looked up by the drawing thread. state: 0 building, 1 ready, 2 failed. A key's entry is made once and
    // never erased (its address stays: the drawing thread keeps it in `seen`); its build writes `pso` once, then stores `state` with release.
    struct Spec {
        id<MTLRenderPipelineState> pso = nil;
        std::atomic<int> state{0};
        double ms = 0.0;
        bool archive_hit = false;
    };
    std::mutex spec_mutex;
    std::unordered_map<std::uint64_t, Spec> specs;
    dispatch_group_t building = nullptr;
    dispatch_queue_t build_queue = nullptr;
    id<MTLRenderPipelineState> uber[3] = {nil, nil, nil};  // by depth kind: none, Depth32Float, Z32 (an integer texture)
    // The keys of the drawn primitives (#62), drawing thread only: one hash lookup per variant gives the draw count and the specialised pipeline (#284). `spec` is the key's
    // entry in `specs` once asked for; `pso` is its pipeline once that entry was seen ready, read from then on without the lock.
    struct Seen {
        PipeKey key;
        std::uint64_t draws = 0;
        Spec *spec = nullptr;
        id<MTLRenderPipelineState> pso = nil;
    };
    std::unordered_map<std::uint64_t, Seen> seen;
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
    id<MTLDepthStencilState> depth_states[16] = {};  // by compare function * 2 + write
    std::unordered_map<std::uint64_t, Target> colors, depths;
    // Every target, colours then depths in map order (each_target): walking the two maps' nodes per drawn primitive was most of `drawn`'s 4% (#100). Rebuilt when a target is
    // made or dropped (the maps' nodes do not move).
    std::vector<Target *> all;
    bool all_stale = true;
    // plan_texture's owner lists, reused so a textured draw allocates nothing (#284); plan_texture is not re-entered.
    std::vector<Target *> owners_scratch, in_box_scratch;
    // The page table (#80): the target that holds each page's newest contents (null: GS memory), the serial of each page's last write, the clock those serials come from.
    Target *owner[kPages] = {};
    std::uint64_t serial[kPages] = {};
    std::uint64_t clock = 0;
    // Pages a target owns whose GS memory copy is current too: written back at 1x for a download or a state save (#84, #88). The owner keeps them (its texture holds them at
    // the scale); the next write anywhere takes them out of this set.
    PageSet synced;
    // (#318) The blocks of the pages a tall view owns where the view is newer than GS memory. A page of such a view is not `synced` while any draw wrote it, but most of its blocks
    // are GS memory's own (the host uploads its textures into them, the colour-tile loop draws over a few): a CPU read of GS memory writes the page back only where it touches one of
    // these. Set where the view draws, cleared where an upload the view took lands, a write-back or a write of GS memory. Meaningful only for pages a tall view owns.
    BlockSet stale;
    // (#357) Which copy of a page a tall view drew last, as its logical page / 512: logical pages L and L + 512 of a view are one page of GS memory and a draw writes only the one
    // it lands on, so a write-back takes that one (newest_copy). Meaningful only for pages a tall view owns; 0 where the copies are equal (loaded, or an upload the view took).
    std::uint8_t copy[kPages] = {};
    const char *why_read = "";  // what the write-back for a CPU read is for (PS2_HW_STALE's log)
    id<MTLBuffer> back_pages = nil;  // the write-back's staging buffer
    // (#314) Host uploads over part of a page a target owns that the target takes on the GPU: noted at TRXDIR (the target's GS pixel rectangles the upload lands on, flat in
    // up_rects), loaded from GS memory once the upload's pixels are there (apply_uploads). Cleared, never freed: no allocation per upload once grown.
    struct Upload {
        Target *t;
        PageSet pages;
        std::uint32_t first, n;  // its rectangles in up_rects
        std::uint32_t bfirst, bn;  // the blocks it fills whole in up_blocks (a tall view's: they are GS memory's from then on, #318)
    };
    std::vector<Upload> ups;
    std::vector<PixRect> up_rects;
    std::vector<std::uint16_t> up_blocks;
    // (#370) The blocks those uploads filled whole, which GS memory therefore has although a target owns their page: true of page p while up_serial[p] is still its serial (every
    // later write moves it; a draw whose box is known takes only its blocks out, bump_drawn). A texture that reads only such blocks of a target's page needs no write-back (not_uploaded_pages_of).
    BlockSet up_have;
    std::uint64_t up_serial[kPages] = {};
    // (#409) A texture was decoded while this page was at this serial, with blocks of it that GS memory did not have and its UVs do not reach: before a draw whose UVs reach them
    // the page is bumped, so the texture is decoded again.
    std::uint64_t part_serial[kPages] = {};
    std::uint32_t next_target = 1;
    bool prim_hooks = false;  // a texture dump or the target check wants every primitive (#361)
    bool drew = false;  // the current primitive was drawn on the GPU (its pages are marked as the targets')
    // The texels one texture level has in GS memory, keyed by (format, base, width, size): the pages and the blocks it reads (source_blocks[first, first + n), in the texture's order),
    // and `version` as of `seen`, the newest serial or write-back of its pages (source_version).
    struct Source {
        PageSet pages;
        std::uint64_t seen = ~0ull, version = 0;
        std::uint32_t first = 0, n = 0;
    };
    std::unordered_map<std::uint64_t, Source> sources;
    std::vector<std::uint16_t> source_blocks;  // grows with new sources only
    // (#365) The clock when a write-back last changed a page's bytes in GS memory. Its serial stays: what the page shows did not change.
    std::uint64_t written_back[kPages] = {};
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
        std::uint32_t min_alpha = 0;  // the smallest, to know whether the alpha test can drop a pixel (#409)
        std::uint32_t max_alpha = 0;  // the largest texel alpha, to know whether As can pass 0x80 (a fixed-function blend needs C <= 1)
        std::uint32_t gen = 0;  // #309: levels below the base the runtime built from it (PS2_HW_AUTOMIP); 0 for a texture with the game's own levels
        id<MTLTexture> hview = nil;  // #320: with PS2_HW_AUTOMIP_HW, `tex` as RGBA8Unorm for the hardware sampler (generated levels only)
        const hwreplace::Replacement *repl = nullptr;  // #240: the replacement whose keys this texture has; drawn with it (kTsrc 5) once its file is loaded
        std::uint64_t key = 0, used = 0;  // #366: its key in `textures`, the frame_no of its last draw
        std::size_t bytes = 0;  // what Metal allocated for it
        TexEntry *older = nullptr, *newer = nullptr;  // its neighbours by last use
    };
    std::unordered_map<std::uint64_t, TexEntry> textures;
    // (#366) The entries with a Metal texture as a list by last use, linked through the entries (a map's nodes do not move), and their bytes: evict_textures drops from the oldest end.
    TexEntry *tex_oldest = nullptr, *tex_newest = nullptr;
    std::size_t texture_bytes = 0;
    id<MTLTexture> dummy_tex = nil, dummy_h = nil;
    id<MTLSamplerState> hw_sampler[2] = {nil, nil};  // #320: REPEAT and CLAMP, trilinear, anisotropy PS2_HW_AUTOMIP taps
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
        bool tall = false;  // (#356) the texture of a tall view (Target::tall): see clut_from_tall_views
    };
    struct ClutEntry {
        int src = -1;  // -1: a value, in clut_values; the fields below are a pointer's
        std::uint32_t v = 0;  // GS byte address
        bool half = false;  // a 16-bit entry (CPSM CT16/CT16S)
        bool rgb = false;  // a 24-bit entry (CPSM CT24, as read_pixel reads it)
    };
    std::vector<ClutSrc> clut_srcs;
    std::vector<int> clut_map;  // compact_clut's scratch (no allocation per CLUT load, #100)
    bool clut_compact = true;  // clut_srcs is as compact_clut leaves it (no unused source, numbered in entry order): compacting again would change nothing
    std::vector<ClutSrc> clut_kept;
    ClutEntry clut[512];
    // What GS memory had at each entry's address when it was loaded: the value of a value entry; of a pointer, bits that may be older than the target's (what a CPU copy of the CLUT
    // has there). So State::clut can be filled from it at any time (#363, clut_copy).
    std::uint32_t clut_values[512] = {};
    bool clut_kept_here = false;  // State::clut is not filled by each load (a game run): see clut_copy
    // By group of 16 slots, the unit of a load: groups that may hold a pointer (a clear bit: 16 values), and groups whose last load was not 32-bit colours.
    std::uint32_t clut_ptrs = 0, clut_not32 = 0;
    // What a CLUT load reads, from its registers (#104, #363): `n` entries into the slots from `first` on (modulo 512), and the pages they are in.
    struct ClutPlan {
        std::uint64_t key = ~0ull;
        std::uint64_t seed = 0;  // the key spread over 64 bits, what the tokens mix the serial into: `mix` of two small numbers collides (#359)
        std::uint32_t n = 0, first = 0;
        std::uint32_t base = 0;  // CSM1: the entries' first byte in GS memory
        PageSet pages;
        std::uint32_t slot(std::uint32_t i) const { return (first + i) & 511u; }
    };
    // Which load the CLUT's 32 groups of 16 slots hold (#327): the token of the last load that wrote the group (0: unknown, or entries a target owns). A load whose token is in all of
    // its groups changes nothing. `clut_gen` goes into the token and moves when the entries are written some other way (clut_from_state).
    std::uint64_t clut_stamp[32] = {};
    std::uint64_t clut_gen = 0;
    id<MTLRenderPipelineState> snap_pso = nil;
    id<MTLRenderPipelineState> load_pso_d = nil, conv_pso_d = nil;  // the colour kinds inside a draw pass that has a depth attachment (#86)
    id<MTLRenderPipelineState> load_keep_pso = nil, load_keep_pso_d = nil;  // (#346) fs_load_keep, without and with a depth attachment
    id<MTLRenderPipelineState> load_pso_z = nil, conv_pso_z = nil;  // the depth kind inside a draw pass (a colour attachment with no write)
    id<MTLTexture> hint_depth = nil, hint_color = nil;  // the depth attachment of the draw being prepared, so that its page loads join its pass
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
    bool replace = false;  // #240: PS2_HW_REPLACE=<folder> has a manifest (PS2_HW_NO_REPLACE=1 off)
    std::vector<std::uint8_t> repl_indices;  // #240: a region's indices, reused
    id<MTLComputeCommandEncoder> rec_comp = nil;  // page loads of the integer Z (#92)
    id<MTLComputePipelineState> load_cs = nil;
    id<MTLRenderPipelineState> load_pso_zi = nil;  // Z32 pages written from a fragment inside a draw pass (#92)
    id<MTLRenderPipelineState> atlas_fill_pso = nil;  // the atlas's slots from the scratch target, one draw at the start of its pass (#302; nil: a blit per slot)
    id<MTLRenderPipelineState> conv_pso_zi = nil;  // ... converted from another target there (#101)
    bool hint_atlas = false;  // the draw being prepared goes into a slot of the atlas: its fragment positions are not target pixels
    std::vector<std::function<void()>> tail;  // work for the end of the settle in progress (#92)
    // The last item of `tail` when it is a conversion pass over the rectangles the strips' pass cannot reach (#111): the next such conversion into the same texture joins it, so a
    // settle writes them all in one pass instead of one pass each (119 per frame in the grid).
    std::shared_ptr<void> tail_conv;
    id<MTLTexture> tail_conv_tex = nil;
    std::size_t tail_conv_idx = 0;
    bool defer_z = false;  // preparing a strip: Z32 pages it needs are loaded with its work, in its pass (#92)
    // A conversion into the colour target of the draw being prepared, held back while the draws after it overwrite its pages (#303, hold_conv). `held_tex` is that target's
    // texture while one is held (nil otherwise); flush_batch records what the draws left of it, unless `keep_held` (work that may go before it).
    std::shared_ptr<HeldConv> held;
    id<MTLTexture> held_tex = nil;
    bool keep_held = false;
    id<MTLTexture> rec_color = nil, rec_depth = nil;  // the attachments of rec_enc when it is a draw pass (nil for the other passes)
    // What record_batch bound on rec_enc (#282): a draw call sets only what differs from the one before it. Cleared when the encoder ends (end_encoders) and when a load or
    // conversion joins the draw pass (draw_enc), which sets state of its own. Objects are compared by pointer (nil: unknown), the rest only while `valid`.
    struct Bound {
        bool valid = false;  // viewport, scissor, view, uniforms, depth clip mode and the tables buffer are as recorded here
        MTLViewport vp{};
        MTLScissorRect sc{};
        id<MTLBuffer> vbuf = nil;
        NSUInteger voff = 0;
        __strong id<MTLTexture> tex[12] = {};  // fragment textures: 0 the Z32 target, 1 the texture, 2-10 the sources (bind_sources), 11 its hardware-sampler view (#320)
        ViewUniforms view{};
        DrawUniforms v{};  // vertex and fragment buffer 1
        int clut_slot = 0;  // fragment buffer 4: 0 unknown, 1 no_clut, 2 the bytes of `clut`
        std::uint32_t clut[512];
        id<MTLRenderPipelineState> pso = nil;
        id<MTLDepthStencilState> ds = nil;
        void clear() {
            valid = false, clut_slot = 0, vbuf = nil, pso = nil, ds = nil;
            for (auto &t : tex) t = nil;
        }
    } bound;
    dispatch_semaphore_t inflight = nullptr;
    // Command buffers in flight, each with an arena of its own: a frame has one, a wait splits it in two. 12 instead of 6 gave the same fps in the windowed grid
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
        // What a draw pass draws (#367): primitives and GS pixels (bounding boxes), those of the framebuffer fetch by first reason (kFetchWhy), and by pipeline key.
        struct Load {
            std::uint64_t draws = 0, px = 0, fetch_draws[9] = {}, fetch_px[9] = {};
            std::map<std::uint64_t, std::pair<std::uint64_t, std::uint64_t>> keys;  // PipeKey::pack() -> draws, pixels
            void add(const Load &o) {
                draws += o.draws, px += o.px;
                for (int w = 0; w < 9; ++w) fetch_draws[w] += o.fetch_draws[w], fetch_px[w] += o.fetch_px[w];
                for (const auto &k : o.keys) keys[k.first].first += k.second.first, keys[k.first].second += k.second.second;
            }
        };
        struct Enc {
            Kind kind;
            std::string key;
            Load load;
        };
        struct Rec {
            Kind kind;
            std::string key;
            std::uint64_t t[4];
            Load load;
        };  // start of vertex, end of vertex, start of fragment, end of fragment (compute and blit: start, -, -, end)
        struct Cb {
            std::uint64_t no;
            double cb_ms;
            std::uint64_t t0, t1;
            std::size_t encoders;
        };
        bool on = false;
        id<MTLCounterSampleBuffer> buf[kSlots] = {};  // by arena slot
        std::vector<Enc> encs[kSlots];  // the encoders recorded in the slot's command buffer, in sample order
        std::unordered_map<std::uint64_t, std::vector<Rec>> frames;  // by frame_no, filled by completion handlers (under rec_mutex)
        std::vector<Cb> cbs;
        std::uint64_t cpu0 = 0, gpu0 = 0;
        std::uint64_t unsampled = 0;
        int open = -1;  // the open draw pass's entry in encs[slot], which draw_enc tags with the loads and conversions that join it
    } et;
    std::uint64_t frame_no = 0;  // counts vblanks, the key of the per-frame records below
    struct FrameRec {
        std::uint64_t no = 0, draw_passes = 0, other_passes = 0, blits = 0, draws = 0, cbs = 0, calls = 0, draw_ld = 0, draw_st = 0, other_ld = 0, other_st = 0;
        double gpu_ms = 0.0;
        double alloc_mb = 0.0;  // device.currentAllocatedSize at the frame's end (only with PS2_HW_ETIME, #346)
        std::uint32_t targets = 0;  // colour and depth targets alive at the frame's end (same)
    };  // *_ld, *_st: bytes of attachments loaded / stored by the passes (#92)
    FrameRec cur{};
    // Write-backs that wait only for what they read (#105). Each frame command buffer has a number (`cb_seq` is the open one's, or the last one's when none is open); `wrote_at`
    // keeps, per texture, the number of the last command buffer that recorded a write into it (render passes, compute, blits into targets). A write-back of a target written in
    // a committed buffer waits for that buffer only, and reads on `back_queue`: the work queued after it keeps running. Buffers kSlots behind the open one are complete (the
    // in-flight semaphore), so an entry older than that needs no wait and is pruned.
    std::uint64_t cb_seq = 0;
    std::deque<std::pair<std::uint64_t, id<MTLCommandBuffer>>> recent;  // committed frame command buffers, the newest kSlots
    std::unordered_map<const void *, std::uint64_t> wrote_at;
    id<MTLCommandQueue> back_queue = nil;
    // Signalled with its number at the end of each frame command buffer (#371): the read-out, on the window passes' queue, waits for the buffer that wrote what it shows.
    id<MTLEvent> drawn_event = nil;
    // The other direction (#372): the textures a read-out command buffer on the window passes' queue reads, until it completes or a frame command buffer waited for it.
    // Signalled with `seq` when its reads end.
    struct PendingRead {
        id<MTLTexture> tex;
        id<MTLCommandBuffer> cb;
        std::uint64_t seq;
    };
    std::vector<PendingRead> pending_reads;
    id<MTLEvent> read_event = nil;
    std::uint64_t read_seq = 0, read_waits = 0;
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
    // (#346) A host upload that writes part of a page a CT32 / CT24 colour target owns does not wait for the target's pixels to come back first (GT4's prize-car screens upload
    // their 640x446 PSMT4 background over the CT32 scene at 0x1A40 every frame, five pages in part: the wait for the frame before made the frame period CPU + GPU, and with the
    // GPU idle a fifth of each frame macOS kept its clock low, 40-54 fps at each car entry). The pages are copied from the target on the GPU in order with the frame (`buf`) and
    // GS memory owes them the bits no upload wrote since (`cover`: per word of each page, the bits uploads wrote). The owner reloading such a page keeps its own pixels for
    // the owed bits (fs_load_keep), a draw into the page ends the debt, and any other read of the page from GS memory settles it first: a wait for the copy, then its bits.
    struct Owed {
        bool live = false, depth = false;  // depth: the owner is a depth target
        std::uint32_t tid = 0, bp = 0, bw = 0, psm = 0, kind = 0, tw = 0, th = 0;  // the owner when the upload came (kind: src_kind), and its texture's size
        id<MTLTexture> tex = nil;
        double sx = 1.0, sy = 1.0;
        PageSet pages;
        std::uint64_t seq = 0;  // the frame command buffer that holds the copy
        id<MTLBuffer> buf = nil;
        struct Piece {
            std::uint32_t x0, y0, x1, y1, X0, Y0, W, H, page;  // GS pixels of the owner (inclusive), their rectangle in its texture, the page
            std::size_t at;  // in `buf`
        };
        std::vector<Piece> pieces;
        std::vector<std::uint32_t> cover;  // 2048 words per page, at slot[page] * 2048
        std::int16_t slot[kPages];  // -1: not owed here
        Owed() { std::fill(std::begin(slot), std::end(slot), std::int16_t{-1}); }
    };
    static constexpr int kOwedMax = 8;
    Owed owed[kOwedMax];
    PageSet owed_all;  // the pages of the live debts
    // (#92) pass label, size and attachment kind -> passes, bytes loaded + stored; kept only with PS2_HW_ETIME=1 (#283)
    std::map<std::string, std::pair<std::uint64_t, std::uint64_t>> traffic;
    std::uint64_t brk[6] =
        {};  // draw passes ended by: another colour target, a depth attachment change, a blit (upload, region copy, clear copy), another pass (snapshot, page kinds), a submit
    const char *blit_why = "blit";
    std::vector<FrameRec> frame_recs;
    bool records = false;  // (#366) keep frame_recs and gpu_iv: a replay, or a game run with an exit report that reads them. They grow for as long as the run lasts.
    // The pending batch (#91): consecutive primitives with the same state are one draw call. Everything else that records GPU work flushes it first (`flush_batch`).
    struct Batch {
        id<MTLTexture> color = nil, depth = nil, zsrc = nil, tex = nil, htex = nil;  // htex: the texture's hardware-sampler view (#320)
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
        std::uint64_t key = 0;  // PS2_HW_ETIME only (#367): the first variant's PipeKey, and what the batch draws, for its pass's row
        ETime::Load load;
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
        int test = 0;  // AlphaTest of its primitives, and the texel alphas it follows from (#409)
        std::uint32_t texel_min = 0, texel_max = 255;
        int fetch_why = -1;  // the run's first reason for the framebuffer fetch (kFetchWhy), -1 without it; PS2_HW_ETIME only
        bool overwrites = false;  // what its draws write does not depend on what they draw over (draw_metal's overwrites_setup, #303)
        // The cells of its rectangles so far (#359), 64 x 32 GS pixels each, a bit per column and a word per row: their pages passed draw_fast's checks and were marked drawn in
        // this run, and nothing reads that bookkeeping before the run ends. No page is smaller, so the cells hold for every format. Left empty where a page's state can change
        // within the run (run_cover). zseen: every Z page it tested or wrote.
        std::uint32_t cells[64] = {};
        PageSet zseen;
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
        std::uint32_t cur = 0;  // the current slot
        std::uint32_t tid = 0;  // Target::id of the target drawn into the atlas (0: none)
        Target *target = nullptr;  // valid between a draw and the next vblank
        bool slot_valid = false, slot_read = false;  // a slot is current; its palettes were loaded from it
        PageSet dirty;  // pages whose newest contents are in the atlas, not in the target's texture
        std::uint64_t cov[32] = {};  // GS pixels of the current slot written by a draw that overwrote them whole (a row per word, bit x)
        std::uint32_t cov_n = 0;
        std::uint32_t used = 0, used_max = 0;  // slots taken in this epoch, and in the epoch that took most
        bool full = false;  // every row, not one (atlas_make)
        std::uint32_t calm = 0;  // with `full`: epochs in a row that one row would have held
        std::uint64_t epochs = 0, slots = 0, wraps = 0, strips = 0, convs = 0, settles = 0, uncovered = 0, copy_backs = 0, ineligible = 0;
        std::map<std::string, std::uint64_t> why;  // settles by reason
    } atlas;
    // GT4's colour-tile loop as one pass at the scale (#128, the code before before()). The first tile of a run is drawn as usual and recorded; tone_prove() then checks, pixel
    // by pixel with the CPU renderer's sprite rules, that every scene pixel of that tile ends up with each colour channel k = sum over its bytes j of
    // min(255, pal[byte j].k * W[j].k >> 7), clamped (or wrapped) as the scratch sprites' blend does: W[j] is the vertex colour of the scratch sprites that read byte j. The
    // race's loop has W = 0x80 on the diagonal (R' = pal[R].r, G' = pal[G].g, B' = pal[B].b); the License tests mix the three bytes (#247; the result screen's grey replay
    // has the luma weights 0x26, 0x4B, 0x0E in every channel). The tiles after it are only compared with it, event by event (the texture base one page on, the strips moved
    // by that page), and are not drawn: when the run ends, fs_tone does the mix on every target pixel of their pages, and the last tile's palette scratch and CLUT loads are
    // drawn again so that the scratch and the CLUT are left as the loop leaves them. PS2_HW_NO_TONE=1 draws the loop tile by tile.
    // What tone_prove() finds: the scratch, the scene, the first tile's texture base and origin in the scene (GS pixels), and fs_tone's weights: W[j] (r | g << 8 | b << 16) of
    // the scratch sprites that read scene byte j; mix[3] = 1: the sums wrap (COLCLAMP 0).
    struct ToneFound {
        std::uint32_t s_fbp = 0, s_fbw = 0, t_fbp = 0, t_fbw = 0, tbp0 = 0;
        int tx0 = 0, ty0 = 0;
        std::uint32_t mix[4] = {};
    };
    struct Tone : ToneFound {
        bool on = false;
        enum class Phase { Idle, Record, Run } phase = Phase::Idle;
        enum class Kind : std::uint8_t { Scratch, Load, Strip };
        // (#361) No run was open and this setup's primitives cannot open one (tone_scratch_like, registers only): before() leaves tone_take out until the setup is another.
        bool quiet = false;
        std::uint32_t quiet_setup = 0;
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
        std::vector<Item> items;  // the first tile's events: scratch sprites, then CLUT loads from the scratch and strips
        bool strip_seen = false;
        PageSet scratch_pages;  // what the scratch sprites of the first tile write
        std::uint32_t pal[256] = {};  // the palette the scratch sprites read (CT32 values)
        bool pal_known = false;  // a palette load was seen and checked: later ones with its key load the same values
        std::uint64_t pal_key = 0, pal_tex0 = 0, pal_texclut = 0;
        // (#362) The last proofs that held, with all they were made from: the first tile's events and the strips' indices, the only bytes a proof reads from GS memory (their
        // addresses follow from the events). GT4 sends the same loop every frame, so tone_known() compares instead of following every pixel again.
        struct Proof {
            std::vector<Item> items;  // empty: none stored
            std::uint32_t at[2048];
            std::uint8_t index[2048];
            PageSet index_pages;
            ToneFound found;
        };
        std::array<Proof, 4> proofs;
        std::size_t next_proof = 0;  // the one the next new proof replaces
        // tone_prove()'s work, kept for its storage. Per scratch pixel: the texels summed into it, each a GS byte address with the vertex colour that modulated it. n = 0: no
        // sprite wrote it; n < 0: unknown (summed onto a pixel no sprite of the tile wrote, or more than three terms).
        struct Sum {
            int n = 0;
            std::uint32_t a[3] = {}, w[3] = {};
        };
        std::vector<Sum> sums;  // 2048 per page of scratch_pages
        struct Tile {
            std::uint32_t tbp = 0;
            int tx = 0, ty = 0;
        };
        std::size_t pos = 0;  // events of the tile in progress
        bool pre = false;  // the palette load before the tile in progress was taken
        Tile cur;
        std::vector<Tile> tiles;  // complete tiles the pass has yet to do
        std::vector<std::uint8_t> taken;  // by tile index (ty / 32) * fbw + tx / 64: no tile twice in a run
        Target *target = nullptr;  // the scene's colour target, which owns every tile's pages
        PageSet pages;  // the tiles' pages
        std::uint64_t reject_frame = ~0ull;  // a first tile failed the proof in this frame: no other attempt until the next
        id<MTLRenderPipelineState> pso = nil;
        std::uint64_t runs = 0, done = 0, passes = 0, rejects = 0, breaks = 0, replayed = 0, lost = 0, events = 0;
        std::map<std::string, std::uint64_t> why;  // proofs that failed, by reason
    } tone;
    // GT4's light visibility loop as one pass (#409, draw_flares.mm).
    struct Flares {
        static constexpr std::size_t kMaxLights = 100;  // in a pass: setVertexBytes takes 4 KB
        struct Item {
            Cfg c{};
            Vertex v[2]{};
        };
        struct Light {  // the MSL's Light
            std::int32_t x, y;  // the first pixel of its 12 x 12 in the scene
            std::uint32_t tx, ty;  // its texel of the table
            std::uint32_t z, alpha, rgb, pad;  // alpha: what sprite 0 writes | what sprite 1 writes where Z passes << 8; rgb: sprite 7's colour
        };
        bool on = false;
        bool quiet = false;  // no loop was open and this setup's primitives cannot open one, as Tone::quiet
        std::uint32_t quiet_setup = 0;
        std::array<Item, 8> cur;  // the lamp in progress, `pos` sprites of it
        std::size_t pos = 0;
        std::array<Item, 6> last;  // sprites 2-7 of the last whole lamp, not drawn yet
        bool last_held = false;
        Light last_light{};
        Cfg scene{};  // its sprite 1: the scene's target and Z
        std::vector<Light> lights;  // the whole lamps before it: only their texels are left to compute
        id<MTLRenderPipelineState> pso = nil;
        std::uint64_t passes = 0, done = 0, drawn = 0, breaks = 0, lost = 0;
    } flares;
    // GT4's jittered supersampling above 2x (#347, draw_accum.mm): render 1 of a group is drawn, renders 2..N are not and their averaging sprites read render 1 moved.
    struct Accum {
        enum class Take { Draw, Skip };
        enum class Phase { Idle, Await, Skip } phase = Phase::Idle;
        bool on = false;
        std::uint32_t t = ~0u, f = ~0u;  // the scene's buffer and the averaged one (FBP, pages) of the last group
        std::uint32_t first_t = ~0u;  // the buffer whose draws since the last averaging of it (or since vblank) are a render's
        std::uint64_t frame = ~0ull;  // the frame the tracking was last reset in
        std::uint64_t pre[4] = {}, sig[4] = {};  // keys of the draws before the first triangle: of the render being drawn, of the group's render 1
        int npre = 0, nsig = 0, k = 0;
        bool have_k = false;  // a triangle into first_t since the last averaging sprite (its XYOFFSET is ok_x, ok_y)
        int ok_x = 0, ok_y = 0, o1_x = 0, o1_y = 0;
        bool step = false;  // the last draw was an averaging sprite: the next ones of its row (same source, buffer and FIX) are the same step
        std::uint32_t step_src = 0, step_f = 0, step_fix = 0;
        int step_dx = 0, step_dy = 0;  // the step's move, sixteenths of a GS pixel
        int cdx = 0, cdy = 0;  // the primitive being drawn: an averaging sprite's read, in target pixels (DrawUniforms::cdx, cdy when it is a copy)
        // (#361) accum_take answered Draw for a primitive that is no averaging sprite, under this setup (g_setup_generation) in this frame. It reads registers and what is
        // above, which only it changes, and a second call would change nothing: before() leaves it out until the setup or the frame is another.
        bool quiet = false;
        std::uint32_t quiet_setup = 0;
        std::uint64_t quiet_frame = 0;
        std::uint64_t renders = 0, reads = 0, skipped = 0, lost = 0, uncopied = 0;
    } accum;
    std::vector<std::function<void()>> deferred;  // work that records GPU work, in stream order
    BlockSet def_w, def_r, def_cw;  // what the deferred work writes and reads (blocks); def_cw: pages converted into def_cw_tex
    id<MTLTexture> def_cw_tex = nil;
    bool defer_ctx = false;  // preparing a draw whose work will be deferred: conversions into its target are deferred too
    bool to_atlas = false;  // preparing a draw that renders into a slot of the atlas: its attachment is the atlas, not its target's texture
    std::uint64_t brk_calls = 0;
    // PS2_HW_BATCHES=1 (#237): what ended each batch (one draw call), by reason. A primitive whose state differs from the batch counts the first field that differs
    // ("state: first ..."), "state: only ..." when no other one does, and the whole set; any other event that records GPU work counts its own reason.
    std::map<std::string, std::uint64_t> flushes;
    std::vector<std::uint32_t> pair_ends;  // record_batch's groups of a two-variant batch (#237), kept to reuse its storage
    std::mutex rec_mutex;
    std::unordered_map<std::uint64_t, std::vector<std::pair<double, double>>>
        gpu_iv;  // (#95) GPUStartTime / GPUEndTime of each command buffer of a frame, written by completion handlers; the frame's GPU time is their union
    bool async_failed = false;
};

inline Draws *g = nullptr;

// PS2_HW_WAITS=1: every wait of the drawing thread on a command buffer (and on the in-flight semaphore), counted by reason with its wall time (#99).
struct WaitStat {
    std::uint64_t n = 0, ns = 0, own_ns = 0, wb_ns = 0;
    double gpu_ms = 0;
};

inline const bool g_trace_waits = std::getenv("PS2_HW_WAITS") != nullptr;

// PS2_HW_BATCHES=1 (#237): what ends the batches (draw calls) of a game run, printed at exit (Draws::flushes).
inline const bool g_batch_census = std::getenv("PS2_HW_BATCHES") != nullptr;
inline std::map<std::string, WaitStat> g_wait_stats;
inline std::string g_wait_reason;
inline double g_wait_frame_ms = 0;
inline std::uint64_t g_wait_frame_n = 0;
inline std::vector<std::pair<double, std::uint64_t>> g_wait_per_frame;

struct Staged {
    id<MTLBuffer> buf = nil;
    std::size_t off = 0;
    std::uint8_t *ptr = nullptr;
};

using hwpages::page_dims;

template <typename F>
void each_target(F f) {
    Draws &D = *g;
    if (D.all_stale) {
        D.all.clear();
        for (auto &kv : D.colors) D.all.push_back(&kv.second);
        for (auto &kv : D.depths) D.all.push_back(&kv.second);
        D.all_stale = false;
    }
    for (Target *t : D.all) f(*t);
}

// What a write-back is for: a download reads the pages (#84), a state save takes all of GS memory (#88), gs-replay --hw-states compares them with the CPU renderer's memory, and
// Read (#97) gives GS memory the pages a Z24 target owns before something reads them there (the target does not keep the byte above its 24 bits).
enum class Back { Download, State, Compare, Read };

inline std::atomic<std::uint64_t> g_readbacks{0};
// The texture cache (#366), set at each vblank for the speed line.
inline std::atomic<std::uint32_t> g_tex_count{0};
inline std::atomic<std::uint64_t> g_tex_bytes{0};

// kTsrc 5 (#240): a replacement read over its region, the texture decoded from GS memory elsewhere. It reads no target.
constexpr std::uint32_t kTsrcReplace = 5;

// Where a textured draw's texels come from.
struct TexPlan {
    std::uint32_t tsrc = 0;  // the MSL's kTsrc
    Draws::TexEntry *tex = nullptr;  // tsrc 0 and 1
    ViewUniforms view{};
    // plan_clut filled clut[clut_lo, clut_lo + clut_n) (an indexed texture), the only entries the shader reads (texel_of: CSA * 16 + a 4-bit index, or an 8-bit index);
    // otherwise the draw reads no palette and binds zeros.
    bool has_clut = false;
    std::uint32_t clut_lo = 0, clut_n = 0;
    std::uint32_t clut[512];
    __strong id<MTLTexture> srcs[3] = {nil, nil, nil};
    bool clut_drawn = false;
    bool loop = false;  // see Pending
    bool uv_box = false;  // the texture's pages are those its vertices' UVs reach (#98): the next primitive may reach others, so no run starts from it
    bool by_uv = false;  // the plan was decided by the vertices' UVs (the UV box tried, taken or not; read in place because the UVs stay inside the target): no run
    int reads = 0;  // 1: targets; 2: also the target it draws into
    // Copies of the regions of the targets the draw writes that it reads, made in its command buffer before the pass (scaled pixels).
    struct Copy {
        id<MTLTexture> from = nil, to = nil;
        std::uint32_t x = 0, y = 0, w = 0, h = 0;
    };
    std::vector<Copy> copies;
};

struct Rect {
    int x0, y0, x1, y1;
    bool empty() const { return x1 < x0 || y1 < y0; }
    int w() const { return x1 - x0 + 1; }
    int h() const { return y1 - y0 + 1; }
};

// PS2_HW_ETIME=1 (#110): the rectangles of the drawn primitives by frame buffer, in GS pixels (the bounding box: triangles count more than they cover), with how many of them blend,
// sample a texture, test alpha, test Z or test DATE. Tells how much fill the fragment time of a scene buffer is spent on.
// `fetch`: the colour draws that use the framebuffer fetch, by first reason (kFetchWhy, #300): draws and pixels.
struct PxStat {
    std::uint64_t draws = 0, px = 0, abe = 0, tme = 0, ate = 0, zte = 0, date = 0;
    std::uint64_t fetch_draws[9] = {}, fetch_px[9] = {};
};
inline constexpr const char *kFetchWhy[9] = {"DATE", "tsrc 4", "frame mask", "C = Ad", "PABE", "wrap", "CT16", "1 + C", "As/FIX > 0x80"};

inline std::map<std::uint32_t, PxStat> g_px;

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
    // (FBP, texture, CLUT, MMAG, mipmaps: MXL | MMIN << 3 | LCM << 6 | L << 7 | (K & 0xFFF) << 9, #310)
    std::map<std::tuple<std::uint32_t, std::uint64_t, std::uint64_t, std::uint32_t, std::uint32_t>, Area> frame;
    std::size_t files = 0;
};

// Defined in draw_frame.mm.
// (#366) NS_RETURNS_RETAINED on what returns a Metal object: the caller owns the reference and lets it go. Without it the object may be returned autoreleased, and neither the render
// thread's loop nor a headless run has a pool around it, so it would live to the end of the run: about 8 encoders a frame did, 160 bytes each. The same goes for a descriptor or an
// encoder made outside a pool: give it an @autoreleasepool of its own.
id<MTLBuffer> scratch(__strong id<MTLBuffer> &buf, std::size_t bytes) NS_RETURNS_RETAINED;
void add_wait(double ms);
// Blocks until `cb` is done, charged to `what` in the speed line (`why` names it in PS2_HW_ETIME's report); no clock is read when it already is. Returns the ms blocked.
double block_on(id<MTLCommandBuffer> cb, meters::Wait what, const char *why);
void submit(bool wait_done);
void wrote(id<MTLTexture> tex);
Staged stage_alloc(std::size_t bytes, bool flush = true);
// `into`: the target texture the blit writes, which may wait for a read-out of it (#372).
id<MTLBlitCommandEncoder> blit_enc(const char *why = "blit", id<MTLTexture> into = nil) NS_RETURNS_RETAINED;
id<MTLBlitCommandEncoder> upload_enc() NS_RETURNS_RETAINED;
id<MTLComputeCommandEncoder> comp_enc() NS_RETURNS_RETAINED;
id<MTLRenderCommandEncoder> pass_enc(MTLRenderPassDescriptor *pass, NSString *label) NS_RETURNS_RETAINED;
id<MTLRenderCommandEncoder> draw_enc_raw(id<MTLTexture> color, id<MTLTexture> depth) NS_RETURNS_RETAINED;
id<MTLRenderCommandEncoder> draw_enc(id<MTLTexture> color, id<MTLTexture> depth, const char *why) NS_RETURNS_RETAINED;
void wait(id<MTLCommandBuffer> cb, meters::Wait what, const char *why);

// Defined in draw_targets.mm.
std::uint32_t scaled(std::uint32_t n, double s);
Target &target_for(std::unordered_map<std::uint64_t, Target> &map, std::uint64_t key, MTLPixelFormat format, bool depth, std::uint32_t bp, std::uint32_t bw, std::uint32_t psm,
                   std::uint32_t rows, bool z32);
id<MTLDepthStencilState> depth_state(MTLCompareFunction fn, bool write) NS_RETURNS_RETAINED;
void eager_copies();
void bump(const PageSet &pages);
void checkpoint();
// The part of a draw's buffer a draw wrote, in GS pixels of its own layout: what marks a tall view's blocks stale (#318). Without one, the whole of the pages is.
struct DrawnRect {
    std::uint32_t psm, bp, bw, x0, y0, x1, y1;
};
void bump_drawn(const PageSet &pages, const DrawnRect *box);
void drawn(Target &t, const PageSet &pages, const DrawnRect *box = nullptr, bool no_stale = false);
void tall_drawn(const PageSet &pages, const DrawnRect *box);
// (#357) Whether GS memory's page `p` is written from logical page `logical` of its owner `t`: always, except the copies of a tall view it did not draw last.
inline bool newest_copy(const Target &t, std::uint32_t logical, std::uint32_t p) { return !t.tall || logical / kPages == g->copy[p]; }
// The pages of `pages` that hold a stale block (a tall view newer than GS memory) among those the w x h pixels of a texture read at (psm, lvtbp[n], lvtbw[n]), halved for each
// of its levels 0..mxl.
PageSet stale_pages_of(const PageSet &pages, std::uint32_t psm, std::uint32_t w, std::uint32_t h, std::uint32_t mxl, const std::uint32_t *lvtbp, const std::uint32_t *lvtbw);
// (#370) As stale_pages_of, for a target of any size: the pages in which the texture reads a block GS memory may not have (no upload the owner took was the last to write it).
PageSet not_uploaded_pages_of(const PageSet &pages, std::uint32_t psm, std::uint32_t w, std::uint32_t h, std::uint32_t mxl, const std::uint32_t *lvtbp, const std::uint32_t *lvtbw);
// The same for the texels (x0, y0)-(x1, y1) of a texture without mipmaps.
PageSet not_uploaded_pages_in(const PageSet &pages, std::uint32_t psm, std::uint32_t bp, std::uint32_t bw, std::uint32_t x0, std::uint32_t y0, std::uint32_t x1, std::uint32_t y1);
std::uint64_t memory_write(const PageSet &pages, bool owed_done = false);
bool keeps_no_high_byte(const Target *t);
void check_stale(const PageSet &pages, const char *what, const Target *self = nullptr);
void z24_to_memory(const PageSet &pages, bool all = false);
void load_pages(Target &t, const PageSet &all, bool count = true);
void load_rects(Target &t, const PixRect *rects, std::size_t n, id<MTLTexture> with_depth, id<MTLTexture> with_color, bool keep = false);
PageSet upload_to_owners(const PageSet &partial, std::uint32_t dbp, std::uint32_t dbw, std::uint32_t dpsm, std::uint32_t dsax, std::uint32_t dsay, std::uint32_t rrw,
                         std::uint32_t rrh);
void apply_uploads(bool early);
void ensure(Target &t, const PageSet &touched);
std::uint32_t back_at(std::uint32_t x, double s, std::uint32_t size);
std::uint32_t memory_value(bool depth, std::uint32_t psm, std::uint32_t texel);
std::uint32_t write_back(const PageSet &want, Back why);
// (#346) Draws::Owed: put off the write-back of `partial` for a host upload (the pages taken, all of one owner), add a GS memory write's bits to the debts it lands on, settle
// the debts on `pages` (a read of them from GS memory follows), settle those whose copy is done (no wait), end the debts on pages a target draws, and forget them all (memory
// replaced).
PageSet owe_pages(const PageSet &partial, std::uint32_t dbp, std::uint32_t dbw, std::uint32_t dpsm, std::uint32_t dsax, std::uint32_t dsay, std::uint32_t rrw, std::uint32_t rrh);
void owed_write(const PageSet &dst, std::uint32_t dbp, std::uint32_t dbw, std::uint32_t dpsm, std::uint32_t dsax, std::uint32_t dsay, std::uint32_t rrw, std::uint32_t rrh);
void settle_owed(const PageSet &pages, const char *who);
const Draws::Owed *owed_entry(std::uint32_t a, std::uint32_t bytes);
void settle_owed_entries(const std::uint32_t *a, std::uint32_t n, std::uint32_t bytes, const char *who, bool pointers = false);
void settle_owed_rect(std::uint32_t psm, std::uint32_t bp, std::uint32_t bw, std::uint32_t x0, std::uint32_t y0, std::uint32_t x1, std::uint32_t y1);
void settle_owed_done();
void owed_drawn(const PageSet &pages);
void owed_overwritten(const PageSet &pages, bool z24);
void owed_forget();
void drop_targets();
std::uint32_t src_kind(const Target &t);
SrcUniforms src_of(const Target &t);
void source_textures(const SrcUniforms *src, const __strong id<MTLTexture> *tex, __unsafe_unretained id<MTLTexture> out[9]);
void bind_sources(id<MTLRenderCommandEncoder> enc, const SrcUniforms *src, const __strong id<MTLTexture> *tex);
int layout_class(const Target &t);
void held_cover(id<MTLTexture> color, const Rect &r);
void held_release();

// Defined in draw_textures.mm.
std::uint64_t mix(std::uint64_t h, std::uint64_t v);
std::uint32_t expand16(std::uint32_t c, std::uint32_t ta0, std::uint32_t ta1, bool aem);
bool indexed(std::uint32_t psm);
std::uint32_t texture_extent(std::uint32_t log2, int mode, std::uint32_t mn, std::uint32_t mx);
bool mip_supported(const Cfg &c);
// #309 (PS2_HW_AUTOMIP=<n>, off by default): the levels the runtime builds for a bilinear MXL 0 texture (0: none), and n, the most taps along a pixel's major axis (1: trilinear only).
std::uint32_t auto_mip_levels(const Cfg &c);
std::uint32_t automip_option();
// #320: with PS2_HW_AUTOMIP, a generated chain is sampled by the hardware sampler (trilinear, anisotropic) where its wrap is plain REPEAT or CLAMP; PS2_HW_AUTOMIP_HW=0 keeps the manual taps.
bool automip_hw();
Draws::TexEntry *texture_for(const Cfg &c, bool keep_pixels, const std::uint32_t *clut, bool indices = false, bool upload = true);
void evict_textures();
bool checked_run();
std::uint32_t pixel_address(std::uint32_t psm, std::uint32_t bp, std::uint32_t bw, std::uint32_t x, std::uint32_t y);
void seed(Target &t, const PageSet &pages, bool clut);
bool color32();
void note_shown(const DisplayRegs &r);
bool shown(std::uint32_t fbp);
bool reduction(const Cfg &c, const Vertex *v, bool self_read);
bool sprite_point(const Cfg &c);
bool plan_texture(const Cfg &c, Target &color, Target *zt, bool checked, TexPlan &pl, const Vertex *v, int nverts);

// Defined in draw_clut.mm.
void snapshot_clut(int which, bool all);
bool clut_from_tall_views(const Cfg &c);
void before_write(Target &t, const PageSet &pages);
void compact_clut();
void clut_from_state();
bool plan_clut(const Cfg &c, TexPlan &pl, const Target &color, const Target *zt);
std::uint64_t clut_key(std::uint64_t tex0, std::uint64_t texclut);
Draws::ClutPlan clut_plan(std::uint64_t tex0, std::uint64_t texclut);
void clut_addresses(std::uint64_t tex0, std::uint64_t texclut, std::uint32_t (&a)[256]);
void clut_load_impl(std::uint64_t tex0, std::uint64_t texclut);

// Defined in draw_texdump.mm.
TexDump *texdump();
bool texdump_prim(TexDump &T, const State &st, const Vertex *v, int count);
void texdump_vblank(TexDump &T);

// Defined in draw_batch.mm.
void flush_batch(const char *why = "other");
void settle(const char *why);

// Defined in draw_pipelines.mm.
int debug_view();
PipeKey uber_key(int kind);
id<MTLRenderPipelineState> make_pipeline(const PipeKey &k, double *ms, bool *hit);
Draws::Seen &note_key(const PipeKey &k);
id<MTLRenderPipelineState> specialised(Draws::Seen &s, bool block) NS_RETURNS_RETAINED;
void prebuild();

// Defined in draw_accum.mm. Skip: a primitive of a render the group does not draw. An averaging sprite's read is left in Accum::cdx, cdy.
Draws::Accum::Take accum_take(const State &st);
using Accum = Draws::Accum;

// Defined in draw_flares.mm.
void flares_start(Draws &D, MTLCompileOptions *options);
void flares_end(bool drop = false);
bool flares_take(const State &st, const Vertex *v, int count);

// Defined in draw_tone.mm.
void tone_end(bool drop = false);
bool tone_take(const State *st, const Vertex *v, int count, std::uint64_t tex0, std::uint64_t texclut);
// Before any other event: what a loop holds is drawn (the flares' first: their loop ends a tile run when it starts).
inline void loops_end() { flares_end(), tone_end(); }

}  // namespace ps2::gs::hwdraw::detail

namespace ps2::gs::hwdraw {

using namespace detail;

// Defined in draw_frame.mm.
void et_report();

// Defined in draw_atlas.mm.
struct Route {
    bool atlas = false;  // the draw goes into a slot of the scratch atlas
    bool init = false;  // ... the first of an epoch or of a lap of the atlas: the slots start as the scratch's texture is (after its pages are loaded)
    bool strip = false;  // a strip of the loop: the draw, and the conversions of the pages it draws into, wait in the deferred list
    std::int32_t ox = 0, oy = 0;  // the slot's origin in the atlas (scaled pixels)
};
void atlas_init(const Target &t);
void atlas_cover(const Cfg &c, const Rect &r);
Route schedule_pre(const Cfg &c, Target &color, Target *zt, const Rect &r, bool tight, const PageSet &color_pages, const PageSet &z_pages);

// Defined in draw_prim.mm.
void cpu_draw(const State &st, const Vertex *v, int count);
bool z_format_fill(Cfg &c, const Vertex *v, int count, Vertex *out);
bool draw_metal(const Cfg &c, const std::uint32_t *ref_clut, const Vertex *v, int count);
bool draw_fast(const Vertex *v, int count);

// Defined in draw_pipelines.mm.
void write_archive();
NSURL *archive_file_url(bool create_dir);
void write_keys(const char *path);

}  // namespace ps2::gs::hwdraw
