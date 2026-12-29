// Targets and pages: the target table, page loads from GS memory, conversions between targets, write-backs and the eager copies.
// Part of hwdraw (draw.hpp); what the draw_*.mm files share is in draw_state.hpp (#261).

#include "draw_state.hpp"

namespace ps2::gs::hwdraw::detail {

std::uint32_t scaled(std::uint32_t n, double s) { return std::max<std::uint32_t>(1, static_cast<std::uint32_t>(std::ceil(n * s))); }

// A render target at the scale, private and without ShaderWrite or PixelFormatView: the GPU keeps it
// compressed. Cleared when made; a larger one copies the old contents.
NS_RETURNS_RETAINED id<MTLTexture> make_target(MTLPixelFormat format, std::uint32_t w1, std::uint32_t h1, id<MTLTexture> old, std::uint32_t old_w1, std::uint32_t old_h1,
                                               bool z32) {
    if (old) settle("grow");  // work waiting for the old texture is recorded before its contents are copied
    id<MTLTexture> t = nil;
    @autoreleasepool {
        MTLTextureDescriptor *d = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:format width:scaled(w1, g->options.scale_x) height:scaled(h1, g->options.scale_y)
                                                                                 mipmapped:false];
        // Colour and depth targets are also read by a shader: presenting reads the picture out of them (#87), textures and CLUTs are read from them (#81, #82). ShaderRead keeps the
        // lossless compression; ShaderWrite would not.
        d.usage = z32 ? (MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead | MTLTextureUsageShaderWrite) : (MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead);
        d.storageMode = MTLStorageModePrivate;
        t = [g->device newTextureWithDescriptor:d];
        MTLRenderPassDescriptor *p = [MTLRenderPassDescriptor renderPassDescriptor];
        if (format == MTLPixelFormatDepth32Float) {
            p.depthAttachment.texture = t;
            p.depthAttachment.loadAction = MTLLoadActionClear;
            p.depthAttachment.clearDepth = 0.0;
            p.depthAttachment.storeAction = MTLStoreActionStore;
        } else {
            p.colorAttachments[0].texture = t;
            p.colorAttachments[0].loadAction = MTLLoadActionClear;
            p.colorAttachments[0].clearColor = MTLClearColorMake(0, 0, 0, 0);
            p.colorAttachments[0].storeAction = MTLStoreActionStore;
        }
        pass_enc(p, @"Target clear");
    }
    if (old) {
        id<MTLBlitCommandEncoder> blit = blit_enc("target grow copy", t);
        [blit copyFromTexture:old sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(0, 0, 0) sourceSize:MTLSizeMake(old.width, old.height, 1) toTexture:t destinationSlice:0
             destinationLevel:0
            destinationOrigin:MTLOriginMake(0, 0, 0)];
        wrote(t);
    }
    (void)old_w1;
    (void)old_h1;
    return t;
}

// The target for (base, width, format) with at least `rows` rows: made on first use, grown (the old contents copied) when a draw reaches past it.
Target &target_for(std::unordered_map<std::uint64_t, Target> &map, std::uint64_t key, MTLPixelFormat format, bool depth, std::uint32_t bp, std::uint32_t bw, std::uint32_t psm,
                   std::uint32_t rows, bool z32) {
    Draws &D = *g;
    Target &t = map[key];
    const std::uint32_t w1 = bw * 64;
    // Whole pages of the format (64 rows for the 16-bit ones): a page the target holds is all in its texture, where textures read it (#81).
    std::uint32_t pw, ph;
    hwpages::page_dims(psm, pw, ph);
    rows = std::min<std::uint32_t>((rows + ph - 1) / ph * ph, 4096);
    if (!t.tex || t.h1 < rows) {
        if (!t.tex) {
            t.id = D.next_target++;
            D.all_stale = true;
            t.depth = depth, t.bp = bp, t.bw = bw, t.psm = psm;
            ++D.totals.t_made;
            D.totals.t_max = std::max<std::uint64_t>(D.totals.t_max, D.colors.size() + D.depths.size());
        } else {
            ++D.totals.t_grown;
        }
        t.tex = make_target(format, w1, std::max(rows, t.h1), t.tex, t.w1, t.h1, z32);
        t.w1 = w1;
        t.h1 = std::max(rows, t.h1);
        t.pages = hwpages::pages_of(psm, bp, bw, 0, 0, t.w1 - 1, t.h1 - 1);
        t.tall = hwpages::per_row(bw, pw) * ((t.h1 + ph - 1) / ph) > kPages;
    }
    t.used = D.frame;
    return t;
}

id<MTLDepthStencilState> depth_state(MTLCompareFunction fn, bool write) {
    const int key = static_cast<int>(fn) * 2 + write;
    __strong id<MTLDepthStencilState> &s = g->depth_states[key];
    if (!s) {
        MTLDepthStencilDescriptor *d = [[MTLDepthStencilDescriptor alloc] init];
        d.depthCompareFunction = fn;
        d.depthWriteEnabled = write;
        s = [g->device newDepthStencilStateWithDescriptor:d];
    }
    return s;
}

// ---- The target table (#80) ----

// The open command buffer's last work (#105): the eager targets it wrote are copied into their buffer of its arena slot. A slot's buffer is written again only by a command
// buffer that waited, through the in-flight semaphore, for the one before it in that slot.
constexpr std::size_t kEagerBytes = 4u << 20;
void eager_copies() {
    Draws &D = *g;
    id<MTLBlitCommandEncoder> blit = nil;
    each_target([&](Target &t) {
        if (!t.eager || !t.tex) return;
        const auto it = D.wrote_at.find((__bridge const void *)t.tex);
        if (it == D.wrote_at.end() || it->second != D.cb_seq) return;
        const NSUInteger w = t.tex.width, h = t.tex.height, bytes = w * h * 4;
        Target::Copy &c = t.copies[D.slot];
        if (!c.buf || c.buf.length < bytes) c.buf = [D.device newBufferWithLength:bytes options:MTLResourceStorageModeShared];
        if (!blit) blit = [D.rec_cb blitCommandEncoder], blit.label = @"Write-back copies";
        [blit copyFromTexture:t.tex sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(0, 0, 0) sourceSize:MTLSizeMake(w, h, 1) toBuffer:c.buf destinationOffset:0
              destinationBytesPerRow:w * 4
            destinationBytesPerImage:bytes];
        c.tex = t.tex, c.seq = D.cb_seq;
        ++D.totals.b_copies, D.totals.b_copy_bytes += bytes;
    });
    if (blit) [blit endEncoding];
}

void bump(const PageSet &pages) {
    Draws &D = *g;
    pages.each([&](std::uint32_t p) { D.serial[p] = ++D.clock; });
}

// bump() for a draw that wrote `box` (null: anywhere in `pages`): the other blocks an upload filled in those pages are still as GS memory has them (Draws::up_have). GT4 keeps
// its flare table in a page that ends a texture it uploads: known by the page alone, each draw into the table left the texture to a write-back, a wait for the GPU (#409).
void bump_drawn(const PageSet &pages, const DrawnRect *box) {
    Draws &D = *g;
    PageSet kept;
    if (box)
        pages.each([&](std::uint32_t p) {
            if (D.up_serial[p] == D.serial[p] && D.up_have.any_run(p * 32u, 32)) kept.set(p);
        });
    bump(pages);
    if (!kept.any()) return;
    BlockSet wrote;
    rect_mark(wrote, box->psm, box->bp, box->bw, box->x0, box->y0, box->x1, box->y1);
    kept.each([&](std::uint32_t p) {
        D.up_have.w[p >> 1] &= ~(wrote.w[p >> 1] & (0xFFFFFFFFull << ((p & 1u) * 32u)));
        D.up_serial[p] = D.serial[p];
    });
}

// GS memory and the shadow copy compared page by page (--hw-check-targets): every page that changed since the last check must have been marked by the event in between (one per
// interval: a primitive, a transfer, a vblank), and its owner must be what that event made it.
void checkpoint() {
    Draws &D = *g;
    if (!D.options.check_targets || D.shadow.empty()) return;
    Totals &T = D.totals;
    const std::uint8_t *m = memory();
    PageSet changed;
    for (std::uint32_t p = 0; p < kPages; ++p) {
        const std::size_t at = static_cast<std::size_t>(p) * 8192;
        if (std::memcmp(m + at, D.shadow.data() + at, 8192) != 0) {
            changed.set(p);
            std::memcpy(D.shadow.data() + at, m + at, 8192);
        }
    }
    ++T.k_points;
    T.k_changed += changed.count();
    T.k_over += D.marked.without(changed).count();
    const PageSet missed = changed.without(D.marked);
    T.k_missed += missed.count();
    if (missed.any() && D.table_samples.size() < 40) {
        std::string pages;
        missed.each([&](std::uint32_t p) {
            if (pages.size() < 80) pages += " " + std::to_string(p);
        });
        D.table_samples.push_back("pages changed by " + D.event + " that no event marked:" + pages);
    }
    (changed & D.marked).each([&](std::uint32_t p) {
        bool ok;
        if (D.marked_gpu.test(p)) {
            const Target *e = D.expect[p];
            ok = e && D.owner[p] == e && e->valid.test(p) && e->pages.test(p);
        } else {
            ok = !D.owner[p];
            each_target([&](Target &t) { ok = ok && !t.valid.test(p); });
        }
        if (!ok) {
            ++T.k_owner;
            if (D.table_samples.size() < 40) D.table_samples.push_back("page " + std::to_string(p) + " changed by " + D.event + " has the wrong owner afterwards");
        }
    });
    D.marked = PageSet{};
    D.marked_gpu = PageSet{};
}

// A tall view's `box` of its buffer was written: the blocks it touches (to the logical page) are newer than GS memory, and the copy of each page it landed on is the newest (#357).
// Without a box, the whole of `pages`, in the view's first 512 pages: the colour-tile loop's scratch (its atlas slot is the view's first page).
void tall_drawn(const PageSet &pages, const DrawnRect *box) {
    Draws &D = *g;
    if (!box) {
        pages.each([&](std::uint32_t p) { D.stale.set_run(p * 32u, 32), D.copy[p] = 0; });
        return;
    }
    rect_mark(D.stale, box->psm, box->bp, box->bw, box->x0, box->y0, box->x1, box->y1);
    hwpages::each_logical(box->psm, box->bw, box->bp, box->x0, box->y0, box->x1, box->y1,
                          [&](std::uint32_t logical, std::uint32_t p) { D.copy[p] = static_cast<std::uint8_t>(logical / kPages); });
}

// The pages of `pages` in which one of the texture's blocks passes `hit(block)`.
template <typename F>
static PageSet pages_where(const PageSet &pages, std::uint32_t psm, std::uint32_t w, std::uint32_t h, std::uint32_t mxl, const std::uint32_t *lvtbp, const std::uint32_t *lvtbw,
                           F hit) {
    PageSet out;
    std::uint32_t bkw, bkh;
    hwpages::block_dims(psm, bkw, bkh);
    for (std::uint32_t n = 0; n <= mxl; ++n) {
        const std::uint32_t lw = std::max(w >> n, 1u), lh = std::max(h >> n, 1u);
        for (std::uint32_t by = 0; by <= (lh - 1) / bkh; ++by)
            for (std::uint32_t bx = 0; bx <= (lw - 1) / bkw; ++bx) {
                std::uint32_t a, bytes, bits;
                pixel_bits(psm, lvtbp[n], lvtbw[n], bx * bkw, by * bkh, a, bytes, bits);
                const std::uint32_t block = (a >> 8) & 0x3FFFu;
                if (pages.test(block >> 5) && hit(block)) out.set(block >> 5);
            }
    }
    return out;
}

PageSet stale_pages_of(const PageSet &pages, std::uint32_t psm, std::uint32_t w, std::uint32_t h, std::uint32_t mxl, const std::uint32_t *lvtbp, const std::uint32_t *lvtbw) {
    return pages_where(pages, psm, w, h, mxl, lvtbp, lvtbw, [](std::uint32_t block) { return g->stale.test(block); });
}

PageSet not_uploaded_pages_of(const PageSet &pages, std::uint32_t psm, std::uint32_t w, std::uint32_t h, std::uint32_t mxl, const std::uint32_t *lvtbp,
                              const std::uint32_t *lvtbw) {
    const Draws &D = *g;
    return pages_where(pages, psm, w, h, mxl, lvtbp, lvtbw, [&](std::uint32_t block) { return D.up_serial[block >> 5] != D.serial[block >> 5] || !D.up_have.test(block); });
}

PageSet not_uploaded_pages_in(const PageSet &pages, std::uint32_t psm, std::uint32_t bp, std::uint32_t bw, std::uint32_t x0, std::uint32_t y0, std::uint32_t x1, std::uint32_t y1) {
    const Draws &D = *g;
    PageSet out;
    std::uint32_t bkw, bkh;
    hwpages::block_dims(psm, bkw, bkh);
    for (std::uint32_t by = y0 / bkh; by <= y1 / bkh; ++by)
        for (std::uint32_t bx = x0 / bkw; bx <= x1 / bkw; ++bx) {
            std::uint32_t a, bytes, bits;
            pixel_bits(psm, bp, bw, bx * bkw, by * bkh, a, bytes, bits);
            const std::uint32_t block = (a >> 8) & 0x3FFFu, p = block >> 5;
            if (pages.test(p) && (D.up_serial[p] != D.serial[p] || !D.up_have.test(block))) out.set(p);
        }
    return out;
}

