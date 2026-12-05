// Textures and CLUTs: decoding from GS memory, texture keys, where a draw's texels and palette come from (plan_texture, plan_clut), CLUT
// loads, and the texture dump.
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

// A content hash of a set of pages of GS memory.
std::uint64_t hash_pages(const PageSet &pages) {
    const std::uint8_t *m = memory();
    std::uint64_t h = 0x84222325CBF29CE4ull;
    pages.each([&](std::uint32_t p) {
        h = mix(h, p);
        const std::uint8_t *at = m + static_cast<std::size_t>(p) * 8192;
        for (std::size_t i = 0; i < 8192; i += 8) {
            std::uint64_t v;
            std::memcpy(&v, at + i, 8);
            h = (h ^ v) * 0x100000001B3ull;
            h ^= h >> 29;
        }
    });
    return h;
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
bool mip_supported(const Cfg &c) {
    const std::uint32_t w0 = texture_extent(c.tw, c.wms, c.minu, c.maxu), h0 = texture_extent(c.th, c.wmt, c.minv, c.maxv);
    for (std::uint32_t n = 1; n <= c.mxl; ++n) {
        const std::uint32_t wn = texture_extent(c.tw > n ? c.tw - n : 0u, c.wms, c.minu >> n, c.maxu >> n),
                            hn = texture_extent(c.th > n ? c.th - n : 0u, c.wmt, c.minv >> n, c.maxv >> n);
        if (wn != std::max(w0 >> n, 1u) || hn != std::max(h0 >> n, 1u)) return false;
    }
    std::uint32_t natural = 1;
    for (std::uint32_t m = std::max(w0, h0); m > 1; m >>= 1) ++natural;
    return c.mxl < natural;
}

// Level n of a texture as the CPU renderer's fetch() reads it (CLUT, TEXA and AEM applied), decoded from GS memory; `max_alpha` takes the largest texel alpha. `clut` is the
// CLUT's 512 values. With `indices` an indexed format keeps the CLUT index (CSA applied) in the red byte: the palette is read on the GPU (#82).
std::shared_ptr<std::vector<std::uint32_t>> decode_level(const Cfg &c, std::uint32_t n, std::uint32_t lw, std::uint32_t lh, std::uint32_t &max_alpha, const std::uint32_t *clut,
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
            max_alpha = std::max(max_alpha, out >> 24);
        }
    return pixels;
}

