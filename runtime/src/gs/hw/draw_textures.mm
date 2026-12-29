// Textures: decoding from GS memory, texture keys and versions, replacements, where a draw's texels come from (plan_texture), and the
// checks a draw's texture read needs (reductions, in-place sprite reads, the pages its UVs reach). CLUTs are in draw_clut.mm, the
// texture dump in draw_texdump.mm.
// Part of hwdraw (draw.hpp); what the draw_*.mm files share is in draw_state.hpp (#261).

#include "draw_state.hpp"

namespace ps2::gs::hwdraw::detail {

std::uint64_t mix(std::uint64_t h, std::uint64_t v) {
    h ^= v + 0x9E3779B97F4A7C15ull + (h << 6) + (h >> 2);
    h ^= h >> 31;
    h *= 0xBF58476D1CE4E5B9ull;
    return h ^ (h >> 29);
}

bool indexed(std::uint32_t psm) { return psm == PSMT8 || psm == PSMT4 || psm == PSMT8H || psm == PSMT4HL || psm == PSMT4HH; }

std::uint32_t expand16(std::uint32_t c, std::uint32_t ta0, std::uint32_t ta1, bool aem) {
    const std::uint32_t r = (c & 0x1Fu) << 3, g = ((c >> 5) & 0x1Fu) << 3, b = ((c >> 10) & 0x1Fu) << 3;
    const std::uint32_t a = (c & 0x8000u) ? ta1 : (aem && !(c & 0x7FFFu)) ? 0u : ta0;
    return r | (g << 8) | (b << 16) | (a << 24);
}

// A content hash of `n` blocks (256 bytes each) of GS memory, in their order. It is only a version key (#324): four independent multiply-xor lanes (one serial chain runs at the
// multiply latency, not at memory speed), mixed at the end.
static std::uint64_t hash_blocks(const std::uint16_t *blocks, std::uint32_t n) {
    const std::uint8_t *m = memory();
    std::uint64_t l0 = 0x9E3779B97F4A7C15ull, l1 = 0xC2B2AE3D27D4EB4Full, l2 = 0x165667B19E3779F9ull, l3 = 0x85EBCA77C2B2AE63ull;
    for (std::uint32_t k = 0; k < n; ++k) {
        const std::uint8_t *at = m + static_cast<std::size_t>(blocks[k]) * 256;
        for (std::size_t i = 0; i < 256; i += 32) {
            std::uint64_t v[4];
            std::memcpy(v, at + i, 32);
            l0 = (l0 ^ v[0]) * 0x100000001B3ull;
            l1 = (l1 ^ v[1]) * 0x100000001B3ull;
            l2 = (l2 ^ v[2]) * 0x100000001B3ull;
            l3 = (l3 ^ v[3]) * 0x100000001B3ull;
            l0 ^= l0 >> 29;
            l1 ^= l1 >> 29;
            l2 ^= l2 >> 29;
            l3 ^= l3 >> 29;
        }
    }
    return mix(mix(mix(mix(0x84222325CBF29CE4ull, l0), l1), l2), l3);
}

// The part of the texture the CLAMP modes can reach: the whole 2^TW x 2^TH, or the region (which may run past it).
std::uint32_t texture_extent(std::uint32_t log2, int mode, std::uint32_t mn, std::uint32_t mx) {
    switch (mode) {
    case 2: return std::min<std::uint32_t>(mx + 1, 1024u);
    case 3: return std::min<std::uint32_t>((mn | mx) + 1, 1024u);
    default: return 1u << log2;
    }
}

// A mipmapped texture is drawn when its levels are what an MTLTexture's are: level n is the base halved n times (CLAMP regions included) and the texture has that many levels.
// The draws that are not (a region that does not halve, a small texture with a deep MXL) are left to the CPU renderer and counted.
static bool mip_chain_ok(const Cfg &c, std::uint32_t mxl) {
    const std::uint32_t w0 = texture_extent(c.tw, c.wms, c.minu, c.maxu), h0 = texture_extent(c.th, c.wmt, c.minv, c.maxv);
    for (std::uint32_t n = 1; n <= mxl; ++n) {
        const std::uint32_t wn = texture_extent(c.tw > n ? c.tw - n : 0u, c.wms, c.minu >> n, c.maxu >> n),
                            hn = texture_extent(c.th > n ? c.th - n : 0u, c.wmt, c.minv >> n, c.maxv >> n);
        if (wn != std::max(w0 >> n, 1u) || hn != std::max(h0 >> n, 1u)) return false;
    }
    std::uint32_t natural = 1;
    for (std::uint32_t m = std::max(w0, h0); m > 1; m >>= 1) ++natural;
    return mxl < natural;
}

bool mip_supported(const Cfg &c) { return mip_chain_ok(c, c.mxl); }

// #309: PS2_HW_AUTOMIP=<n> (off by default; the GS picture stays the reference). The game never made mipmaps for most of its textures (#311: 94% of the New York race's area is MXL 0,
// linear), so a minified road or wall is level 0 sampled far apart: it aliases and shimmers. A bilinear MXL 0 texture then gets a chain built from level 0 when it is made (a box
// filter, once per key), and its draws choose the level from the screen derivatives; n > 1 also takes up to n taps along the major axis (anisotropic). Game runs only (a checked run
// compares against the GS's own picture).
std::uint32_t automip_option() {
    static const std::uint32_t n = [] {
        const char *e = std::getenv("PS2_HW_AUTOMIP");
        return e && *e ? std::min<std::uint32_t>(static_cast<std::uint32_t>(std::strtoul(e, nullptr, 10)), 16u) : 0u;
    }();
    return n;
}

bool automip_hw() {
    static const bool on = [] {
        const char *e = std::getenv("PS2_HW_AUTOMIP_HW");
        return automip_option() && !(e && *e == '0');  // on with PS2_HW_AUTOMIP; PS2_HW_AUTOMIP_HW=0 keeps the manual taps
    }();
    return on;
}

std::uint32_t auto_mip_levels(const Cfg &c) {
    if (!automip_option() || g->options.check || !c.tme || c.mxl || !c.bilinear) return 0;
    const std::uint32_t w = texture_extent(c.tw, c.wms, c.minu, c.maxu), h = texture_extent(c.th, c.wmt, c.minv, c.maxv);
    std::uint32_t natural = 1;
    for (std::uint32_t m = std::max(w, h); m > 1; m >>= 1) ++natural;
    const std::uint32_t mxl = std::min(natural - 1, 7u);
    return mxl && mip_chain_ok(c, mxl) ? mxl : 0u;
}

// One level down by a box filter (a texel is the mean of the 2x2 above it; a side of 1 stays 1), channel by channel.
static std::shared_ptr<std::vector<std::uint32_t>> halve_level(const std::vector<std::uint32_t> &src, std::uint32_t sw, std::uint32_t sh) {
    const std::uint32_t dw = std::max(sw >> 1, 1u), dh = std::max(sh >> 1, 1u);
    auto out = std::make_shared<std::vector<std::uint32_t>>(static_cast<std::size_t>(dw) * dh);
    for (std::uint32_t y = 0; y < dh; ++y)
        for (std::uint32_t x = 0; x < dw; ++x) {
            const std::uint32_t x0 = std::min(2 * x, sw - 1), x1 = std::min(2 * x + 1, sw - 1), y0 = std::min(2 * y, sh - 1), y1 = std::min(2 * y + 1, sh - 1);
            const std::uint32_t p[4] = {src[y0 * sw + x0], src[y0 * sw + x1], src[y1 * sw + x0], src[y1 * sw + x1]};
            std::uint32_t o = 0;
            for (std::uint32_t sft = 0; sft < 32; sft += 8) o |= (((p[0] >> sft & 255u) + (p[1] >> sft & 255u) + (p[2] >> sft & 255u) + (p[3] >> sft & 255u) + 2u) >> 2) << sft;
            (*out)[y * dw + x] = o;
        }
    return out;
}

// Level n of a texture as the CPU renderer's fetch() reads it (CLUT, TEXA and AEM applied), decoded from GS memory; `alpha` takes the smallest and the largest texel alpha. `clut` is the
// CLUT's 512 values. With `indices` an indexed format keeps the CLUT index (CSA applied) in the red byte: the palette is read on the GPU (#82).
struct AlphaRange {
    std::uint32_t min = 255, max = 0;
};
std::shared_ptr<std::vector<std::uint32_t>> decode_level(const Cfg &c, std::uint32_t n, std::uint32_t lw, std::uint32_t lh, AlphaRange &alpha, const std::uint32_t *clut,
                                                         bool indices) {
    const bool clut16 = !(c.cpsm == PSMCT32 || c.cpsm == PSMCT24);
    const std::uint32_t tbp = c.lvtbp[n], tbw = c.lvtbw[n];
    auto pixels = std::make_shared<std::vector<std::uint32_t>>(static_cast<std::size_t>(lw) * lh);
    for (std::uint32_t y = 0; y < lh; ++y)
        for (std::uint32_t x = 0; x < lw; ++x) {
            const std::uint32_t raw = read_pixel(c.tpsm, tbp, tbw, x, y);
            std::uint32_t out;
            switch (c.tpsm) {
            case PSMCT32:
            case PSMZ32: out = raw; break;
            case PSMCT24:
            case PSMZ24: out = (raw & 0xFFFFFFu) | (((c.aem && !(raw & 0xFFFFFFu)) ? 0u : c.ta0) << 24); break;
            case PSMCT16:
            case PSMCT16S:
            case PSMZ16:
            case PSMZ16S: out = expand16(raw, c.ta0, c.ta1, c.aem); break;
            case PSMT8:
            case PSMT8H: {
                const std::uint32_t i = raw & 255u;
                out = indices ? i : clut16 ? expand16(clut[i], c.ta0, c.ta1, c.aem) : clut[i];
                break;
            }
            case PSMT4:
            case PSMT4HL:
            case PSMT4HH: {
                const std::uint32_t i = ((c.csa & 15u) * 16u + (raw & 15u)) & 511u;
                out = indices ? i : clut16 ? expand16(clut[i], c.ta0, c.ta1, c.aem) : clut[i];
                break;
            }
            default: out = raw; break;
            }
            (*pixels)[static_cast<std::size_t>(y) * lw + x] = out;
            alpha.min = std::min(alpha.min, out >> 24), alpha.max = std::max(alpha.max, out >> 24);
        }
    return pixels;
}

// The version of the texels a w x h texture level at (bp, bw, psm) has in GS memory (#80, #365): a hash of the blocks it reads, in the texture's order. A block holds its pixels the
// same way wherever it is, so two levels of one format and size with equal versions decode to the same texels, at any base and width. GS memory is read only when a page of the level
// took a write since the last look (its serial, or a write-back's stamp). By blocks, not pages: a race uploads the same textures over themselves every frame, several to a page, and
// they read a fifth of their pages' bytes (sharing hashes between textures saves nothing more). That holds for any page, also one a target owns or GS memory owes bits to (#346):
// the decode reads GS memory's bytes, and a write-back or a settled debt stamps the page.
static std::uint64_t source_version(std::uint32_t psm, std::uint32_t bp, std::uint32_t bw, std::uint32_t w, std::uint32_t h) {
    Draws &D = *g;
    if (D.sources.size() > (1u << 16) || D.source_blocks.size() > (4u << 20)) D.sources.clear(), D.source_blocks.clear();
    // The fields themselves, no hash of them: a collision would give another texture's blocks.
    const std::uint64_t key = (psm & 63u) | (static_cast<std::uint64_t>(bp & 0x3FFFu) << 6) | (static_cast<std::uint64_t>(bw & 63u) << 20) | (static_cast<std::uint64_t>(w) << 26) |
                              (static_cast<std::uint64_t>(h) << 42);
    auto [it, fresh] = D.sources.try_emplace(key);
    Draws::Source &s = it->second;
    if (fresh) {
        s.first = static_cast<std::uint32_t>(D.source_blocks.size());
        std::uint32_t bkw, bkh;
        hwpages::block_dims(psm, bkw, bkh);
        for (std::uint32_t y = 0; y < h; y += bkh)
            for (std::uint32_t x = 0; x < w; x += bkw) {
                std::uint32_t a, bytes, bits;
                pixel_bits(psm, bp, bw, x, y, a, bytes, bits);
                const std::uint32_t block = (a >> 8) & 0x3FFFu;
                D.source_blocks.push_back(static_cast<std::uint16_t>(block));
                s.pages.set(block >> 5);
            }
        s.n = static_cast<std::uint32_t>(D.source_blocks.size()) - s.first;
    }
    std::uint64_t newest = 0;
    s.pages.each([&](std::uint32_t p) { newest = std::max({newest, D.serial[p], D.written_back[p]}); });
    if (newest != s.seen) {
        s.seen = newest;
        s.version = hash_blocks(D.source_blocks.data() + s.first, s.n);
        ++D.totals.v_hashes, D.totals.v_blocks += s.n;
    }
    return s.version;
}

// The replacement for a texture made from GS memory (#240, replace.hpp), or null: an entry with the texture's PSM, TW, TH and CLUT key (16 CT32 entries of a PSMT4 texture, 256 of a
// PSMT8 one: the GT Mode map's tiles) whose region key is the XXH3-64 of the texture's indices over the region. Called once per new texture key, and the indices are read only
// when the CLUT key matches.
const hwreplace::Replacement *replacement_for(const Cfg &c, const std::uint32_t *clut) {
    Draws &D = *g;
    const bool t8 = c.tpsm == PSMT8;
    if ((c.tpsm != PSMT4 && !t8) || c.cpsm != PSMCT32 || c.mxl || !hwreplace::sized(c.tpsm, c.tw, c.th)) return nullptr;
    const std::uint32_t *entries = t8 ? clut : clut + (c.csa & 15u) * 16u, n = t8 ? 256u : 16u;
    const auto cands = hwreplace::candidates(c.tpsm, c.tw, c.th, hwreplace::xxh3_64(entries, n * 4));
    std::vector<std::uint8_t> &idx = D.repl_indices;
    std::uint32_t width = 0, rows = 0;
    for (hwreplace::Replacement *r : cands) {
        if (r->e.width != width || r->e.rows > rows) {
            // The indices over the widest region of the candidates with this width (one read for entries that share a texture size and width, #242).
            width = r->e.width;
            rows = 0;
            for (const hwreplace::Replacement *o : cands)
                if (o->e.width == width) rows = std::max(rows, o->e.rows);
            idx.resize(static_cast<std::size_t>(width) * rows);
            for (std::uint32_t y = 0; y < rows; ++y)
                for (std::uint32_t x = 0; x < width; ++x)
                    idx[static_cast<std::size_t>(y) * width + x] = static_cast<std::uint8_t>(read_pixel(c.tpsm, c.tbp, c.tbw, x, y) & (t8 ? 255u : 15u));
            ++D.totals.repl_hashed;
        }
        const std::uint64_t key = hwreplace::xxh3_64(idx.data(), static_cast<std::size_t>(width) * r->e.rows);
        if (key == r->e.region_key) {
            ++D.totals.repl_matched;
            if (!r->said_match) std::fprintf(stderr, "[hw] replacement %s: matched (TBP %X)\n", r->e.file.c_str(), c.tbp);
            r->said_match = true;
            hwreplace::request(r);
            return r;
        }
        if (!r->said_miss)
            std::fprintf(stderr, "[hw] replacement %s: the CLUT matches, the region key is %016llx (TBP %X)\n", r->e.file.c_str(), static_cast<unsigned long long>(key), c.tbp);
        r->said_miss = true;
    }
    return nullptr;
}

// The texture cache's bounds (#366). A course's textures come back every lap, so they stay until the cache is over kTexBudget; past it, the ones no draw used for kTexAge vblanks go,
// the oldest first and at most kTexPerFrame a vblank. A key is the texture's content (#365), so one that comes back costs a decode and an upload and is the same texture. kTexLimit
// is the last resort, for a scene whose textures of the last seconds alone pass it: the whole cache goes at once and what is on screen is decoded again.
constexpr std::size_t kTexBudget = 128u << 20, kTexLimit = 512u << 20;
constexpr std::uint64_t kTexAge = 600;
constexpr int kTexPerFrame = 16;

static void unlink(Draws::TexEntry &e) {
    Draws &D = *g;
    (e.older ? e.older->newer : D.tex_oldest) = e.newer;
    (e.newer ? e.newer->older : D.tex_newest) = e.older;
    e.older = e.newer = nullptr;
}

static void link_newest(Draws::TexEntry &e) {
    Draws &D = *g;
    e.older = D.tex_newest, e.newer = nullptr;
    (e.older ? e.older->newer : D.tex_oldest) = &e;
    D.tex_newest = &e;
    e.used = D.frame_no;
}

// At vblank, with the batch flushed and the frame committed: a TexPlan points into the map only within its draw, and the command buffers in flight hold their textures.
void evict_textures() {
    Draws &D = *g;
    for (int n = 0; n < kTexPerFrame && D.texture_bytes > kTexBudget; ++n) {
        Draws::TexEntry *e = D.tex_oldest;
        if (!e || D.frame_no - e->used < kTexAge) break;
        unlink(*e);
        D.texture_bytes -= e->bytes;
        ++D.totals.tex_evicted;
        D.textures.erase(D.textures.find(e->key));
    }
    g_tex_count.store(static_cast<std::uint32_t>(D.textures.size()), std::memory_order_relaxed);
    g_tex_bytes.store(D.texture_bytes, std::memory_order_relaxed);
}

// The texture as the CPU renderer's fetch() reads it (CLUT, TEXA and AEM applied), decoded from GS memory and cached by its format, size, TEXA, the CLUT and its texels in GS memory.
// With mipmaps (c.mxl > 0) every level is decoded from its own place (MIPTBP1/2) into the texture's levels. Returns null when the texture could not be made.
// `clut`: the 512 CLUT values to apply. `indices`: the CLUT indices instead, for a palette read on the GPU (#82; the key then has no CLUT). `upload` false keeps only the pixels
// (the exact model's copy of a texture the GPU reads from the targets, decoded from the reference's GS memory and CLUT in checked runs only): no Metal texture.
Draws::TexEntry *texture_for(const Cfg &c, bool keep_pixels, const std::uint32_t *clut, bool indices, bool upload) {
    Draws &D = *g;
    // The key's time (#74) is for replays: a game run (no CPU rasteriser) takes the clock only with PS2_HW_WAITS (two clock reads per textured draw were 0.8% of its thread, #100).
    const bool timed = !D.options.cpu_off || g_trace_waits;
    const auto tk0 = timed ? std::chrono::steady_clock::now() : std::chrono::steady_clock::time_point{};
    const std::uint32_t src_levels = c.mxl + 1;
    const std::uint32_t gen = !indices && upload ? auto_mip_levels(c) : 0u;  // #309: levels built from level 0 (c.mxl is 0 then)
    const std::uint32_t levels = src_levels + gen;
    const std::uint32_t w = texture_extent(c.tw, c.wms, c.minu, c.maxu), h = texture_extent(c.th, c.wmt, c.minv, c.maxv);
    const bool idx = indexed(c.tpsm);
    // What the decode depends on besides the texels and the palette, field by field (#365). The base and width are not part of it: equal texels anywhere are one texture.
    const std::uint32_t pal = !idx ? 0u : (indices ? c.csa : c.cpsm) & 15u;
    std::uint64_t key = (c.tpsm & 63u) | (static_cast<std::uint64_t>(w) << 6) | (static_cast<std::uint64_t>(h) << 22) | (static_cast<std::uint64_t>(c.ta0 & 255u) << 38) |
                        (static_cast<std::uint64_t>(c.ta1 & 255u) << 46) | (static_cast<std::uint64_t>(c.aem ? 1u : 0u) << 54) | (static_cast<std::uint64_t>(indices) << 55) |
                        (static_cast<std::uint64_t>(!upload) << 56) | (static_cast<std::uint64_t>(pal) << 57);
    // A replacement (#240) goes by TW and TH and may cover more than a CLAMP region reaches, so such a texture stays apart by its place.
    if (D.replace && (w != 1u << c.tw || h != 1u << c.th))
        key = mix(key, c.tbp | (static_cast<std::uint64_t>(c.tbw) << 14) | (static_cast<std::uint64_t>(c.tw) << 20) | (static_cast<std::uint64_t>(c.th) << 24));
    if (idx && !indices) {
        // The CLUT entries the texture reads, hashed again only when they differ from the last ones hashed for this CSA (a compare of 64 or 1024 bytes per draw).
        const bool eight = c.tpsm == PSMT8 || c.tpsm == PSMT8H;
        const std::uint32_t lo = eight ? 0u : (c.csa & 15u) * 16u, n = eight ? 256u : 16u;
        Draws::ClutSlot &cs = D.clut_slots[eight ? 16u : c.csa & 15u];
        if (!cs.ok || std::memcmp(cs.e, clut + lo, n * 4) != 0) {
            std::memcpy(cs.e, clut + lo, n * 4);
            cs.hash = 0;
            for (std::uint32_t i = 0; i < n; ++i) cs.hash = mix(cs.hash, cs.e[i]);
            cs.ok = true;
        }
        key = mix(key, cs.hash);
    }
    const auto level_w = [&](std::uint32_t n) { return std::max(w >> n, 1u); };
    const auto level_h = [&](std::uint32_t n) { return std::max(h >> n, 1u); };
    // The texels of each level by their version: no hashing on a draw, only when GS memory took a write there since the last look (#80).
    if (gen) key = mix(key, 0xA070C0ull + gen);
    for (std::uint32_t n = 0; n < src_levels; ++n) key = mix(key, source_version(c.tpsm, c.lvtbp[n], c.lvtbw[n], level_w(n), level_h(n)));
    auto it = D.textures.find(key);
    std::chrono::steady_clock::time_point tk1{};
    if (timed) {
        tk1 = std::chrono::steady_clock::now();
        D.totals.tex_key_ns += std::chrono::duration_cast<std::chrono::nanoseconds>(tk1 - tk0).count();
    }
    const bool check = D.options.check_targets;
    if (it != D.textures.end() && (!(keep_pixels || check) || it->second.pixels)) {
        ++D.totals.tex_hits;
        if (Draws::TexEntry &e = it->second; e.used != D.frame_no && e.tex) unlink(e), link_newest(e);  // once a frame
        if (check && it->second.pixels) {
            // The cached decode against a fresh one from GS memory (the reference's): a difference is a write the page table missed.
            AlphaRange unused;
            ++D.totals.k_hits;
            if (*decode_level(c, 0, level_w(0), level_h(0), unused, clut, indices) != *it->second.pixels) {
                ++D.totals.k_stale;
                if (D.table_samples.size() < 40)
                    D.table_samples.push_back("stale texture hit: TBP " + std::to_string(c.tbp) + " PSM " + std::to_string(c.tpsm) + " " + std::to_string(w) + "x" +
                                              std::to_string(h));
            }
        }
        return &it->second;
    }
    ++D.totals.tex_misses;
    const auto t0 = timed ? tk1 : std::chrono::steady_clock::now();
    AlphaRange alpha;
    std::vector<std::shared_ptr<std::vector<std::uint32_t>>> level_pixels;
    for (std::uint32_t n = 0; n < src_levels; ++n) level_pixels.push_back(decode_level(c, n, level_w(n), level_h(n), alpha, clut, indices));
    for (std::uint32_t n = src_levels; n < levels; ++n) level_pixels.push_back(halve_level(*level_pixels[n - 1], level_w(n - 1), level_h(n - 1)));
    if (indices) alpha = {0, 255};  // the palette's alphas are not known here
    const auto t1 = std::chrono::steady_clock::now();
    D.totals.tex_loop_ns += std::chrono::duration_cast<std::chrono::nanoseconds>(t1 - t0).count();
    for (const auto &lp : level_pixels) D.totals.tex_loop_px += lp->size();
    if (!upload) {
        Draws::TexEntry &e = D.textures[key];
        e.w = w, e.h = h, e.min_alpha = alpha.min, e.max_alpha = alpha.max, e.pixels = level_pixels[0];
        return &e;
    }
    // Private, shader-read only, filled by blits: the GPU keeps it compressed (#63).
    id<MTLTexture> t = nil;
    @autoreleasepool {
        MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Uint width:w height:h mipmapped:false];
        td.mipmapLevelCount = levels;
        td.usage = MTLTextureUsageShaderRead | (gen && automip_hw() ? MTLTextureUsagePixelFormatView : 0);
        td.storageMode = MTLStorageModePrivate;
        t = [D.device newTextureWithDescriptor:td];
    }
    for (std::uint32_t n = 0; n < levels; ++n) {
        const std::uint32_t lw = level_w(n), lh = level_h(n);
        const Staged up = stage_alloc(level_pixels[n]->size() * 4, false);  // its own command buffer: the batch can stay open
        std::memcpy(up.ptr, level_pixels[n]->data(), level_pixels[n]->size() * 4);
        id<MTLBlitCommandEncoder> blit = upload_enc();
        [blit copyFromBuffer:up.buf sourceOffset:up.off sourceBytesPerRow:lw * 4 sourceBytesPerImage:static_cast<NSUInteger>(lw) * lh * 4 sourceSize:MTLSizeMake(lw, lh, 1)
                      toTexture:t
               destinationSlice:0
               destinationLevel:n
              destinationOrigin:MTLOriginMake(0, 0, 0)];
    }
    if (!t) {
        std::fprintf(stderr, "[hw] texture upload: no texture\n");
        D.failed = true;
        return nullptr;
    }
    if (D.texture_bytes > kTexLimit) {
        D.textures.clear();
        D.tex_oldest = D.tex_newest = nullptr;
        D.texture_bytes = 0;
        ++D.totals.tex_clears;
    }
    Draws::TexEntry &e = D.textures[key];
    if (e.tex) unlink(e), D.texture_bytes -= e.bytes;  // a checked run decodes an entry without pixels again
    e.key = key;
    e.bytes = t.allocatedSize;
    D.texture_bytes += e.bytes;
    D.totals.tex_bytes_max = std::max<std::uint64_t>(D.totals.tex_bytes_max, D.texture_bytes);
    link_newest(e);
    e.tex = t;
    e.w = w;
    e.h = h;
    e.min_alpha = alpha.min;
    e.max_alpha = alpha.max;
    e.gen = gen;
    if (gen && automip_hw()) e.hview = [t newTextureViewWithPixelFormat:MTLPixelFormatRGBA8Unorm];
    if (keep_pixels || check) e.pixels = level_pixels[0];
    else if (D.replace && !indices) e.repl = replacement_for(c, clut);
    D.totals.tex_up_ns += std::chrono::duration_cast<std::chrono::nanoseconds>(std::chrono::steady_clock::now() - t1).count();
    D.totals.tex_decode_us += static_cast<std::uint64_t>(std::chrono::duration<double, std::micro>(std::chrono::steady_clock::now() - t0).count());
    return &e;
}

