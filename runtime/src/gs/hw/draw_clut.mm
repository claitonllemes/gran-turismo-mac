// The CLUT (#82): CLUT loads (clut_plan, clut_load_impl), entries that point into render targets and their snapshots
// (snapshot_clut, before_write, compact_clut), and where an indexed draw's palette comes from (plan_clut).
// Part of hwdraw (draw.hpp); what the draw_*.mm files share is in draw_state.hpp (#261, #293).

#include "draw_state.hpp"

#include <arm_neon.h>

namespace ps2::gs::hwdraw::detail {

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
                else if (all && n == 0 && e.src < 0) tags[x] = 1u, tags[512 + x] = D.clut_values[x];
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
        if (all) D.clut_ptrs = ~0u;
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
    for (Draws::ClutEntry &e : D.clut) e = {};
    std::memcpy(D.clut_values, g_state.clut, sizeof D.clut_values);
    D.clut_ptrs = D.clut_not32 = 0;
    D.clut_srcs.clear();
    D.clut_compact = true;
    std::fill(std::begin(D.clut_stamp), std::end(D.clut_stamp), 0ull);
    ++D.clut_gen;
}

// (#318) The CLUT entries the draw reads that are pointers into a target taller than GS memory (GT4's 640 x 2048 views, which keep host uploads) become the values GS memory has: a
// page holding such an entry's block that the view has newer than GS memory is written back first (`synced` after). A draw reading such a palette then decodes the texture with it, as
// when no target owns the palette's pages; through the pointers the same texture came out a few levels off. Returns whether any entry changed.
// (#356) Entries the draw does not read never ask for a write-back, which waits for the GPU: they become values too where GS memory has them already, else they stay pointers until a
// draw reads them, a load replaces them, or before_write copies them out. A pointer whose page is no longer the view's stays one: GS memory may have changed since the load, the view's
// texture has not (before_write).
bool clut_from_tall_views(const Cfg &c) {
    Draws &D = *g;
    if (std::none_of(D.clut_srcs.begin(), D.clut_srcs.end(), [](const Draws::ClutSrc &s) { return s.tall; })) return false;
    const auto in_view = [&](const Draws::ClutEntry &e) {
        if (e.src < 0) return false;
        const Draws::ClutSrc &s = D.clut_srcs[static_cast<std::size_t>(e.src)];
        const Target *o = s.tall ? D.owner[(e.v >> 13) % kPages] : nullptr;
        return o && o->tex == s.tex;
    };
    const bool eight = c.tpsm == PSMT8 || c.tpsm == PSMT8H;
    const std::uint32_t lo = eight ? 0u : (c.csa & 15u) * 16u, hi = lo + (eight ? 255u : 15u);
    // Only the entries' own blocks matter: a page is written back when one of them is newer in the view than in GS memory.
    PageSet held;
    bool any = false;
    std::uint32_t first = 0, last = 0, n = 0;
    for (std::uint32_t i = lo; i <= hi; ++i) {
        const Draws::ClutEntry &e = D.clut[i];
        if (!in_view(e)) continue;
        any = true;
        if (!D.stale.test(e.v >> 8)) continue;
        held.set((e.v >> 13) % kPages);
        if (!n++) first = i;
        last = i;
    }
    if (!any) return false;
    if (n) {
        static const bool log = std::getenv("PS2_HW_STALE") != nullptr;
        if (log)
            std::fprintf(stderr, "[hw] palette in a tall view, frame %llu draw %llu: psm %02X csa %u reads entries %u-%u; %u of them stale, first %u last %u\n",
                         static_cast<unsigned long long>(D.frame), static_cast<unsigned long long>(D.totals.draws), c.tpsm, c.csa, lo, hi, n, first, last);
        g->why_read = "palette in a tall view";
        write_back(held, Back::Read);
        g->why_read = "";
    }
    const std::uint8_t *mem = memory();
    for (std::uint32_t i = 0; i < 512; ++i) {
        Draws::ClutEntry &e = D.clut[i];
        if (!in_view(e) || ((i < lo || i > hi) && D.stale.test(e.v >> 8))) continue;
        std::uint32_t v;
        if (e.half) {
            std::uint16_t h;
            std::memcpy(&h, mem + e.v, 2);
            v = h;
        } else {
            std::memcpy(&v, mem + e.v, 4);
            if (e.rgb) v &= 0xFFFFFFu;
        }
        e.src = -1;
        D.clut_values[i] = v;
    }
    std::fill(std::begin(D.clut_stamp), std::end(D.clut_stamp), 0ull);  // no CLUT load's memo may take these entries for its own
    ++D.clut_gen;
    compact_clut();
    return true;
}

