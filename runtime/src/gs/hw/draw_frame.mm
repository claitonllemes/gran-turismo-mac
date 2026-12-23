// Frame recording (#86): command buffers, encoders, the staging arena, waits, and the per-encoder timing and wait reports.
// Part of hwdraw (draw.hpp); what the draw_*.mm files share is in draw_state.hpp (#261).

#include "draw_state.hpp"

#import <QuartzCore/QuartzCore.h>

namespace ps2::gs::hwdraw::detail {

id<MTLBuffer> scratch(__strong id<MTLBuffer> &buf, std::size_t bytes) {
    if (!buf || buf.length < bytes) buf = [g->device newBufferWithLength:std::max<std::size_t>(bytes, 1 << 20) options:MTLResourceStorageModeShared];
    return buf;
}

// ---- Frame recording (#86) ----
constexpr std::size_t kArenaBytes = 48u << 20;

void end_encoders() {
    Draws &D = *g;
    if (D.rec_enc) [D.rec_enc endEncoding], D.rec_enc = nil;
    if (D.rec_blit) [D.rec_blit endEncoding], D.rec_blit = nil;
    if (D.rec_comp) [D.rec_comp endEncoding], D.rec_comp = nil;
    D.rec_color = nil, D.rec_depth = nil;
    D.bound.clear();
}

void add_wait(double ms) { g_wait_frame_ms += ms; }

double block_on(id<MTLCommandBuffer> cb, meters::Wait what, const char *why) {
    if (cb.status >= MTLCommandBufferStatusCompleted) return 0.0;
    const std::uint64_t t0 = meters::now_ns();
    [cb waitUntilCompleted];
    return meters::note_wait(what, t0, why);
}

// Where a frame command buffer's time goes (#339), running totals in microseconds read by the speed line from another thread: `queue` is the commit until the driver starts
// it (it waits behind other work or a dependency), `sched` the driver's start until the GPU's, `run` the GPU's own time, `callback` the GPU's end until the completion
// handler runs (the in-flight semaphore is signalled there, so a late handler is a late buffer). The maxima are those since the speed line last read them.
std::atomic<std::uint64_t> g_cb_n{0}, g_cb_queue_us{0}, g_cb_sched_us{0}, g_cb_run_us{0}, g_cb_callback_us{0}, g_cb_queue_max_us{0}, g_cb_callback_max_us{0};
std::atomic<std::uint32_t> g_target_count{0};  // colour and depth targets alive, set at each commit

void bump_max(std::atomic<std::uint64_t> &max, std::uint64_t v) {
    std::uint64_t seen = max.load(std::memory_order_relaxed);
    while (v > seen && !max.compare_exchange_weak(seen, v, std::memory_order_relaxed)) {}
}

// From a frame command buffer's completion handler; `committed` is CACurrentMediaTime() just before its commit (the same clock as the buffer's own times).
void note_cb(double committed, id<MTLCommandBuffer> b) {
    const double now = CACurrentMediaTime(), kernel_start = b.kernelStartTime, start = b.GPUStartTime, end = b.GPUEndTime;
    if (!(kernel_start > 0) || !(end > start)) return;
    const auto us = [](double seconds) { return seconds > 0 ? static_cast<std::uint64_t>(seconds * 1e6) : std::uint64_t{0}; };
    const std::uint64_t queue = us(kernel_start - committed), callback = us(now - end);
    g_cb_n.fetch_add(1, std::memory_order_relaxed);
    g_cb_queue_us.fetch_add(queue, std::memory_order_relaxed);
    g_cb_sched_us.fetch_add(us(start - kernel_start), std::memory_order_relaxed);
    g_cb_run_us.fetch_add(us(end - start), std::memory_order_relaxed);
    g_cb_callback_us.fetch_add(callback, std::memory_order_relaxed);
    bump_max(g_cb_queue_max_us, queue);
    bump_max(g_cb_callback_max_us, callback);
}

// The frame's command buffer; starting one waits for the one that used the same arena slot kSlots buffers ago.
NS_RETURNS_RETAINED id<MTLCommandBuffer> cmd() {
    Draws &D = *g;
    if (!D.rec_cb) {
        if (dispatch_semaphore_wait(D.inflight, DISPATCH_TIME_NOW) != 0) {
            const std::uint64_t t0 = meters::now_ns();
            dispatch_semaphore_wait(D.inflight, DISPATCH_TIME_FOREVER);
            const double ms = meters::note_wait(meters::Wait::Semaphore, t0, "frame command buffers in flight");
            if (g_trace_waits) {
                WaitStat &w = g_wait_stats["semaphore: every command buffer slot in flight"];
                ++w.n;
                w.ns += static_cast<std::uint64_t>(ms * 1e6);
                add_wait(ms);
            }
        }
        D.slot = (D.slot + 1) % Draws::kSlots;
        D.arena_off = 0;
        @autoreleasepool {
            D.rec_cb = [D.queue commandBuffer];
            D.rec_cb.label = @"GS frame";
        }
        ++D.cb_seq;
        D.et.encs[D.slot].clear();
        ++D.cur.cbs;
    }
    return D.rec_cb;
}

// A read-out of `tex` on the window passes' queue is not complete (#372).
bool read_pending(id<MTLTexture> tex) {
    if (tex)
        for (const auto &r : g->pending_reads)
            if (r.tex == tex && r.cb.status < MTLCommandBufferStatusCompleted) return true;
    return false;
}

// Before `cb`, the open frame command buffer, begins an encoder that writes `tex` (#372): it waits on the GPU for the read-outs of `tex` still pending. Once per read-out: the
// later writes are on this queue and follow this one. No encoder may be open. Z targets are never read out, so the writes shaders make into them do not come here.
void wait_read(id<MTLCommandBuffer> cb, id<MTLTexture> tex) {
    Draws &D = *g;
    if (!tex || D.pending_reads.empty()) return;
    std::uint64_t seq = 0;
    std::erase_if(D.pending_reads, [&](const Draws::PendingRead &r) {
        if (r.tex != tex) return false;
        if (r.cb.status < MTLCommandBufferStatusCompleted) seq = std::max(seq, r.seq);
        return true;
    });
    if (!seq) return;
    [cb encodeWaitForEvent:D.read_event value:seq];
    ++D.read_waits;
}

// ---- Per-encoder timestamps (#94) ----
// Reserves four samples (vertex start and end, fragment start and end) for the encoder about to be made in the current command buffer; -1 when sampling is off or the buffer is full.
// The key is key + more, built only when sampling is on (#283).
int et_next(Draws::ETime::Kind kind, const char *key, const char *more = "") {
    Draws &D = *g;
    if (!D.et.on) return -1;
    auto &v = D.et.encs[D.slot];
    if (v.size() >= Draws::ETime::kCap) return ++D.et.unsampled, -1;
    v.push_back({kind, std::string(key) + more, {}});
    return static_cast<int>((v.size() - 1) * 4);
}

void et_render(MTLRenderPassDescriptor *pass, Draws::ETime::Kind kind, const std::string &key) {
    const int i = et_next(kind, key.c_str());
    if (i < 0) return;
    MTLRenderPassSampleBufferAttachmentDescriptor *a = pass.sampleBufferAttachments[0];
    a.sampleBuffer = g->et.buf[g->slot];
    a.startOfVertexSampleIndex = static_cast<NSUInteger>(i);
    a.endOfVertexSampleIndex = static_cast<NSUInteger>(i + 1);
    a.startOfFragmentSampleIndex = static_cast<NSUInteger>(i + 2);
    a.endOfFragmentSampleIndex = static_cast<NSUInteger>(i + 3);
}

// Commits what is recorded. `wait_done`: the CPU needs the results.
void submit(bool wait_done) {
    Draws &D = *g;
    flush_batch("submit");
    D.brk[4] += D.rec_color != nil;
    end_encoders();
    D.since_commit = 0;
    D.early_due = false;
    if (D.up_cb) {
        // Ahead of the frame's own command buffer: the queue runs them in commit order.
        if (D.up_blit) [D.up_blit endEncoding], D.up_blit = nil;
        id<MTLCommandBuffer> ucb = D.up_cb;
        D.up_cb = nil;
        Draws *d = &D;
        const std::uint64_t uno = D.frame_no;
        [ucb addCompletedHandler:^(id<MTLCommandBuffer> b) {
            hwmetal::gpu_span(b, hwmetal::GpuWork::Gs);
            std::lock_guard<std::mutex> lock(d->rec_mutex);
            if (d->records && b.GPUEndTime > b.GPUStartTime) d->gpu_iv[uno].push_back({b.GPUStartTime * 1000.0, b.GPUEndTime * 1000.0});
            if (b.status == MTLCommandBufferStatusError) {
                std::fprintf(stderr, "[hw] upload command buffer: %s\n", b.error.localizedDescription.UTF8String);
                d->async_failed = true;
            }
        }];
        [ucb commit];
    }
    if (!D.rec_cb) return;
    eager_copies();
    [D.rec_cb encodeSignalEvent:D.drawn_event value:D.cb_seq];
    id<MTLCommandBuffer> cb = D.rec_cb;
    D.rec_cb = nil;
    Draws *d = &D;
    const std::uint64_t no = D.frame_no;
    std::vector<Draws::ETime::Enc> encs;
    id<MTLCounterSampleBuffer> sbuf = nil;
    if (D.et.on) encs = std::move(D.et.encs[D.slot]), D.et.encs[D.slot].clear(), sbuf = D.et.buf[D.slot];
    g_target_count.store(static_cast<std::uint32_t>(D.colors.size() + D.depths.size()), std::memory_order_relaxed);
    const double committed = CACurrentMediaTime();
    [cb addCompletedHandler:^(id<MTLCommandBuffer> b) {
        note_cb(committed, b);
        hwmetal::gpu_span(b, hwmetal::GpuWork::Gs);
        {
            std::lock_guard<std::mutex> lock(d->rec_mutex);
            const double ms = (b.GPUEndTime - b.GPUStartTime) * 1000.0;
            if (d->records && ms > 0) d->gpu_iv[no].push_back({b.GPUStartTime * 1000.0, b.GPUEndTime * 1000.0});
            if (!encs.empty() && sbuf) {
                // Resolved here, before the slot's semaphore is signalled, so the next command buffer of the slot cannot overwrite the samples.
                NSData *data = [sbuf resolveCounterRange:NSMakeRange(0, encs.size() * 4)];
                const auto *ts = data ? static_cast<const MTLCounterResultTimestamp *>(data.bytes) : nullptr;
                auto &out = d->et.frames[no];
                std::uint64_t lo = ~0ull, hi = 0;
                const auto bad = [](std::uint64_t v) { return v == MTLCounterErrorValue || v == 0; };
                for (std::size_t i = 0; ts && i < encs.size(); ++i) {
                    std::uint64_t t[4] = {ts[4 * i].timestamp, ts[4 * i + 1].timestamp, ts[4 * i + 2].timestamp, ts[4 * i + 3].timestamp};
                    if (bad(t[0]) || bad(t[3]) || t[3] < t[0]) continue;
                    if (encs[i].kind == Draws::ETime::Draw || encs[i].kind == Draws::ETime::Pass) {
                        if (bad(t[1])) t[1] = t[0];
                        if (bad(t[2])) t[2] = t[0];
                    } else {
                        t[1] = t[0], t[2] = t[0];
                    }
                    out.push_back({encs[i].kind, encs[i].key, {t[0], t[1], t[2], t[3]}, encs[i].load});
                    lo = std::min(lo, t[0]), hi = std::max(hi, t[3]);
                }
                if (hi) d->et.cbs.push_back({no, ms, lo, hi, encs.size()});
            }
            if (b.status == MTLCommandBufferStatusError) {
                std::fprintf(stderr, "[hw] command buffer: %s\n", b.error.localizedDescription.UTF8String);
                d->async_failed = true;
            }
        }
        dispatch_semaphore_signal(d->inflight);
    }];
    [cb commit];
    D.recent.push_back({D.cb_seq, cb});
    while (D.recent.size() > static_cast<std::size_t>(Draws::kSlots)) D.recent.pop_front();
    if (wait_done) [cb waitUntilCompleted];
}

// The open command buffer records a write into `tex` (#105).
void wrote(id<MTLTexture> tex) {
    if (tex) g->wrote_at[(__bridge const void *)tex] = g->cb_seq;
}

// CPU-written bytes for a blit or a draw of the frame's command buffer.
Staged stage_alloc(std::size_t bytes, bool flush) {
    Draws &D = *g;
    if (flush) flush_batch("staging copy");  // (a full arena submits, which flushes the batch itself)
    cmd();
    bytes = (bytes + 255) & ~static_cast<std::size_t>(255);
    Staged s;
    if (bytes <= kArenaBytes) {
        if (D.arena_off + bytes > kArenaBytes) {
            // Full: what is recorded goes now, and the next command buffer takes another slot.
            submit(false);
            cmd();
        }
        __strong id<MTLBuffer> &a = D.arena[D.slot];
        if (!a) a = [D.device newBufferWithLength:kArenaBytes options:MTLResourceStorageModeShared];
        s.buf = D.arena[D.slot], s.off = D.arena_off;
        D.arena_off += bytes;
    } else {
        s.buf = [D.device newBufferWithLength:bytes options:MTLResourceStorageModeShared];
    }
    s.ptr = static_cast<std::uint8_t *>(s.buf.contents) + s.off;
    return s;
}

id<MTLBlitCommandEncoder> blit_enc(const char *why, id<MTLTexture> into) {
    Draws &D = *g;
    flush_batch(why);
    if (D.rec_blit && !read_pending(into)) return D.rec_blit;
    if (D.early_due) submit(false);  // an early commit that came due goes where the pass ends anyway (#298)
    D.brk[2] += D.rec_color != nil;
    end_encoders();
    id<MTLCommandBuffer> cb = cmd();
    wait_read(cb, into);
    @autoreleasepool {
        if (const int i = et_next(Draws::ETime::Blit, "blit: ", why); i >= 0) {
            MTLBlitPassDescriptor *bp = [MTLBlitPassDescriptor blitPassDescriptor];
            bp.sampleBufferAttachments[0].sampleBuffer = D.et.buf[D.slot];
            bp.sampleBufferAttachments[0].startOfEncoderSampleIndex = static_cast<NSUInteger>(i);
            bp.sampleBufferAttachments[0].endOfEncoderSampleIndex = static_cast<NSUInteger>(i + 3);
            D.rec_blit = [cb blitCommandEncoderWithDescriptor:bp];
        } else {
            D.rec_blit = [cb blitCommandEncoder];
        }
    }
    ++D.cur.blits;
    return D.rec_blit;
}

// The blit encoder of the frame's upload command buffer (#95): it does not end the open pass and is closed and committed by `submit`, ahead of the frame's command buffer. `cmd()` is
// called first so the sample slot of the timestamps is the frame's.
id<MTLBlitCommandEncoder> upload_enc() {
    Draws &D = *g;
    if (D.up_blit) return D.up_blit;
    cmd();
    @autoreleasepool {
        if (!D.up_cb) {
            D.up_cb = [D.queue commandBuffer];
            D.up_cb.label = @"GS texture uploads";
            ++D.cur.cbs;
        }
        if (const int i = et_next(Draws::ETime::Blit, "blit: texture upload (own command buffer)"); i >= 0) {
            MTLBlitPassDescriptor *bp = [MTLBlitPassDescriptor blitPassDescriptor];
            bp.sampleBufferAttachments[0].sampleBuffer = D.et.buf[D.slot];
            bp.sampleBufferAttachments[0].startOfEncoderSampleIndex = static_cast<NSUInteger>(i);
            bp.sampleBufferAttachments[0].endOfEncoderSampleIndex = static_cast<NSUInteger>(i + 3);
            D.up_blit = [D.up_cb blitCommandEncoderWithDescriptor:bp];
        } else {
            D.up_blit = [D.up_cb blitCommandEncoder];
        }
    }
    ++D.cur.blits;
    return D.up_blit;
}

// Bytes of the attachments a pass loads (`load`) or stores (every format of the targets is 4 bytes a pixel): Metal moves the whole attachment, scissor or not (#92).
std::uint64_t attachment_bytes(MTLRenderPassDescriptor *pass, bool load) {
    std::uint64_t n = 0;
    const auto add = [&](MTLRenderPassAttachmentDescriptor *a) {
        if (!a.texture) return;
        const bool hit = load ? a.loadAction == MTLLoadActionLoad : a.storeAction == MTLStoreActionStore;
        if (hit) n += static_cast<std::uint64_t>(a.texture.width) * a.texture.height * 4;
    };
    add(pass.colorAttachments[0]);
    add(pass.depthAttachment);
    return n;
}

// The GS buffer a texture holds, for the PS2_HW_ETIME table's draw-pass rows (#301): " fbp 0D2 psm 0" (" zbp" for depth), " atlas", or nothing.
std::string target_name(id<MTLTexture> tex) {
    Draws &D = *g;
    if (!tex) return "";
    if (tex == D.atlas.tex) return " atlas";
    for (const Target *t : D.all)
        if (t->tex == tex) {
            char b[40];
            std::snprintf(b, sizeof b, " %s %03X psm %X", t->depth ? "zbp" : "fbp", t->bp >> 5, t->psm);
            return b;
        }
    return "";
}

std::string pass_key(MTLRenderPassDescriptor *pass, const std::string &label) {
    id<MTLTexture> c = pass.colorAttachments[0].texture, z = pass.depthAttachment.texture;
    std::string k = label + ": ";
    if (c) k += "colour " + std::to_string(c.width) + "x" + std::to_string(c.height);
    if (c && z) k += " + ";
    if (z) k += "depth " + std::to_string(z.width) + "x" + std::to_string(z.height);
    return k;
}

// The per-pass-key rows of the traffic report; called only with PS2_HW_ETIME=1 (#283): the label strings and the map stay off the drawing thread otherwise.
void note_traffic(MTLRenderPassDescriptor *pass, const std::string &label, std::uint64_t bytes) {
    const std::string k = pass_key(pass, label);
    auto &e = g->traffic[k];
    ++e.first, e.second += bytes;
}

// A compute encoder (page loads that write a region of a target without a pass over it); a later encoder ends it.
id<MTLComputeCommandEncoder> comp_enc() {
    Draws &D = *g;
    flush_batch("compute");
    if (D.rec_comp) return D.rec_comp;
    if (D.early_due) submit(false);  // an early commit that came due goes where the pass ends anyway (#298)
    D.brk[3] += D.rec_color != nil;
    end_encoders();
    id<MTLCommandBuffer> cb = cmd();
    @autoreleasepool {
        if (const int i = et_next(Draws::ETime::Compute, "compute: Z32 pages from GS memory"); i >= 0) {
            MTLComputePassDescriptor *cp = [MTLComputePassDescriptor computePassDescriptor];
            cp.sampleBufferAttachments[0].sampleBuffer = D.et.buf[D.slot];
            cp.sampleBufferAttachments[0].startOfEncoderSampleIndex = static_cast<NSUInteger>(i);
            cp.sampleBufferAttachments[0].endOfEncoderSampleIndex = static_cast<NSUInteger>(i + 3);
            D.rec_comp = [cb computeCommandEncoderWithDescriptor:cp];
        } else {
            D.rec_comp = [cb computeCommandEncoder];
        }
        D.rec_comp.label = @"Z32 pages from GS memory";
    }
    ++D.cur.other_passes;
    return D.rec_comp;
}

// A render pass other than a draw pass (clears, page loads, conversions, snapshots); a later pass ends it.
id<MTLRenderCommandEncoder> pass_enc(MTLRenderPassDescriptor *pass, NSString *label) {
    Draws &D = *g;
    flush_batch("other pass");
    if (D.early_due) submit(false);  // an early commit that came due goes where the pass ends anyway (#298)
    D.brk[3] += D.rec_color != nil;
    end_encoders();
    id<MTLCommandBuffer> cb = cmd();
    wait_read(cb, pass.colorAttachments[0].texture);
    @autoreleasepool {
        if (D.et.on) et_render(pass, Draws::ETime::Pass, pass_key(pass, label ? std::string([label UTF8String]) : std::string("pass")));
        D.rec_enc = [cb renderCommandEncoderWithDescriptor:pass];
        D.rec_enc.label = label;
        wrote(pass.colorAttachments[0].texture), wrote(pass.depthAttachment.texture);
        ++D.cur.other_passes;
        D.cur.other_ld += attachment_bytes(pass, true), D.cur.other_st += attachment_bytes(pass, false);
        if (D.et.on) note_traffic(pass, label ? std::string([label UTF8String]) : std::string("pass"), attachment_bytes(pass, true) + attachment_bytes(pass, false));
    }
    return D.rec_enc;
}

// The pass draws go into: the same encoder while the attachments stay the same.
id<MTLRenderCommandEncoder> draw_enc_raw(id<MTLTexture> color, id<MTLTexture> depth) {
    Draws &D = *g;
    if (D.rec_enc && D.rec_color == color && D.rec_depth == depth) return D.rec_enc;
    if (D.rec_color) ++D.brk[D.rec_color != color ? 0 : 1];
    end_encoders();
    @autoreleasepool {
        MTLRenderPassDescriptor *pass = [MTLRenderPassDescriptor renderPassDescriptor];
        pass.colorAttachments[0].texture = color;
        pass.colorAttachments[0].loadAction = MTLLoadActionLoad;
        pass.colorAttachments[0].storeAction = MTLStoreActionStore;
        if (depth) {
            pass.depthAttachment.texture = depth;
            pass.depthAttachment.loadAction = MTLLoadActionLoad;
            pass.depthAttachment.storeAction = MTLStoreActionStore;
        }
        id<MTLCommandBuffer> cb = cmd();
        wait_read(cb, color);
        D.et.open = -1;
        if (D.et.on) {
            const std::size_t n = D.et.encs[D.slot].size();
            et_render(pass, Draws::ETime::Draw, pass_key(pass, "draw pass") + target_name(color ? color : depth));
            if (D.et.encs[D.slot].size() > n) D.et.open = static_cast<int>(n);
        }
        D.rec_enc = [cb renderCommandEncoderWithDescriptor:pass];
        D.rec_enc.label = @"GS draws";
        wrote(color), wrote(depth);
        D.rec_color = color, D.rec_depth = depth;
        ++D.cur.draw_passes;
        D.cur.draw_ld += attachment_bytes(pass, true), D.cur.draw_st += attachment_bytes(pass, false);
        if (D.et.on) note_traffic(pass, "GS draws", attachment_bytes(pass, true) + attachment_bytes(pass, false));
    }
    return D.rec_enc;
}

// Loads and conversions that join a draw pass come through here: the pending batch is recorded first, so the order of the stream holds. `why` tags the pass's row of the
// PS2_HW_ETIME table, once per pass.
id<MTLRenderCommandEncoder> draw_enc(id<MTLTexture> color, id<MTLTexture> depth, const char *why) {
    flush_batch("page load or conversion");
    if (g->early_due && !(g->rec_enc && g->rec_color == color && g->rec_depth == depth)) submit(false);  // (#298) only where the open pass ends
    id<MTLRenderCommandEncoder> enc = draw_enc_raw(color, depth);
    if (Draws &D = *g; D.et.on && D.et.open >= 0 && static_cast<std::size_t>(D.et.open) < D.et.encs[D.slot].size()) {
        std::string &k = D.et.encs[D.slot][static_cast<std::size_t>(D.et.open)].key;
        const std::string tag = std::string(" +") + why;
        if (k.find(tag) == std::string::npos) k += tag;
    }
    g->bound.clear();  // the caller sets state of its own (#282)
    return enc;
}

void wait(id<MTLCommandBuffer> cb, meters::Wait what, const char *why) {
    const auto t0 = std::chrono::steady_clock::now();
    submit(false);  // what is recorded goes first
    const auto t1 = std::chrono::steady_clock::now();
    [cb commit];
    block_on(cb, what, why);
    if (g_trace_waits) {
        const auto t2 = std::chrono::steady_clock::now();
        WaitStat &w = g_wait_stats[g_wait_reason.empty() ? "other" : g_wait_reason];
        ++w.n;
        w.ns += std::chrono::duration_cast<std::chrono::nanoseconds>(t2 - t0).count();
        w.own_ns += std::chrono::duration_cast<std::chrono::nanoseconds>(t2 - t1).count();
        w.gpu_ms += (cb.GPUEndTime - cb.GPUStartTime) * 1000.0;
        add_wait(std::chrono::duration<double, std::milli>(t2 - t0).count());
        ++g_wait_frame_n;
    }
    if (cb.status == MTLCommandBufferStatusError) {
        std::fprintf(stderr, "[hw] command buffer: %s\n", cb.error.localizedDescription.UTF8String);
        g->failed = true;
    }
    hwmetal::gpu_span(cb, hwmetal::GpuWork::Gs);
    const double ms = (cb.GPUEndTime - cb.GPUStartTime) * 1000.0;
    if (ms > 0) g->totals.gpu_ms += ms;
}

}  // namespace ps2::gs::hwdraw::detail