// Checked runs check each draw against the CPU renderer from the same input (the staged rectangle). Pages a draw or a CLUT load reads from the targets are loaded again from GS
// memory first for the same reason: the scene's small differences would otherwise spread through a palette (#75), and the comparison would no longer be the draw's own.
bool checked_run() { return g->options.check && g->options.scale_x == 1.0 && g->options.scale_y == 1.0; }

// The GS byte address of pixel (x, y) of a 32- or 16-bit buffer, as read_pixel addresses it.
std::uint32_t pixel_address(std::uint32_t psm, std::uint32_t bp, std::uint32_t bw, std::uint32_t x, std::uint32_t y) {
    const std::uint32_t *T = g->host_tables.data();
    const auto page = [&](std::uint32_t pw, std::uint32_t ph) { return bp * 256 + ((x / pw) + (y / ph) * std::max<std::uint32_t>(1, bw * 64 / pw)) * 8192; };
    std::uint32_t a;
    switch (psm) {
    case PSMCT16: a = page(64, 64) + T[4096 + (y & 63) * 64 + (x & 63)]; break;
    case PSMCT16S: a = page(64, 64) + T[8192 + (y & 63) * 64 + (x & 63)]; break;
    case PSMZ16: a = page(64, 64) + T[12288 + (y & 63) * 64 + (x & 63)]; break;
    case PSMZ16S: a = page(64, 64) + T[16384 + (y & 63) * 64 + (x & 63)]; break;
    case PSMZ32:
    case PSMZ24: a = page(64, 32) + T[2048 + (y & 31) * 64 + (x & 63)]; break;
    default: a = page(64, 32) + T[(y & 31) * 64 + (x & 63)]; break;
    }
    return a & (kMemorySize - 1);
}

