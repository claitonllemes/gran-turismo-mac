#include "proto.hpp"

#import <Metal/Metal.h>
#include <simd/simd.h>

#include <algorithm>
#include <array>
#include <chrono>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <functional>
#include <map>
#include <mutex>
#include <queue>
#include <string>
#include <unordered_map>
#include <vector>

namespace ps2::gs {
void swizzle_tables(std::vector<std::uint32_t> &out);
}

namespace ps2::gs::hwproto {

bool g_on = false;

namespace {

// ---------------------------------------------------------------------------------------------
// GS memory in 8 KB pages, as the census (#56 part 1) tracks it.

struct Pages {
    std::uint64_t w[8] = {};
    void set(std::uint32_t p) { w[(p >> 6) & 7] |= 1ull << (p & 63); }
    Pages &operator|=(const Pages &o) {
        for (int i = 0; i < 8; ++i) w[i] |= o.w[i];
        return *this;
    }
    bool meets(const Pages &o) const {
        for (int i = 0; i < 8; ++i)
            if (w[i] & o.w[i]) return true;
        return false;
    }
    template <typename F>
    void each(F f) const {
        for (int i = 0; i < 8; ++i)
            for (std::uint64_t x = w[i]; x; x &= x - 1) f(static_cast<std::uint32_t>(i * 64 + __builtin_ctzll(x)));
    }
};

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

enum Writer : std::uint8_t { kNone, kUpload, kColor, kDepth };

struct PageInfo {
    Writer writer = kNone;
    int target = -1;
    std::uint64_t stamp = 0, hash = 0, hashed = ~0ull;
};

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

enum Kind : std::uint32_t { kColor32, kColor16, kZ };

struct Target {
    std::uint32_t page, bw;
    Kind kind;
    int rows = 0, cols = 0;  // extent drawn
};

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

struct Vtx {
    float x, y, z, q, s, t, fog;
    std::uint32_t rgba;
};

enum Src : int { kSrcNone = 0, kSrcDecoded = 1, kSrcTarget = 2, kSrcView = 3, kSrcIndexed = 4 };

struct Batch {
    std::uint32_t first = 0, count = 0;
    int topo = 0;  // 0 triangles, 1 lines, 2 points
    std::uint64_t prim = 0;
    Context c{};
    std::uint64_t texa = 0, colclamp = 0, pabe = 0, fogcol = 0;
    int color = -1, z = -1;
    bool color_write = true, z_write = false;
    int src = kSrcNone, tex = -1, src_target = -1, clut_target = -1, clut_kind = -1;
    std::uint32_t clut_offset = 0, view = 0;
    int ox = 0, oy = 0;
    Pages r, w;
    int x0 = 0, y0 = 0, x1 = -1, y1 = -1;
    int pass = -1;
    // A strip of the colour LUT loop: the pixels of its box in the CPU renderer's memory right after the batch (the answer the Metal chain is checked against).
    std::vector<std::uint32_t> post;
};

struct Pass {
    int color = -1, z = -1;
    std::vector<int> batches;
    Pages r, w, wz;  // wz: the Z pages it writes (Z buffers are not renamed)
    int x0 = 1 << 30, y0 = 1 << 30, x1 = -1, y1 = -1;
};

struct Frame {
    std::uint64_t number = 0;
    std::vector<Vtx> v;
    std::vector<Batch> b;
    std::vector<Pass> p;
    std::vector<std::uint32_t> clut;
    // GS memory as the CPU renderer had it when the colour LUT loop started (empty when the frame has none), and the scene target the loop works on.
    std::vector<std::uint8_t> pre_lut;
    int lut_scene = -1;
};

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

struct Decoded {
    std::uint32_t w = 0, h = 0;
    std::vector<std::uint32_t> rgba;
};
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

}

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

// ---------------------------------------------------------------------------------------------
// Metal.

namespace {

const char *kShader = R"MSL(
#include <metal_stdlib>
using namespace metal;

constant int kSrc [[function_constant(0)]];
constant int kTfx [[function_constant(1)]];
constant bool kTcc [[function_constant(2)]];
constant bool kFge [[function_constant(3)]];
constant int kAtst [[function_constant(4)]];
constant bool kAinv [[function_constant(5)]];
constant int kBlend [[function_constant(6)]];
constant bool kDate [[function_constant(7)]];
constant bool kDatm [[function_constant(8)]];
constant bool kWrap [[function_constant(9)]];
constant bool kBilinear [[function_constant(10)]];
constant int kView [[function_constant(11)]];
constant int kClut [[function_constant(12)]];
constant bool kFba [[function_constant(13)]];
constant bool kMask [[function_constant(14)]];

constant uint kOff32 = 0, kOff8 = 20480, kOff4 = 28672, kInv32 = 45056;

struct Vin { float x, y, z, q, s, t, fog; uint rgba; };

struct Draw {
    float2 scale, target, tex_size, src_size;
    float4 region;
    int2 src_offset;
    uint wrap, aref;
    float fix;
    uint fogcol, fbmask, ta0, ta1, aem, tbp, tbw, sbp, sbw;
    float src_scale;
    uint clut_offset, csa, cpsm16, psm24, pad;
    float2 origin;           // where this pass draws in its texture (an atlas slot), GS pixels
    uint2 src_origin, clut_origin;
};

struct VOut {
    float4 pos [[position]];
    float4 color [[center_no_perspective]];
    float3 stq [[center_no_perspective]];
    float fog [[center_no_perspective]];
};

vertex VOut vs(uint vid [[vertex_id]], const device Vin *v [[buffer(0)]], constant Draw &d [[buffer(1)]]) {
    const Vin i = v[vid];
    const float2 p = (float2(i.x, i.y) + d.origin) * d.scale + 0.5;
    VOut o;
    o.pos = float4(p.x / d.target.x * 2.0 - 1.0, 1.0 - p.y / d.target.y * 2.0, i.z, 1.0);
    o.color = unpack_unorm4x8_to_float(i.rgba) * 255.0;
    o.stq = float3(i.s, i.t, i.q);
    o.fog = i.fog;
    return o;
}

float4 expand16(uint c, constant Draw &d) {
    float4 r = float4(float((c & 31u) << 3), float(((c >> 5) & 31u) << 3), float(((c >> 10) & 31u) << 3), 0.0);
    r.a = (c & 0x8000u) ? float(d.ta1) : ((d.aem != 0u && (c & 0x7FFFu) == 0u) ? 0.0 : float(d.ta0));
    return r;
}

uint page_address(uint bp, uint bw, uint x, uint y, uint pw, uint ph) {
    const uint per_row = max(1u, bw * 64u / pw);
    return bp * 256u + ((x / pw) + (y / ph) * per_row) * 8192u;
}

float4 read_target(texture2d<float> t, uint2 p, float s) {
    uint2 q = uint2(floor((float2(p) + 0.5) * s));
    q = min(q, uint2(t.get_width() - 1, t.get_height() - 1));
    return t.read(q) * 255.0;
}

// Texel (x, y) of the texture as its format sees GS memory, read from the 32-bit target that holds
// those pages, and through the palette for 8- and 4-bit formats.
float4 palette(uint index, constant Draw &d, texture2d<float> clut_target, const device uint *clut) {
    const uint e = clut[d.clut_offset + index];
    if (kClut == 1) return read_target(clut_target, uint2(e & 0xFFFFu, e >> 16) + d.clut_origin, d.src_scale);
    return d.cpsm16 != 0u ? expand16(e, d) : unpack_unorm4x8_to_float(e) * 255.0;
}

float4 view_texel(uint x, uint y, constant Draw &d, const device uint *tab, texture2d<float> tex, texture2d<float> src, texture2d<float> clut_target,
                  const device uint *clut) {
    if (kSrc == 4) {
        const uint raw = uint(tex.read(uint2(x, y)).r * 255.0 + 0.5);
        return palette(kView == 3 ? ((d.csa & 15u) * 16u + (raw & 15u)) & 511u : raw & 255u, d, clut_target, clut);
    }
    uint addr, nibble = 0;
    if (kView == 2) addr = page_address(d.tbp, d.tbw, x, y, 128u, 64u) + tab[kOff8 + (y & 63u) * 128u + (x & 127u)];
    else if (kView == 3) {
        const uint n = tab[kOff4 + (y & 127u) * 128u + (x & 127u)];
        addr = page_address(d.tbp, d.tbw, x, y, 128u, 128u) + n / 2u;
        nibble = n & 1u;
    } else addr = page_address(d.tbp, d.tbw, x, y, 64u, 32u) + tab[kOff32 + (y & 31u) * 64u + (x & 63u)];
    const uint rel = (addr - d.sbp * 256u) & 0x3FFFFFu;
    const uint page = rel >> 13, xy = tab[kInv32 + ((rel & 8191u) >> 2)], per_row = max(d.sbw, 1u);
    const uint2 p = uint2((page % per_row) * 64u + (xy & 63u), (page / per_row) * 32u + (xy >> 8));
    const float4 c = read_target(src, p + d.src_origin, d.src_scale);
    if (kView == 0) return c;
    if (kView == 1) return float4(c.rgb, (d.aem != 0u && all(c.rgb == 0.0)) ? 0.0 : float(d.ta0));
    const uint4 u = uint4(c + 0.5);
    uint index = u[(rel & 3u)];
    if (kView == 3) index = ((d.csa & 15u) * 16u + (nibble ? (index >> 4) : (index & 15u))) & 511u;
    else index &= 255u;
    return palette(index, d, clut_target, clut);
}

int wrap_coord(int v, int size, uint clampbit, uint regionbit, uint repeatbit, float lo, float hi) {
    if (repeatbit) return (v & int(lo)) | int(hi);
    if (regionbit) return clamp(v, int(lo), int(hi));
    if (clampbit) return clamp(v, 0, size - 1);
    return v & (size - 1);
}

float4 view_sample(float2 t, constant Draw &d, const device uint *tab, texture2d<float> tex, texture2d<float> src, texture2d<float> clut_target,
                   const device uint *clut) {
    const int2 size = int2(d.tex_size);
    if (!kBilinear) {
        const int x = wrap_coord(int(floor(t.x)), size.x, d.wrap & 1u, d.wrap & 4u, d.wrap & 16u, d.region.x, d.region.z);
        const int y = wrap_coord(int(floor(t.y)), size.y, d.wrap & 2u, d.wrap & 8u, d.wrap & 32u, d.region.y, d.region.w);
        return view_texel(uint(x), uint(y), d, tab, tex, src, clut_target, clut);
    }
    t -= 0.5;
    const float2 b = floor(t), f = t - b;
    const int x0 = wrap_coord(int(b.x), size.x, d.wrap & 1u, d.wrap & 4u, d.wrap & 16u, d.region.x, d.region.z);
    const int x1 = wrap_coord(int(b.x) + 1, size.x, d.wrap & 1u, d.wrap & 4u, d.wrap & 16u, d.region.x, d.region.z);
    const int y0 = wrap_coord(int(b.y), size.y, d.wrap & 2u, d.wrap & 8u, d.wrap & 32u, d.region.y, d.region.w);
    const int y1 = wrap_coord(int(b.y) + 1, size.y, d.wrap & 2u, d.wrap & 8u, d.wrap & 32u, d.region.y, d.region.w);
    const float4 c00 = view_texel(uint(x0), uint(y0), d, tab, tex, src, clut_target, clut), c10 = view_texel(uint(x1), uint(y0), d, tab, tex, src, clut_target, clut);
    const float4 c01 = view_texel(uint(x0), uint(y1), d, tab, tex, src, clut_target, clut), c11 = view_texel(uint(x1), uint(y1), d, tab, tex, src, clut_target, clut);
    return floor(mix(mix(c00, c10, f.x), mix(c01, c11, f.x), f.y) + 0.5);
}

float4 tex_color(VOut in, constant Draw &d, texture2d<float> tex, sampler smp, const device uint *tab, texture2d<float> src,
                 texture2d<float> clut_target, const device uint *clut) {
    float2 t = in.stq.xy / in.stq.z * d.tex_size;
    if (kSrc >= 3) return view_sample(t, d, tab, tex, src, clut_target, clut);
    if (d.wrap & 4u) t.x = clamp(t.x, d.region.x, d.region.z + 0.999);
    if (d.wrap & 8u) t.y = clamp(t.y, d.region.y, d.region.w + 0.999);
    if (kSrc == 1) return floor(tex.sample(smp, t / d.tex_size) * 255.0 + 0.5);
    float4 c = floor(src.sample(smp, (t + float2(d.src_offset) + float2(d.src_origin)) / d.src_size) * 255.0 + 0.5);
    if (d.psm24 != 0u) c.a = (d.aem != 0u && all(c.rgb == 0.0)) ? 0.0 : float(d.ta0);
    return c;
}

float4 shade(VOut in, constant Draw &d, texture2d<float> tex, sampler smp, const device uint *tab, texture2d<float> src,
             texture2d<float> clut_target, const device uint *clut) {
    float4 c = floor(in.color);
    if (kSrc != 0) {
        const float4 t = tex_color(in, d, tex, smp, tab, src, clut_target, clut);
        float4 r;
        if (kTfx == 0) {
            r.rgb = floor(t.rgb * c.rgb / 128.0);
            r.a = kTcc ? floor(t.a * c.a / 128.0) : c.a;
        } else if (kTfx == 1) {
            r.rgb = t.rgb;
            r.a = kTcc ? t.a : c.a;
        } else if (kTfx == 2) {
            r.rgb = floor(t.rgb * c.rgb / 128.0) + c.a;
            r.a = kTcc ? t.a + c.a : c.a;
        } else {
            r.rgb = floor(t.rgb * c.rgb / 128.0) + c.a;
            r.a = kTcc ? t.a : c.a;
        }
        c = clamp(r, 0.0, 255.0);
    }
    if (kFge) {
        const float f = floor(in.fog);
        const float3 fc = unpack_unorm4x8_to_float(d.fogcol).rgb * 255.0;
        c.rgb = floor((c.rgb * f + fc * (255.0 - f)) / 256.0);
    }
    if (kAtst != 1) {
        const float a = c.a, r = float(d.aref);
        bool pass = false;
        if (kAtst == 2) pass = a < r;
        else if (kAtst == 3) pass = a <= r;
        else if (kAtst == 4) pass = a == r;
        else if (kAtst == 5) pass = a >= r;
        else if (kAtst == 6) pass = a > r;
        else if (kAtst == 7) pass = a != r;
        if (pass == kAinv) discard_fragment();
    }
    if (kFba) c.a = max(c.a, 128.0);
    return c;
}

struct FixedOut {
    float4 c [[color(0), index(0)]];
    float4 f [[color(0), index(1)]];
};

fragment FixedOut fs_fixed(VOut in [[stage_in]], constant Draw &d [[buffer(0)]], const device uint *tab [[buffer(1)]],
                           const device uint *clut [[buffer(2)]], texture2d<float> tex [[texture(0)]], texture2d<float> src [[texture(1)]],
                           texture2d<float> clut_target [[texture(2)]], sampler smp [[sampler(0)]]) {
    const float4 c = shade(in, d, tex, smp, tab, src, clut_target, clut);
    FixedOut o;
    o.c = c / 255.0;
    o.f = float4(0.0, 0.0, 0.0, d.fix < 0.0 ? c.a / 128.0 : d.fix);
    return o;
}

fragment float4 fs_fetch(VOut in [[stage_in]], float4 dst_in [[color(0)]], constant Draw &d [[buffer(0)]], const device uint *tab [[buffer(1)]],
                         const device uint *clut [[buffer(2)]], texture2d<float> tex [[texture(0)]], texture2d<float> src [[texture(1)]],
                         texture2d<float> clut_target [[texture(2)]], sampler smp [[sampler(0)]]) {
    float4 dst = floor(dst_in * 255.0 + 0.5);
    if (d.psm24 != 0u) dst.a = 128.0;
    if (kDate && ((dst.a >= 128.0) != kDatm)) discard_fragment();
    const float4 c = shade(in, d, tex, smp, tab, src, clut_target, clut);
    float4 o = c;
    if (kBlend >= 0) {
        const int A = kBlend & 3, B = (kBlend >> 2) & 3, C = (kBlend >> 4) & 3, D = (kBlend >> 6) & 3;
        const float3 va = A == 0 ? c.rgb : A == 1 ? dst.rgb : float3(0.0);
        const float3 vb = B == 0 ? c.rgb : B == 1 ? dst.rgb : float3(0.0);
        const float3 vd = D == 0 ? c.rgb : D == 1 ? dst.rgb : float3(0.0);
        const float vc = C == 0 ? c.a : C == 1 ? dst.a : d.fix * 128.0;
        const float3 r = floor((va - vb) * vc / 128.0) + vd;
        o.rgb = kWrap ? float3(uint3(int3(r)) & 255u) : clamp(r, 0.0, 255.0);
    }
    if (kMask) {
        const uint m = d.fbmask;
        const uint4 mm = uint4(m & 255u, (m >> 8) & 255u, (m >> 16) & 255u, m >> 24);
        o = float4((uint4(o) & ~mm) | (uint4(dst) & mm));
    }
    return o / 255.0;
}

struct FillOut { float4 pos [[position]]; };
vertex FillOut fill_vs(uint vid [[vertex_id]], constant float4 *rects [[buffer(0)]]) {
    const float4 r = rects[vid / 6];
    const uint k = vid % 6;
    const float2 p = float2((k == 1 || k == 4 || k == 5) ? r.z : r.x, (k == 2 || k == 3 || k == 5) ? r.w : r.y);
    FillOut o;
    o.pos = float4(p, 0.0, 1.0);
    return o;
}
fragment float4 fill_fs(FillOut in [[stage_in]]) { return float4(0.5, 0.25, 0.75, 1.0); }
)MSL";

struct DrawU {
    simd_float2 scale, target, tex_size, src_size;
    simd_float4 region;
    simd_int2 src_offset;
    std::uint32_t wrap, aref;
    float fix;
    std::uint32_t fogcol, fbmask, ta0, ta1, aem, tbp, tbw, sbp, sbw;
    float src_scale;
    std::uint32_t clut_offset, csa, cpsm16, psm24, pad;
    simd_float2 origin;
    simd_uint2 src_origin, clut_origin;
};
static_assert(sizeof(DrawU) == 160);

id<MTLDevice> g_device = nil;
id<MTLCommandQueue> g_queue = nil;
id<MTLLibrary> g_library = nil;
id<MTLBuffer> g_tables = nil;
id<MTLTexture> g_dummy = nil;
id<MTLSamplerState> g_samplers[8] = {};
std::map<std::string, id<MTLRenderPipelineState>> g_pipelines;
id<MTLDepthStencilState> g_depth[2][8] = {};
std::vector<id<MTLTexture>> g_decoded_tex;
double g_compile_ms = 0;

MTLBlendFactor kFactors[] = {MTLBlendFactorZero, MTLBlendFactorOne, MTLBlendFactorSource1Alpha, MTLBlendFactorOneMinusSource1Alpha};

// What a batch draws with: the pipeline (function constants and fixed-function state) and the
// depth state. One batch can need two draws (alpha tests whose failing pixels still write part).
struct DrawKind {
    int src = 0, tfx = 0, atst = 1, blend = -1, view = 0, clut = 0;
    bool tcc = false, fge = false, ainv = false, date = false, datm = false, wrap = false, bilinear = false, fba = false, mask = false;
    bool fetch = false, blending = false;
    int op = 0, sf = 1, df = 0;  // fixed-function blend: operation, factors as kFactors indices
    std::uint32_t write = 0xF;
    bool depth = false;
    int zfunc = 7;  // index into MTLCompareFunction
    bool zwrite = false;