namespace ps2::gs::hwdraw {

// A pipeline key in words, for the pass rows below (#367): primitive, texture source, blend equation (the GS's A B C D) and who blends, tests.
static std::string key_text(std::uint64_t pack) {
    const PipeKey k = PipeKey::unpack(pack);
    static constexpr const char *prim[4] = {"point", "line", "tri", "sprite"}, *cs[4] = {"Cs", "Cd", "0", "?"}, *as[4] = {"As", "Ad", "FIX", "?"};
    std::string t = prim[k.prim & 3];
    if (k.tme) t += " tex" + std::to_string(k.tsrc) + (k.bilinear ? " bilinear" : "") + (k.mip ? " mip" : "");
    if (k.fixed) t += " pipeline blend";
    else if (k.abe) t += std::string(" (") + cs[k.abcd & 3] + "-" + cs[(k.abcd >> 2) & 3] + ")*" + as[(k.abcd >> 4) & 3] + "+" + cs[(k.abcd >> 6) & 3];
    if (k.fetch) t += " fetch";
    if (k.ate) t += " ate" + std::to_string(k.atst);
    if (k.fge) t += " fog";
    if (k.wmask != 15) t += " mask" + std::to_string(k.wmask);
    return t;
}

// ---- Per-encoder timestamps report (#94) ----
// Per frame with 50+ draws: the encoders are sorted by the end of their last stage, and each is charged the time from the previous encoder's end (or the frame's first start) to its own
// end, so the charges add up to the frame's GPU time exactly. Apple GPUs overlap the vertex work of later passes with the fragment work of earlier ones, so a span from the start of
// the vertex stage to the end of the fragment stage includes waiting; the fragment span (start to end of the fragment stage) is the nearest to the pass's own cost, and is printed apart.
void et_report() {
    Draws &D = *g;
    if (!D.et.on) return;
    MTLTimestamp cpu1 = 0, gpu1 = 0;
    [D.device sampleTimestamps:&cpu1 gpuTimestamp:&gpu1];
    const double up1 = static_cast<double>(meters::now_ns());
    // The CPU timestamp of sampleTimestamps is already in nanoseconds on this GPU (not mach ticks): checked against GPUEndTime - GPUStartTime below.
    const double ns_per_tick = gpu1 > D.et.gpu0 ? static_cast<double>(cpu1 - D.et.cpu0) / static_cast<double>(gpu1 - D.et.gpu0) : 0.0;
    if (ns_per_tick <= 0) {
        std::fprintf(stderr, "[hw] encoder timestamps (#94): the GPU clock did not advance, no report\n");
        return;
    }
    const double ms_per_tick = ns_per_tick * 1e-6;
    // (#355) The render thread's wait behind a stretch [a, b] (GPU ticks) with no encoder running: the wait ends when the GPU is done, and the GPU then idles until the CPU has
    // recorded and committed more. The one with the longest part between just before the stretch and its end; null when the thread waited for nothing there.
    const auto wait_behind = [&](std::uint64_t a, std::uint64_t b) -> const meters::WaitRec * {
        const auto up = [&](std::uint64_t tick) { return up1 - (static_cast<double>(gpu1) - static_cast<double>(tick)) * ns_per_tick; };
        constexpr double kBefore = 0.3e6;  // ns
        const double lo = up(a) - kBefore, hi = up(b);
        const auto &log = meters::g_wait_log;  // in time order, one after the other
        const meters::WaitRec *best = nullptr;
        double most = 0;
        for (auto it = std::lower_bound(log.begin(), log.end(), lo, [](const meters::WaitRec &w, double t) { return static_cast<double>(w.t1) < t; });
             it != log.end() && static_cast<double>(it->t0) < hi; ++it)
            if (const double part = std::min(hi, static_cast<double>(it->t1)) - std::max(lo, static_cast<double>(it->t0)); part > most) most = part, best = &*it;
        return best;
    };
    struct Agg {
        Draws::ETime::Kind kind = Draws::ETime::Draw;
        double n = 0, charge = 0, frag = 0, vert = 0, shared = 0;
    };
    std::map<std::string, Agg> by_key;
    // (#367) The draw passes one by one: the same key's passes of a frame by their order in it, with what each draws.
    struct PassAgg {
        double n = 0, frag = 0, shared = 0;
        Draws::ETime::Load load;
    };
    std::map<std::pair<std::string, int>, PassAgg> by_pass;
    Agg by_kind[4];
    double frames = 0, window = 0;
    // (#346) The slowest sampled frames with their costliest encoder keys: the sums below mix the seconds that drop with the calm ones.
    struct Slow {
        std::uint64_t no;
        double window, gpu_ms;
        std::uint64_t draws;
        double busy = 0, max_gap = 0, frag = 0;  // ms: some encoder running (union), longest stretch with none, sum of fragment spans
        std::string gap_why;  // the wait behind that stretch
        double alloc_mb = 0, alloc_delta = 0;  // GPU memory at the frame's end and its change since the frame recorded before
        std::uint32_t targets = 0;
        std::vector<std::pair<std::string, double>> top;  // key, charged ms
    };
    std::vector<Slow> slow;
    std::lock_guard<std::mutex> lock(D.rec_mutex);
    for (const Draws::FrameRec &f : D.frame_recs) {
        if (f.draws < 50) continue;
        const auto it = D.et.frames.find(f.no);
        if (it == D.et.frames.end() || it->second.empty()) continue;
        std::vector<const Draws::ETime::Rec *> recs;
        std::uint64_t first = ~0ull;
        for (const Draws::ETime::Rec &r : it->second) recs.push_back(&r), first = std::min(first, r.t[0]);
        std::map<const Draws::ETime::Rec *, PassAgg *> pass_of;
        std::map<std::string, int> nth;
        for (const Draws::ETime::Rec *r : recs)
            if (r->kind == Draws::ETime::Draw) {
                PassAgg &p = by_pass[{r->key, nth[r->key]++}];
                p.n += 1, p.frag += static_cast<double>(r->t[3] - r->t[2]) * ms_per_tick, p.load.add(r->load);
                pass_of[r] = &p;
            }
        std::sort(recs.begin(), recs.end(), [](const auto *a, const auto *b) { return a->t[3] < b->t[3]; });
        std::uint64_t prev = first;
        std::map<std::string, double> frame_charge;
        // (#355) In the frame's own list, the idle time before an encoder goes to the wait behind it, not to the encoder (the texture upload that follows a write-back).
        std::vector<std::uint64_t> starts(recs.size());  // the earliest start from this encoder on
        for (std::size_t i = recs.size(); i-- > 0;) starts[i] = std::min(recs[i]->t[0], i + 1 < recs.size() ? starts[i + 1] : ~0ull);
        for (std::size_t i = 0; i < recs.size(); ++i) {
            const Draws::ETime::Rec *r = recs[i];
            const double charge = r->t[3] > prev ? static_cast<double>(r->t[3] - prev) * ms_per_tick : 0.0;
            double idle = 0;
            if (starts[i] > prev) {
                idle = static_cast<double>(starts[i] - prev) * ms_per_tick;
                const meters::WaitRec *w = wait_behind(prev, starts[i]);
                frame_charge[w ? "idle after " + w->why : "idle, no CPU wait"] += idle;
            }
            frame_charge[r->key] += charge - idle;
            const double frag = static_cast<double>(r->t[3] - r->t[2]) * ms_per_tick, vert = static_cast<double>(r->t[1] - r->t[0]) * ms_per_tick;
            for (Agg *a : {&by_key[r->key], &by_kind[r->kind]}) a->n += 1, a->charge += charge, a->frag += frag, a->vert += vert;
            by_key[r->key].kind = r->kind;
            prev = std::max(prev, r->t[3]);
        }
        {
            // Shared (#301): each instant of the frame's fragment spans (blit and compute: start to end) split equally among the encoders running then, so overlapping spans are not
            // counted twice and the column adds up to the time the GPU had fragment, blit or compute work.
            std::vector<std::pair<std::uint64_t, int>> ev;  // (time, +1 + index or -1 - index)
            for (std::size_t i = 0; i < recs.size(); ++i) {
                const std::uint64_t a = recs[i]->kind == Draws::ETime::Draw || recs[i]->kind == Draws::ETime::Pass ? recs[i]->t[2] : recs[i]->t[0];
                if (recs[i]->t[3] > a) ev.push_back({a, static_cast<int>(i) + 1}), ev.push_back({recs[i]->t[3], -static_cast<int>(i) - 1});
            }
            std::sort(ev.begin(), ev.end());
            std::vector<int> on;
            for (std::size_t e = 0; e < ev.size(); ++e) {
                if (e && !on.empty() && ev[e].first > ev[e - 1].first) {
                    const double dt = static_cast<double>(ev[e].first - ev[e - 1].first) * ms_per_tick / static_cast<double>(on.size());
                    for (const int i : on) {
                        const Draws::ETime::Rec *r = recs[static_cast<std::size_t>(i)];
                        by_key[r->key].shared += dt, by_kind[r->kind].shared += dt;
                        if (const auto p = pass_of.find(r); p != pass_of.end()) p->second->shared += dt;
                    }
                }
                if (ev[e].second > 0) on.push_back(ev[e].second - 1);
                else on.erase(std::find(on.begin(), on.end(), -ev[e].second - 1));
            }
        }
        window += static_cast<double>(prev - first) * ms_per_tick;
        frames += 1;
        Slow s{f.no, static_cast<double>(prev - first) * ms_per_tick, f.gpu_ms, f.draws, 0.0, 0.0, 0.0, {}, f.alloc_mb, 0.0, f.targets, {}};
        {
            const std::size_t at = static_cast<std::size_t>(&f - D.frame_recs.data());
            s.alloc_delta = at ? f.alloc_mb - D.frame_recs[at - 1].alloc_mb : 0.0;
        }
        {
            // Idle or slow? The union of [first sample, end] over the frame's encoders is the time the GPU had an encoder running; the rest of the window is the GPU waiting
            // (for a dependency, another queue, the CPU). A slow pass shows as long spans, a stall as idle time between them.
            std::vector<std::pair<std::uint64_t, std::uint64_t>> iv;
            for (const Draws::ETime::Rec *r : recs) {
                if (r->t[3] > r->t[0]) iv.push_back({r->t[0], r->t[3]});
                const bool scene = r->kind == Draws::ETime::Draw || r->kind == Draws::ETime::Pass;
                s.frag += static_cast<double>(r->t[3] - (scene ? r->t[2] : r->t[0])) * ms_per_tick;
            }
            std::sort(iv.begin(), iv.end());
            std::uint64_t end = first, gap_a = 0, gap_b = 0;
            for (const auto &p : iv) {
                if (p.first > end) {
                    if (p.first - end > gap_b - gap_a) gap_a = end, gap_b = p.first;
                    end = p.first;
                }
                if (p.second > end) s.busy += static_cast<double>(p.second - end) * ms_per_tick, end = p.second;
            }
            s.max_gap = static_cast<double>(gap_b - gap_a) * ms_per_tick;
            if (const meters::WaitRec *w = gap_b ? wait_behind(gap_a, gap_b) : nullptr) s.gap_why = ", after " + w->why;
        }
        s.top.assign(frame_charge.begin(), frame_charge.end());
        std::sort(s.top.begin(), s.top.end(), [](const auto &a, const auto &b) { return a.second > b.second; });
        if (s.top.size() > 4) s.top.resize(4);
        slow.push_back(std::move(s));
    }
    if (frames == 0) {
        std::fprintf(stderr, "[hw] encoder timestamps (#94): no frame with 50+ draws was sampled\n");
        return;
    }
    double cb_ms = 0, cb_span = 0, cb_n = 0;
    for (const Draws::ETime::Cb &c : D.et.cbs) cb_ms += c.cb_ms, cb_span += static_cast<double>(c.t1 - c.t0) * ms_per_tick, cb_n += 1;
    std::fprintf(
        stderr,
        "[hw] encoder timestamps (#94): %.0f frames, first start to last end %.2f ms per frame; per command buffer GPUEndTime - GPUStartTime %.2f ms against first start to last end %.2f ms (%.0f command buffers); "
        "%llu encoders beyond the sample buffer; GPU clock %.3f ns per tick\n",
        frames, window / frames, cb_n ? cb_ms / cb_n : 0.0, cb_n ? cb_span / cb_n : 0.0, cb_n, static_cast<unsigned long long>(D.et.unsampled), ns_per_tick);
    const char *kind_names[4] = {"draw passes", "other render passes", "compute", "blit encoders"};
    double shared = 0;
    for (int k = 0; k < 4; ++k) {
        std::fprintf(stderr, "[hw]   %-22s %6.1f per frame, charged %6.2f ms, fragment spans %6.2f ms, vertex spans %6.2f ms, shared %6.2f ms\n", kind_names[k],
                     by_kind[k].n / frames, by_kind[k].charge / frames, by_kind[k].frag / frames, by_kind[k].vert / frames, by_kind[k].shared / frames);
        shared += by_kind[k].shared;
    }
    std::fprintf(stderr, "[hw]   shared: fragment (blit, compute) spans with overlaps split, %.2f ms per frame in all; rows below by shared\n", shared / frames);
    std::vector<std::pair<std::string, Agg>> rows(by_key.begin(), by_key.end());
    std::sort(rows.begin(), rows.end(), [](const auto &a, const auto &b) { return a.second.shared > b.second.shared; });
    for (std::size_t i = 0; i < rows.size() && i < 40; ++i)
        std::fprintf(stderr, "[hw]   %-86s %6.1f per frame, charged %6.2f ms, fragment %6.2f ms, vertex %6.2f ms, shared %6.2f ms\n", rows[i].first.c_str(),
                     rows[i].second.n / frames, rows[i].second.charge / frames, rows[i].second.frag / frames, rows[i].second.vert / frames, rows[i].second.shared / frames);
    std::vector<std::pair<std::pair<std::string, int>, PassAgg>> passes(by_pass.begin(), by_pass.end());
    std::sort(passes.begin(), passes.end(), [](const auto &a, const auto &b) { return a.second.shared > b.second.shared; });
    std::fprintf(
        stderr,
        "[hw]   draw passes one by one (#367): the n-th pass of its row in the frame, shared and fragment ms per frame; per pass draws and GS Mpx (bounding boxes), those of the "
        "framebuffer fetch by first reason, the largest pipeline keys:\n");
    for (std::size_t i = 0; i < passes.size() && i < 16; ++i) {
        const PassAgg &p = passes[i].second;
        std::fprintf(stderr, "[hw]     %s #%d: %.2f per frame, shared %.2f ms, fragment %.2f ms; %.0f draws %.2f Mpx", passes[i].first.first.c_str(), passes[i].first.second + 1,
                     p.n / frames, p.shared / frames, p.frag / frames, p.load.draws / p.n, p.load.px / p.n / 1e6);
        for (int w = 0; w < 9; ++w)
            if (p.load.fetch_draws[w]) std::fprintf(stderr, "; fetch %s %.0f %.2f", kFetchWhy[w], p.load.fetch_draws[w] / p.n, p.load.fetch_px[w] / p.n / 1e6);
        std::vector<std::pair<std::uint64_t, std::pair<std::uint64_t, std::uint64_t>>> keys(p.load.keys.begin(), p.load.keys.end());
        std::sort(keys.begin(), keys.end(), [](const auto &a, const auto &b) { return a.second.second > b.second.second; });
        for (std::size_t j = 0; j < keys.size() && j < 5; ++j)
            std::fprintf(stderr, " | %s %.0f %.2f", key_text(keys[j].first).c_str(), keys[j].second.first / p.n, keys[j].second.second / p.n / 1e6);
        std::fprintf(stderr, "\n");
    }
    std::sort(slow.begin(), slow.end(), [](const Slow &a, const Slow &b) { return a.window > b.window; });
    std::size_t over8 = 0;
    for (const Slow &s : slow) over8 += s.window > 8.0;
    std::fprintf(
        stderr,
        "[hw] slowest sampled frames (#346): %zu of %zu with first start to last end over 8 ms; per frame: window, GPU running (an encoder active), idle (none), longest idle "
        "gap and the CPU wait behind it, fragment work, draws, GPU memory and its change since the frame before, targets alive, charged ms by encoder:\n",
        over8, slow.size());
    for (std::size_t i = 0; i < slow.size() && i < 24; ++i) {
        const Slow &s = slow[i];
        std::fprintf(stderr, "[hw]   frame %llu  %6.2f ms: running %6.2f, idle %6.2f (longest gap %6.2f%s), fragment %6.2f, %llu draws, GPU memory %.0f MB (%+.1f), %u targets ",
                     static_cast<unsigned long long>(s.no), s.window, s.busy, s.window - s.busy, s.max_gap, s.gap_why.c_str(), s.frag, static_cast<unsigned long long>(s.draws),
                     s.alloc_mb, s.alloc_delta, s.targets);
        for (const auto &t : s.top) std::fprintf(stderr, " | %s %.2f", t.first.c_str(), t.second);
        std::fprintf(stderr, "\n");
    }
    // Every encoder of a frame with its start, vertex span, fragment span and the idle time before it, all in ms from the frame's first sample.
    const auto full = [&](std::uint64_t no) {
        const auto it = D.et.frames.find(no);
        if (it == D.et.frames.end()) return;
        std::vector<const Draws::ETime::Rec *> recs;
        std::uint64_t first = ~0ull;
        for (const Draws::ETime::Rec &r : it->second) recs.push_back(&r), first = std::min(first, r.t[0]);
        std::sort(recs.begin(), recs.end(), [](const auto *a, const auto *b) { return a->t[0] < b->t[0]; });
        std::uint64_t draws = 0;
        for (const Draws::FrameRec &f : D.frame_recs)
            if (f.no == no) draws = f.draws;
        std::fprintf(stderr, "[hw]   frame %llu in full (%llu draws): start, vertex ms, fragment start, fragment ms, end, idle before (all ms from the first sample)\n",
                     static_cast<unsigned long long>(no), static_cast<unsigned long long>(draws));
        std::uint64_t end = first;
        for (const Draws::ETime::Rec *r : recs) {
            const auto ms = [&](std::uint64_t a, std::uint64_t b) { return b > a ? static_cast<double>(b - a) * ms_per_tick : 0.0; };
            const meters::WaitRec *w = r->t[0] > end ? wait_behind(end, r->t[0]) : nullptr;
            std::fprintf(stderr, "[hw]     %7.2f  v %6.2f  f@%7.2f %6.2f  end %7.2f  idle %6.2f  %s%s%s\n", ms(first, r->t[0]), ms(r->t[0], r->t[1]), ms(first, r->t[2]),
                         ms(r->t[2], r->t[3]), ms(first, r->t[3]), ms(end, r->t[0]), r->key.c_str(), w ? "  <- after " : "", w ? w->why.c_str() : "");
            end = std::max(end, r->t[3]);
        }
    };
    for (std::size_t i = 0; i < slow.size() && i < 3; ++i) full(slow[i].no);
    // (#347) PS2_HW_ETIME_FULL=a-b,c: these frames in full as well, to set a screen's entry frames next to a steady one.
    if (const char *e = std::getenv("PS2_HW_ETIME_FULL")) {
        for (const char *p = e; *p;) {
            char *q = nullptr;
            const std::uint64_t a = std::strtoull(p, &q, 10);
            std::uint64_t b = a;
            if (q == p) break;
            if (*q == '-') p = q + 1, b = std::strtoull(p, &q, 10);
            for (std::uint64_t no = a; no <= b && no < a + 64; ++no) full(no);
            p = *q == ',' ? q + 1 : q;
            if (q == p && *p) break;
        }
    }
}

CbTotals cb_totals() {
    CbTotals t;
    const auto ms = [](const std::atomic<std::uint64_t> &us) { return static_cast<double>(us.load(std::memory_order_relaxed)) / 1000.0; };
    t.n = g_cb_n.load(std::memory_order_relaxed);
    t.queue_ms = ms(g_cb_queue_us), t.sched_ms = ms(g_cb_sched_us), t.run_ms = ms(g_cb_run_us), t.callback_ms = ms(g_cb_callback_us);
    t.queue_max_ms = static_cast<double>(g_cb_queue_max_us.exchange(0, std::memory_order_relaxed)) / 1000.0;
    t.callback_max_ms = static_cast<double>(g_cb_callback_max_us.exchange(0, std::memory_order_relaxed)) / 1000.0;
    t.targets = g_target_count.load(std::memory_order_relaxed);
    t.textures = g_tex_count.load(std::memory_order_relaxed), t.texture_mb = static_cast<double>(g_tex_bytes.load(std::memory_order_relaxed)) / (1024.0 * 1024.0);
    if (g && g->device) t.alloc_mb = static_cast<double>(g->device.currentAllocatedSize) / (1024.0 * 1024.0);
    return t;
}

void waits_report() {
    if (!g) return;
    std::fprintf(stderr, "[hw] texture cache (#366): %llu textures made, %llu evicted, %llu full clears, at most %.0f MB, %zu textures and %.0f MB at the end\n",
                 static_cast<unsigned long long>(g->totals.tex_misses), static_cast<unsigned long long>(g->totals.tex_evicted),
                 static_cast<unsigned long long>(g->totals.tex_clears), g->totals.tex_bytes_max / 1048576.0, g->textures.size(), g->texture_bytes / 1048576.0);
    if (g_trace_waits)
        std::fprintf(stderr, "[waits] primitives drawn %llu, %llu of them the next of a run with one setup (#103: not planned again)\n",
                     static_cast<unsigned long long>(g->totals.drawn), static_cast<unsigned long long>(g->totals.fast));
    if (g_trace_waits)
        std::fprintf(
            stderr,
            "[waits] write-backs (#105): %llu waited for all recorded work, %llu read on their own queue (%llu of them waited for the buffer that wrote the target: %.0f ms; the reads themselves %.0f ms), %llu read eager copies (%llu waited for the copy); %llu copies, %.1f MB per frame; %llu download refreshes put off to vblank (%llu waited there)\n",
            static_cast<unsigned long long>(g->totals.b_drained), static_cast<unsigned long long>(g->totals.b_own_queue),
            static_cast<unsigned long long>(g->totals.b_waited_writer), g->totals.b_writer_ns / 1e6, g->totals.b_own_ns / 1e6,
            static_cast<unsigned long long>(g->totals.b_from_copy), static_cast<unsigned long long>(g->totals.b_copy_waited), static_cast<unsigned long long>(g->totals.b_copies),
            g->totals.b_copy_bytes / 1048576.0 / std::max<double>(1.0, static_cast<double>(g_wait_per_frame.size())), static_cast<unsigned long long>(g->totals.b_dl_deferred),
            static_cast<unsigned long long>(g->totals.b_dl_waited));
    if (g_trace_waits) {
        const double frames = std::max<double>(1.0, static_cast<double>(g_wait_per_frame.size()));
        std::fprintf(
            stderr,
            "[waits] drawing thread waits on the GPU, per reason (%zu frames): count/frame, wall ms/frame (all of wait(): commit what is recorded, then the buffer), ms/frame after the commit, GPU ms/frame of the waited buffer itself\n",
            g_wait_per_frame.size());
        std::vector<std::pair<std::string, WaitStat>> rows(g_wait_stats.begin(), g_wait_stats.end());
        std::sort(rows.begin(), rows.end(), [](const auto &a, const auto &b) { return a.second.ns > b.second.ns; });
        double tn = 0, tms = 0;
        for (const auto &r : rows) {
            std::fprintf(stderr, "[waits]   %-56s %7.2f  %7.3f ms  %7.3f ms  %6.3f ms   write_back in all %6.3f ms\n", r.first.c_str(), r.second.n / frames,
                         r.second.ns / 1e6 / frames, r.second.own_ns / 1e6 / frames, r.second.gpu_ms / frames, r.second.wb_ns / 1e6 / frames);
            tn += r.second.n, tms += r.second.ns / 1e6;
        }
        std::fprintf(stderr, "[waits]   total %.2f waits and %.3f ms per frame\n", tn / frames, tms / frames);
        {
            // The GPU's busy time: the union of the command buffers' intervals (the frames' and the uploads'), plus the waited buffers' own time.
            submit(true);
            std::vector<std::pair<double, double>> all;
            {
                std::lock_guard<std::mutex> lock(g->rec_mutex);
                for (const auto &kv : g->gpu_iv) all.insert(all.end(), kv.second.begin(), kv.second.end());
            }
            std::sort(all.begin(), all.end());
            double busy = 0, end = -1, first = all.empty() ? 0 : all.front().first, last = 0;
            for (const auto &iv : all) {
                busy += iv.second - std::max(iv.first, end) > 0 ? iv.second - std::max(iv.first, end) : 0;
                end = std::max(end, iv.second);
                last = std::max(last, iv.second);
            }
            std::fprintf(
                stderr,
                "[waits]   GPU busy %.2f ms per frame in %.1f command buffers per frame (%.0f ms between the first start and the last end), plus %.2f ms per frame in the waited buffers\n",
                busy / frames, all.size() / frames, last - first, g->totals.gpu_ms / frames);
        }
        std::vector<double> ms;
        for (const auto &f : g_wait_per_frame) ms.push_back(f.first);
        std::sort(ms.begin(), ms.end());
        if (!ms.empty()) std::fprintf(stderr, "[waits]   wait ms per frame: p50 %.2f p90 %.2f max %.2f\n", ms[ms.size() / 2], ms[ms.size() * 9 / 10], ms.back());
    }
    if (g->accum.on)
        std::fprintf(
            stderr,
            "[hw] jittered supersampling (#347): %llu renders not drawn (%llu primitives), %llu averaging reads moved (%llu primitives not a copy, drawn unmoved), %llu skipped renders lost\n",
            static_cast<unsigned long long>(g->accum.renders), static_cast<unsigned long long>(g->accum.skipped), static_cast<unsigned long long>(g->accum.reads),
            static_cast<unsigned long long>(g->accum.uncopied), static_cast<unsigned long long>(g->accum.lost));
    // PS2_HW_ETIME=1 in a game run (#108): the per-encoder table of the frames drawn, as gs-replay prints it (`gs-replay --hw-game` matches the game's GPU time since #117).
    if (g->et.on) {
        settle("exit");
        submit(true);
        et_report();
        const Draws::Atlas &A = g->atlas;
        std::fprintf(stderr, "[hw] colour-tile atlas (#367): %u slots, %llu used in %llu epochs, at most %u in one; %llu laps, %llu pixels read before a draw covered them\n",
                     A.cols * A.rows, static_cast<unsigned long long>(A.slots), static_cast<unsigned long long>(A.epochs), A.used_max, static_cast<unsigned long long>(A.wraps),
                     static_cast<unsigned long long>(A.uncovered));
        const double n = std::max<double>(1.0, static_cast<double>(g->frame_recs.size()));
        {
            std::vector<std::pair<std::uint32_t, PxStat>> rows(g_px.begin(), g_px.end());
            std::sort(rows.begin(), rows.end(), [](const auto &a, const auto &b) { return a.second.px > b.second.px; });
            const double sc = g->options.scale_x * g->options.scale_y;
            std::fprintf(
                stderr,
                "[hw] primitive rectangles by frame buffer, per frame (GS pixels, bounding boxes; x%.2f at the scale): draws, Mpx, share that blends / textures / tests alpha / tests Z / tests DATE\n",
                sc);
            for (std::size_t i = 0; i < rows.size() && i < 6; ++i) {
                const PxStat &s = rows[i].second;
                const double px = std::max<double>(1.0, static_cast<double>(s.px));
                std::fprintf(stderr, "[hw]   fbp %03X  %7.0f draws  %7.2f Mpx   %3.0f%% %3.0f%% %3.0f%% %3.0f%% %3.0f%%\n", rows[i].first / 32, s.draws / n, s.px / n / 1e6,
                             100.0 * s.abe / px, 100.0 * s.tme / px, 100.0 * s.ate / px, 100.0 * s.zte / px, 100.0 * s.date / px);
                std::string fw;
                for (int w = 0; w < 9; ++w)
                    if (s.fetch_draws[w]) {
                        char buf[96];
                        std::snprintf(buf, sizeof buf, " %s %.0f draws %.2f Mpx,", kFetchWhy[w], s.fetch_draws[w] / n, s.fetch_px[w] / n / 1e6);
                        fw += buf;
                    }
                if (!fw.empty()) std::fprintf(stderr, "[hw]     framebuffer fetch by first reason (#300):%s\n", fw.c_str());
            }
        }
        std::fprintf(
            stderr,
            "[hw] draw passes ended by, per frame (%.0f frames): another colour target %.1f, depth attachment change %.1f, blit %.1f, another pass %.1f, submit (early commit, vblank, wait) %.1f\n",
            n, g->brk[0] / n, g->brk[1] / n, g->brk[2] / n, g->brk[3] / n, g->brk[4] / n);
    }
    if (g_batch_census) {
        if (!g->et.on) settle("exit"), submit(true);
        const double n = std::max<double>(1.0, static_cast<double>(g->frame_recs.size()));
        std::vector<std::pair<std::string, std::uint64_t>> rows(g->flushes.begin(), g->flushes.end());
        std::sort(rows.begin(), rows.end(), [](const auto &a, const auto &b) { return a.second > b.second; });
        double calls = 0, draws = 0, cbs = 0;
        for (const Draws::FrameRec &f : g->frame_recs) calls += f.calls, draws += f.draws, cbs += f.cbs;
        std::fprintf(stderr, "[hw] PS2_HW_BATCHES: draws %.1f, draw calls %.1f, command buffers %.1f per frame (%.0f frames); batches ended by, per frame:\n", draws / n, calls / n,
                     cbs / n, n);
        std::size_t sets = 0;
        for (const auto &r : rows) {
            if (r.first.rfind("state set: ", 0) == 0 && ++sets > 25) continue;
            std::fprintf(stderr, "[hw]   %8.1f  %s\n", r.second / n, r.first.c_str());
        }
    }
}

}  // namespace ps2::gs::hwdraw