// Pages of `t` loaded again from GS memory in a checked run (see checked_run).
void seed(Target &t, const PageSet &pages, bool clut) {
    if (!pages.any()) return;
    load_pages(t, pages, false);
    (clut ? g->totals.x_clut_seeded : g->totals.x_seeded) += pages.count();
}

// PS2_HW_COLOR32=1 (#145, off by default): the CT16 display buffers keep 8 bits per colour channel. GT4's races reach the PCRTC through the CT16 buffers 0x0 / 0x1180
// (the CT32 scene at 0x1A40 copied into them, the HUD drawn over it, all dithered), and at 2.5x-5x their 5-bit channels show as banding and the dither's grain in skies and
// paint gradients; the menus, the title and the car select show a CT24 buffer and do not change. The targets are RGBA8 textures already, so a draw into a CT16 buffer the
// PCRTC has read out skips the dither (#130) and the truncation, and the read-out shows the 8 bits. The HUD stays where and as it is drawn, and GS memory's layout does not
// change. The alpha stays one bit, a frame mask keeps whole 5-bit fields, and what leaves the target in GS formats (write-back, reads through GS addresses) is packed to
// 16 bits as before. Other CT16 targets (the race's 0x34C0 / 0x39E0) are untouched.
bool color32() {
    static const bool on = [] {
        const char *e = std::getenv("PS2_HW_COLOR32");
        return e && *e && std::strcmp(e, "0") != 0;
    }();
    return on;
}

