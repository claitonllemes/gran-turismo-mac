// gs-replay --metal prototype (#56), after the replay: `run` times the recorded frames on the GPU per scale and schedule,
// `pass_cost` measures what a render pass costs, `lut_check` checks GT4's colour LUT loop on its own (#75), and the PPM dump.
// Recording is in proto_record.mm; what the proto*.mm files share is in proto_state.hpp (#293).

#include "proto_state.hpp"

namespace ps2::gs::hwproto {

namespace detail {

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

}  // namespace detail

using namespace detail;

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

}  // namespace ps2::gs::hwproto