// A draw on the GPU wrote `pages` in `t`: they are its now, and every other target loses them. A tall view marks the blocks it wrote stale (#318): `box` if given, else the whole of
// `pages`; `no_stale`: it wrote nothing GS memory lacks (an upload loaded into it). A page that came to it from another target, which may have been newer than GS memory in any
// block, is stale whole; one nobody owned is GS memory's.
void drawn(Target &t, const PageSet &pages, const DrawnRect *box, bool no_stale) {
    Draws &D = *g;
    if (D.owed_all.intersects(pages)) owed_drawn(pages);
    if (t.tall)
        pages.each([&](std::uint32_t p) {
            if (D.owner[p] == &t) return;
            if (D.owner[p]) D.stale.set_run(p * 32u, 32);
            else D.stale.clear_run(p * 32u, 32);
        });
    std::uint64_t taken = 0;
    each_target([&](Target &u) {
        if (&u == &t) return;
        for (std::uint32_t i = 0; i < kPages / 64; ++i) {
            const std::uint64_t x = u.valid.w[i] & pages.w[i];
            taken += static_cast<std::uint64_t>(std::popcount(x));
            u.valid.w[i] &= ~x;
        }
    });
    D.totals.t_taken += taken;
    t.valid |= pages;
    pages.each([&](std::uint32_t p) {
        if (D.owner[p] != &t) D.copy[p] = 0;
        D.owner[p] = &t;
    });
    D.synced.remove(pages);
    bump_drawn(pages, box);
    if (t.tall && !no_stale) tall_drawn(pages, box);
    D.totals.t_draw_pages += pages.count();
    if (D.options.check_targets) {
        D.marked |= pages;
        D.marked_gpu |= pages;
        pages.each([&](std::uint32_t p) { D.expect[p] = &t; });
    }
}

// GS memory took a write the targets do not have (a host upload, a local copy, a draw left to the CPU renderer): the pages are GS memory's again and no target holds them.
// Returns how many valid target pages that invalidated.
std::uint64_t memory_write(const PageSet &pages, bool owed_done) {
    Draws &D = *g;
    // (#346) A write whose bits are not known settles the debts on its pages first; a transfer adds its bits to them (owed_write) and passes `owed_done`.
    if (!owed_done && D.owed_all.intersects(pages)) settle_owed(pages, "write of unknown bits");
    std::uint64_t lost = 0;
    each_target([&](Target &u) {
        for (std::uint32_t i = 0; i < kPages / 64; ++i) {
            const std::uint64_t x = u.valid.w[i] & pages.w[i];
            lost += static_cast<std::uint64_t>(std::popcount(x));
            u.valid.w[i] &= ~x;
        }
    });
    pages.each([&](std::uint32_t p) {
        D.owner[p] = nullptr;
        D.stale.clear_run(p * 32u, 32);
    });
    D.synced.remove(pages);
    bump(pages);
    D.totals.t_invalidated += lost;
    if (D.options.check_targets) {
        D.marked |= pages;
        D.marked_gpu.remove(pages);
    }
    return lost;
}

struct LoadArgs {
    float sx, sy;
    std::uint32_t ox, oy;
    std::uint32_t stride, pad;
};

struct ConvArgs {
    float sx, sy;
    std::uint32_t bp, bw, psm, same, hi, pad;  // hi: the MSL's Conv::hi (#101)
};

void convert_pages(Target &t, const PageSet &pages);

// A Z24 target does not keep GS memory's byte above its 24 bits (Depth32Float), which GT4 reads back through other formats (the Z buffer at page 0 as Z32, CT32 and CT16 in the
// race: 0x80 and 0x84 there). Its pages are read from GS memory as before #81 (current while the CPU renderer draws too), not from the target; counted.
bool keeps_no_high_byte(const Target *t) { return t && t->depth && t->psm == PSMZ24; }

// With the CPU rasteriser out of the game path (#97) GS memory holds a page a target owns only as of the last write-back. The pages of `pages` that a Z24 target owns and GS memory
// does not have are written back first (a GPU round trip, once: they are `synced` until a draw writes them again), so the CPU read that follows sees the Z the target drew and the
// byte above it that GS memory kept. A replay with the CPU rasteriser has them already.
// PS2_HW_STALE=1 (#97): a read of GS memory for pages a target owns and GS memory does not have (other than `self`, which loads them) is logged, the first 60 with their owner.
void check_stale(const PageSet &pages, const char *what, const Target *self) {
    static const bool on = std::getenv("PS2_HW_STALE") != nullptr;
    if (!on) return;
    Draws &D = *g;
    static int logged = 0;
    pages.each([&](std::uint32_t p) {
        const Target *o = D.owner[p];
        if (!o || o == self || D.synced.test(p)) return;
        ++D.totals.stale_reads;
        if (logged++ < 60)
            std::fprintf(stderr, "[hw] STALE read of page %u (%s): owned by a %s target bp %X bw %u psm %02X, frame %llu draw %llu\n", p, what, o->depth ? "depth" : "colour",
                         o->bp, o->bw, o->psm, static_cast<unsigned long long>(D.frame), static_cast<unsigned long long>(D.totals.draws));
    });
}

// `all` false: only the pages a Z24 target owns (the others a draw converts on the GPU). A texture that has one Z24 page is decoded whole from GS memory, so it takes all (#97).
void z24_to_memory(const PageSet &pages, bool all) {
    Draws &D = *g;
    if (!D.options.cpu_off) return;
    PageSet need;
    std::vector<const Target *> z24s;
    pages.each([&](std::uint32_t p) {
        const Target *o = D.owner[p];
        if (!o || !(all || keeps_no_high_byte(o)) || D.synced.test(p)) return;
        need.set(p);
        if (keeps_no_high_byte(o) && std::find(z24s.begin(), z24s.end(), o) == z24s.end()) z24s.push_back(o);
    });
    if (!need.any()) return;
    // The colour-tile loop and its like read a Z24 target's pages one draw at a time, hundreds a frame, and each write-back is a wait for the GPU: the target's other pages that
    // GS memory lacks come along (one wait; the Z buffer is not drawn again until the next scene).
    if (!z24s.empty())
        for (std::uint32_t p = 0; p < kPages; ++p)
            if (!D.synced.test(p) && std::find(z24s.begin(), z24s.end(), D.owner[p]) != z24s.end()) need.set(p);
    const bool own = !*D.why_read;
    if (own) D.why_read = "Z24 pages of a texture or palette";
    write_back(need, Back::Read);
    if (own) D.why_read = "";
}

// ---- Write-backs put off for host uploads (#346, Draws::Owed) ----

namespace {

// Adds the bits a GS memory write in `dpsm` over the rectangle sets to the debt's pages. False when the rectangle cannot be mapped block by block (it runs past the buffer width).
bool cover_bits(Draws::Owed &o, std::uint32_t dbp, std::uint32_t dbw, std::uint32_t dpsm, std::uint32_t dsax, std::uint32_t dsay, std::uint32_t rrw, std::uint32_t rrh) {
    if (!dbw || !rrw || !rrh || dsax + rrw > dbw * 64u || dsay + rrh > 2048u) return false;
    std::uint32_t bkw, bkh;
    hwpages::block_dims(dpsm, bkw, bkh);
    const std::uint32_t ux1 = dsax + rrw - 1, uy1 = dsay + rrh - 1;
    for (std::uint32_t by = dsay / bkh; by <= uy1 / bkh; ++by)
        for (std::uint32_t bx = dsax / bkw; bx <= ux1 / bkw; ++bx) {
            std::uint32_t a, bytes, bits;
            pixel_bits(dpsm, dbp, dbw, bx * bkw, by * bkh, a, bytes, bits);
            const std::uint32_t block = (a >> 8) & 0x3FFFu;
            const int s = o.slot[block >> 5];
            if (s < 0) continue;
            std::uint32_t *cv = o.cover.data() + static_cast<std::size_t>(s) * 2048u;
            const std::uint32_t x0 = std::max(dsax, bx * bkw), y0 = std::max(dsay, by * bkh), x1 = std::min(ux1, bx * bkw + bkw - 1), y1 = std::min(uy1, by * bkh + bkh - 1);
            if (x0 == bx * bkw && y0 == by * bkh && x1 == bx * bkw + bkw - 1 && y1 == by * bkh + bkh - 1) {
                std::fill_n(cv + (block & 31u) * 64u, 64, ~0u);  // a block is the same 256 bytes in every format
                continue;
            }
            for (std::uint32_t y = y0; y <= y1; ++y)
                for (std::uint32_t x = x0; x <= x1; ++x) {
                    pixel_bits(dpsm, dbp, dbw, x, y, a, bytes, bits);
                    cv[(a >> 2) & 2047u] |= bits << ((a & 3u) * 8u);
                }
        }
    return true;
}

// The owners whose write-back can be put off: CT32 and CT24 colour targets, and (#358) CT16 and Z24 ones, whose pages GT4's races reuse for textures and palettes.
bool owable(const Target &t) { return t.depth ? t.psm == PSMZ24 : t.psm == PSMCT32 || t.psm == PSMCT24 || t.psm == PSMCT16; }

void owed_union() {
    Draws &D = *g;
    D.owed_all = PageSet{};
    for (const Draws::Owed &o : D.owed)
        if (o.live) D.owed_all |= o.pages;
}

// The debt is over. Its buffer stays with the slot: a later copy into it is recorded after this one, and the CPU reads it only after waiting for its own copy.
void release(Draws::Owed &o) {
    o.pages.each([&](std::uint32_t p) { o.slot[p] = -1; });
    o.pages = PageSet{};
    o.live = false;
    o.tex = nil;
    owed_union();
}

// GS memory takes the owed bits of every page of the debt from the copy, after waiting for the command buffer that holds it (when it is the open one, what is recorded is
// committed first). Without a wait (`no_wait`) a copy not yet done leaves the debt as it is. Returns whether it was settled. `who` asked for it: PS2_HW_STALE's log.
bool settle_one(Draws::Owed &o, const char *who, bool no_wait = false) {
    Draws &D = *g;
    Totals &T = D.totals;
    id<MTLCommandBuffer> cb = nil;
    if (D.rec_cb && o.seq == D.cb_seq) {
        if (no_wait) return false;
        submit(false);
    }
    for (const auto &r : D.recent)
        if (r.first == o.seq) {
            cb = r.second;
            break;
        }
    double ms = 0.0;
    if (cb && cb.status < MTLCommandBufferStatusCompleted) {
        if (no_wait) return false;
        ms = block_on(cb, meters::Wait::Settle, who);
        T.b_ns += static_cast<std::uint64_t>(ms * 1e6);
        g_readbacks.fetch_add(1, std::memory_order_relaxed);
    }
    static const bool log = std::getenv("PS2_HW_STALE") != nullptr;
    if (log && !no_wait) {
        std::string list;
        o.pages.each([&](std::uint32_t p) {
            if (list.size() < 90) list += " " + std::to_string(p);
        });
        std::fprintf(stderr, "[hw] settle for a CPU read, frame %llu draw %llu: %u pages%s (%s), owed by a %s target bp %X bw %u psm %02X, waited %.2f ms\n",
                     static_cast<unsigned long long>(D.frame), static_cast<unsigned long long>(T.draws), o.pages.count(), list.c_str(), who, o.depth ? "depth" : "colour", o.bp,
                     o.bw, o.psm, ms);
    }
    const std::uint8_t *base = static_cast<const std::uint8_t *>(o.buf.contents);
    // Written as write_back writes them: a CT32 or CT24 owner's texel is GS memory's whole word; a Z24 one's leaves the byte above its 24 bits, which GS memory has.
    const std::uint32_t psm = o.psm == PSMCT24 ? PSMCT32 : o.psm, bits = psm == PSMCT32 ? ~0u : psm == PSMCT16 ? 0xFFFFu : 0xFFFFFFu;
    for (const Draws::Owed::Piece &c : o.pieces) {
        const int s = o.slot[c.page];
        if (s < 0) continue;  // ended by a draw since
        const std::uint32_t *cv = o.cover.data() + static_cast<std::size_t>(s) * 2048u;
        const std::uint32_t *src = reinterpret_cast<const std::uint32_t *>(base + c.at);
        for (std::uint32_t y = c.y0; y <= c.y1; ++y) {
            const std::uint32_t *row = src + static_cast<std::size_t>(back_at(y, o.sy, o.th) - c.Y0) * c.W;
            for (std::uint32_t x = c.x0; x <= c.x1; ++x) {
                // The uploads' bits of this pixel, shifted down to its own (a CT16 pixel is half a word).
                const std::uint32_t a = pixel_address(o.psm, o.bp, o.bw, x, y), m = cv[(a >> 2) & 2047u] >> ((a & 3u) * 8u) | ~bits;
                if (m == ~0u) continue;
                const std::uint32_t mem = read_pixel(psm, o.bp, o.bw, x, y), val = memory_value(o.depth, o.psm, row[back_at(x, o.sx, o.tw) - c.X0]);
                write_pixel(psm, o.bp, o.bw, x, y, (mem & m) | (val & ~m));
            }
        }
    }
    bump(o.pages);
    ++T.b_owed_settled;
    release(o);
    return true;
}

}  // namespace