// The frame buffers the PCRTC read out lately (#145): a game double-buffers, so the buffer drawn into is the one shown the frame before. Bases in blocks, ~0 for none.
std::uint32_t g_shown[4] = {~0u, ~0u, ~0u, ~0u};

void note_shown(const DisplayRegs &r) {
    for (int i = 0; i < 2; ++i) {
        if (!((r.pmode >> i) & 1u)) continue;
        const std::uint32_t bp = (static_cast<std::uint32_t>(r.dispfb[i]) & 0x1FFu) * 32u;
        if (std::find(std::begin(g_shown), std::end(g_shown), bp) != std::end(g_shown)) continue;
        std::move(g_shown + 1, std::end(g_shown), g_shown);
        g_shown[3] = bp;
    }
}

bool shown(std::uint32_t fbp) { return std::find(std::begin(g_shown), std::end(g_shown), fbp) != std::end(g_shown); }

// A reduction (#156): a bilinear FST sprite that reads the target it draws into in place above 1x (`self_read`) and takes more than one texel per GS pixel on both axes.
// GT4 measures how visible each light is that way: a 10 x 10 square of the scene's alpha copied into a 64 x 64 target, then halved into itself 10 -> 5 -> 4 -> 2 -> 1,
// and the one texel left read into the flare table the EE downloads. At the target's own pixels a 2:1 bilinear read averages two target pixels, not two GS texels:
// with the sample grid's snap (#60) it lands on one pixel at 2x and between the wrong pair at 2.5x, the error grows over the four halvings, and partly occluded lamps
// flared brighter or dimmer than at 1x (alpha mean |d| 41 at 2x, 17 at 2.5x). Such a draw takes the GS texels at their centres (the pixel `src_at` reads, where
// write-backs are taken) and its UV at the GS pixel's centre, so every target pixel of a GS pixel holds the 1x value and a later read at any target pixel of it
// (the table's bilinear read of texel 0, CLAMP) gets that value. The output of a reduction has no detail a GS pixel cannot hold. Not taken: the grid and replay labels'
// self-reads halve one axis only (picture), and the car select's 2:1 copy of the scene reads another target (picture, read once, no chain). STQ sprites are not taken
// (none reduces in the captures).
bool reduction(const Cfg &c, const Vertex *v, bool self_read) {
    if (!self_read || c.prim != 6 || !c.tme || !c.bilinear || !c.fst) return false;
    const auto span = [](std::uint32_t a, std::uint32_t b) { return a > b ? a - b : b - a; };
    const std::uint32_t dx = span(v[0].x, v[1].x), dy = span(v[0].y, v[1].y), du = span(v[0].u, v[1].u), dv = span(v[0].v, v[1].v);   // 12.4 and 14.4 / 16: both 1/16
    return dx && dy && du > dx && dv > dy;
}

// A sprite that point-samples (no bilinear, or a texture in a direct format) reads its texel at the GS pixel's centre along an axis where the texture steps by at least a texel
// per GS pixel; magnified, or filtered from a palette, it reads at the sample (#60).
bool sprite_point(const Cfg &c) {
    const bool direct = c.tpsm == 0x00 || c.tpsm == 0x01 || c.tpsm == 0x02 || c.tpsm == 0x0A || c.tpsm >= 0x30;
    return c.prim == 6 && c.tme && (!c.bilinear || direct);
}

