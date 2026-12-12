// PS2_HW_DUMP_TEXTURES: the texture dump, a diagnostic. Per frame, which textures, CLUTs and screen areas the draws used,
// written as PNGs and text lists (texdump, texdump_prim, texdump_vblank, write_png); PS2_HW_DUMP_HIDE=fonts drops font draws.
// Part of hwdraw (draw.hpp); what the draw_*.mm files share is in draw_state.hpp (#261, #293).

#include "draw_state.hpp"

namespace ps2::gs::hwdraw::detail {

TexDump *texdump() {
    static TexDump *d = []() -> TexDump * {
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
        t->areas = open("areas.tsv", "frame\tfbp\tid\tclut\tmmag\tmxl\tmmin\tlcm\tl\tk\tprims\tarea\tx0\ty0\tx1\ty1\n");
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
        z.insert(z.end(), {static_cast<std::uint8_t>(last), static_cast<std::uint8_t>(n), static_cast<std::uint8_t>(n >> 8), static_cast<std::uint8_t>(~n),
                           static_cast<std::uint8_t>(~n >> 8)});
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
                std::fprintf(T.textures, "%016llx\ttarget\t%llu\t%X\t%u\t%02X\t%u\t%u\t%X\t%02X\t%u\t%u\n", static_cast<unsigned long long>(s.id),
                             static_cast<unsigned long long>(D.frame), c.tbp, c.tbw, c.tpsm, w, h, owner->bp, owner->psm, owner->w1, owner->h1);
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
            std::fprintf(T.cluts, "%016llx\t%016llx\t%llu\t%02X\t%u\t%X\t", static_cast<unsigned long long>(s.id), static_cast<unsigned long long>(clut),
                         static_cast<unsigned long long>(D.frame), c.cpsm, c.csa, static_cast<std::uint32_t>(cx.tex0 >> 37) & 0x3FFFu);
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
    // The draw's mipmap state (TEX1), as the renderer reads it: MXL 0 is the base level only (#310).
    const std::uint32_t mip = c.mxl | c.mmin << 3 | (c.lcm ? 1u : 0u) << 6 | c.lshift << 7 | (static_cast<std::uint32_t>(c.k) & 0xFFFu) << 9;
    TexDump::Area &a = T.frame[{c.fbp, s.id, clut, c.bilinear ? 1u : 0u, mip}];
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
    for (const auto &[k, a] : T.frame) {
        const std::uint32_t mip = std::get<4>(k);
        const int lk = static_cast<int>(static_cast<std::int16_t>(static_cast<std::uint16_t>((mip >> 9) << 4)) >> 4);   // K, signed, in sixteenths
        std::fprintf(T.areas, "%llu\t%X\t%016llx\t%016llx\t%u\t%u\t%u\t%u\t%u\t%d\t%llu\t%.0f\t%d\t%d\t%d\t%d\n", static_cast<unsigned long long>(g->frame), std::get<0>(k),
                     static_cast<unsigned long long>(std::get<1>(k)), static_cast<unsigned long long>(std::get<2>(k)), std::get<3>(k), mip & 7u, (mip >> 3) & 7u, (mip >> 6) & 1u,
                     (mip >> 7) & 3u, lk, static_cast<unsigned long long>(a.prims), a.px, a.x0, a.y0, a.x1, a.y1);
    }
    T.frame.clear();
    for (std::FILE *f : {T.textures, T.cluts, T.areas, T.uploads}) std::fflush(f);
}

}  // namespace ps2::gs::hwdraw::detail
