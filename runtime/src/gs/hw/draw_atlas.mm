// The schedule of the colour-tile loop (#90, step 3): the scratch target's tiles drawn into slots of one atlas, the loop's strips
// deferred behind them (Route, schedule_pre), and the atlas itself (atlas_make, atlas_init, atlas_advance, atlas_cover).
// Part of hwdraw (draw.hpp); what the draw_*.mm files share is in draw_state.hpp (#261, #293).

#include "draw_state.hpp"

namespace ps2::gs::hwdraw {

constexpr std::uint32_t kAtlasCols = 16, kAtlasRows = 10;  // 160 slots: a progressive frame has 140 tiles
constexpr std::uint32_t kCalmEpochs = 600;                 // epochs in a row that need one row only before a full atlas goes back to it

// The atlas has one row while the tone pass (#128) takes the loop: only the first and last tiles of a run are drawn then, 2 slots a frame, and every pass on the atlas loads and
// stores all of it (#367). It has every row when the pass is off, and from the epoch after one that needed more than a row (the pass declined the loop).
bool atlas_make() {
    Draws &D = *g;
    Draws::Atlas &A = D.atlas;
    if (A.tex) return true;
    A.cols = kAtlasCols, A.rows = A.full || !D.tone.on ? kAtlasRows : 1;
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

// Every slot starts as the scratch's texture is: what a tile's draws leave alone (the scratch's alpha, which GT4 masks) is the same for every tile. One draw over the whole atlas,
// recorded into the pass the tiles' draws go to (no pass of its own), instead of a blit of a copy per slot (#302: 160 copies took ~0.6 ms of GPU a frame at 2.5x).
void atlas_init(const Target &t) {
    Draws &D = *g;
    Draws::Atlas &A = D.atlas;
    if (D.atlas_fill_pso) {
        const std::uint32_t w = A.cols * A.slot_w, h = A.rows * A.slot_h, slot[2] = {A.slot_w, A.slot_h};
        id<MTLRenderCommandEncoder> enc = draw_enc(A.tex, nil, "atlas init");
        [enc setViewport:MTLViewport{0.0, 0.0, static_cast<double>(w), static_cast<double>(h), 0.0, 1.0}];
        [enc setScissorRect:MTLScissorRect{0, 0, w, h}];
        [enc setRenderPipelineState:D.atlas_fill_pso];
        [enc setFragmentTexture:t.tex atIndex:0];
        [enc setFragmentBytes:slot length:sizeof slot atIndex:0];
        [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
        return;
    }
    id<MTLBlitCommandEncoder> blit = blit_enc("atlas init");
    for (std::uint32_t i = 0; i < A.cols * A.rows; ++i)
        [blit copyFromTexture:t.tex sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(0, 0, 0) sourceSize:MTLSizeMake(A.slot_w, A.slot_h, 1) toTexture:A.tex destinationSlice:0
             destinationLevel:0
            destinationOrigin:MTLOriginMake((i % A.cols) * A.slot_w, (i / A.cols) * A.slot_h, 0)];
}

// Palettes still live in the atlas are copied out: every slot is about to be written over (an epoch or a lap begins).
static void atlas_keep_palettes() {
    Draws &D = *g;
    const std::size_t n = D.clut_srcs.size();
    for (std::size_t i = 0; i < n; ++i) {
        if (D.clut_srcs[i].tex != D.atlas.tex) continue;
        bool live = false;
        for (const Draws::ClutEntry &e : D.clut) live = live || e.src == static_cast<int>(i);
        if (live) snapshot_clut(static_cast<int>(i), false);
    }
}

// The size the next epoch needs, from the slots the last one used (atlas_make).
static void atlas_resize() {
    Draws &D = *g;
    Draws::Atlas &A = D.atlas;
    if (A.used > kAtlasCols) A.full = true, A.calm = 0;
    else if (A.full && ++A.calm >= kCalmEpochs) A.full = false;
    if (!D.tone.on || A.full == (A.rows > 1)) return;
    A.tex = nil;
    atlas_make();
}

// The next slot. True: a lap of the atlas began. The strips waiting for its slots are recorded, and the atlas is to be filled from the scratch again (which holds the last tile
// then, as the GS's does), so that a lap starts as an epoch does.
bool atlas_advance() {
    Draws::Atlas &A = g->atlas;
    const std::uint32_t next = A.slot_valid ? (A.cur + 1) % (A.cols * A.rows) : 0;
    const bool lap = A.slot_valid && next == 0;
    if (lap) {
        ++A.wraps;
        settle("wrap");
        atlas_keep_palettes();
    }
    A.cur = next;
    ++A.slots;
    A.used_max = std::max(A.used_max, ++A.used);
    A.slot_valid = true, A.slot_read = false;
    std::memset(A.cov, 0, sizeof A.cov);
    A.cov_n = 0;
    return lap;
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
    const std::uint32_t rx0 = static_cast<std::uint32_t>(r.x0), ry0 = static_cast<std::uint32_t>(r.y0), rx1 = static_cast<std::uint32_t>(r.x1),
                        ry1 = static_cast<std::uint32_t>(r.y1);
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
                            rd = e.src >= 0 && D.clut_srcs[static_cast<std::size_t>(e.src)].tex != A.tex && D.clut_srcs[static_cast<std::size_t>(e.src)].kind != 7 &&
                                 D.def_w.any_run(e.v >> 8, 1);
                        }
                }
                if (rd) why = "read of deferred";
            }
        }
        if (!why && A.dirty.any()) {
            const PageSet tp = c.tme ? hwpages::pages_of(c.tpsm, c.tbp, c.tbw, 0, 0, tw - 1, th - 1) : PageSet{};
            if (scratch ? tp.intersects(A.dirty) : (color_pages.intersects(A.dirty) || (zt && !c.zmsk && z_pages.intersects(A.dirty)) || tp.intersects(A.dirty)))
                why = "scratch pages";
        }
        if (why) settle(why);
    }
    // The palette scratch: a small CT32 target, only its colour written, that is drawn over while palettes loaded from it are live (it was snapshotted before, every few draws).
    const bool eligible = A.enabled && tight && !rt.strip && z_ok && c.fpsm == PSMCT32 && (c.fbmsk >> 24) == 0xFFu && !c.fba && !c.date && c.scanmsk < 2 && !(c.tme && c.mxl) &&
                          r.x0 >= 0 && r.y0 >= 0 && r.x1 <= 63 && r.y1 <= 31;
    if (eligible && (scratch || color.clut_reads >= 8) && atlas_make()) {
        if (!scratch) {
            if (A.tid && A.dirty.any()) settle("scratch switch");
            A.tid = color.id, A.target = &color, A.slot_valid = false;
            rt.init = true;
            ++A.epochs;
            atlas_keep_palettes();
            atlas_resize();
            A.used = 0;
        }
        if ((!A.slot_valid || A.slot_read) && atlas_advance()) rt.init = true;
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

}  // namespace ps2::gs::hwdraw