// Whether a sprite's in-place read (kTsrc 3) of the target it draws into lands, for every target pixel it covers, on that pixel itself (#129), along one axis: `a0`, `a1`
// are the vertices' coordinates (GS 12.4, the offset taken off), `t0`, `t1` their FST texel coordinates (12.4), `s` the scale. The shader's arithmetic, at the fragment of
// target pixel X in GS pixel p = floor((X + 0.5) / s): u = (X + 0.5 + snap(p)) / s + d, with d the texture's offset from the pixel's own coordinate (a 1:1 sprite drawn
// as GS draws it, u = x + 0.5 at the pixel centre, has d = 0), and the texel is target pixel floor(u * s + s / 256) = floor(X + 0.5 + snap + d * s + s / 256). It is X
// when 0 <= 0.5 + snap + d * s + s / 256 < 1, which depends on the scale: the 12.4 offsets are coarse, and above 1x half a GS texel off is a neighbouring target pixel,
// so the test runs on the scaled grid, GS pixel by GS pixel. The texel the GS reads, p, must also be one the wrap mode leaves where it is. Only the GS pixels inside the
// scissor, `sc0` to `sc1`, count: the menus' fade draws a 448-row sprite into a 224-row field.
// A bilinear read (#405) is the pixel itself when d is 0: the GS samples every texel at its centre, where the neighbours weigh nothing, so what it reads is what is there. The
// sample at the scale is off that centre by snap(p), which at a scale that is not whole changes from one GS pixel to the next: GT4's fade between menus blends each field with
// itself that way in every frame (nothing at 1x), and at 3.25x the picture came apart in 16 frames.
bool own_axis(std::int32_t a0, std::int32_t a1, std::uint32_t t0, std::uint32_t t1, double s, int wrap, std::uint32_t size, std::uint32_t mn, std::uint32_t mx, std::uint32_t limit,
              int sc0, int sc1, bool bilinear) {
    if (static_cast<std::int64_t>(t0) - a0 != static_cast<std::int64_t>(t1) - a1 || a0 == a1 || wrap == 3) return false;
    const double d = (static_cast<double>(static_cast<std::int64_t>(t0) - a0) - 8.0) / 16.0;
    // Target pixels whose centre lies in the sprite, ties on both edges included: a superset of what the rasteriser covers. The vertex shader puts the edges where it does:
    // at ceil(GS coordinate) in gpix above 1x (whole GS pixels, #161), at the GS coordinate + 0.5 at 1x.
    const double lo = s > 1.0 ? std::ceil(std::min(a0, a1) / 16.0) : std::min(a0, a1) / 16.0 + 0.5;
    const double hi = s > 1.0 ? std::ceil(std::max(a0, a1) / 16.0) : std::max(a0, a1) / 16.0 + 0.5;
    const long X0 = static_cast<long>(std::ceil(lo * s - 0.5)), X1 = static_cast<long>(std::floor(hi * s - 0.5));
    if (X1 < X0) return false;
    const long p0 = std::max(static_cast<long>(std::floor((X0 + 0.5) / s)), static_cast<long>(sc0)),
               p1 = std::min(static_cast<long>(std::floor((X1 + 0.5) / s)), static_cast<long>(sc1));
    if (p1 < p0) return false;
    const long tlo = wrap == 2 ? static_cast<long>(mn) : 0, thi = wrap == 2 ? static_cast<long>(mx) : static_cast<long>(size) - 1;
    if (p0 < std::max(tlo, 0l) || p1 > std::min(thi, static_cast<long>(limit) - 1)) return false;
    if (bilinear) return d == 0.0;
    const float sf = static_cast<float>(s);
    for (long p = p0; p <= p1; ++p) {
        const float f = (static_cast<float>(p) + 0.5f) * sf;
        const float sn = f - std::floor(f) - 0.5f;
        const double at = 0.5 + sn + d * s + s / 256.0;
        if (at < 1.0 / 1024 || at > 1.0 - 1.0 / 64) return false;   // margins for the shader's float arithmetic
    }
    return true;
}

// A scratch texture for copies, by pixel format.
NS_RETURNS_RETAINED id<MTLTexture> copy_texture(id<MTLTexture> like, std::uint32_t w, std::uint32_t h) {
    Draws &D = *g;
    const int k = like.pixelFormat == MTLPixelFormatR32Uint ? 1 : like.pixelFormat == MTLPixelFormatDepth32Float ? 2 : 0;
    __strong id<MTLTexture> &t = D.copies[k];
    if (!t || t.width < w || t.height < h) {
        MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:like.pixelFormat width:std::max<NSUInteger>(w, t ? t.width : 0)
                                                                                     height:std::max<NSUInteger>(h, t ? t.height : 0)
                                                                                  mipmapped:false];
        td.usage = MTLTextureUsageShaderRead;
        td.storageMode = MTLStorageModePrivate;
        t = [D.device newTextureWithDescriptor:td];
    }
    return t;
}

// PS2_HW_STALE=1 (#97): why a textured draw went to the CPU renderer.
void note_left(const char *why, const Cfg &c, const PageSet &tp) {
    static const bool on = std::getenv("PS2_HW_STALE") != nullptr;
    if (!on) return;
    static int n = 0;
    if (n++ >= 40) return;
    std::fprintf(stderr, "[hw] draw %llu left to the CPU renderer: %s (texture bp %X bw %u psm %02X %ux%u, %u pages)\n", static_cast<unsigned long long>(g->totals.draws - 1), why,
                 c.tbp, c.tbw, c.tpsm, 1u << c.tw, 1u << c.th, tp.count());
}

// The pages of a draw's texture its vertices' UVs reach (#98): the texels a point sample (floor(u)) or a bilinear one (floor(u - 0.5) and the next) can read from the UV range,
// through the wrap mode (repeat wraps the range around, in at most two parts per axis); false when that is the whole extent anyway (region repeat, a Q that is not positive,
// a range as wide as the texture). FST: u / 16. STQ: s / q * 2^TW, with one more texel each side for float rounding. uv_texels gives the texel ranges per axis
// (xs[i] = {lo, hi}, nx of them), uv_box_pages the pages they cover.
bool uv_texels(const Cfg &c, const Vertex *v, int nverts, std::uint32_t tw, std::uint32_t th, long xs[2][2], int &nx, long ys[2][2], int &ny, bool filtered = true) {
    if (nverts <= 0) return false;
    double u0 = 1e30, u1 = -1e30, v0 = 1e30, v1 = -1e30;
    double slack = 0.0;
    if (c.fst) {
        for (int k = 0; k < nverts; ++k) u0 = std::min(u0, v[k].u / 16.0), u1 = std::max(u1, v[k].u / 16.0), v0 = std::min(v0, v[k].v / 16.0), v1 = std::max(v1, v[k].v / 16.0);
    } else {
        // Q is positive, so the S / Q of a pixel inside the primitive is between those of its vertices (an average of them, each weighted by its Q). A sprite takes its Q from one.
        const double W = static_cast<double>(1u << c.tw), H = static_cast<double>(1u << c.th);
        for (int k = 0; k < nverts; ++k)
            if (!std::isfinite(v[k].s) || !std::isfinite(v[k].t) || !std::isfinite(v[k].q) || !(v[k].q > 0.0f)) return false;
        for (int k = 0; k < nverts; ++k)
            for (int m = 0; m < nverts; ++m) {
                if (m != k && c.prim != 6) continue;
                const double u = static_cast<double>(v[k].s) / v[m].q * W, w = static_cast<double>(v[k].t) / v[m].q * H;
                u0 = std::min(u0, u), u1 = std::max(u1, u), v0 = std::min(v0, w), v1 = std::max(v1, w);
            }
        slack = filtered ? 1.0 : 0.0;
    }
    struct Range {
        long lo, hi;
    };
    // The texel ranges of one axis, inside [0, size).
    const auto ranges = [&](double a, double b, int mode, std::uint32_t size, std::uint32_t mn, std::uint32_t mx, Range out_r[2], int &n) {
        if (!(a > -1e9 && b < 1e9)) return false;
        const bool bilinear = c.bilinear && filtered;
        if (!filtered) a = std::min(a + 1.0 / 16, (a + b) / 2), b = std::max(b - 1.0 / 16, a);
        long l = bilinear ? static_cast<long>(std::floor(a - 0.5)) : static_cast<long>(std::floor(a));
        // A sprite's far edge is exclusive (its pixels' UVs stay below it); other primitives can reach a vertex's UV at a pixel centre.
        const bool open = c.prim == 6 && b > a;
        long h = bilinear ? static_cast<long>(std::floor(b - 0.5)) + 1 : open ? static_cast<long>(std::ceil(b)) - 1 : static_cast<long>(std::floor(b));
        l -= static_cast<long>(slack), h += static_cast<long>(slack);
        const long sz = static_cast<long>(size);
        n = 1;
        switch (mode) {
        case 0:
            if (h - l + 1 >= sz) return false;
            {
                const long lw = ((l % sz) + sz) % sz, hw = lw + (h - l);
                if (hw < sz) out_r[0] = {lw, hw};
                else out_r[0] = {lw, sz - 1}, out_r[1] = {0, hw - sz}, n = 2;
            }
            return true;
        case 1: l = std::max(l, 0l), h = std::min(h, sz - 1); break;
        case 2: l = std::max(l, static_cast<long>(mn)), h = std::min(h, static_cast<long>(mx)); break;
        default: return false;
        }
        if (h < l) l = h = std::clamp(l, 0l, sz - 1);  // (a range clamped away: the edge texel)
        out_r[0] = {std::clamp(l, 0l, sz - 1), std::clamp(h, 0l, sz - 1)};
        return true;
    };
    Range xr[2], yr[2];
    if (!ranges(u0, u1, c.wms, tw, c.minu, c.maxu, xr, nx) || !ranges(v0, v1, c.wmt, th, c.minv, c.maxv, yr, ny)) return false;
    for (int i = 0; i < nx; ++i) xs[i][0] = xr[i].lo, xs[i][1] = xr[i].hi;
    for (int i = 0; i < ny; ++i) ys[i][0] = yr[i].lo, ys[i][1] = yr[i].hi;
    return true;
}