    std::string key() const {
        char s[160];
        std::snprintf(s, sizeof s, "%d.%d.%d.%d.%d.%d|%d%d%d%d%d%d%d%d%d%d%d%d|%d.%d.%d.%u.%d", src, tfx, atst, blend, view, clut, tcc, fge, ainv, date, datm, wrap, bilinear, fba,
                      mask, fetch, blending, depth, op, sf, df, write, 0);
        return s;
    }
};

id<MTLRenderPipelineState> pipeline(const DrawKind &k) {
    const std::string key = k.key();
    auto it = g_pipelines.find(key);
    if (it != g_pipelines.end()) return it->second;
    const auto t0 = std::chrono::steady_clock::now();
    MTLFunctionConstantValues *cv = [MTLFunctionConstantValues new];
    const auto seti = [&](int v, NSUInteger i) { [cv setConstantValue:&v type:MTLDataTypeInt atIndex:i]; };
    const auto setb = [&](bool v, NSUInteger i) { [cv setConstantValue:&v type:MTLDataTypeBool atIndex:i]; };
    seti(k.src, 0);
    seti(k.tfx, 1);
    setb(k.tcc, 2);
    setb(k.fge, 3);
    seti(k.atst, 4);
    setb(k.ainv, 5);
    seti(k.blend, 6);
    setb(k.date, 7);
    setb(k.datm, 8);
    setb(k.wrap, 9);
    setb(k.bilinear, 10);
    seti(k.view, 11);
    seti(k.clut, 12);
    setb(k.fba, 13);
    setb(k.mask, 14);
    NSError *err = nil;
    id<MTLFunction> vs = [g_library newFunctionWithName:@"vs" constantValues:cv error:&err];
    id<MTLFunction> fs = [g_library newFunctionWithName:(k.fetch ? @"fs_fetch" : @"fs_fixed") constantValues:cv error:&err];
    if (!vs || !fs) {
        std::fprintf(stderr, "[metal] function: %s\n", err ? err.localizedDescription.UTF8String : "?");
        std::exit(1);
    }
    MTLRenderPipelineDescriptor *d = [MTLRenderPipelineDescriptor new];
    d.vertexFunction = vs;
    d.fragmentFunction = fs;
    d.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
    d.colorAttachments[0].writeMask = k.write;
    if (k.blending && !k.fetch) {
        d.colorAttachments[0].blendingEnabled = YES;
        d.colorAttachments[0].rgbBlendOperation = static_cast<MTLBlendOperation>(k.op);
        d.colorAttachments[0].sourceRGBBlendFactor = kFactors[k.sf];
        d.colorAttachments[0].destinationRGBBlendFactor = kFactors[k.df];
        d.colorAttachments[0].alphaBlendOperation = MTLBlendOperationAdd;
        d.colorAttachments[0].sourceAlphaBlendFactor = MTLBlendFactorOne;
        d.colorAttachments[0].destinationAlphaBlendFactor = MTLBlendFactorZero;
    }
    if (k.depth) d.depthAttachmentPixelFormat = MTLPixelFormatDepth32Float;
    id<MTLRenderPipelineState> p = [g_device newRenderPipelineStateWithDescriptor:d error:&err];
    if (!p) {
        std::fprintf(stderr, "[metal] pipeline %s: %s\n", key.c_str(), err ? err.localizedDescription.UTF8String : "?");
        std::exit(1);
    }
    g_compile_ms += std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - t0).count();
    return g_pipelines[key] = p;
}

