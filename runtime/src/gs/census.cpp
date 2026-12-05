// Implementation of the GS frame census (interface in census.hpp, #56): the page table, batch and pass tracking, the reorder estimate and
// the per-frame report written to PS2_GS_CENSUS. A diagnostic only; it draws nothing and changes no GS state.

#include "census.hpp"

#include <algorithm>
#include <array>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <map>
#include <string>
#include <unordered_set>
#include <vector>

// What is counted, and the model behind the pass numbers (#56):
//
// - A batch is a run of primitives with the same drawing state (as PS2_CAPTURE groups them): one
//   draw call for a hardware renderer.
// - GS memory is tracked in 8 KB pages (512 of them). Every page remembers what wrote it last: a
//   draw (colour or Z), a host upload or a local copy, with the pass, batch and frame.
// - A pass is a run of batches into one colour target (FBP, FBW, PSM) and one Z buffer (ZBP, ZPSM,
//   only for batches that test or write Z). The renderer is assumed to record draws before encoding,
//   so textures are decoded ahead of the pass from a copy of the uploaded data and an upload into a
//   texture page does not break it. A pass ends when the target changes, when a batch samples pages
//   the pass has drawn (or its own pages), when a CLUT is loaded from them, on any local copy or
//   download (a blit or a wait), on an upload into pages the pass draws, and at the end of the frame.
// - The reorder estimate merges each pass into the latest earlier pass of the same target when no
//   event in between depends on that pass and is depended on by it (page overlap: read after
//   write, write after write, and a pass writing pages an earlier one sampled). Uploaded and copied
//   texture data is versioned, so overwriting a page that was sampled is not a dependency for them.

