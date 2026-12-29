// Drawing a primitive: the full path (draw_metal) and the next primitives of a run (draw_fast, #103), with their helpers
// (fixed-function blends, draw_rect, cpu_draw for draws left to the CPU renderer, PS2_HW_BATCHES).
// Part of hwdraw (draw.hpp); what the draw_*.mm files share is in draw_state.hpp (#261, #293).

#include "draw_state.hpp"

namespace ps2::gs::hwdraw::detail {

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

// What the alpha test does to every pixel of a primitive (#409). A test that keeps or drops them all needs no discard in the shader, and one whose fail branch is all that
// writes needs no pass variant: GT4 tests the alpha of nearly all its scenery, opaque textures too, and a discard turns off hidden-surface removal for the draws behind it.
enum class AlphaTest { Varies, Passes, Fails };

AlphaTest alpha_test(const Cfg &c, const Vertex *v, int nverts, std::uint32_t texel_min, std::uint32_t texel_max) {
    if (!c.ate || c.atst == 1) return AlphaTest::Passes;
    if (c.atst == 0) return AlphaTest::Fails;
    // (An interpolated alpha is moved to the GS pixel's centre, which can lie outside the triangle: only an alpha that is the same at every vertex has known bounds.)
    for (int i = 1; i < nverts; ++i)
        if (v[i].a != v[0].a) return AlphaTest::Varies;
    const std::uint32_t lo = alpha_bound(c, v[0].a, texel_min), hi = alpha_bound(c, v[0].a, texel_max);  // (the texture function grows with the texel's alpha)
    const auto decided = [](bool all, bool none) { return all ? AlphaTest::Passes : none ? AlphaTest::Fails : AlphaTest::Varies; };
    switch (c.atst) {
    case 2: return decided(hi < c.aref, lo >= c.aref);
    case 3: return decided(hi <= c.aref, lo > c.aref);
    case 4: return decided(lo == c.aref && hi == c.aref, lo > c.aref || hi < c.aref);
    case 5: return decided(lo >= c.aref, hi < c.aref);
    case 6: return decided(lo > c.aref, hi <= c.aref);
    default: return decided(lo > c.aref || hi < c.aref, lo == c.aref && hi == c.aref);
    }
}

void px_note(const Cfg &c, const Rect &r, int fetch_why) {
    if (!g->et.on) return;
    const std::uint64_t px = static_cast<std::uint64_t>(r.w()) * static_cast<std::uint64_t>(r.h());
    PxStat &s = g_px[static_cast<std::uint32_t>(c.fbp)];
    ++s.draws, s.px += px;
    if (fetch_why >= 0) ++s.fetch_draws[fetch_why], s.fetch_px[fetch_why] += px;
    Draws::ETime::Load &l = g->batch.load;  // (#367) the primitive is in the pending batch by now
    auto &k = l.keys[g->batch.key];
    ++l.draws, l.px += px, ++k.first, k.second += px;
    if (fetch_why >= 0) ++l.fetch_draws[fetch_why], l.fetch_px[fetch_why] += px;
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

}  // namespace ps2::gs::hwdraw::detail

namespace ps2::gs::hwdraw {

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

// The columns of a rectangle's cells (Run::cells). Scissors end at 2047, so there are 32 columns and 64 rows.
static std::uint32_t cell_columns(const Rect &r) {
    const std::uint32_t x0 = static_cast<std::uint32_t>(r.x0) >> 6, x1 = static_cast<std::uint32_t>(r.x1) >> 6;
    return (~0u >> (31 - (x1 - x0))) << x0;
}

static bool run_covers(const Draws::Run &R, const Rect &r) {
    const std::uint32_t m = cell_columns(r);
    for (int y = r.y0 >> 5; y <= r.y1 >> 5; ++y)
        if ((R.cells[y] & m) != m) return false;
    return true;
}

// A primitive of the run was drawn over `r`, its pages in the run's sets already. No cells where one primitive can undo what an earlier one marked: a tall view (its page's newest
// copy and stale blocks follow every draw, #318, #357), and colour and Z over the same pages (each draw takes them from the other target).
static void run_cover(Draws::Run &R, const Rect &r, const PageSet &z_pages) {
    if (R.zt) R.zseen |= z_pages;
    if (R.color->tall || (R.zt && (R.zt->tall || R.cpages.intersects(R.zseen)))) {
        std::memset(R.cells, 0, sizeof R.cells);
        return;
    }
    const std::uint32_t m = cell_columns(r);
    for (int y = r.y0 >> 5; y <= r.y1 >> 5; ++y) R.cells[y] |= m;
}

// The GS pixels a sprite draws, within r (#303): those whose centres lie in [min, max) on each axis. At any scale it draws their blocks of target pixels and no more (MSL
// `vs`: at 1x its edges are the vertices, above 1x the edges of those GS pixels), the blocks a page conversion's scissor is made of.
static Rect sprite_cells(const Cfg &c, const Vertex *v, const Rect &r) {
    const auto ceil16 = [](std::int64_t a) { return static_cast<int>(-((-a) >> 4)); };
    const std::int64_t x0 = static_cast<std::int64_t>(v[0].x) - c.ofx, x1 = static_cast<std::int64_t>(v[1].x) - c.ofx, y0 = static_cast<std::int64_t>(v[0].y) - c.ofy,
                       y1 = static_cast<std::int64_t>(v[1].y) - c.ofy;
    return Rect{std::max(ceil16(std::min(x0, x1)), r.x0), std::max(ceil16(std::min(y0, y1)), r.y0), std::min(ceil16(std::max(x0, x1)) - 1, r.x1),
                std::min(ceil16(std::max(y0, y1)) - 1, r.y1)};
}

// (#358) A sprite about to write every bit of whole pages, whatever they hold (GT4 clears its 64 x 64 light targets that way each frame, after textures took their pages): the
// bits GS memory owes there are never read, so those debts end before the pages are loaded, with no wait. Z24 leaves the byte above its 24 bits to GS memory, which a CT32 or CT16
// debt still owes (owed_overwritten).
static void overwrites_owed(const Cfg &c, const Rect &cells) {
    if (c.prim != 6 || c.tme || c.abe || c.date || (c.ate && c.atst != 1) || c.scanmsk >= 2 || (c.zte && c.ztst != 1) || !c.fbw || cells.empty()) return;
    const auto whole = [&](std::uint32_t psm, std::uint32_t bp) {
        std::uint32_t pw, ph;
        page_dims(psm, pw, ph);
        const std::uint32_t X0 = (static_cast<std::uint32_t>(cells.x0) + pw - 1) / pw * pw, Y0 = (static_cast<std::uint32_t>(cells.y0) + ph - 1) / ph * ph,
                            X1 = std::min(static_cast<std::uint32_t>(cells.x1) + 1, c.fbw * 64u) / pw * pw, Y1 = (static_cast<std::uint32_t>(cells.y1) + 1) / ph * ph;
        return X1 > X0 && Y1 > Y0 ? hwpages::pages_of(psm, bp, c.fbw, X0, Y0, X1 - 1, Y1 - 1) : PageSet{};
    };
    if (!c.fbmsk && (c.fpsm == PSMCT32 || c.fpsm == PSMCT16)) owed_overwritten(whole(c.fpsm, c.fbp), false);
    if (c.zte && !c.zmsk && c.zpsm == PSMZ24) owed_overwritten(whole(c.zpsm, c.zbp), true);
}

// GT4 clears its display buffer through a Z format (the George V demo race: ten 64-pixel strips of PSMZ24 per frame). A Z format holds the same words as its colour format, in another
// order within the page, so a sprite that does the same to every pixel of whole pages writes the same memory in either: it is drawn as the colour format, at the pixels' corners.
bool z_format_fill(Cfg &c, const Vertex *v, int count, Vertex *out) {
    if ((c.fpsm != PSMZ32 && c.fpsm != PSMZ24) || c.prim != 6 || count < 2 || c.tme || c.date || (c.ate && c.atst != 1) || c.scanmsk >= 2 || !c.fbw) return false;
    if (c.zte && (c.ztst != 1 || !c.zmsk)) return false;
    const Rect r = draw_rect(c, v, 2);
    if (r.empty()) return false;
    const Rect cells = sprite_cells(c, v, r);
    std::uint32_t pw, ph;
    page_dims(c.fpsm, pw, ph);
    const int w = static_cast<int>(pw), h = static_cast<int>(ph);
    if (cells.empty() || cells.x0 % w || cells.y0 % h || (cells.x1 + 1) % w || (cells.y1 + 1) % h) return false;
    c.fpsm = c.fpsm == PSMZ32 ? PSMCT32 : PSMCT24;
    c.zte = false;
    out[0] = v[0], out[1] = v[1];
    out[0].x = static_cast<decltype(out[0].x)>(cells.x0 * 16 + c.ofx), out[0].y = static_cast<decltype(out[0].y)>(cells.y0 * 16 + c.ofy);
    out[1].x = static_cast<decltype(out[1].x)>((cells.x1 + 1) * 16 + c.ofx), out[1].y = static_cast<decltype(out[1].y)>((cells.y1 + 1) * 16 + c.ofy);
    return true;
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
    if (c.tme) clut_copy();
    PageSet pages = hwpages::pages_of(c.fpsm, c.fbp, c.fbw, static_cast<std::uint32_t>(r.x0), static_cast<std::uint32_t>(r.y0), static_cast<std::uint32_t>(r.x1),
                                      static_cast<std::uint32_t>(r.y1));
    if (c.zte && !c.zmsk)
        pages |= hwpages::pages_of(c.zpsm, c.zbp, c.fbw, static_cast<std::uint32_t>(r.x0), static_cast<std::uint32_t>(r.y0), static_cast<std::uint32_t>(r.x1),
                                   static_cast<std::uint32_t>(r.y1));
    // The CPU renderer reads these pages (the frame and Z it blends and tests against, the texture) from GS memory, which has a target's pixels only after a write-back (#97). The
    // palette it loaded at TEX0 was read from GS memory when it was loaded; a palette in a drawn page is not handled.
    if (g->options.cpu_off) {
        PageSet reads = pages;
        if (c.tme) {
            const std::uint32_t tw = texture_extent(c.tw, c.wms, c.minu, c.maxu), th = texture_extent(c.th, c.wmt, c.minv, c.maxv);
            for (std::uint32_t n = 0; n <= c.mxl; ++n) reads |= hwpages::pages_of(c.tpsm, c.lvtbp[n], c.lvtbw[n], 0, 0, std::max(tw >> n, 1u) - 1, std::max(th >> n, 1u) - 1);
        }
        g->why_read = "draw left to the CPU renderer";
        write_back(reads, Back::Read);
    }
    Totals &T = g->totals;
    ++T.t_cpu_draws;
    T.t_cpu_pages += pages.count();
    T.t_cpu_over += memory_write(pages) != 0;
}

// PS2_HW_BATCHES=1 (#237): why a primitive did not join the pending batch. Counts the first field that differs ("state ...") and, when no other field differs,
// "only ..."; uniforms by member, so that a census shows what a cheaper batch key would have to leave out.
void batch_why(const Draws::Batch &B, id<MTLTexture> color, std::int32_t ox, std::int32_t oy, double vw, double vh, bool defer, id<MTLTexture> depth, id<MTLTexture> zsrc,
               id<MTLTexture> tex, id<MTLRenderPipelineState> pso, id<MTLDepthStencilState> ds, std::uint32_t per, double mgx, double mgy, std::uint32_t sx, std::uint32_t sy,
               std::uint32_t sw, std::uint32_t sh, const TexPlan &plan, const DrawUniforms &va, bool pair, id<MTLRenderPipelineState> pso2, id<MTLDepthStencilState> ds2,
               const DrawUniforms &v2) {
    static const char *const kDraw[39] = {"sx",   "sy",   "tw",   "th",    "ofx",   "ofy",  "zmul", "fogcol", "aref", "fix",     "fbmsk",   "scanmsk", "zmax",
                                          "texw", "texh", "minu", "maxu",  "minv",  "maxv", "mx",   "my",     "prim", "fpsm",    "atst",    "abcd",    "tfx",
                                          "wms",  "wmt",  "ztst", "flags", "blend", "mip",  "mipk", "sox",    "soy",  "dimx_lo", "dimx_hi", "cdx",     "cdy"};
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
    if (B.has_clut != plan.has_clut ||
        (plan.has_clut && (B.clut_lo != plan.clut_lo || B.clut_n != plan.clut_n || std::memcmp(B.clut + plan.clut_lo, plan.clut + plan.clut_lo, plan.clut_n * 4) != 0)))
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

// PS2_HW_STALE=1 (#97): the draws no target format takes, which the CPU renderer draws after a write-back.
static void note_unsupported(const Cfg &c, const Vertex *v, int count) {
    static const bool on = std::getenv("PS2_HW_STALE") != nullptr;
    static int n = 0;
    if (!on || n++ >= 40) return;
    const int last = std::max(count - 1, 0);
    std::fprintf(stderr,
                 "[hw] draw %llu left to the CPU renderer: unsupported (prim %u count %d, frame bp %X bw %u psm %02X mask %08X, zte %d zmsk %d ztst %d z bp %X psm %02X, tme %d "
                 "texture bp %X bw %u psm %02X, abe %d abcd %d%d%d%d fix %02X, ate %d atst %d aref %02X date %d, v0 %.1f %.1f z %X a %02X, v1 %.1f %.1f)\n",
                 static_cast<unsigned long long>(g->totals.draws - 1), c.prim, count, c.fbp * 32, c.fbw, c.fpsm, c.fbmsk, c.zte, c.zmsk, c.ztst, c.zbp * 32, c.zpsm, c.tme, c.tbp,
                 c.tbw, c.tpsm, c.abe, c.a, c.b, c.c, c.d, c.fix, c.ate, c.atst, c.aref, c.date, (static_cast<std::int32_t>(v[0].x) - c.ofx) / 16.0,
                 (static_cast<std::int32_t>(v[0].y) - c.ofy) / 16.0, v[0].z, v[0].a, (static_cast<std::int32_t>(v[last].x) - c.ofx) / 16.0,
                 (static_cast<std::int32_t>(v[last].y) - c.ofy) / 16.0);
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
        note_unsupported(c, v, count);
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
            ring[i] = HwVertex{
                s.x, s.y,
                s.z, static_cast<std::uint32_t>(s.r) | (static_cast<std::uint32_t>(s.g) << 8) | (static_cast<std::uint32_t>(s.b) << 16) | (static_cast<std::uint32_t>(s.a) << 24),
                s.f, s.q,
                s.s, s.t,
                s.u, s.v};
        }
        static const char *const trace_env = std::getenv("PS2_HW_TRACE");  // (getenv walks the environment: it was 3.7% of a game run's samples when called per primitive, #99)
        if (const char *t = trace_env; t && std::strtoull(t, nullptr, 10) == T.draws - 1) {
            std::fprintf(stderr, "[hw] trace draw %llu: prim %u fba %d pabe %d colclamp %d fix %02X fogcol %06X fge %d fbmsk %08X fpsm %02X aref %02X atst %d afail %d\n",
                         static_cast<unsigned long long>(T.draws - 1), c.prim, c.fba, c.pabe, c.colclamp, c.fix, c.fogcol, c.fge, c.fbmsk, c.fpsm, c.aref, c.atst, c.afail);
            for (int i = 0; i < nverts; ++i)
                std::fprintf(stderr, "[hw]   v%d x %.4f y %.4f z %08X rgba %02X%02X%02X%02X f %02X uv %.4f %.4f stq %g %g %g\n", i,
                             (static_cast<std::int32_t>(v[i].x) - c.ofx) / 16.0, (static_cast<std::int32_t>(v[i].y) - c.ofy) / 16.0, v[i].z, v[i].r, v[i].g, v[i].b, v[i].a, v[i].f,
                             v[i].u / 16.0, v[i].v / 16.0, v[i].s, v[i].t, v[i].q);
            std::fprintf(stderr, "[hw]   abe %d abcd %d%d%d%d fbp %03X ate %d", c.abe, c.a, c.b, c.c, c.d, c.fbp, c.ate);
            if (c.tme)
                std::fprintf(stderr, " tbp %04X tbw %u tpsm %02X %ux%u fst %d bilinear %d tfx %d tcc %d wrap %d %d min %u %u max %u %u", c.tbp, c.tbw, c.tpsm, 1u << c.tw,
                             1u << c.th, c.fst, c.bilinear, c.tfx, c.tcc, c.wms, c.wmt, c.minu, c.minv, c.maxu, c.maxv);
            std::fprintf(stderr, "\n");
        }
        Rect r = draw_rect(c, v, nverts);
        if (r.empty()) return false;
        if (c.tme && c.mxl && !mip_supported(c)) {
            ++T.mip_left;
            return false;
        }
        // The schedule of the colour-tile loop (#90, step 3) needs to know which blocks of GS memory a draw reads and writes, and the pages it claims. A sprite with whole-pixel corners
        // covers exactly [x0, x1) x [y0, y1) at any scale (MSL `vs`, #161), so it needs no other page: the rectangle above, a pixel wider on every side, would claim and load the
        // neighbouring tiles' pages as well (#370: one of them owed by GS memory was a wait per frame on the New York grid).
        const bool sched = D.atlas.enabled && !checked_run() && !D.options.check_targets && D.options.pipelines != Options::Pipelines::Compare;
        bool tight = false;
        if (sched && c.prim == 6) {
            const std::int32_t x0 = static_cast<std::int32_t>(v[0].x) - c.ofx, x1 = static_cast<std::int32_t>(v[1].x) - c.ofx, y0 = static_cast<std::int32_t>(v[0].y) - c.ofy,
                               y1 = static_cast<std::int32_t>(v[1].y) - c.ofy;
            if (((x0 | x1 | y0 | y1) & 15) == 0) {
                const Rect t{std::max(std::min(x0, x1) / 16, r.x0), std::max(std::min(y0, y1) / 16, r.y0), std::min(std::max(x0, x1) / 16 - 1, r.x1),
                             std::min(std::max(y0, y1) / 16 - 1, r.y1)};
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
        struct HintGuard {
            ~HintGuard() { g->hint_depth = nil, g->hint_color = nil, g->hint_atlas = false, g->defer_z = false; }
        } hint_guard;
        // The pages the draw touches, loaded from GS memory where the targets do not hold them (#80).
        const PageSet color_pages = hwpages::pages_of(c.fpsm, c.fbp, c.fbw, static_cast<std::uint32_t>(r.x0), static_cast<std::uint32_t>(r.y0), static_cast<std::uint32_t>(r.x1),
                                                      static_cast<std::uint32_t>(r.y1));
        const PageSet z_pages = zt ? hwpages::pages_of(c.zpsm, c.zbp, c.fbw, static_cast<std::uint32_t>(r.x0), static_cast<std::uint32_t>(r.y0), static_cast<std::uint32_t>(r.x1),
                                                       static_cast<std::uint32_t>(r.y1))
                                   : PageSet{};
        // The schedule of the colour-tile loop (#90, step 3): the work waiting that this draw conflicts with is recorded; the draw is a strip (it and the conversions it needs wait),
        // a draw of the palette scratch (it goes into a slot of the atlas), or neither.
        Route rt;
        if (sched) rt = schedule_pre(c, color, zt, r, tight, color_pages, z_pages);
        else if (!D.deferred.empty() || D.atlas.dirty.any()) settle("unscheduled draw");
        D.defer_ctx = rt.strip;
        D.hint_atlas = rt.atlas;
        if (D.owed_all.any() && !rt.strip && !rt.atlas) overwrites_owed(c, c.prim == 6 ? sprite_cells(c, v, r) : Rect{0, 0, -1, -1});
        ensure(color, color_pages);
        D.defer_ctx = false;
        if (rt.init) atlas_init(color);
        D.defer_z = rt.strip;
        if (zt) ensure(*zt, z_pages);
        D.defer_z = false;
        // CLUT entries that live where the draw writes are copied out first (#82).
        before_write(color, color_pages);
        if (zt && !c.zmsk) before_write(*zt, z_pages);
        // What a tall view takes as written (#318); the colour-tile loop's draws go into the atlas, which copies a whole slot back: the pages.
        const DrawnRect cbox{
            c.fpsm, c.fbp, c.fbw, static_cast<std::uint32_t>(r.x0), static_cast<std::uint32_t>(r.y0), static_cast<std::uint32_t>(r.x1), static_cast<std::uint32_t>(r.y1)},
            zbox{c.zpsm, c.zbp, c.fbw, cbox.x0, cbox.y0, cbox.x1, cbox.y1};
        // After a draw on the GPU, its pages are the targets'.
        const auto mark = [&] {
            drawn(color, color_pages, rt.atlas ? nullptr : &cbox);
            if (zt && !c.zmsk) drawn(*zt, z_pages, &zbox);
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
                std::snprintf(b, sizeof b, " [texels %u, sources %u/%u (bp %X bw %u), %u, CLUT %s kind %u, %zu copies]", plan.tsrc, plan.view.src[0].kind, plan.view.src[1].kind,
                              plan.view.src[0].bp, plan.view.src[0].bw,
                              plan.srcs[1]   ? 2u
                              : plan.srcs[0] ? 1u
                                             : 0u,
                              plan.view.clut_addr ? "addresses" : "values", plan.view.src[2].kind, plan.copies.size());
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
            ++T.by_tpsm[c.tpsm & 63u];
        }
        ++T.by_prim[klass];

        const std::size_t npx = static_cast<std::size_t>(r.w()) * r.h();
        if (p.checked && D.options.check_targets) {
            // The table against the reference (#80): over the rectangle, wherever the newest contents are not this target's own drawing, the target must equal GS memory
            // exactly (pages loaded after an upload, a copy or a CPU draw, or never written since a load). Where it drew last, its pixels are the GPU's (compared after the draw).
            id<MTLCommandBuffer> rb = [D.queue commandBuffer];
            id<MTLBlitCommandEncoder> blit = [rb blitCommandEncoder];
            [blit copyFromTexture:color.tex sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(r.x0, r.y0, 0) sourceSize:MTLSizeMake(r.w(), r.h(), 1)
                                toBuffer:scratch(D.back, npx * 4)
                       destinationOffset:0
                  destinationBytesPerRow:r.w() * 4
                destinationBytesPerImage:npx * 4];
            if (zt)
                [blit copyFromTexture:zt->tex sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(r.x0, r.y0, 0) sourceSize:MTLSizeMake(r.w(), r.h(), 1)
                                    toBuffer:scratch(D.back_z, npx * 4)
                           destinationOffset:0
                      destinationBytesPerRow:r.w() * 4
                    destinationBytesPerImage:npx * 4];
            [blit endEncoding];
            g_wait_reason = "checked draw (targets)";
            wait(rb, meters::Wait::WriteBack, "checked draw");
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
                if (D.table_samples.size() < 40)
                    D.table_samples.push_back("draw " + std::to_string(T.draws - 1) + ": " + std::to_string(bad) + " target pixels differ from GS memory before it");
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
            id<MTLBlitCommandEncoder> blit = blit_enc("staged rectangle (checked)", color.tex);
            [blit copyFromBuffer:D.stage sourceOffset:0 sourceBytesPerRow:r.w() * 4 sourceBytesPerImage:npx * 4 sourceSize:MTLSizeMake(r.w(), r.h(), 1) toTexture:color.tex
                   destinationSlice:0
                   destinationLevel:0
                  destinationOrigin:MTLOriginMake(r.x0, r.y0, 0)];
            if (zt)
                [blit copyFromBuffer:D.stage_z sourceOffset:0 sourceBytesPerRow:r.w() * 4 sourceBytesPerImage:npx * 4 sourceSize:MTLSizeMake(r.w(), r.h(), 1) toTexture:zt->tex
                       destinationSlice:0
                       destinationLevel:0
                      destinationOrigin:MTLOriginMake(r.x0, r.y0, 0)];
            wrote(color.tex);
            if (zt) wrote(zt->tex);
        };

        // The draws: one, or two when an alpha test fail still writes something.
        struct Variant {
            bool fail_draw, color, zwrite, rgb_only;
        };
        Variant variants[2];
        std::size_t nvar = 0;
        const bool zwrite_ok = c.zte && !c.zmsk;
        // The texels' alphas are known when the draw reads a texture decoded from GS memory; what it reads from a target can hold any.
        const bool texels_known = tex && plan.tsrc == 0u;
        const std::uint32_t texel_min = texels_known ? tex->min_alpha : 0u, texel_max = texels_known ? tex->max_alpha : 255u;
        const AlphaTest test = alpha_test(c, v, nverts, texel_min, texel_max);
        const bool only_fail = test == AlphaTest::Fails && c.afail != 0;  // (with AFAIL KEEP nothing is written: the discard does that)
        const bool ate = test != AlphaTest::Passes && !only_fail;  // the shader tests
        if (!only_fail) variants[nvar++] = {false, true, zwrite_ok, false};
        if (c.afail != 0 && test != AlphaTest::Passes) {
            switch (c.afail) {
            case 1: variants[nvar++] = {ate, true, false, false}; break;  // FB_ONLY
            case 2: variants[nvar++] = {ate, false, zwrite_ok, false}; break;  // ZB_ONLY
            default: variants[nvar++] = {ate, true, false, true}; break;  // RGB_ONLY
            }
        }

        // A strip's work waits for the pass over its target; anything else that would be a strip is recorded now, after the work that waited before it.
        const bool defer_this = rt.strip && plan.view.clut_addr && plan.srcs[2] == D.atlas.tex && plan.copies.empty() && !depth && nvar == 1;
        if (rt.strip && !defer_this) settle("strip fallback");
        // What a deferred strip writes (its frame) and reads (Z, a texture read from the targets), marked in the hazard sets when it is queued.
        const auto mark_strip = [&] {
            const std::uint32_t rx0 = static_cast<std::uint32_t>(r.x0), ry0 = static_cast<std::uint32_t>(r.y0), rx1 = static_cast<std::uint32_t>(r.x1),
                                ry1 = static_cast<std::uint32_t>(r.y1);
            rect_mark(D.def_w, c.fpsm, c.fbp, c.fbw, rx0, ry0, rx1, ry1);
            if (zt) rect_mark(D.def_r, c.zpsm, c.zbp, c.fbw, rx0, ry0, rx1, ry1);
            if (plan.tsrc >= 2 && plan.tsrc != kTsrcReplace)
                rect_mark(D.def_r, c.tpsm, c.tbp, c.tbw, 0, 0, texture_extent(c.tw, c.wms, c.minu, c.maxu) - 1, texture_extent(c.th, c.wmt, c.minv, c.maxv) - 1);
        };

        const double sx = D.options.scale_x, sy = D.options.scale_y;
        // The viewport reaches past the target by a margin (GS vertices lie anywhere in +-2048 and a triangle half off the screen is common: UI quads, floors). The rasteriser clips
        // a triangle that leaves its viewport and rebuilds edges and attributes in float on the cut, which moves an edge pixel and the Z (by thousands of units on a long thin one).
        // With the margin those triangles stay whole. Metal's limit is 16384 a side.
        const double mgx = std::max(0.0, std::min(std::ceil(1024 * sx), std::floor((16384.0 - color.tex.width) / 2))),
                     mgy = std::max(0.0, std::min(std::ceil(1024 * sy), std::floor((16384.0 - color.tex.height) / 2)));
        const std::uint32_t sc_x0 = static_cast<std::uint32_t>(std::floor(c.scax0 * sx)), sc_y0 = static_cast<std::uint32_t>(std::floor(c.scay0 * sy));
        std::uint32_t sc_x1 = std::min<std::uint32_t>(static_cast<std::uint32_t>(color.tex.width), static_cast<std::uint32_t>(std::ceil((c.scax1 + 1) * sx)));
        std::uint32_t sc_y1 = std::min<std::uint32_t>(static_cast<std::uint32_t>(color.tex.height), static_cast<std::uint32_t>(std::ceil((c.scay1 + 1) * sy)));
        if (rt.atlas) sc_x1 = std::min(sc_x1, D.atlas.slot_w), sc_y1 = std::min(sc_y1, D.atlas.slot_h);  // the slot is the scratch's 64 x 32 pixels
        if (sc_x1 <= sc_x0 || sc_y1 <= sc_y0) return true;
        if (rt.atlas) atlas_cover(c, r);
        DrawUniforms u{};
        const bool wide16 = fclass == 2 && color32() && shown(c.fbp);  // #145
        u.sx = static_cast<float>(sx), u.sy = static_cast<float>(sy);
        // The GS-pixel-centre offset fract((x + 0.5) * s) - 0.5 is exactly zero on both axes at 1x and odd whole scales, so the shader leaves that block out (#299).
        const auto odd_whole = [](double s) { return s == std::floor(s) && std::fmod(s, 2.0) == 1.0; };
        const bool snap0 = odd_whole(sx) && odd_whole(sy);
        u.tw = static_cast<float>(color.tex.width + 2 * mgx), u.th = static_cast<float>(color.tex.height + 2 * mgy);
        u.mx = static_cast<float>(mgx), u.my = static_cast<float>(mgy);
        u.ofx = c.ofx, u.ofy = c.ofy;
        color.bottom = (c.ofy & 15) >= 8;
        u.sox = static_cast<std::uint32_t>(rt.ox), u.soy = static_cast<std::uint32_t>(rt.oy);
        u.dimx_lo = static_cast<std::uint32_t>(c.dimx), u.dimx_hi = static_cast<std::uint32_t>(c.dimx >> 32);
        u.zmul = c.zte && !z32 ? static_cast<float>(1.0 / z_div(c.zpsm)) : 0.5f;
        u.fogcol = c.fogcol, u.aref = c.aref, u.fix = c.fix, u.fbmsk = c.fbmsk, u.scanmsk = static_cast<std::uint32_t>(c.scanmsk), u.zmax = z_max(c.zpsm);
        u.texw = 1u << c.tw, u.texh = 1u << c.th, u.minu = c.minu, u.maxu = c.maxu, u.minv = c.minv, u.maxv = c.maxv;
        // #309: a decoded texture with levels built from its own (PS2_HW_AUTOMIP): bit 9 = the level comes from the screen derivatives, bits 10-14 = the most taps along the major axis.
        const std::uint32_t auto_levels = c.tme && !c.mxl && plan.tsrc == 0u && plan.tex ? plan.tex->gen : 0u;
        if (c.tme && c.mxl) u.mip = c.mxl | (c.mmin << 3) | ((c.lcm ? 1u : 0u) << 6) | (c.lshift << 7), u.mipk = c.k;
        else if (auto_levels) {
            u.mip = auto_levels | (5u << 3) | (1u << 9) | (automip_option() << 10), u.mipk = 0;
            // #320: bit 15 = the hardware sampler reads it (plain REPEAT or CLAMP on both axes, no region), bit 16 = CLAMP.
            if (plan.tex->hview && c.wms == c.wmt && c.wms <= 1) u.mip |= (1u << 15) | (c.wms == 1 ? 1u << 16 : 0u);
        }

        // The pipeline keys of the draws, and the counts of how each blends (once per primitive, whichever pipeline draws it).
        PipeKey keys[2];
        Draws::Seen *seen[2] = {};
        int fetch_why = -1;  // kFetchWhy of the colour variant, for PS2_HW_ETIME's fill table
        for (std::size_t vi = 0; vi < nvar; ++vi) {
            const Variant &var = variants[vi];
            PipeKey k;
            k.prim = c.prim == 0 ? 0 : c.prim == 1 || c.prim == 2 ? 1 : c.prim == 6 ? 3 : 2;
            k.fpsm = static_cast<std::uint32_t>(fclass);
            k.iip = c.iip, k.fge = c.fge, k.abe = c.abe, k.pabe = c.pabe, k.colclamp = c.colclamp;
            k.ate = ate, k.atst = static_cast<std::uint32_t>(c.atst), k.fail_draw = var.fail_draw;
            k.date = c.date, k.datm = c.datm, k.fba = c.fba;
            k.abcd = static_cast<std::uint32_t>(c.a | (c.b << 2) | (c.c << 4) | (c.d << 6));
            k.z32 = z32;
            k.ztst = z32 ? static_cast<std::uint32_t>(c.ztst) : 0;
            k.zwrite = z32 ? var.zwrite : false;
            k.rgb_only = var.rgb_only;
            // Whole-channel masks are the colour write mask; bits of a channel (and CT16, which packs to 5 bits in the shader) need the destination, so the framebuffer fetch.
            const auto byte_ok = [&](int sh) {
                const std::uint32_t m = (c.fbmsk >> sh) & 255u;
                return m == 0 || m == 255u;
            };
            const bool mask_ok = fclass == 2 ? c.fbmsk == 0 : (byte_ok(0) && byte_ok(8) && byte_ok(16) && (fclass == 1 || byte_ok(24)));
            // The blend is the pipeline's when the equation is exact there: no C = Ad, no PABE, no wrap, not CT16, and As / FIX within 0x80.
            FixedBlend fb;
            if (c.abe && !c.pabe && c.colclamp && fclass != 2 && c.c != 1) {
                fb = fixed_blend(c.a, c.b, c.d);
                if (fb.ok && c.c == 0) fb.ok = alpha_bound(c, vertex_alpha_max, tex ? tex->max_alpha : c.tme ? 255u : 0u) <= 0x80;
                if (fb.ok && c.c != 0) fb.ok = c.fix <= 0x80;
            }
            const bool other_fetch = c.date || !mask_ok || plan.tsrc == 4u;  // kTsrc 4 reads its texel from the framebuffer fetch (#129)
            k.fixed = var.color && c.abe && fb.ok && !other_fetch;
            k.fetch = (var.color && (other_fetch || (c.abe && !k.fixed))) || c.date || plan.tsrc == 4u;
            if (var.color && !c.date && !mask_ok) ++D.totals.mask_fetch[(static_cast<std::uint64_t>(c.fpsm) << 32) | c.fbmsk];
            if (var.color && c.abe && !other_fetch && !k.fixed)
                ++D.totals.why[c.c == 1 ? 0 : c.pabe ? 1 : !c.colclamp ? 2 : fclass == 2 ? 3 : !fixed_blend(c.a, c.b, c.d).ok ? 4 : 5];
            if (var.color && mask_ok && !k.fetch) {
                std::uint32_t wm =
                    ((c.fbmsk & 0xFFu) ? 0u : 1u) | ((c.fbmsk & 0xFF00u) ? 0u : 2u) | ((c.fbmsk & 0xFF0000u) ? 0u : 4u) | ((c.fbmsk & 0xFF000000u) || var.rgb_only ? 0u : 8u);
                if (fclass == 1) wm &= ~8u;  // CT24 keeps the byte above the pixel (#81)
                k.wmask = wm;
            }
            if (k.fixed) k.bop = fb.op, k.bsf = fb.sf, k.bdf = fb.df;
            if (var.color) {
                Totals &V = D.totals;
                (k.fixed ? V.v_fixed : k.fetch ? V.v_fetch : V.v_plain) += 1;
                if (k.fetch) V.v_fetch_date += c.date, V.v_fetch_mask += !c.date && !mask_ok, V.v_fetch_blend += !c.date && mask_ok && c.abe;
                if (k.fetch)
                    fetch_why = c.date                           ? 0
                                : plan.tsrc == 4u                ? 1
                                : !mask_ok                       ? 2
                                : c.c == 1                       ? 3
                                : c.pabe                         ? 4
                                : !c.colclamp                    ? 5
                                : fclass == 2                    ? 6
                                : !fixed_blend(c.a, c.b, c.d).ok ? 7
                                                                 : 8;
                V.v_wmask += !k.fetch && k.wmask != 15;
            }
            k.depth = depth;
            k.color_write = var.color;
            k.scanmsk = c.scanmsk >= 2 ? static_cast<std::uint32_t>(c.scanmsk) : 0u;
            k.snap0 = snap0;
            if (c.tme) {
                k.tme = true;
                k.tfx = static_cast<std::uint32_t>(c.tfx);
                k.tcc = c.tcc;
                k.bilinear = c.bilinear;
                k.fst = c.fst;
                k.wms = static_cast<std::uint32_t>(c.wms);
                k.wmt = static_cast<std::uint32_t>(c.wmt);
                k.mip = c.mxl != 0 || auto_levels != 0;
                // #326: the way the generated levels are read is the pipeline's (the code for the other ways is not in it); the same test sets bits 15 and 16 of Draw.mip (the ubershader reads them).
                if (c.mxl == 0 && auto_levels != 0) k.automip = plan.tex->hview && c.wms == c.wmt && c.wms <= 1 ? 2u + (c.wms == 1 ? 1u : 0u) : 1u;
                k.tsrc = plan.tsrc;
            }
            if (!k.abe) k.abcd = 0;
            if (k.fixed) k.abcd = static_cast<std::uint32_t>((c.c == 0 ? 0 : 2) << 4);  // only the source of C reaches the shader
            if (!k.ate) k.atst = 0;
            keys[vi] = k;
            seen[vi] = &note_key(k);
        }
        // What the draw writes does not depend on what it draws over (#303: it can cover the pages of a held conversion): a sprite with one variant, every channel written, no
        // blend, no test that can fail, no scanline mask, nothing read from its target.
        const bool overwrites_setup = c.prim == 6 && nvar == 1 && !c.zte && !c.abe && !c.date && !(c.ate && c.atst != 1) && c.scanmsk < 2 && c.fbmsk == 0 && fclass != 1 &&
                                      !keys[0].fetch && !rt.atlas && !defer_this && plan.copies.empty() && !p.checked;
        const Rect cells = overwrites_setup ? sprite_cells(c, v, r) : Rect{0, 0, -1, -1};
        const bool overwrites = !cells.empty();
        // A 1:1 copy from a target read in place (#303, kFlagCopy): a point-sampled FST sprite at the target's scale whose UVs step by one texel per GS pixel on both axes,
        // so that GS pixel x reads texel x + du (the shader's floor(u + 1/256) of u = x + (U0 - X0) / 16), du cancels the texture's place in the target (View dx, dy), and
        // every texel it reads is one wrap_coord leaves where it is (REPEAT and CLAMP: inside the texture; REGION_CLAMP: inside the region).
        bool copy = false;
        const auto kept = [](int lo, int hi, int mode, std::uint32_t log2, std::uint32_t mn, std::uint32_t mx) {
            if (mode == 2) return lo >= static_cast<int>(mn) && hi <= static_cast<int>(mx);
            return mode < 2 && lo >= 0 && hi < (1 << log2);
        };
        if (c.prim == 6 && c.tme && c.fst && !c.bilinear && !c.mxl && plan.tsrc == 3u && plan.view.src[0].sx == static_cast<float>(sx) &&
            plan.view.src[0].sy == static_cast<float>(sy)) {
            const std::int64_t x0 = static_cast<std::int64_t>(v[0].x) - c.ofx, y0 = static_cast<std::int64_t>(v[0].y) - c.ofy, x1 = static_cast<std::int64_t>(v[1].x) - c.ofx,
                               y1 = static_cast<std::int64_t>(v[1].y) - c.ofy, u0 = v[0].u, v0 = v[0].v, u1 = v[1].u, v1 = v[1].v;  // sixteenths
            const Rect drawn = sprite_cells(c, v, r);
            if (x1 != x0 && y1 != y0 && u1 - u0 == x1 - x0 && v1 - v0 == y1 - y0 && !drawn.empty()) {
                const int du = static_cast<int>((u0 - x0) >> 4), dv = static_cast<int>((v0 - y0) >> 4);  // floor
                copy = du + plan.view.dx == 0 && dv + plan.view.dy == 0 && kept(drawn.x0 + du, drawn.x1 + du, c.wms, c.tw, c.minu, c.maxu) &&
                       kept(drawn.y0 + dv, drawn.y1 + dv, c.wmt, c.th, c.minv, c.maxv);
            }
        }
        if (!copy && (D.accum.cdx || D.accum.cdy)) ++D.accum.uncopied;  // (#347) an averaging read that is not a copy is drawn unmoved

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
                         destinationSlice:0
                         destinationLevel:0
                        destinationOrigin:MTLOriginMake(0, 0, 0)];
            }
            bool ok = true;
            // Two variants are one batch entry (#124), except in checked runs, which read every draw back.
            const bool pair = nvar == 2 && !p.checked && !D.options.check_targets;
            id<MTLRenderPipelineState> pso0 = nil;
            id<MTLDepthStencilState> ds0 = nil;
            DrawUniforms v0{};
            const bool reduces = c.tme && plan.tsrc == 3u && (D.options.scale_x != 1.0 || D.options.scale_y != 1.0) && reduction(c, v, plan.reads == 2);
            for (std::size_t vi = 0; vi < nvar && ok; ++vi) {
                const Variant &var = variants[vi];
                const PipeKey &k = keys[vi];
                id<MTLRenderPipelineState> pso = nil;
                bool uber = how == How::Uber || (how == How::Auto && D.options.pipelines == Options::Pipelines::Uber);
                if (how == How::Specialised) {
                    pso = specialised(*seen[vi], true);
                } else if (how == How::Auto && !uber) {
                    pso = specialised(*seen[vi], D.options.pipelines == Options::Pipelines::Sync);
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
                v.prim = k.prim, v.fpsm = static_cast<std::uint32_t>(fclass), v.atst = k.atst;
                v.abcd = static_cast<std::uint32_t>(c.a | (c.b << 2) | (c.c << 4) | (c.d << 6));
                v.tfx = static_cast<std::uint32_t>(c.tfx), v.wms = static_cast<std::uint32_t>(c.wms), v.wmt = static_cast<std::uint32_t>(c.wmt),
                v.ztst = z32 ? static_cast<std::uint32_t>(c.ztst) : 0;
                v.flags = (c.iip ? kFlagIip : 0u) | (c.fge ? kFlagFge : 0u) | (c.abe ? kFlagAbe : 0u) | (c.pabe ? kFlagPabe : 0u) | (c.colclamp ? kFlagColclamp : 0u) |
                          (ate ? kFlagAte : 0u) | (var.fail_draw ? kFlagFailDraw : 0u) | (c.date ? kFlagDate : 0u) | (c.datm ? kFlagDatm : 0u) | (c.fba ? kFlagFba : 0u) |
                          (z32 && var.zwrite ? kFlagZwrite : 0u) | (var.rgb_only ? kFlagRgbOnly : 0u) | (c.tme ? kFlagTme : 0u) | (c.tme && c.tcc ? kFlagTcc : 0u) |
                          (c.tme && c.bilinear ? kFlagBilinear : 0u) | (c.tme && c.fst ? kFlagFst : 0u) | (var.color ? kFlagColorWrite : 0u) | (k.fixed ? kFlagEmuFixed : 0u) |
                          ((sprite_point(c) && !scaled_in_place) || reduces ? kFlagSpritePoint : 0u) | (reduces ? kFlagGsTexels : 0u) | (wide16 ? kFlagColor32 : 0u) |
                          (snap0 ? kFlagSnap0 : 0u) | (copy ? kFlagCopy : 0u);
                v.blend = k.bop | (k.bsf << 2) | (k.bdf << 4);
                v.cdx = copy ? D.accum.cdx : 0, v.cdy = copy ? D.accum.cdy : 0;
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
                if (D.held_tex && !(overwrites && bcolor == D.held_tex)) flush_batch("held conversion");  // what the draw sees of its target is converted first (#303)
                const bool same = B.prims && B.color == bcolor && B.ox == rt.ox && B.oy == rt.oy && B.vw == vw && B.vh == vh && B.defer == defer_this &&
                                  B.depth == (depth ? zt->tex : nil) && B.zsrc == zsrc && B.tex == ttex && B.pso == pso_a && B.dstate == ds_a && B.per == per && B.mgx == mgx &&
                                  B.mgy == mgy && B.sc[0] == sc_x0 && B.sc[1] == sc_y0 && B.sc[2] == sc_x1 - sc_x0 && B.sc[3] == sc_y1 - sc_y0 && B.srcs[0] == plan.srcs[0] &&
                                  B.srcs[1] == plan.srcs[1] && B.srcs[2] == plan.srcs[2] && std::memcmp(&B.v, &va, sizeof va) == 0 &&
                                  std::memcmp(&B.view, &plan.view, sizeof plan.view) == 0 && B.has_clut == plan.has_clut &&
                                  (!plan.has_clut ||
                                   (B.clut_lo == plan.clut_lo && B.clut_n == plan.clut_n && std::memcmp(B.clut + plan.clut_lo, plan.clut + plan.clut_lo, plan.clut_n * 4) == 0)) &&
                                  B.two == pair && (!pair || (B.pso2 == pso && B.dstate2 == ds && std::memcmp(&B.v2, &v, sizeof v) == 0));
                if (!same) {
                    if (g_batch_census && B.prims)
                        batch_why(B, bcolor, rt.ox, rt.oy, vw, vh, defer_this, depth ? zt->tex : nil, zsrc, ttex, pso_a, ds_a, per, mgx, mgy, sc_x0, sc_y0, sc_x1 - sc_x0,
                                  sc_y1 - sc_y0, plan, va, pair, pso, ds, v);
                    if (B.prims) {
                        D.keep_held = overwrites && bcolor == D.held_tex;  // the next batch of draws that overwrite the held conversion's target (#303)
                        flush_batch("state");
                        D.keep_held = false;
                    }
                    B.color = bcolor, B.depth = depth ? zt->tex : nil, B.zsrc = zsrc, B.tex = ttex, B.htex = tex ? tex->hview : nil, B.pso = pso_a, B.dstate = ds_a, B.per = per;
                    B.two = pair, B.pso2 = pair ? pso : nil, B.dstate2 = pair ? ds : nil;
                    if (pair) B.v2 = v;
                    B.ox = rt.ox, B.oy = rt.oy, B.vw = vw, B.vh = vh, B.defer = defer_this;
                    B.vcount = c.prim == 3 || c.prim == 4 || c.prim == 5 ? 3 : 6;
                    B.mgx = mgx, B.mgy = mgy, B.sc[0] = sc_x0, B.sc[1] = sc_y0, B.sc[2] = sc_x1 - sc_x0, B.sc[3] = sc_y1 - sc_y0;
                    for (int si = 0; si < 3; ++si) B.srcs[si] = plan.srcs[si];
                    B.v = va, B.view = plan.view;
                    if (D.et.on) B.key = keys[0].pack();
                    B.has_clut = plan.has_clut, B.clut_lo = plan.clut_lo, B.clut_n = plan.clut_n;
                    if (plan.has_clut) std::memcpy(B.clut + plan.clut_lo, plan.clut + plan.clut_lo, plan.clut_n * 4);
                }
                B.verts.insert(B.verts.end(), ring, ring + nverts);
                if (D.held_tex) held_cover(bcolor, cells);
                ++B.prims;
                ++D.cur.draws;
                px_note(c, r, fetch_why);
                if (pair) ++D.cur.draws, px_note(c, r, fetch_why);
                if (defer_this) mark_strip(), ++D.atlas.strips;
                // A checked draw is read back next, a second variant outside a pair must follow the first in order, and a region copy is overwritten by the next one.
                if (p.checked || D.options.check_targets || (nvar > 1 && !pair) || !plan.copies.empty() || B.verts.size() >= 65536)
                    flush_batch("checked, unpaired variant, region copy or full");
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
                                    toBuffer:scratch(D.back, npx * 4)
                           destinationOffset:0
                      destinationBytesPerRow:r.w() * 4
                    destinationBytesPerImage:npx * 4];
                if (zt)
                    [blit copyFromTexture:zt->tex sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(r.x0, r.y0, 0) sourceSize:MTLSizeMake(r.w(), r.h(), 1)
                                        toBuffer:scratch(D.back_z, npx * 4)
                               destinationOffset:0
                          destinationBytesPerRow:r.w() * 4
                        destinationBytesPerImage:npx * 4];
                [blit endEncoding];
                wait(rb, meters::Wait::WriteBack, "checked draw");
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
        bool simple = !p.checked && !D.options.check_targets && D.options.pipelines != Options::Pipelines::Compare && (nvar == 1 || D.batch.two) && plan.copies.empty() &&
                      !plan.uv_box && !plan.by_uv && plan.tsrc != 4u && !rt.strip && !defer_this && D.batch.prims &&
                      (rt.atlas || (color.id != D.atlas.tid && color.clut_reads < 8)) && (!used_uber || D.options.pipelines == Options::Pipelines::Uber);
        // before_write is a no-op on any page only while no CLUT entry lives in these targets.
        for (std::size_t i = 0; i < D.clut_srcs.size() && simple; ++i) simple = D.clut_srcs[i].tex != color.tex && (!zt || D.clut_srcs[i].tex != zt->tex);
        if (!simple) {
            R.live = false;
            return true;
        }
        const bool more = R.live && R.setup == g_setup_generation && R.epoch == D.epoch && R.color == &color && R.zt == zt && R.atlas == rt.atlas;
        if (!more) {
            R.cpages = PageSet{}, R.zpages = PageSet{}, R.tex = PageSet{}, R.zseen = PageSet{};
            std::memset(R.cells, 0, sizeof R.cells);
            if (c.tme) {
                const std::uint32_t tw = texture_extent(c.tw, c.wms, c.minu, c.maxu), th = texture_extent(c.th, c.wmt, c.minv, c.maxv);
                for (std::uint32_t n = 0; n <= c.mxl; ++n) R.tex |= hwpages::pages_of(c.tpsm, c.lvtbp[n], c.lvtbw[n], 0, 0, std::max(tw >> n, 1u) - 1, std::max(th >> n, 1u) - 1);
            }
        }
        R.cpages |= color_pages;
        if (zwrite) R.zpages |= z_pages;
        // A texture over pages the run writes is planned differently once they are written (ownership, feedback copies).
        if (R.tex.intersects(R.cpages) || R.tex.intersects(R.zpages)) {
            R.live = false;
            return true;
        }
        R.live = true, R.setup = g_setup_generation, R.epoch = D.epoch, R.c = c, R.color = &color, R.zt = zt, R.nverts = nverts, R.sched = sched, R.zwrite = zwrite,
        R.atlas = rt.atlas;
        R.alpha_key = c.abe && !c.pabe && c.colclamp && fclass != 2 && c.c == 0 && fixed_blend(c.a, c.b, c.d).ok;
        R.tex_alpha = tex ? tex->max_alpha : c.tme ? 255u : 0u;
        R.fixed = R.alpha_key && alpha_bound(c, vertex_alpha_max, R.tex_alpha) <= 0x80;
        R.test = static_cast<int>(test), R.texel_min = texel_min, R.texel_max = texel_max;
        R.fetch_why = fetch_why;
        R.overwrites = overwrites_setup;
        run_cover(R, r, z_pages);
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
    bool tight = false;
    if (R.sched && c.prim == 6) {
        const std::int32_t x0 = static_cast<std::int32_t>(v[0].x) - c.ofx, x1 = static_cast<std::int32_t>(v[1].x) - c.ofx, y0 = static_cast<std::int32_t>(v[0].y) - c.ofy,
                           y1 = static_cast<std::int32_t>(v[1].y) - c.ofy;
        if (((x0 | x1 | y0 | y1) & 15) == 0) {
            const Rect t{std::max(std::min(x0, x1) / 16, r.x0), std::max(std::min(y0, y1) / 16, r.y0), std::min(std::max(x0, x1) / 16 - 1, r.x1),
                         std::min(std::max(y0, y1) / 16 - 1, r.y1)};
            if (!t.empty() && std::min(x0, x1) >= 0 && std::min(y0, y1) >= 0) r = t, tight = true;
        }
    }
    Target &color = *R.color;
    Target *zt = R.zt;
    const Rect cells = D.held_tex && R.overwrites ? sprite_cells(c, v, r) : Rect{0, 0, -1, -1};
    if (D.held_tex && (cells.empty() || color.tex != D.held_tex)) return false;  // the full path records the held conversion first (#303)
    // Over cells the run has drawn, none of the page checks below can fail and no mark says anything new (#359). Work waiting is checked by block, an atlas slot by its bounds.
    const bool covered = !tight && !D.held_tex && D.deferred.empty() && run_covers(R, r);
    const std::uint32_t rx0 = static_cast<std::uint32_t>(r.x0), ry0 = static_cast<std::uint32_t>(r.y0), rx1 = static_cast<std::uint32_t>(r.x1),
                        ry1 = static_cast<std::uint32_t>(r.y1);
    PageSet color_pages, new_color, z_pages;
    if (!covered) {
        // target_for would grow a target the rectangle reaches past.
        const auto fits = [&](const Target &t) {
            std::uint32_t pw, ph;
            hwpages::page_dims(t.psm, pw, ph);
            const std::uint32_t rows = static_cast<std::uint32_t>(std::max(c.scay1 + 1, r.y1 + 1));
            return std::min<std::uint32_t>((rows + ph - 1) / ph * ph, 4096) <= t.h1;
        };
        if (!fits(color) || (zt && !fits(*zt))) return false;
        color_pages = hwpages::pages_of(c.fpsm, c.fbp, c.fbw, rx0, ry0, rx1, ry1);
        // Pages the run has not drawn yet are drawn the full way below (owner, the other targets' copies), unless the run's texture reads them (planned differently then).
        new_color = color_pages.without(R.cpages);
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
        const auto held = [](const Target &t, const PageSet &pages) { return !(pages & t.pages).without(t.valid).any(); };  // ensure() would load nothing
        if (!held(color, color_pages)) return false;
        if (zt) {
            z_pages = hwpages::pages_of(c.zpsm, c.zbp, c.fbw, rx0, ry0, rx1, ry1);
            if ((R.zwrite && z_pages.without(R.zpages).intersects(R.tex)) || !held(*zt, z_pages)) return false;
        }
        if (!R.atlas && D.atlas.dirty.any() && (color_pages.intersects(D.atlas.dirty) || (R.zwrite && z_pages.intersects(D.atlas.dirty)))) return false;
    }
    std::uint32_t vertex_alpha_max = 0;
    for (int i = 0; i < nverts; ++i) vertex_alpha_max = std::max<std::uint32_t>(vertex_alpha_max, v[i].a);
    if (R.alpha_key && (alpha_bound(c, vertex_alpha_max, R.tex_alpha) <= 0x80) != R.fixed) return false;
    if (c.ate && c.atst >= 2 && static_cast<int>(alpha_test(c, v, nverts, R.texel_min, R.texel_max)) != R.test) return false;  // drawn by another pipeline (#409)
    // What the full path records for it: its vertices in the batch, its pages drawn.
    Draws::Batch &B = D.batch;
    for (int i = 0; i < nverts; ++i) {
        const Vertex &s = v[i];
        B.verts.push_back(
            HwVertex{s.x, s.y, s.z,
                     static_cast<std::uint32_t>(s.r) | (static_cast<std::uint32_t>(s.g) << 8) | (static_cast<std::uint32_t>(s.b) << 16) | (static_cast<std::uint32_t>(s.a) << 24),
                     s.f, s.q, s.s, s.t, s.u, s.v});
    }
    ++B.prims;
    ++D.cur.draws;
    if (D.held_tex) held_cover(color.tex, cells);
    px_note(c, r, R.fetch_why);
    if (B.two) ++D.cur.draws, px_note(c, r, R.fetch_why);  // the fail variant's draw (#124)
    Totals &T = D.totals;
    ++T.draws, ++T.drawn, ++T.fast;
    D.pending.active = false;
    if (R.atlas) atlas_cover(c, r);
    if (!covered) {
        // drawn(), cheaper on the run's pages: they are this target's already and no other target holds them.
        const auto mark = [&](Target &t, const PageSet &pages, const PageSet &fresh, PageSet &run_pages, const DrawnRect *box) {
            if (fresh.any()) {
                drawn(t, pages, box);
                run_pages |= fresh;
                return;
            }
            bump_drawn(pages, box);
            D.synced.remove(pages);
            if (t.tall) tall_drawn(pages, box);
            T.t_draw_pages += pages.count();
        };
        const DrawnRect cbox{c.fpsm, c.fbp, c.fbw, rx0, ry0, rx1, ry1}, zbox{c.zpsm, c.zbp, c.fbw, rx0, ry0, rx1, ry1};
        mark(color, color_pages, new_color, R.cpages, R.atlas ? nullptr : &cbox);
        if (R.zwrite) mark(*zt, z_pages, z_pages.without(R.zpages), R.zpages, &zbox);
        if (R.atlas) D.atlas.dirty |= color_pages;
        run_cover(R, r, z_pages);
    }
    D.drew = true;
    if (B.verts.size() >= 65536) flush_batch("full");
    return true;
}

}  // namespace ps2::gs::hwdraw