id<MTLRenderPipelineState> g_fill = nil;

// Blend coefficient of Cs or Cd in (A - B) * F + D, as (constant, F) with each in -1..1.
void coefficient(int a, int b, int d, int which, int &k, int &f) {
    f = (a == which ? 1 : 0) - (b == which ? 1 : 0);
    k = d == which ? 1 : 0;
}

bool factor(int k, int f, int &out, bool &negative) {
    negative = false;
    if (k == 0 && f == 0) out = 0;
    else if (k == 1 && f == 0) out = 1;
    else if (k == 0 && f == 1) out = 2;
    else if (k == 1 && f == -1) out = 3;
    else if (k == 0 && f == -1) out = 2, negative = true;
    else return false;
    return true;
}

// The draws of a batch: one, or two for an alpha test whose failing pixels still write part.
struct Plan {
    DrawKind k[2];
    int n = 1;
};

Plan plan(const Batch &b, bool depth) {
    const Context &c = b.c;
    const std::uint64_t prim = b.prim;
    const bool tme = (prim >> 4) & 1u, fge = (prim >> 5) & 1u, abe = (prim >> 6) & 1u;
    const std::uint32_t fpsm = static_cast<std::uint32_t>(c.frame >> 24) & 0x3Fu, fbmsk = static_cast<std::uint32_t>(c.frame >> 32);
    const std::uint32_t t = static_cast<std::uint32_t>(c.test);
    const bool ate = t & 1u, date = (t >> 14) & 1u, datm = (t >> 15) & 1u, zte = (t >> 16) & 1u;
    const std::uint32_t atst = (t >> 1) & 7u, afail = (t >> 12) & 3u, ztst = (t >> 17) & 3u;
    DrawKind k;
    k.depth = depth;
    k.src = tme ? b.src : 0;
    k.tfx = static_cast<int>(c.tex0 >> 35) & 3;
    k.tcc = (c.tex0 >> 34) & 1u;
    k.fge = fge;
    k.bilinear = (c.tex1 >> 5) & 1u;
    k.view = static_cast<int>(b.view);
    k.clut = b.clut_kind == 1 ? 1 : 0;
    k.fba = c.fba & 1u;
    k.wrap = !(b.colclamp & 1u);
    if (k.src < 3) k.view = 0, k.clut = 0;
    if (k.src == 0) k.tfx = 0, k.tcc = false, k.bilinear = false;
    // Colour writes: CT24 has no alpha, FBMSK in whole bytes is a write mask, anything else is fetched.
    std::uint32_t write = 0xF;
    bool mask = false;
    for (int i = 0; i < 4; ++i) {
        const std::uint32_t m = (fbmsk >> (i * 8)) & 0xFFu;
        if (m == 0xFFu) write &= ~(1u << (3 - i));
        else if (m) mask = true;
    }
    if (bits(fpsm) == 24) write &= ~1u;
    if (bits(fpsm) == 16) mask = false;
    k.write = b.color_write ? write : 0;
    k.mask = mask && b.color_write;
    k.date = date;
    k.datm = datm;
    // Blend: fixed function where the equation maps onto it with F = As or FIX, framebuffer fetch otherwise.
    const int A = static_cast<int>(c.alpha) & 3, B = static_cast<int>(c.alpha >> 2) & 3, C = static_cast<int>(c.alpha >> 4) & 3, D = static_cast<int>(c.alpha >> 6) & 3;
    const std::uint32_t fix = static_cast<std::uint32_t>(c.alpha >> 32) & 0xFFu;
    bool fetch = date || k.mask;
    if (abe) {
        int ks, fs, kd, fd, sf, df;
        bool ns, nd;
        coefficient(A, B, D, 0, ks, fs);
        coefficient(A, B, D, 1, kd, fd);
        const bool ok = C != 1 && !(b.pabe & 1u) && (b.colclamp & 1u) && !(C == 2 && fix > 0x80) && factor(ks, fs, sf, ns) && factor(kd, fd, df, nd) && !(ns && nd);
        if (ok && !fetch) {
            k.blending = true;
            k.sf = sf;
            k.df = df;
            k.op = ns ? MTLBlendOperationReverseSubtract : nd ? MTLBlendOperationSubtract : MTLBlendOperationAdd;
        } else {
            fetch = true;
            k.blend = A | (B << 2) | (C << 4) | (D << 6);
        }
    }
    k.fetch = fetch;
    if (!fetch) k.date = k.datm = k.mask = k.wrap = false;
    if (!zte) {
        k.zfunc = MTLCompareFunctionAlways;
        k.zwrite = false;
    } else {
        static const MTLCompareFunction f[4] = {MTLCompareFunctionNever, MTLCompareFunctionAlways, MTLCompareFunctionGreaterEqual, MTLCompareFunctionGreater};
        k.zfunc = f[ztst];
        k.zwrite = b.z_write;
    }
    Plan p;
    p.k[0] = k;
    if (!ate || atst == 1) return p;
    // Alpha test: KEEP discards; the other modes write part of a failing pixel, in a second draw.
    DrawKind fail = k;
    fail.atst = static_cast<int>(atst);
    fail.ainv = true;
    bool fail_writes = true;
    if (afail == 0) fail_writes = false;
    else if (afail == 1) fail.zwrite = false;
    else if (afail == 2) fail.write = 0;
    else {
        fail.write &= 0xEu;
        fail.zwrite = false;
    }
    if (fail_writes && fail.write == k.write && fail.zwrite == k.zwrite) {
        p.k[0].atst = 1;  // a failing pixel writes the same as a passing one
        return p;
    }
    if (fail_writes && fail.write == 0 && !fail.zwrite) fail_writes = false;
    if (atst == 0) {
        if (fail_writes) p.k[0] = fail;
        else p.n = 0;
        return p;
    }
    p.k[0].atst = static_cast<int>(atst);
    if (fail_writes) {
        p.k[1] = fail;
        p.n = 2;
    }
    return p;
}

id<MTLDepthStencilState> depth_state(int func, bool write) {
    if (!g_depth[write][func]) {
        MTLDepthStencilDescriptor *d = [MTLDepthStencilDescriptor new];
        d.depthCompareFunction = static_cast<MTLCompareFunction>(func);
        d.depthWriteEnabled = write;
        g_depth[write][func] = [g_device newDepthStencilStateWithDescriptor:d];
    }
    return g_depth[write][func];
}

// Plans and pipelines per batch, worked out once so that encoding a frame costs little CPU.
struct Cached {
    Plan pl;
    id<MTLRenderPipelineState> pso[2];
};
std::unordered_map<std::uintptr_t, Cached> g_cached;

const Cached &plan_of(const Batch &b, bool depth) {
    const std::uintptr_t key = reinterpret_cast<std::uintptr_t>(&b) * 2 + (depth ? 1 : 0);
    auto it = g_cached.find(key);
    if (it != g_cached.end()) return it->second;
    Cached c;
    c.pl = plan(b, depth);
    for (int i = 0; i < c.pl.n; ++i) c.pso[i] = pipeline(c.pl.k[i]);
    return g_cached[key] = c;
}

// ---------------------------------------------------------------------------------------------
// Schedules.

struct Group {
    int color = -1, z = -1;
    bool atlas = false;  // each pass writes its own slot of one texture (a small target redrawn whole)
    std::vector<int> passes;  // in capture order
    Pages r, w;
    int x0 = 1 << 30, y0 = 1 << 30, x1 = -1, y1 = -1;
};

// Every pass on its own, in the order the GS drew them.
std::vector<Group> direct(const Frame &f) {
    std::vector<Group> out;
    for (std::size_t i = 0; i < f.p.size(); ++i) {
        const Pass &p = f.p[i];
        Group g;
        g.color = p.color, g.z = p.z, g.r = p.r, g.w = p.w;
        g.x0 = p.x0, g.y0 = p.y0, g.x1 = p.x1, g.y1 = p.y1;
        g.passes.push_back(static_cast<int>(i));
        out.push_back(g);
    }
    return out;
}

// The census model with renaming: a pass joins the latest earlier group of its target when nothing
// between them both depends on that group and is depended on by the pass (read after write, write
// after write; overwriting what was read is fine, the reader keeps its own version). Then groups run
// in an order that keeps every dependency, earliest first.
bool dep(const Pages &w, const Pages &r, const Pages &w2) { return w.meets(r) || w.meets(w2); }