// The texels a draw's UVs go to, as up to four rectangles: not those only the filter takes from beside them, nor the slack for rounding (#409). GT4 leaves other data past the edge
// of its textures (the flare table, the display buffer of the frame before), which the console blends into the edge as it is: not worth a wait for the GPU. False: every texel.
struct UvRects {
    PixRect r[4];
    int n = 0;
};

static bool uv_reached(const Cfg &c, const Vertex *v, int nverts, std::uint32_t tw, std::uint32_t th, UvRects &out) {
    long xs[2][2], ys[2][2];
    int nx = 0, ny = 0;
    if (!uv_texels(c, v, nverts, tw, th, xs, nx, ys, ny, false)) return false;
    // A repeated texture's other edge, when the range that crosses it has a texel or two there.
    const auto edge = [](const long k[2][2], int n, int i) { return n == 2 && k[i][1] - k[i][0] < 3; };
    for (int i = 0; i < nx; ++i)
        for (int j = 0; j < ny; ++j)
            if (!edge(xs, nx, i) && !edge(ys, ny, j))
                out.r[out.n++] = {static_cast<std::uint32_t>(xs[i][0]), static_cast<std::uint32_t>(ys[j][0]), static_cast<std::uint32_t>(xs[i][1]),
                                  static_cast<std::uint32_t>(ys[j][1])};
    return true;
}

bool uv_box_pages(const Cfg &c, const Vertex *v, int nverts, std::uint32_t tw, std::uint32_t th, PageSet &out) {
    long xr[2][2], yr[2][2];
    int nx = 0, ny = 0;
    if (!uv_texels(c, v, nverts, tw, th, xr, nx, yr, ny)) return false;
    out = PageSet{};
    for (int i = 0; i < nx; ++i)
        for (int j = 0; j < ny; ++j)
            out |= hwpages::pages_of(c.tpsm, c.tbp, c.tbw, static_cast<std::uint32_t>(xr[i][0]), static_cast<std::uint32_t>(yr[j][0]), static_cast<std::uint32_t>(xr[i][1]),
                                     static_cast<std::uint32_t>(yr[j][1]));
    return true;
}

// (#318) A palette that is a pointer into a tall view is read from GS memory instead, except for the colour-tile loop's own draws (#90), which take their palette from the
// scratch the view holds, and for draws into a view.
static bool tall_clut_wanted(const Target &color) {
    const Draws::Tone &K = g->tone;
    return !color.tall && !(K.on && K.phase != Draws::Tone::Phase::Idle);
}

