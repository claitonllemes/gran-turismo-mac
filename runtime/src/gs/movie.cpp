// Implementation of movie-field detection (interface in movie.hpp, #154): recognises the per-vsync field upload plus 1:1 copy at the draw,
// tracks which cells of GS memory were freshly uploaded, and keeps the last fields for the presenter to weave and deinterlace.

#include "movie.hpp"

#include <algorithm>
#include <array>
#include <cmath>
#include <cstring>

namespace ps2::gs::movie {

namespace {

// Host uploads per destination (base block, width, format): which 8x8 cells of its first 1024x1024 pixels were written since a movie field
// last took them. A movie field needs every cell it reads freshly uploaded, so GS memory holds what it shows (no drawn target owns it then).
struct Uploads {
    bool used = false, any = false;  // `any`: a cell is marked
    std::uint32_t bp = 0, bw = 0, psm = 0;
    std::uint32_t rows = 0;          // the rows uploaded reach this far (its pages are the ones a draw can overwrite)
    std::uint64_t last = 0;          // use order, for replacement
    std::array<std::uint64_t, 128 * 128 / 64> cells{};
    void clear() {
        if (any) cells.fill(0);
        any = false;
    }
    bool all(std::uint32_t cx0, std::uint32_t cy0, std::uint32_t cx1, std::uint32_t cy1) const {
        for (std::uint32_t cy = cy0; cy <= cy1; ++cy)
            for (std::uint32_t cx = cx0; cx <= cx1; ++cx) {
                const std::uint32_t i = cy * 128 + cx;
                if (!((cells[i / 64] >> (i % 64)) & 1u)) return false;
            }
        return true;
    }
};

// A field buffer a movie field is being drawn into (or was, until it is shown).
struct Buffer {
    bool used = false, complete = false;
    std::uint32_t fbp = 0, fbw = 0, psm = 0;  // FRAME: page, width in 64-pixel units, format
    std::uint32_t pages0 = 0, pages1 = 0;     // the pages the field covers, [pages0, pages1)
    std::uint64_t period = 0;                 // the vblank period it was drawn in
    std::uint64_t tex0 = 0;
    double a = 0, b = 0, c = 0, d = 0;      // texel = (a x + b, c y + d) at GS pixel (x, y)
    std::uint32_t sx0 = 0, sx1 = 0, sy0 = 0, sy1 = 0;  // the scissor it fills (inclusive)
    float x0 = 0, x1 = 0, y0 = 0, y1 = 0;              // the union of the primitives' bounding boxes
    double area = 0;                                   // and the sum of their areas
    std::uint32_t w = 0, h = 0;                        // the snapshot: buffer pixels [0, w) x [0, h)
    std::vector<std::uint32_t> px;
    std::uint64_t serial = 0;
    int parity = -1;
};

struct Hist {
    Field f;
    std::vector<std::uint32_t> px;
};

std::array<Uploads, 4> g_up;
std::array<Buffer, 4> g_buf;
std::array<Hist, 4> g_hist;  // ring, g_hist_n valid, newest at g_hist_at
int g_hist_n = 0, g_hist_at = 0;
std::uint64_t g_period = 0, g_serial = 0, g_use = 0;
Stats g_stats;
// What draw() decides for a primitive that cannot be a movie copy depends only on the setup registers (g_setup_generation) and on which buffers and
// uploads are live; written() then has nothing left to cancel. After such a primitive, the next one under the same setup and the same live set does
// the same (nothing), so it returns at once. g_epoch counts the events that make a buffer or an upload live (the only ones written() reacts to).
std::uint64_t g_epoch = 1;
std::uint32_t g_idle_generation = 0;
std::uint64_t g_idle_epoch = 0;

std::uint32_t pages_for(std::uint32_t psm, std::uint32_t bw, std::uint32_t rows) {
    const std::uint32_t ph = (psm == PSMCT16 || psm == PSMCT16S || psm == PSMZ16 || psm == PSMZ16S) ? 64u : 32u;
    return std::max(1u, bw) * ((rows + ph - 1) / ph);
}

bool overlaps(std::uint32_t a0, std::uint32_t a1, std::uint32_t b0, std::uint32_t b1) { return a0 < b1 && b0 < a1; }

void cancel(Buffer &b) {
    if (b.used && b.complete) ++g_stats.cancelled;
    b.used = b.complete = false;
}

// Colour (or memory) written over pages [p0, p1): movie buffers there are cancelled, uploads there no longer count.
void written(std::uint32_t p0, std::uint32_t p1, std::uint32_t except_fbp = ~0u) {
    for (Buffer &b : g_buf)
        if (b.used && b.fbp != except_fbp && overlaps(p0, p1, b.pages0, b.pages1)) cancel(b);
    for (Uploads &u : g_up)
        if (u.any && overlaps(p0, p1, u.bp / 32, u.bp / 32 + pages_for(u.psm, u.bw, u.rows) + 1)) u.clear();
}

Uploads *uploads(std::uint32_t bp, std::uint32_t bw, std::uint32_t psm, bool make) {
    Uploads *oldest = &g_up[0];
    for (Uploads &u : g_up) {
        if (u.used && u.bp == bp && u.bw == bw && u.psm == psm) {
            u.last = ++g_use;
            return &u;
        }
        if (!u.used || (oldest->used && u.last < oldest->last)) oldest = &u;
    }
    if (!make) return nullptr;
    *oldest = Uploads{};
    oldest->used = true, oldest->bp = bp, oldest->bw = bw, oldest->psm = psm, oldest->last = ++g_use;
    return oldest;
}

std::uint32_t wrap_coord(int t, std::uint32_t wm, std::uint32_t size, std::uint32_t lo, std::uint32_t hi) {
    switch (wm) {
    case 0: return static_cast<std::uint32_t>(t) & (size - 1);
    case 1: return static_cast<std::uint32_t>(std::clamp(t, 0, static_cast<int>(size) - 1));
    default: return static_cast<std::uint32_t>(std::clamp(t, static_cast<int>(lo), static_cast<int>(hi)));
    }
}

// The 1x picture of the copy over the snapshot rectangle, from GS memory. False when a texel would not leave the colour as it is (blend with As
// other than 0x80).
bool snapshot(Buffer &b, const Context &c, bool blend) {
    const std::uint64_t tex0 = c.tex0;
    const std::uint32_t tbp = static_cast<std::uint32_t>(tex0) & 0x3FFFu, tbw = static_cast<std::uint32_t>(tex0 >> 14) & 0x3Fu;
    const std::uint32_t tpsm = static_cast<std::uint32_t>(tex0 >> 20) & 0x3Fu;
    const std::uint32_t tw = 1u << std::min<std::uint32_t>(10, static_cast<std::uint32_t>(tex0 >> 26) & 0xFu);
    const std::uint32_t th = 1u << std::min<std::uint32_t>(10, static_cast<std::uint32_t>(tex0 >> 30) & 0xFu);
    const bool tcc = (tex0 >> 34) & 1u;
    const std::uint32_t wms = static_cast<std::uint32_t>(c.clamp) & 3u, wmt = static_cast<std::uint32_t>(c.clamp >> 2) & 3u;
    const std::uint32_t minu = static_cast<std::uint32_t>(c.clamp >> 4) & 0x3FFu, maxu = static_cast<std::uint32_t>(c.clamp >> 14) & 0x3FFu;
    const std::uint32_t minv = static_cast<std::uint32_t>(c.clamp >> 24) & 0x3FFu, maxv = static_cast<std::uint32_t>(c.clamp >> 34) & 0x3FFu;
    // The scissor plus the row below it: GT4 draws the opening movie with its scissor one row short of the field (rows 0-222 of 224); the last row
    // of the field is taken from the texture as the copy would draw it.
    b.w = b.sx1 + 1;
    b.h = b.sy1 + 2;
    b.px.resize(static_cast<std::size_t>(b.w) * b.h);
    for (std::uint32_t y = 0; y < b.h; ++y) {
        const std::uint32_t v = wrap_coord(static_cast<int>(std::floor(b.c * y + b.d)), wmt, th, minv, maxv);
        std::uint32_t *row = &b.px[static_cast<std::size_t>(y) * b.w];
        for (std::uint32_t x = 0; x < b.w; ++x) {
            const std::uint32_t u = wrap_coord(static_cast<int>(std::floor(b.a * x + b.b)), wms, tw, minu, maxu);
            const std::uint32_t t = read_pixel(tpsm, tbp, tbw, u, v);
            if (blend && tcc && (tpsm == PSMCT24 || (t >> 24) != 0x80u)) return false;
            row[x] = t | 0xFF000000u;
        }
    }
    ++g_stats.snapshots;
    return true;
}

}  // namespace

void draw(const State &s, int needed) {
    if (g_setup_generation == g_idle_generation && g_epoch == g_idle_epoch) return;
    const std::uint32_t type = static_cast<std::uint32_t>(s.prim) & 7u;
    const std::uint64_t attr = (s.prmodecont & 1u) ? s.prim : s.prmode;
    const Context &c = s.ctx[(attr >> 9) & 1u];
    const std::uint32_t fbp = static_cast<std::uint32_t>(c.frame) & 0x1FFu, fbw = static_cast<std::uint32_t>(c.frame >> 16) & 0x3Fu;
    const std::uint32_t fpsm = static_cast<std::uint32_t>(c.frame >> 24) & 0x3Fu, fbmsk = static_cast<std::uint32_t>(c.frame >> 32);
    // Only colour the PCRTC shows matters: GT4 clears the alpha of the next field buffer with alpha-only sprites.
    const std::uint32_t shown_bits = (fpsm == PSMCT16 || fpsm == PSMCT16S) ? 0x80F8F8F8u : 0x00FFFFFFu;
    if ((fbmsk & shown_bits) == shown_bits) {
        g_idle_generation = g_setup_generation, g_idle_epoch = g_epoch;
        return;
    }
    const std::uint32_t scx0 = static_cast<std::uint32_t>(c.scissor) & 0x7FFu, scx1 = static_cast<std::uint32_t>(c.scissor >> 16) & 0x7FFu;
    const std::uint32_t scy0 = static_cast<std::uint32_t>(c.scissor >> 32) & 0x7FFu, scy1 = static_cast<std::uint32_t>(c.scissor >> 48) & 0x7FFu;
    const std::uint32_t p0 = fbp, p1 = fbp + pages_for(fpsm, fbw, scy1 + 1);

    // Is it a 1:1 opaque copy of a texture?
    bool movie = false, possible = false;  // possible: the setup allows a copy, the vertices decide
    const std::uint64_t tex0 = c.tex0, test = c.test, alpha = c.alpha, tex1 = c.tex1;
    const std::uint32_t tpsm = static_cast<std::uint32_t>(tex0 >> 20) & 0x3Fu;
    const bool tme = (attr >> 4) & 1u, fge = (attr >> 5) & 1u, abe = (attr >> 6) & 1u, fst = (attr >> 8) & 1u;
    const std::uint32_t tfx = static_cast<std::uint32_t>(tex0 >> 35) & 3u;
    const std::uint32_t ztst = static_cast<std::uint32_t>(test >> 17) & 3u;
    double a = 0, b = 0, cc = 0, d = 0;
    float x0 = 0, x1 = 0, y0 = 0, y1 = 0;
    double area = 0;
    if ((type >= 3 && type <= 6) && tme && !fge && (tpsm == PSMCT32 || tpsm == PSMCT24) && (fpsm == PSMCT32 || fpsm == PSMCT24) && (tfx == 0 || tfx == 1) && (tex1 & 0x1E0u) == 0 &&
        (!abe || (alpha & 0xFFu) == 0x44u) && !(s.pabe & 1u) && (!(test & 1u) || ((test >> 1) & 7u) == 1u) && !((test >> 14) & 1u) && (!((test >> 16) & 1u) || ztst == 1u) &&
        ((static_cast<std::uint32_t>(c.clamp) & 3u) != 3u) && ((static_cast<std::uint32_t>(c.clamp >> 2) & 3u) != 3u)) {
        possible = true;
        const std::uint32_t ofx = static_cast<std::uint32_t>(c.xyoffset) & 0xFFFFu, ofy = static_cast<std::uint32_t>(c.xyoffset >> 32) & 0xFFFFu;
        const double tw = static_cast<double>(1u << std::min<std::uint32_t>(10, static_cast<std::uint32_t>(tex0 >> 26) & 0xFu));
        const double th = static_cast<double>(1u << std::min<std::uint32_t>(10, static_cast<std::uint32_t>(tex0 >> 30) & 0xFu));
        double xs[3], ys[3], us[3], vs[3];
        const int n = type == 6 ? 2 : 3;
        bool ok = needed >= n;
        for (int i = 0; ok && i < n; ++i) {
            const Vertex &v = s.queue[i];
            xs[i] = (static_cast<double>(v.x) - ofx) / 16.0, ys[i] = (static_cast<double>(v.y) - ofy) / 16.0;
            if (fst) us[i] = v.u / 16.0, vs[i] = v.v / 16.0;
            else if (v.q != 0.0f) us[i] = v.s / v.q * tw, vs[i] = v.t / v.q * th;
            else ok = false;
            // Modulated by a colour other than 0x80 is not a copy.
            if (tfx == 0 && (v.r != 0x80u || v.g != 0x80u || v.b != 0x80u || (abe && v.a != 0x80u))) ok = false;
        }
        if (ok) {
            const auto [ix0, ix1] = std::minmax_element(xs, xs + n);
            const auto [iy0, iy1] = std::minmax_element(ys, ys + n);
            ok = *ix1 - *ix0 >= 1.0 && *iy1 - *iy0 >= 1.0;
            if (ok) {
                a = (us[ix1 - xs] - us[ix0 - xs]) / (*ix1 - *ix0), b = us[ix0 - xs] - a * *ix0;
                cc = (vs[iy1 - ys] - vs[iy0 - ys]) / (*iy1 - *iy0), d = vs[iy0 - ys] - cc * *iy0;
                ok = std::abs(a - 1.0) < 1.0 / 64 && std::abs(cc - 1.0) < 1.0 / 64;
                for (int i = 0; ok && i < n; ++i) ok = std::abs(us[i] - (a * xs[i] + b)) < 1.0 / 16 && std::abs(vs[i] - (cc * ys[i] + d)) < 1.0 / 16;
                x0 = static_cast<float>(*ix0), x1 = static_cast<float>(*ix1), y0 = static_cast<float>(*iy0), y1 = static_cast<float>(*iy1);
                area = n == 2 ? (*ix1 - *ix0) * (*iy1 - *iy0) : std::abs((xs[1] - xs[0]) * (ys[2] - ys[0]) - (xs[2] - xs[0]) * (ys[1] - ys[0])) / 2;
            }
        }
        movie = ok;
    }

    // Whatever else writes colour there: buffers it overlaps are cancelled (another movie buffer being drawn keeps itself).
    written(p0, p1, movie ? fbp : ~0u);
    if (!movie) {
        if (!possible) g_idle_generation = g_setup_generation, g_idle_epoch = g_epoch;
        return;
    }
    ++g_stats.copies;

    Buffer *buf = nullptr;
    for (Buffer &e : g_buf)
        if (e.used && e.fbp == fbp) buf = &e;
    const bool same =
        buf && buf->period == g_period && buf->tex0 == tex0 && buf->fbw == fbw && buf->psm == fpsm && std::abs(buf->b - b) < 1.0 / 16 && std::abs(buf->d - d) < 1.0 / 16;
    if (!same) {
        // A new copy into this buffer: its texture must have been uploaded since the last movie field read it.
        if (buf) buf->used = buf->complete = false;  // its earlier field is replaced, not cancelled
        const std::uint32_t tbp = static_cast<std::uint32_t>(tex0) & 0x3FFFu, tbw = static_cast<std::uint32_t>(tex0 >> 14) & 0x3Fu;
        Uploads *up = uploads(tbp, tbw, tpsm, false);
        // The texels the snapshot reads (the scissor plus the row below it), after the texture's wrap mode: GT4's region clamp keeps the row below
        // a full-field scissor on the field's last row.
        const std::uint32_t tw = 1u << std::min<std::uint32_t>(10, static_cast<std::uint32_t>(tex0 >> 26) & 0xFu);
        const std::uint32_t th = 1u << std::min<std::uint32_t>(10, static_cast<std::uint32_t>(tex0 >> 30) & 0xFu);
        const std::uint32_t wms = static_cast<std::uint32_t>(c.clamp) & 3u, wmt = static_cast<std::uint32_t>(c.clamp >> 2) & 3u;
        const std::uint32_t minu = static_cast<std::uint32_t>(c.clamp >> 4) & 0x3FFu, maxu = static_cast<std::uint32_t>(c.clamp >> 14) & 0x3FFu;
        const std::uint32_t minv = static_cast<std::uint32_t>(c.clamp >> 24) & 0x3FFu, maxv = static_cast<std::uint32_t>(c.clamp >> 34) & 0x3FFu;
        const auto texel = [](double t, std::uint32_t wm, std::uint32_t size, std::uint32_t lo, std::uint32_t hi) {
            return static_cast<double>(wrap_coord(static_cast<int>(std::floor(t)), wm, size, lo, hi));
        };
        // A repeat that wraps inside the range would read the whole texture: not a field copy worth the check.
        const bool wraps =
            (wms == 0 && std::floor(a * scx1 + b) - std::floor(a * scx0 + b) >= tw) || (wmt == 0 && std::floor(cc * (scy1 + 1) + d) - std::floor(cc * scy0 + d) >= th);
        const double u0 = texel(a * scx0 + b, wms, tw, minu, maxu), u1 = texel(a * scx1 + b, wms, tw, minu, maxu);
        const double v0 = texel(cc * scy0 + d, wmt, th, minv, maxv), v1 = texel(cc * (scy1 + 1) + d, wmt, th, minv, maxv);
        if (!up || wraps || u0 > u1 || v0 > v1 || u1 >= 1024 || v1 >= 1024 ||
            !up->all(static_cast<std::uint32_t>(u0) / 8, static_cast<std::uint32_t>(v0) / 8, static_cast<std::uint32_t>(u1) / 8, static_cast<std::uint32_t>(v1) / 8)) {
            ++g_stats.stale;
            return;
        }
        up->clear();
        if (!buf) {
            buf = &g_buf[0];
            for (Buffer &e : g_buf)
                if (!e.used) {
                    buf = &e;
                    break;
                }
            // All four in use: the oldest period goes.
            if (buf->used)
                for (Buffer &e : g_buf)
                    if (e.period < buf->period) buf = &e;
        }
        std::vector<std::uint32_t> keep;
        keep.swap(buf->px);
        *buf = Buffer{};
        buf->px.swap(keep);
        buf->used = true;
        ++g_epoch;
        buf->fbp = fbp, buf->fbw = fbw, buf->psm = fpsm, buf->pages0 = p0, buf->pages1 = p1, buf->period = g_period, buf->tex0 = tex0;
        buf->a = a, buf->b = b, buf->c = cc, buf->d = d;
        buf->sx0 = scx0, buf->sx1 = scx1, buf->sy0 = scy0, buf->sy1 = scy1;
        buf->x0 = x0, buf->x1 = x1, buf->y0 = y0, buf->y1 = y1, buf->area = area;
        // The field: texel row y read at y + 1/4 is the top field, at y + 3/4 the bottom one (the half-row offset of field rendering). Without an
        // offset the parity follows the previous field.
        const double frac = d - std::floor(d);
        buf->parity = frac > 0.125 && frac < 0.375 ? 0 : frac > 0.625 && frac < 0.875 ? 1 : -1;
    } else {
        buf->x0 = std::min(buf->x0, x0), buf->x1 = std::max(buf->x1, x1), buf->y0 = std::min(buf->y0, y0), buf->y1 = std::max(buf->y1, y1);
        buf->area += area;
    }
    if (buf->complete) return;
    // Complete once the copy covers the scissor (pixel centres at whole coordinates, the top-left rule) and its primitives fill their bounding box
    // (a strip's first triangle alone has the whole quad as its box).
    const double box = (static_cast<double>(buf->x1) - buf->x0) * (static_cast<double>(buf->y1) - buf->y0);
    const bool covers = buf->area >= box * 0.999 && buf->x0 <= static_cast<float>(scx0) && buf->x1 > static_cast<float>(scx1) && buf->y0 <= static_cast<float>(scy0) &&
                        buf->y1 > static_cast<float>(scy1);
    if (covers) {
        if (!snapshot(*buf, c, abe)) {
            cancel(*buf);
            return;
        }
        buf->complete = true;
        buf->serial = ++g_serial;
    }
}

void transfer(const State &s, std::uint64_t dir) {
    const std::uint32_t d = static_cast<std::uint32_t>(dir & 3u);
    if (d != 0 && d != 2) return;
    const std::uint32_t dbp = static_cast<std::uint32_t>(s.bitbltbuf >> 32) & 0x3FFFu, dbw = static_cast<std::uint32_t>(s.bitbltbuf >> 48) & 0x3Fu;
    const std::uint32_t dpsm = static_cast<std::uint32_t>(s.bitbltbuf >> 56) & 0x3Fu;
    const std::uint32_t dx = static_cast<std::uint32_t>(s.trxpos >> 32) & 0x7FFu, dy = static_cast<std::uint32_t>(s.trxpos >> 48) & 0x7FFu;
    const std::uint32_t rw = static_cast<std::uint32_t>(s.trxreg) & 0xFFFu, rh = static_cast<std::uint32_t>(s.trxreg >> 32) & 0xFFFu;
    if (!rw || !rh) return;
    // The pages it writes (a whole-page bound: rows above dy are left out only when the base is a whole page).
    const std::uint32_t p0 = dbp / 32 + (dbp % 32 == 0 ? (dy / ((dpsm == PSMCT16 || dpsm == PSMCT16S) ? 64u : 32u)) * std::max(1u, dbw) : 0u);
    const std::uint32_t p1 = dbp / 32 + pages_for(dpsm, dbw, dy + rh) + (dbp % 32 ? 1u : 0u);
    for (Buffer &b : g_buf)
        if (b.used && overlaps(p0, p1, b.pages0, b.pages1)) cancel(b);
    // Uploads over other uploads' destinations are fine (they are uploads); a local copy is not.
    for (Uploads &u : g_up)
        if (u.any && (d == 2 || u.bp != dbp || u.bw != dbw || u.psm != dpsm) && overlaps(p0, p1, u.bp / 32, u.bp / 32 + pages_for(u.psm, u.bw, u.rows) + 1)) u.clear();
    if (d != 0 || (dpsm != PSMCT32 && dpsm != PSMCT24)) return;
    // Cells the upload covers entirely.
    const std::uint32_t cx0 = (dx + 7) / 8, cy0 = (dy + 7) / 8, cx1 = std::min(128u, (dx + rw) / 8), cy1 = std::min(128u, (dy + rh) / 8);
    if (cx0 >= cx1 || cy0 >= cy1) return;
    Uploads *up = uploads(dbp, dbw, dpsm, true);
    up->any = true;
    ++g_epoch;
    up->rows = std::max(up->rows, dy + rh);
    for (std::uint32_t cy = cy0; cy < cy1; ++cy)
        for (std::uint32_t cx = cx0; cx < cx1; ++cx) {
            const std::uint32_t i = cy * 128 + cx;
            up->cells[i / 64] |= 1ull << (i % 64);
        }
}

void vblank() { ++g_period; }

int fields(const DisplaySource &src, Field (&out)[4]) {
    // The read-out of a field buffer that holds a whole movie field. Called by the presenter or a frame dump for the picture the PCRTC shows: the
    // field joins the history the first time it is read out (a game run dumps its frames before the vblank, a window presents after it).
    const Buffer *shown = nullptr;
    const std::uint32_t h = (src.height + 1) / 2;
    if (src.halved && src.bp % 32 == 0)
        for (const Buffer &b : g_buf)
            if (b.used && b.complete && b.fbp == src.bp / 32 && b.fbw == src.bw && b.psm == src.psm && src.dbx >= b.sx0 && src.dby >= b.sy0 && src.dbx + src.width <= b.w &&
                src.dby + h <= b.h)
                shown = &b;
    if (!shown) {
        g_hist_n = 0;  // the movie is over, or something was drawn over it
        return 0;
    }
    const std::uint32_t w = src.width;
    if (g_hist_n && (g_hist[g_hist_at].f.width != w || g_hist[g_hist_at].f.height != h)) g_hist_n = 0;
    if (!g_hist_n || shown->serial != g_hist[g_hist_at].f.serial) {
        int parity = shown->parity;
        if (parity < 0) parity = g_hist_n ? 1 - g_hist[g_hist_at].f.parity : 0;
        g_hist_at = (g_hist_at + 1) % 4;
        g_hist_n = std::min(4, g_hist_n + 1);
        Hist &e = g_hist[g_hist_at];
        e.px.resize(static_cast<std::size_t>(w) * h);
        for (std::uint32_t y = 0; y < h; ++y) std::memcpy(&e.px[static_cast<std::size_t>(y) * w], &shown->px[static_cast<std::size_t>(src.dby + y) * shown->w + src.dbx], w * 4u);
        e.f = Field{shown->serial, parity, w, h, e.px.data()};
        ++g_stats.fields;
    }
    const Field &newest = g_hist[g_hist_at].f;
    int n = 0;
    for (int i = 0; i < g_hist_n; ++i) {
        const Field &f = g_hist[(g_hist_at + 4 - i) % 4].f;
        // Alternating parity from the newest: a repeated or skipped field ends the usable history.
        if (f.parity != (newest.parity ^ (i & 1))) break;
        out[n++] = f;
    }
    ++g_stats.shown;
    return n;
}

void reset() {
    ++g_epoch;
    for (Buffer &b : g_buf) b.used = b.complete = false;
    for (Uploads &u : g_up) u.used = false;
    g_hist_n = 0;
}

Stats stats() { return g_stats; }

}