// A pass that redraws the whole of a small target (at most one 64x64 area) with no Z: with frame
// lookahead each version can take a slot of an atlas, so such passes need not follow each other.
bool atlas_pass(const Pass &p) {
    const Target &t = g_targets[static_cast<std::size_t>(p.color)];
    const int cols = static_cast<int>(std::min(t.bw * 64, std::max(64u, (static_cast<std::uint32_t>(t.cols) + 63u) & ~63u)));
    const int rows = static_cast<int>(std::max(32u, (static_cast<std::uint32_t>(t.rows) + 31u) & ~31u));
    return t.kind == kColor32 && p.z < 0 && cols * rows <= 64 * 64 && p.x0 <= 0 && p.y0 <= 0 && p.x1 >= cols - 1 && p.y1 >= rows - 1;
}

std::vector<Group> reordered(const Frame &f, bool &cycle, bool atlas) {
    const std::size_t n = f.p.size();
    std::vector<Group> groups;
    std::vector<int> group_of(n, -1);
    for (std::size_t j = 0; j < n; ++j) {
        const Pass &pj = f.p[j];
        int found = -1;
        for (int g = static_cast<int>(groups.size()) - 1; g >= 0; --g)
            if (groups[g].color == pj.color) {
                found = g;
                break;
            }
        bool merged = false;
        if (found >= 0 && (groups[found].z < 0 || pj.z < 0 || groups[found].z == pj.z)) {
            Group &g = groups[found];
            Pages reach_w, after_r, after_w;
            const int first = g.passes.front();
            for (std::size_t k = static_cast<std::size_t>(first); k < j; ++k) {
                const Pass &pk = f.p[k];
                if (group_of[k] == found) {
                    reach_w |= pk.w;
                    continue;
                }
                if (dep(reach_w, pk.r, pk.w)) {
                    reach_w |= pk.w;
                    after_r |= pk.r;
                    after_w |= pk.w;
                }
            }
            // Joining g moves pj before the events that must follow g: it may not read what they
            // write, nor overwrite what they read (they read g's version, which is pj's texture).
            const bool slots = atlas && atlas_pass(pj) && atlas_pass(f.p[static_cast<std::size_t>(first)]);
            if (!dep(after_w, pj.r, slots ? Pages{} : pj.w) && (slots || !after_r.meets(pj.w)) && !pj.r.meets(g.w)) {
                if (slots) g.atlas = true;
                g.r |= pj.r;
                g.w |= pj.w;
                if (g.z < 0) g.z = pj.z;
                g.x0 = std::min(g.x0, pj.x0), g.y0 = std::min(g.y0, pj.y0), g.x1 = std::max(g.x1, pj.x1), g.y1 = std::max(g.y1, pj.y1);
                g.passes.push_back(static_cast<int>(j));
                group_of[j] = found;
                merged = true;
            }
        }
        if (!merged) {
            Group g;
            g.color = pj.color, g.z = pj.z, g.r = pj.r, g.w = pj.w;
            g.x0 = pj.x0, g.y0 = pj.y0, g.x1 = pj.x1, g.y1 = pj.y1;
            g.passes.push_back(static_cast<int>(j));
            group_of[j] = static_cast<int>(groups.size());
            groups.push_back(g);
        }
    }
    // Order: Kahn's algorithm over the groups, smallest first pass first.
    const std::size_t m = groups.size();
    std::vector<std::vector<int>> next(m);
    std::vector<int> in(m, 0);
    for (std::size_t i = 0; i < n; ++i)
        for (std::size_t j = i + 1; j < n; ++j) {
            const int gi = group_of[i], gj = group_of[j];
            if (gi == gj) continue;
            const Pass &a = f.p[i], &b = f.p[j];
            // Z buffers are not renamed: a pass writing Z keeps its place after earlier readers.
            const bool war_z = a.r.meets(b.wz);
            if (dep(a.w, b.r, b.w) || war_z) {
                next[gi].push_back(gj);
                ++in[gj];
            }
        }
    std::priority_queue<std::pair<int, int>, std::vector<std::pair<int, int>>, std::greater<>> ready;
    for (std::size_t g = 0; g < m; ++g)
        if (!in[g]) ready.push({groups[g].passes.front(), static_cast<int>(g)});
    std::vector<Group> out;
    while (!ready.empty()) {
        const int g = ready.top().second;
        ready.pop();
        out.push_back(groups[g]);
        for (int h : next[g])
            if (--in[h] == 0) ready.push({groups[h].passes.front(), h});
    }
    cycle = out.size() != m;
    if (cycle) {
        out = groups;
        std::sort(out.begin(), out.end(), [](const Group &a, const Group &b) { return a.passes.front() < b.passes.front(); });
    }
    return out;
}

// ---------------------------------------------------------------------------------------------
// Encoding a frame.

struct Textures {
    double scale = 1;
    std::map<std::pair<int, int>, id<MTLTexture>> pool;  // (target, version)
    std::map<int, id<MTLTexture>> copies;                // what a pass reads of its own target
    std::map<std::pair<int, int>, id<MTLTexture>> atlases;  // (target, slots)
    std::map<int, id<MTLTexture>> last;                       // each target as the last encoded frame left it
    std::map<int, simd_uint2> last_at;
};

constexpr std::uint32_t kAtlasColumns = 16;

std::uint32_t rows_of(const Target &t) { return std::max(32u, (static_cast<std::uint32_t>(t.rows) + 31u) & ~31u); }
std::uint32_t cols_of(const Target &t) { return std::min(t.bw * 64, std::max(64u, (static_cast<std::uint32_t>(t.cols) + 63u) & ~63u)); }

id<MTLTexture> texture_of(Textures &tx, int target, int version) {
    auto key = std::make_pair(target, version);
    auto it = tx.pool.find(key);
    if (it != tx.pool.end()) return it->second;
    const Target &t = g_targets[static_cast<std::size_t>(target)];
    MTLTextureDescriptor *d = [MTLTextureDescriptor new];
    d.textureType = MTLTextureType2D;
    d.pixelFormat = t.kind == kZ ? MTLPixelFormatDepth32Float : MTLPixelFormatRGBA8Unorm;
    d.width = static_cast<NSUInteger>(std::ceil(cols_of(t) * tx.scale));
    d.height = static_cast<NSUInteger>(std::ceil(rows_of(t) * tx.scale));
    d.storageMode = MTLStorageModePrivate;
    d.usage = MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead;
    id<MTLTexture> tex = [g_device newTextureWithDescriptor:d];
    return tx.pool[key] = tex;
}

id<MTLTexture> copy_of(Textures &tx, int target) {
    auto it = tx.copies.find(target);
    if (it != tx.copies.end()) return it->second;
    id<MTLTexture> base = texture_of(tx, target, 0);
    MTLTextureDescriptor *d = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:base.pixelFormat width:base.width height:base.height mipmapped:NO];
    d.storageMode = MTLStorageModePrivate;
    d.usage = MTLTextureUsageShaderRead;
    return tx.copies[target] = [g_device newTextureWithDescriptor:d];
}

struct Stats {
    int groups = 0, draws = 0, renames = 0, copies = 0, skipped = 0;
};