// At TRXDIR of a host upload, before its pixels reach GS memory: the pages of `partial` (written in part) that one target owns (owable), newer than GS memory, are
// copied from it on the GPU instead of written back with a wait. Returns the pages taken; the caller writes the rest back and gives them all to GS memory (memory_write).
PageSet owe_pages(const PageSet &partial, std::uint32_t dbp, std::uint32_t dbw, std::uint32_t dpsm, std::uint32_t dsax, std::uint32_t dsay, std::uint32_t rrw, std::uint32_t rrh) {
    Draws &D = *g;
    if (!D.options.cpu_off || D.options.check || D.options.check_targets || !D.load_keep_pso || !D.load_keep_pso_d) return {};
    if (!dbw || !rrw || !rrh || dsax + rrw > dbw * 64u || dsay + rrh > 2048u) return {};
    Target *t = nullptr;
    PageSet mine;
    partial.each([&](std::uint32_t p) {
        Target *o = D.owner[p];
        if (!o || D.synced.test(p) || o->tall || !o->tex || !owable(*o)) return;
        if (!t) t = o;
        if (o == t) mine.set(p);
    });
    if (!t) return {};
    Draws::Owed *o = nullptr;
    for (Draws::Owed &k : D.owed)
        if (!k.live) {
            o = &k;
            break;
        }
    if (!o) return {};
    const double sx = D.options.scale_x, sy = D.options.scale_y;
    std::uint32_t pw, ph;
    page_dims(t->psm, pw, ph);
    const std::uint32_t pr = hwpages::per_row(t->bw, pw), tw = static_cast<std::uint32_t>(t->tex.width), th = static_cast<std::uint32_t>(t->tex.height);
    o->pieces.clear();
    std::size_t bytes = 0;
    PageSet got;
    hwpages::each_logical(t->psm, t->bw, t->bp, 0, 0, t->w1 - 1, t->h1 - 1, [&](std::uint32_t logical, std::uint32_t p) {
        if (!mine.test(p) || got.test(p)) return;
        Draws::Owed::Piece c{};
        c.x0 = (logical % pr) * pw, c.y0 = (logical / pr) * ph;
        c.x1 = std::min(c.x0 + pw, t->w1) - 1, c.y1 = std::min(c.y0 + ph, t->h1) - 1;
        c.X0 = back_at(c.x0, sx, tw), c.Y0 = back_at(c.y0, sy, th);
        c.W = back_at(c.x1, sx, tw) - c.X0 + 1, c.H = back_at(c.y1, sy, th) - c.Y0 + 1;
        c.page = p, c.at = bytes;
        bytes += static_cast<std::size_t>(c.W) * c.H * 4;
        o->pieces.push_back(c);
        got.set(p);
    });
    if (!got.any()) return {};
    id<MTLBuffer> buf = scratch(o->buf, bytes);
    id<MTLBlitCommandEncoder> blit = blit_enc("owed pages (#346)");
    for (const Draws::Owed::Piece &c : o->pieces)
        [blit copyFromTexture:t->tex sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(c.X0, c.Y0, 0) sourceSize:MTLSizeMake(c.W, c.H, 1) toBuffer:buf destinationOffset:c.at
              destinationBytesPerRow:c.W * 4
            destinationBytesPerImage:static_cast<NSUInteger>(c.W) * c.H * 4];
    o->live = true;
    o->tid = t->id, o->depth = t->depth, o->tex = t->tex, o->bp = t->bp, o->bw = t->bw, o->psm = t->psm, o->kind = src_kind(*t), o->tw = tw, o->th = th, o->sx = sx, o->sy = sy;
    o->seq = D.cb_seq;
    o->pages = got;
    std::int16_t k = 0;
    got.each([&](std::uint32_t p) { o->slot[p] = k++; });
    o->cover.assign(static_cast<std::size_t>(k) * 2048u, 0u);
    cover_bits(*o, dbp, dbw, dpsm, dsax, dsay, rrw, rrh);
    owed_union();
    ++D.totals.b_owed, D.totals.b_owed_pages += got.count();
    return got;
}

// A transfer about to write `dst` in GS memory: the debts on its pages take the bits it writes (those are GS memory's from here on). One whose rectangle cannot be mapped is settled.
void owed_write(const PageSet &dst, std::uint32_t dbp, std::uint32_t dbw, std::uint32_t dpsm, std::uint32_t dsax, std::uint32_t dsay, std::uint32_t rrw, std::uint32_t rrh) {
    Draws &D = *g;
    if (!D.owed_all.intersects(dst)) return;
    for (Draws::Owed &o : D.owed)
        if (o.live && o.pages.intersects(dst) && !cover_bits(o, dbp, dbw, dpsm, dsax, dsay, rrw, rrh)) settle_one(o, "transfer over it, not mapped");
}

// Before GS memory's `pages` are read: the debts on them are settled.
void settle_owed(const PageSet &pages, const char *who) {
    Draws &D = *g;
    if (!D.owed_all.intersects(pages)) return;
    for (Draws::Owed &o : D.owed)
        if (o.live && o.pages.intersects(pages)) settle_one(o, who);
}

// The debt that owes every bit of the CLUT entry at byte address `a`, when its owner's texture can be read for them (not a Z24 one, which has no byte above its 24 bits).
const Draws::Owed *owed_entry(std::uint32_t a, std::uint32_t bytes) {
    const std::uint32_t p = (a >> 13) % kPages, m = (bytes == 4 ? ~0u : 0xFFFFu) << ((a & 3u) * 8u);
    for (const Draws::Owed &o : g->owed)
        if (o.live && o.slot[p] >= 0) return !o.depth && !(o.cover[static_cast<std::size_t>(o.slot[p]) * 2048u + ((a >> 2) & 2047u)] & m) ? &o : nullptr;
    return nullptr;
}

// Before CLUT entries (`bytes` each, at the byte addresses `a`) are read from GS memory: a debt is settled only when an entry on a page no target holds is not all bits a
// transfer wrote since (GT4 uploads the background's palette into the pages its upload owes). `pointers`: nor for an entry the caller can point into the owner's texture.
void settle_owed_entries(const std::uint32_t *a, std::uint32_t n, std::uint32_t bytes, const char *who, bool pointers) {
    Draws &D = *g;
    if (!D.owed_all.any()) return;
    const std::uint32_t want = bytes == 4 ? ~0u : bytes == 2 ? 0xFFFFu : 0xFFu;
    for (std::uint32_t i = 0; i < n; ++i) {
        const std::uint32_t p = (a[i] >> 13) % kPages;
        if (!D.owed_all.test(p) || D.owner[p]) continue;
        for (Draws::Owed &o : D.owed) {
            if (!o.live || o.slot[p] < 0) continue;
            const std::uint32_t m = want << ((a[i] & 3u) * 8u);
            if ((o.cover[static_cast<std::size_t>(o.slot[p]) * 2048u + ((a[i] >> 2) & 2047u)] & m) != m && !(pointers && owed_entry(a[i], bytes))) settle_one(o, who);
            break;
        }
    }
}

// Before GS memory's texels of a rectangle (in `psm` at `bp`, `bw`) are read: the debts whose owed bits it reaches are settled. Block by block: one the rectangle takes whole by
// its 64 cover words, one it takes in part texel by texel.
void settle_owed_rect(std::uint32_t psm, std::uint32_t bp, std::uint32_t bw, std::uint32_t x0, std::uint32_t y0, std::uint32_t x1, std::uint32_t y1) {
    Draws &D = *g;
    if (!D.owed_all.any() || x1 < x0 || y1 < y0) return;
    std::uint32_t bkw, bkh;
    hwpages::block_dims(psm, bkw, bkh);
    for (std::uint32_t by = y0 / bkh; by <= y1 / bkh; ++by)
        for (std::uint32_t bx = x0 / bkw; bx <= x1 / bkw; ++bx) {
            std::uint32_t a, bytes, bits;
            pixel_bits(psm, bp, bw, bx * bkw, by * bkh, a, bytes, bits);
            const std::uint32_t block = (a >> 8) & 0x3FFFu, p = block >> 5;
            if (!D.owed_all.test(p)) continue;
            Draws::Owed *o = nullptr;
            for (Draws::Owed &k : D.owed)
                if (k.live && k.slot[p] >= 0) {
                    o = &k;
                    break;
                }
            if (!o) continue;
            const std::uint32_t *cv = o->cover.data() + static_cast<std::size_t>(o->slot[p]) * 2048u;
            const std::uint32_t cx0 = std::max(x0, bx * bkw), cy0 = std::max(y0, by * bkh), cx1 = std::min(x1, bx * bkw + bkw - 1), cy1 = std::min(y1, by * bkh + bkh - 1);
            bool owed = false;
            if (cx0 == bx * bkw && cy0 == by * bkh && cx1 == bx * bkw + bkw - 1 && cy1 == by * bkh + bkh - 1)
                owed = !std::all_of(cv + (block & 31u) * 64u, cv + (block & 31u) * 64u + 64, [](std::uint32_t w) { return w == ~0u; });
            else
                for (std::uint32_t y = cy0; y <= cy1 && !owed; ++y)
                    for (std::uint32_t x = cx0; x <= cx1 && !owed; ++x) {
                        pixel_bits(psm, bp, bw, x, y, a, bytes, bits);
                        const std::uint32_t m = bits << ((a & 3u) * 8u);
                        owed = (cv[(a >> 2) & 2047u] & m) != m;
                    }
            if (owed) settle_one(*o, "texture decode");
        }
}

// At vblank: the debts whose copy is done are settled (no wait), so GS memory is whole again a frame or two after an upload whose pages no draw took back.
void settle_owed_done() {
    Draws &D = *g;
    if (!D.owed_all.any()) return;
    for (Draws::Owed &o : D.owed)
        if (o.live) settle_one(o, "vblank", true);
}

// The debts on `pages` end without their bits; with `z24`, only those of an owner of 24-bit pixels.
static void drop_owed(const PageSet &pages, bool z24) {
    Draws &D = *g;
    for (Draws::Owed &o : D.owed) {
        if (!o.live || !o.pages.intersects(pages) || (z24 && !o.depth && o.psm != PSMCT24)) continue;
        const PageSet x = o.pages & pages;
        x.each([&](std::uint32_t p) { o.slot[p] = -1; });
        o.pages.remove(x);
        D.totals.b_owed_dropped += x.count();
        if (!o.pages.any()) release(o);
    }
    owed_union();
}

// A draw wrote `pages`: what it drew is the newest there, and its target holds the rest of each page (it loaded them first, keeping the owner's pixels where they were owed).
void owed_drawn(const PageSet &pages) { drop_owed(pages, false); }

// A draw about to be recorded writes every pixel of `pages` in its target, so their owed bits are not needed (#358). `z24`: it writes 24 bits of each word, and GS memory keeps
// the byte above them. A Z24 owner's debt leaves that byte current there; a CT24 one's draws never wrote it, and it goes the way convert_pages has it go when a Z24 target takes a
// page a colour target owns (#409). Any other is settled by the load that follows.
void owed_overwritten(const PageSet &pages, bool z24) {
    if (g->owed_all.intersects(pages)) drop_owed(pages, z24);
}

// Memory replaced (a state load): the debts are void.
void owed_forget() {
    Draws &D = *g;
    for (Draws::Owed &o : D.owed)
        if (o.live) release(o);
}

// Pages owed by `o` that another target `t` is about to load: the owner's texture still has the bits GS memory lacks, so the pages are converted from it on the GPU as if it owned
// them, and the uploads' bits then go over them: in a colour target by load_rects's `keep`; in a Z24 one, which has no framebuffer fetch, as the rectangles of the pixels the
// uploads wrote whole (`over`). False when that cannot be done (a depth owner, 16-bit or Z32 pixels in `t`, a pixel written in part, work deferred for the colour-tile loop): the
// debt is settled. (#409) The demo race the menu starts shows a 640 x 224 buffer at 0x2FC0 and keeps its lights' 128 x 64 colour and Z targets in the same pages, after uploads
// into them: a wait of 12 ms a frame.
static bool from_owner(Target &t, const Draws::Owed &o, const PageSet &pages, std::vector<PixRect> &over) {
    Draws &D = *g;
    const bool z24 = t.depth && t.psm == PSMZ24;
    if (o.depth || !(z24 || (!t.depth && (t.psm == PSMCT32 || t.psm == PSMCT24))) || t.tall || D.defer_ctx || D.hint_atlas) return false;
    Target *owner = nullptr;
    each_target([&](Target &x) {
        if (x.id == o.tid && x.tex == o.tex) owner = &x;
    });
    if (!owner || owner == &t) return false;
    if (z24) {
        std::uint32_t pw, ph;
        page_dims(t.psm, pw, ph);
        const std::uint32_t pr = hwpages::per_row(t.bw, pw);
        const std::size_t had = over.size();
        bool whole = true;
        hwpages::each_logical(t.psm, t.bw, t.bp, 0, 0, t.w1 - 1, t.h1 - 1, [&](std::uint32_t logical, std::uint32_t p) {
            if (!pages.test(p) || !whole) return;
            const std::uint32_t *cv = o.cover.data() + static_cast<std::size_t>(o.slot[p]) * 2048u;
            const std::uint32_t x0 = (logical % pr) * pw, y0 = (logical / pr) * ph, x1 = std::min(x0 + pw, t.w1), y1 = std::min(y0 + ph, t.h1);
            const std::size_t first = over.size();
            for (std::uint32_t y = y0; y < y1; ++y)
                for (std::uint32_t x = x0; x < x1;) {
                    const auto written = [&](std::uint32_t at) { return cv[(pixel_address(t.psm, t.bp, t.bw, at, y) >> 2) & 2047u] & 0xFFFFFFu; };
                    const std::uint32_t w = written(x), from = x;
                    if (w != 0 && w != 0xFFFFFFu) {
                        whole = false;
                        return;
                    }
                    while (x < x1 && written(x) == w) ++x;
                    if (!w) continue;
                    // The row's run extends the rectangle above it with the same columns.
                    const auto up = std::find_if(over.begin() + static_cast<std::ptrdiff_t>(first), over.end(),
                                                 [&](const PixRect &k) { return k.x0 == from && k.x1 == x - 1 && k.y1 + 1 == y; });
                    if (up != over.end()) up->y1 = y;
                    else over.push_back({from, y, x - 1, y});
                }
        });
        if (!whole) {
            over.resize(had);
            return false;
        }
    }
    pages.each([&](std::uint32_t p) { D.owner[p] = owner; });
    // Recorded now, in a pass of its own: a conversion held for the draw being prepared would come after the load.
    const id<MTLTexture> color = D.hint_color, depth = D.hint_depth;
    D.hint_color = nil, D.hint_depth = nil;
    convert_pages(t, pages);
    D.hint_color = color, D.hint_depth = depth;
    pages.each([&](std::uint32_t p) { D.owner[p] = nullptr; });
    return true;
}

