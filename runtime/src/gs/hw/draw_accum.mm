// GT4's jittered supersampling at the internal scale (#347): one render of N, read N times at the jitter offsets.
//
// On the prize-car and showroom screens GT4 renders its 3D scene into a buffer T several times a frame, each time with XYOFFSET moved by a fraction of a pixel, and averages
// the renders into another buffer F with a running mean: sprites that read T in place and blend (Cs - Cd) * FIX + Cd with FIX = 0x80 / k for render k (0x80, 0x40, 0x2A,
// 0x20). A render is: a copy of the backdrop into T, a Z clear, the scene's triangles. Above 1x each render costs its fill at the scale, and the scene's renders are most of
// the GS work of those screens (car-1 entry at 3.25x: 7.2 ms of fragment work against 3.9 with the scene left out).
//
// Above 2x (game runs only) render 1 of a group is drawn, renders 2..N are not, and the sprite that averages render k reads render 1 moved by the difference of the two
// XYOFFSETs (render k at GS pixel x is render 1 at x + o_k - o_1), rounded to whole target pixels: the sprite is a 1:1 in-place copy (kFlagCopy) and reads the source
// that many target pixels away (DrawUniforms::cdx, cdy; a read past the target's edge takes the edge pixel). What changes against the GS: the backdrop, which the GS draws
// unmoved in every render, is averaged over the moved reads too (a blur of under half a GS pixel), the jitter is kept to the nearest target pixel, and geometry finer than a
// target pixel is sampled once, not N times. Checked runs and 1x never take it.
//
// The stream is followed with raw registers only (no decode per primitive). The group's renders are known by their first draw into T: render k + 1 starts with one of the
// draws render 1 made before its first triangle (the backdrop copy; keyed by TEX0, primitive type, FRAME's mask and TEST). Anything else after an averaging sprite (another
// draw into T, a draw elsewhere) ends the group and draws as usual; the decision is made at a render's first draw, before anything of it is skipped.

#include "draw_state.hpp"