// Encodes one recorded frame in the given schedule into `cb`. `skip_view` leaves out the batches
// that read a target through GS addresses (GT4's colour LUT loop), to see what that loop costs.
// `lut_only` encodes nothing but that loop (the batches that read a target through GS addresses, and the strips that use a palette drawn by them), in the groups the schedule
// made of them: the loop on its own, to time it and to check it from the same input as the CPU renderer had.
Stats encode(id<MTLCommandBuffer> cb, const Frame &f, const std::vector<Group> &order, Textures &tx, bool rename, bool skip_view, bool lut_only = false) {
    Stats st;
    if (f.b.empty()) return st;
    id<MTLBuffer> vb = [g_device newBufferWithBytes:f.v.data() length:std::max<std::size_t>(f.v.size() * sizeof(Vtx), 16) options:MTLResourceStorageModeShared];
    static const std::uint32_t zeros[4] = {};
    id<MTLBuffer> cbuf = [g_device newBufferWithBytes:(f.clut.empty() ? static_cast<const void *>(zeros) : f.clut.data()) length:std::max<std::size_t>(f.clut.size() * 4, 16)
                                              options:MTLResourceStorageModeShared];
    const std::size_t np = f.p.size();
    std::vector<int> pass_group(np, -1), version(g_targets.size(), 0), next_version(g_targets.size(), 1);
    std::vector<id<MTLTexture>> written(np, nil);
    std::vector<simd_uint2> written_at(np, simd_uint2{0, 0});
    std::vector<bool> done(np, false);
    for (std::size_t g = 0; g < order.size(); ++g)
        for (int p : order[g].passes) pass_group[static_cast<std::size_t>(p)] = static_cast<int>(g);
    // Passes that read each target (through a texture or a CLUT), for renaming.
    std::vector<std::vector<int>> readers(g_targets.size());
    for (std::size_t i = 0; i < np; ++i)
        for (int bi : f.p[i].batches) {
            const Batch &b = f.b[static_cast<std::size_t>(bi)];
            if (b.src_target >= 0) readers[static_cast<std::size_t>(b.src_target)].push_back(static_cast<int>(i));
            if (b.clut_target >= 0) readers[static_cast<std::size_t>(b.clut_target)].push_back(static_cast<int>(i));
        }
    // The texture holding target t as pass p (capture order) saw it: the latest earlier writer's,
    // and where in it (an atlas slot).
    const auto as_seen_by = [&](int t, int p, simd_uint2 *at = nullptr) -> id<MTLTexture> {
        for (int q = p - 1; q >= 0; --q)
            if (f.p[static_cast<std::size_t>(q)].color == t && written[static_cast<std::size_t>(q)]) {
                if (at) *at = written_at[static_cast<std::size_t>(q)];
                return written[static_cast<std::size_t>(q)];
            }
        if (at) *at = simd_uint2{0, 0};
        return texture_of(tx, t, 0);
    };
    const simd_float2 scale = {static_cast<float>(tx.scale), static_cast<float>(tx.scale)};
    const auto in_loop = [](const Batch &b) { return b.src == kSrcView || b.src == kSrcIndexed; };
    for (const Group &g : order) {
        if (lut_only) {
            bool any = false;
            for (int p : g.passes)
                for (int bi : f.p[static_cast<std::size_t>(p)].batches) any = any || in_loop(f.b[static_cast<std::size_t>(bi)]);
            if (!any) continue;
        }
        const int t = g.color;
        const int first = g.passes.front();
        // Renaming: a reader earlier in capture order that has not run yet needs what is there now.
        bool fresh_covered = false;
        const Target &target = g_targets[static_cast<std::size_t>(t)];
        id<MTLTexture> atlas = nil;
        if (g.atlas) {
            const int slots = static_cast<int>(g.passes.size());
            id<MTLTexture> a = tx.atlases[{t, slots}];
            if (!a) {
                const std::uint32_t cols = std::min<std::uint32_t>(kAtlasColumns, static_cast<std::uint32_t>(slots));
                const std::uint32_t rows = (static_cast<std::uint32_t>(slots) + kAtlasColumns - 1) / kAtlasColumns;
                MTLTextureDescriptor *d = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm
                                                                                             width:static_cast<NSUInteger>(std::ceil(cols * cols_of(target) * tx.scale))
                                                                                            height:static_cast<NSUInteger>(std::ceil(rows * rows_of(target) * tx.scale))
                                                                                         mipmapped:NO];
                d.storageMode = MTLStorageModePrivate;
                d.usage = MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead;
                a = [g_device newTextureWithDescriptor:d];
                tx.atlases[{t, slots}] = a;
            }
            atlas = a;
            fresh_covered = true;
        } else if (rename) {
            bool pending = false;
            for (int r : readers[static_cast<std::size_t>(t)])
                if (r < first && !done[static_cast<std::size_t>(r)] && pass_group[static_cast<std::size_t>(r)] != pass_group[static_cast<std::size_t>(first)]) pending = true;
            if (pending) {
                id<MTLTexture> old = texture_of(tx, t, version[static_cast<std::size_t>(t)]);
                version[static_cast<std::size_t>(t)] = next_version[static_cast<std::size_t>(t)]++;
                id<MTLTexture> fresh = texture_of(tx, t, version[static_cast<std::size_t>(t)]);
                const Target &tt = g_targets[static_cast<std::size_t>(t)];
                const bool covers = g.x0 <= 0 && g.y0 <= 0 && g.x1 >= static_cast<int>(cols_of(tt)) - 1 && g.y1 >= static_cast<int>(rows_of(tt)) - 1;
                fresh_covered = covers && !lut_only;  // the LUT loop alone keeps what was seeded under the draws it leaves out
                if (!fresh_covered) {
                    id<MTLBlitCommandEncoder> bl = [cb blitCommandEncoder];
                    [bl copyFromTexture:old toTexture:fresh];
                    [bl endEncoding];
                }
                ++st.renames;
            }
        }
        id<MTLTexture> color = atlas ? atlas : texture_of(tx, t, version[static_cast<std::size_t>(t)]);
        id<MTLTexture> depth = g.z >= 0 ? texture_of(tx, g.z, 0) : nil;
        const auto slot_of = [&](std::size_t k) -> simd_uint2 {
            if (!atlas) return simd_uint2{0, 0};
            return simd_uint2{static_cast<std::uint32_t>(k % kAtlasColumns) * cols_of(target), static_cast<std::uint32_t>(k / kAtlasColumns) * rows_of(target)};
        };
        // Copies of what this group's batches read of its own attachments, made before it.
        std::vector<int> copied;
        for (int p : g.passes)
            for (int bi : f.p[static_cast<std::size_t>(p)].batches) {
                const Batch &b = f.b[static_cast<std::size_t>(bi)];
                for (int s : {b.src_target, b.clut_target}) {
                    if (s < 0) continue;
                    id<MTLTexture> seen = s == t ? as_seen_by(s, p) : nil;
                    if ((s == t && seen == color) || s == g.z) {
                        if (std::find(copied.begin(), copied.end(), s) == copied.end()) copied.push_back(s);
                    }
                }
            }
        for (int s : copied) {
            id<MTLTexture> from = s == g.z ? depth : color;
            id<MTLTexture> to = copy_of(tx, s);
            if (from.pixelFormat != to.pixelFormat) continue;
            id<MTLBlitCommandEncoder> bl = [cb blitCommandEncoder];
            [bl copyFromTexture:from toTexture:to];
            [bl endEncoding];
            ++st.copies;
        }
        MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
        rp.colorAttachments[0].texture = color;
        rp.colorAttachments[0].loadAction = fresh_covered ? MTLLoadActionDontCare : MTLLoadActionLoad;
        rp.colorAttachments[0].storeAction = MTLStoreActionStore;
        if (depth) {
            rp.depthAttachment.texture = depth;
            rp.depthAttachment.loadAction = MTLLoadActionLoad;
            rp.depthAttachment.storeAction = MTLStoreActionStore;
        }
        id<MTLRenderCommandEncoder> enc = [cb renderCommandEncoderWithDescriptor:rp];
        ++st.groups;
        [enc setVertexBuffer:vb offset:0 atIndex:0];
        [enc setFragmentBuffer:g_tables offset:0 atIndex:1];
        [enc setFragmentBuffer:cbuf offset:0 atIndex:2];
        const simd_float2 size = {static_cast<float>(color.width), static_cast<float>(color.height)};
        for (std::size_t member = 0; member < g.passes.size(); ++member) {
            const int p = g.passes[member];
            const simd_uint2 slot = slot_of(member);
            for (int bi : f.p[static_cast<std::size_t>(p)].batches) {
                const Batch &b = f.b[static_cast<std::size_t>(bi)];
                if (skip_view && in_loop(b)) {
                    ++st.skipped;
                    continue;
                }
                if (lut_only && !in_loop(b)) continue;
                const Cached &cached = plan_of(b, depth != nil);
                const Plan &pl = cached.pl;
                if (!pl.n) continue;
                const Context &c = b.c;
                DrawU u{};
                u.scale = scale;
                u.target = size;
                u.origin = {static_cast<float>(slot.x), static_cast<float>(slot.y)};
                const std::uint32_t tw = 1u << std::min<std::uint32_t>((c.tex0 >> 26) & 15u, 10u), th = 1u << std::min<std::uint32_t>((c.tex0 >> 30) & 15u, 10u);
                u.tex_size = {static_cast<float>(tw), static_cast<float>(th)};
                const std::uint32_t wms = c.clamp & 3u, wmt = (c.clamp >> 2) & 3u;
                u.wrap = (wms == 1 ? 1u : 0u) | (wmt == 1 ? 2u : 0u) | (wms == 2 ? 4u : 0u) | (wmt == 2 ? 8u : 0u) | (wms == 3 ? 16u : 0u) | (wmt == 3 ? 32u : 0u);
                u.region = {static_cast<float>((c.clamp >> 4) & 0x3FFu), static_cast<float>((c.clamp >> 24) & 0x3FFu), static_cast<float>((c.clamp >> 14) & 0x3FFu),
                            static_cast<float>((c.clamp >> 34) & 0x3FFu)};
                u.aref = static_cast<std::uint32_t>(c.test >> 4) & 0xFFu;
                const std::uint32_t C = static_cast<std::uint32_t>(c.alpha >> 4) & 3u;
                u.fix = C == 0 ? -1.0f : static_cast<float>(static_cast<std::uint32_t>(c.alpha >> 32) & 0xFFu) / 128.0f;
                u.fogcol = static_cast<std::uint32_t>(b.fogcol) & 0xFFFFFFu;
                u.fbmask = static_cast<std::uint32_t>(c.frame >> 32);
                u.ta0 = static_cast<std::uint32_t>(b.texa) & 0xFFu;
                u.ta1 = static_cast<std::uint32_t>(b.texa >> 32) & 0xFFu;
                u.aem = (b.texa >> 15) & 1u;
                u.tbp = static_cast<std::uint32_t>(c.tex0) & 0x3FFFu;
                u.tbw = static_cast<std::uint32_t>(c.tex0 >> 14) & 0x3Fu;
                u.csa = static_cast<std::uint32_t>(c.tex0 >> 56) & 0x1Fu;
                const std::uint32_t cpsm = static_cast<std::uint32_t>(c.tex0 >> 51) & 0xFu;
                u.cpsm16 = (cpsm == PSMCT32 || cpsm == PSMCT24) ? 0u : 1u;
                u.psm24 = bits(static_cast<std::uint32_t>(c.frame >> 24) & 0x3Fu) == 24 ? 1u : 0u;
                u.clut_offset = b.clut_offset;
                u.src_scale = static_cast<float>(tx.scale);
                id<MTLTexture> tex = g_dummy, src = g_dummy, clut_t = g_dummy;
                if ((b.src == kSrcDecoded || b.src == kSrcIndexed) && b.tex >= 0) tex = g_decoded_tex[static_cast<std::size_t>(b.tex)];
                const auto source = [&](int s, simd_uint2 &at) -> id<MTLTexture> {
                    id<MTLTexture> seen = as_seen_by(s, p, &at);
                    if (seen == color || seen == depth) seen = copy_of(tx, s);
                    if (seen.pixelFormat != MTLPixelFormatRGBA8Unorm) seen = g_dummy;
                    return seen;
                };
                if (b.src_target >= 0 && (b.src == kSrcTarget || b.src == kSrcView)) {
                    src = source(b.src_target, u.src_origin);
                    const Target &s = g_targets[static_cast<std::size_t>(b.src_target)];
                    u.src_size = {static_cast<float>(src.width / tx.scale), static_cast<float>(src.height / tx.scale)};
                    u.src_offset = {b.ox, b.oy};
                    u.sbp = s.page * 32;
                    u.sbw = s.bw;
                    if (b.src == kSrcTarget) u.psm24 = bits(static_cast<std::uint32_t>(c.tex0 >> 20) & 0x3Fu) == 24 ? 1u : 0u;
                }
                if (b.clut_target >= 0) clut_t = source(b.clut_target, u.clut_origin);
                const std::uint32_t sc0x = static_cast<std::uint32_t>(c.scissor) & 0x7FFu, sc1x = static_cast<std::uint32_t>(c.scissor >> 16) & 0x7FFu;
                const std::uint32_t sc0y = static_cast<std::uint32_t>(c.scissor >> 32) & 0x7FFu, sc1y = static_cast<std::uint32_t>(c.scissor >> 48) & 0x7FFu;
                MTLScissorRect sr;
                const auto lo = [&](std::uint32_t v, NSUInteger lim) { return std::min<NSUInteger>(static_cast<NSUInteger>(std::ceil(v * tx.scale)), lim); };
                std::uint32_t x0 = sc0x, y0 = sc0y, x1 = sc1x + 1, y1 = sc1y + 1;
                if (atlas) {
                    x1 = std::min(x1, cols_of(target)) + slot.x, y1 = std::min(y1, rows_of(target)) + slot.y;
                    x0 = std::min(x0 + slot.x, x1), y0 = std::min(y0 + slot.y, y1);
                }
                sr.x = lo(x0, color.width);
                sr.y = lo(y0, color.height);
                sr.width = lo(x1, color.width) - sr.x;
                sr.height = lo(y1, color.height) - sr.y;
                if (!sr.width || !sr.height) continue;
                [enc setScissorRect:sr];
                [enc setVertexBytes:&u length:sizeof u atIndex:1];
                [enc setFragmentBytes:&u length:sizeof u atIndex:0];
                [enc setFragmentTexture:tex atIndex:0];
                [enc setFragmentTexture:src atIndex:1];
                [enc setFragmentTexture:clut_t atIndex:2];
                const int si = (pl.k[0].bilinear ? 4 : 0) | (wms == 1 || wms == 2 ? 1 : 0) | (wmt == 1 || wmt == 2 ? 2 : 0);
                [enc setFragmentSamplerState:g_samplers[b.src == kSrcTarget ? ((pl.k[0].bilinear ? 4 : 0) | 3) : si] atIndex:0];
                const MTLPrimitiveType type = b.topo == 0 ? MTLPrimitiveTypeTriangle : b.topo == 1 ? MTLPrimitiveTypeLine : MTLPrimitiveTypePoint;
                for (int i = 0; i < pl.n; ++i) {
                    [enc setRenderPipelineState:cached.pso[i]];
                    if (depth) [enc setDepthStencilState:depth_state(pl.k[i].zfunc, pl.k[i].zwrite)];
                    [enc drawPrimitives:type vertexStart:b.first vertexCount:b.count];
                    ++st.draws;
                }
            }
        }
        [enc endEncoding];
        for (std::size_t member = 0; member < g.passes.size(); ++member) {
            const std::size_t p = static_cast<std::size_t>(g.passes[member]);
            written[p] = color;
            written_at[p] = slot_of(member);
            done[p] = true;
        }
    }
    for (std::size_t p = 0; p < np; ++p)
        if (written[p]) {
            tx.last[f.p[p].color] = written[p];
            tx.last_at[f.p[p].color] = written_at[p];
        }
    return st;
}

