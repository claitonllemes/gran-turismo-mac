// Batches: two-variant primitives drawn group by group (pair_groups, #237), recording a batch into the frame (record_batch), the
// pending batch (flush_batch) and settle. Drawing a primitive is in draw_prim.mm, the colour-tile loop's schedule in draw_atlas.mm.
// Part of hwdraw (draw.hpp); what the draw_*.mm files share is in draw_state.hpp (#261, #293).

#include "draw_state.hpp"

namespace ps2::gs::hwdraw::detail {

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

// The uniforms, pipeline and depth state of one variant, set only where they differ from what the encoder has (#282).
static void bind_variant(id<MTLRenderCommandEncoder> enc, Draws::Bound &k, const DrawUniforms &v, id<MTLRenderPipelineState> pso, id<MTLDepthStencilState> ds, bool known = true) {
    if (!known || std::memcmp(&v, &k.v, sizeof v)) {
        [enc setVertexBytes:&v length:sizeof v atIndex:1];
        [enc setFragmentBytes:&v length:sizeof v atIndex:1];
        k.v = v;
    }
    if (pso != k.pso) [enc setRenderPipelineState:pso], k.pso = pso;
    if (ds && ds != k.ds) [enc setDepthStencilState:ds], k.ds = ds;
}

// Records a batch (#91): its vertices into the frame's arena, one draw call for all its primitives (two-variant batches: two per group, #237). State the encoder already has
// from the batch before is not set again (#282, `Draws::Bound`).
void record_batch(Draws::Batch &b) {
    Draws &D = *g;
    if (D.early_due && !(D.rec_enc && D.rec_color == b.color && D.rec_depth == b.depth)) submit(false);  // a due early commit, where the open pass ends (#298)
    const Staged vs = stage_alloc(b.verts.size() * sizeof(HwVertex));  // may submit: the batch is already out of the way
    std::memcpy(vs.ptr, b.verts.data(), b.verts.size() * sizeof(HwVertex));
    id<MTLRenderCommandEncoder> enc = draw_enc_raw(b.color, b.depth);
    if (D.et.on && D.et.open >= 0 && static_cast<std::size_t>(D.et.open) < D.et.encs[D.slot].size()) D.et.encs[D.slot][static_cast<std::size_t>(D.et.open)].load.add(b.load);
    std::vector<std::uint32_t> &ends = D.pair_ends;
    if (b.two) pair_groups(b, ends);
    const std::uint32_t calls = b.two ? 2 * static_cast<std::uint32_t>(ends.size()) : 1;  // (the early commits of #99 count draw calls)
    D.cur.calls += calls;
    D.since_commit += calls;
    if (g_batch_census && b.two) D.flushes["two-variant batches"] += 1, D.flushes["two-variant primitives"] += b.prims, D.flushes["two-variant groups"] += ends.size();
    Draws::Bound &k = D.bound;
    const bool known = k.valid;
    if (!known) {
        // The same for every batch: once per encoder.
        [enc setDepthClipMode:MTLDepthClipModeClamp];
        [enc setFragmentBuffer:D.tables offset:0 atIndex:3];
        [enc setFragmentSamplerState:D.hw_sampler[0] atIndex:0];  // #320
        [enc setFragmentSamplerState:D.hw_sampler[1] atIndex:1];
        k.valid = true;
    }
    // A slot of the scratch atlas (#90) moves the viewport and the scissor; the viewport keeps the size of the target the draw belongs to.
    const MTLViewport vp{-b.mgx + b.ox, -b.mgy + b.oy, b.vw + 2 * b.mgx, b.vh + 2 * b.mgy, 0.0, 1.0};
    if (!known || std::memcmp(&vp, &k.vp, sizeof vp)) [enc setViewport:vp], k.vp = vp;
    const MTLScissorRect sc{static_cast<NSUInteger>(static_cast<std::int64_t>(b.sc[0]) + b.ox), static_cast<NSUInteger>(static_cast<std::int64_t>(b.sc[1]) + b.oy), b.sc[2],
                            b.sc[3]};
    if (!known || std::memcmp(&sc, &k.sc, sizeof sc)) [enc setScissorRect:sc], k.sc = sc;
    if (vs.buf != k.vbuf) [enc setVertexBuffer:vs.buf offset:vs.off atIndex:0], k.vbuf = vs.buf, k.voff = vs.off;
    else if (vs.off != k.voff) [enc setVertexBufferOffset:vs.off atIndex:0], k.voff = vs.off;
    if (b.zsrc) {
        if (b.zsrc != k.tex[0]) [enc setFragmentTexture:b.zsrc atIndex:0], k.tex[0] = b.zsrc;  // the integer Z32 target, written by the shader (#105)
        wrote(b.zsrc);
    }
    id<MTLTexture> tex = b.tex ? b.tex : D.dummy_tex;
    if (tex != k.tex[1]) [enc setFragmentTexture:tex atIndex:1], k.tex[1] = tex;
    {
        id<MTLTexture> htex = b.htex ? b.htex : D.dummy_h;  // #320
        if (htex != k.tex[11]) [enc setFragmentTexture:htex atIndex:11], k.tex[11] = htex;
    }
    if (!known || std::memcmp(&b.view, &k.view, sizeof b.view)) [enc setFragmentBytes:&b.view length:sizeof b.view atIndex:2], k.view = b.view;
    if (b.has_clut) {
        if (k.clut_slot != 2 || std::memcmp(b.clut, k.clut, sizeof b.clut)) {
            [enc setFragmentBytes:b.clut length:sizeof b.clut atIndex:4];
            std::memcpy(k.clut, b.clut, sizeof b.clut), k.clut_slot = 2;
        }
    } else if (k.clut_slot != 1) {
        [enc setFragmentBuffer:D.no_clut offset:0 atIndex:4], k.clut_slot = 1;
    }
    __unsafe_unretained id<MTLTexture> src[9];
    source_textures(b.view.src, b.srcs, src);
    int lo = 9, hi = -1;
    for (int i = 0; i < 9; ++i)
        if (src[i] != k.tex[2 + i]) lo = std::min(lo, i), hi = i, k.tex[2 + i] = src[i];
    if (hi >= 0) [enc setFragmentTextures:src + lo withRange:NSMakeRange(static_cast<NSUInteger>(2 + lo), static_cast<NSUInteger>(hi - lo + 1))];
    bind_variant(enc, k, b.v, b.pso, b.dstate, known);
    if (!b.two) {
        [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:static_cast<NSUInteger>(b.prims) * b.vcount];
        return;
    }
    // Pass then fail variant (#124), group by group (#237).
    std::uint32_t i0 = 0;
    for (const std::uint32_t i1 : ends) {
        if (i0) bind_variant(enc, k, b.v, b.pso, b.dstate);
        const NSUInteger start = static_cast<NSUInteger>(i0) * b.vcount, count = static_cast<NSUInteger>(i1 - i0) * b.vcount;
        [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:start vertexCount:count];
        bind_variant(enc, k, b.v2, b.pso2, b.dstate2);
        [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:start vertexCount:count];
        i0 = i1;
    }
}

// Records the pending batch, or, when it is a strip of the colour-tile loop, queues it behind the others (#90, step 3). A held conversion (#303) is recorded first, batch or
// not, unless the caller keeps it held.
void flush_batch(const char *why) {
    if (!g || g->recording) return;  // (record_batch's stage_alloc flushes: the batch being recorded is already out of the way)
    if (g->held_tex && !g->keep_held) {
        g->recording = true;  // the batch waits behind it (record_conv's draw_enc and stage_alloc flush)
        held_release();
        g->recording = false;
    }
    if (!g->batch.prims) return;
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
    if (g->et.on) B.load = {};
    B.prims = 0;
    B.verts.clear();
    B.color = B.depth = B.zsrc = B.tex = B.htex = nil;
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
        id<MTLBlitCommandEncoder> blit = blit_enc("atlas copy-back", A.target->tex);
        [blit copyFromTexture:A.tex sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake((A.cur % A.cols) * A.slot_w, (A.cur / A.cols) * A.slot_h, 0)
                   sourceSize:MTLSizeMake(A.slot_w, A.slot_h, 1)
                    toTexture:A.target->tex
             destinationSlice:0
             destinationLevel:0
            destinationOrigin:MTLOriginMake(0, 0, 0)];
        wrote(A.target->tex);
        ++A.copy_backs;
    }
    A.dirty = PageSet{};
}

}  // namespace ps2::gs::hwdraw::detail