// The source of each page of a textured draw's texture, and how the shader reads it. False leaves the draw to the CPU renderer (counted).
bool plan_texture(const Cfg &c, Target &color, Target *zt, bool checked, TexPlan &pl, const Vertex *v, int nverts) {
    Draws &D = *g;
    Totals &T = D.totals;
    ViewUniforms &w = pl.view;
    w.tbp = c.tbp, w.tbw = c.tbw, w.tpsm = c.tpsm, w.cpsm = c.cpsm, w.csa = c.csa, w.ta0 = c.ta0, w.ta1 = c.ta1, w.aem = c.aem ? 1u : 0u;
    for (SrcUniforms &s : w.src) s = {0, 0, 0, 1, 1, 1.0f, 1.0f, 0, 0};
    const std::uint32_t tw = texture_extent(c.tw, c.wms, c.minu, c.maxu), th = texture_extent(c.th, c.wmt, c.minv, c.maxv);
    // To the block (#121): a texture at a base inside a page does not take the next page's owner unless it reads it. A mipmapped one also reads its levels.
    PageSet tp = hwpages::pages_exact(c.tpsm, c.tbp, c.tbw, 0, 0, tw - 1, th - 1);
    for (std::uint32_t n = 1; n <= c.mxl; ++n) tp |= hwpages::pages_exact(c.tpsm, c.lvtbp[n], c.lvtbw[n], 0, 0, std::max(tw >> n, 1u) - 1, std::max(th >> n, 1u) - 1);
    std::vector<Target *> &owners = D.owners_scratch;
    owners.clear();
    bool z24 = false;
    tp.each([&](std::uint32_t p) {
        Target *o = D.owner[p];
        if (keeps_no_high_byte(o)) {
            z24 = true;  // GS memory has these pages (the target does not keep the byte above its 24 bits): they are loaded from it like pages nobody owns
            return;
        }
        if (o && std::find(owners.begin(), owners.end(), o) == owners.end()) owners.push_back(o);
    });
    if (z24) {
        ++T.x_z24_tex;
        // With nothing else owning a page of it the texture is decoded whole from GS memory, so every page it has there must be current. Otherwise its Z24 pages are loaded into a
        // source target below, which converts them on the GPU (#101): no write-back.
        if (owners.empty()) z24_to_memory(tp, true);
    }
    if (owners.empty()) check_stale(tp, "texture decode");
    const bool idx = indexed(c.tpsm);
    if (idx && checked) {
        // The hardware path's CLUT values against the CPU renderer's (they are loaded side by side): a difference is a load the mirror missed.
        const bool eight = c.tpsm == PSMT8 || c.tpsm == PSMT8H;
        const std::uint32_t lo = eight ? 0u : (c.csa & 15u) * 16u, n = eight ? 256u : 16u;
        for (std::uint32_t i = lo; i < lo + n; ++i) T.x_clut_bad += D.clut[i & 511u].src < 0 && D.clut_values[i & 511u] != g_state.clut[i & 511u];
    }
    // GS memory has every page the texture reads: decoded on the CPU; with a CLUT from drawn pages, the indices only and the palette on the GPU.
    const auto from_memory = [&] {
        // (#346) Decoded from GS memory: the bits it owes there that the draw's UVs reach come first (GT4's prize-car background, uploaded over part of the scene's pages, is
        // a 1024 x 512 texture whose rows below the upload no draw reads). A mipmapped texture, or UVs over the whole extent, read every texel of each level: the debts are
        // settled by those (#358: a race's 128 x 32 PSMT4 texture, uploaded whole, shares its page with bits still owed that it does not read).
        if (D.owed_all.intersects(tp)) {
            UvRects uv;
            if (c.mxl || !uv_reached(c, v, nverts, tw, th, uv)) {
                for (std::uint32_t n = 0; n <= c.mxl; ++n) settle_owed_rect(c.tpsm, c.lvtbp[n], c.lvtbw[n], 0, 0, std::max(tw >> n, 1u) - 1, std::max(th >> n, 1u) - 1);
            } else {
                pl.by_uv = true;  // the next primitives' UVs are checked too: no run
                for (int i = 0; i < uv.n; ++i) settle_owed_rect(c.tpsm, c.tbp, c.tbw, uv.r[i].x0, uv.r[i].y0, uv.r[i].x1, uv.r[i].y1);
            }
        }
        if (idx && tall_clut_wanted(color)) clut_from_tall_views(c);
        pl.clut_drawn = idx && plan_clut(c, pl, color, zt);
        pl.tsrc = pl.clut_drawn ? 1u : 0u;
        pl.tex = texture_for(c, checked, D.clut_values, pl.clut_drawn);
        T.x_indexed += pl.clut_drawn;
        if (pl.tex && pl.tex->repl && !checked && pl.tex->repl->ready.load(std::memory_order_acquire)) {
            // #240: the replacement over its region, the decoded texture elsewhere (kTsrc 5).
            const hwreplace::Entry &e = pl.tex->repl->e;
            pl.tsrc = kTsrcReplace;
            pl.srcs[0] = pl.tex->repl->tex;
            w.src[0] = {0, 0, 3, e.width, e.rows, static_cast<float>(e.scale), static_cast<float>(e.scale), 0, 0};
            ++T.repl_draws;
        }
        w.tsrc = pl.tsrc;
        pl.has_clut = pl.tsrc == 1u;  // tsrc 0 and 5 read the texture decoded through the palette: no CLUT bytes bound or compared per primitive (#283)
        return pl.tex != nullptr;
    };
    if (owners.empty()) return from_memory();
    // (#318) A target taller than GS memory (GT4's 640x2048 views) keeps host uploads, and its pages alias each other in GS memory (logical pages L and L + 512 are one page
    // there): a texture read through it came out a few levels off, and wrong where a page had not been loaded into its bottom rows. Such a texture is decoded from GS memory.
    // The view's blocks that are newer than GS memory (Draws::stale) are written back first, page by page, and only the pages the texture reads such a block in: most of what
    // the view holds is the host's own uploads, which GS memory has.
    if (std::any_of(owners.begin(), owners.end(), [](const Target *o) { return o->tall; })) {
        PageSet held, view;
        tp.each([&](std::uint32_t p) {
            Target *o = D.owner[p];
            if (!o || keeps_no_high_byte(o)) return;
            if (!o->tall) held.set(p);
            else if (!D.synced.test(p)) view.set(p);
        });
        // A view's page is written back only where the texture reads a block the view has newer than GS memory.
        held |= stale_pages_of(view, c.tpsm, tw, th, c.mxl, c.lvtbp, c.lvtbw);
        if (held.any()) {
            g->why_read = "texture over a tall view";
            write_back(held, Back::Read);
        }
        if (z24) z24_to_memory(tp, true);
        return from_memory();
    }
    // (#409) A texture the host uploaded into pages of a target (upload_to_owners keeps them the target's) is one GS memory has: of those pages it reads only blocks an upload
    // filled and nothing wrote since. Decoded from there it is a texture like any other, where read through the target it costs a translated GS address per texel, four of them
    // bilinear (the George V sky, trees and walls over the old 256 x 256 target at 0x2FC0; about 5 % of the frame's GPU time at 3.25x).
    {
        PageSet held;
        tp.each([&](std::uint32_t p) {
            if (D.owner[p] && !keeps_no_high_byte(D.owner[p])) held.set(p);
        });
        if (!not_uploaded_pages_of(held, c.tpsm, tw, th, c.mxl, c.lvtbp, c.lvtbw).any()) {
            if (z24) z24_to_memory(tp, true);
            return from_memory();
        }
    }
    if (c.mxl) {
        ++T.x_left_mip;
        note_left("mipmapped", c, tp);
        return false;
    }
    {
        // Pages that GS memory has and no source could load (outside every owner's pages), or more than one owner: the texture is limited to what the vertices' UVs reach, when
        // that leaves none and at most two owners (#98: the race's CT16 1024 x 1024 reads of the scene buffer at bp 0; #119: the car select's CT32 1024 x 1024 reads at bp 0x2700,
        // over three targets), or one owner instead of two (#152: the race copies its 640 x 448 CT32 scene at 0x1A40 to the CT16 display buffers as a 1024 x 512 texture whose
        // lower rows are the 256 x 256 target at 0x2BC0; with two sources it is read through GS addresses, one target pixel per texel, so the display got 1x pixels at any scale).
        PageSet cover;
        for (const Target *o : owners) cover |= o->pages;
        bool uncovered = false;
        tp.each([&](std::uint32_t p) { uncovered = uncovered || ((!D.owner[p] || keeps_no_high_byte(D.owner[p])) && !cover.test(p)); });
        PageSet box;
        if ((uncovered || owners.size() > 1) && uv_box_pages(c, v, nverts, tw, th, box)) {
            pl.by_uv = true;
            std::vector<Target *> &in_box = D.in_box_scratch;
            in_box.clear();
            box.each([&](std::uint32_t p) {
                Target *o = D.owner[p];
                if (o && !keeps_no_high_byte(o) && std::find(in_box.begin(), in_box.end(), o) == in_box.end()) in_box.push_back(o);
            });
            // Two targets of one layout at the same base and width hold each GS pixel at the same place (#153: the scene at 0x1A40 is drawn as CT32 and as CT24, and the CT24
            // target owns its first page, so the copy's strips x 0-63 had two sources and went through GS addresses at 1x). The pages the smaller owner has in the box are
            // converted into the other, a copy at the scale, and the texture is read from that one alone.
            if (in_box.size() == 2) {
                PageSet mine[2];
                box.each([&](std::uint32_t p) { mine[D.owner[p] == in_box[1]].set(p); });
                const int a = mine[1].count() > mine[0].count() ? 1 : 0;
                Target *ta = in_box[a], *tb = in_box[1 - a];
                if (layout_class(*ta) == layout_class(*tb) && ta->bp == tb->bp && ta->bw == tb->bw && ta->depth == tb->depth && (box & ta->pages) == box) {
                    ensure(*ta, mine[1 - a]);
                    in_box.assign(1, ta);
                    ++T.x_uv_merged;
                }
            }
            if (!in_box.empty() && in_box.size() <= 2 && (uncovered || in_box.size() < owners.size()))
                tp = box, owners.assign(in_box.begin(), in_box.end()), pl.uv_box = true, ++T.x_uv_box;
            // The UVs reach no target's page (#256: the License FAIL replay's PSMT4 texture at 0x343F spans five pages, the last owned by a 64 x 192 CT32 target at 0x34A0
            // that its UVs never reach; with that target alive the draw went to the CPU renderer, at 1x, with a write-back each time): GS memory has every page they read.
            else if (in_box.empty()) {
                tp = box, owners.clear(), pl.uv_box = true, ++T.x_uv_box;
                if (z24) z24_to_memory(tp, true);
                check_stale(tp, "texture decode");
                return from_memory();
            }
        }
    }
    if (owners.size() > 2) {
        ++T.x_left_many;
        note_left("over more than two targets", c, tp);
        return false;
    }
    // Pages no target owns (GS memory has them) and no source holds: loaded into a source that covers them.
    PageSet rest;
    tp.each([&](std::uint32_t p) {
        if (D.owner[p] && !keeps_no_high_byte(D.owner[p])) return;
        bool held = false;
        for (const Target *o : owners) held = held || o->valid.test(p);
        if (!held) rest.set(p);
    });
    for (Target *o : owners) {
        const PageSet mine = rest & o->pages;
        if (!mine.any()) continue;
        ensure(*o, mine);
        rest.remove(mine);
    }
    if (rest.any()) {
        // Pages of a target and pages GS memory has that no source covers (#256: the License FAIL replay's PSMT4 texture at 0x343F over a 64 x 192 CT32 target at 0x34A0 and
        // three pages nobody owns). Left to the CPU renderer, the draw wrote back its frame too and gave the scene's pages to GS memory, which the scene target then reloaded at
        // 1x: blocks in the picture and a wait per draw. The texture's target pages are written back instead (skipped while synced) and the whole texture is decoded from GS
        // memory, as when nobody owns it; the draw stays on the GPU at the scale. (#370) Not a page of which it reads only blocks just uploaded there, which GS memory has: a
        // race uploads a 128 x 128 PSMT4 texture at 0x3CF5 whose end lies in a 64 x 64 light target's page at 0x3D00, a wait in each frame that did.
        PageSet held;
        tp.each([&](std::uint32_t p) {
            if (D.owner[p] && !keeps_no_high_byte(D.owner[p])) held.set(p);
        });
        held = not_uploaded_pages_of(held, c.tpsm, tw, th, 0, c.lvtbp, c.lvtbw);
        // (#409) Nor one of which its UVs reach only such blocks: George V keeps the flare table in the last two blocks of a 128 x 128 PSMT4 texture at 0x3F12, which its triangles
        // leave out, and each frame that drew it waited 12 ms.
        UvRects uv;
        if (held.any() && uv_reached(c, v, nverts, tw, th, uv)) {
            PageSet reached;
            for (int i = 0; i < uv.n; ++i) reached |= not_uploaded_pages_in(held, c.tpsm, c.tbp, c.tbw, uv.r[i].x0, uv.r[i].y0, uv.r[i].x1, uv.r[i].y1);
            held.without(reached).each([&](std::uint32_t p) { D.part_serial[p] = D.serial[p]; });
            held = reached;
            pl.by_uv = true;
        }
        if (held.any()) {
            PageSet part;
            held.each([&](std::uint32_t p) {
                if (D.part_serial[p] == D.serial[p]) part.set(p);
            });
            if (part.any()) bump(part);
            g->why_read = "texture over target pages and pages no target covers";
            write_back(held, Back::Read);
        }
        if (z24) z24_to_memory(tp, true);
        ++T.x_cover_back;
        return from_memory();
    }
    Target *s0 = owners[0], *s1 = owners.size() > 1 ? owners[1] : nullptr;
    bool bad = false;
    PageSet in0, in1;
    tp.each([&](std::uint32_t p) {
        if (s0->valid.test(p)) w.pages[p >> 5] |= 1u << (p & 31u), in0.set(p);
        else if (s1 && s1->valid.test(p)) in1.set(p);
        else bad = true;
    });
    if (bad) {
        ++T.x_left_cover;
        note_left("a page held by neither source", c, tp);
        return false;
    }
    if (checked) {
        for (Target *o : owners) {
            PageSet own;
            tp.each([&](std::uint32_t p) {
                if (D.owner[p] == o) own.set(p);
            });
            seed(*o, own, false);
        }
    }
    if (idx && tall_clut_wanted(color)) clut_from_tall_views(c);
    if (idx) pl.clut_drawn = plan_clut(c, pl, color, zt);
    // Read in place when the texture has the target's layout: the same format class and page width, a whole number of pages in, inside the target. A texture whose
    // 2^TW x 2^TH extent is larger than the target but whose UVs reach only texels inside it (one range per axis, no wrap) is read in place too (#125): the car select
    // copies its 640 x 224 scene at 0x2700 as a 1024 x 1024 CT32 texture, which through GS addresses read the target at 1x.
    bool direct = false;
    if (!s1) {
        const std::uint32_t kind = src_kind(*s0);
        const bool same = ((c.tpsm == PSMCT32 || c.tpsm == PSMCT24) && kind == 0) || (c.tpsm == PSMCT16 && kind == 1) || (c.tpsm == PSMCT16S && kind == 2) ||
                          ((c.tpsm == PSMZ32 || c.tpsm == PSMZ24) && (kind == 3 || kind == 4)) || (c.tpsm == PSMZ16 && kind == 5) || (c.tpsm == PSMZ16S && kind == 6);
        std::uint32_t pw, ph;
        page_dims(s0->psm, pw, ph);
        const std::uint32_t pr = hwpages::per_row(s0->bw, pw);
        if (same && hwpages::per_row(c.tbw, pw) == pr && c.tbp >= s0->bp && (c.tbp - s0->bp) % 32 == 0) {
            const std::uint32_t dp = (c.tbp - s0->bp) / 32;
            w.dx = static_cast<std::int32_t>((dp % pr) * pw), w.dy = static_cast<std::int32_t>((dp / pr) * ph);
            direct = static_cast<std::uint32_t>(w.dx) + tw <= pr * pw && static_cast<std::uint32_t>(w.dy) + th <= s0->h1;
            long xr[2][2], yr[2][2];
            int nx = 0, ny = 0;
            if (!direct && uv_texels(c, v, nverts, tw, th, xr, nx, yr, ny) && nx == 1 && ny == 1 && xr[0][0] >= 0 && yr[0][0] >= 0) {
                direct = static_cast<std::uint32_t>(w.dx) + static_cast<std::uint32_t>(xr[0][1]) < pr * pw &&
                         static_cast<std::uint32_t>(w.dy) + static_cast<std::uint32_t>(yr[0][1]) < s0->h1;
                pl.by_uv = pl.by_uv || direct;
            }
        }
        if (!direct) w.dx = w.dy = 0;
    }
    // A 1:1 sprite over the target it draws into reads every pixel at the pixel itself: the framebuffer fetch is the texel (kTsrc 4, #129), no region copy.
    // GT4's depth pass over the scene (FBMSK all ones, the alpha test of the frame's own alpha decides the Z write: 20 strips of 32 x 448 per frame) is one;
    // the fade between menus is a bilinear one (#405).
    if (direct && !s1 && s0 == &color && !D.to_atlas && w.dx == 0 && w.dy == 0 && c.prim == 6 && nverts == 2 && c.fst && !c.mxl &&
        own_axis(static_cast<std::int32_t>(v[0].x) - c.ofx, static_cast<std::int32_t>(v[1].x) - c.ofx, v[0].u, v[1].u, D.options.scale_x, c.wms, 1u << c.tw, c.minu, c.maxu, s0->w1,
                 c.scax0, c.scax1, c.bilinear) &&
        own_axis(static_cast<std::int32_t>(v[0].y) - c.ofy, static_cast<std::int32_t>(v[1].y) - c.ofy, v[0].v, v[1].v, D.options.scale_y, c.wmt, 1u << c.th, c.minv, c.maxv, s0->h1,
                 c.scay0, c.scay1, c.bilinear)) {
        w.src[0] = src_of(*s0);
        pl.srcs[0] = nil;   // an attachment of the pass: never bound as a texture
        pl.tsrc = 4u;
        w.tsrc = pl.tsrc;
        pl.reads = 2;
        ++T.x_direct, ++T.x_self;
        ++T.x_kinds[c.tpsm | (s0->psm << 8) | (s0->depth ? 1u << 16 : 0u) | (1u << 18)];
        return true;
    }
    Target *srcs[2] = {s0, s1};
    const PageSet *assigned[2] = {&in0, &in1};
    for (int i = 0; i < 2; ++i) {
        Target *s = srcs[i];
        if (!s) continue;
        w.src[i] = src_of(*s);
        pl.srcs[i] = s->tex;
        // A pass cannot sample its own attachments (the Z buffer too, even with ZMSK).
        if (s != &color && s != zt) continue;
        // The draw reads the target it draws into: the region it reads is copied first, and read there. In GS pixels of the target: the texels the UVs reach for a texture read
        // in place, else the pages it reads.
        std::uint32_t x0 = ~0u, y0 = ~0u, x1 = 0, y1 = 0;
        if (direct && c.fst) {
            float u0 = 1e9f, u1 = -1e9f, v0 = 1e9f, v1 = -1e9f;
            for (int k = 0; k < nverts; ++k) {
                u0 = std::min(u0, v[k].u / 16.0f), u1 = std::max(u1, v[k].u / 16.0f), v0 = std::min(v0, v[k].v / 16.0f), v1 = std::max(v1, v[k].v / 16.0f);
            }
            const auto span = [](float a, float b, int mode, std::uint32_t size, std::uint32_t mn, std::uint32_t mx, std::uint32_t &lo, std::uint32_t &hi) {
                long l = static_cast<long>(std::floor(a)) - 1, h = static_cast<long>(std::ceil(b)) + 1;
                if (mode == 1) l = std::max(l, 0l), h = std::min(h, static_cast<long>(size) - 1);
                else if (mode == 2) l = std::max(l, static_cast<long>(mn)), h = std::min(h, static_cast<long>(mx));
                else l = 0, h = static_cast<long>(size) - 1;
                lo = static_cast<std::uint32_t>(std::max(l, 0l)), hi = static_cast<std::uint32_t>(std::max(h, 0l));
            };
            span(u0, u1, c.wms, tw, c.minu, c.maxu, x0, x1);
            span(v0, v1, c.wmt, th, c.minv, c.maxv, y0, y1);
            x0 += w.dx, x1 += w.dx, y0 += w.dy, y1 += w.dy;
        } else {
            std::uint32_t pw, ph;
            page_dims(s->psm, pw, ph);
            const std::uint32_t pr = hwpages::per_row(s->bw, pw);
            hwpages::each_logical(s->psm, s->bw, s->bp, 0, 0, s->w1 - 1, s->h1 - 1, [&](std::uint32_t logical, std::uint32_t p) {
                if (!assigned[i]->test(p)) return;
                const std::uint32_t px = (logical % pr) * pw, py = (logical / pr) * ph;
                x0 = std::min(x0, px), y0 = std::min(y0, py), x1 = std::max(x1, px + pw - 1), y1 = std::max(y1, py + ph - 1);
            });
        }
        x1 = std::min(x1, s->w1 - 1), y1 = std::min(y1, s->h1 - 1);
        if (x1 < x0 || y1 < y0) x0 = y0 = x1 = y1 = 0;
        const double sx = D.options.scale_x, sy = D.options.scale_y;
        const std::uint32_t W = static_cast<std::uint32_t>(s->tex.width), H = static_cast<std::uint32_t>(s->tex.height);
        const std::uint32_t X0 = std::min<std::uint32_t>(W - 1, static_cast<std::uint32_t>(std::floor(x0 * sx))),
                            Y0 = std::min<std::uint32_t>(H - 1, static_cast<std::uint32_t>(std::floor(y0 * sy)));
        const std::uint32_t X1 = std::min<std::uint32_t>(W, static_cast<std::uint32_t>(std::ceil((x1 + 1) * sx))),
                            Y1 = std::min<std::uint32_t>(H, static_cast<std::uint32_t>(std::ceil((y1 + 1) * sy)));
        TexPlan::Copy cp;
        cp.from = s->tex, cp.x = X0, cp.y = Y0, cp.w = std::max<std::uint32_t>(X1 - X0, 1), cp.h = std::max<std::uint32_t>(Y1 - Y0, 1);
        cp.to = copy_texture(s->tex, cp.w, cp.h);
        for (const TexPlan::Copy &o : pl.copies)
            if (o.to == cp.to) {
                ++T.x_left_many;  // both sources would need the same scratch texture
                note_left("both sources need the same scratch texture", c, tp);
                return false;
            }
        pl.copies.push_back(cp);
        pl.srcs[i] = cp.to;
        w.src[i].ox = static_cast<std::int32_t>(X0), w.src[i].oy = static_cast<std::int32_t>(Y0), w.src[i].w = cp.w, w.src[i].h = cp.h;
        T.x_copy_px += static_cast<std::uint64_t>(cp.w) * cp.h;
    }
    pl.tsrc = direct ? 3u : 2u;
    w.tsrc = pl.tsrc;
    pl.reads = pl.copies.empty() ? 1 : 2;
    ++(direct ? T.x_direct : s1 ? T.x_view2 : T.x_view);
    T.x_copy += !pl.copies.empty();
    ++T.x_kinds[c.tpsm | (s0->psm << 8) | (s0->depth ? 1u << 16 : 0u) | (s1 ? 1u << 17 : 0u) | (direct ? 1u << 18 : 0u)];
    return true;
}

}  // namespace ps2::gs::hwdraw::detail