void setup() {
    g_device = MTLCreateSystemDefaultDevice();
    g_queue = [g_device newCommandQueue];
    NSError *err = nil;
    MTLCompileOptions *opts = [MTLCompileOptions new];
    opts.languageVersion = MTLLanguageVersion3_0;
    g_library = [g_device newLibraryWithSource:@(kShader) options:opts error:&err];
    if (!g_library) {
        std::fprintf(stderr, "[metal] shader: %s\n", err.localizedDescription.UTF8String);
        std::exit(1);
    }
    std::vector<std::uint32_t> tables;
    swizzle_tables(tables);
    tables.resize(45056);
    tables.insert(tables.end(), g_inverse32.begin(), g_inverse32.end());
    g_tables = [g_device newBufferWithBytes:tables.data() length:tables.size() * 4 options:MTLResourceStorageModeShared];
    for (int i = 0; i < 8; ++i) {
        MTLSamplerDescriptor *d = [MTLSamplerDescriptor new];
        d.minFilter = d.magFilter = (i & 4) ? MTLSamplerMinMagFilterLinear : MTLSamplerMinMagFilterNearest;
        d.sAddressMode = (i & 1) ? MTLSamplerAddressModeClampToEdge : MTLSamplerAddressModeRepeat;
        d.tAddressMode = (i & 2) ? MTLSamplerAddressModeClampToEdge : MTLSamplerAddressModeRepeat;
        g_samplers[i] = [g_device newSamplerStateWithDescriptor:d];
    }
    MTLTextureDescriptor *dd = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm width:1 height:1 mipmapped:NO];
    g_dummy = [g_device newTextureWithDescriptor:dd];
    // Decoded textures: private, without ShaderWrite, so the GPU may compress them (#63).
    id<MTLCommandBuffer> cb = [g_queue commandBuffer];
    id<MTLBlitCommandEncoder> bl = [cb blitCommandEncoder];
    for (const Decoded &d : g_decoded) {
        MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm width:d.w height:d.h mipmapped:NO];
        td.storageMode = MTLStorageModePrivate;
        td.usage = MTLTextureUsageShaderRead;
        id<MTLTexture> tex = [g_device newTextureWithDescriptor:td];
        id<MTLBuffer> staging = [g_device newBufferWithBytes:d.rgba.data() length:d.rgba.size() * 4 options:MTLResourceStorageModeShared];
        [bl copyFromBuffer:staging sourceOffset:0 sourceBytesPerRow:d.w * 4 sourceBytesPerImage:d.w * d.h * 4 sourceSize:MTLSizeMake(d.w, d.h, 1) toTexture:tex destinationSlice:0
               destinationLevel:0
              destinationOrigin:MTLOriginMake(0, 0, 0)];
        g_decoded_tex.push_back(tex);
    }
    [bl endEncoding];
    [cb commit];
    [cb waitUntilCompleted];
    MTLRenderPipelineDescriptor *fd = [MTLRenderPipelineDescriptor new];
    fd.vertexFunction = [g_library newFunctionWithName:@"fill_vs"];
    fd.fragmentFunction = [g_library newFunctionWithName:@"fill_fs"];
    fd.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
    g_fill = [g_device newRenderPipelineStateWithDescriptor:fd error:&err];
}

double gpu_ms(id<MTLCommandBuffer> cb) { return (cb.GPUEndTime - cb.GPUStartTime) * 1000.0; }

double median(std::vector<double> v) {
    if (v.empty()) return 0;
    std::sort(v.begin(), v.end());
    return v[v.size() / 2];
}

// The fixed cost of a pass: `n` passes of one 64x32 target each (load, one full-tile sprite, store),
// against the same `n` sprites in one pass over a target that holds them all.
void pass_cost(double scale, int n, double &separate_ms, double &together_ms, bool untracked = false, bool dont_care = false) {
    const NSUInteger tw = static_cast<NSUInteger>(std::ceil(64 * scale)), th = static_cast<NSUInteger>(std::ceil(32 * scale));
    std::vector<id<MTLTexture>> tiles;
    for (int i = 0; i < n; ++i) {
        MTLTextureDescriptor *d = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm width:tw height:th mipmapped:NO];
        d.storageMode = MTLStorageModePrivate;
        d.usage = MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead;
        if (untracked) d.hazardTrackingMode = MTLHazardTrackingModeUntracked;
        tiles.push_back([g_device newTextureWithDescriptor:d]);
    }
    const int cols = 10, rows = (n + cols - 1) / cols;
    MTLTextureDescriptor *ad = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm width:tw * cols height:th * rows mipmapped:NO];
    ad.storageMode = MTLStorageModePrivate;
    ad.usage = MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead;
    id<MTLTexture> atlas = [g_device newTextureWithDescriptor:ad];
    std::vector<simd_float4> rects;
    for (int i = 0; i < n; ++i) {
        const float x0 = static_cast<float>(i % cols) / cols * 2 - 1, y0 = 1 - static_cast<float>(i / cols) / rows * 2;
        rects.push_back(simd_make_float4(x0, y0, x0 + 2.0f / cols, y0 - 2.0f / rows));
    }
    const simd_float4 full = {-1, 1, 1, -1};
    std::vector<double> a, b;
    std::mutex m;
    auto a_push = [&](id<MTLCommandBuffer> d) {
        std::lock_guard<std::mutex> g(m);
        a.push_back(gpu_ms(d));
    };
    auto b_push = [&](id<MTLCommandBuffer> d) {
        std::lock_guard<std::mutex> g(m);
        b.push_back(gpu_ms(d));
    };
    for (int rep = 0; rep < 41; ++rep) {
        id<MTLCommandBuffer> cb = [g_queue commandBuffer];
        for (int i = 0; i < n; ++i) {
            MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
            rp.colorAttachments[0].texture = tiles[static_cast<std::size_t>(i)];
            rp.colorAttachments[0].loadAction = dont_care ? MTLLoadActionDontCare : MTLLoadActionLoad;
            rp.colorAttachments[0].storeAction = MTLStoreActionStore;
            id<MTLRenderCommandEncoder> enc = [cb renderCommandEncoderWithDescriptor:rp];
            [enc setRenderPipelineState:g_fill];
            [enc setVertexBytes:&full length:sizeof full atIndex:0];
            [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:6];
            [enc endEncoding];
        }
        [cb addCompletedHandler:^(id<MTLCommandBuffer> done) { a_push(done); }];
        [cb commit];
        id<MTLCommandBuffer> cb2 = [g_queue commandBuffer];
        MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
        rp.colorAttachments[0].texture = atlas;
        rp.colorAttachments[0].loadAction = MTLLoadActionLoad;
        rp.colorAttachments[0].storeAction = MTLStoreActionStore;
        id<MTLRenderCommandEncoder> enc = [cb2 renderCommandEncoderWithDescriptor:rp];
        [enc setRenderPipelineState:g_fill];
        [enc setVertexBytes:rects.data() length:rects.size() * sizeof(simd_float4) atIndex:0];
        [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:static_cast<NSUInteger>(6 * n)];
        [enc endEncoding];
        [cb2 addCompletedHandler:^(id<MTLCommandBuffer> done) { b_push(done); }];
        [cb2 commit];
        if (rep == 40) [cb2 waitUntilCompleted];
    }
    a.erase(a.begin(), a.begin() + std::min<std::size_t>(a.size(), 5));
    b.erase(b.begin(), b.begin() + std::min<std::size_t>(b.size(), 5));
    std::lock_guard<std::mutex> g(m);
    separate_ms = median(a);
    together_ms = median(b);
}

void write_ppm(const std::string &path, std::uint32_t w, std::uint32_t h, const std::vector<std::uint32_t> &rgba) {
    std::FILE *f = std::fopen(path.c_str(), "wb");
    if (!f) return;
    std::fprintf(f, "P6\n%u %u\n255\n", w, h);
    std::vector<std::uint8_t> row(static_cast<std::size_t>(w) * 3);
    for (std::uint32_t y = 0; y < h; ++y) {
        for (std::uint32_t x = 0; x < w; ++x) {
            const std::uint32_t c = rgba[static_cast<std::size_t>(y) * w + x];
            row[x * 3] = static_cast<std::uint8_t>(c);
            row[x * 3 + 1] = static_cast<std::uint8_t>(c >> 8);
            row[x * 3 + 2] = static_cast<std::uint8_t>(c >> 16);
        }
        std::fwrite(row.data(), 1, row.size(), f);
    }
    std::fclose(f);
}

}