namespace ps2::gs::hwdraw::detail {

namespace {

struct Raw {
    std::uint32_t type, fbp, tbp;
    bool abe, tme, fst;
    std::uint64_t alpha, key;
    int ofx, ofy;
    int w, h;  // FRAME's width in pixels, the scissor's bottom + 1
};

Raw raw(const State &st) {
    std::uint64_t attr = st.prim;
    if (!(st.prmodecont & 1u)) attr = (st.prim & 7u) | (st.prmode & ~7ull);
    const Context &c = st.ctx[(attr >> 9) & 1u];
    Raw r;
    r.type = static_cast<std::uint32_t>(st.prim) & 7u;
    r.abe = attr & 0x40u, r.tme = attr & 0x10u, r.fst = attr & 0x100u;
    r.fbp = static_cast<std::uint32_t>(c.frame) & 0x1FFu;
    r.tbp = static_cast<std::uint32_t>(c.tex0) & 0x3FFFu;
    r.alpha = c.alpha;
    // What tells one draw of a render from another: TEX0 (TBP0, TBW, PSM, TW, TH) when textured, the primitive type, FRAME's mask, TEST.
    r.key = ((r.tme ? c.tex0 & 0x3FFFFFFFFull : 0ull) | static_cast<std::uint64_t>(r.type) << 34 | (r.tme ? 1ull : 0ull) << 37) ^ (c.frame >> 32) * 0x9E3779B97F4A7C15ull ^
            c.test * 0xC2B2AE3D27D4EB4Full;
    r.ofx = static_cast<int>(c.xyoffset & 0xFFFFu), r.ofy = static_cast<int>((c.xyoffset >> 32) & 0xFFFFu);
    r.w = static_cast<int>((c.frame >> 16) & 0x3Fu) * 64, r.h = static_cast<int>((c.scissor >> 48) & 0x7FFu) + 1;
    return r;
}

// The averaging sprite: reads a target in place (its base on a page) and blends (Cs - Cd) * FIX + Cd into another buffer.
bool averaging(const Raw &r) {
    return r.type == 6 && r.abe && r.tme && r.fst && (r.alpha & 0xFFu) == (0u | 1u << 2 | 2u << 4 | 1u << 6) && (r.tbp & 31u) == 0 && r.tbp / 32u != r.fbp;
}

}  // namespace

Accum::Take accum_take(const State &st) {
    Accum &A = g->accum;
    A.quiet = false;
    const auto quiet = [&] {
        A.quiet = true, A.quiet_setup = g_setup_generation, A.quiet_frame = g->frame_no;
        return Accum::Take::Draw;
    };
    if (!A.on) return quiet();
    A.cdx = A.cdy = 0;
    const Raw r = raw(st);
    if (A.frame != g->frame_no) {
        // A render never spans a vblank: the next one starts here, in the group's buffer once one is known (GT4 ends its frame averaging another buffer).
        if (A.phase == Accum::Phase::Skip) ++A.lost;
        A.frame = g->frame_no, A.npre = 0, A.have_k = false, A.phase = Accum::Phase::Idle;
        if (A.t != ~0u) A.first_t = A.t;
    }
    if (averaging(r)) {
        const std::uint32_t src = r.tbp / 32u;
        const std::uint32_t fix = static_cast<std::uint32_t>(r.alpha >> 32) & 0xFFu;
        // The step's move, sixteenths of a GS pixel, as whole target pixels for the copy's read (render 1's pixel nearest to where render k had it).
        const auto move = [&](int dx, int dy) {
            A.cdx = static_cast<int>(std::lround(dx * g->options.scale_x / 16.0)), A.cdy = static_cast<int>(std::lround(dy * g->options.scale_y / 16.0));
            return Accum::Take::Draw;
        };
        // An averaging step is a row of sprites (GT4: ten strips of 64 pixels); the ones after the first follow it.
        if (A.step && src == A.step_src && r.fbp == A.step_f && fix == A.step_fix) return move(A.step_dx, A.step_dy);
        A.step = true, A.step_src = src, A.step_f = r.fbp, A.step_fix = fix, A.step_dx = A.step_dy = 0;
        if (A.phase == Accum::Phase::Skip && src == A.t && r.fbp == A.f && fix == 0x80u / static_cast<std::uint32_t>(A.k + 1)) {
            // Render k + 1 of the group was not drawn: read render 1 where render k + 1 would have had it.
            ++A.k, ++A.reads;
            if (A.have_k) A.step_dx = A.ok_x - A.o1_x, A.step_dy = A.ok_y - A.o1_y;
            A.phase = Accum::Phase::Await;
        } else if (fix == 0x80u) {
            // Render 1 of a group, if what comes next repeats it (no scene in render 1: nothing to save).
            A.phase = A.npre && A.first_t == src && A.have_k ? Accum::Phase::Await : Accum::Phase::Idle;
            if (A.phase == Accum::Phase::Await) {
                A.t = src, A.f = r.fbp, A.k = 1, A.nsig = A.npre;
                std::copy(A.pre, A.pre + A.npre, A.sig);
                A.o1_x = A.ok_x, A.o1_y = A.ok_y;
            }
        } else {
            // Averaging a render the GS drew (a FIX we did not expect after one), or one we skipped and that is averaged some other way (should not happen).
            if (A.phase == Accum::Phase::Skip) ++A.lost;
            A.phase = Accum::Phase::Idle;
        }
        // What the next render starts with, and its offset, are counted from here: in the group's buffer once one is known (an averaging of another buffer leaves it).
        if (A.t == ~0u || src == A.t) A.npre = 0, A.first_t = src, A.have_k = false;
        return move(A.step_dx, A.step_dy);
    }
    A.step = false;
    if (r.fbp == A.first_t) {
        if (A.phase == Accum::Phase::Await) {
            A.phase = std::find(A.sig, A.sig + A.nsig, r.key) != A.sig + A.nsig ? Accum::Phase::Skip : Accum::Phase::Idle;
            if (A.phase == Accum::Phase::Skip) ++A.renders;
        }
        if (!A.have_k && A.npre < 4 && std::find(A.pre, A.pre + A.npre, r.key) == A.pre + A.npre) A.pre[A.npre++] = r.key;
        if (r.type >= 3 && r.type <= 5) A.ok_x = r.ofx, A.ok_y = r.ofy, A.have_k = true;
        if (A.phase == Accum::Phase::Skip) {
            ++A.skipped;
            return Accum::Take::Skip;
        }
        return quiet();
    }
    if (A.phase == Accum::Phase::Skip) ++A.lost;
    A.phase = Accum::Phase::Idle;
    return quiet();
}

}  // namespace ps2::gs::hwdraw::detail