namespace ps2::gs::census {

extern const bool g_on = std::getenv("PS2_GS_CENSUS") != nullptr;

namespace {

struct Pages {
    std::uint64_t w[8] = {};
    void set(std::uint32_t p) { w[(p >> 6) & 7] |= 1ull << (p & 63); }
    bool any() const {
        for (auto x : w)
            if (x) return true;
        return false;
    }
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

enum Writer : std::uint8_t { kNone, kUpload, kCopy, kColor, kDepth };

struct Page {
    Writer writer = kNone;
    std::uint8_t psm = 0;
    std::uint32_t pass = 0, key = 0;
    std::uint64_t batch = 0, frame = 0, stamp = 0;
    std::uint64_t hash = 0, hashed = ~0ull;  // content hash, and the stamp it was taken at
};

Page g_pages[512];
std::uint64_t g_stamp = 0;

// GS memory is current wherever the CPU rasteriser draws every primitive: gs-replay, PS2_GS=cpu and PS2_HW_CPU=1. Then texture and CLUT
// identity come from page contents; in a hardware renderer game run (PS2_GS_RENDERER=hw, the CPU rasteriser off) from the write stamps,
// which count a re-upload of the same data as new.
const bool g_content = [] {
    const char *renderer = std::getenv("PS2_GS_RENDERER"), *gs = std::getenv("PS2_GS");
    const bool hw_game = renderer && std::strcmp(renderer, "hw") == 0 && !(gs && std::strcmp(gs, "cpu") == 0) && !std::getenv("PS2_HW_CPU");
    return !hw_game;
}();

std::uint64_t mix(std::uint64_t h, std::uint64_t v) {
    h ^= v + 0x9E3779B97F4A7C15ull + (h << 6) + (h >> 2);
    h ^= h >> 31;
    h *= 0xBF58476D1CE4E5B9ull;
    return h ^ (h >> 29);
}

std::uint32_t bits(std::uint32_t psm) {
    switch (psm) {
    case PSMCT16:
    case PSMCT16S:
    case PSMZ16:
    case PSMZ16S: return 16;
    case PSMCT24:
    case PSMZ24: return 24;
    case PSMT8: return 8;
    case PSMT4: return 4;
    default: return 32;
    }
}

// Layout of a page: what a texture must match to read a target's pages as they are.
int layout(std::uint32_t psm) {
    switch (psm) {
    case PSMCT16: return 1;
    case PSMCT16S: return 2;
    case PSMT8: return 3;
    case PSMT4: return 4;
    case PSMZ32:
    case PSMZ24: return 5;
    case PSMZ16: return 6;
    case PSMZ16S: return 7;
    default: return 0;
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

enum Reason { kSwitch, kZSwitch, kSample, kFeedback, kClut, kCopyBreak, kUploadBreak, kDownloadBreak, kEnd, kReasons };
const char *const kReasonNames[kReasons] = {"target", "zbuf", "sample", "feedback", "clut", "copy", "upload", "download", "end"};

struct Event {
    bool pass = false;
    std::uint32_t color = 0, z = 0;
    Pages r, w;
    std::uint32_t batches = 0, prims = 0;
    int x0 = 0, y0 = 0, x1 = -1, y1 = -1;
    Reason reason = kEnd;
    std::vector<std::uint32_t> sources;  // targets whose pages this pass samples (textures and CLUTs)
};

struct Open {
    bool open = false;
    std::uint32_t id = 0;
    Event e;
};

struct BatchState {
    bool open = false;
    std::uint64_t prim = 0, frame = 0, zbuf = 0, tex0 = 0, tex1 = 0, clamp = 0, alpha = 0, test = 0, fba = 0, texa = 0, colclamp = 0, pabe = 0, dthe = 0, scissor = 0, miptbp1 = 0,
                  miptbp2 = 0, clut = 0;
    int ctx = 0;
    std::uint32_t count = 0;
    float x0 = 0, y0 = 0, x1 = 0, y1 = 0, u0 = 0, v0 = 0, u1 = 0, v1 = 0;
    bool uv_bad = false;
};

using Counts = std::map<std::string, std::uint64_t>;

struct Frame {
    std::uint64_t prims = 0, batches = 0;
    Counts c;
    std::vector<Event> events;
    std::vector<std::uint64_t> rt_distance;
    std::unordered_set<std::uint64_t> keys, rendered_clut_keys, rendered_keys, miptbp;
    std::map<std::uint32_t, int> target_rows;
    std::map<std::uint32_t, std::uint32_t> target_batches;
};

std::FILE *g_out = nullptr, *g_detail = nullptr;
bool g_started = false;
std::uint64_t g_frame = 0, g_batch_index = 0;
std::uint32_t g_pass_id = 0;
std::uint64_t g_clut_serial = 0, g_clut_id = 0;
bool g_clut_rendered = false;
Pages g_clut_pages;  // GPU-written pages the CLUT came from, until the next batch takes them
BatchState g_batch;
Open g_pass;
Frame g_f;
std::unordered_set<std::uint64_t> g_decoded;

void open_files() {
    static bool tried = false;
    if (tried) return;
    tried = true;
    const char *path = std::getenv("PS2_GS_CENSUS");
    g_out = std::fopen(path, "w");
    g_detail = std::fopen((std::string(path) + ".passes").c_str(), "w");
    if (!g_out) std::fprintf(stderr, "[census] cannot write %s\n", path);
    else std::fprintf(stderr, "[census] writing %s\n", path);
    if (g_detail) std::fprintf(g_detail, "frame\tpass\ttarget\tzbuf\tbatches\tprims\tbox\tended_by\tsamples\treordered\trenamed\n");
}

std::uint32_t color_key(std::uint64_t frame) {
    return (static_cast<std::uint32_t>(frame) & 0x1FFu) | ((static_cast<std::uint32_t>(frame >> 16) & 0x3Fu) << 9) | ((static_cast<std::uint32_t>(frame >> 24) & 0x3Fu) << 15);
}
std::uint32_t z_key(std::uint64_t zbuf) { return 0x80000000u | (static_cast<std::uint32_t>(zbuf) & 0x1FFu) | ((static_cast<std::uint32_t>(zbuf >> 24) & 0xFu) << 9); }

std::string target_name(std::uint32_t key) {
    char s[48];
    std::snprintf(s, sizeof s, "%03X/%u/%02X", key & 0x1FFu, (key >> 9) & 0x3Fu, (key >> 15) & 0x3Fu);
    return s;
}
std::string z_name(std::uint32_t key) {
    if (!key) return "-";
    char s[32];
    std::snprintf(s, sizeof s, "%03X/%X", key & 0x1FFu, 0x30u | ((key >> 9) & 0xFu));
    return s;
}

std::uint64_t content(std::uint32_t p) {
    Page &page = g_pages[p];
    if (!g_content) return page.stamp;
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

bool gpu_data(const Page &p) { return p.writer == kColor || p.writer == kDepth || p.writer == kCopy; }

Pages gpu_pages(const Pages &in) {
    Pages out;
    in.each([&](std::uint32_t p) {
        if (gpu_data(g_pages[p])) out.set(p);
    });
    return out;
}

void close(Reason why) {
    if (!g_pass.open) return;
    g_pass.open = false;
    g_pass.e.reason = why;
    ++g_f.c[std::string("break.") + kReasonNames[why]];
    g_f.events.push_back(g_pass.e);
}

void mark(const Pages &p, Writer who, std::uint32_t psm, std::uint32_t key = 0) {
    ++g_stamp;
    p.each([&](std::uint32_t i) {
        Page &page = g_pages[i];
        page.key = key;
        page.writer = who;
        page.psm = static_cast<std::uint8_t>(psm);
        page.pass = g_pass.id;
        page.batch = g_batch_index;
        page.frame = g_frame;
        page.stamp = g_stamp;
    });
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
    int l = static_cast<int>(std::floor(lo)), h = static_cast<int>(std::floor(hi));
    if (mode == 1) {
        a = std::clamp(l, 0, last);
        b = std::clamp(h, 0, last);
    } else if (l >= 0 && h <= last) {
        a = l;
        b = h;
    }
}

void count(const char *name, std::uint64_t n = 1) { g_f.c[name] += n; }

void flush() {
    BatchState &b = g_batch;
    if (!b.open) return;
    b.open = false;
    ++g_f.batches;
    ++g_batch_index;

    const std::uint64_t prim = b.prim;
    const bool tme = (prim >> 4) & 1u, abe = (prim >> 6) & 1u, aa1 = (prim >> 7) & 1u;
    const std::uint32_t fbp = static_cast<std::uint32_t>(b.frame) & 0x1FFu, fbw = static_cast<std::uint32_t>(b.frame >> 16) & 0x3Fu;
    const std::uint32_t fpsm = static_cast<std::uint32_t>(b.frame >> 24) & 0x3Fu, fbmsk = static_cast<std::uint32_t>(b.frame >> 32);
    const std::uint32_t zbp = static_cast<std::uint32_t>(b.zbuf) & 0x1FFu, zpsm = 0x30u | (static_cast<std::uint32_t>(b.zbuf >> 24) & 0xFu);
    const bool zmsk = (b.zbuf >> 32) & 1u;
    const std::uint32_t t = static_cast<std::uint32_t>(b.test);
    const bool ate = t & 1u, date = (t >> 14) & 1u, zte = (t >> 16) & 1u;
    const std::uint32_t atst = (t >> 1) & 7u, afail = (t >> 12) & 3u, ztst = (t >> 17) & 3u;

    // Rectangle drawn, clipped to the scissor.
    const std::uint32_t sc0x = static_cast<std::uint32_t>(b.scissor) & 0x7FFu, sc1x = static_cast<std::uint32_t>(b.scissor >> 16) & 0x7FFu;
    const std::uint32_t sc0y = static_cast<std::uint32_t>(b.scissor >> 32) & 0x7FFu, sc1y = static_cast<std::uint32_t>(b.scissor >> 48) & 0x7FFu;
    const int bx0 = static_cast<int>(std::floor(b.x0)), by0 = static_cast<int>(std::floor(b.y0));
    const int x0 = std::max(bx0, static_cast<int>(sc0x)), y0 = std::max(by0, static_cast<int>(sc0y));
    const int x1 = std::min(std::max(bx0, static_cast<int>(std::ceil(b.x1)) - 1), static_cast<int>(sc1x));
    const int y1 = std::min(std::max(by0, static_cast<int>(std::ceil(b.y1)) - 1), static_cast<int>(sc1y));
    if (x1 < x0 || y1 < y0) {
        count("batch.outside_scissor");
        return;
    }

    const bool never_color = ate && atst == 0 && afail == 2;
    const bool color_write = fbmsk != 0xFFFFFFFFu && !never_color;
    const bool z_read = zte && ztst >= 2;
    const bool z_write = !zmsk && !(zte && ztst == 0) && !(ate && atst == 0 && (afail == 1 || afail == 3));
    const bool z_used = z_read || z_write;
    Pages color_pages, z_pages;
    if (color_write) color_pages = pages(fbp * 32, fbw, fpsm, x0, y0, x1, y1);
    if (z_used) z_pages = pages(zbp * 32, fbw, zpsm, x0, y0, x1, y1);
    Pages written = color_pages;
    if (z_write) written |= z_pages;

    // Texture pages and what wrote them.
    Pages tex_pages, tex_gpu;
    const std::uint32_t tpsm = static_cast<std::uint32_t>(b.tex0 >> 20) & 0x3Fu;
    bool rendered = false, feedback = false;
    if (tme) {
        count("batch.textured");
        const std::uint32_t tbp = static_cast<std::uint32_t>(b.tex0) & 0x3FFFu, tbw = static_cast<std::uint32_t>(b.tex0 >> 14) & 0x3Fu;
        const std::uint32_t tw = 1u << std::min<std::uint32_t>((b.tex0 >> 26) & 15u, 11u), th = 1u << std::min<std::uint32_t>((b.tex0 >> 30) & 15u, 11u);
        const std::uint64_t c = b.clamp;
        int u0, u1, v0, v1;
        texel_range(b.u0, b.u1, b.uv_bad, tw, c & 3u, (c >> 4) & 0x3FFu, (c >> 14) & 0x3FFu, u0, u1);
        texel_range(b.v0, b.v1, b.uv_bad, th, (c >> 2) & 3u, (c >> 24) & 0x3FFu, (c >> 34) & 0x3FFu, v0, v1);
        tex_pages = pages(tbp, tbw, tpsm, u0, v0, u1, v1);
        tex_gpu = gpu_pages(tex_pages);
        rendered = tex_gpu.any();
        feedback = tex_pages.meets(written) || (z_used && tex_pages.meets(z_pages));

        // Texture identity, as a cache keyed by TEX0 + CLUT (+ TEXA) would see it.
        std::uint64_t key = mix(0, b.tex0 & ((1ull << 34) - 1));
        if (indexed(tpsm)) key = mix(key, g_clut_id);
        if (bits(tpsm) <= 24 || (indexed(tpsm) && ((b.tex0 >> 51) & 0xFu) != 0)) key = mix(key, b.texa);
        if (rendered) {
            g_f.rendered_keys.insert(key);
            count("tex.rendered_reads");
            std::uint64_t newest = 0;
            bool same_pass = false, this_frame = false, reinterpret = false;
            tex_gpu.each([&](std::uint32_t p) {
                const Page &page = g_pages[p];
                newest = std::max(newest, page.batch);
                same_pass = same_pass || (g_pass.open && page.pass == g_pass.id);
                this_frame = this_frame || page.frame == g_frame;
                reinterpret = reinterpret || layout(page.psm) != layout(tpsm);
            });
            if (same_pass) count("tex.rendered_same_pass");
            else if (this_frame) count("tex.rendered_earlier_pass");
            else count("tex.rendered_older_frame");
            if (this_frame) g_f.rt_distance.push_back(g_batch_index - newest);
            if (reinterpret) count("tex.rendered_other_layout");
            if (indexed(tpsm)) count("tex.rendered_indexed");
        } else {
            // A CLUT drawn by the GS this frame makes every such key new: a palette lookup in the
            // shader, not a decode, is what those draws need.
            const bool rendered_clut = indexed(tpsm) && g_clut_rendered;
            (rendered_clut ? g_f.rendered_clut_keys : g_f.keys).insert(key);
            if (rendered_clut) count("tex.rendered_clut_draws");
            std::uint64_t version = key;
            tex_pages.each([&](std::uint32_t p) { version = mix(version, content(p)); });
            if (g_decoded.insert(version).second) {
                count(rendered_clut ? "tex.decodes_rendered_clut" : "tex.decodes");
                if (!rendered_clut && g_pass.open && g_pass.e.batches) count("tex.decodes_mid_pass");
                if (!rendered_clut) count("tex.decoded_texels", static_cast<std::uint64_t>(u1 - u0 + 1) * static_cast<std::uint64_t>(v1 - v0 + 1));
            }
        }
        if (feedback) count("tex.feedback");

        // Mipmaps.
        const std::uint64_t t1 = b.tex1;
        const std::uint32_t mxl = (t1 >> 2) & 7u, mmin = (t1 >> 6) & 7u;
        const bool lcm = t1 & 1u, mtba = (t1 >> 9) & 1u;
        const int k = static_cast<int>(static_cast<std::int16_t>(static_cast<std::uint16_t>((t1 >> 32) & 0xFFFu) << 4) >> 4);
        if ((t1 >> 5) & 1u || mmin & 1u) count("tex.bilinear");
        if (mxl) {
            count("mip.mxl_gt0");
            if (mmin < 2) count("mip.filter_without_mips");
            else if (lcm && k <= 0) count("mip.fixed_lod_base_only");
            else if (lcm) count("mip.fixed_lod");
            else count("mip.per_pixel_lod");
            if (mtba) count("mip.mtba");
            if (b.miptbp1 & 0x3FFFFFFFFFFFFull) {
                count("mip.miptbp1_set");
                g_f.miptbp.insert(b.miptbp1);
            }
            if (mxl > 3 && (b.miptbp2 & 0x3FFFFFFFFFFFFull)) {
                count("mip.miptbp2_set");
                g_f.miptbp.insert(b.miptbp2 ^ 0x8000000000000000ull);
            }
        }
    }

    // Blend.
    if (abe || aa1) {
        const std::uint32_t a = b.alpha & 3u, bb = (b.alpha >> 2) & 3u, c = (b.alpha >> 4) & 3u, d = (b.alpha >> 6) & 3u, fix = (b.alpha >> 32) & 0xFFu;
        const bool wrap = !(b.colclamp & 1u), pabe = b.pabe & 1u;
        if (a == bb) count(d == 1 ? "blend.keep_dst" : "blend.fixed");
        else if (c == 1 && fpsm != PSMCT24) count("blend.fbfetch_dst_alpha");
        else if (pabe) count("blend.fbfetch_pabe");
        else if (c == 2 && fix > 0x80) count("blend.fbfetch_fix_over_1");
        else if (c == 0) count("blend.fixed_src_alpha");
        else count("blend.fixed");
        if (wrap) count("blend.colclamp_wrap");
        if (a == 1 || bb == 1 || d == 1) count("blend.reads_dst");
        if (a != bb) {
            char kind[40];
            std::snprintf(kind, sizeof kind, "blendeq.%c%c%c%c", "SDZ?"[a], "SDZ?"[bb], "SDF?"[c], "SDZ?"[d]);
            count(kind);
        }
    } else {
        count("blend.off");
    }
    if ((b.dthe & 1u) && bits(fpsm) == 16) count("misc.dither16");
    if (b.fba & 1u) count("misc.fba");
    if (date) count((t >> 15) & 1u ? "misc.date_1" : "misc.date_0");
    if (ate && atst != 1) {
        static const char *const fails[4] = {"atest.keep", "atest.fb_only", "atest.zb_only", "atest.rgb_only"};
        count(atst == 0 ? "atest.never" : fails[afail]);
        if ((afail == 1 && z_write) || afail == 2 || afail == 3) count("atest.needs_split");
    }
    {
        char name[32];
        std::snprintf(name, sizeof name, "target.psm%02X", fpsm);
        count(name);
        if (z_used) {
            std::snprintf(name, sizeof name, "z.psm%02X%s", zpsm, z_write ? "" : "_readonly");
            count(name);
        } else {
            count("z.unused");
        }
        if (!color_write) count("target.z_only");
    }

    // Pass.
    const std::uint32_t ckey = color_write || !g_pass.open ? color_key(b.frame) : g_pass.e.color;
    const std::uint32_t zkey = z_used ? z_key(b.zbuf) : 0u;
    Pages sampled = tex_gpu;
    sampled |= g_clut_pages;
    g_clut_pages = Pages{};
    if (g_pass.open) {
        if (ckey != g_pass.e.color) close(kSwitch);
        else if (zkey && g_pass.e.z && zkey != g_pass.e.z) close(kZSwitch);
        else if (feedback) close(kFeedback);
        else if (sampled.meets(g_pass.e.w)) close(kSample);
    }
    if (!g_pass.open) {
        g_pass.open = true;
        g_pass.id = ++g_pass_id;
        g_pass.e = Event{};
        g_pass.e.pass = true;
        g_pass.e.color = ckey;
        g_pass.e.x0 = x0, g_pass.e.y0 = y0, g_pass.e.x1 = x1, g_pass.e.y1 = y1;
    }
    Event &e = g_pass.e;
    if (zkey && !e.z) e.z = zkey;
    sampled.each([&](std::uint32_t p) {
        const std::uint32_t k = g_pages[p].key;
        if (k && std::find(e.sources.begin(), e.sources.end(), k) == e.sources.end()) e.sources.push_back(k);
    });
    e.w |= written;
    e.r |= sampled;
    if (z_used && !z_write) e.r |= z_pages;
    ++e.batches;
    e.prims += b.count;
    e.x0 = std::min(e.x0, x0), e.y0 = std::min(e.y0, y0), e.x1 = std::max(e.x1, x1), e.y1 = std::max(e.y1, y1);
    int &rows = g_f.target_rows[ckey];
    rows = std::max(rows, y1 + 1);
    ++g_f.target_batches[ckey];
    // Pages that held another kind of data (Z under colour, colour under Z, another layout).
    bool alias_z = false, alias_layout = false;
    const auto check = [&](const Pages &ps, Writer as, std::uint32_t psm) {
        ps.each([&](std::uint32_t p) {
            const Page &page = g_pages[p];
            if (!gpu_data(page) || page.frame + 1 < g_frame) return;
            if ((page.writer == kDepth) != (as == kDepth) && page.writer != kCopy) alias_z = true;
            else if (layout(page.psm) != layout(psm)) alias_layout = true;
        });
    };
    if (color_write) check(color_pages, kColor, fpsm);
    if (z_write) check(z_pages, kDepth, zpsm);
    if (alias_z) count("alias.color_z_swap");
    if (alias_layout) count("alias.other_layout");
    if (color_write) mark(color_pages, kColor, fpsm, color_key(b.frame));
    if (z_write) mark(z_pages, kDepth, zpsm, z_key(b.zbuf));
}

// With renaming, a pass that overwrites pages an earlier event read gets a fresh texture, so only
// read-after-write and write-after-write order events.
bool depends(const Event &later, const Pages &r, const Pages &w, bool renaming) { return w.meets(later.r) || w.meets(later.w) || (!renaming && later.pass && r.meets(later.w)); }

struct Group {
    std::uint32_t color, z;
    Pages r, w;
    std::size_t first;
    int x0, y0, x1, y1;
};

std::uint32_t bytes_per_pixel(std::uint32_t psm) { return bits(psm) == 16 ? 2 : 4; }

// Load and store of a pass's attachments: the whole target (FBW x rows drawn this frame), and only
// the rectangle the pass drew (a renderer that sizes textures and render areas tightly).
void pass_bytes(std::uint32_t color, std::uint32_t z, int x0, int y0, int x1, int y1, const std::map<std::uint32_t, int> &rows, std::uint64_t &full, std::uint64_t &box) {
    const auto it = rows.find(color);
    const std::uint64_t area = static_cast<std::uint64_t>(std::max(1u, (color >> 9) & 0x3Fu)) * 64u * static_cast<std::uint64_t>(it == rows.end() ? 0 : it->second);
    const std::uint64_t drawn = static_cast<std::uint64_t>(std::max(0, x1 - x0 + 1)) * static_cast<std::uint64_t>(std::max(0, y1 - y0 + 1));
    const std::uint32_t bpp = bytes_per_pixel((color >> 15) & 0x3Fu) + (z ? bytes_per_pixel(0x30u | ((z >> 9) & 0xFu)) : 0);
    full += 2 * area * bpp;
    box += 2 * drawn * bpp;
}

std::vector<Group> merge(const std::vector<Event> &events, bool renaming, std::vector<int> &group_of) {
    std::vector<Group> groups;
    group_of.assign(events.size(), -1);
    for (std::size_t j = 0; j < events.size(); ++j) {
        const Event &ej = events[j];
        if (!ej.pass) continue;
        int found = -1;
        for (int g = static_cast<int>(groups.size()) - 1; g >= 0; --g)
            if (groups[g].color == ej.color) {
                found = g;
                break;
            }
        bool merged = false;
        if (found >= 0 && (!groups[found].z || !ej.z || groups[found].z == ej.z)) {
            Group &g = groups[found];
            Pages reach_r, reach_w, after_r, after_w;
            for (std::size_t k = g.first; k < j; ++k) {
                const Event &ek = events[k];
                if (group_of[k] == found) {
                    reach_r |= ek.r;
                    reach_w |= ek.w;
                    continue;
                }
                if (depends(ek, reach_r, reach_w, renaming)) {
                    reach_r |= ek.r;
                    reach_w |= ek.w;
                    after_r |= ek.r;
                    after_w |= ek.w;
                }
            }
            // Moving ej up into g must not reorder it against anything that has to stay after g,
            // and it must not overwrite what those read (they read g's version of the pages).
            if (!depends(ej, after_r, after_w, false) && !ej.r.meets(g.w) && !g.r.meets(ej.w)) {
                g.r |= ej.r;
                g.w |= ej.w;
                if (!g.z) g.z = ej.z;
                g.x0 = std::min(g.x0, ej.x0), g.y0 = std::min(g.y0, ej.y0), g.x1 = std::max(g.x1, ej.x1), g.y1 = std::max(g.y1, ej.y1);
                group_of[j] = found;
                merged = true;
            }
        }
        if (!merged) {
            group_of[j] = static_cast<int>(groups.size());
            groups.push_back(Group{ej.color, ej.z, ej.r, ej.w, j, ej.x0, ej.y0, ej.x1, ej.y1});
        }
    }
    return groups;
}

void finish_frame() {
    flush();
    close(kEnd);
    Frame &f = g_f;
    if (!g_started || !g_out) return;

    std::uint64_t passes = 0, full = 0, box = 0;
    std::unordered_set<std::uint32_t> targets;
    for (const Event &e : f.events)
        if (e.pass) {
            ++passes;
            targets.insert(e.color);
            pass_bytes(e.color, e.z, e.x0, e.y0, e.x1, e.y1, f.target_rows, full, box);
        }
    std::vector<int> reordered_of, renamed_of;
    const std::vector<Group> reordered = merge(f.events, false, reordered_of), renamed = merge(f.events, true, renamed_of);
    if (g_detail)
        for (std::size_t i = 0; i < f.events.size(); ++i) {
            const Event &e = f.events[i];
            if (!e.pass) continue;
            std::string sources;
            for (std::uint32_t k : e.sources) sources += (sources.empty() ? "" : " ") + ((k >> 31) ? z_name(k) : target_name(k));
            std::fprintf(g_detail, "%llu\t%zu\t%s\t%s\t%u\t%u\t%d,%d-%d,%d\t%s\t%s\t%d\t%d\n", static_cast<unsigned long long>(g_frame), i, target_name(e.color).c_str(),
                         z_name(e.z).c_str(), e.batches, e.prims, e.x0, e.y0, e.x1, e.y1, kReasonNames[e.reason], sources.empty() ? "-" : sources.c_str(), reordered_of[i],
                         renamed_of[i]);
        }
    std::uint64_t full_reordered = 0, box_reordered = 0, full_renamed = 0, box_renamed = 0;
    for (const Group &g : reordered) pass_bytes(g.color, g.z, g.x0, g.y0, g.x1, g.y1, f.target_rows, full_reordered, box_reordered);
    for (const Group &g : renamed) pass_bytes(g.color, g.z, g.x0, g.y0, g.x1, g.y1, f.target_rows, full_renamed, box_renamed);

    std::fprintf(g_out,
                 "{\"frame\":%llu,\"prims\":%llu,\"batches\":%llu,\"passes\":%llu,\"passes_reordered\":%zu,\"passes_renamed\":%zu,\"targets\":%zu,"
                 "\"tex_keys\":%zu,\"rendered_clut_tex_keys\":%zu,\"rendered_tex_keys\":%zu,\"miptbp_distinct\":%zu,"
                 "\"bytes_full\":%llu,\"bytes_box\":%llu,\"bytes_full_reordered\":%llu,\"bytes_box_reordered\":%llu,\"bytes_full_renamed\":%llu,\"bytes_box_renamed\":%llu",
                 static_cast<unsigned long long>(g_frame), static_cast<unsigned long long>(f.prims), static_cast<unsigned long long>(f.batches),
                 static_cast<unsigned long long>(passes), reordered.size(), renamed.size(), targets.size(), f.keys.size(), f.rendered_clut_keys.size(), f.rendered_keys.size(),
                 f.miptbp.size(), static_cast<unsigned long long>(full), static_cast<unsigned long long>(box), static_cast<unsigned long long>(full_reordered),
                 static_cast<unsigned long long>(box_reordered), static_cast<unsigned long long>(full_renamed), static_cast<unsigned long long>(box_renamed));
    std::sort(f.rt_distance.begin(), f.rt_distance.end());
    if (!f.rt_distance.empty())
        std::fprintf(g_out, ",\"rt_distance\":[%llu,%llu,%llu]", static_cast<unsigned long long>(f.rt_distance.front()),
                     static_cast<unsigned long long>(f.rt_distance[f.rt_distance.size() / 2]), static_cast<unsigned long long>(f.rt_distance.back()));
    std::fprintf(g_out, ",\"target_list\":{");
    bool first = true;
    for (const auto &[key, rows] : f.target_rows) {
        std::fprintf(g_out, "%s\"%s\":[%u,%d,%u]", first ? "" : ",", target_name(key).c_str(), std::max(1u, (key >> 9) & 0x3Fu) * 64u, rows, f.target_batches[key]);
        first = false;
    }
    std::fprintf(g_out, "}");
    for (const auto &[name, n] : f.c) std::fprintf(g_out, ",\"%s\":%llu", name.c_str(), static_cast<unsigned long long>(n));
    std::fprintf(g_out, "}\n");
    std::fflush(g_out);
    if (g_detail) std::fflush(g_detail);
}

}

void draw(const State &s, const Vertex *v, int n) {
    if (!g_started) return;
    const std::uint64_t prim = (s.prmodecont & 1u) ? s.prim : ((s.prim & 7u) | (s.prmode & ~7ull));
    const int c = static_cast<int>(prim >> 9) & 1;
    const Context &x = s.ctx[c];
    BatchState &b = g_batch;
    ++g_f.prims;
    if (!b.open || b.prim != (prim & 0x7FFu) || b.ctx != c || b.frame != x.frame || b.zbuf != x.zbuf || b.tex0 != x.tex0 || b.tex1 != x.tex1 || b.clamp != x.clamp ||
        b.alpha != x.alpha || b.test != x.test || b.fba != x.fba || b.texa != s.texa || b.colclamp != s.colclamp || b.pabe != s.pabe || b.dthe != s.dthe ||
        b.scissor != x.scissor || b.miptbp1 != x.miptbp1 || b.miptbp2 != x.miptbp2 || b.clut != g_clut_serial) {
        flush();
        b = BatchState{};
        b.open = true;
        b.prim = prim & 0x7FFu;
        b.ctx = c;
        b.frame = x.frame;
        b.zbuf = x.zbuf;
        b.tex0 = x.tex0;
        b.tex1 = x.tex1;
        b.clamp = x.clamp;
        b.alpha = x.alpha;
        b.test = x.test;
        b.fba = x.fba;
        b.texa = s.texa;
        b.colclamp = s.colclamp;
        b.pabe = s.pabe;
        b.dthe = s.dthe;
        b.scissor = x.scissor;
        b.miptbp1 = x.miptbp1;
        b.miptbp2 = x.miptbp2;
        b.clut = g_clut_serial;
        b.x0 = b.y0 = b.u0 = b.v0 = 1e30f;
        b.x1 = b.y1 = b.u1 = b.v1 = -1e30f;
    }
    ++b.count;
    const float ox = static_cast<float>(x.xyoffset & 0xFFFFu) / 16.0f, oy = static_cast<float>((x.xyoffset >> 32) & 0xFFFFu) / 16.0f;
    const float tw = static_cast<float>(1u << ((x.tex0 >> 26) & 15u)), th = static_cast<float>(1u << ((x.tex0 >> 30) & 15u));
    for (int i = 0; i < n; ++i) {
        const float px = static_cast<float>(v[i].x) / 16.0f - ox, py = static_cast<float>(v[i].y) / 16.0f - oy;
        b.x0 = std::min(b.x0, px), b.y0 = std::min(b.y0, py), b.x1 = std::max(b.x1, px), b.y1 = std::max(b.y1, py);
        float u = static_cast<float>(v[i].u) / 16.0f, w = static_cast<float>(v[i].v) / 16.0f;
        if (!(prim & 0x100u)) {
            const float q = v[i].q == 0.0f ? 1.0f : v[i].q;
            u = v[i].s / q * tw;
            w = v[i].t / q * th;
        }
        if (!std::isfinite(u) || !std::isfinite(w)) {
            b.uv_bad = true;
            continue;
        }
        b.u0 = std::min(b.u0, u), b.v0 = std::min(b.v0, w), b.u1 = std::max(b.u1, u), b.v1 = std::max(b.v1, w);
    }
}

void transfer(const State &s, std::uint64_t trxdir) {
    if (!g_started) return;
    flush();
    const std::uint32_t dir = static_cast<std::uint32_t>(trxdir) & 3u;
    if (dir == 3) return;
    const std::uint64_t buf = s.bitbltbuf, pos = s.trxpos, reg = s.trxreg;
    const std::uint32_t sbp = static_cast<std::uint32_t>(buf) & 0x3FFFu, sbw = static_cast<std::uint32_t>(buf >> 16) & 0x3Fu, spsm = static_cast<std::uint32_t>(buf >> 24) & 0x3Fu;
    const std::uint32_t dbp = static_cast<std::uint32_t>(buf >> 32) & 0x3FFFu, dbw = static_cast<std::uint32_t>(buf >> 48) & 0x3Fu,
                        dpsm = static_cast<std::uint32_t>(buf >> 56) & 0x3Fu;
    const int sx = static_cast<int>(pos & 0x7FFu), sy = static_cast<int>((pos >> 16) & 0x7FFu), dx = static_cast<int>((pos >> 32) & 0x7FFu),
              dy = static_cast<int>((pos >> 48) & 0x7FFu);
    const int w = static_cast<int>(reg & 0xFFFu), h = static_cast<int>((reg >> 32) & 0xFFFu);
    if (!w || !h) return;
    Event e;
    if (dir == 0) {
        const Pages dst = pages(dbp, dbw, dpsm, dx, dy, dx + w - 1, dy + h - 1);
        count("upload.count");
        count("upload.bytes", static_cast<std::uint64_t>(w) * h * bits(dpsm) / 8);
        if (gpu_pages(dst).any()) count("upload.into_rendered_pages");
        if (g_pass.open && (dst.meets(g_pass.e.w) || dst.meets(g_pass.e.r))) close(kUploadBreak);
        e.w = dst;
        mark(dst, kUpload, dpsm);
    } else if (dir == 1) {
        const Pages src = pages(sbp, sbw, spsm, sx, sy, sx + w - 1, sy + h - 1);
        count("download.count");
        count("download.bytes", static_cast<std::uint64_t>(w) * h * bits(spsm) / 8);
        if (gpu_pages(src).any()) count("download.from_rendered_pages");
        close(kDownloadBreak);
        e.r = src;
    } else {
        const Pages src = pages(sbp, sbw, spsm, sx, sy, sx + w - 1, sy + h - 1);
        const Pages dst = pages(dbp, dbw, dpsm, dx, dy, dx + w - 1, dy + h - 1);
        count("copy.count");
        count("copy.pixels", static_cast<std::uint64_t>(w) * h);
        if (gpu_pages(src).any()) count("copy.from_rendered_pages");
        if (gpu_pages(dst).any()) count("copy.into_rendered_pages");
        close(kCopyBreak);
        e.r = gpu_pages(src);
        e.w = dst;
        mark(dst, kCopy, dpsm);
    }
    g_f.events.push_back(e);
}

void clut_load(std::uint64_t tex0, std::uint64_t texclut) {
    if (!g_started) return;
    flush();
    const std::uint32_t psm = static_cast<std::uint32_t>(tex0 >> 20) & 0x3Fu, cbp = static_cast<std::uint32_t>(tex0 >> 37) & 0x3FFFu;
    const std::uint32_t cpsm = static_cast<std::uint32_t>(tex0 >> 51) & 0xFu, csm = static_cast<std::uint32_t>(tex0 >> 55) & 1u,
                        csa = static_cast<std::uint32_t>(tex0 >> 56) & 0x1Fu;
    const bool eight = psm == PSMT8 || psm == PSMT8H;
    const std::uint32_t cformat = cpsm == 0 ? PSMCT32 : cpsm;
    Pages src;
    if (csm) {
        const std::uint32_t cbw = static_cast<std::uint32_t>(texclut) & 0x3Fu, cou = (static_cast<std::uint32_t>(texclut) >> 6) & 0x3Fu,
                            cov = (static_cast<std::uint32_t>(texclut) >> 12) & 0x3FFu;
        src = pages(cbp, cbw, cformat, static_cast<int>(cou * 16), static_cast<int>(cov), static_cast<int>(cou * 16 + (eight ? 255 : 15)), static_cast<int>(cov));
    } else {
        src = pages(cbp, 1, cformat, 0, 0, eight ? 15 : 7, eight ? 15 : 1);
    }
    count("clut.loads");
    const Pages gpu = gpu_pages(src);
    g_clut_rendered = gpu.any();
    if (g_clut_rendered) count("clut.from_rendered_pages");
    if (g_pass.open && gpu.meets(g_pass.e.w)) close(kClut);
    g_clut_pages |= gpu;
    std::uint64_t id = mix(mix(cbp, cpsm | (csm << 4) | (static_cast<std::uint64_t>(csa) << 8) | (eight ? 1ull << 16 : 0)), csm ? texclut : 0);
    src.each([&](std::uint32_t p) { id = mix(id, content(p)); });
    g_clut_id = id;
    ++g_clut_serial;
}

void vblank(std::uint64_t frame) {
    open_files();
    finish_frame();
    g_f = Frame{};
    g_frame = frame;
    g_started = true;
}

void reset() {
    std::fill(std::begin(g_pages), std::end(g_pages), Page{});
    g_batch = BatchState{};
    g_pass = Open{};
    g_clut_pages = Pages{};
    g_f.events.clear();
}

}
