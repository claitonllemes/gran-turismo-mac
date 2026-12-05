// gs-replay --metal prototype, recording on the GS thread: GS pages and who wrote them, render targets, textures decoded from GS
// memory, batches and passes per frame, and the entry points start / draw / transfer / clut_load / vblank (proto.hpp).
// Part of hwproto; what the proto*.mm files share is in proto_state.hpp (#293).

#include "proto_state.hpp"

namespace ps2::gs::hwproto {

bool g_on = false;

namespace detail {

// ---------------------------------------------------------------------------------------------
// GS memory in 8 KB pages, as the census (#56 part 1) tracks it.

std::uint32_t bits(std::uint32_t psm) {
    switch (psm) {
    case PSMCT16:
    case PSMCT16S:
    case PSMZ16:
    case PSMZ16S: return 16;
    case PSMCT24:
    case PSMZ24: return 24;
    case PSMT8:
    case PSMT8H: return 8;
    case PSMT4:
    case PSMT4HL:
    case PSMT4HH: return 4;
    default: return 32;
    }
}

bool indexed(std::uint32_t psm) { return psm == PSMT8 || psm == PSMT4 || psm == PSMT8H || psm == PSMT4HL || psm == PSMT4HH; }

void page_size(std::uint32_t psm, std::uint32_t &pw, std::uint32_t &ph) {
    pw = 64;
    ph = 32;
    if (psm == PSMT8) pw = 128, ph = 64;
    else if (psm == PSMT4) pw = 128, ph = 128;
    else if (bits(psm) == 16) ph = 64;
}

// Pages a rectangle (inclusive, in pixels) of a buffer covers; bp in 256-byte blocks.
Pages pages(std::uint32_t bp, std::uint32_t bw, std::uint32_t psm, int x0, int y0, int x1, int y1) {
    Pages out;
    x0 = std::clamp(x0, 0, 2047), x1 = std::clamp(x1, 0, 2047), y0 = std::clamp(y0, 0, 2047), y1 = std::clamp(y1, 0, 2047);
    if (x1 < x0 || y1 < y0) return out;
    std::uint32_t pw, ph;
    page_size(psm, pw, ph);
    const std::uint32_t per_row = std::max<std::uint32_t>(1, std::max<std::uint32_t>(bw, 1) * 64 / pw);
    for (std::uint32_t py = static_cast<std::uint32_t>(y0) / ph; py <= static_cast<std::uint32_t>(y1) / ph; ++py)
        for (std::uint32_t px = static_cast<std::uint32_t>(x0) / pw; px <= static_cast<std::uint32_t>(x1) / pw; ++px) {
            const std::uint32_t address = bp * 256 + (px + py * per_row) * 8192;
            out.set((address >> 13) & 511);
            if (bp & 31) out.set(((address >> 13) + 1) & 511);
        }
    return out;
}

std::uint64_t mix(std::uint64_t h, std::uint64_t v) {
    h ^= v + 0x9E3779B97F4A7C15ull + (h << 6) + (h >> 2);
    h ^= h >> 31;
    h *= 0xBF58476D1CE4E5B9ull;
    return h ^ (h >> 29);
}

PageInfo g_pages[512];
std::uint64_t g_stamp = 1;

std::uint64_t page_hash(std::uint32_t p) {
    PageInfo &page = g_pages[p];
    if (page.hashed != page.stamp) {
        const std::uint8_t *at = memory() + static_cast<std::size_t>(p) * 8192;
        std::uint64_t h = 0x84222325CBF29CE4ull;
        for (std::size_t i = 0; i < 8192; i += 8) {
            std::uint64_t v;
            std::memcpy(&v, at + i, 8);
            h = (h ^ v) * 0x100000001B3ull;
            h ^= h >> 29;
        }
        page.hash = h;
        page.hashed = page.stamp;
    }
    return page.hash;
}

void mark(const Pages &p, Writer who, int target) {
    ++g_stamp;
    p.each([&](std::uint32_t i) {
        g_pages[i].writer = who;
        g_pages[i].target = target;
        g_pages[i].stamp = g_stamp;
    });
}

bool drawn(const PageInfo &p) { return p.writer == kColor || p.writer == kDepth; }

// ---------------------------------------------------------------------------------------------
// Render targets: one texture per base page, width and kind. CT32 and CT24 share one (CT24 does not
// write alpha); a 16-bit target and a Z buffer are textures of their own.

std::vector<Target> g_targets;
std::map<std::uint64_t, int> g_target_of;

int target_of(std::uint32_t page, std::uint32_t bw, Kind kind) {
    bw = std::max<std::uint32_t>(bw, 1);
    const std::uint64_t key = page | (static_cast<std::uint64_t>(bw) << 16) | (static_cast<std::uint64_t>(kind) << 32);
    auto it = g_target_of.find(key);
    if (it != g_target_of.end()) return it->second;
    g_targets.push_back(Target{page, bw, kind});
    return g_target_of[key] = static_cast<int>(g_targets.size() - 1);
}

// The pixel of a 32-bit target that holds GS byte address `a`; false when it falls outside.
std::vector<std::uint32_t> g_inverse32;  // word in a page -> x | y << 8

void build_inverse() {
    if (!g_inverse32.empty()) return;
    g_inverse32.assign(2048, 0);
    for (std::uint32_t y = 0; y < 32; ++y)
        for (std::uint32_t x = 0; x < 64; ++x) g_inverse32[(address32(0, 1, x, y) & 8191) >> 2] = x | (y << 8);
}

void pixel_of(const Target &t, std::uint32_t a, std::uint32_t &x, std::uint32_t &y) {
    const std::uint32_t rel = (a - t.page * 8192u) & ((4u << 20) - 1);
    const std::uint32_t page = rel >> 13, xy = g_inverse32[(rel & 8191) >> 2];
    x = (page % t.bw) * 64 + (xy & 63);
    y = (page / t.bw) * 32 + (xy >> 8);
}

// ---------------------------------------------------------------------------------------------
// Recording.

std::vector<Frame> g_frames;
Frame g_cur;
bool g_started = false;

struct Open {
    bool open = false;
    std::uint64_t prim = 0, texa = 0, colclamp = 0, pabe = 0, dthe = 0, fogcol = 0, clut = 0;
    int ctx = 0;
    Context c{};
    Batch b;
    float u0 = 0, v0 = 0, u1 = 0, v1 = 0;
    float bx0 = 0, by0 = 0, bx1 = 0, by1 = 0;
    bool uv_bad = false;
} g_open;

int g_pass = -1;  // the open pass of g_cur, or -1
struct Clut {
    std::uint64_t serial = 0;
    bool rendered = false;
    int target = -1;
    Pages pages;
    std::uint32_t coords[512] = {};
} g_clut;

std::vector<Decoded> g_decoded;
std::unordered_map<std::uint64_t, int> g_decoded_of;
std::uint64_t g_decode_ms_us = 0;
// CPU time spent recording (the entry points the GS thread calls) and, apart, the part that only the checks need (the pre-LUT memory snapshot, the CPU renderer's answer per strip).
double g_record_us = 0, g_check_us = 0;
struct Timed {
    std::chrono::steady_clock::time_point t0 = std::chrono::steady_clock::now();
    double &sink;
    explicit Timed(double &s) : sink(s) {}
    ~Timed() { sink += std::chrono::duration<double, std::micro>(std::chrono::steady_clock::now() - t0).count(); }
};

std::uint32_t expand16(std::uint32_t c, std::uint32_t ta0, std::uint32_t ta1, bool aem) {
    const std::uint32_t r = (c & 0x1Fu) << 3, g = ((c >> 5) & 0x1Fu) << 3, b = ((c >> 10) & 0x1Fu) << 3;
    const std::uint32_t a = (c & 0x8000u) ? ta1 : (aem && !(c & 0x7FFFu)) ? 0u : ta0;
    return r | (g << 8) | (b << 16) | (a << 24);
}

// The whole texture (2^TW x 2^TH, at most 1024 a side) as RGBA, decoded from GS memory as the CPU
// renderer's fetch() reads it; cached by TEX0, TEXA, the CLUT and the contents of its pages.
int decode(const Context &c, std::uint64_t texa, const Pages &tex_pages, bool indices_only = false) {
    const std::uint64_t tex0 = c.tex0;
    const std::uint32_t tbp = static_cast<std::uint32_t>(tex0) & 0x3FFFu, tbw = static_cast<std::uint32_t>(tex0 >> 14) & 0x3Fu;
    const std::uint32_t tpsm = static_cast<std::uint32_t>(tex0 >> 20) & 0x3Fu;
    const std::uint32_t tw = 1u << std::min<std::uint32_t>((tex0 >> 26) & 15u, 10u), th = 1u << std::min<std::uint32_t>((tex0 >> 30) & 15u, 10u);
    const std::uint32_t cpsm = static_cast<std::uint32_t>(tex0 >> 51) & 0xFu, csa = static_cast<std::uint32_t>(tex0 >> 56) & 0x1Fu;
    std::uint64_t key = mix(mix(indices_only ? 1 : 0, tex0 & ((1ull << 34) - 1)), texa);
    if (indexed(tpsm) && !indices_only) {
        key = mix(key, cpsm | (csa << 8));
        const bool eight = tpsm == PSMT8 || tpsm == PSMT8H;
        const std::uint32_t lo = eight ? 0u : (csa & 15u) * 16u, n = eight ? 256u : 16u;
        for (std::uint32_t i = lo; i < lo + n; ++i) key = mix(key, g_state.clut[i]);
    }
    tex_pages.each([&](std::uint32_t p) { key = mix(key, page_hash(p)); });
    auto it = g_decoded_of.find(key);
    if (it != g_decoded_of.end()) return it->second;
    const auto t0 = std::chrono::steady_clock::now();
    Decoded d;
    d.w = tw;
    d.h = th;
    d.rgba.resize(static_cast<std::size_t>(tw) * th);
    const std::uint32_t ta0 = static_cast<std::uint32_t>(texa) & 0xFFu, ta1 = static_cast<std::uint32_t>(texa >> 32) & 0xFFu;
    const bool aem = (texa >> 15) & 1u;
    const bool clut16 = !(cpsm == PSMCT32 || cpsm == PSMCT24);
    for (std::uint32_t y = 0; y < th; ++y)
        for (std::uint32_t x = 0; x < tw; ++x) {
            const std::uint32_t raw = read_pixel(tpsm, tbp, tbw, x, y);
            std::uint32_t out;
            if (indices_only) {
                d.rgba[static_cast<std::size_t>(y) * tw + x] = raw & 255u;
                continue;
            }
            switch (tpsm) {
            case PSMCT32:
            case PSMZ32: out = raw; break;
            case PSMCT24:
            case PSMZ24: out = (raw & 0xFFFFFFu) | (((aem && !(raw & 0xFFFFFFu)) ? 0u : ta0) << 24); break;
            case PSMCT16:
            case PSMCT16S:
            case PSMZ16:
            case PSMZ16S: out = expand16(raw, ta0, ta1, aem); break;
            case PSMT8:
            case PSMT8H: {
                const std::uint32_t e = g_state.clut[raw & 255u];
                out = clut16 ? expand16(e, ta0, ta1, aem) : e;
                break;
            }
            case PSMT4:
            case PSMT4HL:
            case PSMT4HH: {
                const std::uint32_t e = g_state.clut[((csa & 15u) * 16u + (raw & 15u)) & 511u];
                out = clut16 ? expand16(e, ta0, ta1, aem) : e;
                break;
            }
            default: out = raw; break;
            }
            d.rgba[static_cast<std::size_t>(y) * tw + x] = out;
        }
    g_decoded.push_back(std::move(d));
    g_decode_ms_us += static_cast<std::uint64_t>(std::chrono::duration<double, std::micro>(std::chrono::steady_clock::now() - t0).count());
    return g_decoded_of[key] = static_cast<int>(g_decoded.size() - 1);
}

void texel_range(float lo, float hi, bool bad, std::uint32_t size, std::uint32_t mode, std::uint32_t min, std::uint32_t max, int &a, int &b) {
    const int last = static_cast<int>(std::min<std::uint32_t>(size, 2048)) - 1;
    a = 0;
    b = last;
    if (mode == 2) {
        a = static_cast<int>(min);
        b = std::min<int>(static_cast<int>(max), last);
        if (!bad) {
            a = std::max(a, static_cast<int>(std::floor(lo)));
            b = std::min(b, static_cast<int>(std::floor(hi)));
        }
        if (b < a) a = b = std::clamp(static_cast<int>(min), 0, last);
        return;
    }
    if (mode == 3) {
        a = std::min<int>(static_cast<int>(max), last);
        b = std::min<int>(static_cast<int>(max | min), last);
        return;
    }
    if (bad) return;
    const int l = static_cast<int>(std::floor(lo)), h = static_cast<int>(std::floor(hi));
    if (mode == 1) {
        a = std::clamp(l, 0, last);
        b = std::clamp(h, 0, last);
    } else if (l >= 0 && h <= last) {
        a = l;
        b = h;
    }
}

void close_pass() { g_pass = -1; }

void flush() {
    Open &o = g_open;
    if (!o.open) return;
    o.open = false;
    Batch b = o.b;
    Frame &f = g_cur;
    b.count = static_cast<std::uint32_t>(f.v.size()) - b.first;
    const Context &c = b.c;
    const std::uint64_t prim = b.prim;
    const bool tme = (prim >> 4) & 1u;
    const std::uint32_t fbp = static_cast<std::uint32_t>(c.frame) & 0x1FFu, fbw = static_cast<std::uint32_t>(c.frame >> 16) & 0x3Fu;
    const std::uint32_t fpsm = static_cast<std::uint32_t>(c.frame >> 24) & 0x3Fu, fbmsk = static_cast<std::uint32_t>(c.frame >> 32);
    const std::uint32_t zbp = static_cast<std::uint32_t>(c.zbuf) & 0x1FFu, zpsm = 0x30u | (static_cast<std::uint32_t>(c.zbuf >> 24) & 0xFu);
    const bool zmsk = (c.zbuf >> 32) & 1u;
    const std::uint32_t t = static_cast<std::uint32_t>(c.test);
    const bool ate = t & 1u, zte = (t >> 16) & 1u;
    const std::uint32_t atst = (t >> 1) & 7u, afail = (t >> 12) & 3u;

    const std::uint32_t sc0x = static_cast<std::uint32_t>(c.scissor) & 0x7FFu, sc1x = static_cast<std::uint32_t>(c.scissor >> 16) & 0x7FFu;
    const std::uint32_t sc0y = static_cast<std::uint32_t>(c.scissor >> 32) & 0x7FFu, sc1y = static_cast<std::uint32_t>(c.scissor >> 48) & 0x7FFu;
    const int bx0 = static_cast<int>(std::floor(o.bx0)), by0 = static_cast<int>(std::floor(o.by0));
    b.x0 = std::max(bx0, static_cast<int>(sc0x)), b.y0 = std::max(by0, static_cast<int>(sc0y));
    b.x1 = std::min(std::max(bx0, static_cast<int>(std::ceil(o.bx1)) - 1), static_cast<int>(sc1x));
    b.y1 = std::min(std::max(by0, static_cast<int>(std::ceil(o.by1)) - 1), static_cast<int>(sc1y));
    if (b.x1 < b.x0 || b.y1 < b.y0 || !b.count) {
        f.v.resize(b.first);
        return;
    }

    const bool never_color = ate && atst == 0 && afail == 2;
    b.color_write = fbmsk != 0xFFFFFFFFu && !never_color;
    const std::uint32_t ztst = (t >> 17) & 3u;
    b.z_write = zte && !zmsk && !(ate && atst == 0 && (afail == 1 || afail == 3));
    const bool z_reads = zte && ztst >= 2;
    b.color = target_of(fbp, fbw, bits(fpsm) == 16 ? kColor16 : kColor32);
    b.z = (z_reads || b.z_write) ? target_of(zbp, fbw, kZ) : -1;
    g_targets[b.color].rows = std::max(g_targets[b.color].rows, b.y1 + 1);
    g_targets[b.color].cols = std::max(g_targets[b.color].cols, b.x1 + 1);
    if (b.z >= 0) {
        g_targets[b.z].rows = std::max(g_targets[b.z].rows, b.y1 + 1);
        g_targets[b.z].cols = std::max(g_targets[b.z].cols, b.x1 + 1);
    }
    Pages color_pages, z_pages;
    if (b.color_write) color_pages = pages(fbp * 32, fbw, fpsm, b.x0, b.y0, b.x1, b.y1);
    if (b.z >= 0) z_pages = pages(zbp * 32, fbw, zpsm, b.x0, b.y0, b.x1, b.y1);
    b.w = color_pages;
    if (b.z_write) b.w |= z_pages;
    Pages z_read;
    if (z_reads && !b.z_write) z_read = z_pages;

    if (tme) {
        const std::uint32_t tbp = static_cast<std::uint32_t>(c.tex0) & 0x3FFFu, tbw = static_cast<std::uint32_t>(c.tex0 >> 14) & 0x3Fu;
        const std::uint32_t tpsm = static_cast<std::uint32_t>(c.tex0 >> 20) & 0x3Fu;
        const std::uint32_t tw = 1u << std::min<std::uint32_t>((c.tex0 >> 26) & 15u, 11u), th = 1u << std::min<std::uint32_t>((c.tex0 >> 30) & 15u, 11u);
        int u0, u1, v0, v1;
        texel_range(o.u0, o.u1, o.uv_bad, tw, c.clamp & 3u, (c.clamp >> 4) & 0x3FFu, (c.clamp >> 14) & 0x3FFu, u0, u1);
        texel_range(o.v0, o.v1, o.uv_bad, th, (c.clamp >> 2) & 3u, (c.clamp >> 24) & 0x3FFu, (c.clamp >> 34) & 0x3FFu, v0, v1);
        const Pages tex_pages = pages(tbp, tbw, tpsm, u0, v0, u1, v1);
        Pages gpu;
        int source = -1;
        tex_pages.each([&](std::uint32_t p) {
            if (drawn(g_pages[p])) {
                gpu.set(p);
                if (source < 0) source = g_pages[p].target;
            }
        });
        const bool clut_drawn = indexed(tpsm) && g_clut.rendered;
        if (clut_drawn) b.r |= g_clut.pages;
        if (source >= 0) {
            b.r |= gpu;
            b.src_target = source;
            const Target &st = g_targets[source];
            const bool same_layout = st.kind == kColor32 && (tpsm == PSMCT32 || tpsm == PSMCT24);
            if (same_layout && std::max<std::uint32_t>(tbw, 1) == st.bw && (tbp & 31u) == 0 && tbp / 32 >= st.page) {
                const std::uint32_t delta = tbp / 32 - st.page;
                b.src = kSrcTarget;
                b.ox = static_cast<int>((delta % st.bw) * 64);
                b.oy = static_cast<int>((delta / st.bw) * 32);
            } else if (st.kind == kColor32 && (tpsm == PSMCT32 || tpsm == PSMCT24 || tpsm == PSMT8 || tpsm == PSMT4)) {
                b.src = kSrcView;
                if (f.pre_lut.empty()) {
                    Timed check(g_check_us);
                    // The batch's own prims are already drawn by the CPU renderer, but they write the
                    // scratch target, not the scene.
                    f.pre_lut.assign(memory(), memory() + kMemorySize);
                    f.lut_scene = source;
                }
                b.view = tpsm == PSMCT32 ? 0 : tpsm == PSMCT24 ? 1 : tpsm == PSMT8 ? 2 : 3;
                if (indexed(tpsm)) {
                    b.clut_offset = static_cast<std::uint32_t>(f.clut.size());
                    if (clut_drawn) {
                        b.clut_kind = 1;
                        b.clut_target = g_clut.target;
                        f.clut.insert(f.clut.end(), std::begin(g_clut.coords), std::end(g_clut.coords));
                    } else {
                        b.clut_kind = 0;
                        f.clut.insert(f.clut.end(), std::begin(g_state.clut), std::end(g_state.clut));
                    }
                }
            } else {
                // Another layout this prototype does not address (a Z buffer or a 16-bit target read
                // as a texture): sampled in place, which costs the same.
                b.src = kSrcTarget;
            }
        } else if (clut_drawn && (tpsm == PSMT8 || tpsm == PSMT4)) {
            // Uploaded indices, palette drawn by the GS: the lookup has to happen in the shader.
            b.src = kSrcIndexed;
            b.view = tpsm == PSMT8 ? 2 : 3;
            b.tex = decode(c, b.texa, tex_pages, true);
            b.clut_kind = 1;
            b.clut_target = g_clut.target;
            b.clut_offset = static_cast<std::uint32_t>(f.clut.size());
            f.clut.insert(f.clut.end(), std::begin(g_clut.coords), std::end(g_clut.coords));
            if (!f.pre_lut.empty()) {
                Timed check(g_check_us);
                const Target &ct = g_targets[static_cast<std::size_t>(b.color)];
                const int w = b.x1 - b.x0 + 1, h = b.y1 - b.y0 + 1;
                b.post.resize(static_cast<std::size_t>(w) * h);
                for (int y = 0; y < h; ++y)
                    for (int x = 0; x < w; ++x)
                        b.post[static_cast<std::size_t>(y) * w + x] =
                            read_pixel(PSMCT32, ct.page * 32, ct.bw, static_cast<std::uint32_t>(b.x0 + x), static_cast<std::uint32_t>(b.y0 + y));
            }
        } else {
            b.src = kSrcDecoded;
            b.tex = decode(c, b.texa, tex_pages);
        }
    }

    // Straightforward passes: a pass ends on a switch of target or Z buffer, and when a batch reads
    // pages the pass has drawn (a texture or a CLUT).
    if (g_pass >= 0) {
        const Pass &p = f.p[static_cast<std::size_t>(g_pass)];
        if (b.color != p.color || (b.z >= 0 && p.z >= 0 && b.z != p.z) || b.r.meets(p.w)) close_pass();
    }
    if (g_pass < 0) {
        f.p.emplace_back();
        f.p.back().color = b.color;
        g_pass = static_cast<int>(f.p.size() - 1);
    }
    Pass &p = f.p[static_cast<std::size_t>(g_pass)];
    if (b.z >= 0 && p.z < 0) p.z = b.z;
    p.r |= b.r;
    p.r |= z_read;
    p.w |= b.w;
    if (b.z_write) p.wz |= z_pages;
    p.x0 = std::min(p.x0, b.x0), p.y0 = std::min(p.y0, b.y0), p.x1 = std::max(p.x1, b.x1), p.y1 = std::max(p.y1, b.y1);
    b.pass = g_pass;
    p.batches.push_back(static_cast<int>(f.b.size()));
    f.b.push_back(b);
    if (b.color_write) mark(color_pages, kColor, b.color);
    if (b.z_write) mark(z_pages, kDepth, b.z);
}

std::uint32_t pack(const Vertex &v) {
    return static_cast<std::uint32_t>(v.r) | (static_cast<std::uint32_t>(v.g) << 8) | (static_cast<std::uint32_t>(v.b) << 16) | (static_cast<std::uint32_t>(v.a) << 24);
}

}  // namespace detail

using namespace detail;

void start(std::uint64_t frame) {
    g_on = true;
    build_inverse();
    g_cur = Frame{};
    g_cur.number = frame;
    g_started = true;
}

void draw(const State &s, const Vertex *v, int n) {
    if (!g_started) return;
    Timed timed(g_record_us);
    const std::uint64_t prim = (s.prmodecont & 1u) ? s.prim : ((s.prim & 7u) | (s.prmode & ~7ull));
    const int ci = static_cast<int>(prim >> 9) & 1;
    const Context &x = s.ctx[ci];
    Open &o = g_open;
    const std::uint32_t type = static_cast<std::uint32_t>(prim) & 7u;
    if (type == 7) return;
    if (!o.open || o.prim != (prim & 0x7FFu) || o.ctx != ci || std::memcmp(&o.c, &x, sizeof x) != 0 || o.texa != s.texa || o.colclamp != s.colclamp || o.pabe != s.pabe ||
        o.dthe != s.dthe || o.fogcol != s.fogcol || o.clut != g_clut.serial) {
        flush();
        o = Open{};
        o.open = true;
        o.prim = prim & 0x7FFu;
        o.ctx = ci;
        o.c = x;
        o.texa = s.texa;
        o.colclamp = s.colclamp;
        o.pabe = s.pabe;
        o.dthe = s.dthe;
        o.fogcol = s.fogcol;
        o.clut = g_clut.serial;
        o.b.first = static_cast<std::uint32_t>(g_cur.v.size());
        o.b.topo = (type >= 3 && type <= 6) ? 0 : (type == 1 || type == 2) ? 1 : 2;
        o.b.prim = prim & 0x7FFu;
        o.b.c = x;
        o.b.texa = s.texa;
        o.b.colclamp = s.colclamp;
        o.b.pabe = s.pabe;
        o.b.fogcol = s.fogcol;
        o.bx0 = o.by0 = o.u0 = o.v0 = 1e30f;
        o.bx1 = o.by1 = o.u1 = o.v1 = -1e30f;
    }
    const bool fst = (prim >> 8) & 1u, iip = (prim >> 3) & 1u;
    const float ox = static_cast<float>(x.xyoffset & 0xFFFFu), oy = static_cast<float>((x.xyoffset >> 32) & 0xFFFFu);
    const float tw = static_cast<float>(1u << std::min<std::uint32_t>((x.tex0 >> 26) & 15u, 10u));
    const float th = static_cast<float>(1u << std::min<std::uint32_t>((x.tex0 >> 30) & 15u, 10u));
    const std::uint32_t zpsm = 0x30u | (static_cast<std::uint32_t>(x.zbuf >> 24) & 0xFu);
    const auto zf = [&](std::uint32_t z) -> float {
        if (zpsm == PSMZ24) return static_cast<float>(static_cast<double>(z & 0xFFFFFFu) / 16777216.0);
        if (bits(zpsm) == 16) return static_cast<float>(static_cast<double>(z & 0xFFFFu) / 65536.0);
        return static_cast<float>(static_cast<double>(z) / 4294967296.0);
    };
    const auto make = [&](const Vertex &p, const Vertex &colour) {
        Vtx out;
        out.x = (static_cast<float>(p.x) - ox) / 16.0f;
        out.y = (static_cast<float>(p.y) - oy) / 16.0f;
        out.z = zf(p.z);
        if (fst) {
            out.s = static_cast<float>(p.u) / 16.0f / tw;
            out.t = static_cast<float>(p.v) / 16.0f / th;
            out.q = 1.0f;
        } else {
            out.s = p.s;
            out.t = p.t;
            out.q = p.q == 0.0f ? 1.0f : p.q;
        }
        out.fog = p.f;
        out.rgba = pack(colour);
        o.bx0 = std::min(o.bx0, out.x), o.by0 = std::min(o.by0, out.y), o.bx1 = std::max(o.bx1, out.x), o.by1 = std::max(o.by1, out.y);
        const float u = out.s / out.q * tw, w = out.t / out.q * th;
        if (!std::isfinite(u) || !std::isfinite(w)) o.uv_bad = true;
        else o.u0 = std::min(o.u0, u), o.v0 = std::min(o.v0, w), o.u1 = std::max(o.u1, u), o.v1 = std::max(o.v1, w);
        return out;
    };
    std::vector<Vtx> &vs = g_cur.v;
    if (type >= 3 && type <= 5) {
        if (n < 3) return;
        for (int i = 0; i < 3; ++i) vs.push_back(make(v[i], iip ? v[i] : v[2]));
    } else if (type == 6) {
        Vtx a = make(v[0], v[1]), b = make(v[1], v[1]);
        a.z = b.z;
        a.q = b.q;
        a.fog = b.fog;
        Vtx c1 = a, c2 = a;
        c1.x = b.x, c1.s = b.s;
        c2.y = b.y, c2.t = b.t;
        vs.push_back(a);
        vs.push_back(c1);
        vs.push_back(c2);
        vs.push_back(c2);
        vs.push_back(c1);
        vs.push_back(b);
    } else if (type == 1 || type == 2) {
        vs.push_back(make(v[0], iip ? v[0] : v[1]));
        vs.push_back(make(v[1], v[1]));
    } else {
        vs.push_back(make(v[0], v[0]));
    }
}

void transfer(const State &s, std::uint64_t trxdir) {
    if (!g_started) return;
    Timed timed(g_record_us);
    flush();
    const std::uint32_t dir = static_cast<std::uint32_t>(trxdir) & 3u;
    if (dir == 3) return;
    const std::uint64_t buf = s.bitbltbuf, pos = s.trxpos, reg = s.trxreg;
    const std::uint32_t dbp = static_cast<std::uint32_t>(buf >> 32) & 0x3FFFu, dbw = static_cast<std::uint32_t>(buf >> 48) & 0x3Fu,
                        dpsm = static_cast<std::uint32_t>(buf >> 56) & 0x3Fu;
    const int dx = static_cast<int>((pos >> 32) & 0x7FFu), dy = static_cast<int>((pos >> 48) & 0x7FFu);
    const int w = static_cast<int>(reg & 0xFFFu), h = static_cast<int>((reg >> 32) & 0xFFFu);
    if (!w || !h) return;
    if (dir == 1) {
        close_pass();
        return;
    }
    // Uploads (and local copies, which these captures do not have) become texture data again.
    const Pages dst = pages(dbp, dbw, dpsm, dx, dy, dx + w - 1, dy + h - 1);
    if (g_pass >= 0) {
        const Pass &p = g_cur.p[static_cast<std::size_t>(g_pass)];
        if (dst.meets(p.w) || dst.meets(p.r)) close_pass();
    }
    mark(dst, kUpload, -1);
}

void clut_load(std::uint64_t tex0, std::uint64_t texclut) {
    if (!g_started) return;
    Timed timed(g_record_us);
    flush();
    const std::uint32_t psm = static_cast<std::uint32_t>(tex0 >> 20) & 0x3Fu, cbp = static_cast<std::uint32_t>(tex0 >> 37) & 0x3FFFu;
    const std::uint32_t cpsm = static_cast<std::uint32_t>(tex0 >> 51) & 0xFu, csm = static_cast<std::uint32_t>(tex0 >> 55) & 1u,
                        csa = static_cast<std::uint32_t>(tex0 >> 56) & 0x1Fu;
    const bool eight = psm == PSMT8 || psm == PSMT8H;
    const std::uint32_t cformat = cpsm == 0 ? PSMCT32 : cpsm;
    const std::uint32_t cbw = static_cast<std::uint32_t>(texclut) & 0x3Fu, cou = (static_cast<std::uint32_t>(texclut) >> 6) & 0x3Fu,
                        cov = (static_cast<std::uint32_t>(texclut) >> 12) & 0x3FFu;
    Pages src;
    if (csm) src = pages(cbp, cbw, cformat, static_cast<int>(cou * 16), static_cast<int>(cov), static_cast<int>(cou * 16 + (eight ? 255 : 15)), static_cast<int>(cov));
    else src = pages(cbp, 1, cformat, 0, 0, eight ? 15 : 7, eight ? 15 : 1);
    ++g_clut.serial;
    g_clut.rendered = false;
    g_clut.pages = Pages{};
    g_clut.target = -1;
    src.each([&](std::uint32_t p) {
        if (drawn(g_pages[p])) {
            g_clut.pages.set(p);
            if (g_clut.target < 0) g_clut.target = g_pages[p].target;
        }
    });
    if (g_clut.target < 0 || g_targets[g_clut.target].kind != kColor32) {
        g_clut.target = -1;
        return;
    }
    g_clut.rendered = true;
    if (g_pass >= 0 && g_clut.pages.meets(g_cur.p[static_cast<std::size_t>(g_pass)].w)) close_pass();
    // Where each loaded entry sits in the drawn target, as load_clut() in gs.cpp reads them.
    const Target &t = g_targets[g_clut.target];
    const std::uint32_t entries = eight ? 256u : 16u;
    for (std::uint32_t i = 0; i < entries; ++i) {
        std::uint32_t x, y, slot;
        if (csm) {
            x = cou * 16 + i;
            y = cov;
            slot = (csa * 16 + i) & 511u;
        } else if (eight) {
            const std::uint32_t j = (i & ~0x18u) | ((i & 0x08u) << 1) | ((i & 0x10u) >> 1);
            x = j & 15u;
            y = j >> 4;
            slot = i;
        } else {
            x = i & 7u;
            y = i >> 3;
            slot = ((csa & 15u) * 16u + i) & 255u;
        }
        std::uint32_t px, py;
        pixel_of(t, address32(cbp, csm ? cbw : 1, x, y), px, py);
        g_clut.coords[slot] = px | (py << 16);
    }
}

void vblank(std::uint64_t frame) {
    if (!g_on) return;
    Timed timed(g_record_us);
    flush();
    close_pass();
    if (g_started) g_frames.push_back(std::move(g_cur));
    g_cur = Frame{};
    g_cur.number = frame;
    g_started = true;
}

}  // namespace ps2::gs::hwproto