// Loads `want` (pages of `t` it does not hold) from GS memory into its texture at the scale: their pixels are decoded at 1x the way a checked draw stages them (frame_rgba, Z as
// the depth attachment holds it) into a staging texture, and one pass draws each page under its own scissor, every target pixel reading the GS pixel it belongs to.
// `count` false: a checked run's reseed (seed), not the table's load.
void load_pages(Target &t, const PageSet &all, bool count) {
    Draws &D = *g;
    before_write(t, all);
    // Pages another target owns are converted from it on the GPU (#81); GS memory's are loaded from it.
    PageSet want, other;
    all.each([&](std::uint32_t p) {
        const Target *o = D.owner[p];
        // A Z24 owner's pages go across on the GPU too: into a Z24 destination as they are (#99), into one that keeps the byte above its 24 bits with GS memory's (#101).
        (o && o != &t ? other : want).set(p);
    });
    if (other.any()) convert_pages(t, other);
    if (!want.any()) return;
    // (#346) Pages GS memory owes bits to: the target that owned them (the same texture) loads them keeping its own pixels for those bits; another one takes the owner's
    // pixels first (from_owner); any other needs them settled, and so does a CT16 or Z24 owner's own load (#358): a depth attachment has no framebuffer fetch, and the bits of a CT16 pixel are not those of its RGBA8 texel.
    PageSet keep, converted;  // converted: `rects` has what is left of them to load
    std::vector<PixRect> rects, kept;
    if (D.owed_all.intersects(want))
        for (Draws::Owed &o : D.owed) {
            if (!o.live || !o.pages.intersects(want)) continue;
            if (!t.depth && t.psm != PSMCT16 && o.tid == t.id && o.tex == t.tex) keep |= want & o.pages;
            else if (const PageSet from = want & o.pages; from_owner(t, o, from, rects)) (t.depth ? converted : keep) |= from;
            else settle_one(o, "load into another target");
        }
    {
        // The destination is named only for PS2_HW_STALE's log (the waits report cuts the reason at " into "): no string is formatted per load otherwise (#100).
        static const bool stale_log = std::getenv("PS2_HW_STALE") != nullptr;
        char why[96] = "Z24 pages for a load";
        if (stale_log) std::snprintf(why, sizeof why, "Z24 pages for a load into %s bp %X psm %02X", t.depth ? "depth" : "colour", t.bp, t.psm);
        g->why_read = why;
        z24_to_memory(want);
        g->why_read = "";
    }
    check_stale(want, "page load", &t);
    if (!D.deferred.empty() || D.atlas.dirty.any()) {
        // Pages loaded from GS memory are written now: not over pages that waiting work reads or writes, nor the scratch the atlas holds.
        if (pages_hit(D.def_w, want) || pages_hit(D.def_r, want) || pages_hit(D.def_cw, want) || want.intersects(D.atlas.dirty)) settle("load");
    }
    const int kind = !t.depth ? 0 : t.psm == PSMZ32 ? 1 : 2;
    std::uint32_t pw, ph;
    page_dims(t.psm, pw, ph);
    const std::uint32_t pr = hwpages::per_row(t.bw, pw);
    hwpages::each_logical(t.psm, t.bw, t.bp, 0, 0, t.w1 - 1, t.h1 - 1, [&](std::uint32_t logical, std::uint32_t p) {
        if (!want.test(p) || converted.test(p)) return;
        const std::uint32_t x0 = (logical % pr) * pw, y0 = (logical / pr) * ph;
        const PixRect r{x0, y0, std::min(x0 + pw, t.w1) - 1, std::min(y0 + ph, t.h1) - 1};
        (keep.test(p) ? kept : rects).push_back(r);
    });
    if (!kept.empty()) {
        load_rects(t, kept.data(), kept.size(), D.hint_depth, D.hint_color, true);
        D.totals.b_owed_kept += kept.size();
    }
    if (rects.empty()) {
        if (!kept.empty() && count) ++D.totals.t_loads, D.totals.t_loaded += kept.size();
        return;
    }
    if (kind == 1 && D.defer_z && D.load_pso_zi && D.load_cs && D.hint_color && !D.hint_atlas) {
        // A strip of the colour-tile loop (#90): its work waits for the pass over its target, so its Z pages are written there too, at settle(), instead of ending the pass now. The
        // pixels are decoded now (GS memory is current now) into a buffer of their own, rectangle after rectangle, and go into the arena when the work is recorded.
        struct ZR {
            std::uint32_t gx, gy, gw, off, X0, Y0, W, H;
        };
        auto data = std::make_shared<std::vector<std::uint32_t>>();
        auto zr = std::make_shared<std::vector<ZR>>();
        const double dsx = D.options.scale_x, dsy = D.options.scale_y;
        const std::uint32_t dzmax = z_max(t.psm);
        for (const PixRect &r : rects) {
            const auto lo = [](std::uint32_t v, double s) { return static_cast<std::uint32_t>(std::max(0.0, std::ceil(v * s - 0.5))); };
            const std::uint32_t X0 = lo(r.x0, dsx), Y0 = lo(r.y0, dsy);
            const std::uint32_t X1 = std::min<std::uint32_t>(lo(r.x1 + 1, dsx), static_cast<std::uint32_t>(t.tex.width)),
                                Y1 = std::min<std::uint32_t>(lo(r.y1 + 1, dsy), static_cast<std::uint32_t>(t.tex.height));
            if (X1 <= X0 || Y1 <= Y0) continue;
            const std::uint32_t gw = r.x1 - r.x0 + 1;
            zr->push_back({r.x0, r.y0, gw, static_cast<std::uint32_t>(data->size()), X0, Y0, X1 - X0, Y1 - Y0});
            for (std::uint32_t y = r.y0; y <= r.y1; ++y)
                for (std::uint32_t x = r.x0; x <= r.x1; ++x) data->push_back(read_pixel(t.psm, t.bp, t.bw, x, y) & dzmax);
        }
        want.each([&](std::uint32_t p) { D.def_w.set_run(p * 32u, 32); });  // whoever reads or writes these Z pages before the strips are recorded settles first
        id<MTLTexture> ttex = t.tex, colour = D.hint_color;
        D.deferred.push_back([data, zr, ttex, colour] {
            Draws &D = *g;
            @autoreleasepool {
                const std::size_t words = data->size();
                const Staged st = stage_alloc(words * 4);  // may submit: nothing is open yet
                std::memcpy(st.ptr, data->data(), words * 4);
                const double sx = D.options.scale_x, sy = D.options.scale_y;
                const std::uint32_t cw = static_cast<std::uint32_t>(colour.width), ch = static_cast<std::uint32_t>(colour.height);
                id<MTLRenderCommandEncoder> enc = nil;
                std::vector<const ZR *> outside;
                for (const ZR &z : *zr) {
                    if (z.X0 + z.W > cw || z.Y0 + z.H > ch) {
                        outside.push_back(&z);
                        continue;
                    }
                    if (!enc) {
                        enc = draw_enc(colour, nil, "Z strips");
                        [enc setViewport:MTLViewport{0.0, 0.0, double(cw), double(ch), 0.0, 1.0}];
                        [enc setDepthClipMode:MTLDepthClipModeClamp];
                        [enc setRenderPipelineState:D.load_pso_zi];
                        [enc setFragmentTexture:ttex atIndex:0];
                        wrote(ttex);  // written by the shader (#105)
                    }
                    const LoadArgs args{static_cast<float>(sx), static_cast<float>(sy), z.gx, z.gy, z.gw, 0};
                    [enc setFragmentBytes:&args length:sizeof args atIndex:0];
                    [enc setFragmentBuffer:st.buf offset:st.off + static_cast<std::size_t>(z.off) * 4 atIndex:1];
                    [enc setScissorRect:MTLScissorRect{z.X0, z.Y0, z.W, z.H}];
                    [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
                    ++D.totals.z_inpass;
                }
                // The rectangles no pass of the strips can reach (copies of a page elsewhere in the target) are written at the end of this settle, all in one compute encoder.
                if (!outside.empty()) {
                    std::vector<ZR> out;
                    for (const ZR *z : outside) out.push_back(*z);
                    D.tail.push_back([data, out, ttex] {
                        Draws &D = *g;
                        @autoreleasepool {
                            const Staged st = stage_alloc(data->size() * 4);
                            std::memcpy(st.ptr, data->data(), data->size() * 4);
                            const double sx = D.options.scale_x, sy = D.options.scale_y;
                            id<MTLComputeCommandEncoder> ce = comp_enc();
                            [ce setComputePipelineState:D.load_cs];
                            [ce setTexture:ttex atIndex:0];
                            wrote(ttex);
                            for (const ZR &z : out) {
                                const LoadArgs args{static_cast<float>(sx), static_cast<float>(sy), z.gx, z.gy, z.gw, 0};
                                [ce setBytes:&args length:sizeof args atIndex:0];
                                [ce setBuffer:st.buf offset:st.off + static_cast<std::size_t>(z.off) * 4 atIndex:1];
                                const std::uint32_t rect[4] = {z.X0, z.Y0, z.W, z.H};
                                [ce setBytes:rect length:sizeof rect atIndex:2];
                                [ce dispatchThreads:MTLSizeMake(z.W, z.H, 1) threadsPerThreadgroup:MTLSizeMake(16, 16, 1)];
                                ++D.totals.z_compute;
                            }
                        }
                    });
                }
            }
        });
        if (count) ++D.totals.t_loads, D.totals.t_loaded += want.count();
        return;
    }
    load_rects(t, rects.data(), rects.size(), D.hint_depth, D.hint_color);
    if (!count) return;
    ++D.totals.t_loads;
    D.totals.t_loaded += want.count();
}

// Loads the GS pixel rectangles `rects` of `t` (within its w1 x h1) from GS memory into its texture at the scale: each is decoded at 1x the way a checked draw stages it
// (frame_rgba, Z as the depth attachment holds it) into the staging arena, one after the other, and drawn under its own scissor, every target pixel reading the GS pixel it
// belongs to. A colour target's rectangles join the draw pass on it whose depth attachment is `with_depth`; a depth target's join the pass on `with_color` when `with_depth` is
// the target itself; otherwise they are a pass of their own (Z32: a compute dispatch, #92).
// `keep` (#346, a colour target, one page per rectangle): the pages are owed bits (Draws::Owed), which stay as the target has them; a second staged word per pixel marks them.
void load_rects(Target &t, const PixRect *rects, std::size_t n, id<MTLTexture> with_depth, id<MTLTexture> with_color, bool keep) {
    Draws &D = *g;
    std::size_t words = 0;
    for (std::size_t i = 0; i < n; ++i) words += static_cast<std::size_t>(rects[i].x1 - rects[i].x0 + 1) * (rects[i].y1 - rects[i].y0 + 1);
    if (!words) return;
    const int kind = !t.depth ? 0 : t.psm == PSMZ32 ? 1 : 2;
    keep = keep && kind == 0;
    const Staged load = stage_alloc(words * 4 * (keep ? 2 : 1));
    std::uint32_t *dst = reinterpret_cast<std::uint32_t *>(load.ptr);
    std::uint32_t *kdst = keep ? dst + words : nullptr;
    const std::uint32_t zmax = z_max(t.psm);
    const double zdiv = z_div(t.psm);
    for (std::size_t i = 0; i < n; ++i) {
        const PixRect &r = rects[i];
        if (keep) {
            // The debt's cover of this rectangle's page: the bits GS memory has; the others are kept.
            const std::uint32_t page = (pixel_address(t.psm, t.bp, t.bw, r.x0, r.y0) >> 13) % kPages;
            const std::uint32_t *cv = nullptr;
            for (const Draws::Owed &o : D.owed)
                if (o.live && o.slot[page] >= 0) cv = o.cover.data() + static_cast<std::size_t>(o.slot[page]) * 2048u;
            for (std::uint32_t y = r.y0; y <= r.y1; ++y)
                for (std::uint32_t x = r.x0; x <= r.x1; ++x) *kdst++ = cv ? ~cv[(pixel_address(t.psm, t.bp, t.bw, x, y) >> 2) & 2047u] : 0u;
        }
        for (std::uint32_t y = r.y0; y <= r.y1; ++y)
            for (std::uint32_t x = r.x0; x <= r.x1; ++x) {
                std::uint32_t v;
                if (kind == 0) v = target_rgba(t.psm, t.bp, t.bw, x, y);
                else {
                    const std::uint32_t z = read_pixel(t.psm, t.bp, t.bw, x, y) & zmax;
                    if (kind == 1) v = z;
                    else {
                        const float f = static_cast<float>(z / zdiv);
                        std::memcpy(&v, &f, 4);
                    }
                }
                *dst++ = v;
            }
    }
    const double sx = D.options.scale_x, sy = D.options.scale_y;
    const std::uint32_t tw = static_cast<std::uint32_t>(t.tex.width), th = static_cast<std::uint32_t>(t.tex.height);
    // Target pixel X belongs to GS pixel floor((X + 0.5) / scale): the target pixels of GS pixels [x0, x1] are [lo(x0), lo(x1 + 1)).
    const auto lo = [](std::uint32_t v, double s) { return static_cast<std::uint32_t>(std::max(0.0, std::ceil(v * s - 0.5))); };
    if (kind == 1 && D.load_cs) {
        D.totals.z_compute += n;
        id<MTLComputeCommandEncoder> ce = comp_enc();
        [ce setComputePipelineState:D.load_cs];
        [ce setTexture:t.tex atIndex:0];
        wrote(t.tex);
        std::size_t off = 0;
        for (std::size_t i = 0; i < n; ++i) {
            const PixRect &r = rects[i];
            const std::uint32_t gw = r.x1 - r.x0 + 1, at = static_cast<std::uint32_t>(off);
            off += static_cast<std::size_t>(gw) * (r.y1 - r.y0 + 1);
            const std::uint32_t X0 = lo(r.x0, sx), Y0 = lo(r.y0, sy), X1 = std::min(lo(r.x1 + 1, sx), tw), Y1 = std::min(lo(r.y1 + 1, sy), th);
            if (X1 <= X0 || Y1 <= Y0) continue;
            const LoadArgs args{static_cast<float>(sx), static_cast<float>(sy), r.x0, r.y0, gw, 0};
            [ce setBytes:&args length:sizeof args atIndex:0];
            [ce setBuffer:load.buf offset:load.off + static_cast<std::size_t>(at) * 4 atIndex:1];
            const std::uint32_t rect[4] = {X0, Y0, X1 - X0, Y1 - Y0};
            [ce setBytes:rect length:sizeof rect atIndex:2];
            [ce dispatchThreads:MTLSizeMake(X1 - X0, Y1 - Y0, 1) threadsPerThreadgroup:MTLSizeMake(16, 16, 1)];
        }
        return;
    }
    // A colour target's loads join the draw pass that follows them (same attachments); the others are passes of their own.
    id<MTLRenderCommandEncoder> enc;
    id<MTLRenderPipelineState> pso = keep ? D.load_keep_pso : D.load_pso[kind];
    std::uint32_t vw = tw, vh = th;  // the viewport: the pass's area
    if (kind == 0) {
        // A depth buffer smaller than the target would cut the pass's area to its size, and the rectangles below it would be lost: GT4's 640x2048 views, loaded at 640 x 448 draws
        // (#318: the palette's pages at the view's bottom stayed zero).
        if (with_depth && (with_depth.width < tw || with_depth.height < th)) with_depth = nil;
        enc = draw_enc(t.tex, with_depth, "pages");
        if (with_depth) pso = keep ? D.load_keep_pso_d : D.load_pso_d, [enc setDepthStencilState:depth_state(MTLCompareFunctionAlways, false)];
    } else if (kind == 2 && with_depth == t.tex && with_color) {
        enc = draw_enc(with_color, t.tex, "pages");  // the draw's own depth target: its pass has both attachments
        pso = D.load_pso_z;
    } else {
        @autoreleasepool {
            MTLRenderPassDescriptor *pass = [MTLRenderPassDescriptor renderPassDescriptor];
            if (kind == 2) {
                pass.depthAttachment.texture = t.tex;
                pass.depthAttachment.loadAction = MTLLoadActionLoad;
                pass.depthAttachment.storeAction = MTLStoreActionStore;
            } else {
                pass.colorAttachments[0].texture = t.tex;
                pass.colorAttachments[0].loadAction = MTLLoadActionLoad;
                pass.colorAttachments[0].storeAction = MTLStoreActionStore;
            }
            // A pass of its own covers only up to the rectangles' far corner, so it loads and stores those tiles, not the whole target (#314: a 32x16 upload into
            // GT4's 640x2048 view was a pass over its 2080x6656 texture at 3.25x, +0.9 ms of GPU per frame).
            std::uint32_t rw = 0, rh = 0;
            for (std::size_t i = 0; i < n; ++i) rw = std::max(rw, std::min(lo(rects[i].x1 + 1, sx), tw)), rh = std::max(rh, std::min(lo(rects[i].y1 + 1, sy), th));
            if (!rw || !rh) return;
            pass.renderTargetWidth = rw, pass.renderTargetHeight = rh;
            enc = pass_enc(pass, @"Pages from GS memory");
            vw = rw, vh = rh;
        }
    }
    [enc setViewport:MTLViewport{0.0, 0.0, double(vw), double(vh), 0.0, 1.0}];
    [enc setDepthClipMode:MTLDepthClipModeClamp];
    [enc setRenderPipelineState:pso];
    if (kind == 2) [enc setDepthStencilState:depth_state(MTLCompareFunctionAlways, true)];
    std::size_t off = 0;
    for (std::size_t i = 0; i < n; ++i) {
        const PixRect &r = rects[i];
        const std::uint32_t gw = r.x1 - r.x0 + 1, at = static_cast<std::uint32_t>(off);
        off += static_cast<std::size_t>(gw) * (r.y1 - r.y0 + 1);
        const std::uint32_t X0 = lo(r.x0, sx), Y0 = lo(r.y0, sy), X1 = std::min(lo(r.x1 + 1, sx), tw), Y1 = std::min(lo(r.y1 + 1, sy), th);
        if (X1 <= X0 || Y1 <= Y0) continue;
        const LoadArgs args{static_cast<float>(sx), static_cast<float>(sy), r.x0, r.y0, gw, 0};
        [enc setFragmentBytes:&args length:sizeof args atIndex:0];
        [enc setFragmentBuffer:load.buf offset:load.off + static_cast<std::size_t>(at) * 4 atIndex:1];
        if (keep) [enc setFragmentBuffer:load.buf offset:load.off + (words + static_cast<std::size_t>(at)) * 4 atIndex:2];
        [enc setScissorRect:MTLScissorRect{X0, Y0, X1 - X0, Y1 - Y0}];
        [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
    }
}

// (#314) A host upload that writes only part of a page a target owns used to write the target's pixels back first (#97), each one a wait for the GPU: at 3.25x on the
// Times Square straight two such waits a frame halved the frame rate. Where the upload writes the page in the owner's own layout, the owner keeps the page instead, as if it had
// drawn the upload: the rectangles it lands on are loaded from GS memory into the target once the upload's pixels are there (apply_uploads), in order with the recorded work,
// and no other pixel of the target changes. GS memory keeps the upload and is behind the target elsewhere on the page, as after any draw.
// Unlike #114's merge (removed in #234), nothing is partial: the target holds the newest of every pixel it covers, so no reader needs to know about uploads.
namespace {

// The largest target (in pages, 512 KiB at 1x) that takes a host upload over part of its pages.
constexpr std::uint32_t kUploadPages = 64;

// A host upload in `dpsm` writes whole words of the layout a target of `psm` keeps: the same format, or CT32 into CT24 (a CT24 target keeps the byte above its 24 bits) or Z32
// into Z24 (a Z24 target keeps no byte above them). A CT24 or Z24 upload leaves GS memory's high byte, which a CT24 target may hold newer; a T8H / T4HL / T4HH upload writes
// part of each word.
bool upload_layout(std::uint32_t dpsm, std::uint32_t psm) { return dpsm == psm || (psm == PSMCT24 && dpsm == PSMCT32) || (psm == PSMZ24 && dpsm == PSMZ32); }

// The GS pixel rectangles of `t` that the upload's rectangle writes in `pages`, appended to `out`, horizontal neighbours merged. Each block (256 bytes) the upload touches is a
// rectangle of the same size in the target, whose layout inside a block is the same: block j of the target's logical page L is at block t.bp + 32 L + j of GS memory, and
// L repeats every 512 pages in a target taller than GS memory. False (nothing appended) when the upload cannot be mapped that way or would take too many rectangles.
bool upload_rects(const Target &t, std::uint32_t dbp, std::uint32_t dbw, std::uint32_t dpsm, std::uint32_t dsax, std::uint32_t dsay, std::uint32_t rrw, std::uint32_t rrh,
                  const PageSet &pages, std::vector<PixRect> &out, std::vector<std::uint16_t> &whole) {
    constexpr std::size_t kMaxRects = 256;
    if (!upload_layout(dpsm, t.psm) || !dbw || !t.bw || !rrw || !rrh || dsax + rrw > dbw * 64u || dsay + rrh > 2048u) return false;
    std::uint32_t pw, ph, bkw, bkh;
    page_dims(t.psm, pw, ph);
    hwpages::block_dims(t.psm, bkw, bkh);
    const std::uint32_t pr = hwpages::per_row(t.bw, pw), logical = pr * ((t.h1 + ph - 1) / ph);
    // Where block j sits in a page of this layout, in blocks.
    std::uint8_t bx_of[32], by_of[32];
    for (std::uint32_t by = 0; by < ph / bkh; ++by)
        for (std::uint32_t bx = 0; bx < pw / bkw; ++bx) {
            std::uint32_t a, bytes, bits;
            pixel_bits(t.psm, 0, pw / 64, bx * bkw, by * bkh, a, bytes, bits);
            const std::uint32_t j = (a >> 8) & 31u;
            bx_of[j] = static_cast<std::uint8_t>(bx), by_of[j] = static_cast<std::uint8_t>(by);
        }
    const std::size_t first = out.size(), first_whole = whole.size();
    const std::uint32_t ux1 = dsax + rrw - 1, uy1 = dsay + rrh - 1;
    for (std::uint32_t by = dsay / bkh; by <= uy1 / bkh; ++by)
        for (std::uint32_t bx = dsax / bkw; bx <= ux1 / bkw; ++bx) {
            std::uint32_t a, bytes, bits;
            pixel_bits(dpsm, dbp, dbw, bx * bkw, by * bkh, a, bytes, bits);
            const std::uint32_t block = (a >> 8) & 0x3FFFu;
            if (!pages.test(block >> 5)) continue;
            const std::uint32_t rel = (block - t.bp) & 0x3FFFu, j = rel & 31u;
            // The part of the block the upload writes, as an offset in the block and a size.
            const std::uint32_t x0 = std::max(dsax, bx * bkw), y0 = std::max(dsay, by * bkh), x1 = std::min(ux1, bx * bkw + bkw - 1), y1 = std::min(uy1, by * bkh + bkh - 1);
            if (x0 == bx * bkw && y0 == by * bkh && x1 == bx * bkw + bkw - 1 && y1 == by * bkh + bkh - 1) whole.push_back(static_cast<std::uint16_t>(block));
            for (std::uint32_t L = rel >> 5; L < logical; L += kPages) {
                const std::uint32_t tx = (L % pr) * pw + bx_of[j] * bkw + (x0 - bx * bkw), ty = (L / pr) * ph + by_of[j] * bkh + (y0 - by * bkh);
                if (tx >= t.w1 || ty >= t.h1) continue;
                out.push_back({tx, ty, std::min(tx + (x1 - x0), t.w1 - 1), std::min(ty + (y1 - y0), t.h1 - 1)});
                if (out.size() - first > kMaxRects * 4) {
                    out.resize(first);
                    whole.resize(first_whole);
                    return false;
                }
            }
        }
    // Horizontal neighbours of the same rows are one rectangle (a row of blocks of an aligned upload is one).
    std::sort(out.begin() + static_cast<std::ptrdiff_t>(first), out.end(), [](const PixRect &a, const PixRect &b) {
        return a.y0 != b.y0 ? a.y0 < b.y0 : a.y1 != b.y1 ? a.y1 < b.y1 : a.x0 < b.x0;
    });
    std::size_t k = first;
    for (std::size_t i = first; i < out.size(); ++i) {
        if (k > first && out[k - 1].y0 == out[i].y0 && out[k - 1].y1 == out[i].y1 && out[k - 1].x1 + 1 == out[i].x0) out[k - 1].x1 = out[i].x1;
        else out[k++] = out[i];
    }
    out.resize(k);
    if (k - first > kMaxRects) {
        out.resize(first);
        whole.resize(first_whole);
        return false;
    }
    return true;
}

}  // namespace

// At TRXDIR of a host upload, before its pixels reach GS memory: the pages of `partial` (pages it writes in part) whose owner can take the upload are its from here on, as after
// a draw, and their rectangles wait in Draws::ups. Returns those pages; the rest of `partial` is written back as before.
PageSet upload_to_owners(const PageSet &partial, std::uint32_t dbp, std::uint32_t dbw, std::uint32_t dpsm, std::uint32_t dsax, std::uint32_t dsay, std::uint32_t rrw,
                         std::uint32_t rrh) {
    Draws &D = *g;
    PageSet kept, seen;
    partial.each([&](std::uint32_t p) {
        Target *t = D.owner[p];
        if (!t || seen.test(p) || D.synced.test(p)) return;
        PageSet mine;  // the pages of `partial` this owner has newer than GS memory
        partial.each([&](std::uint32_t q) {
            if (D.owner[q] == t && !D.synced.test(q)) mine.set(q);
        });
        seen |= mine;
        // Only GT4's small render-to-texture targets (64x64 to 320x224, up to 35 pages) take uploads. Its full-width buffers (640x224 at 0x1E40 and 0x2700, 640x2048 at
        // 0x3E80) are old memory that textures are uploaded into: kept, those textures were read through the target and the race's draws left their runs (#103: 62 -> 8 million
        // of 64 continued, GPU +2.2 ms per frame at 3.25x, #314). The exception is a target taller than GS memory (GT4's 640x2048 views, whose palette scratch the
        // colour-tile loop draws into): its uploads wait on the GPU every frame of the Times Square straight, and the runs stay at 61.5 of 64 million with it (#318). What reads
        // such a view then goes through GS memory, written back where the view is newer (Draws::stale): see plan_texture and clut_from_tall_views.
        std::uint32_t tpw, tph;
        page_dims(t->psm, tpw, tph);
        const bool view = hwpages::per_row(t->bw, tpw) * ((t->h1 + tph - 1) / tph) > kPages;
        if (t->pages.count() > kUploadPages && !view) return;
        if (!t->tex || !upload_layout(dpsm, t->psm)) return;
        const std::size_t first = D.up_rects.size(), bfirst = D.up_blocks.size();
        if (!upload_rects(*t, dbp, dbw, dpsm, dsax, dsay, rrw, rrh, mine, D.up_rects, D.up_blocks)) return;
        // The colour-tile loop's scratch (#90): its atlas slots start as the scratch was when the epoch began, so the upload ends the epoch (the next draw starts one from
        // the scratch with the upload in it). transfer() settled first: the current slot went back into the scratch.
        if (D.atlas.tid == t->id) D.atlas.tid = 0, D.atlas.target = nullptr, D.atlas.slot_valid = false;
        D.ups.push_back({t, mine, static_cast<std::uint32_t>(first), static_cast<std::uint32_t>(D.up_rects.size() - first), static_cast<std::uint32_t>(bfirst),
                         static_cast<std::uint32_t>(D.up_blocks.size() - bfirst)});
        kept |= mine;
        // (#370) Blocks of earlier uploads stay known only while nothing else wrote the page.
        mine.each([&](std::uint32_t p) {
            if (D.up_serial[p] != D.serial[p]) D.up_have.clear_run(p * 32u, 32);
        });
        drawn(*t, mine, nullptr, true);
        mine.each([&](std::uint32_t p) { D.up_serial[p] = D.serial[p]; });
    });
    return kept;
}

// The waiting uploads' rectangles go into their targets, from GS memory as the uploads left it. `early`: before an upload had all its pixels (the GS took something else first):
// the rectangle's pixels not written yet are GS memory's older ones; counted.
void apply_uploads(bool early) {
    Draws &D = *g;
    Totals &T = D.totals;
    for (const Draws::Upload &u : D.ups) {
        Target &t = *u.t;
        before_write(t, u.pages);
        if ((!D.deferred.empty() || D.atlas.dirty.any()) &&
            (pages_hit(D.def_w, u.pages) || pages_hit(D.def_r, u.pages) || pages_hit(D.def_cw, u.pages) || u.pages.intersects(D.atlas.dirty)))
            settle("upload");
        // Into the open draw pass when it has the target as its attachment, so the pass goes on; else a pass of its own.
        id<MTLTexture> depth = nil, color = nil;
        if (D.rec_enc && !t.depth && D.rec_color == t.tex) depth = D.rec_depth;
        if (D.rec_enc && t.depth && D.rec_depth == t.tex) depth = t.tex, color = D.rec_color;
        load_rects(t, D.up_rects.data() + u.first, u.n, depth, color);
        ++T.t_up_gpu, T.t_up_gpu_pages += u.pages.count(), T.t_up_gpu_rects += u.n, T.t_up_early += early;
        // (#318) A tall view now has the blocks the upload filled whole as GS memory has them (an early load may have taken older bytes of pixels still to come).
        if (!early)
            for (std::uint32_t i = u.bfirst; i < u.bfirst + u.bn; ++i) {
                D.up_have.set_run(D.up_blocks[i], 1);
                if (t.tall) D.stale.clear_run(D.up_blocks[i], 1);
            }
    }
    D.ups.clear();
    D.up_rects.clear();
    D.up_blocks.clear();
}

// Before a draw touches `touched` in `t`: the pages it does not hold are loaded from GS memory. Where another target owns one, the newest contents are that target's: GS memory
// has them in a replay (the CPU renderer drew them too), a real run converts them on the GPU (#81); counted.
void ensure(Target &t, const PageSet &touched) {
    Draws &D = *g;
    const PageSet need = (touched & t.pages).without(t.valid);
    if (!need.any()) return;
    need.each([&](std::uint32_t p) { D.totals.t_loaded_other += D.owner[p] && D.owner[p] != &t; });
    load_pages(t, need);
    t.valid |= need;
}

// ---- Pages back into GS memory (#84, #88) ----

// The target pixel GS pixel x is read back from at scale s: the one at its centre, floor((x + 0.5) * s). load_pages maps that pixel back to x, so a page loaded from GS memory
// and written back unchanged comes out the same at any scale. At 1x and odd scales it is the GS pixel's own sample; at 2x and 2.5x no target pixel samples the centre, so
// textures and edges differ from what the GS draws at 1x whatever is read back (gs-replay --hw-states, pixels beyond the tolerance: menu 2x 41%, 2.5x 21%, 3x 0.9%; a bilinear
// value at the centre gave 31%, 20% and 0.9% on the menu but 13% against 12% on the race at 2.5x, and the average of the pixels 30% at 3x, so neither was kept).
std::uint32_t back_at(std::uint32_t x, double s, std::uint32_t size) { return std::min<std::uint32_t>(size - 1, static_cast<std::uint32_t>(std::floor((x + 0.5) * s))); }

// The value GS memory holds for a target texel, as write_pixel takes it: the inverse of target_rgba (CT24 is the whole word: the target keeps GS memory's byte above the pixel
// as its alpha, #81, and write_back writes it with PSMCT32; CT16 packs the 5-bit values) and of load_pages's Z (Depth32Float is Z / z_div, rounded down the way after()
// compares it; Z32 is the integer itself).
std::uint32_t memory_value(bool depth, std::uint32_t psm, std::uint32_t texel) {
    if (!depth) {
        switch (psm) {
        case PSMCT16:
        case PSMCT16S: return ((texel >> 3) & 0x1Fu) | (((texel >> 11) & 0x1Fu) << 5) | (((texel >> 19) & 0x1Fu) << 10) | ((texel & 0x80000000u) ? 0x8000u : 0u);
        default: return texel;
        }
    }
    if (psm == PSMZ32) return texel;
    float f;
    std::memcpy(&f, &texel, 4);
    return std::min<std::uint32_t>(z_max(psm), static_cast<std::uint32_t>(std::max(0.0, std::floor(static_cast<double>(f) * z_div(psm) + 0.001))));
}

// Writes the pages of `want` that a target owns, and that GS memory does not have yet, back into GS memory at 1x. One blit per page from the target's texture at the scale into a
// shared buffer, one wait, then each GS pixel takes the target pixel at its centre (back_at) through write_pixel. The owner keeps the pages (its texture still has them at the
// scale; #81/#83 read them there) and they become `synced`: the next download of them reads GS memory with no GPU wait until a draw writes them again. Compare writes nothing and
// counts how the pixels differ from GS memory (in gs-replay the CPU renderer keeps it current). Returns the pages read back.
std::uint32_t write_back(const PageSet &want, Back why) {
    Draws &D = *g;
    Totals &T = D.totals;
    settle_owed(want, why == Back::Read ? D.why_read : "write-back");  // (#346) GS memory's pages of `want` whole first: the CPU work after this reads them too
    settle("write back");
    std::vector<Target *> owners;
    want.each([&](std::uint32_t p) {
        Target *t = D.owner[p];
        if (t && !D.synced.test(p) && std::find(owners.begin(), owners.end(), t) == owners.end()) owners.push_back(t);
    });
    if (owners.empty()) return 0;
    const auto t0 = std::chrono::steady_clock::now();
    const double sx = D.options.scale_x, sy = D.options.scale_y;
    struct Piece {
        Target *t;
        std::uint32_t x0, y0, x1, y1;  // GS pixels, inclusive
        std::uint32_t X0, Y0, W, H;    // the texture's rectangle
        std::size_t at;
        std::uint32_t page;
        const std::uint32_t *src = nullptr;  // the rectangle's first texel and the row stride in texels: in the read-back buffer, or in the target's eager copy (#105)
        std::uint32_t stride = 0;
    };
    std::vector<Piece> pieces;
    std::size_t bytes = 0;
    PageSet done;
    for (Target *t : owners) {
        std::uint32_t pw, ph;
        page_dims(t->psm, pw, ph);
        const std::uint32_t pr = hwpages::per_row(t->bw, pw), tw = static_cast<std::uint32_t>(t->tex.width), th = static_cast<std::uint32_t>(t->tex.height);
        hwpages::each_logical(t->psm, t->bw, t->bp, 0, 0, t->w1 - 1, t->h1 - 1, [&](std::uint32_t logical, std::uint32_t p) {
            if (!want.test(p) || D.owner[p] != t || D.synced.test(p) || !newest_copy(*t, logical, p)) return;
            Piece c{t, (logical % pr) * pw, (logical / pr) * ph, 0, 0, 0, 0, 0, 0, bytes, p};
            c.x1 = std::min(c.x0 + pw, t->w1) - 1, c.y1 = std::min(c.y0 + ph, t->h1) - 1;
            c.X0 = back_at(c.x0, sx, tw), c.Y0 = back_at(c.y0, sy, th);
            c.W = back_at(c.x1, sx, tw) - c.X0 + 1, c.H = back_at(c.y1, sy, th) - c.Y0 + 1;
            bytes += static_cast<std::size_t>(c.W) * c.H * 4;
            pieces.push_back(c);
            done.set(p);
        });
    }
    if (pieces.empty()) return 0;
    const meters::Wait wait_class = why == Back::Download ? meters::Wait::Download : meters::Wait::WriteBack;
    const char *wait_why = why == Back::Read ? D.why_read : why == Back::Download ? "pages of a target" : why == Back::State ? "state" : "compare";
    @autoreleasepool {
        id<MTLBuffer> buf = scratch(D.back_pages, bytes);
        if (g_trace_waits) {
            g_wait_reason = why == Back::Read ? std::string("read: ") + std::string(D.why_read, std::strstr(D.why_read, " into ") ? std::strstr(D.why_read, " into ") - D.why_read
                                                                                                                                  : std::strlen(D.why_read))
                            : why == Back::Download ? "download"
                            : why == Back::State    ? "state"
                                                    : "compare";
        }
        // (#105) The newest frame command buffer that wrote a texture read here. Written in the open one: what is recorded is committed and the read waits for all of it, as
        // before. Written in a committed one: only that buffer is waited for (none if it is done), and the read goes on its own queue, so the work after it keeps running.
        std::uint64_t need = 0;
        for (const Piece &c : pieces)
            if (const auto it = D.wrote_at.find((__bridge const void *)c.t->tex); it != D.wrote_at.end()) need = std::max(need, it->second);
        const bool open = D.rec_cb && need == D.cb_seq;
        // Every target read has an eager copy made after its last write: wait for the newest of those copies (if not done) and read them, no GPU work.
        std::uint64_t copied = 0;
        bool from_copies = !open;
        for (Piece &c : pieces) {
            if (!from_copies) break;
            const auto it = D.wrote_at.find((__bridge const void *)c.t->tex);
            const std::uint64_t last = it == D.wrote_at.end() ? 0 : it->second;
            const Target::Copy *best = nullptr;
            for (const Target::Copy &k : c.t->copies)
                if (k.buf && k.tex == c.t->tex && k.seq >= last && (!best || k.seq < best->seq)) best = &k;
            if (!best) {
                from_copies = false;
                break;
            }
            const std::uint32_t tw = static_cast<std::uint32_t>(c.t->tex.width);
            c.src = static_cast<const std::uint32_t *>(best->buf.contents) + static_cast<std::size_t>(c.Y0) * tw + c.X0, c.stride = tw;
            copied = std::max(copied, best->seq);
        }
        for (Target *t : owners)
            if (why == Back::Read || why == Back::Download) t->eager = t->eager || static_cast<std::size_t>(t->tex.width) * t->tex.height * 4 <= kEagerBytes;
        const auto record = [&](id<MTLCommandBuffer> cb) {
            cb.label = @"Write back";
            id<MTLBlitCommandEncoder> blit = [cb blitCommandEncoder];
            for (const Piece &c : pieces)
                [blit copyFromTexture:c.t->tex sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(c.X0, c.Y0, 0) sourceSize:MTLSizeMake(c.W, c.H, 1) toBuffer:buf
                           destinationOffset:c.at
                      destinationBytesPerRow:c.W * 4
                    destinationBytesPerImage:static_cast<NSUInteger>(c.W) * c.H * 4];
            [blit endEncoding];
        };
        if (from_copies) {
            const auto w0 = std::chrono::steady_clock::now();
            for (const auto &r : D.recent)
                if (r.first >= copied) {
                    if (block_on(r.second, wait_class, wait_why) > 0) ++T.b_copy_waited;
                    break;
                }
            ++T.b_from_copy;
            if (g_trace_waits) {
                const auto w1 = std::chrono::steady_clock::now();
                WaitStat &w = g_wait_stats[g_wait_reason.empty() ? "other" : g_wait_reason];
                ++w.n;
                w.ns += std::chrono::duration_cast<std::chrono::nanoseconds>(w1 - w0).count();
                w.own_ns += std::chrono::duration_cast<std::chrono::nanoseconds>(w1 - w0).count();
                add_wait(std::chrono::duration<double, std::milli>(w1 - w0).count());
                ++g_wait_frame_n;
            }
        } else if (open) {
            id<MTLCommandBuffer> cb = [D.queue commandBuffer];
            record(cb);
            wait(cb, wait_class, wait_why);
            ++T.b_drained;
        } else {
            const auto w0 = std::chrono::steady_clock::now();
            for (const auto &r : D.recent)
                if (r.first >= need) {
                    if (block_on(r.second, wait_class, wait_why) > 0) ++T.b_waited_writer;
                    break;
                }
            const auto wm = std::chrono::steady_clock::now();
            T.b_writer_ns += std::chrono::duration_cast<std::chrono::nanoseconds>(wm - w0).count();
            id<MTLCommandBuffer> cb = [D.back_queue commandBuffer];
            record(cb);
            [cb commit];
            block_on(cb, wait_class, wait_why);
            hwmetal::gpu_span(cb, hwmetal::GpuWork::Gs);
            ++T.b_own_queue;
            T.b_own_ns += std::chrono::duration_cast<std::chrono::nanoseconds>(std::chrono::steady_clock::now() - wm).count();
            if (cb.status == MTLCommandBufferStatusError) {
                std::fprintf(stderr, "[hw] write-back command buffer: %s\n", cb.error.localizedDescription.UTF8String);
                D.failed = true;
            }
            if (g_trace_waits) {
                const auto w1 = std::chrono::steady_clock::now();
                WaitStat &w = g_wait_stats[g_wait_reason.empty() ? "other" : g_wait_reason];
                ++w.n;
                w.ns += std::chrono::duration_cast<std::chrono::nanoseconds>(w1 - w0).count();
                w.own_ns += std::chrono::duration_cast<std::chrono::nanoseconds>(w1 - w0).count();
                w.gpu_ms += (cb.GPUEndTime - cb.GPUStartTime) * 1000.0;
                add_wait(std::chrono::duration<double, std::milli>(w1 - w0).count());
                ++g_wait_frame_n;
            }
        }
    }
    const std::uint8_t *base = static_cast<const std::uint8_t *>(D.back_pages.contents);
    for (Piece &c : pieces)
        if (!c.src) c.src = reinterpret_cast<const std::uint32_t *>(base + c.at), c.stride = c.W;
    for (const Piece &c : pieces) {
        const Target &t = *c.t;
        const std::uint32_t tw = static_cast<std::uint32_t>(t.tex.width), th = static_cast<std::uint32_t>(t.tex.height);
        const bool ct16 = !t.depth && (t.psm == PSMCT16 || t.psm == PSMCT16S), z32 = t.depth && t.psm == PSMZ32;
        std::uint32_t page_far = 0, page_diff = 0;
        int page_worst = 0;
        for (std::uint32_t y = c.y0; y <= c.y1; ++y) {
            const std::uint32_t *row = c.src + static_cast<std::size_t>(back_at(y, sy, th) - c.Y0) * c.stride;
            for (std::uint32_t x = c.x0; x <= c.x1; ++x) {
                const std::uint32_t texel = row[back_at(x, sx, tw) - c.X0];
                if (why != Back::Compare) {
                    write_pixel(!t.depth && t.psm == PSMCT24 ? PSMCT32 : t.psm, t.bp, t.bw, x, y, memory_value(t.depth, t.psm, texel));
                    continue;
                }
                // Against the CPU renderer's GS memory, with after()'s tolerances: 2 per channel (8 for CT16's 5-bit channels, alpha not for CT24), Z within 1 (512 for Z32).
                int d = 0;
                if (!t.depth) {
                    const std::uint32_t ref = frame_rgba(t.psm, t.bp, t.bw, x, y);
                    for (int ch = 0; ch < (t.psm == PSMCT24 ? 24 : 32); ch += 8)
                        d = std::max(d, std::abs(static_cast<int>((texel >> ch) & 255u) - static_cast<int>((ref >> ch) & 255u)));
                    ++T.b_px;
                    T.b_exact += d == 0, T.b_near += d > 0 && d <= (ct16 ? 8 : 2), T.b_far += d > (ct16 ? 8 : 2);
                    T.b_worst = std::max(T.b_worst, d);
                    page_diff += d != 0, page_far += d > (ct16 ? 8 : 2), page_worst = std::max(page_worst, d);
                } else {
                    const std::uint32_t ref = read_pixel(t.psm, t.bp, t.bw, x, y) & z_max(t.psm), v = memory_value(t.depth, t.psm, texel);
                    const std::uint32_t dz = v > ref ? v - ref : ref - v;
                    ++T.b_z_px;
                    T.b_z_exact += dz == 0, T.b_z_near += dz && dz <= (z32 ? 512u : 1u), T.b_z_far += dz > (z32 ? 512u : 1u);
                    page_diff += dz != 0, page_far += dz > (z32 ? 512u : 1u), page_worst = std::max<int>(page_worst, static_cast<int>(std::min<std::uint32_t>(dz, 1u << 30)));
                }
            }
        }
        if (why == Back::Compare && page_diff && std::getenv("PS2_HW_COMPARE_LOG"))
            std::fprintf(stderr, "[hw] frame %llu page %u (%s bp %X bw %u psm %02X): %u pixels differ, %u beyond the tolerance, worst %d\n",
                         static_cast<unsigned long long>(g->frame), c.page, t.depth ? "depth" : "colour", t.bp, t.bw, t.psm, page_diff, page_far, page_worst);
    }
    const std::uint32_t n = done.count();
    T.b_ns += static_cast<std::uint64_t>(std::chrono::duration<double, std::nano>(std::chrono::steady_clock::now() - t0).count());
    if (why == Back::Compare) {
        ++T.b_compares, T.b_compare_pages += n;
        return n;
    }
    D.synced |= done;
    done.each([&](std::uint32_t p) { D.stale.clear_run(p * 32u, 32), D.written_back[p] = ++D.clock; });
    if (g_trace_waits)
        g_wait_stats[g_wait_reason.empty() ? "other" : g_wait_reason].wb_ns += std::chrono::duration_cast<std::chrono::nanoseconds>(std::chrono::steady_clock::now() - t0).count();
    if (why == Back::Download) ++T.b_downloads, T.b_download_pages += n;
    else if (why == Back::Read) {
        ++T.b_reads, T.b_read_pages += n;
        static const bool log = std::getenv("PS2_HW_STALE") != nullptr;
        if (log) {
            std::string list;
            done.each([&](std::uint32_t p) {
                if (list.size() < 90) list += " " + std::to_string(p);
            });
            std::fprintf(stderr, "[hw] write-back for a CPU read, frame %llu draw %llu: %u pages%s (%s)\n", static_cast<unsigned long long>(D.frame),
                         static_cast<unsigned long long>(T.draws), n, list.c_str(), D.why_read);
        }
    } else ++T.b_states, T.b_state_pages += n;
    g_readbacks.fetch_add(1, std::memory_order_relaxed);
    // The pages changed by the write-back (the GPU's pixels where they differ from the CPU renderer's) are no event's for --hw-check-targets.
    if (D.options.check_targets && !D.shadow.empty())
        done.each([&](std::uint32_t p) { std::memcpy(D.shadow.data() + static_cast<std::size_t>(p) * 8192, memory() + static_cast<std::size_t>(p) * 8192, 8192); });
    return n;
}

// At vblank: targets whose pages all went elsewhere (page overlap) and that were not drawn in the frame, and targets that own no page (GS memory has all they hold) and were not
// drawn for a second, are dropped.
void drop_targets() {
    Draws &D = *g;
    for (auto *map : {&D.colors, &D.depths})
        for (auto it = map->begin(); it != map->end();) {
            Target &t = it->second;
            bool owns = false;
            for (std::uint32_t p = 0; p < kPages && !owns; ++p) owns = D.owner[p] == &t;
            if (t.used != D.frame && (!t.valid.any() || (!owns && t.used + 60 < D.frame))) {
                ++D.totals.t_dropped;
                it = map->erase(it);
                D.all_stale = true;
            } else {
                ++it;
            }
        }
}

// ---- Textures and CLUTs from pages the GPU drew (#81, #82) ----
//
// The texels and CLUT entries of a draw are read where their newest contents are. Pages GS memory has (uploads) are decoded on the CPU as before; pages a target owns are read in
// that target by the shader, through GS addresses (the texture's swizzle, then the inverse swizzle of the target's format), at the scale, with the conversions of the texture's
// format (32 to 16 bits, the bytes and nibbles of T8/T4/T8H/T4HL/T4HH, TEXA) and the palette in the same pass: no decode pass, no copy, no CPU round trip (the #75 spike's design,
// which the pass count favours over a compute decode into a staging texture). A CLUT load from pages a target owns keeps each entry's GS address in that target, and the shader
// reads the entry there; only when the target is about to be drawn over while those entries are live are they copied into a 512 x 1 snapshot (before_write). A draw that reads
// the target it draws into reads a copy of the region it reads, made in its command buffer before the pass.

// The MSL's source kind of a target.
std::uint32_t src_kind(const Target &t) {
    if (!t.depth) return t.psm == PSMCT16 ? 1u : t.psm == PSMCT16S ? 2u : 0u;
    switch (t.psm) {
    case PSMZ32: return 3u;
    case PSMZ24: return 4u;
    case PSMZ16: return 5u;
    default: return 6u;
    }
}

SrcUniforms src_of(const Target &t) {
    return {t.bp,
            t.bw,
            src_kind(t),
            static_cast<std::uint32_t>(t.tex.width),
            static_cast<std::uint32_t>(t.tex.height),
            static_cast<float>(g->options.scale_x),
            static_cast<float>(g->options.scale_y),
            0,
            0};
}

// The bindings of the three sources (the MSL's sf, su and sd arrays, fragment textures 2-10 in that order): each texture in the array of its kind, dummies elsewhere.
void source_textures(const SrcUniforms *src, const __strong id<MTLTexture> *tex, __unsafe_unretained id<MTLTexture> out[9]) {
    Draws &D = *g;
    for (int i = 0; i < 3; ++i) {
        const std::uint32_t k = src[i].kind;
        const bool z = k >= 4 && k <= 6;
        out[i] = (tex[i] && k != 3 && !z) ? tex[i] : D.dummy_f;
        out[3 + i] = (tex[i] && k == 3) ? tex[i] : D.dummy_tex;
        out[6 + i] = (tex[i] && z) ? tex[i] : D.dummy_d;
    }
}

void bind_sources(id<MTLRenderCommandEncoder> enc, const SrcUniforms *src, const __strong id<MTLTexture> *tex) {
    __unsafe_unretained id<MTLTexture> t[9];
    source_textures(src, tex, t);
    [enc setFragmentTextures:t withRange:NSMakeRange(2, 9)];
}

// The pixel layout class of a target: targets of one class at the same base and width hold each GS pixel at the same place.
int layout_class(const Target &t) {
    switch (t.psm) {
    case PSMCT16: return 1;
    case PSMCT16S: return 2;
    case PSMZ32:
    case PSMZ24: return 3;
    case PSMZ16: return 4;
    case PSMZ16S: return 5;
    default: return 0;
    }
}

// Pages that other targets own, converted into `t` from them on the GPU (#81): one pass, a draw per page under its scissor, each target pixel reading its GS pixel's address in
// the owner. In a checked run the owners' pages are loaded again from GS memory first, so that --hw-check-targets compares the conversion itself.
// One owner's part of a page conversion (#81): its source binding, the scissor rectangles in the destination, and for a Z24 owner GS memory's bytes above (#101).
struct ConvPer {
    ViewUniforms w{};
    ConvArgs a{};
    __strong id<MTLTexture> tex = nil;
    std::vector<MTLScissorRect> rects;
    std::vector<Rect> gs;  // the same rectangles in GS pixels (a page each), for a held conversion (#303)
    std::shared_ptr<std::vector<std::uint32_t>> hb;  // the MSL's high-byte buffer (Conv::hi)
};

// Records a conversion: into `ttex` in a pass of its own or the draw pass being prepared (hint_depth / hint_color), or (`strip_pass`, a Z32 destination) inside the strips' pass
// over `hint_color`, writing the integer Z from the fragment as fs_load_z32 does.
void record_conv(const std::vector<ConvPer> &per, int kind, id<MTLTexture> ttex, id<MTLTexture> hint_depth, id<MTLTexture> hint_color, bool strip_pass) {
    Draws &D = *g;
    @autoreleasepool {
        // The high bytes go into the arena first: staging may submit, and nothing is open yet.
        std::vector<Staged> st(per.size());
        for (std::size_t i = 0; i < per.size(); ++i)
            if (per[i].hb) {
                st[i] = stage_alloc(per[i].hb->size() * 4);
                std::memcpy(st[i].ptr, per[i].hb->data(), per[i].hb->size() * 4);
            }
        id<MTLRenderCommandEncoder> enc;
        id<MTLRenderPipelineState> pso = D.conv_pso[kind];
        double vw = ttex.width, vh = ttex.height;
        if (strip_pass) {
            enc = draw_enc(hint_color, nil, "Z32 conversion");
            pso = D.conv_pso_zi;
            vw = hint_color.width, vh = hint_color.height;
            [enc setFragmentTexture:ttex atIndex:0];
            wrote(ttex);  // written by the shader (#105)
        } else if (kind == 0) {
            if (hint_depth && (hint_depth.width < ttex.width || hint_depth.height < ttex.height)) hint_depth = nil;  // as load_rects (#318)
            enc = draw_enc(ttex, hint_depth, "conversion");
            if (hint_depth) pso = D.conv_pso_d, [enc setDepthStencilState:depth_state(MTLCompareFunctionAlways, false)];
        } else if (kind == 2 && hint_depth == ttex && hint_color) {
            enc = draw_enc(hint_color, ttex, "conversion");
            pso = D.conv_pso_z;
        } else {
            MTLRenderPassDescriptor *pass = [MTLRenderPassDescriptor renderPassDescriptor];
            if (kind == 2) {
                pass.depthAttachment.texture = ttex;
                pass.depthAttachment.loadAction = MTLLoadActionLoad;
                pass.depthAttachment.storeAction = MTLStoreActionStore;
            } else {
                pass.colorAttachments[0].texture = ttex;
                pass.colorAttachments[0].loadAction = MTLLoadActionLoad;
                pass.colorAttachments[0].storeAction = MTLStoreActionStore;
            }
            enc = pass_enc(pass, @"Pages from another target");
        }
        [enc setViewport:MTLViewport{0.0, 0.0, vw, vh, 0.0, 1.0}];
        [enc setDepthClipMode:MTLDepthClipModeClamp];
        [enc setRenderPipelineState:pso];
        if (kind == 2) [enc setDepthStencilState:depth_state(MTLCompareFunctionAlways, true)];
        [enc setFragmentBuffer:D.tables offset:0 atIndex:3];
        const std::uint32_t zero[4] = {};
        [enc setFragmentBytes:zero length:sizeof zero atIndex:4];
        for (std::size_t i = 0; i < per.size(); ++i) {
            const ConvPer &u = per[i];
            if (u.rects.empty()) continue;
            ViewUniforms w = u.w;
            __strong id<MTLTexture> tex[3] = {u.tex, nil, nil};
            [enc setFragmentBytes:&w length:sizeof w atIndex:2];
            [enc setFragmentBytes:&u.a length:sizeof u.a atIndex:0];
            if (u.hb) [enc setFragmentBuffer:st[i].buf offset:st[i].off atIndex:6];
            else [enc setFragmentBuffer:D.no_clut offset:0 atIndex:6];  // (any buffer: Conv::hi is 0, it is not read)
            bind_sources(enc, w.src, tex);
            for (const MTLScissorRect &rc : u.rects) {
                [enc setScissorRect:rc];
                [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
                D.totals.z_inpass += strip_pass;
            }
        }
    }
}

// Queues a conversion pass for the end of the settle; right after another one into the same texture it is added to that pass (the sources are other targets' textures and the
// rectangles are drawn in the order they were queued, so the picture is the same).
void tail_conv_add(std::vector<ConvPer> outside, id<MTLTexture> ttex) {
    Draws &D = *g;
    if (D.tail_conv && D.tail_conv_tex == ttex && !D.tail.empty() && D.tail_conv_idx == D.tail.size() - 1) {
        auto v = std::static_pointer_cast<std::vector<ConvPer>>(D.tail_conv);
        for (ConvPer &u : outside) v->push_back(std::move(u));
        return;
    }
    auto v = std::make_shared<std::vector<ConvPer>>(std::move(outside));
    D.tail_conv = v, D.tail_conv_tex = ttex, D.tail_conv_idx = D.tail.size();
    D.tail.push_back([v, ttex] { record_conv(*v, 1, ttex, nil, nil, false); });
}

// ---- Held conversions (#303) ----
//
// GT4's race keeps its Z buffer in the memory of the display buffer it draws next: each frame the CT16 display buffer's pages belong to the Z24 target when the scene is copied
// into them by 20 sprites 32 GS pixels wide, and the first sprite to reach a page had it converted whole from Z (through GS addresses), for the next sprites to overwrite.
// So a conversion into the colour target of the draw being prepared is held back instead of recorded, while the draws after it into that target are ones whose result does not
// depend on what they draw over (`overwrites` in draw_metal: a sprite with one variant and every channel written, no blend, no test that can fail, no scanline mask, nothing read
// from its target). The GS pixels of each page those draws cover are counted, and when the hold ends only the rest of each page is converted; a covered page not at all.
// Where the conversion is recorded then no longer matters: it writes only pixels none of those draws wrote, and reads owners none of them wrote (they draw into the held texture
// alone, with no depth attachment). So their batches are recorded as they come (each copy sprite reads its own pages of the scene: a batch each), and the hold ends at the first
// other work: a draw that does not overwrite or goes elsewhere, a blit, another pass, a submit (flush_batch, unless `keep_held`). A conversion into another target that neither
// reads the held texture nor writes one the hold reads keeps it (convert_pages): the copy's first sprite converts a page of the scene it reads.
// Above 1x a sprite covers whole GS pixel blocks (MSL `vs`) and the rest of a page is converted over the same blocks (conv_edge), so every target pixel is written by one of them.
struct HeldConv {
    struct Cell {
        Rect r;  // the page in the target, GS pixels
        std::uint32_t n = 0;  // GS pixels covered
        std::uint64_t rows[64];  // covered pixels, a row per word (bit x - r.x0)
    };
    std::vector<ConvPer> per;
    std::vector<Cell> cells;  // per[0].gs, per[1].gs, ... in order (storage kept from frame to frame)
};

// The first target pixel of GS pixel v at scale s: the one whose centre is in it.
static std::uint32_t conv_edge(std::uint32_t v, double s) { return static_cast<std::uint32_t>(std::max(0.0, std::ceil(v * s - 0.5))); }

// Holds `per` (a conversion into `ttex`, the draw's colour target), or adds it to the conversion held for that texture.
static void hold_conv(std::vector<ConvPer> per, id<MTLTexture> ttex) {
    Draws &D = *g;
    if (D.held_tex != ttex) {
        flush_batch("page load or conversion");  // what draw_enc did; a conversion held for another texture is recorded there too
        if (!D.held) D.held = std::make_shared<HeldConv>();
        D.held->per.clear();
        D.held->cells.clear();
        D.held_tex = ttex;
    }
    HeldConv &H = *D.held;
    for (ConvPer &u : per) {
        for (const Rect &r : u.gs) {
            HeldConv::Cell &c = H.cells.emplace_back();
            c.r = r;
            std::memset(c.rows, 0, sizeof c.rows);
        }
        H.per.push_back(std::move(u));
    }
    ++D.totals.x_conv_held;
}

void held_cover(id<MTLTexture> color, const Rect &r) {
    Draws &D = *g;
    if (!D.held_tex || D.held_tex != color) return;
    for (HeldConv::Cell &c : D.held->cells) {
        const int x0 = std::max(r.x0, c.r.x0), x1 = std::min(r.x1, c.r.x1), y0 = std::max(r.y0, c.r.y0), y1 = std::min(r.y1, c.r.y1);
        if (x1 < x0 || y1 < y0 || c.n == static_cast<std::uint32_t>(c.r.w() * c.r.h())) continue;
        const int wd = x1 - x0 + 1;
        const std::uint64_t row = (wd >= 64 ? ~0ull : (1ull << wd) - 1) << (x0 - c.r.x0);
        for (int y = y0; y <= y1; ++y) {
            std::uint64_t &w = c.rows[y - c.r.y0];
            c.n += static_cast<std::uint32_t>(std::popcount(row & ~w));
            w |= row;
        }
    }
}

// Records the held conversion over what the draws since did not cover: a page they did not touch whole, one they covered not at all, and of the others each run of uncovered
// pixels in a row, over the rows that have the same runs. Called by flush_batch, with the batch kept back.
void held_release() {
    Draws &D = *g;
    if (!D.held_tex) return;
    id<MTLTexture> ttex = D.held_tex;
    D.held_tex = nil;
    HeldConv &H = *D.held;
    const double sx = D.options.scale_x, sy = D.options.scale_y;
    const std::uint32_t tw = static_cast<std::uint32_t>(ttex.width), th = static_cast<std::uint32_t>(ttex.height);
    std::vector<ConvPer> left;
    std::size_t k = 0;
    for (ConvPer &u : H.per) {
        std::vector<MTLScissorRect> rects;
        for (std::size_t j = 0; j < u.rects.size(); ++j, ++k) {
            const HeldConv::Cell &c = H.cells[k];
            const int w = c.r.w(), h = c.r.h();
            if (c.n == 0) {
                rects.push_back(u.rects[j]);
                continue;
            }
            if (c.n == static_cast<std::uint32_t>(w * h)) {
                ++D.totals.x_conv_dropped;
                continue;
            }
            ++D.totals.x_conv_partial;
            const std::uint64_t all = w >= 64 ? ~0ull : (1ull << w) - 1;
            for (int y = 0; y < h;) {
                int y1 = y;
                while (y1 + 1 < h && c.rows[y1 + 1] == c.rows[y]) ++y1;
                const std::uint64_t open = ~c.rows[y] & all;
                for (int x = 0; x < w;) {
                    if (!((open >> x) & 1u)) {
                        ++x;
                        continue;
                    }
                    int x1 = x;
                    while (x1 + 1 < w && ((open >> (x1 + 1)) & 1u)) ++x1;
                    const auto gx = [&](int v) { return static_cast<std::uint32_t>(c.r.x0 + v); };
                    const auto gy = [&](int v) { return static_cast<std::uint32_t>(c.r.y0 + v); };
                    const std::uint32_t X0 = conv_edge(gx(x), sx), Y0 = conv_edge(gy(y), sy), X1 = std::min(conv_edge(gx(x1 + 1), sx), tw),
                                        Y1 = std::min(conv_edge(gy(y1 + 1), sy), th);
                    if (X1 > X0 && Y1 > Y0) rects.push_back(MTLScissorRect{X0, Y0, X1 - X0, Y1 - Y0});
                    x = x1 + 1;
                }
                y = y1 + 1;
            }
        }
        if (rects.empty()) continue;
        u.rects = std::move(rects);
        left.push_back(std::move(u));
    }
    H.per.clear();
    H.cells.clear();
    if (!left.empty()) record_conv(left, 0, ttex, nil, nil, false);
}

void convert_pages(Target &t, const PageSet &pages) {
    Draws &D = *g;
    Totals &T = D.totals;
    std::vector<Target *> owners;
    pages.each([&](std::uint32_t p) {
        if (std::find(owners.begin(), owners.end(), D.owner[p]) == owners.end()) owners.push_back(D.owner[p]);
    });
    if (checked_run())
        for (Target *o : owners) {
            PageSet mine;
            pages.each([&](std::uint32_t p) {
                if (D.owner[p] == o) mine.set(p);
            });
            seed(*o, mine, false);
        }
    const int kind = !t.depth ? 0 : t.psm == PSMZ32 ? 1 : 2;
    if (!(D.defer_ctx && kind == 0 && !D.hint_depth) && (!D.deferred.empty() || D.atlas.dirty.any())) {
        if (pages_hit(D.def_w, pages) || pages_hit(D.def_r, pages) || pages_hit(D.def_cw, pages) || pages.intersects(D.atlas.dirty)) settle("convert");
    }
    // The colour-tile loop's Z32 pages (a strip's integer Z, #92): converted inside the strips' pass when they wait for it, as loads are (#101).
    const bool zpass = kind == 1 && D.defer_z && D.conv_pso_zi && D.hint_color && !D.hint_atlas;
    std::uint32_t pw, ph;
    page_dims(t.psm, pw, ph);
    const std::uint32_t pr = hwpages::per_row(t.bw, pw);
    const double sx = D.options.scale_x, sy = D.options.scale_y;
    const std::uint8_t *mem = memory();
    // The pass is planned here, in the order of the stream (owners as they are now), and recorded now or, for the colour-tile loop's strips, with the work deferred behind them (#90).
    std::vector<ConvPer> per, outside;  // outside: rectangles of an in-pass conversion that the strips' colour attachment does not reach
    std::vector<std::uint32_t> runs;  // the first block of each logical page written (only a deferred conversion marks them)
    const std::uint32_t cw = zpass ? static_cast<std::uint32_t>(D.hint_color.width) : 0, ch = zpass ? static_cast<std::uint32_t>(D.hint_color.height) : 0;
    // Held back while the draw and those after it overwrite the pages (#303): a colour target the draw being prepared draws into without a depth attachment, recorded now.
    const bool hold = kind == 0 && !D.defer_ctx && !D.hint_depth && !D.hint_atlas && D.hint_color == t.tex && pw == 64 && ph <= 64 && !checked_run() && !D.options.check_targets &&
                      D.options.pipelines != Options::Pipelines::Compare;
    for (Target *o : owners) {
        ConvPer u;
        for (SrcUniforms &s : u.w.src) s = {0, 0, 0, 1, 1, 1.0f, 1.0f, 0, 0};
        u.w.src[0] = src_of(*o);
        u.tex = o->tex;
        // From a Z24 owner the pixels are read where the write-back would have taken them (the GS pixel's centre), so the result is what the load from GS memory made.
        const bool same = layout_class(*o) == layout_class(t) && o->bp == t.bp && o->bw == t.bw && !keeps_no_high_byte(o);
        // A Z24 owner has no byte above its 24 bits: a destination that keeps one takes GS memory's (#101), as GS memory has it now, which is what a write-back would have left.
        const bool hi = keeps_no_high_byte(o) && !keeps_no_high_byte(&t);
        u.a = ConvArgs{static_cast<float>(sx), static_cast<float>(sy), t.bp, t.bw, t.psm, same ? 1u : 0u, hi ? 1u : 0u, 0u};
        if (hi) {
            u.hb = std::make_shared<std::vector<std::uint32_t>>(512, 0u);
            std::vector<std::uint32_t> &hb = *u.hb;
            std::uint32_t slots = 0;
            pages.each([&](std::uint32_t p) {
                if (D.owner[p] != o) return;
                hb[p] = ++slots;
                const std::uint8_t *pg = mem + static_cast<std::size_t>(p) * 8192;
                for (std::uint32_t w = 0; w < 2048; w += 4)
                    hb.push_back(pg[w * 4 + 3] | (pg[w * 4 + 7] << 8) | (pg[w * 4 + 11] << 16) | (static_cast<std::uint32_t>(pg[w * 4 + 15]) << 24));
            });
            T.x_z24_pages += slots;
        }
        ConvPer away = u;
        std::uint32_t n = 0;
        hwpages::each_logical(t.psm, t.bw, t.bp, 0, 0, t.w1 - 1, t.h1 - 1, [&](std::uint32_t logical, std::uint32_t p) {
            if (!pages.test(p) || D.owner[p] != o) return;
            const std::uint32_t x0 = (logical % pr) * pw, y0 = (logical / pr) * ph, x1 = std::min(x0 + pw, t.w1) - 1, y1 = std::min(y0 + ph, t.h1) - 1;
            const std::uint32_t X0 = conv_edge(x0, sx), Y0 = conv_edge(y0, sy);
            const std::uint32_t X1 = std::min<std::uint32_t>(conv_edge(x1 + 1, sx), static_cast<std::uint32_t>(t.tex.width)),
                                Y1 = std::min<std::uint32_t>(conv_edge(y1 + 1, sy), static_cast<std::uint32_t>(t.tex.height));
            if (X1 <= X0 || Y1 <= Y0) return;
            const MTLScissorRect rc{X0, Y0, X1 - X0, Y1 - Y0};
            ConvPer &to = zpass && (X1 > cw || Y1 > ch) ? away : u;
            to.rects.push_back(rc);
            if (hold) to.gs.push_back(Rect{static_cast<int>(x0), static_cast<int>(y0), static_cast<int>(x1), static_cast<int>(y1)});
            runs.push_back(t.bp + 32u * logical);
            ++n;
        });
        T.x_conv_pages += n;
        T.x_conv_same += same ? n : 0;
        T.x_conv_kinds[t.psm | (o->psm << 8) | (t.depth ? 1u << 16 : 0u) | (o->depth ? 1u << 17 : 0u) | (same ? 1u << 18 : 0u)] += n;
        if (!away.rects.empty()) outside.push_back(std::move(away));
        per.push_back(std::move(u));
    }
    ++T.x_conv_passes;
    id<MTLTexture> ttex = t.tex, hint_depth = D.hint_depth, hint_color = D.hint_color;
    if (D.defer_ctx && kind == 0 && !hint_depth) {
        // It reads the owners' pages and writes pages of `t` that no draw reads until the strips own them (they are drawn from the owner's texture until then).
        for (const std::uint32_t b : runs) D.def_r.set_run(b, 32), D.def_cw.set_run(b, 32);
        D.def_cw_tex = ttex;
        ++D.atlas.convs;
        D.deferred.push_back([per = std::move(per), ttex, hint_depth, hint_color] { record_conv(per, 0, ttex, hint_depth, hint_color, false); });
    } else if (zpass) {
        // Whoever reads or writes these Z pages before the strips are recorded settles first (as for a load, #92). Rectangles the strips' pass cannot reach (aliases of a page
        // elsewhere in the target) are converted in a pass of their own at the end of the settle.
        pages.each([&](std::uint32_t p) { D.def_w.set_run(p * 32u, 32); });
        D.deferred.push_back([per = std::move(per), outside = std::move(outside), ttex, hint_color] {
            record_conv(per, 1, ttex, nil, hint_color, true);
            if (!outside.empty()) tail_conv_add(outside, ttex);
        });
    } else if (hold) {
        hold_conv(std::move(per), ttex);
    } else {
        // While a conversion is held (#303), one into another target that does not read the held texture, and writes none the held conversion reads, keeps it held.
        bool keep = D.held_tex && ttex != D.held_tex && !(kind == 2 && hint_depth == ttex && hint_color == D.held_tex);  // (nor a pass over it: record_conv)
        for (const ConvPer &u : per) keep = keep && u.tex != D.held_tex;
        if (keep)
            for (const ConvPer &u : D.held->per) keep = keep && u.tex != ttex;
        D.keep_held = keep;
        record_conv(per, kind, ttex, hint_depth, hint_color, false);
        D.keep_held = false;
    }
}

}  // namespace ps2::gs::hwdraw::detail