// The version of the contents of the pages a w x h texture level at (bp, bw, psm) reads (#80). It changes only when one of its pages is written, which the page serials say
// without reading memory. Then: pages that only GS memory wrote (host uploads, local copies) get a content hash, so a texture uploaded again with the same bytes keeps its decode
// (#50); pages a target owns get the newest serial, since their bytes are the GPU's (#81 samples them there). `drawn` says which.
std::uint64_t source_version(std::uint32_t psm, std::uint32_t bp, std::uint32_t bw, std::uint32_t w, std::uint32_t h, bool &drawn) {
    Draws &D = *g;
    if (D.sources.size() > (1u << 16)) D.sources.clear();
    const std::uint64_t key = mix(psm | (static_cast<std::uint64_t>(bp) << 8) | (static_cast<std::uint64_t>(bw) << 24), w | (static_cast<std::uint64_t>(h) << 16));
    auto [it, fresh] = D.sources.try_emplace(key);
    Draws::Source &s = it->second;
    if (fresh) s.pages = hwpages::pages_exact(psm, bp, bw, 0, 0, w - 1, h - 1);
    std::uint64_t newest = 0;
    s.pages.each([&](std::uint32_t p) { newest = std::max(newest, D.serial[p]); });
    if (newest != s.seen) {
        s.seen = newest;
        s.drawn = false;
        s.pages.each([&](std::uint32_t p) { s.drawn = s.drawn || D.owner[p]; });
        if (s.drawn) {
            s.version = mix(0x5E41A1ull, newest);
            ++D.totals.v_serials;
        } else {
            s.version = hash_pages(s.pages);
            ++D.totals.v_hashes;
            D.totals.v_hash_pages += s.pages.count();
        }
    }
    drawn = s.drawn;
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

// The texture as the CPU renderer's fetch() reads it (CLUT, TEXA and AEM applied), decoded from GS memory and cached by TEX0, TEXA, the CLUT and the contents of its pages.
// With mipmaps (c.mxl > 0) every level is decoded from its own place (MIPTBP1/2) into the texture's levels. Returns null when the texture could not be made.
// `clut`: the 512 CLUT values to apply. `indices`: the CLUT indices instead, for a palette read on the GPU (#82; the key then has no CLUT). `upload` false keeps only the pixels
// (the exact model's copy of a texture the GPU reads from the targets, decoded from the reference's GS memory and CLUT in checked runs only): no Metal texture.
Draws::TexEntry *texture_for(const Cfg &c, bool keep_pixels, const std::uint32_t *clut, bool indices, bool upload) {
    Draws &D = *g;
    // The key's time (#74) is for replays: a game run (no CPU rasteriser) takes the clock only with PS2_HW_WAITS (two clock reads per textured draw were 0.8% of its thread, #100).
    const bool timed = !D.options.cpu_off || g_trace_waits;
    const auto tk0 = timed ? std::chrono::steady_clock::now() : std::chrono::steady_clock::time_point{};
    const std::uint32_t levels = c.mxl + 1;
    const std::uint32_t w = texture_extent(c.tw, c.wms, c.minu, c.maxu), h = texture_extent(c.th, c.wmt, c.minv, c.maxv);
    std::uint64_t key = mix(mix(c.tpsm | (static_cast<std::uint64_t>(c.tbp) << 8) | (static_cast<std::uint64_t>(c.tbw) << 24), w | (static_cast<std::uint64_t>(h) << 16)),
                            c.ta0 | (c.aem ? 0x100u : 0u) | (static_cast<std::uint64_t>(c.ta1) << 9));
    const bool idx = indexed(c.tpsm);
    if (indices || !upload) key = mix(key, (indices ? 0x1D1CE5ull : 0) | (upload ? 0 : 0x30DE1ull << 24));
    if (idx) key = mix(key, c.csa & 15u);
    if (idx && !indices) {
        key = mix(key, c.cpsm | (c.csa << 8));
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
    // The contents of each level's pages by their write serials: no hashing on a draw, only when GS memory wrote them since the last look (#80).
    bool from_targets = false;
    for (std::uint32_t n = 0; n < levels; ++n) {
        if (n) key = mix(key, c.lvtbp[n] | (static_cast<std::uint64_t>(c.lvtbw[n]) << 16) | (static_cast<std::uint64_t>(n) << 24));
        bool drawn = false;
        key = mix(key, source_version(c.tpsm, c.lvtbp[n], c.lvtbw[n], level_w(n), level_h(n), drawn));
        from_targets = from_targets || drawn;
    }
    D.totals.t_tex_from += from_targets;
    auto it = D.textures.find(key);
    std::chrono::steady_clock::time_point tk1{};
    if (timed) {
        tk1 = std::chrono::steady_clock::now();
        D.totals.tex_key_ns += std::chrono::duration_cast<std::chrono::nanoseconds>(tk1 - tk0).count();
    }
    const bool check = D.options.check_targets;
    if (it != D.textures.end() && (!(keep_pixels || check) || it->second.pixels)) {
        ++D.totals.tex_hits;
        if (check && it->second.pixels) {
            // The cached decode against a fresh one from GS memory (the reference's): a difference is a write the page table missed.
            std::uint32_t unused = 0;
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
    std::uint32_t max_alpha = 0;
    std::vector<std::shared_ptr<std::vector<std::uint32_t>>> level_pixels;
    for (std::uint32_t n = 0; n < levels; ++n) level_pixels.push_back(decode_level(c, n, level_w(n), level_h(n), max_alpha, clut, indices));
    if (indices) max_alpha = 255;  // the palette's alphas are not known here
    const auto t1 = std::chrono::steady_clock::now();
    D.totals.tex_loop_ns += std::chrono::duration_cast<std::chrono::nanoseconds>(t1 - t0).count();
    for (const auto &lp : level_pixels) D.totals.tex_loop_px += lp->size();
    if (!upload) {
        Draws::TexEntry &e = D.textures[key];
        e.w = w, e.h = h, e.max_alpha = max_alpha, e.pixels = level_pixels[0];
        return &e;
    }
    // Private, shader-read only, filled by blits: the GPU keeps it compressed (#63).
    MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Uint width:w height:h mipmapped:false];
    td.mipmapLevelCount = levels;
    td.usage = MTLTextureUsageShaderRead;
    td.storageMode = MTLStorageModePrivate;
    id<MTLTexture> t = [D.device newTextureWithDescriptor:td];
    std::size_t bytes = 0;
    for (std::uint32_t n = 0; n < levels; ++n) bytes += static_cast<std::size_t>(level_w(n)) * level_h(n) * 4;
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
    if (D.texture_bytes > (512u << 20)) {
        D.textures.clear();
        D.texture_bytes = 0;
    }
    D.texture_bytes += bytes;
    D.totals.tex_bytes_max = std::max<std::uint64_t>(D.totals.tex_bytes_max, D.texture_bytes);
    Draws::TexEntry &e = D.textures[key];
    e.tex = t;
    e.w = w;
    e.h = h;
    e.max_alpha = max_alpha;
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

// Copies CLUT entries into a new snapshot (a 512 x 1 texture of their raw values, the MSL's source kind 7) and points them there: those from source `which`, or with `all` every
// entry (values too). One small pass, drawn once per source read.
void snapshot_clut(int which, bool all) {
    Draws &D = *g;
    std::vector<int> srcs;
    for (const Draws::ClutEntry &e : D.clut)
        if (e.src >= 0 && (all || e.src == which) && std::find(srcs.begin(), srcs.end(), e.src) == srcs.end()) srcs.push_back(e.src);
    if (srcs.empty() && !all) return;
    if (D.def_w.any()) {
        // Entries read from pages that deferred work writes: that work is recorded first.
        bool read = false;
        for (const Draws::ClutEntry &e : D.clut)
            read = read || (e.src >= 0 && (all || e.src == which) && D.clut_srcs[static_cast<std::size_t>(e.src)].tex != D.atlas.tex &&
                            D.clut_srcs[static_cast<std::size_t>(e.src)].kind != 7 && D.def_w.any_run(e.v >> 8, 1));
        if (read) settle("snapshot");
    }
    @autoreleasepool {
        MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm width:512 height:1 mipmapped:false];
        td.usage = MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead;
        td.storageMode = MTLStorageModePrivate;
        id<MTLTexture> snap = [D.device newTextureWithDescriptor:td];
        MTLRenderPassDescriptor *pass = [MTLRenderPassDescriptor renderPassDescriptor];
        pass.colorAttachments[0].texture = snap;
        pass.colorAttachments[0].loadAction = MTLLoadActionClear;
        pass.colorAttachments[0].clearColor = MTLClearColorMake(0, 0, 0, 0);
        pass.colorAttachments[0].storeAction = MTLStoreActionStore;
        id<MTLRenderCommandEncoder> enc = pass_enc(pass, @"CLUT snapshot");
        [enc setViewport:MTLViewport{0.0, 0.0, 512.0, 1.0, 0.0, 1.0}];
        [enc setRenderPipelineState:D.snap_pso];
        [enc setFragmentBuffer:D.tables offset:0 atIndex:3];
        const std::uint32_t zero[4] = {};
        [enc setFragmentBytes:zero length:sizeof zero atIndex:4];
        const std::size_t draws = std::max<std::size_t>(srcs.size(), 1);
        for (std::size_t n = 0; n < draws; ++n) {
            std::vector<std::uint32_t> tags(1024, 0);
            for (std::uint32_t x = 0; x < 512; ++x) {
                const Draws::ClutEntry &e = D.clut[x];
                if (!srcs.empty() && e.src == srcs[n]) tags[x] = e.half ? 2u : e.rgb ? 4u : 3u, tags[512 + x] = e.v;
                else if (all && n == 0 && e.src < 0) tags[x] = 1u, tags[512 + x] = e.v;
            }
            ViewUniforms w{};
            id<MTLTexture> tex[3] = {nil, nil, nil};
            if (!srcs.empty()) {
                const Draws::ClutSrc &cs = D.clut_srcs[static_cast<std::size_t>(srcs[n])];
                const bool one = cs.kind == 7;
                w.src[2] = {cs.bp,
                            cs.bw,
                            cs.kind,
                            static_cast<std::uint32_t>(cs.tex.width),
                            static_cast<std::uint32_t>(cs.tex.height),
                            one ? 1.0f : static_cast<float>(D.options.scale_x),
                            one ? 1.0f : static_cast<float>(D.options.scale_y),
                            cs.ox,
                            cs.oy};
                tex[2] = cs.tex;
            }
            [enc setFragmentBytes:&w length:sizeof w atIndex:2];
            [enc setFragmentBytes:tags.data() length:tags.size() * 4 atIndex:5];
            bind_sources(enc, w.src, tex);
            [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
        }
        const int at = static_cast<int>(D.clut_srcs.size());
        D.clut_srcs.push_back({snap, 0, 0, 7});
        D.clut_compact = false;
        for (std::uint32_t x = 0; x < 512; ++x) {
            Draws::ClutEntry &e = D.clut[x];
            if ((e.src >= 0 && std::find(srcs.begin(), srcs.end(), e.src) != srcs.end()) || (all && e.src < 0)) e.src = at, e.v = x;
        }
    }
    ++D.totals.x_snaps;
}

// Before anything draws into `t` over `pages`: CLUT entries that live there are copied out first (#82).
void before_write(Target &t, const PageSet &pages) {
    Draws &D = *g;
    if (!t.tex) return;
    for (std::size_t s = 0; s < D.clut_srcs.size(); ++s) {
        if (D.clut_srcs[s].tex != t.tex) continue;
        bool hit = false;
        for (const Draws::ClutEntry &e : D.clut) hit = hit || (e.src == static_cast<int>(s) && pages.test((e.v >> 13) % kPages));
        if (hit) snapshot_clut(static_cast<int>(s), false), ++t.snaps;
    }
}

// Sources no entry uses any more are released (indices kept stable by compacting).
void compact_clut() {
    Draws &D = *g;
    std::vector<int> &map = D.clut_map;
    std::vector<Draws::ClutSrc> &kept = D.clut_kept;
    map.assign(D.clut_srcs.size(), -1);
    kept.clear();
    for (Draws::ClutEntry &e : D.clut) {
        if (e.src < 0) continue;
        int &m = map[static_cast<std::size_t>(e.src)];
        if (m < 0) m = static_cast<int>(kept.size()), kept.push_back(std::move(D.clut_srcs[static_cast<std::size_t>(e.src)]));  // (moved: no retain of its texture)
        e.src = m;
    }
    D.clut_srcs.swap(kept);
    kept.clear();  // (the sources no entry uses: their snapshots are released now)
    D.clut_compact = true;
}

// The CLUT as GS memory has it (a state load, a reset, the start): every entry a value.
void clut_from_state() {
    Draws &D = *g;
    for (std::uint32_t i = 0; i < 512; ++i) D.clut[i] = {-1, g_state.clut[i], false, false}, D.clut_values[i] = g_state.clut[i];
    D.clut_srcs.clear();
    D.clut_compact = true;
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
// so the test runs on the scaled grid, GS pixel by GS pixel. The texel the GS reads, p, must also be one the wrap mode leaves where it is.
bool own_axis(std::int32_t a0, std::int32_t a1, std::uint32_t t0, std::uint32_t t1, double s, int wrap, std::uint32_t size, std::uint32_t mn, std::uint32_t mx,
              std::uint32_t limit) {
    if (static_cast<std::int64_t>(t0) - a0 != static_cast<std::int64_t>(t1) - a1 || a0 == a1 || wrap == 3) return false;
    const double d = (static_cast<double>(static_cast<std::int64_t>(t0) - a0) - 8.0) / 16.0;
    // Target pixels whose centre lies in the sprite, ties on both edges included: a superset of what the rasteriser covers. The vertex shader puts the edges where it does:
    // at ceil(GS coordinate) in gpix above 1x (whole GS pixels, #161), at the GS coordinate + 0.5 at 1x.
    const double lo = s > 1.0 ? std::ceil(std::min(a0, a1) / 16.0) : std::min(a0, a1) / 16.0 + 0.5;
    const double hi = s > 1.0 ? std::ceil(std::max(a0, a1) / 16.0) : std::max(a0, a1) / 16.0 + 0.5;
    const long X0 = static_cast<long>(std::ceil(lo * s - 0.5)), X1 = static_cast<long>(std::floor(hi * s - 0.5));
    if (X1 < X0) return false;
    const long p0 = static_cast<long>(std::floor((X0 + 0.5) / s)), p1 = static_cast<long>(std::floor((X1 + 0.5) / s));
    const long tlo = wrap == 2 ? static_cast<long>(mn) : 0, thi = wrap == 2 ? static_cast<long>(mx) : static_cast<long>(size) - 1;
    if (p0 < std::max(tlo, 0l) || p1 > std::min(thi, static_cast<long>(limit) - 1)) return false;
    const float sf = static_cast<float>(s);
    for (long p = p0; p <= p1; ++p) {
        const float f = (static_cast<float>(p) + 0.5f) * sf;
        const float sn = f - std::floor(f) - 0.5f;
        const double at = 0.5 + sn + d * s + s / 256.0;
        if (at < 1.0 / 1024 || at > 1.0 - 1.0 / 64) return false;   // margins for the shader's float arithmetic
    }
    return true;
}

// The CLUT entries an indexed texture reads for the shader: their values, or their GS addresses in one source (a snapshot is made first when they come from several, or some are
// values). Returns whether any came from a target.
bool plan_clut(const Cfg &c, TexPlan &pl, const Target &color, const Target *zt) {
    Draws &D = *g;
    const bool eight = c.tpsm == PSMT8 || c.tpsm == PSMT8H;
    const std::uint32_t lo = eight ? 0u : (c.csa & 15u) * 16u, n = eight ? 256u : 16u;
    const auto scan = [&](int &src, bool &values, bool &many) {
        src = -1, values = false, many = false;
        for (std::uint32_t i = lo; i < lo + n; ++i) {
            const Draws::ClutEntry &e = D.clut[i & 511u];
            if (e.src < 0) values = true;
            else if (src < 0) src = e.src;
            else many = many || src != e.src;
        }
    };
    int src;
    bool values, many;
    scan(src, values, many);
    pl.has_clut = true, pl.clut_lo = lo, pl.clut_n = n;
    if (src < 0) {
        std::memcpy(pl.clut + lo, D.clut_values + lo, n * 4);
        return false;
    }
    if (values || many) {
        snapshot_clut(-1, true);
        scan(src, values, many);
    }
    // Entries in a target the draw draws into are copied out first: a pass cannot sample its own attachments (a draw into the scratch atlas has the atlas as its attachment).
    {
        const id<MTLTexture> t = D.clut_srcs[static_cast<std::size_t>(src)].tex;
        const bool own = D.to_atlas ? t == D.atlas.tex : t == color.tex;
        if (own || (zt && t == zt->tex)) {
            snapshot_clut(src, false);
            ++color.snaps;
            scan(src, values, many);
        }
    }
    const Draws::ClutSrc &cs = D.clut_srcs[static_cast<std::size_t>(src)];
    const bool one = cs.kind == 7;
    pl.view.clut_addr = 1;
    pl.view.src[2] = {cs.bp,
                      cs.bw,
                      cs.kind,
                      static_cast<std::uint32_t>(cs.tex.width),
                      static_cast<std::uint32_t>(cs.tex.height),
                      one ? 1.0f : static_cast<float>(D.options.scale_x),
                      one ? 1.0f : static_cast<float>(D.options.scale_y),
                      cs.ox,
                      cs.oy};
    pl.srcs[2] = cs.tex;
    for (std::uint32_t i = lo; i < lo + n; ++i) pl.clut[i] = D.clut[i].src == src ? D.clut[i].v | (D.clut[i].half ? 0x80000000u : 0u) | (D.clut[i].rgb ? 0x40000000u : 0u) : 0u;
    return true;
}

// A scratch texture for copies, by pixel format.
id<MTLTexture> copy_texture(id<MTLTexture> like, std::uint32_t w, std::uint32_t h) {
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
// a range as wide as the texture). FST: u / 16. STQ: s / q * 2^TW over every pair of a vertex's s and q (a sprite takes its Q from one vertex), which holds the
// perspective-correct interpolation of any point of the primitive, with one more texel each side for float rounding. uv_texels gives the texel ranges per axis
// (xs[i] = {lo, hi}, nx of them), uv_box_pages the pages they cover.
bool uv_texels(const Cfg &c, const Vertex *v, int nverts, std::uint32_t tw, std::uint32_t th, long xs[2][2], int &nx, long ys[2][2], int &ny) {
    if (nverts <= 0) return false;
    double u0 = 1e30, u1 = -1e30, v0 = 1e30, v1 = -1e30;
    double slack = 0.0;
    if (c.fst) {
        for (int k = 0; k < nverts; ++k) u0 = std::min(u0, v[k].u / 16.0), u1 = std::max(u1, v[k].u / 16.0), v0 = std::min(v0, v[k].v / 16.0), v1 = std::max(v1, v[k].v / 16.0);
    } else {
        double s0 = 1e30, s1 = -1e30, t0 = 1e30, t1 = -1e30, q0 = 1e30, q1 = -1e30;
        for (int k = 0; k < nverts; ++k) {
            if (!std::isfinite(v[k].s) || !std::isfinite(v[k].t) || !std::isfinite(v[k].q) || !(v[k].q > 0.0f)) return false;
            s0 = std::min(s0, static_cast<double>(v[k].s)), s1 = std::max(s1, static_cast<double>(v[k].s));
            t0 = std::min(t0, static_cast<double>(v[k].t)), t1 = std::max(t1, static_cast<double>(v[k].t));
            q0 = std::min(q0, static_cast<double>(v[k].q)), q1 = std::max(q1, static_cast<double>(v[k].q));
        }
        const double W = static_cast<double>(1u << c.tw), H = static_cast<double>(1u << c.th);
        u0 = std::min({s0 / q0, s0 / q1, s1 / q0, s1 / q1}) * W, u1 = std::max({s0 / q0, s0 / q1, s1 / q0, s1 / q1}) * W;
        v0 = std::min({t0 / q0, t0 / q1, t1 / q0, t1 / q1}) * H, v1 = std::max({t0 / q0, t0 / q1, t1 / q0, t1 / q1}) * H;
        slack = 1.0;
    }
    struct Range {
        long lo, hi;
    };
    // The texel ranges of one axis, inside [0, size).
    const auto ranges = [&](double a, double b, int mode, std::uint32_t size, std::uint32_t mn, std::uint32_t mx, Range out_r[2], int &n) {
        if (!(a > -1e9 && b < 1e9)) return false;
        long l = c.bilinear ? static_cast<long>(std::floor(a - 0.5)) : static_cast<long>(std::floor(a));
        // A sprite's far edge is exclusive (its pixels' UVs stay below it); other primitives can reach a vertex's UV at a pixel centre.
        const bool open = c.prim == 6 && b > a;
        long h = c.bilinear ? static_cast<long>(std::floor(b - 0.5)) + 1 : open ? static_cast<long>(std::ceil(b)) - 1 : static_cast<long>(std::floor(b));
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
    std::vector<Target *> owners;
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
        for (std::uint32_t i = lo; i < lo + n; ++i) T.x_clut_bad += D.clut[i & 511u].src < 0 && D.clut[i & 511u].v != g_state.clut[i & 511u];
    }
    // GS memory has every page the texture reads: decoded on the CPU; with a CLUT from drawn pages, the indices only and the palette on the GPU.
    const auto from_memory = [&] {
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
        return pl.tex != nullptr;
    };
    if (owners.empty()) return from_memory();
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
            std::vector<Target *> in_box;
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
                    in_box = {ta};
                    ++T.x_uv_merged;
                }
            }
            if (!in_box.empty() && in_box.size() <= 2 && (uncovered || in_box.size() < owners.size())) tp = box, owners = std::move(in_box), pl.uv_box = true, ++T.x_uv_box;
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
        // memory, as when nobody owns it; the draw stays on the GPU at the scale.
        PageSet held;
        tp.each([&](std::uint32_t p) {
            if (D.owner[p] && !keeps_no_high_byte(D.owner[p])) held.set(p);
        });
        g->why_read = "texture over target pages and pages no target covers";
        write_back(held, Back::Read);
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
    // A 1:1 point-sampled sprite over the target it draws into reads every pixel at the pixel itself: the framebuffer fetch is the texel (kTsrc 4, #129), no region copy.
    // GT4's depth pass over the scene (FBMSK all ones, the alpha test of the frame's own alpha decides the Z write: 20 strips of 32 x 448 per frame) is one.
    if (direct && !s1 && s0 == &color && !D.to_atlas && w.dx == 0 && w.dy == 0 && c.prim == 6 && nverts == 2 && c.fst && !c.bilinear &&
        own_axis(static_cast<std::int32_t>(v[0].x) - c.ofx, static_cast<std::int32_t>(v[1].x) - c.ofx, v[0].u, v[1].u, D.options.scale_x, c.wms, 1u << c.tw, c.minu, c.maxu,
                 s0->w1) &&
        own_axis(static_cast<std::int32_t>(v[0].y) - c.ofy, static_cast<std::int32_t>(v[1].y) - c.ofy, v[0].v, v[1].v, D.options.scale_y, c.wmt, 1u << c.th, c.minv, c.maxv,
                 s0->h1)) {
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

// A CLUT load (CLD, #82), after gs.cpp decided that it loads: each entry is the value GS memory has, or, where a target owns the page, its GS address there.
// The entry list of a CLUT load (slot and GS address of each entry) and its pages, from the plan cache (#104).
Draws::ClutPlan &clut_plan(std::uint64_t tex0, std::uint64_t texclut) {
    Draws &D = *g;
    const std::uint32_t cbp = static_cast<std::uint32_t>(tex0 >> 37) & 0x3FFFu, psm = static_cast<std::uint32_t>(tex0 >> 20) & 0x3Fu;
    const std::uint32_t cpsm = static_cast<std::uint32_t>(tex0 >> 51) & 0xFu, csm = static_cast<std::uint32_t>(tex0 >> 55) & 1u,
                        csa = static_cast<std::uint32_t>(tex0 >> 56) & 0x1Fu;
    const std::uint32_t cformat = cpsm == 0 ? PSMCT32 : cpsm;
    const bool eight = psm == PSMT8 || psm == PSMT8H;
    const std::uint32_t tc = static_cast<std::uint32_t>(texclut), cbw = tc & 0x3Fu, cou = (tc >> 6) & 0x3Fu, cov = (tc >> 12) & 0x3FFu;
    const std::uint64_t key = cbp | (static_cast<std::uint64_t>(cformat) << 14) | (static_cast<std::uint64_t>(csm) << 18) | (static_cast<std::uint64_t>(csa) << 19) |
                              (static_cast<std::uint64_t>(eight) << 24) | (csm ? static_cast<std::uint64_t>(tc & 0x3FFFFFu) << 25 : 0ull);
    Draws::ClutPlan &P = D.clut_plans[(key ^ (key >> 17) ^ (key >> 31)) % D.clut_plans.size()];
    if (P.key != key) {
        const std::uint32_t entries = eight ? 256u : 16u;
        P.key = key, P.n = entries, P.pages = PageSet{};
        for (std::uint32_t i = 0; i < entries; ++i) {
            std::uint32_t x, y, bw, slot;
            if (csm) {
                x = cou * 16 + i, y = cov, bw = cbw, slot = (csa * 16 + i) & 511u;
            } else {
                if (eight) {
                    const std::uint32_t j = (i & ~0x18u) | ((i & 0x08u) << 1) | ((i & 0x10u) >> 1);
                    x = j & 15u, y = j >> 4;
                } else {
                    x = i & 7u, y = i >> 3;
                }
                bw = 1, slot = eight ? i : ((csa & 15u) * 16u + i) & 255u;
            }
            P.slot[i] = static_cast<std::uint16_t>(slot);
            P.a[i] = pixel_address(cformat, cbp, bw, x, y);
            P.pages.set((P.a[i] >> 13) % kPages);
        }
    }
    return P;
}

void clut_load_impl(std::uint64_t tex0, std::uint64_t texclut) {
    Draws &D = *g;
    Totals &T = D.totals;
    const std::uint32_t cpsm = static_cast<std::uint32_t>(tex0 >> 51) & 0xFu, cformat = cpsm == 0 ? PSMCT32 : cpsm;
    const bool half = cformat == PSMCT16 || cformat == PSMCT16S, rgb = cformat == PSMCT24;
    Draws::ClutPlan &P = clut_plan(tex0, texclut);
    const std::uint32_t n = P.n;
    ++T.x_cluts;
    // The entries this load replaces are dead from here: nothing copies them out when their pages are drawn over.
    // Compacted only when that changes something: an entry that pointed at a source died, or something left the sources uncompacted (#100: two compactions per load, ~1600
    // loads per race frame).
    bool killed = false;
    for (std::uint32_t i = 0; i < n; ++i) {
        Draws::ClutEntry &c = D.clut[P.slot[i]];
        killed = killed || c.src >= 0;
        c = {-1, 0u, half, rgb};
    }
    if (killed || !D.clut_compact) compact_clut();
    if (checked_run()) {
        // The reference's entries (see checked_run): the owned pages it reads loaded again from GS memory.
        std::vector<std::pair<Target *, PageSet>> by;
        for (std::uint32_t i = 0; i < n; ++i) {
            const std::uint32_t p = (P.a[i] >> 13) % kPages;
            Target *o = D.owner[p];
            if (!o || keeps_no_high_byte(o)) continue;
            auto it = std::find_if(by.begin(), by.end(), [&](const auto &b) { return b.first == o; });
            if (it == by.end()) by.push_back({o, PageSet{}}), it = by.end() - 1;
            it->second.set(p);
        }
        for (auto &[o, pages] : by) seed(*o, pages, true);
    }
    z24_to_memory(P.pages);
    bool from = false;
    // The source found last: consecutive entries mostly come from the same one, and the list only grows here, so the first match stays the first match.
    // (Unretained: ARC retained and released the texture per entry otherwise. The sources keep it alive.)
    __unsafe_unretained id<MTLTexture> last_tex = nil;
    std::int32_t last_ox = 0, last_oy = 0;
    int last_at = -1;
    const auto find_src = [&](__unsafe_unretained id<MTLTexture> tex, std::int32_t ox, std::int32_t oy) {
        if (last_at >= 0 && last_tex == tex && last_ox == ox && last_oy == oy) return last_at;
        int at = -1;
        for (std::size_t s = 0; s < D.clut_srcs.size() && at < 0; ++s)
            if (D.clut_srcs[s].tex == tex && D.clut_srcs[s].ox == ox && D.clut_srcs[s].oy == oy) at = static_cast<int>(s);
        if (at >= 0) last_tex = tex, last_ox = ox, last_oy = oy, last_at = at;
        return at;
    };
    const std::uint8_t *mem = memory();
    Draws::Atlas &A = D.atlas;
    // The owner of the page the entries are in, resolved once per page (consecutive entries share it).
    std::uint32_t cur_p = ~0u;
    Target *o = nullptr;
    std::uint32_t kind = 0, slot_lo = 0;
    bool atlas_owner = false, z24 = false;
    Target *page_o = nullptr;
    for (std::uint32_t i = 0; i < n; ++i) {
        const std::uint32_t a = P.a[i], p = (a >> 13) % kPages;
        Draws::ClutEntry &c = D.clut[P.slot[i]];
        if (p != cur_p) {
            cur_p = p;
            page_o = o = D.owner[p];
            z24 = keeps_no_high_byte(o);
            if (z24) o = nullptr;
            if (o) {
                kind = src_kind(*o);
                slot_lo = o->bp * 256u;  // the scratch's own 64 x 32 pixels: the first logical page
                atlas_owner = A.tid && o->id == A.tid && A.slot_valid && A.dirty.test(p);
            }
        }
        T.x_z24_clut += z24;
        o = page_o && !z24 ? page_o : nullptr;
        if (!o) {
            // The value GS memory has, as read_pixel reads it at this address (16 bits for CT16 / CT16S, 24 for CT24, else 32).
            std::uint32_t v;
            if (half) {
                std::uint16_t h;
                std::memcpy(&h, mem + a, 2);
                v = h;
            } else {
                std::memcpy(&v, mem + a, 4);
                if (rgb) v &= 0xFFFFFFu;
            }
            c = {-1, v, half, rgb};
            D.clut_values[P.slot[i]] = v;
            continue;
        }
        from = true;
        int at = -1;
        if (atlas_owner && a >= slot_lo && a < slot_lo + 8192u) {
            // The scratch's newest contents are in the current slot of the atlas (#90, step 3): the entries are read there, and nothing copies them out when the next tile's scratch is drawn.
            const std::int32_t ox = -static_cast<std::int32_t>((A.cur % A.cols) * A.slot_w), oy = -static_cast<std::int32_t>((A.cur / A.cols) * A.slot_h);
            at = find_src(A.tex, ox, oy);
            if (at < 0) at = static_cast<int>(D.clut_srcs.size()), D.clut_srcs.push_back({A.tex, o->bp, o->bw, kind, ox, oy});
            if (!A.slot_read) {
                A.slot_read = true;
                A.uncovered += A.cov_n != 64u * 32u;
            }
        } else {
            ++o->clut_reads;
            at = find_src(o->tex, 0, 0);
            if (at < 0) at = static_cast<int>(D.clut_srcs.size()), D.clut_srcs.push_back({o->tex, o->bp, o->bw, kind});
        }
        c = {at, a, half, rgb};
    }
    T.x_clut_from += from;
    if (from) compact_clut();  // (entries set to values only leave the sources as compact as they were)
}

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
        t->areas = open("areas.tsv", "frame\tfbp\tid\tclut\tmmag\tprims\tarea\tx0\ty0\tx1\ty1\n");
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
    TexDump::Area &a = T.frame[{c.fbp, s.id, clut, c.bilinear ? 1u : 0u}];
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
    for (const auto &[k, a] : T.frame)
        std::fprintf(T.areas, "%llu\t%X\t%016llx\t%016llx\t%u\t%llu\t%.0f\t%d\t%d\t%d\t%d\n", static_cast<unsigned long long>(g->frame), std::get<0>(k),
                     static_cast<unsigned long long>(std::get<1>(k)), static_cast<unsigned long long>(std::get<2>(k)), std::get<3>(k), static_cast<unsigned long long>(a.prims),
                     a.px, a.x0, a.y0, a.x1, a.y1);
    T.frame.clear();
    for (std::FILE *f : {T.textures, T.cluts, T.areas, T.uploads}) std::fflush(f);
}

}  // namespace ps2::gs::hwdraw::detail