// The colour LUT loop on its own, from the input the CPU renderer had and against the answer it got (#75). Each frame that has the loop: the 1x scene target is seeded with GS memory as it was
// when the loop began, only the loop's batches are encoded (in the groups of the atlas schedule: the 64x32 scratch tiles in one atlas pass, the strips into the scene in one pass), and each
// strip's box is compared with the CPU renderer's memory right after that strip. Seeding the loop's input removes the scene's own differences from the comparison (they spread through the
// palettes: 76% of pixels within 2 at the end of a whole frame in #56).
void lut_check(const Options &opt, const std::vector<std::vector<Group>> &atlas_order) {
    std::uint64_t frames = 0, strips = 0, pixels = 0, within = 0, over = 0;
    int worst = 0;
    std::uint64_t per_channel_over[3] = {}, changed_by_loop = 0, kept_seed = 0;
    for (std::size_t fi = 0; fi < g_frames.size(); ++fi) {
        const Frame &f = g_frames[fi];
        if (f.pre_lut.empty() || f.lut_scene < 0) continue;
        Textures tx;
        tx.scale = 1.0;
        const Target &st = g_targets[static_cast<std::size_t>(f.lut_scene)];
        id<MTLTexture> scene = texture_of(tx, f.lut_scene, 0);
        std::vector<std::uint32_t> seed;
        {
            const std::uint32_t w = cols_of(st), h = rows_of(st);
            std::vector<std::uint8_t> now(memory(), memory() + kMemorySize);
            std::memcpy(memory(), f.pre_lut.data(), kMemorySize);
            std::vector<std::uint32_t> px(static_cast<std::size_t>(w) * h);
            for (std::uint32_t y = 0; y < h; ++y)
                for (std::uint32_t x = 0; x < w; ++x) px[static_cast<std::size_t>(y) * w + x] = read_pixel(PSMCT32, st.page * 32, st.bw, x, y);
            std::memcpy(memory(), now.data(), kMemorySize);
            seed = px;
            id<MTLBuffer> up = [g_device newBufferWithBytes:px.data() length:px.size() * 4 options:MTLResourceStorageModeShared];
            id<MTLCommandBuffer> cb = [g_queue commandBuffer];
            id<MTLBlitCommandEncoder> bl = [cb blitCommandEncoder];
            [bl copyFromBuffer:up sourceOffset:0 sourceBytesPerRow:w * 4 sourceBytesPerImage:px.size() * 4 sourceSize:MTLSizeMake(w, h, 1) toTexture:scene destinationSlice:0
                   destinationLevel:0
                  destinationOrigin:MTLOriginMake(0, 0, 0)];
            [bl endEncoding];
            [cb commit];
            [cb waitUntilCompleted];
        }
        id<MTLCommandBuffer> cb = [g_queue commandBuffer];
        encode(cb, f, atlas_order[fi], tx, true, false, true);
        [cb commit];
        [cb waitUntilCompleted];
        if (cb.error) std::fprintf(stderr, "[metal] LUT check, frame %llu: %s\n", static_cast<unsigned long long>(f.number), cb.error.localizedDescription.UTF8String);
        auto it = tx.last.find(f.lut_scene);
        if (it == tx.last.end()) {
            std::fprintf(stderr, "[metal] LUT check, frame %llu: the loop wrote nothing\n", static_cast<unsigned long long>(f.number));
            continue;
        }
        id<MTLTexture> out = it->second;
        const NSUInteger w = out.width, h = out.height;
        id<MTLBuffer> rb = [g_device newBufferWithLength:w * h * 4 options:MTLResourceStorageModeShared];
        id<MTLCommandBuffer> c2 = [g_queue commandBuffer];
        id<MTLBlitCommandEncoder> bl = [c2 blitCommandEncoder];
        [bl copyFromTexture:out sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(0, 0, 0) sourceSize:MTLSizeMake(w, h, 1) toBuffer:rb destinationOffset:0
              destinationBytesPerRow:w * 4
            destinationBytesPerImage:w * h * 4];
        [bl endEncoding];
        [c2 commit];
        [c2 waitUntilCompleted];
        const std::uint32_t *px = static_cast<const std::uint32_t *>(rb.contents);
        ++frames;
        const std::size_t st_cols = cols_of(st);
        std::uint64_t f_over = 0, f_pixels = 0;
        int shown = 0;
        for (const Batch &b : f.b) {
            if (b.post.empty()) continue;
            ++strips;
            const int bw = b.x1 - b.x0 + 1, bh = b.y1 - b.y0 + 1;
            for (int y = 0; y < bh; ++y)
                for (int x = 0; x < bw; ++x) {
                    const std::uint32_t a = px[static_cast<std::size_t>(b.y0 + y) * w + static_cast<std::size_t>(b.x0 + x)], r = b.post[static_cast<std::size_t>(y) * bw + x];
                    int d = 0;
                    for (int ch = 0; ch < 3; ++ch) {
                        const int dc = std::abs(static_cast<int>((a >> (8 * ch)) & 255u) - static_cast<int>((r >> (8 * ch)) & 255u));
                        per_channel_over[ch] += dc > 2;
                        d = std::max(d, dc);
                    }
                    {
                        const std::uint32_t s0 = seed[static_cast<std::size_t>(b.y0 + y) * st_cols + static_cast<std::size_t>(b.x0 + x)];
                        int ds = 0;
                        for (int ch = 0; ch < 3; ++ch) ds = std::max(ds, std::abs(static_cast<int>((s0 >> (8 * ch)) & 255u) - static_cast<int>((r >> (8 * ch)) & 255u)));
                        if (ds > 2) {
                            ++changed_by_loop;
                            int da = 0;
                            for (int ch = 0; ch < 3; ++ch) da = std::max(da, std::abs(static_cast<int>((s0 >> (8 * ch)) & 255u) - static_cast<int>((a >> (8 * ch)) & 255u)));
                            kept_seed += da <= 2;
                        }
                    }
                    ++pixels, ++f_pixels;
                    within += d <= 2;
                    over += d > 2, f_over += d > 2;
                    worst = std::max(worst, d);
                    if (d > 2 && shown++ < 4)
                        std::fprintf(stderr, "    frame %llu (%d,%d): metal %06X cpu %06X\n", static_cast<unsigned long long>(f.number), b.x0 + x, b.y0 + y, a & 0xFFFFFFu,
                                     r & 0xFFFFFFu);
                }
        }
        std::fprintf(stderr, "  LUT loop, frame %llu: %llu pixels in the strips, %llu beyond 2 per channel\n", static_cast<unsigned long long>(f.number),
                     static_cast<unsigned long long>(f_pixels), static_cast<unsigned long long>(f_over));
    }
    (void)opt;
    if (!frames) {
        std::fprintf(stderr, "[metal] LUT check: no frame with the colour LUT loop\n");
        return;
    }
    std::fprintf(stderr, "[metal] LUT check control: the loop changes %llu of those pixels by more than 2 (%.1f%%); Metal left %llu of them as the seeded scene had them\n",
                 static_cast<unsigned long long>(changed_by_loop), 100.0 * static_cast<double>(changed_by_loop) / static_cast<double>(std::max<std::uint64_t>(pixels, 1)),
                 static_cast<unsigned long long>(kept_seed));
    std::fprintf(
        stderr, "[metal] LUT check at 1x, %llu frames, %llu strips, %llu pixels: %llu within 2 per channel (%.4f%%), %llu beyond (R %llu, G %llu, B %llu), largest difference %d\n",
        static_cast<unsigned long long>(frames), static_cast<unsigned long long>(strips), static_cast<unsigned long long>(pixels), static_cast<unsigned long long>(within),
        100.0 * static_cast<double>(within) / static_cast<double>(std::max<std::uint64_t>(pixels, 1)), static_cast<unsigned long long>(over),
        static_cast<unsigned long long>(per_channel_over[0]), static_cast<unsigned long long>(per_channel_over[1]), static_cast<unsigned long long>(per_channel_over[2]), worst);
}