// The CLUT entries an indexed texture reads for the shader: their values, or their GS addresses in one source (a snapshot is made first when they come from several, or some are
// values). Returns whether any came from a target.
bool plan_clut(const Cfg &c, TexPlan &pl, const Target &color, const Target *zt) {
    Draws &D = *g;
    const bool eight = c.tpsm == PSMT8 || c.tpsm == PSMT8H;
    const std::uint32_t lo = eight ? 0u : (c.csa & 15u) * 16u, n = eight ? 256u : 16u;
    if (!(D.clut_ptrs & (eight ? 0xFFFFu : 1u << (c.csa & 15u)))) {
        pl.has_clut = true, pl.clut_lo = lo, pl.clut_n = n;
        std::memcpy(pl.clut + lo, D.clut_values + lo, n * 4);
        return false;
    }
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

// A load's registers, decoded (#104). The key holds all that its entries depend on.
struct ClutRegs {
    std::uint32_t cbp, cformat, csm, csa, cbw, cou, cov;
    bool eight;
    std::uint64_t key;
    ClutRegs(std::uint64_t tex0, std::uint64_t texclut) {
        const std::uint32_t psm = static_cast<std::uint32_t>(tex0 >> 20) & 0x3Fu, cpsm = static_cast<std::uint32_t>(tex0 >> 51) & 0xFu, tc = static_cast<std::uint32_t>(texclut);
        cbp = static_cast<std::uint32_t>(tex0 >> 37) & 0x3FFFu, cformat = cpsm == 0 ? PSMCT32 : cpsm;
        csm = static_cast<std::uint32_t>(tex0 >> 55) & 1u, csa = static_cast<std::uint32_t>(tex0 >> 56) & 0x1Fu;
        cbw = tc & 0x3Fu, cou = (tc >> 6) & 0x3Fu, cov = (tc >> 12) & 0x3FFu;
        eight = psm == PSMT8 || psm == PSMT8H;
        key = cbp | (static_cast<std::uint64_t>(cformat) << 14) | (static_cast<std::uint64_t>(csm) << 18) | (static_cast<std::uint64_t>(csa) << 19) |
              (static_cast<std::uint64_t>(eight) << 24) | (csm ? static_cast<std::uint64_t>(tc & 0x3FFFFFu) << 25 : 0ull);
    }
};

std::uint64_t clut_key(std::uint64_t tex0, std::uint64_t texclut) { return ClutRegs(tex0, texclut).key; }

// The GS address of each entry of a load (the first ClutPlan::n of `a`).
void clut_addresses(std::uint64_t tex0, std::uint64_t texclut, std::uint32_t (&a)[256]) {
    const ClutRegs r(tex0, texclut);
    for (std::uint32_t i = 0; i < (r.eight ? 256u : 16u); ++i) {
        if (r.csm) {
            a[i] = pixel_address(r.cformat, r.cbp, r.cbw, r.cou * 16 + i, r.cov);
        } else if (r.eight) {
            const std::uint32_t j = (i & ~0x18u) | ((i & 0x08u) << 1) | ((i & 0x10u) >> 1);
            a[i] = pixel_address(r.cformat, r.cbp, 1, j & 15u, j >> 4);
        } else {
            a[i] = pixel_address(r.cformat, r.cbp, 1, i & 7u, i >> 3);
        }
    }
}

// What a CLUT load reads, without its entries' addresses (#363): in CSM1 with the GS's CLUT formats they are the bytes from CBP on, 64 of them for 16 entries, else the format's
// first 16 x 16 pixels, whole blocks in a row (4 of a 32-bit format, 2 of a 16-bit one).
Draws::ClutPlan clut_plan(std::uint64_t tex0, std::uint64_t texclut) {
    const ClutRegs r(tex0, texclut);
    Draws::ClutPlan P;
    P.key = r.key, P.seed = mix(0, r.key), P.n = r.eight ? 256u : 16u;
    P.first = r.csm ? r.csa * 16u : r.eight ? 0u : (r.csa & 15u) * 16u;
    const bool half = r.cformat == PSMCT16 || r.cformat == PSMCT16S;
    if (!r.csm && (half || r.cformat == PSMCT32 || r.cformat == PSMCT24)) {
        P.base = (r.cbp * 256u) & (kMemorySize - 1);
        P.pages.set(P.base >> 13);
        P.pages.set((P.base + (!r.eight ? 63u : half ? 511u : 1023u)) >> 13);
    } else {
        std::uint32_t a[256];
        clut_addresses(tex0, texclut, a);
        for (std::uint32_t i = 0; i < P.n; ++i) P.pages.set((a[i] >> 13) % kPages);
    }
    return P;
}

// What a CLUT load reads, as one number (#327): the load's key and the newest write serial of its pages. Equal tokens mean the same palette from pages nothing wrote in between,
// so GS memory gives the same entries. 0 when a target owns one of the pages (its newest bytes are on the GPU, and the entries may point there) or in a checked run.
std::uint64_t clut_token(const Draws::ClutPlan &P) {
    Draws &D = *g;
    if (checked_run()) return 0;
    std::uint64_t newest = 0;
    bool owned = false;
    P.pages.each([&](std::uint32_t p) {
        newest = std::max(newest, D.serial[p]);
        owned = owned || D.owner[p];
    });
    return owned ? 0 : mix(mix(P.seed, newest), D.clut_gen) | 1ull;
}

// 16 entries of a CSM1 CT32 load: two rows of 8 pixels, a 64-byte column whose 64-bit pairs belong to the first and the second row in turn.
inline void clut_column(const std::uint8_t *from, std::uint32_t *to) {
    const std::uint64_t *s = reinterpret_cast<const std::uint64_t *>(from);
    const uint64x2x2_t a = vld2q_u64(s), b = vld2q_u64(s + 4);
    vst1q_u32(to, vreinterpretq_u32_u64(a.val[0])), vst1q_u32(to + 4, vreinterpretq_u32_u64(b.val[0]));
    vst1q_u32(to + 8, vreinterpretq_u32_u64(a.val[1])), vst1q_u32(to + 12, vreinterpretq_u32_u64(b.val[1]));
}

// A CLUT load (CLD, #82), after gs.cpp decided that it loads: each entry is the value GS memory has, or, where a target owns the page, its GS address there.
void clut_load_impl(std::uint64_t tex0, std::uint64_t texclut) {
    Draws &D = *g;
    Totals &T = D.totals;
    const std::uint32_t cpsm = static_cast<std::uint32_t>(tex0 >> 51) & 0xFu, cformat = cpsm == 0 ? PSMCT32 : cpsm;
    const bool half = cformat == PSMCT16 || cformat == PSMCT16S, rgb = cformat == PSMCT24;
    const Draws::ClutPlan P = clut_plan(tex0, texclut);
    const std::uint32_t n = P.n;
    ++T.x_cluts;
    // The slots of a load are whole groups of 16 (CSA * 16, 16 or 256 of them), and the last load that wrote each group says what it holds: the same load of pages that were not
    // written since left it as it is.
    const std::uint64_t token = clut_token(P);
    const std::uint32_t g0 = P.first >> 4, ng = n >> 4, groups = std::rotl(ng == 1 ? 1u : 0xFFFFu, static_cast<int>(g0));
    if (token) {
        bool same = true;
        for (std::uint32_t k = 0; k < ng; ++k) same = same && D.clut_stamp[(g0 + k) & 31u] == token;
        if (same) {
            ++T.x_clut_skips;
            return;
        }
    }
    for (std::uint32_t k = 0; k < ng; ++k) D.clut_stamp[(g0 + k) & 31u] = token;
    // The entries this load replaces are dead from here: nothing copies them out when their pages are drawn over.
    // Compacted only when that changes something: an entry that pointed at a source died, or something left the sources uncompacted (#100: two compactions per load, ~1600
    // loads per race frame).
    const bool killed = D.clut_ptrs & groups;
    if (killed)
        for (std::uint32_t i = 0; i < n; ++i) D.clut[P.slot(i)].src = -1;
    D.clut_ptrs &= ~groups;
    if (cformat == PSMCT32) D.clut_not32 &= ~groups;
    else D.clut_not32 |= groups;
    if (killed || !D.clut_compact) compact_clut();
    const std::uint8_t *mem = memory();
    // (#363) The loads of a race: colours that GS memory has (a token says that no target owns their pages, and no debt is on them), so every entry is a value. Of a 256-entry load's
    // 16 columns, bit 0 is the block's column, bits 1-2 the column in the block, bit 3 the block's row (entries 8-15 and 16-23 trade places in CSM1).
    if (token && cformat == PSMCT32 && !((tex0 >> 55) & 1u) && P.base + 1024u <= kMemorySize && !D.owed_all.intersects(P.pages)) {
        const std::uint8_t *from = mem + P.base;
        if (n == 16) clut_column(from, D.clut_values + P.first);
        else
            for (std::uint32_t k = 0; k < 16; ++k) clut_column(from + ((k & 1u) + (k >> 3) * 2u) * 256u + ((k >> 1) & 3u) * 64u, D.clut_values + k * 16u);
        return;
    }
    std::uint32_t addr[256];
    clut_addresses(tex0, texclut, addr);
    if (checked_run()) {
        // The reference's entries (see checked_run): the owned pages it reads loaded again from GS memory.
        std::vector<std::pair<Target *, PageSet>> by;
        for (std::uint32_t i = 0; i < n; ++i) {
            const std::uint32_t p = (addr[i] >> 13) % kPages;
            Target *o = D.owner[p];
            if (!o || keeps_no_high_byte(o)) continue;
            auto it = std::find_if(by.begin(), by.end(), [&](const auto &b) { return b.first == o; });
            if (it == by.end()) by.push_back({o, PageSet{}}), it = by.end() - 1;
            it->second.set(p);
        }
        for (auto &[o, pages] : by) seed(*o, pages, true);
    }
    settle_owed_entries(addr, n, cformat == PSMCT32 ? 4u : 2u, "palette load", true);  // (#346) entries read from GS memory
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
    Draws::Atlas &A = D.atlas;
    // The owner of the page the entries are in, resolved once per page (consecutive entries share it).
    std::uint32_t cur_p = ~0u;
    Target *o = nullptr;
    std::uint32_t kind = 0, slot_lo = 0;
    bool atlas_owner = false, z24 = false;
    Target *page_o = nullptr;
    for (std::uint32_t i = 0; i < n; ++i) {
        const std::uint32_t a = addr[i], p = (a >> 13) % kPages;
        Draws::ClutEntry &c = D.clut[P.slot(i)];
        // The value GS memory has, as read_pixel reads it at this address (16 bits for CT16 / CT16S, 24 for CT24, else 32).
        std::uint32_t v = 0;
        std::memcpy(&v, mem + a, half ? 2 : 4);
        D.clut_values[P.slot(i)] = rgb ? v & 0xFFFFFFu : v;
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
        if (const Draws::Owed *k = !page_o && D.owed_all.test(p) ? owed_entry(a, half ? 2u : 4u) : nullptr) {
            // (#358) GS memory owes it: a pointer into the texture that has it, as for a page the target still owns (before_write copies it out before a draw writes there).
            // GT4's races load a few 16-entry palettes at a time as 256 entries, and the rest of the load, which no draw reads, runs into owed bits.
            from = true;
            int at = find_src(k->tex, 0, 0);
            if (at < 0) at = static_cast<int>(D.clut_srcs.size()), D.clut_srcs.push_back({k->tex, k->bp, k->bw, k->kind, 0, 0});
            c = {at, a, half, rgb};
            continue;
        }
        if (!o) continue;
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
            if (at < 0) at = static_cast<int>(D.clut_srcs.size()), D.clut_srcs.push_back({o->tex, o->bp, o->bw, kind, 0, 0, o->tall});
        }
        c = {at, a, half, rgb};
    }
    T.x_clut_from += from;
    if (from) D.clut_ptrs |= groups, compact_clut();  // (entries set to values only leave the sources as compact as they were)
}

}  // namespace ps2::gs::hwdraw::detail
