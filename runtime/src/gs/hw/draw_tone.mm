// GT4's colour-tile loop drawn as one pass at the scale (#128).
// Part of hwdraw (draw.hpp); what the draw_*.mm files share is in draw_state.hpp (#261).

#include "draw_state.hpp"

namespace ps2::gs::hwdraw::detail {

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
template <typename F>
void tone_sprite(const Cfg &c, const Vertex *v, F f) {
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
    const Draws::ClutPlan P = clut_plan(tex0, texclut);
    if (P.n != 256) return false;
    std::uint32_t a[256];
    clut_addresses(tex0, texclut, a);
    settle_owed_entries(a, P.n, 4, "colour-tile palette");  // (#346)
    const std::uint8_t *mem = memory();
    bool seen[256] = {};
    for (std::uint32_t i = 0; i < 256; ++i) {
        if (P.slot(i) >= 256 || D.owner[(a[i] >> 13) % kPages]) return false;
        std::uint32_t val;
        std::memcpy(&val, mem + (a[i] & (kMemorySize - 4)), 4);
        if (val != D.tone.pal[P.slot(i)]) return false;
        seen[P.slot(i)] = true;
    }
    for (bool b : seen)
        if (!b) return false;
    return true;
}

// Whether two vertices are the same to the loop's draws, `a` moved by (dx, dy) from `b`: STQ is left out, the loop's sprites take UV.
bool tone_same_vertex(const Vertex &a, const Vertex &b, std::uint32_t dx, std::uint32_t dy) {
    return a.x == b.x + dx && a.y == b.y + dy && a.z == b.z && a.r == b.r && a.g == b.g && a.b == b.b && a.a == b.a && a.u == b.u && a.v == b.v && a.f == b.f;
}

// Whether two recorded events are the same draw or CLUT load. Regs is 64-bit registers only (no padding), all that decode() reads; a load's key is all its plan comes from.
bool tone_same_item(const Tone::Item &a, const Tone::Item &b) {
    if (a.kind != b.kind) return false;
    if (a.kind == Tone::Kind::Load) return a.key == b.key;
    return std::memcmp(&a.regs, &b.regs, sizeof a.regs) == 0 && tone_same_vertex(a.v[0], b.v[0], 0, 0) && tone_same_vertex(a.v[1], b.v[1], 0, 0);
}

// A stored proof made from the recorded events and from the index bytes GS memory holds now (#362): its result is taken. No target may own an index's page, and a debt on an
// index is settled first, as in tone_prove().
bool tone_known() {
    Draws &D = *g;
    Tone &K = D.tone;
    const std::uint8_t *mem = memory();
    for (const Tone::Proof &P : K.proofs) {
        if (P.items.empty() || !std::equal(P.items.begin(), P.items.end(), K.items.begin(), K.items.end(), tone_same_item)) continue;
        bool owned = false;
        P.index_pages.each([&](std::uint32_t p) { owned = owned || D.owner[p]; });
        if (owned) return false;
        if (D.owed_all.intersects(P.index_pages)) settle_owed_entries(P.at, 2048, 1, "colour-tile proof");
        std::uint32_t differ = 0;
        for (std::uint32_t i = 0; i < 2048; ++i) differ |= static_cast<std::uint32_t>(mem[P.at[i]] ^ P.index[i]);
        if (differ) continue;  // the same draws with another index texture
        static_cast<Draws::ToneFound &>(K) = P.found;
        return true;
    }
    return false;
}

// The proof over the first tile's recorded events (see Draws::Tone), stored when it holds. Sets the scene, its tile and the scratch; false (with the reason counted) when the
// tile is not the loop.
bool tone_prove() {
    Draws &D = *g;
    Tone &K = D.tone;
    const auto fail = [&](const char *why) {
        ++K.why[why];
        static const bool log = std::getenv("PS2_HW_TONE_LOG") != nullptr;
        if (log) std::fprintf(stderr, "[hw] colour-tile loop not taken, frame %llu: %s (%zu events)\n", static_cast<unsigned long long>(D.frame), why, K.items.size());
        return false;
    };
    // A scratch pixel's sum, by its GS address (null outside the pages the recorded sprites write).
    std::int16_t slot[kPages];
    std::fill(std::begin(slot), std::end(slot), static_cast<std::int16_t>(-1));
    std::int16_t slots = 0;
    K.scratch_pages.each([&](std::uint32_t p) { slot[p] = slots++; });
    K.sums.assign(static_cast<std::size_t>(slots) * 2048, Tone::Sum{});
    const auto sum_at = [&](std::uint32_t a) -> Tone::Sum * {
        const std::int16_t s = slot[(a >> 13) % kPages];
        return s < 0 ? nullptr : &K.sums[static_cast<std::size_t>(s) * 2048 + ((a >> 2) & 2047u)];
    };
    int wrap = -1;                 // the scratch sprites' COLCLAMP, inverted (-1: no blended sprite yet)
    std::uint32_t mix[3] = {};     // W[j] by scene byte j, from the first strip pixel
    bool mixed = false;
    std::int64_t entry[256];
    std::fill(std::begin(entry), std::end(entry), -1);
    bool loaded = false, strips = false;
    // The one 64 x 32 tile the strips write, from the first pixel, and its pixels written so far (a row per word, bit x).
    int bx0 = 0, by0 = 0;
    std::uint64_t written[32] = {};
    std::uint32_t pixels = 0;
    Tone::Proof &P = K.proofs[K.next_proof];
    P.items.clear(), P.index_pages = PageSet{};
    const std::uint8_t *mem = memory();
    bool first = true;
    for (const Tone::Item &it : K.items) {
        const Cfg &c = it.c;
        if (it.kind == Tone::Kind::Load) {
            const std::uint32_t cpsm = static_cast<std::uint32_t>(it.tex0 >> 51) & 0xFu;
            if (cpsm != 0 && cpsm != PSMCT32) return fail("a CLUT load from the scratch that is not CT32");
            const Draws::ClutPlan L = clut_plan(it.tex0, it.texclut);
            if (L.n != 256) return fail("a CLUT load from the scratch that is not 256 entries");
            std::uint32_t a[256];
            clut_addresses(it.tex0, it.texclut, a);
            for (std::uint32_t i = 0; i < 256; ++i) {
                if (L.slot(i) >= 256) return fail("a CLUT load from the scratch past entry 255");
                entry[L.slot(i)] = a[i];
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
                Tone::Sum *e = sum_at(pixel_address(PSMCT32, K.s_fbp, K.s_fbw, static_cast<std::uint32_t>(x), static_cast<std::uint32_t>(y)));
                if (!e) return;  // not reached: scratch_pages has every pixel of the sprites (the strips would find no sum there)
                if (!c.abe) e->n = 1, e->a[0] = a, e->w[0] = col;
                else if (e->n <= 0 || e->n == 3) e->n = -1;
                else e->a[e->n] = a, e->w[e->n] = col, ++e->n;
            });
            continue;
        }
        // A strip.
        if (!loaded) return fail("a strip before a CLUT load from the scratch");
        if (!strips) K.t_fbp = c.fbp, K.t_fbw = c.fbw, strips = true;
        if (c.fbp != K.t_fbp || c.fbw != K.t_fbw || c.fpsm != PSMCT24 || (c.fbmsk & 0xFFFFFFu) || c.abe || c.tfx != 1)
            return fail("a strip that is not a CT24 decal into the scene");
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
            // (#346, #358) The strips' indices are all the proof reads from GS memory: only a debt on one of them is settled.
            if (D.owed_all.test((a >> 13) % kPages)) settle_owed_entries(&a, 1, 1, "colour-tile proof");
            const std::uint32_t raw = mem[a & (kMemorySize - 1)];
            if (entry[raw] < 0) {
                bad = true, why = "a strip index with no CLUT entry from the scratch";
                return;
            }
            const Tone::Sum *e = sum_at(static_cast<std::uint32_t>(entry[raw]));
            const std::uint32_t at = pixel_address(PSMCT32, K.t_fbp, K.t_fbw, static_cast<std::uint32_t>(x), static_cast<std::uint32_t>(y));
            // The entry must sum the pixel's own three colour bytes, each once, with the weights every other pixel of the tile has.
            std::uint32_t wt[3] = {};
            bool seen[3] = {};
            if (!e || e->n != 3) bad = true;
            for (int i = 0; i < 3 && !bad; ++i) {
                const std::int64_t j = static_cast<std::int64_t>(e->a[i]) - static_cast<std::int64_t>(at);
                if (j < 0 || j > 2 || seen[j]) bad = true;
                else seen[j] = true, wt[j] = e->w[i];
            }
            if (bad) {
                why = "a scene pixel that is not a sum of its own three colour bytes";
                return;
            }
            if (!mixed) std::copy(wt, wt + 3, mix), mixed = true;
            else if (!std::equal(wt, wt + 3, mix)) bad = true, why = "scene pixels mixed with different weights";
            if (bad) return;
            if (!pixels) bx0 = x & ~63, by0 = y & ~31;
            const std::uint64_t bit = 1ull << (x & 63);
            if ((x & ~63) != bx0 || (y & ~31) != by0) bad = true, why = "the strips do not cover one 64 x 32 tile";
            else if (written[y & 31] & bit) bad = true, why = "a scene pixel written twice";
            if (bad) return;
            written[y & 31] |= bit;
            P.at[pixels] = a & (kMemorySize - 1), P.index[pixels] = static_cast<std::uint8_t>(raw), P.index_pages.set(a >> 13), ++pixels;
        });
        if (bad) return fail(why);
    }
    if (!strips) return fail("no strip");
    if (pixels != 2048) return fail("the strips do not cover one 64 x 32 tile");
    if (K.t_fbw == 0) return fail("a scene of width 0");
    const PageSet tile = hwpages::pages_of(PSMCT32, K.t_fbp, K.t_fbw, static_cast<std::uint32_t>(bx0), static_cast<std::uint32_t>(by0), static_cast<std::uint32_t>(bx0 + 63),
                                           static_cast<std::uint32_t>(by0 + 31));
    if (tile.intersects(K.scratch_pages)) return fail("the scratch in the scene's pages");
    if (wrap < 0) return fail("no blended scratch sprite");
    K.tx0 = bx0, K.ty0 = by0;
    std::copy(mix, mix + 3, K.mix), K.mix[3] = static_cast<std::uint32_t>(wrap);
    P.items = K.items, P.found = K, K.next_proof = (K.next_proof + 1) % K.proofs.size();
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
    return tone_same_vertex(v[0], it.v[0], dx, dy) && tone_same_vertex(v[1], it.v[1], dx, dy);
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
    struct Box {
        int x0, y0, x1, y1;
    };  // inclusive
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
    id<MTLRenderCommandEncoder> enc = draw_enc(t.tex, nil, "tone");
    [enc setViewport:MTLViewport{0.0, 0.0, double(t.tex.width), double(t.tex.height), 0.0, 1.0}];
    [enc setRenderPipelineState:K.pso];
    [enc setFragmentBytes:K.pal length:sizeof K.pal atIndex:1];
    [enc setFragmentBytes:K.mix length:sizeof K.mix atIndex:2];
    for (const Box &b : boxes) {
        // Target pixel X belongs to GS pixel floor((X + 0.5) / scale), as in load_pages.
        const auto lo_px = [](int v, double s) { return static_cast<std::uint32_t>(std::max(0.0, std::ceil(v * s - 0.5))); };
        const std::uint32_t X0 = lo_px(b.x0, sx), Y0 = lo_px(b.y0, sy);
        const std::uint32_t X1 = std::min<std::uint32_t>(lo_px(b.x1 + 1, sx), static_cast<std::uint32_t>(t.tex.width)),
                            Y1 = std::min<std::uint32_t>(lo_px(b.y1 + 1, sy), static_cast<std::uint32_t>(t.tex.height));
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
void tone_end(bool drop) {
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
    if (st && (!K.on || (K.phase == Tone::Phase::Idle && !tone_scratch_like(*st)))) {
        K.quiet = true, K.quiet_setup = g_setup_generation;
        return false;
    }
    if (!K.on) return false;
    if (K.phase == Tone::Phase::Idle) {
        if (!st || K.reject_frame == D.frame || count != 2) return false;
        if (checked_run() || D.options.check_targets || D.options.pipelines == Options::Pipelines::Compare) return false;
        // The palette the scratch sprites read: 256 CT32 values in the CLUT.
        if (D.clut_not32 & 0xFFFFu) return false;
        if (D.clut_ptrs & 0xFFFFu)
            for (std::uint32_t i = 0; i < 256; ++i)
                if (D.clut[i].src >= 0) return false;
        std::memcpy(K.pal, D.clut_values, sizeof K.pal);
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
            const Draws::ClutPlan P = clut_plan(tex0, texclut);
            scratch_load = P.pages.any() && !P.pages.without(K.scratch_pages).any();
        }
        if (K.strip_seen && (scratch || (!st && !scratch_load))) {
            if (!tone_known() && !tone_prove()) {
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
                    K.scratch_pages |= hwpages::pages_of(PSMCT32, it.c.fbp, it.c.fbw, static_cast<std::uint32_t>(x0), static_cast<std::uint32_t>(y0),
                                                         static_cast<std::uint32_t>(x1), static_cast<std::uint32_t>(y1));
                }
            } else {
                if (!scratch_load) {  // a palette load among the scratch sprites
                    K.phase = Tone::Phase::Idle;
                    return false;
                }
                it.kind = Tone::Kind::Load, it.tex0 = tex0, it.texclut = texclut, it.key = clut_key(tex0, texclut);
            }
            K.items.push_back(it);
            return false;
        }
    }
    // A run: between tiles a palette load, then the pattern's events one by one.
    ++K.events;
    if (K.pos == 0) {
        if (!st) {
            if (!K.pre && (K.pal_known ? clut_key(tex0, texclut) == K.pal_key : tone_pal_check(tex0, texclut))) {
                if (!K.pal_known) K.pal_known = true, K.pal_key = clut_key(tex0, texclut), K.pal_tex0 = tex0, K.pal_texclut = texclut;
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
        const bool ok = st ? tone_match(it, *st, v, count, K.cur) : it.kind == Tone::Kind::Load && clut_key(tex0, texclut) == it.key;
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

}  // namespace ps2::gs::hwdraw::detail