int run(const Options &opt) {
    if (g_frames.empty()) {
        std::fprintf(stderr, "[metal] no frames recorded\n");
        return 1;
    }
    @autoreleasepool {
        setup();
        std::FILE *out = opt.out.empty() ? nullptr : std::fopen(opt.out.c_str(), "w");
        if (out) std::fprintf(out, "frame\tscale\tschedule\tgpu_ms\tpasses\tdraws\trenames\tcopies\tbatches\tprims_vertices\n");
        std::size_t batches = 0, passes = 0, view = 0, fetch = 0, decoded = 0, target = 0, palette = 0, plain = 0, two = 0;
        for (const Frame &f : g_frames) {
            batches += f.b.size();
            passes += f.p.size();
            for (const Batch &b : f.b) {
                view += b.src == kSrcView;
                decoded += b.src == kSrcDecoded;
                target += b.src == kSrcTarget;
                palette += b.src == kSrcIndexed;
                plain += b.src == kSrcNone;
                const Plan pl = plan(b, b.z >= 0);
                fetch += pl.n && pl.k[0].fetch;
                two += pl.n == 2;
            }
        }
        const double nf = static_cast<double>(g_frames.size());
        std::fprintf(stderr,
                     "[metal] %zu frames (%llu-%llu): %.0f batches, %.0f direct passes per frame. Batches per frame: %.0f untextured, %.0f decoded texture, "
                     "%.0f target in its layout, %.0f target through GS addresses, %.0f uploaded indices with a drawn palette; %.0f framebuffer fetch, %.0f two draws\n",
                     g_frames.size(), static_cast<unsigned long long>(g_frames.front().number), static_cast<unsigned long long>(g_frames.back().number), batches / nf, passes / nf,
                     plain / nf, decoded / nf, target / nf, view / nf, palette / nf, fetch / nf, two / nf);
        std::fprintf(stderr, "[metal] %zu decoded textures (%.0f ms on the CPU), %zu targets\n", g_decoded.size(), g_decode_ms_us / 1000.0, g_targets.size());
        for (std::size_t i = 0; i < g_targets.size(); ++i) {
            const Target &t = g_targets[i];
            std::fprintf(stderr, "  target %zu: page %03X, FBW %u, %u x %u, %s\n", i, t.page, t.bw, cols_of(t), rows_of(t),
                         t.kind == kZ         ? "Z"
                         : t.kind == kColor16 ? "16-bit"
                                              : "32-bit");
        }
        struct Schedule {
            const char *name;
            int reorder;
            bool skip_view;
            bool lut_only;
        };
        const Schedule schedules[] = {
            {"direct", 0, false, false}, {"reordered", 1, false, false}, {"atlas", 2, false, false}, {"atlas_nolut", 2, true, false}, {"atlas_lut", 2, false, true}};
        std::vector<std::vector<Group>> orders[3];
        int cycles = 0;
        for (const Frame &f : g_frames) {
            bool cycle = false, cycle2 = false;
            orders[0].push_back(direct(f));
            orders[1].push_back(reordered(f, cycle, false));
            orders[2].push_back(reordered(f, cycle2, true));
            cycles += cycle + cycle2;
        }
        if (cycles) std::fprintf(stderr, "[metal] %d frames had a cycle in the reordered schedule (kept capture order)\n", cycles);
        lut_check(opt, orders[2]);
        std::fprintf(
            stderr,
            "[metal] recording on the GS thread: %.2f ms per frame (%.2f ms of it decoding textures on the CPU, as the renderer must; the checks' own snapshots, %.2f ms per frame, left out)\n",
            (g_record_us - g_check_us) / 1000.0 / static_cast<double>(g_frames.size()), g_decode_ms_us / 1000.0 / static_cast<double>(g_frames.size()),
            g_check_us / 1000.0 / static_cast<double>(g_frames.size()));
        // Frames after the first: the first one starts from pages drawn before the capture.
        const std::size_t from = g_frames.size() > 1 ? 1 : 0;
        std::fprintf(stderr, "\n  scale  schedule          GPU ms/frame alone (min-max)  in a row  CPU enc  passes  draws  renames\n");
        for (double s : opt.scales) {
            Textures tx;
            tx.scale = s;
            for (const Schedule &sch : schedules) {
                const auto &order = orders[sch.reorder];
                // Warm-up: compiles pipelines, allocates targets.
                for (std::size_t i = 0; i < g_frames.size(); ++i) {
                    id<MTLCommandBuffer> cb = [g_queue commandBuffer];
                    encode(cb, g_frames[i], order[i], tx, sch.reorder != 0, sch.skip_view, sch.lut_only);
                    [cb commit];
                    [cb waitUntilCompleted];
                }
                // Two measures. Alone: one frame at a time, its command buffer's GPU time (a frame's
                // latency). In a row: frames back to back with up to three in flight, as a game keeps
                // the GPU busy; GPU time from the first frame's start to the last one's end, per frame.
                // With frames in flight the GPU overlaps one frame's start with the previous one's
                // end, so a command buffer's own time is no longer the frame's cost.
                std::vector<std::vector<double>> times(g_frames.size());
                std::vector<Stats> stats(g_frames.size());
                double throughput = 0, encode_ms = 0;
                for (int depth : {1, 3}) {
                    dispatch_semaphore_t slots = dispatch_semaphore_create(depth);
                    std::mutex lock;
                    double span_lo = 1e30, span_hi = 0;
                    std::size_t submitted = 0;
                    const auto t_enc = encode_ms;
                    for (int rep = 0; rep < opt.repeats; ++rep)
                        for (std::size_t i = from; i < g_frames.size(); ++i) {
                            @autoreleasepool {
                                dispatch_semaphore_wait(slots, DISPATCH_TIME_FOREVER);
                                const auto t0 = std::chrono::steady_clock::now();
                                id<MTLCommandBuffer> cb = [g_queue commandBuffer];
                                stats[i] = encode(cb, g_frames[i], order[i], tx, sch.reorder != 0, sch.skip_view, sch.lut_only);
                                encode_ms += std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - t0).count();
                                std::vector<double> *slot = depth == 1 ? &times[i] : nullptr;
                                std::mutex *mx = &lock;
                                double *plo = &span_lo, *phi = &span_hi;
                                [cb addCompletedHandler:^(id<MTLCommandBuffer> done) {
                                    {
                                        std::lock_guard<std::mutex> g(*mx);
                                        if (done.error) std::fprintf(stderr, "[metal] command buffer error: %s\n", done.error.localizedDescription.UTF8String);
                                        if (slot) slot->push_back(gpu_ms(done));
                                        *plo = std::min(*plo, done.GPUStartTime);
                                        *phi = std::max(*phi, done.GPUEndTime);
                                    }
                                    dispatch_semaphore_signal(slots);
                                }];
                                [cb commit];
                                ++submitted;
                            }
                        }
                    for (int k = 0; k < depth; ++k) dispatch_semaphore_wait(slots, DISPATCH_TIME_FOREVER);
                    for (int k = 0; k < depth; ++k) dispatch_semaphore_signal(slots);
                    if (depth == 3) {
                        throughput = (span_hi - span_lo) * 1000.0 / static_cast<double>(submitted);
                        encode_ms = (encode_ms - t_enc) / static_cast<double>(submitted);
                    }
                }
                const std::size_t submitted = 1;
                double sum = 0, lo = 1e30, hi = 0, sp = 0, sd = 0, sr = 0;
                for (std::size_t i = from; i < g_frames.size(); ++i) {
                    const double m = median(times[i]);
                    sum += m, lo = std::min(lo, m), hi = std::max(hi, m);
                    sp += stats[i].groups, sd += stats[i].draws, sr += stats[i].renames;
                    if (out)
                        std::fprintf(out, "%llu\t%.2f\t%s\t%.3f\t%d\t%d\t%d\t%d\t%zu\t%zu\n", static_cast<unsigned long long>(g_frames[i].number), s, sch.name, m, stats[i].groups,
                                     stats[i].draws, stats[i].renames, stats[i].copies, g_frames[i].b.size(), g_frames[i].v.size());
                }
                const double k = static_cast<double>(g_frames.size() - from);
                std::fprintf(stderr, "  %4.2fx  %-16s  %6.2f  (%5.2f-%5.2f)  %6.2f  %5.2f    %5.0f  %5.0f  %5.0f\n", s, sch.name, sum / k, lo, hi, throughput,
                             encode_ms / static_cast<double>(submitted), sp / k, sd / k, sr / k);
                if (out) std::fprintf(out, "mean\t%.2f\t%s\talone %.3f in_a_row %.3f\n", s, sch.name, sum / k, throughput);
            }
            double separate, together;
            pass_cost(s, 140, separate, together);
            std::fprintf(stderr, "  %4.2fx  140 passes of one 64x32 tile: %.3f ms, the same 140 sprites in one pass: %.3f ms -> %.1f us per pass\n", s, separate, together,
                         (separate - together) / 139.0 * 1000.0);

            if (!opt.dump_dir.empty() && s == opt.scales.front()) {
                // The last frame in each schedule, then every 32-bit target at least 256 wide, with the
                // CPU renderer's memory (which holds the end of the same frame) beside it.
                const std::size_t last = g_frames.size() - 1;
                for (int which = 0; which < 3; ++which) {
                    tx.last.clear();
                    id<MTLCommandBuffer> cb = [g_queue commandBuffer];
                    encode(cb, g_frames[last], orders[which][last], tx, which != 0, false);
                    [cb commit];
                    [cb waitUntilCompleted];
                    for (std::size_t ti = 0; ti < g_targets.size(); ++ti) {
                        const Target &t = g_targets[ti];
                        if (t.kind != kColor32 || t.bw * 64 < 256 || !tx.last.count(static_cast<int>(ti))) continue;
                        id<MTLTexture> tex = tx.last[static_cast<int>(ti)];
                        const NSUInteger w = tex.width, h = tex.height;
                        id<MTLBuffer> rb = [g_device newBufferWithLength:w * h * 4 options:MTLResourceStorageModeShared];
                        id<MTLCommandBuffer> c2 = [g_queue commandBuffer];
                        id<MTLBlitCommandEncoder> bl = [c2 blitCommandEncoder];
                        [bl copyFromTexture:tex sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(0, 0, 0) sourceSize:MTLSizeMake(w, h, 1) toBuffer:rb destinationOffset:0
                              destinationBytesPerRow:w * 4
                            destinationBytesPerImage:w * h * 4];
                        [bl endEncoding];
                        [c2 commit];
                        [c2 waitUntilCompleted];
                        std::vector<std::uint32_t> px(w * h);
                        std::memcpy(px.data(), rb.contents, px.size() * 4);
                        static const char *const names[3] = {"direct", "reordered", "atlas"};
                        char name[256];
                        std::snprintf(name, sizeof name, "%s/metal_%03X_%u_%.2fx_%s.ppm", opt.dump_dir.c_str(), t.page, t.bw, s, names[which]);
                        write_ppm(name, static_cast<std::uint32_t>(w), static_cast<std::uint32_t>(h), px);
                        const std::uint32_t rw = cols_of(t), rh = rows_of(t);
                        std::vector<std::uint32_t> ref(static_cast<std::size_t>(rw) * rh);
                        for (std::uint32_t y = 0; y < rh; ++y)
                            for (std::uint32_t x = 0; x < rw; ++x) ref[static_cast<std::size_t>(y) * rw + x] = read_pixel(PSMCT32, t.page * 32, t.bw, x, y);
                        std::snprintf(name, sizeof name, "%s/cpu_%03X_%u.ppm", opt.dump_dir.c_str(), t.page, t.bw);
                        write_ppm(name, rw, rh, ref);
                        if (s == 1.0) {
                            std::uint64_t close = 0, total = 0;
                            int worst = 0;
                            for (std::uint32_t y = 0; y < rh; ++y)
                                for (std::uint32_t x = 0; x < rw; ++x) {
                                    const std::uint32_t a = px[static_cast<std::size_t>(y) * w + x], r = ref[static_cast<std::size_t>(y) * rw + x];
                                    int d = 0;
                                    for (int ch = 0; ch < 24; ch += 8) d = std::max(d, std::abs(static_cast<int>((a >> ch) & 255u) - static_cast<int>((r >> ch) & 255u)));
                                    close += d <= 2;
                                    ++total;
                                    worst = std::max(worst, d);
                                }
                            std::fprintf(stderr, "  %-9s target %03X/%u: %.2f%% of pixels within 2 of the CPU renderer (largest difference %d)\n", names[which], t.page, t.bw,
                                         100.0 * static_cast<double>(close) / static_cast<double>(total), worst);
                        }
                    }
                }
            }
        }
        std::fprintf(stderr, "[metal] %zu pipelines, %.0f ms compiling\n", g_pipelines.size(), g_compile_ms);
        if (out) std::fclose(out);
    }
    return 0;
}

}
