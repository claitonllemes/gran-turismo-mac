// The hw renderer's entry points (draw.hpp): start, the per-primitive before()/after() with the checked runs' exact model, display
// and transfer events, downloads, the end-of-run report and the self-test. The rest is in the draw_*.mm files (#261).

#include "draw_state.hpp"

namespace ps2::gs::hwdraw {

bool g_on = false;

namespace {

// (#314) Every entry point but upload_done: an upload a target takes whose pixels did not all come before the GS took something else is loaded now.
inline void uploads_now() {
    if (!g->ups.empty()) apply_uploads(true);
}

}  // namespace

void upload_done() {
    if (g && !g->ups.empty()) apply_uploads(false);
}

bool start(const Options &o) {
    if (g) return true;
    if (!hwmetal::active()) return false;
    @autoreleasepool {
        auto *d = new Draws;
        std::memset(d->batch.clut, 0, sizeof d->batch.clut);  // left uninitialised by Batch (only a range of it is written per batch): what the GPU gets stays deterministic
        d->options = o;
        d->base_y = o.scale_y;
        // (#347) GT4's jittered supersampling drawn once and read at the jitter offsets, above 2x in game runs (not with PS2_HW_CPU's reference rasteriser).
        // PS2_HW_ALL_RENDERS=1 draws every render as the GS does, to compare against the game's own picture.
        d->accum.on = !o.check && o.cpu_off && o.scale_x >= 2.0 && o.scale_y >= 2.0 && !std::getenv("PS2_HW_ALL_RENDERS");
        d->device = hwmetal::device();
        // (#339) The frame command buffers get a queue of their own. On the window passes' queue a frame buffer's completion reached the CPU ~13 ms after the GPU ended it
        // while the GPU was nearly idle (one write-back per frame waits for it: 30 fps), though a buffer on the write-back queue below completes in 0.25 ms. PS2_HW_SHARED_QUEUE=1
        // puts them back on the shared one to compare. With that wait gone (#351) the queue still pays at 5x (#352, Tokyo windowed, 5 runs each): on the shared one the GPU was
        // busy the whole 16.7 ms in 3 runs, on its own never over 14.3. Nothing orders the two queues but `drawn_event` (#371): a read-out made while the frame buffer that drew its target was still
        // held back showed the target as it was before (undefined when new: a wholly magenta or black first frame; one frame old after that).
        d->queue = std::getenv("PS2_HW_SHARED_QUEUE") ? hwmetal::queue() : [d->device newCommandQueue];
        d->queue.label = @"GS frames";
        d->back_queue = [d->device newCommandQueue];
        d->back_queue.label = @"GS write-backs";
        d->drawn_event = [d->device newEvent];
        d->read_event = [d->device newEvent];
        d->ring = hwmetal::vertex_ring_buffer();
        d->inflight = dispatch_semaphore_create(Draws::kSlots);
        // Texture replacement (#240): the launcher's "Sharp text" sets PS2_HW_REPLACE to the folder `prep fonts` wrote (#242).
        if (const char *e = std::getenv("PS2_HW_REPLACE"); e && *e && !std::getenv("PS2_HW_NO_REPLACE")) d->replace = hwreplace::start(d->device, e);
        if (std::getenv("PS2_HW_ETIME")) {
            // Per-encoder GPU timestamps (#94): the report is printed by finish().
            id<MTLCounterSet> set = nil;
            if ([d->device supportsCounterSampling:MTLCounterSamplingPointAtStageBoundary])
                for (id<MTLCounterSet> cs in d->device.counterSets)
                    if ([cs.name isEqualToString:MTLCommonCounterSetTimestamp]) set = cs;
            bool ok = set != nil;
            for (int i = 0; ok && i < Draws::kSlots; ++i) {
                MTLCounterSampleBufferDescriptor *sd = [[MTLCounterSampleBufferDescriptor alloc] init];
                sd.counterSet = set;
                sd.storageMode = MTLStorageModeShared;
                sd.sampleCount = 4 * Draws::ETime::kCap;
                sd.label = @"GS encoder timestamps";
                NSError *serr = nil;
                d->et.buf[i] = [d->device newCounterSampleBufferWithDescriptor:sd error:&serr];
                if (!d->et.buf[i]) std::fprintf(stderr, "[hw] encoder timestamps: %s\n", serr.localizedDescription.UTF8String), ok = false;
            }
            if (ok) {
                MTLTimestamp cpu = 0, gpu = 0;
                [d->device sampleTimestamps:&cpu gpuTimestamp:&gpu];
                d->et.cpu0 = cpu, d->et.gpu0 = gpu, d->et.on = true;
                meters::g_log_waits = true;
            } else {
                std::fprintf(stderr, "[hw] PS2_HW_ETIME: stage-boundary timestamp sampling is not available on this device\n");
            }
        }
        NSError *error = nil;
        // Exact maths: the GS's rules are integer and the reference is float, so no reciprocal approximations or reassociation.
        MTLCompileOptions *opts = [[MTLCompileOptions alloc] init];
        if (@available(macOS 15.0, *)) opts.mathMode = MTLMathModeSafe;
        else {
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
            opts.fastMathEnabled = NO;
#pragma clang diagnostic pop
        }
        if (const int view = debug_view()) opts.preprocessorMacros = @{@"PS2_DEBUG_VIEW" : @(view)};
        d->lib = [d->device newLibraryWithSource:kSource options:opts error:&error];
        if (!d->lib) {
            std::fprintf(stderr, "[hw] MSL: %s\n", error.localizedDescription.UTF8String);
            delete d;
            return false;
        }
        g = d;
        d->building = dispatch_group_create();
        d->build_queue = dispatch_queue_create("ps2.gs.pipelines", dispatch_queue_attr_make_with_qos_class(DISPATCH_QUEUE_CONCURRENT, QOS_CLASS_UTILITY, 0));
        if (!std::getenv("PS2_HW_NO_ARCHIVE") && !debug_view()) {  // a debug view's pipelines are never kept (#308)
            // The pipelines' binary archive, named by a hash of the MSL source: a changed shader never meets an archive built from the old one (metal.mm does the same).
            d->archive_url = archive_file_url(true);
            if (d->archive_url) {
                const bool existed = [[NSFileManager defaultManager] fileExistsAtPath:d->archive_url.path];
                MTLBinaryArchiveDescriptor *ad = [[MTLBinaryArchiveDescriptor alloc] init];
                if (existed) ad.url = d->archive_url;
                d->archive = [d->device newBinaryArchiveWithDescriptor:ad error:&error];
                if (!d->archive && existed) {
                    ad.url = nil;
                    d->archive = [d->device newBinaryArchiveWithDescriptor:ad error:&error];
                }
            }
        }
        {
            // The ubershaders, one per depth attachment (none, Depth32Float, an integer Z texture): they draw any key at once, so they are made before the first draw, not on demand.
            const auto t0 = std::chrono::steady_clock::now();
            for (int kind = 0; kind < 3; ++kind) {
                d->uber[kind] = make_pipeline(uber_key(kind), nullptr, nullptr);
                if (!d->uber[kind]) {
                    g = nullptr;
                    delete d;
                    return false;
                }
            }
            d->totals.uber_build_ms = std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - t0).count();
        }
        {
            // Loading pages of GS memory into a target (#80): one pipeline per attachment kind, small and made before the first draw like the ubershaders.
            id<MTLFunction> vs = [d->lib newFunctionWithName:@"vs_load"];
            NSString *const names[3] = {@"fs_load_color", @"fs_load_uint", @"fs_load_depth"};
            for (int kind = 0; kind < 3; ++kind) {
                MTLRenderPipelineDescriptor *pd = [[MTLRenderPipelineDescriptor alloc] init];
                pd.vertexFunction = vs;
                pd.fragmentFunction = [d->lib newFunctionWithName:names[kind]];
                if (kind == 0) pd.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
                else if (kind == 1) pd.colorAttachments[0].pixelFormat = MTLPixelFormatR32Uint;
                else pd.depthAttachmentPixelFormat = MTLPixelFormatDepth32Float;
                pd.label = names[kind];
                d->load_pso[kind] = pd.fragmentFunction ? [d->device newRenderPipelineStateWithDescriptor:pd error:&error] : nil;
                if (!d->load_pso[kind]) {
                    std::fprintf(stderr, "[hw] load pipeline %s: %s\n", names[kind].UTF8String, error ? error.localizedDescription.UTF8String : "no function");
                    g = nullptr;
                    delete d;
                    return false;
                }
            }
            {
                MTLRenderPipelineDescriptor *pd = [[MTLRenderPipelineDescriptor alloc] init];
                pd.vertexFunction = vs;
                pd.fragmentFunction = [d->lib newFunctionWithName:@"fs_tone"];
                pd.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
                pd.colorAttachments[0].writeMask = MTLColorWriteMaskRed | MTLColorWriteMaskGreen | MTLColorWriteMaskBlue;
                pd.label = @"fs_tone";
                d->tone.pso = pd.fragmentFunction ? [d->device newRenderPipelineStateWithDescriptor:pd error:&error] : nil;
                if (!d->tone.pso)
                    std::fprintf(stderr, "[hw] colour-tile pass pipeline: %s (the loop is drawn tile by tile)\n", error ? error.localizedDescription.UTF8String : "no function");
                d->tone.on = d->tone.pso && !std::getenv("PS2_HW_NO_TONE");
            }
            flares_start(*d, opts);
            {
                MTLRenderPipelineDescriptor *pd = [[MTLRenderPipelineDescriptor alloc] init];
                pd.vertexFunction = vs;
                pd.fragmentFunction = [d->lib newFunctionWithName:@"fs_atlas_fill"];
                pd.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
                pd.label = @"fs_atlas_fill";
                d->atlas_fill_pso = pd.fragmentFunction ? [d->device newRenderPipelineStateWithDescriptor:pd error:&error] : nil;
                if (!d->atlas_fill_pso) std::fprintf(stderr, "[hw] atlas fill pipeline: %s (a blit per slot)\n", error ? error.localizedDescription.UTF8String : "no function");
            }
            {
                MTLRenderPipelineDescriptor *pd = [[MTLRenderPipelineDescriptor alloc] init];
                pd.vertexFunction = vs;
                pd.fragmentFunction = [d->lib newFunctionWithName:@"fs_load_z32"];
                pd.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
                pd.colorAttachments[0].writeMask = MTLColorWriteMaskNone;
                pd.label = @"fs_load_z32";
                d->load_pso_zi = pd.fragmentFunction ? [d->device newRenderPipelineStateWithDescriptor:pd error:&error] : nil;
                if (!d->load_pso_zi) std::fprintf(stderr, "[hw] Z32 load pipeline in a draw pass: %s\n", error ? error.localizedDescription.UTF8String : "no function");
                pd.fragmentFunction = [d->lib newFunctionWithName:@"fs_conv_z32"];
                pd.label = @"fs_conv_z32";
                d->conv_pso_zi = pd.fragmentFunction ? [d->device newRenderPipelineStateWithDescriptor:pd error:&error] : nil;
                if (!d->conv_pso_zi) std::fprintf(stderr, "[hw] Z32 conversion pipeline in a draw pass: %s\n", error ? error.localizedDescription.UTF8String : "no function");
            }
            {
                id<MTLFunction> cf = [d->lib newFunctionWithName:@"cs_load_uint"];
                d->load_cs = cf ? [d->device newComputePipelineStateWithFunction:cf error:&error] : nil;
                if (!d->load_cs)
                    std::fprintf(stderr, "[hw] compute load pipeline: %s (Z32 pages load with a render pass)\n", error ? error.localizedDescription.UTF8String : "no function");
            }
            {
                MTLRenderPipelineDescriptor *pd = [[MTLRenderPipelineDescriptor alloc] init];
                pd.vertexFunction = vs;
                pd.fragmentFunction = [d->lib newFunctionWithName:names[0]];
                pd.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
                pd.depthAttachmentPixelFormat = MTLPixelFormatDepth32Float;
                d->load_pso_d = pd.fragmentFunction ? [d->device newRenderPipelineStateWithDescriptor:pd error:&error] : nil;
                if (!d->load_pso_d) {
                    std::fprintf(stderr, "[hw] load pipeline with depth: %s\n", error ? error.localizedDescription.UTF8String : "no function");
                    g = nullptr;
                    delete d;
                    return false;
                }
            }
            {
                // (#346) Owed pages loaded back into their owner, alone and in a draw pass with a depth attachment. Without them a host upload over part of an owned page
                // writes it back first, as before.
                MTLRenderPipelineDescriptor *pd = [[MTLRenderPipelineDescriptor alloc] init];
                pd.vertexFunction = vs;
                pd.fragmentFunction = [d->lib newFunctionWithName:@"fs_load_keep"];
                pd.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
                pd.label = @"fs_load_keep";
                d->load_keep_pso = pd.fragmentFunction ? [d->device newRenderPipelineStateWithDescriptor:pd error:&error] : nil;
                pd.depthAttachmentPixelFormat = MTLPixelFormatDepth32Float;
                d->load_keep_pso_d = d->load_keep_pso ? [d->device newRenderPipelineStateWithDescriptor:pd error:&error] : nil;
                if (!d->load_keep_pso || !d->load_keep_pso_d)
                    std::fprintf(stderr, "[hw] owed page load pipeline: %s (uploads over owned pages are written back first)\n",
                                 error ? error.localizedDescription.UTF8String : "no function");
            }
            {
                MTLRenderPipelineDescriptor *pd = [[MTLRenderPipelineDescriptor alloc] init];
                pd.vertexFunction = vs;
                pd.fragmentFunction = [d->lib newFunctionWithName:names[2]];
                pd.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
                pd.colorAttachments[0].writeMask = MTLColorWriteMaskNone;
                pd.depthAttachmentPixelFormat = MTLPixelFormatDepth32Float;
                d->load_pso_z = pd.fragmentFunction ? [d->device newRenderPipelineStateWithDescriptor:pd error:&error] : nil;
                if (!d->load_pso_z) {
                    std::fprintf(stderr, "[hw] load pipeline (depth in a draw pass): %s\n", error ? error.localizedDescription.UTF8String : "no function");
                    g = nullptr;
                    delete d;
                    return false;
                }
            }
            if (o.check_targets) d->shadow.assign(memory(), memory() + kMemorySize);
        }
        {
            // #81, #82: the swizzle tables with their inverses (x | y << 8 of each 32- or 16-bit unit of a page, for CT32, Z32, CT16, CT16S, Z16, Z16S), the dummy sources,
            // the CLUT snapshot pipeline, and the CLUT as GS memory has it.
            std::vector<std::uint32_t> t;
            swizzle_tables(t);
            struct Layout {
                std::uint32_t at, w, h, unit;
            };
            for (const Layout &l :
                 {Layout{0, 64, 32, 4}, Layout{2048, 64, 32, 4}, Layout{4096, 64, 64, 2}, Layout{8192, 64, 64, 2}, Layout{12288, 64, 64, 2}, Layout{16384, 64, 64, 2}}) {
                std::vector<std::uint32_t> inv(8192 / l.unit);
                for (std::uint32_t y = 0; y < l.h; ++y)
                    for (std::uint32_t x = 0; x < l.w; ++x) inv[t[l.at + y * l.w + x] / l.unit] = x | (y << 8);
                t.insert(t.end(), inv.begin(), inv.end());
            }
            if (t.size() != 65536) {
                std::fprintf(stderr, "[hw] swizzle tables: %zu entries\n", t.size());
                g = nullptr;
                delete d;
                return false;
            }
            d->host_tables = t;
            d->tables = [d->device newBufferWithBytes:t.data() length:t.size() * 4 options:MTLResourceStorageModeShared];
            MTLTextureDescriptor *fd = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm width:1 height:1 mipmapped:false];
            fd.usage = MTLTextureUsageShaderRead;
            fd.storageMode = MTLStorageModePrivate;
            d->dummy_f = [d->device newTextureWithDescriptor:fd];
            MTLTextureDescriptor *dd = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatDepth32Float width:1 height:1 mipmapped:false];
            dd.usage = MTLTextureUsageShaderRead;
            dd.storageMode = MTLStorageModePrivate;
            d->dummy_d = [d->device newTextureWithDescriptor:dd];
            MTLRenderPipelineDescriptor *pd = [[MTLRenderPipelineDescriptor alloc] init];
            pd.vertexFunction = [d->lib newFunctionWithName:@"vs_load"];
            pd.fragmentFunction = [d->lib newFunctionWithName:@"fs_clut_snap"];
            pd.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
            pd.label = @"fs_clut_snap";
            d->snap_pso = pd.fragmentFunction ? [d->device newRenderPipelineStateWithDescriptor:pd error:&error] : nil;
            if (!d->snap_pso) {
                std::fprintf(stderr, "[hw] CLUT snapshot pipeline: %s\n", error ? error.localizedDescription.UTF8String : "no function");
                g = nullptr;
                delete d;
                return false;
            }
            NSString *const conv[3] = {@"fs_conv_color", @"fs_conv_uint", @"fs_conv_depth"};
            for (int kind = 0; kind < 3; ++kind) {
                MTLRenderPipelineDescriptor *cd = [[MTLRenderPipelineDescriptor alloc] init];
                cd.vertexFunction = [d->lib newFunctionWithName:@"vs_load"];
                cd.fragmentFunction = [d->lib newFunctionWithName:conv[kind]];
                if (kind == 0) cd.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
                else if (kind == 1) cd.colorAttachments[0].pixelFormat = MTLPixelFormatR32Uint;
                else cd.depthAttachmentPixelFormat = MTLPixelFormatDepth32Float;
                cd.label = conv[kind];
                d->conv_pso[kind] = cd.fragmentFunction ? [d->device newRenderPipelineStateWithDescriptor:cd error:&error] : nil;
                if (!d->conv_pso[kind]) {
                    std::fprintf(stderr, "[hw] conversion pipeline %s: %s\n", conv[kind].UTF8String, error ? error.localizedDescription.UTF8String : "no function");
                    g = nullptr;
                    delete d;
                    return false;
                }
            }
            {
                MTLRenderPipelineDescriptor *cd = [[MTLRenderPipelineDescriptor alloc] init];
                cd.vertexFunction = [d->lib newFunctionWithName:@"vs_load"];
                cd.fragmentFunction = [d->lib newFunctionWithName:conv[0]];
                cd.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
                cd.depthAttachmentPixelFormat = MTLPixelFormatDepth32Float;
                d->conv_pso_d = cd.fragmentFunction ? [d->device newRenderPipelineStateWithDescriptor:cd error:&error] : nil;
                if (!d->conv_pso_d) {
                    std::fprintf(stderr, "[hw] conversion pipeline with depth: %s\n", error ? error.localizedDescription.UTF8String : "no function");
                    g = nullptr;
                    delete d;
                    return false;
                }
            }
            {
                MTLRenderPipelineDescriptor *cd = [[MTLRenderPipelineDescriptor alloc] init];
                cd.vertexFunction = [d->lib newFunctionWithName:@"vs_load"];
                cd.fragmentFunction = [d->lib newFunctionWithName:conv[2]];
                cd.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
                cd.colorAttachments[0].writeMask = MTLColorWriteMaskNone;
                cd.depthAttachmentPixelFormat = MTLPixelFormatDepth32Float;
                d->conv_pso_z = cd.fragmentFunction ? [d->device newRenderPipelineStateWithDescriptor:cd error:&error] : nil;
                if (!d->conv_pso_z) {
                    std::fprintf(stderr, "[hw] conversion pipeline (depth in a draw pass): %s\n", error ? error.localizedDescription.UTF8String : "no function");
                    g = nullptr;
                    delete d;
                    return false;
                }
            }
            clut_from_state();
        }
        {
            MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Uint width:1 height:1 mipmapped:false];
            td.usage = MTLTextureUsageShaderRead;
            td.storageMode = MTLStorageModePrivate;
            d->dummy_tex = [d->device newTextureWithDescriptor:td];  // bound to untextured draws, never read
            MTLTextureDescriptor *th = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm width:1 height:1 mipmapped:false];
            th.usage = MTLTextureUsageShaderRead;
            th.storageMode = MTLStorageModePrivate;
            d->dummy_h = [d->device newTextureWithDescriptor:th];  // #320: bound where no draw reads the hardware sampler's view
            for (int wi = 0; wi < 2; ++wi) {
                MTLSamplerDescriptor *sd = [[MTLSamplerDescriptor alloc] init];
                sd.minFilter = sd.magFilter = MTLSamplerMinMagFilterLinear;
                sd.mipFilter = MTLSamplerMipFilterLinear;
                sd.sAddressMode = sd.tAddressMode = wi ? MTLSamplerAddressModeClampToEdge : MTLSamplerAddressModeRepeat;
                sd.maxAnisotropy = std::max<std::uint32_t>(1u, std::min<std::uint32_t>(automip_option(), 16u));
                d->hw_sampler[wi] = [d->device newSamplerStateWithDescriptor:sd];
            }
            d->no_clut = [d->device newBufferWithLength:512 * 4 options:MTLResourceStorageModeShared];  // zeroed by Metal
        }
        if (!o.out.empty()) {
            d->tsv = std::fopen(o.out.c_str(), "w");
            if (d->tsv)
                std::fputs("draw\tframe\tprim\tx0\ty0\tx1\ty1\tfpsm\tabe\tate\tzte\tchanged\tany\tnoise\tdefect\tline\tmax\tz_noise\tz_defect\tz_max\ttme\ttpsm\tuv_edge\n",
                           d->tsv);
        }
        g = d;
        g_on = true;
        d->prim_hooks = texdump() || o.check_targets;
        d->records = !o.keys || d->et.on || g_trace_waits || g_batch_census;  // (Options::keys: a game, not a replay)
        d->clut_kept_here = o.keys && o.cpu_off && !o.check && !d->prim_hooks;  // (Options::keys: a game, not a replay; the texture dump reads State::clut)
        // The ubershaders are minutes of compile on a cold cache (#120): written now, so a game closed or killed
        // before its end still keeps them, and the next launch makes them from the archive. No build is in flight yet (prebuild starts below).
        write_archive();
        if (o.keys && o.pipelines == Options::Pipelines::Async && !std::getenv("PS2_HW_NO_PREBUILD")) prebuild();
    }
    std::fprintf(stderr, "[hw] draw pipelines: scale %gx%g\n", o.scale_x, o.scale_y);
    return true;
}

bool before(const State &st, const Vertex *v, int count) {
    if (!g) return false;
    uploads_now();
    if (g->prim_hooks) [[unlikely]] {
        if (TexDump *td = texdump(); td && texdump_prim(*td, st, v, count)) return true;
        checkpoint();
        if (g->options.check_targets) g->event = "primitive " + std::to_string(g->totals.draws);
    }
    g->drew = false;
    Accum &A = g->accum;
    if (!A.quiet || A.quiet_setup != g_setup_generation || A.quiet_frame != g->frame_no) {
        if (accum_take(st) == Accum::Take::Skip) return true;
    }
    if (Draws::Flares &F = g->flares; F.on && (F.pos || F.last_held || !F.quiet || F.quiet_setup != g_setup_generation)) {
        if (flares_take(st, v, count)) return true;
    }
    Draws::Tone &K = g->tone;
    if (!K.quiet || K.quiet_setup != g_setup_generation) {
        if (tone_take(&st, v, count, 0, 0)) return true;
    }
    if (draw_fast(v, count)) return true;
    Cfg c = decode(st);
    Vertex fill[2];
    const Vertex *const vs = z_format_fill(c, v, count, fill) ? fill : v;
    const bool taken = draw_metal(c, st.clut, vs, count);
    if (!g->drew) {
        ++g->epoch;
        settle("cpu draw");  // pages the CPU renderer writes are GS memory's again: the work waiting on them is recorded first
        cpu_draw(st, v, count);
    }
    return taken;
}

// What the GS does to one pixel of an untextured primitive, in exact integer arithmetic: the edge functions and the attribute interpolation are done on the
// 12.4 coordinates in 64-bit (the pixel samples at an integer), so a flat colour or a ramp has no float rounding. The CPU renderer interpolates in float and truncates,
// which loses a unit on some pixels (a flat alpha of 0x80 that becomes 127.99999, a fog value at a rounding boundary); a mask, a CT16 bit or a wrapped blend turns that
// unit into a large difference. A difference between the two renderers where the hardware path agrees with this model is the reference's rounding; where it does not, it is
// a defect of the hardware path, and is reported as such. Lines have no model (a DDA with rounding ties: they are counted apart).
struct Model {
    bool covered = false, wrote_fb = false, wrote_z = false;
    // The Z test was decided by one unit or less: the hardware depth keeps the fraction of the interpolated Z, the GS (and the CPU renderer) truncate it.
    bool z_edge = false;
    // A point-sampled texel decided within a 64th of a texel of its boundary, or an alpha test decided by a value within 1 of its threshold: the hardware path and the model
    // may take neighbouring texels or a neighbouring alpha, and the GS's own interpolation is not exact at that scale either.
    bool uv_edge = false;
    std::uint32_t color = 0, z = 0;
};

// `biased`: colour, alpha and fog are interpolated as the shader does, truncating after a thousandth is added (a value within a thousandth under an integer rounds up).
Model model(const Pending &p, int x, int y, std::uint32_t pre_color, std::uint32_t pre_z, bool biased = false) {
    using i64 = std::int64_t;
    using i128 = __int128;
    const Cfg &c = p.cfg;
    Model m;
    m.color = pre_color;
    m.z = pre_z;
    if (x < c.scax0 || x > c.scax1 || y < c.scay0 || y > c.scay1) return m;
    const Vertex *V = p.verts;
    // Source attributes at the pixel: {r, g, b, a, f, z}.
    i64 at[6];
    double stq[3] = {0.0, 0.0, 1.0};  // S, T, Q (or U, V, 1), interpolated exactly
    const auto vertex_st = [&](const Vertex &v, double *o) {
        o[0] = c.fst ? static_cast<double>(v.u) : static_cast<double>(v.s);
        o[1] = c.fst ? static_cast<double>(v.v) : static_cast<double>(v.t);
        o[2] = c.fst ? 1.0 : static_cast<double>(v.q);
    };
    const auto vertex_attrs = [&](const Vertex &v, i64 *out) { out[0] = v.r, out[1] = v.g, out[2] = v.b, out[3] = v.a, out[4] = v.f, out[5] = v.z; };
    if (c.prim == 3 || c.prim == 4 || c.prim == 5) {
        i64 X[3], Y[3];
        for (int i = 0; i < 3; ++i) X[i] = static_cast<i64>(V[i].x) - c.ofx, Y[i] = static_cast<i64>(V[i].y) - c.ofy;
        const i64 area = (X[1] - X[0]) * (Y[2] - Y[0]) - (X[2] - X[0]) * (Y[1] - Y[0]);
        if (area == 0) return m;
        const i64 px = static_cast<i64>(x) * 16, py = static_cast<i64>(y) * 16;
        const i64 e[3] = {(X[1] - px) * (Y[2] - py) - (X[2] - px) * (Y[1] - py), (X[2] - px) * (Y[0] - py) - (X[0] - px) * (Y[2] - py),
                          (X[0] - px) * (Y[1] - py) - (X[1] - px) * (Y[0] - py)};
        const i64 sg = area > 0 ? 1 : -1;
        const auto edge_in = [](i64 v, i64 gx, i64 gy) { return v > 0 || (v == 0 && (gx > 0 || (gx == 0 && gy > 0))); };
        if (!edge_in(e[0] * sg, (Y[1] - Y[2]) * sg, (X[2] - X[1]) * sg) || !edge_in(e[1] * sg, (Y[2] - Y[0]) * sg, (X[0] - X[2]) * sg) ||
            !edge_in(e[2] * sg, (Y[0] - Y[1]) * sg, (X[1] - X[0]) * sg))
            return m;
        i64 a0[6], a1[6], a2[6];
        vertex_attrs(V[0], a0), vertex_attrs(V[1], a1), vertex_attrs(V[2], a2);
        for (int k = 0; k < 6; ++k) {
            const i128 num = static_cast<i128>(a0[k]) * e[0] + static_cast<i128>(a1[k]) * e[1] + static_cast<i128>(a2[k]) * e[2];
            at[k] = static_cast<i64>(num / area);
            if (biased && k < 5) {
                i128 n = num * 1000 + area, d = static_cast<i128>(area) * 1000;
                if (d < 0) n = -n, d = -d;
                at[k] = static_cast<i64>(n >= 0 ? n / d : -((-n + d - 1) / d));
            }
        }
        if (!c.iip) at[0] = a2[0], at[1] = a2[1], at[2] = a2[2], at[3] = a2[3];
        double s0[3], s1[3], s2[3];
        vertex_st(V[0], s0), vertex_st(V[1], s1), vertex_st(V[2], s2);
        for (int k = 0; k < 3; ++k)
            stq[k] = (s0[k] * static_cast<double>(e[0]) + s1[k] * static_cast<double>(e[1]) + s2[k] * static_cast<double>(e[2])) / static_cast<double>(area);
    } else if (c.prim == 6) {
        const i64 x0 = static_cast<i64>(V[0].x) - c.ofx, x1 = static_cast<i64>(V[1].x) - c.ofx, y0 = static_cast<i64>(V[0].y) - c.ofy, y1 = static_cast<i64>(V[1].y) - c.ofy;
        const i64 px = static_cast<i64>(x) * 16, py = static_cast<i64>(y) * 16;
        if (px < std::min(x0, x1) || px >= std::max(x0, x1) || py < std::min(y0, y1) || py >= std::max(y0, y1)) return m;
        vertex_attrs(V[1], at);
        // S and T run from the first vertex to the second over the rectangle (the CPU renderer's tx, ty); Q is the second's.
        double sa[3], sb[3];
        vertex_st(V[0], sa), vertex_st(V[1], sb);
        const double fx0 = static_cast<double>(x0) / 16.0, fy0 = static_cast<double>(y0) / 16.0, dx = static_cast<double>(x1 - x0) / 16.0, dy = static_cast<double>(y1 - y0) / 16.0;
        const double tx = dx != 0.0 ? (x - fx0) / dx : 0.0, ty = dy != 0.0 ? (y - fy0) / dy : 0.0;
        stq[0] = sa[0] + (sb[0] - sa[0]) * tx;
        stq[1] = sa[1] + (sb[1] - sa[1]) * ty;
        stq[2] = sb[2];
    } else if (c.prim == 0) {
        const i64 px = (static_cast<i64>(V[0].x) - c.ofx) / 16, py = (static_cast<i64>(V[0].y) - c.ofy) / 16;
        if (px != x || py != y) return m;
        vertex_attrs(V[0], at);
        vertex_st(V[0], stq);
    } else {
        return m;
    }
    m.covered = true;
    const std::uint32_t zmax = z_max(c.zpsm);
    const std::uint32_t z = static_cast<std::uint32_t>(std::clamp<i64>(at[5], 0, zmax));
    if (c.scanmsk == 2 && !(y & 1)) return m;
    if (c.scanmsk == 3 && (y & 1)) return m;
    int r = static_cast<int>(at[0]), g = static_cast<int>(at[1]), b = static_cast<int>(at[2]), a = static_cast<int>(at[3]);
    if (c.tme && p.tex_pixels) {
        double u, v;
        if (c.fst) {
            u = stq[0] / 16.0;
            v = stq[1] / 16.0;
        } else {
            const double q = stq[2] != 0.0 ? stq[2] : 1.0;
            u = stq[0] / q * static_cast<double>(1u << c.tw);
            v = stq[1] / q * static_cast<double>(1u << c.th);
        }
        const auto wrap = [](long long coord, long long size, int mode, std::uint32_t mn, std::uint32_t mx) -> long long {
            switch (mode) {
            case 0: return coord & (size - 1);
            case 1: return std::clamp<long long>(coord, 0, size - 1);
            case 2: return std::clamp<long long>(coord, mn, mx);
            default: return static_cast<long long>((static_cast<std::uint32_t>(coord) & mn) | mx);
            }
        };
        const auto texel = [&](long long x, long long y) {
            x = std::min<long long>(wrap(x, 1ll << c.tw, c.wms, c.minu, c.maxu), p.tex_w - 1);
            y = std::min<long long>(wrap(y, 1ll << c.th, c.wmt, c.minv, c.maxv), p.tex_h - 1);
            return (*p.tex_pixels)[static_cast<std::size_t>(y) * p.tex_w + static_cast<std::size_t>(x)];
        };
        std::uint32_t t;
        if (!c.bilinear) {
            const double fu = std::floor(u), fv = std::floor(v);
            const double eu = u - fu, ev = v - fv;
            m.uv_edge = eu < 1.0 / 64 || eu > 1.0 - 1.0 / 64 || ev < 1.0 / 64 || ev > 1.0 - 1.0 / 64;
            t = texel(static_cast<long long>(fu), static_cast<long long>(fv));
        } else {
            u -= 0.5;
            v -= 0.5;
            const double fu = std::floor(u), fv = std::floor(v);
            const double fx = u - fu, fy = v - fv;
            const std::uint32_t c00 = texel(static_cast<long long>(fu), static_cast<long long>(fv)), c10 = texel(static_cast<long long>(fu) + 1, static_cast<long long>(fv));
            const std::uint32_t c01 = texel(static_cast<long long>(fu), static_cast<long long>(fv) + 1),
                                c11 = texel(static_cast<long long>(fu) + 1, static_cast<long long>(fv) + 1);
            t = 0;
            for (int ch = 0; ch < 32; ch += 8) {
                const double ca = (c00 >> ch) & 0xFFu, cb = (c10 >> ch) & 0xFFu, cc = (c01 >> ch) & 0xFFu, cd = (c11 >> ch) & 0xFFu;
                const double top = ca + (cb - ca) * fx, bottom = cc + (cd - cc) * fx;
                t |= static_cast<std::uint32_t>(std::clamp(top + (bottom - top) * fy + 0.5, 0.0, 255.0)) << ch;
            }
        }
        const int tr = static_cast<int>(t & 0xFFu), tg = static_cast<int>((t >> 8) & 0xFFu), tb = static_cast<int>((t >> 16) & 0xFFu), ta = static_cast<int>(t >> 24);
        const auto cl = [](int x) { return std::clamp(x, 0, 255); };
        switch (c.tfx) {
        case 0: r = cl((tr * r) >> 7), g = cl((tg * g) >> 7), b = cl((tb * b) >> 7), a = c.tcc ? cl((ta * a) >> 7) : a; break;
        case 1: r = tr, g = tg, b = tb, a = c.tcc ? ta : a; break;
        case 2: r = cl(((tr * r) >> 7) + a), g = cl(((tg * g) >> 7) + a), b = cl(((tb * b) >> 7) + a), a = c.tcc ? cl(ta + a) : a; break;
        default: r = cl(((tr * r) >> 7) + a), g = cl(((tg * g) >> 7) + a), b = cl(((tb * b) >> 7) + a), a = c.tcc ? ta : a; break;
        }
    }
    if (c.ate && c.tme && std::abs(a - static_cast<int>(c.aref)) <= 1) m.uv_edge = true;
    if (c.fge) {
        const int f = static_cast<int>(at[4]);
        const int fr = c.fogcol & 255, fg = (c.fogcol >> 8) & 255, fb = (c.fogcol >> 16) & 255;
        r = (f * r + (255 - f) * fr) >> 8;
        g = (f * g + (255 - f) * fg) >> 8;
        b = (f * b + (255 - f) * fb) >> 8;
    }
    bool write_fb = true, write_z = !c.zmsk, write_alpha = true;
    if (c.ate) {
        const std::uint32_t av = static_cast<std::uint32_t>(a);
        bool pass;
        switch (c.atst) {
        case 0: pass = false; break;
        case 1: pass = true; break;
        case 2: pass = av < c.aref; break;
        case 3: pass = av <= c.aref; break;
        case 4: pass = av == c.aref; break;
        case 5: pass = av >= c.aref; break;
        case 6: pass = av > c.aref; break;
        default: pass = av != c.aref; break;
        }
        if (!pass) {
            switch (c.afail) {
            case 0: return m;
            case 1: write_z = false; break;
            case 2: write_fb = false; break;
            default: write_z = false, write_alpha = false; break;
            }
        }
    }
    std::uint32_t dst = pre_color;
    if (c.date && (((dst >> 31) & 1u) != 0) != c.datm) return m;
    if (c.zte) {
        bool pass;
        switch (c.ztst) {
        case 0: pass = false; break;
        case 1: pass = true; break;
        case 2: pass = z >= pre_z; break;
        default: pass = z > pre_z; break;
        }
        m.z_edge = (c.ztst >= 2) && (z > pre_z ? z - pre_z : pre_z - z) <= (c.zpsm == PSMZ32 ? 512u : 1u);
        if (!pass) return m;
    }
    m.color = pre_color;
    if (write_fb) {
        if (c.abe && (!c.pabe || (a & 0x80))) {
            const int cd[3] = {static_cast<int>(dst & 255u), static_cast<int>((dst >> 8) & 255u), static_cast<int>((dst >> 16) & 255u)};
            const int cs[3] = {r, g, b};
            const int ad = static_cast<int>(dst >> 24);
            const int cc = c.c == 0 ? a : c.c == 1 ? ad : static_cast<int>(c.fix);
            int out[3];
            for (int i = 0; i < 3; ++i) {
                const int av = c.a == 0 ? cs[i] : c.a == 1 ? cd[i] : 0;
                const int bv = c.b == 0 ? cs[i] : c.b == 1 ? cd[i] : 0;
                const int dv = c.d == 0 ? cs[i] : c.d == 1 ? cd[i] : 0;
                out[i] = (((av - bv) * cc) >> 7) + dv;
            }
            r = out[0], g = out[1], b = out[2];
        }
        if (c.dimx) {
            const int dv = static_cast<int>((c.dimx >> ((y & 3) * 16 + (x & 3) * 4)) & 7u), dm = (dv ^ 4) - 4;
            r += dm, g += dm, b += dm;
        }
        if (c.colclamp) r = std::clamp(r, 0, 255), g = std::clamp(g, 0, 255), b = std::clamp(b, 0, 255);
        else r &= 0xFF, g &= 0xFF, b &= 0xFF;
        std::uint32_t out_a = static_cast<std::uint32_t>(a & 0xFF);
        if (c.fba) out_a |= 0x80u;
        std::uint32_t v = static_cast<std::uint32_t>(r) | (static_cast<std::uint32_t>(g) << 8) | (static_cast<std::uint32_t>(b) << 16) | (out_a << 24);
        std::uint32_t mask = c.fbmsk;
        if (!write_alpha) mask |= 0xFF000000u;
        const auto pack = [](std::uint32_t q) { return ((q >> 3) & 0x1Fu) | (((q >> 11) & 0x1Fu) << 5) | (((q >> 19) & 0x1Fu) << 10) | ((q & 0x80000000u) ? 0x8000u : 0u); };
        const auto unpack = [](std::uint32_t f) { return ((f & 0x1Fu) << 3) | (((f >> 5) & 0x1Fu) << 11) | (((f >> 10) & 0x1Fu) << 19) | ((f & 0x8000u) ? 0x80000000u : 0u); };
        if (c.fpsm == PSMCT24) {
            mask |= 0xFF000000u;
            v = (v & ~mask) | (dst & mask);
        } else if (c.fpsm == PSMCT16 || c.fpsm == PSMCT16S) {
            const std::uint32_t m16 = pack(mask) | ((mask & 0x80000000u) ? 0x8000u : 0u);
            v = unpack((pack(v) & ~m16) | (pack(dst) & m16));
        } else {
            v = (v & ~mask) | (dst & mask);
        }
        m.color = v;
        m.wrote_fb = true;
    }
    m.z = pre_z;
    if (write_z && c.zte) m.z = z, m.wrote_z = true;
    return m;
}

void after() {
    if (!g || !g->pending.active) return;
    Draws &D = *g;
    Pending &p = D.pending;
    p.active = false;
    if (!p.checked) return;
    const Cfg &c = p.cfg;
    @autoreleasepool {
        const Rect r{p.x0, p.y0, p.x1, p.y1};
        const std::size_t npx = static_cast<std::size_t>(r.w()) * r.h();
        const bool z32 = c.zte && c.zpsm == PSMZ32;
        id<MTLCommandBuffer> cb = [D.queue commandBuffer];
        cb.label = @"Read back";
        id<MTLBlitCommandEncoder> blit = [cb blitCommandEncoder];
        [blit copyFromTexture:D.colors[p.color_key].tex sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(r.x0, r.y0, 0) sourceSize:MTLSizeMake(r.w(), r.h(), 1)
                            toBuffer:scratch(D.back, npx * 4)
                   destinationOffset:0
              destinationBytesPerRow:r.w() * 4
            destinationBytesPerImage:npx * 4];
        if (p.has_z)
            [blit copyFromTexture:D.depths[p.z_key].tex sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(r.x0, r.y0, 0) sourceSize:MTLSizeMake(r.w(), r.h(), 1)
                                toBuffer:scratch(D.back_z, npx * 4)
                       destinationOffset:0
                  destinationBytesPerRow:r.w() * 4
                destinationBytesPerImage:npx * 4];
        [blit endEncoding];
        wait(cb, meters::Wait::WriteBack, "checked draw");

        const std::uint32_t *hw = static_cast<const std::uint32_t *>(D.back.contents);
        const bool alpha_matters = c.fpsm != PSMCT24;
        // A CT24 target holds GS memory's byte above the pixel as its alpha (#81); the GS reads the pixel with alpha 0x80, as frame_rgba does.
        const std::uint32_t alpha_or = c.fpsm == PSMCT24 ? 0x80000000u : 0u, alpha_and = c.fpsm == PSMCT24 ? 0x00FFFFFFu : 0xFFFFFFFFu;
        const bool line = c.prim == 1 || c.prim == 2;
        // A Z buffer on top of the frame (the title screen sets ZBP = FBP with ZMSK, then draws): the CPU renderer's colour writes change the "Z" it reads back, so
        // there is nothing to compare there.
        const std::uint32_t frame_blocks = c.fbw * ((static_cast<std::uint32_t>(c.scay1) + 32u) / 32u) * 32u;
        const bool z_alias = p.has_z && c.zbp < c.fbp + frame_blocks && c.fbp < c.zbp + frame_blocks;
        if (z_alias) ++D.totals.z_aliased;
        const bool use_z = p.has_z && !z_alias;
        std::uint32_t z_range = 0;
        {
            const int nv = c.prim == 0 ? 1 : (c.prim == 1 || c.prim == 2 || c.prim == 6) ? 2 : 3;
            std::uint32_t lo = ~0u, hi = 0;
            for (int i = 0; i < nv; ++i) lo = std::min(lo, p.verts[i].z), hi = std::max(hi, p.verts[i].z);
            z_range = hi - lo;
        }
        const float *hz = use_z ? static_cast<const float *>(D.back_z.contents) : nullptr;
        const std::uint32_t *hzi = use_z ? static_cast<const std::uint32_t *>(D.back_z.contents) : nullptr;
        const std::uint32_t zmax = z_max(c.zpsm);
        const std::uint32_t z_tolerance = z32 ? 512u : 1u;
        // A CT16 channel has 5 bits: a unit of rounding that flips one is 8 in 8-bit terms.
        const int tolerance = (c.fpsm == PSMCT16 || c.fpsm == PSMCT16S) ? 8 : 2;
        const auto distance = [&](std::uint32_t a, std::uint32_t b, int &rgb) {
            int m = 0;
            rgb = 0;
            for (int ch = 0; ch < (alpha_matters ? 32 : 24); ch += 8) {
                const int dc = std::abs(static_cast<int>((a >> ch) & 255u) - static_cast<int>((b >> ch) & 255u));
                m = std::max(m, dc);
                if (ch < 24) rgb = std::max(rgb, dc);
            }
            return m;
        };
        const bool mip_draw = c.tme && c.mxl;
        std::uint64_t mip_changed = 0, mip_over = 0, mip_aref = 0, mip_z_over = 0;
        int mip_worst = 0;
        std::uint64_t over = 0, self_loop = 0;
        std::uint64_t interp_edge = 0, z_uv = 0, z_interp = 0, uv_edge = 0, changed = 0, any = 0, noise = 0, defect = 0, defect_cover = 0, defect_rgb = 0, line_bad = 0, zlsb = 0,
                      z_defect = 0, z_noise = 0, z_diff1 = 0, line_z = 0;
        int worst = 0;
        std::uint32_t z_worst = 0;
        int bad_x = -1, bad_y = -1;
        std::uint32_t bad_cpu = 0, bad_hw = 0, bad_pre = 0, bad_model = 0;
        static const char *const trace_env = std::getenv("PS2_HW_TRACE");
        const bool trace = trace_env && std::strtoull(trace_env, nullptr, 10) == p.index;
        int zb_x = -1, zb_y = -1;
        std::uint32_t zb_cpu = 0, zb_hw = 0, zb_pre = 0, zb_model = 0;
        for (int y = r.y0; y <= r.y1; ++y)
            for (int x = r.x0; x <= r.x1; ++x) {
                const std::size_t i = static_cast<std::size_t>(y - r.y0) * r.w() + (x - r.x0);
                const std::uint32_t cpu = frame_rgba(c.fpsm, c.fbp, c.fbw, x, y), h = (hw[i] & alpha_and) | alpha_or, pre = p.pre[i];
                const bool cpu_changed = cpu != pre, hw_changed = h != pre;
                changed += cpu_changed;
                int m_rgb = 0;
                const int m = distance(cpu, h, m_rgb);
                over += m > tolerance;
                if (m) ++any;
                worst = std::max(worst, m);
                const std::uint32_t pre_z = use_z ? p.pre_z[i] : 0;
                Model mod;
                if (!line && (m > tolerance || use_z)) mod = model(p, x, y, pre, pre_z);
                bool biased_agrees = false;
                if (!line && m > tolerance) {
                    int unused_b;
                    if (distance(mod.color, h, unused_b) > tolerance) biased_agrees = distance(model(p, x, y, pre, pre_z, true).color, h, unused_b) <= tolerance;
                }
                if (mip_draw) {
                    mip_changed += cpu_changed;
                    mip_worst = std::max(mip_worst, m);
                    if (m > tolerance) {
                        // One path wrote the pixel and the other did not, and the alpha that was written is within 1 of AREF: the alpha test was decided by a rounding unit of the
                        // filtered texel alpha (the CPU renderer filters in float, the shader fuses the multiply-add). Anything else is counted as over.
                        const std::uint32_t written = hw_changed ? h : cpu;
                        if (c.ate && cpu_changed != hw_changed && std::abs(static_cast<int>(written >> 24) - static_cast<int>(c.aref)) <= 1) ++mip_aref;
                        else ++mip_over;
                    }
                } else if (m > tolerance) {
                    if (line) {
                        ++line_bad;
                    } else {
                        int unused;
                        if (distance(mod.color, h, unused) <= tolerance) {
                            ++noise;
                        } else if (mod.z_edge) {
                            ++zlsb;
                        } else if (mod.uv_edge) {
                            ++uv_edge;
                        } else if (biased_agrees) {
                            ++interp_edge;
                        } else if (p.loop) {
                            ++self_loop;
                        } else {
                            ++defect;
                            (m_rgb <= 2 ? defect_rgb : cpu_changed != hw_changed ? defect_cover : defect_rgb) += 1;
                            if (bad_x < 0) bad_x = x, bad_y = y, bad_cpu = cpu, bad_hw = h, bad_pre = pre, bad_model = mod.color;
                            if (trace) std::fprintf(stderr, "[hw]   defect at %d,%d cpu %08X hw %08X model %08X pre %08X\n", x, y, cpu, h, mod.color, pre);
                        }
                    }
                }
                if (use_z) {
                    const std::uint32_t zc = read_pixel(c.zpsm, c.zbp, c.fbw, x, y) & zmax;
                    const std::uint32_t zh =
                        z32 ? hzi[i] : std::min<std::uint32_t>(zmax, static_cast<std::uint32_t>(std::floor(static_cast<double>(hz[i]) * z_div(c.zpsm) + 0.001)));
                    const std::uint32_t dz = zc > zh ? zc - zh : zh - zc;
                    if (dz) ++z_diff1;
                    z_worst = std::max(z_worst, dz);
                    if (dz > z_tolerance && mip_draw) {
                        // The same pixels as above (a written pixel moves its Z): counted with them when the colour is the alpha test's threshold.
                        const bool at_aref = c.ate && std::abs(static_cast<int>(h >> 24) - static_cast<int>(c.aref)) <= 1;
                        if (!at_aref) ++mip_z_over;
                    } else if (dz > z_tolerance) {
                        if (line) {
                            ++line_z;
                        } else {
                            const std::uint32_t dm = mod.z > zh ? mod.z - zh : zh - mod.z;
                            if (dm <= z_tolerance) {
                                ++z_noise;
                            } else if (mod.uv_edge) {
                                // The alpha test decided by a texel at its boundary (the same cause as in colour): the pixel is written by one path and not the other.
                                ++z_uv;
                            } else if (dm <= std::max<std::uint32_t>(z_tolerance * 4, z_range / 1000)) {
                                // The rasteriser evaluates Z with its own precision, which is relative to the span of Z across the triangle: on a sliver taller than the screen (a tall UI quad, a floor) it is off
                                // by up to a thousandth of that span.
                                ++z_interp;
                            } else if (p.loop) {
                                ++self_loop;  // the alpha test decided by a texel the CPU renderer had just written (see Pending::loop)
                            } else {
                                ++z_defect;
                                if (zb_x < 0) zb_x = x, zb_y = y, zb_cpu = zc, zb_hw = zh, zb_pre = pre_z, zb_model = mod.z;
                            }
                        }
                    }
                }
            }
        Totals &T = D.totals;
        if (mip_draw)
            ++T.mip_draws, T.mip_pixels += npx, T.mip_changed += mip_changed, T.mip_over += mip_over, T.mip_aref += mip_aref, T.mip_z_over += mip_z_over,
                T.mip_worst = std::max(T.mip_worst, mip_worst);
        ++T.checked;
        T.pixels += npx;
        T.changed += changed, T.any_diff += any, T.noise += noise, T.uv_edge += uv_edge, T.z_interp += z_interp, T.z_uv += z_uv, T.interp_edge += interp_edge, T.defect += defect,
            T.defect_cover += defect_cover, T.defect_rgb += defect_rgb, T.line_bad += line_bad, T.zlsb += zlsb;
        T.worst = std::max(T.worst, worst);
        if (use_z)
            T.z_pixels += npx, T.z_diff1 += z_diff1, T.z_defect += z_defect, T.z_noise += z_noise, T.line_z += line_z, T.zworst = std::max(T.zworst, z_worst),
                                                                                                                       T.draws_z_bad += z_defect != 0;
        T.draws_bad += defect != 0;
        if (p.reads || p.clut_drawn) {
            // Draws that read pages the GPU drew (#81) or a CLUT loaded from them (#82), counted apart as well.
            for (Totals::Reads *R : {p.reads == 1 ? &T.r_tex : nullptr, p.reads == 2 ? &T.r_self : nullptr, p.clut_drawn ? &T.r_clut : nullptr})
                if (R) ++R->draws, R->pixels += npx, R->changed += changed, R->beyond += over, R->defects += defect, R->z_defects += z_defect, R->worst = std::max(R->worst, worst);
            T.x_loop_px += self_loop;
        }
        if (D.tsv)
            std::fprintf(D.tsv, "%llu\t%llu\t%u\t%d\t%d\t%d\t%d\t%02X\t%d\t%d\t%d\t%llu\t%llu\t%llu\t%llu\t%llu\t%d\t%llu\t%llu\t%u\t%d\t%02X\t%llu\n",
                         static_cast<unsigned long long>(p.index), static_cast<unsigned long long>(p.frame), c.prim, r.x0, r.y0, r.x1, r.y1, c.fpsm, c.abe, c.ate, c.zte,
                         static_cast<unsigned long long>(changed), static_cast<unsigned long long>(any), static_cast<unsigned long long>(noise),
                         static_cast<unsigned long long>(defect), static_cast<unsigned long long>(line_bad), worst, static_cast<unsigned long long>(z_noise),
                         static_cast<unsigned long long>(z_defect), z_worst, c.tme, c.tme ? c.tpsm : 0u, static_cast<unsigned long long>(uv_edge));
        if ((defect || z_defect) && D.samples.size() < 40) {
            char text[800];
            std::snprintf(
                text, sizeof text,
                "draw %llu frame %llu prim %u fpsm %02X tex %d (psm %02X tfx %d tcc %d bilinear %d fst %d wrap %d/%d) abe %d (A%d B%d C%d D%d) ate %d (ATST %d AFAIL %d) zte %d (ZTST %d zmsk %d psm %02X) fge %d date %d fbmsk %08X iip %d: %llu defects "
                "(%llu coverage, %llu colour), first at %d,%d cpu %08X hw %08X model %08X pre %08X; Z defects %llu (first at %d,%d cpu %08X hw %08X model %08X pre %08X)",
                static_cast<unsigned long long>(p.index), static_cast<unsigned long long>(p.frame), c.prim, c.fpsm, c.tme, c.tpsm, c.tfx, c.tcc, c.bilinear, c.fst, c.wms, c.wmt,
                c.abe, c.a, c.b, c.c, c.d, c.ate, c.atst, c.afail, c.zte, c.ztst, c.zmsk, c.zpsm, c.fge, c.date, c.fbmsk, c.iip, static_cast<unsigned long long>(defect),
                static_cast<unsigned long long>(defect_cover), static_cast<unsigned long long>(defect_rgb), bad_x, bad_y, bad_cpu, bad_hw, bad_model, bad_pre,
                static_cast<unsigned long long>(z_defect), zb_x, zb_y, zb_cpu, zb_hw, zb_model, zb_pre);
            std::string line = text + p.plan;
            const int nv = c.prim == 0 ? 1 : (c.prim == 1 || c.prim == 2 || c.prim == 6) ? 2 : 3;
            for (int i = 0; i < nv; ++i) {
                char vb[96];
                std::snprintf(vb, sizeof vb, " v%d (%.4f, %.4f z %X)", i, (static_cast<double>(p.verts[i].x) - c.ofx) / 16.0, (static_cast<double>(p.verts[i].y) - c.ofy) / 16.0,
                              p.verts[i].z);
                line += vb;
            }
            D.samples.push_back(line);
        }
    }
}

void flush() {
    if (!g) return;
    uploads_now();
    loops_end();
    ++g->epoch;
    settle("present");
    submit(false);
}

namespace {

// The vertical scale of the targets in a display mode (#126): in interlaced field mode above 1x, twice the scale asked for, within a budget of 12.5 target pixels per GS
// pixel (2.5x5) and 8 rows per GS row (Metal's 16384 texels for a 2048-row target), never below the scale asked for; the scale asked for otherwise. The budget is the car
// select's GPU time (2026-11-20, headless, 300 frames from the frame gate's car-select state, GPU busy per frame): 2.5x 9.5 -> 12.7 ms at 2.5x5, but 3.25x 11.1 -> 20.0 ms
// at 3.25x6.5 and 15.9 at 3.25x5, its full-screen passes being fragment-bound. PS2_NO_FIELD_SCALE=1 keeps the scale asked for in both modes.
double field_scale(bool field) {
    const Draws &D = *g;
    static const bool off = std::getenv("PS2_NO_FIELD_SCALE") != nullptr;
    if (!field || off || (D.options.scale_x == 1.0 && D.base_y == 1.0)) return D.base_y;
    return std::max(D.base_y, std::min({2.0 * D.base_y, 12.5 / D.options.scale_x, 8.0}));
}

// The targets go to vertical scale `sy` (#126). Every page a target owns is written back into GS memory at 1x (a game run; gs-replay's GS memory is the CPU renderer's and
// already current), CLUT entries held in targets are copied into a snapshot, and the targets are dropped: draws make them again at the new scale and load their pages from
// GS memory, as after a state load. Costs one GPU wait; the game changes mode between scenes (menus to race and back), not within one.
void rescale(double sy, bool field) {
    Draws &D = *g;
    loops_end();
    ++D.epoch;
    settle("rescale");
    if (D.options.cpu_off) {
        PageSet all;
        for (std::uint32_t p = 0; p < kPages; ++p) all.set(p);
        write_back(all, Back::State);
    }
    bool held = false;
    for (const Draws::ClutEntry &e : D.clut) held = held || (e.src >= 0 && D.clut_srcs[static_cast<std::size_t>(e.src)].kind != 7);
    if (held) snapshot_clut(-1, true);
    compact_clut();
    submit(false);
    for (std::uint32_t p = 0; p < kPages; ++p) D.owner[p] = nullptr, D.expect[p] = nullptr, D.serial[p] = ++D.clock;
    D.synced = PageSet{};
    D.stale = BlockSet{};
    D.dl_src = PageSet{}, D.dl_pieces.clear();
    D.colors.clear(), D.depths.clear();
    D.all_stale = true;
    Draws::Atlas &A = D.atlas;
    A.tex = nil, A.enabled = true, A.tid = 0, A.target = nullptr, A.slot_valid = false, A.slot_read = false, A.dirty = PageSet{}, A.cov_n = 0;
    std::memset(A.cov, 0, sizeof A.cov);
    D.options.scale_y = sy;
    D.field_rows = field && sy != D.base_y;
    static const bool log = std::getenv("PS2_HW_FIELD_LOG") != nullptr;  // one line per switch
    if (log) std::fprintf(stderr, "[hw] frame %llu: %s mode, targets at %gx%g\n", static_cast<unsigned long long>(D.frame), field ? "field" : "frame", D.options.scale_x, sy);
}

}  // namespace

void display_mode(bool field) {
    if (!g) return;
    if (const double sy = field_scale(field); sy != g->options.scale_y) rescale(sy, field);
}

void vblank(std::uint64_t frame, const DisplayRegs &regs) {
    if (!g) return;
    uploads_now();
    if (TexDump *td = texdump()) texdump_vblank(*td);
    if (color32()) note_shown(regs);
    display_mode((regs.smode2 & 3u) == 3u);
    loops_end();
    ++g->epoch;
    Totals &T = g->totals;
    settle("vblank");
    g->atlas.tid = 0, g->atlas.target = nullptr, g->atlas.slot_valid = false;  // the targets may be dropped below: the next frame's loop starts over
    submit(false);
    evict_textures();
    settle_owed_done();  // (#346) debts whose copy is done (none waited for)
    if (g_trace_waits) g_wait_per_frame.push_back({g_wait_frame_ms, g_wait_frame_n}), g_wait_frame_ms = 0, g_wait_frame_n = 0;
    g->cur.no = g->frame_no++;
    if ((g->frame_no & 255u) == 0) {
        // Entries older than the buffers in flight are complete; a live target's stays (its eager copies are checked against it, #105).
        std::unordered_set<const void *> live;
        each_target([&](Target &t) {
            if (t.tex) live.insert((__bridge const void *)t.tex);
        });
        std::erase_if(g->wrote_at, [&](const auto &e) { return e.second + Draws::kSlots < g->cb_seq && !live.count(e.first); });
    }
    if (g->et.on) {
        g->cur.alloc_mb = static_cast<double>(g->device.currentAllocatedSize) / (1024.0 * 1024.0);
        g->cur.targets = static_cast<std::uint32_t>(g->colors.size() + g->depths.size());
    }
    if (g->records && g->frame_recs.size() < 200000 && (g->cur.draws || g->cur.cbs)) g->frame_recs.push_back(g->cur);
    g->cur = {};
    checkpoint();
    if (g->options.check_targets) g->event = "vblank";
    drop_targets();
    g->frame = frame;
    // PS2_HW_COMPARE=<first frame> (#97, with PS2_HW_CPU=1 at 1x): from that frame on, the owned pages are compared with the CPU renderer's memory at every vblank (PS2_HW_COMPARE_LOG lists the pages).
    static const char *cmp = std::getenv("PS2_HW_COMPARE");
    if (cmp && !g->options.cpu_off && frame >= std::strtoull(cmp, nullptr, 10)) compare_memory();
    if (!g->options.check) return;  // a game run keeps no per-frame report
    T.tex_frames.push_back({g->frame, T.tex_key_ns, T.tex_loop_ns, T.tex_up_ns, T.tex_hits, T.tex_misses, T.tex_loop_px});
    T.table_frames.push_back(
        {g->frame, g->colors.size() + g->depths.size(), T.t_draw_pages, T.t_uploads, T.t_uploads_over, T.t_invalidated, T.t_loaded, T.t_cpu_pages, T.v_hashes});
}

bool cpu_left_out() { return g && g->options.cpu_off; }
bool unchecked_game() { return cpu_left_out() && !g->options.check; }

void scale(double &x, double &y) {
    x = g ? g->options.scale_x : 1.0;
    y = g ? g->options.scale_y : 1.0;
}

bool field_rows() { return g && g->field_rows; }

bool page_target(std::uint32_t page, PageTarget &out) {
    if (!g) return false;
    loops_end();
    ++g->epoch;
    settle("present");
    if (g->owed_all.test(page)) {
        PageSet one;
        one.set(page);
        settle_owed(one, "read-out");  // (#346) the read-out reads it from GS memory
    }
    const Target *t = g->owner[page % kPages];
    if (!t || t->depth || !t->tex) return false;
    const auto w = g->wrote_at.find((__bridge const void *)t->tex);
    out = PageTarget{t->tex, t->bp, t->bw, t->psm, t->w1, t->h1, t->bottom, w == g->wrote_at.end() ? 0 : w->second};
    return true;
}

bool wait_written(id<MTLCommandBuffer> cb, std::uint64_t written) {
    if (!g || !written) return false;
    Draws &D = *g;
    if (D.rec_cb && written == D.cb_seq) submit(false);  // still open: a wait for a buffer nobody commits would never end
    for (const auto &r : D.recent)
        if (r.first == written && r.second.status < MTLCommandBufferStatusCompleted) {
            [cb encodeWaitForEvent:D.drawn_event value:written];
            return true;
        }
    return false;  // complete (a buffer no longer in `recent` is)
}

void note_read(id<MTLCommandBuffer> cb, const id<MTLTexture> __strong *tex, std::size_t n) {
    if (!g || !n) return;
    Draws &D = *g;
    std::erase_if(D.pending_reads, [](const Draws::PendingRead &r) { return r.cb.status >= MTLCommandBufferStatusCompleted; });
    [cb encodeSignalEvent:D.read_event value:++D.read_seq];
    for (std::size_t i = 0; i < n; ++i) {
        const auto same = [&](const Draws::PendingRead &r) { return r.tex == tex[i] && r.seq == D.read_seq; };
        if (tex[i] && std::none_of(D.pending_reads.begin(), D.pending_reads.end(), same)) D.pending_reads.push_back({tex[i], cb, D.read_seq});
    }
}

std::uint64_t read_waits() { return g ? g->read_waits : 0; }

void transfer(const State &s, std::uint64_t dir) {
    if (!g) return;
    uploads_now();
    loops_end();
    ++g->epoch;
    Draws &D = *g;
    Totals &T = D.totals;
    settle("transfer");
    checkpoint();
    dir &= 3u;
    const std::uint64_t buf = s.bitbltbuf, pos = s.trxpos, reg = s.trxreg;
    const std::uint32_t sbp = static_cast<std::uint32_t>(buf) & 0x3FFFu, sbw = static_cast<std::uint32_t>(buf >> 16) & 0x3Fu, spsm = static_cast<std::uint32_t>(buf >> 24) & 0x3Fu;
    const std::uint32_t dbp = static_cast<std::uint32_t>(buf >> 32) & 0x3FFFu, dbw = static_cast<std::uint32_t>(buf >> 48) & 0x3Fu,
                        dpsm = static_cast<std::uint32_t>(buf >> 56) & 0x3Fu;
    const std::uint32_t ssax = static_cast<std::uint32_t>(pos) & 0x7FFu, ssay = static_cast<std::uint32_t>(pos >> 16) & 0x7FFu;
    const std::uint32_t dsax = static_cast<std::uint32_t>(pos >> 32) & 0x7FFu, dsay = static_cast<std::uint32_t>(pos >> 48) & 0x7FFu;
    const std::uint32_t rrw = static_cast<std::uint32_t>(reg) & 0xFFFu, rrh = static_cast<std::uint32_t>(reg >> 32) & 0xFFFu;
    if (D.options.check_targets) D.event = dir == 0 ? "host upload" : dir == 1 ? "download" : "local copy";
    if (TexDump *td = texdump(); td && dir == 0)
        std::fprintf(td->uploads, "%llu\t%X\t%u\t%02X\t%u\t%u\t%u\t%u\n", static_cast<unsigned long long>(D.frame), dbp, dbw, dpsm, dsax, dsay, rrw, rrh);
    if (dir == 1 || dir == 2) {
        // Reads of pages a target owns: a real run needs them from the GPU (local copies #83, downloads #84).
        const PageSet src = hwpages::transfer_pages(spsm, sbp, sbw, ssax, ssay, rrw, rrh);
        settle_owed(src, dir == 1 ? "download" : "local copy source");  // (#346) read from GS memory by the CPU
        bool from = false;
        src.each([&](std::uint32_t p) { from = from || D.owner[p]; });
        if (dir == 1) ++T.t_downloads, T.t_downloads_from += from;
        else ++T.t_copies, T.t_copies_from += from;
        // A download of pages a target drew since they were last written back (#84): the one synchronous readback, before render_read_image reads GS memory. The emulation
        // thread waits for it only on a miss of the #48 cache; a hit's refresh runs it on this thread.
        if (dir == 1 && from) {
            if (D.options.cpu_off) D.dl_src = src;  // written back (or copied) when the download is read (#105)
            else write_back(src, Back::Download);
        }
        // A local copy is read by the CPU renderer from GS memory, which the owner's pages reach only through a write-back (#97).
        if (dir == 2 && from && D.options.cpu_off) D.why_read = "local copy source", write_back(src, Back::Read);
    }
    if (dir == 0 || dir == 2) {
        const PageSet dst = hwpages::transfer_pages(dpsm, dbp, dbw, dsax, dsay, rrw, rrh);
        // What the transfer leaves of a page a target owns is GS memory's from here on: the target's pixels go back first (#97).
        PageSet kept;  // pages whose owner takes the upload (#314): still the owner's afterwards
        if (D.options.cpu_off) {
            // Pages the rectangle covers whole need nothing back; the rest of a page it only partly writes is GS memory's from here on, so the target's pixels go back first.
            PageSet partial = dst;
            std::uint32_t pw, ph;
            page_dims(dpsm, pw, ph);
            const std::uint32_t X0 = (dsax + pw - 1) / pw * pw, Y0 = (dsay + ph - 1) / ph * ph, X1 = (dsax + rrw) / pw * pw, Y1 = (dsay + rrh) / ph * ph;
            if (dsax + rrw <= dbw * 64u && X1 > X0 && Y1 > Y0) partial = dst.without(hwpages::pages_of(dpsm, dbp, dbw, X0, Y0, X1 - 1, Y1 - 1));
            // (#314) A host upload in the owner's layout is the owner's to take on the GPU: no write-back, no wait.
            if (dir == 0) kept = upload_to_owners(partial, dbp, dbw, dpsm, dsax, dsay, rrw, rrh), partial.remove(kept);
            // (#346) Pages GS memory already owes bits to take this transfer's bits (nothing to write back: no target owns them), and a host upload over part of a CT32 / CT24
            // owner's pages puts their write-back off instead of waiting for it.
            owed_write(dst, dbp, dbw, dpsm, dsax, dsay, rrw, rrh);
            partial.remove(D.owed_all);
            if (dir == 0)  // one debt per owner (#358)
                for (PageSet got; (got = owe_pages(partial, dbp, dbw, dpsm, dsax, dsay, rrw, rrh)).any();) partial.remove(got);
            D.why_read = "transfer destination";
            static const bool dbg = std::getenv("PS2_HW_STALE") != nullptr;
            if (dbg) {
                std::string own;
                partial.each([&](std::uint32_t p) {
                    if (const Target *t = D.owner[p]; t && !D.synced.test(p) && own.size() < 200) {
                        char b[96];
                        std::snprintf(b, sizeof b, " p%u:%s bp %X bw %u psm %02X %ux%u", p, t->depth ? "z" : "c", t->bp, t->bw, t->psm, t->w1, t->h1);
                        own += b;
                    }
                });
                if (!own.empty())
                    std::fprintf(stderr, "[hw] transfer written back: dir %llu frame %llu dbp %X dbw %u dpsm %02X at %u,%u %ux%u, owners%s\n", static_cast<unsigned long long>(dir),
                                 static_cast<unsigned long long>(D.frame), dbp, dbw, dpsm, dsax, dsay, rrw, rrh, own.c_str());
            }
            // (#352) A page of a target not drawn for a second takes others of the target back in the same wait: uploads replace such old memory page by page (GT4's title
            // over the boot's 1024x1024 clear, which outlives the mode change at 5x: 100 waits in one frame). 32 pages: the buffer they are read through keeps its size (0.2 MB a
            // page at 5x; the whole target was +58 MB of RAM for good).
            PageSet back = partial;
            partial.each([&](std::uint32_t p) {
                const Target *t = D.owner[p];
                if (!t || D.synced.test(p) || t->tall || t->used + 60 >= D.frame) return;
                for (std::uint32_t i = 1; i < kPages && back.count() < 32; ++i)
                    if (const std::uint32_t q = (p + i) % kPages; D.owner[q] == t && !D.synced.test(q)) back.set(q);
            });
            write_back(back, Back::Read);
        }
        const bool over = memory_write(dst.without(kept), D.options.cpu_off) != 0;
        if (dir == 0) ++T.t_uploads, T.t_upload_pages += dst.count(), T.t_uploads_over += over;
        else T.t_copy_pages += dst.count(), T.t_copies_over += over;
    }
}

bool clut_load(std::uint64_t tex0, std::uint64_t texclut) {
    if (!g) return false;
    uploads_now();
    flares_end();
    if (!tone_take(nullptr, nullptr, 0, tex0, texclut)) ++g->epoch, clut_load_impl(tex0, texclut);
    return g->clut_kept_here;
}

// (A tile run keeps its loads until it ends: the callers are past loops_end().)
void clut_copy() {
    if (g && g->clut_kept_here) std::memcpy(g_state.clut, g->clut_values, sizeof g_state.clut);
}

void memory_loaded() {
    if (!g) return;
    flares_end(true), tone_end(true);  // GS memory was replaced: the tiles taken belong to the frame that was
    ++g->epoch;
    Draws &D = *g;
    settle("memory");
    owed_forget();
    D.atlas.tid = 0, D.atlas.target = nullptr, D.atlas.slot_valid = false;
    D.dl_src = PageSet{}, D.dl_pieces.clear();
    D.ups.clear(), D.up_rects.clear(), D.up_blocks.clear();  // the uploads' pixels are gone with the memory they were in
    clut_from_state();
    each_target([](Target &t) { t.valid = PageSet{}; });
    for (std::uint32_t p = 0; p < kPages; ++p) D.owner[p] = nullptr, D.serial[p] = ++D.clock;
    D.synced = PageSet{};
    D.stale = BlockSet{};
    if (D.options.check_targets) {
        D.shadow.assign(memory(), memory() + kMemorySize);
        D.marked = PageSet{};
        D.marked_gpu = PageSet{};
    }
}

void download_now() {
    if (!g) return;
    uploads_now();
    if (!g->dl_src.any()) return;
    loops_end();
    const PageSet src = g->dl_src;
    g->dl_src = PageSet{};
    ++g->epoch;
    write_back(src, Back::Download);
}

bool download_defer() {
    if (!g) return false;
    uploads_now();
    if (!g->dl_src.any()) return false;
    Draws &D = *g;
    loops_end();
    const PageSet want = D.dl_src;
    D.dl_src = PageSet{};
    ++D.epoch;
    settle("download");
    D.dl_pieces.clear();
    const double sx = D.options.scale_x, sy = D.options.scale_y;
    std::size_t bytes = 0;
    std::vector<Target *> owners;
    want.each([&](std::uint32_t p) {
        Target *t = D.owner[p];
        if (t && !D.synced.test(p) && std::find(owners.begin(), owners.end(), t) == owners.end()) owners.push_back(t);
    });
    std::vector<std::pair<Target *, std::size_t>> src;  // the target of each piece, for the copy
    for (Target *t : owners) {
        std::uint32_t pw, ph;
        page_dims(t->psm, pw, ph);
        const std::uint32_t pr = hwpages::per_row(t->bw, pw), tw = static_cast<std::uint32_t>(t->tex.width), th = static_cast<std::uint32_t>(t->tex.height);
        hwpages::each_logical(t->psm, t->bw, t->bp, 0, 0, t->w1 - 1, t->h1 - 1, [&](std::uint32_t logical, std::uint32_t p) {
            if (!want.test(p) || D.owner[p] != t || D.synced.test(p) || !newest_copy(*t, logical, p)) return;
            Draws::DlPiece c{};
            c.psm = t->psm, c.bp = t->bp, c.bw = t->bw, c.depth = t->depth, c.ct24 = !t->depth && t->psm == PSMCT24, c.tw = tw, c.th = th, c.page = p, c.at = bytes;
            c.x0 = (logical % pr) * pw, c.y0 = (logical / pr) * ph;
            c.x1 = std::min(c.x0 + pw, t->w1) - 1, c.y1 = std::min(c.y0 + ph, t->h1) - 1;
            c.X0 = back_at(c.x0, sx, tw), c.Y0 = back_at(c.y0, sy, th);
            c.W = back_at(c.x1, sx, tw) - c.X0 + 1;
            const std::uint32_t H = back_at(c.y1, sy, th) - c.Y0 + 1;
            bytes += static_cast<std::size_t>(c.W) * H * 4;
            D.dl_pieces.push_back(c);
            src.push_back({t, H});
        });
    }
    if (D.dl_pieces.empty()) return false;
    @autoreleasepool {
        id<MTLBuffer> buf = scratch(D.dl_buf, bytes);
        id<MTLBlitCommandEncoder> blit = blit_enc("download copy");
        for (std::size_t i = 0; i < D.dl_pieces.size(); ++i) {
            const Draws::DlPiece &c = D.dl_pieces[i];
            const std::uint32_t H = static_cast<std::uint32_t>(src[i].second);
            [blit copyFromTexture:src[i].first->tex sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(c.X0, c.Y0, 0) sourceSize:MTLSizeMake(c.W, H, 1) toBuffer:buf
                       destinationOffset:c.at
                  destinationBytesPerRow:c.W * 4
                destinationBytesPerImage:static_cast<NSUInteger>(c.W) * H * 4];
        }
        submit(false);
    }
    D.dl_seq = D.cb_seq;
    ++D.totals.b_dl_deferred;
    return true;
}

bool download_ready() {
    if (!g || g->dl_pieces.empty()) return true;
    for (const auto &r : g->recent)
        if (r.first >= g->dl_seq) return r.second.status >= MTLCommandBufferStatusCompleted;
    return true;  // (a buffer no longer in `recent` is complete)
}

void download_skip() {
    if (g) g->dl_src = PageSet{};
}

void download_resolve_begin() {
    if (!g || g->dl_pieces.empty()) return;
    Draws &D = *g;
    loops_end();
    const auto w0 = std::chrono::steady_clock::now();
    for (const auto &r : D.recent)
        if (r.first >= D.dl_seq) {
            if (block_on(r.second, meters::Wait::Download, "copy made at the download") > 0) ++D.totals.b_dl_waited;
            break;
        }
    if (g_trace_waits) {
        const auto w1 = std::chrono::steady_clock::now();
        WaitStat &w = g_wait_stats["download (copy made at the download, read at vblank)"];
        ++w.n;
        w.ns += std::chrono::duration_cast<std::chrono::nanoseconds>(w1 - w0).count();
        w.own_ns += std::chrono::duration_cast<std::chrono::nanoseconds>(w1 - w0).count();
        add_wait(std::chrono::duration<double, std::milli>(w1 - w0).count());
        ++g_wait_frame_n;
    }
    D.dl_save.resize(D.dl_pieces.size() * 8192);
    std::uint8_t *mem = memory();
    for (std::size_t i = 0; i < D.dl_pieces.size(); ++i) std::memcpy(D.dl_save.data() + i * 8192, mem + static_cast<std::size_t>(D.dl_pieces[i].page) * 8192, 8192);
    const std::uint8_t *base = static_cast<const std::uint8_t *>(D.dl_buf.contents);
    const double sx = D.options.scale_x, sy = D.options.scale_y;
    for (const Draws::DlPiece &c : D.dl_pieces) {
        const std::uint32_t *px = reinterpret_cast<const std::uint32_t *>(base + c.at);
        for (std::uint32_t y = c.y0; y <= c.y1; ++y) {
            const std::uint32_t *row = px + static_cast<std::size_t>(back_at(y, sy, c.th) - c.Y0) * c.W;
            for (std::uint32_t x = c.x0; x <= c.x1; ++x) write_pixel(c.ct24 ? PSMCT32 : c.psm, c.bp, c.bw, x, y, memory_value(c.depth, c.psm, row[back_at(x, sx, c.tw) - c.X0]));
        }
    }
}

void download_resolve_end() {
    if (!g || g->dl_pieces.empty()) return;
    Draws &D = *g;
    std::uint8_t *mem = memory();
    // Every saved page was taken before any piece was written: each is GS memory's own.
    for (std::size_t i = D.dl_pieces.size(); i-- > 0;) std::memcpy(mem + static_cast<std::size_t>(D.dl_pieces[i].page) * 8192, D.dl_save.data() + i * 8192, 8192);
    D.dl_pieces.clear();
}

void save_memory() {
    if (!g) return;
    uploads_now();
    loops_end();
    ++g->epoch;
    PageSet all;
    for (std::uint32_t p = 0; p < kPages; ++p) all.set(p);
    write_back(all, Back::State);
    clut_copy();
}

void compare_memory() {
    if (!g) return;
    uploads_now();
    PageSet all;
    for (std::uint32_t p = 0; p < kPages; ++p) all.set(p);
    write_back(all, Back::Compare);
}

std::uint64_t readbacks() { return g_readbacks.load(std::memory_order_relaxed); }

int finish() {
    if (!g) return 1;
    loops_end();
    Totals &T = g->totals;
    if (g->tsv) std::fclose(g->tsv);
    // The pipelines still building: the replay is over, so this is no frame's wait.
    if (g->building) dispatch_group_wait(g->building, DISPATCH_TIME_FOREVER);
    {
        std::uint64_t ready = 0, failed = 0, hits = 0;
        double total_ms = 0.0, max_ms = 0.0;
        for (const auto &kv : g->specs) {
            ready += kv.second.state == 1, failed += kv.second.state == 2, hits += kv.second.archive_hit;
            total_ms += kv.second.ms, max_ms = std::max(max_ms, kv.second.ms);
        }
        const char *mode = g->options.pipelines == Options::Pipelines::Uber      ? "uber"
                           : g->options.pipelines == Options::Pipelines::Sync    ? "sync"
                           : g->options.pipelines == Options::Pipelines::Compare ? "compare"
                                                                                 : "async";
        std::fprintf(
            stderr,
            "[hw] pipelines (%s): ubershaders ready before the first draw in %.0f ms; %llu keys seen, %llu specialised pipelines built (%llu from the archive, %llu failed), %.0f ms of compile in all, "
            "longest %.0f ms\n",
            mode, T.uber_build_ms, static_cast<unsigned long long>(g->seen.size()), static_cast<unsigned long long>(ready), static_cast<unsigned long long>(hits),
            static_cast<unsigned long long>(failed), total_ms, max_ms);
        std::fprintf(
            stderr,
            "[hw] draws by pipeline: %llu specialised, %llu ubershader (the key's pipeline was not ready); %llu draws waited for a compile on the drawing thread (%.0f ms)\n",
            static_cast<unsigned long long>(T.draws_spec), static_cast<unsigned long long>(T.draws_uber), static_cast<unsigned long long>(T.stalls), T.stall_ms);
        if (T.ab_draws) {
            std::fprintf(
                stderr,
                "[hw] ubershader against the specialised pipeline, same input, %llu draws, %llu pixels: pipeline blends in the colour output: %llu pixels differ (%llu draws, worst %d per channel); "
                "pipeline blends in fixed function: %llu pixels differ (%llu draws, worst %d); Z values that differ: %llu (%llu draws)\n",
                static_cast<unsigned long long>(T.ab_draws), static_cast<unsigned long long>(T.ab_pixels), static_cast<unsigned long long>(T.ab_diff[0]),
                static_cast<unsigned long long>(T.ab_draws_diff[0]), T.ab_worst[0], static_cast<unsigned long long>(T.ab_diff[1]),
                static_cast<unsigned long long>(T.ab_draws_diff[1]), T.ab_worst[1], static_cast<unsigned long long>(T.ab_z_diff),
                static_cast<unsigned long long>(T.ab_draws_z_diff));
        }
        save_archive();
        if (!g->options.keys_out.empty()) write_keys(g->options.keys_out.c_str());
    }
    std::fprintf(stderr, "[hw] %llu primitives: %llu drawn with Metal (%llu points, %llu lines, %llu triangles, %llu sprites), %llu textured, %llu unsupported\n",
                 static_cast<unsigned long long>(T.draws), static_cast<unsigned long long>(T.drawn), static_cast<unsigned long long>(T.by_prim[0]),
                 static_cast<unsigned long long>(T.by_prim[1]), static_cast<unsigned long long>(T.by_prim[2]), static_cast<unsigned long long>(T.by_prim[3]),
                 static_cast<unsigned long long>(T.textured), static_cast<unsigned long long>(T.unsupported));
    {
        const auto u = [](std::uint64_t v) { return static_cast<unsigned long long>(v); };
        std::fprintf(
            stderr,
            "[hw] textures from drawn pages (#81): %llu draws read one target in place (its layout), %llu through GS addresses from one target, %llu from two; %llu of them read the target they draw into "
            "(a copy of the region first, %.1f Mpixels copied) and %llu their own pixels (framebuffer fetch, #129), %llu limited to their UV box (#98) (%llu after a second owner's pages of the same layout were converted into the first, #153); %llu decoded from GS memory after a write-back of their targets' pages (pages no target covers, #256); left to the CPU renderer: %llu mipmapped, %llu over more than two targets\n",
            u(T.x_direct), u(T.x_view), u(T.x_view2), u(T.x_copy), T.x_copy_px / 1e6, u(T.x_self), u(T.x_uv_box), u(T.x_uv_merged), u(T.x_cover_back), u(T.x_left_mip),
            u(T.x_left_many));
        // Printed by name, in name order.
        const auto named = [&](const std::unordered_map<std::uint32_t, std::uint64_t> &m, bool conv) {
            std::map<std::string, std::uint64_t> out;
            for (const auto &[k, n] : m) {
                char b[96];
                const std::uint32_t a = k & 0xFFu, o = (k >> 8) & 0xFFu;
                const bool ad = (k >> 16) & 1u, od = (k >> 17) & 1u, f = (k >> 18) & 1u;
                if (conv) std::snprintf(b, sizeof b, "%s %02X from %s %02X%s", ad ? "Z" : "colour", a, od ? "Z" : "colour", o, f ? " (same layout)" : "");
                else std::snprintf(b, sizeof b, "PSM %02X from %s %02X%s, %s", a, ad ? "Z" : "colour", o, od ? " and another target" : "", f ? "in place" : "through GS addresses");
                out[b] += n;
            }
            for (const auto &[k, n] : out) std::fprintf(stderr, "[hw]   %s: %llu\n", k.c_str(), u(n));
        };
        named(T.x_kinds, false);
        std::fprintf(
            stderr,
            "[hw] pages a draw needs that another target owns (#81): %llu converted on the GPU in %llu passes, %llu of them from a target with the same layout (read at the scale); "
            "%llu converted from a Z24 target with GS memory's byte above its 24 bits (#101); %llu textures and %llu CLUT entries over a Z24 target's pages; %llu conversions held "
            "while the draws after them overwrote their pages, %llu pages not converted because they did, %llu converted in part (#303)\n",
            u(T.x_conv_pages), u(T.x_conv_passes), u(T.x_conv_same), u(T.x_z24_pages), u(T.x_z24_tex), u(T.x_z24_clut), u(T.x_conv_held), u(T.x_conv_dropped), u(T.x_conv_partial));
        named(T.x_conv_kinds, true);
        std::fprintf(
            stderr,
            "[hw] CLUTs (#82): %llu loads (%llu left as they were, #327), %llu with entries in a target (read there by the shader); %llu snapshots (entries copied out before their target was drawn over, or gathered "
            "from several places); %llu draws with GS memory's indices and a palette from a target; %llu value entries read by checked draws DIFFER from the CPU renderer's CLUT\n",
            u(T.x_cluts), u(T.x_clut_skips), u(T.x_clut_from), u(T.x_snaps), u(T.x_indexed), u(T.x_clut_bad));
        if (g->options.scale_x == 1.0 && g->options.scale_y == 1.0)
            std::fprintf(
                stderr,
                "[hw] checked runs reload the drawn pages a draw reads from GS memory first, so each is compared from the reference's input: %llu pages for textures, %llu for CLUT loads\n",
                u(T.x_seeded), u(T.x_clut_seeded));
        const auto line = [&](const char *what, const Totals::Reads &R) {
            if (R.draws)
                std::fprintf(stderr,
                             "[hw]   %s: %llu checked draws, %llu pixels, %llu changed by the CPU renderer, %llu beyond the tolerance, %llu DEFECTS, %llu Z DEFECTS; worst %d\n",
                             what, u(R.draws), u(R.pixels), u(R.changed), u(R.beyond), u(R.defects), u(R.z_defects), R.worst);
        };
        std::fprintf(
            stderr,
            "[hw]   listed cause there: %llu pixels of draws whose texture is pages they write (the CPU renderer reads its own earlier pixels, the GPU the pages before the draw)\n",
            u(T.x_loop_px));
        line("textures from targets", T.r_tex);
        line("textures from the target drawn into", T.r_self);
        line("CLUT from a target", T.r_clut);
    }
    if (T.f_tex) {
        std::fprintf(
            stderr,
            "[hw] textured draws drawn: %llu (bilinear %llu, UV %llu, TCC %llu); TFX modulate/decal/highlight/highlight2 %llu/%llu/%llu/%llu; CLAMP S repeat/clamp/region clamp/region repeat %llu/%llu/%llu/%llu, T %llu/%llu/%llu/%llu\n",
            static_cast<unsigned long long>(T.f_tex), static_cast<unsigned long long>(T.f_bilinear), static_cast<unsigned long long>(T.f_fst),
            static_cast<unsigned long long>(T.f_tcc), static_cast<unsigned long long>(T.f_tfx[0]), static_cast<unsigned long long>(T.f_tfx[1]),
            static_cast<unsigned long long>(T.f_tfx[2]), static_cast<unsigned long long>(T.f_tfx[3]), static_cast<unsigned long long>(T.f_wms[0]),
            static_cast<unsigned long long>(T.f_wms[1]), static_cast<unsigned long long>(T.f_wms[2]), static_cast<unsigned long long>(T.f_wms[3]),
            static_cast<unsigned long long>(T.f_wmt[0]), static_cast<unsigned long long>(T.f_wmt[1]), static_cast<unsigned long long>(T.f_wmt[2]),
            static_cast<unsigned long long>(T.f_wmt[3]));
        std::string formats;
        for (std::uint32_t psm = 0; psm < 64; ++psm)
            if (T.by_tpsm[psm])
                formats += (formats.empty() ? "" : ", ") + std::string("PSM ") + [&] {
                    char b[16];
                    std::snprintf(b, sizeof b, "%02X", psm);
                    return std::string(b);
                }() + " " + std::to_string(T.by_tpsm[psm]);
        std::fprintf(stderr, "[hw] texture formats: %s\n", formats.c_str());
        std::fprintf(stderr, "[hw] texture cache: %llu hits, %llu decoded (%.0f ms on the CPU, peak %.0f MB)\n", static_cast<unsigned long long>(T.tex_hits),
                     static_cast<unsigned long long>(T.tex_misses), T.tex_decode_us / 1000.0, T.tex_bytes_max / 1048576.0);
    }
    if (!T.tex_frames.empty()) {
        std::fprintf(
            stderr,
            "[hw] texture time on the drawing thread per frame (#74), cumulative counters differenced: key (CLUT and page versions, #80; a hash of the pages on every draw before it) / decode loops / upload+wait, ms; hits, decodes, Mpixels decoded\n");
        Totals::TexFrame prev{};
        for (const auto &f : T.tex_frames) {
            std::fprintf(stderr, "[hw]   frame %llu: key %.2f  loops %.2f  upload %.2f  hits %llu  decodes %llu  %.2f Mpx\n", static_cast<unsigned long long>(f.frame),
                         (f.key_ns - prev.key_ns) / 1e6, (f.loop_ns - prev.loop_ns) / 1e6, (f.up_ns - prev.up_ns) / 1e6, static_cast<unsigned long long>(f.hits - prev.hits),
                         static_cast<unsigned long long>(f.misses - prev.misses), (f.px - prev.px) / 1e6);
            prev = f;
        }
    }
    {
        // The target table (#80).
        const auto u = [](std::uint64_t v) { return static_cast<unsigned long long>(v); };
        std::fprintf(
            stderr,
            "[hw] target table (#80): %llu targets made, %llu grown, %llu dropped, at most %llu at once; GPU draws marked %llu pages (not again within a run, #359) and took %llu valid pages from other targets\n",
            u(T.t_made), u(T.t_grown), u(T.t_dropped), u(T.t_max), u(T.t_draw_pages), u(T.t_taken));
        std::fprintf(
            stderr,
            "[hw] GS memory writes: %llu host uploads (%llu pages, %llu over a target), %llu local copies (%llu pages, %llu over a target), %llu draws left to the CPU renderer (%llu pages, %llu over a target); "
            "%llu valid target pages invalidated; %llu pages loaded from GS memory into targets in %llu passes (%llu whose newest contents were in another target: a GPU conversion in a real run, #81)\n",
            u(T.t_uploads), u(T.t_upload_pages), u(T.t_uploads_over), u(T.t_copies), u(T.t_copy_pages), u(T.t_copies_over), u(T.t_cpu_draws), u(T.t_cpu_pages), u(T.t_cpu_over),
            u(T.t_invalidated), u(T.t_loaded), u(T.t_loads), u(T.t_loaded_other));
        if (T.t_up_gpu)
            std::fprintf(
                stderr,
                "[hw] host uploads over part of an owned page taken by the owner on the GPU (#314): %llu (%llu pages, %llu rectangles), %llu before all their pixels came\n",
                u(T.t_up_gpu), u(T.t_up_gpu_pages), u(T.t_up_gpu_rects), u(T.t_up_early));
        if (T.b_owed)
            std::fprintf(stderr,
                         "[hw] host uploads over part of an owned page copied on the GPU instead of written back (#346): %llu (%llu pages); %llu pages loaded back keeping the "
                         "owner's pixels, %llu taken by a draw, %llu debts settled into GS memory\n",
                         u(T.b_owed), u(T.b_owed_pages), u(T.b_owed_kept), u(T.b_owed_dropped), u(T.b_owed_settled));
        std::fprintf(
            stderr,
            "[hw] reads of pages a target owns: %llu of %llu local copies (#83), %llu of %llu downloads (#84); texture contents versioned again %llu times (%llu blocks hashed)\n",
            u(T.t_copies_from), u(T.t_copies), u(T.t_downloads_from), u(T.t_downloads), u(T.v_hashes), u(T.v_blocks));
        std::fprintf(
            stderr,
            "[hw] written back from the targets into GS memory (#84, #88): %llu downloads (%llu pages), %llu state saves (%llu pages), %llu reads for the CPU (#97: Z24 pages, local copies, transfers over drawn pages, draws left to the CPU renderer; %llu pages), %.1f ms in all with "
            "%llu comparisons (%llu pages)\n",
            u(T.b_downloads), u(T.b_download_pages), u(T.b_states), u(T.b_state_pages), u(T.b_reads), u(T.b_read_pages), T.b_ns / 1e6, u(T.b_compares), u(T.b_compare_pages));
        if (T.b_compares)
            std::fprintf(
                stderr,
                "[hw] written-back pages against the CPU renderer's memory: colour %llu pixels, %llu exact, %llu within the tolerance, %llu beyond (worst %d per channel); "
                "Z %llu values, %llu exact, %llu within the tolerance, %llu beyond\n",
                u(T.b_px), u(T.b_exact), u(T.b_near), u(T.b_far), T.b_worst, u(T.b_z_px), u(T.b_z_exact), u(T.b_z_near), u(T.b_z_far));
        Totals::TableFrame prev{};
        for (const auto &f : T.table_frames) {
            std::fprintf(
                stderr,
                "[hw]   frame %llu: %llu targets, %llu pages marked drawn, %llu uploads (%llu over a target), %llu target pages invalidated, %llu loaded, %llu written by CPU draws, %llu texture contents versioned again\n",
                u(f.frame), u(f.targets), u(f.draw_pages - prev.draw_pages), u(f.uploads - prev.uploads), u(f.uploads_over - prev.uploads_over),
                u(f.invalidated - prev.invalidated), u(f.loaded - prev.loaded), u(f.cpu_pages - prev.cpu_pages), u(f.hashes - prev.hashes));
            prev = f;
        }
        std::vector<const Target *> live;
        each_target([&](Target &t) { live.push_back(&t); });
        std::sort(live.begin(), live.end(), [](const Target *a, const Target *b) { return a->id < b->id; });
        std::fprintf(stderr, "[hw] targets at the end: id, kind, base page, width, format, GS pixels, pages covered / valid / owned, last frame drawn\n");
        for (const Target *t : live) {
            std::uint32_t owned = 0;
            for (std::uint32_t p = 0; p < kPages; ++p) owned += g->owner[p] == t;
            std::fprintf(stderr, "[hw]   %u %s %03X %u %02X %ux%u %u/%u/%u %llu\n", t->id, t->depth ? "Z" : "colour", t->bp / 32, t->bw, t->psm, t->w1, t->h1, t->pages.count(),
                         t->valid.count(), owned, u(t->used));
        }
        if (g->options.check_targets) {
            checkpoint();
            std::fprintf(
                stderr,
                "[hw] target table against the reference (--hw-check-targets): %llu checks, %llu pages changed in GS memory, %llu MISSED by the table, %llu marked but unchanged, %llu with the WRONG OWNER; "
                "%llu target pixels compared with GS memory before 1x draws, %llu DIFFER (%llu draws); %llu texture cache hits decoded again, %llu STALE\n",
                u(T.k_points), u(T.k_changed), u(T.k_missed), u(T.k_over), u(T.k_owner), u(T.k_px), u(T.k_px_bad), u(T.k_draws_bad), u(T.k_hits), u(T.k_stale));
            for (const std::string &line : g->table_samples) std::fprintf(stderr, "[hw]   %s\n", line.c_str());
        }
    }
    if (T.mip_draws || T.mip_left)
        std::fprintf(
            stderr,
            "[hw] mipmapped draws (#73): %llu drawn, %llu left to the CPU renderer (levels that are not an MTLTexture's); of %llu pixels in their rectangles the CPU renderer changed %llu, "
            "%llu differ by more than the tolerance, all but %llu of them at the alpha test's threshold (listed cause); worst %d; %llu Z values differ by more than 1 away from it\n",
            static_cast<unsigned long long>(T.mip_draws), static_cast<unsigned long long>(T.mip_left), static_cast<unsigned long long>(T.mip_pixels),
            static_cast<unsigned long long>(T.mip_changed), static_cast<unsigned long long>(T.mip_over + T.mip_aref), static_cast<unsigned long long>(T.mip_over), T.mip_worst,
            static_cast<unsigned long long>(T.mip_z_over));
    {
        settle("finish");
        submit(true);
        for (const Draws::FrameRec &f : g->frame_recs) {
            // The union of the frame's command buffers' busy intervals (the upload command buffer may overlap the frame's, #95).
            auto it = g->gpu_iv.find(f.no);
            if (it == g->gpu_iv.end()) continue;
            std::sort(it->second.begin(), it->second.end());
            double total = 0, end = -1;
            for (const auto &iv : it->second) {
                const double a = std::max(iv.first, end);
                if (iv.second > a) total += iv.second - a;
                end = std::max(end, iv.second);
            }
            g->frame_recs[&f - g->frame_recs.data()].gpu_ms = total;
        }
        std::vector<double> ms;
        double passes = 0, other = 0, blits = 0, draws = 0, cbs = 0, calls = 0, dld = 0, dst = 0, old = 0, ost = 0;
        for (const Draws::FrameRec &f : g->frame_recs) {
            if (f.draws < 50) continue;  // frames that drew almost nothing are not the scene
            ms.push_back(f.gpu_ms), passes += f.draw_passes, other += f.other_passes, blits += f.blits, draws += f.draws, cbs += f.cbs, calls += f.calls, dld += f.draw_ld,
                dst += f.draw_st, old += f.other_ld, ost += f.other_st;
        }
        et_report();
        std::fprintf(stderr, "[hw] Z32 page rectangles (#92): %llu written inside a draw pass with the strips, %llu by a compute dispatch\n",
                     static_cast<unsigned long long>(g->totals.z_inpass), static_cast<unsigned long long>(g->totals.z_compute));
        if (!ms.empty()) {
            std::sort(ms.begin(), ms.end());
            double sum = 0;
            for (double v : ms) sum += v;
            const double n = static_cast<double>(ms.size());
            std::fprintf(
                stderr,
                "[hw] frame recording (#86, #91): %zu frames with 50+ draws, per frame %.0f draws in %.0f draw calls, %.0f draw passes + %.0f other passes + %.0f blit encoders, %.2f command buffers; "
                "draw passes ended by: target switch %.0f, depth change %.0f, blit %.0f, other pass %.0f per frame; GPU time per frame mean %.2f ms, median %.2f, p95 %.2f, max %.2f (scale %.2gx%.2g)%s\n",
                ms.size(), draws / n, calls / n, passes / n, other / n, blits / n, cbs / n, g->brk[0] / n, g->brk[1] / n, g->brk[2] / n, g->brk[3] / n, sum / n, ms[ms.size() / 2],
                ms[static_cast<std::size_t>((ms.size() - 1) * 0.95)], ms.back(), g->options.scale_x, g->options.scale_y, g->failed || g->async_failed ? ", WITH ERRORS" : "");
            std::fprintf(stderr, "[hw] attachment traffic per frame (#92): draw passes load %.0f MB / store %.0f MB, other passes load %.0f MB / store %.0f MB; %.0f MB in all\n",
                         dld / n / 1e6, dst / n / 1e6, old / n / 1e6, ost / n / 1e6, (dld + dst + old + ost) / n / 1e6);
            std::vector<std::pair<std::string, std::pair<std::uint64_t, std::uint64_t>>> rows(g->traffic.begin(), g->traffic.end());
            std::sort(rows.begin(), rows.end(), [](const auto &a, const auto &b) { return a.second.second > b.second.second; });
            double tot_frames = static_cast<double>(g->frame_recs.size());
            for (std::size_t i = 0; i < rows.size() && i < 8; ++i)
                std::fprintf(stderr, "[hw]   %-60s %7.1f passes, %8.1f MB per frame\n", rows[i].first.c_str(), rows[i].second.first / tot_frames,
                             rows[i].second.second / tot_frames / 1e6);
        }
        {
            const Draws::Atlas &A = g->atlas;
            const double nf = std::max<double>(1.0, static_cast<double>(g->frame_recs.size()));
            std::string why;
            for (const auto &kv : A.why) why += " " + kv.first + " " + std::to_string(kv.second) + ",";
            std::fprintf(
                stderr,
                "[hw] colour-tile loop schedule (#90, step 3)%s: %llu scratch slots in %llu epochs (%llu laps of the atlas), %llu strips and %llu conversions deferred, %llu scratch draws left "
                "out of the atlas, %llu pixels read before a draw covered them; %llu settles (%.1f per frame) by:%s %llu copies of the atlas slot back into the scratch\n",
                A.enabled ? "" : " OFF", static_cast<unsigned long long>(A.slots), static_cast<unsigned long long>(A.epochs), static_cast<unsigned long long>(A.wraps),
                static_cast<unsigned long long>(A.strips), static_cast<unsigned long long>(A.convs), static_cast<unsigned long long>(A.ineligible),
                static_cast<unsigned long long>(A.uncovered), static_cast<unsigned long long>(A.settles), static_cast<double>(A.settles) / nf, why.c_str(),
                static_cast<unsigned long long>(A.copy_backs));
        }
        {
            const Draws::Tone &K = g->tone;
            std::string why;
            for (const auto &kv : K.why) why += " " + kv.first + " " + std::to_string(kv.second) + ",";
            std::fprintf(
                stderr,
                "[hw] colour-tile loop as one pass (#128)%s: %llu runs, %llu tiles in %llu passes (%llu events not drawn), %llu runs ended half way through a tile, %llu draws "
                "replayed (%llu lost); %llu first tiles rejected:%s\n",
                K.on ? "" : " OFF", static_cast<unsigned long long>(K.runs), static_cast<unsigned long long>(K.done), static_cast<unsigned long long>(K.passes),
                static_cast<unsigned long long>(K.events), static_cast<unsigned long long>(K.breaks), static_cast<unsigned long long>(K.replayed),
                static_cast<unsigned long long>(K.lost), static_cast<unsigned long long>(K.rejects), why.c_str());
        }
        {
            const Draws::Flares &F = g->flares;
            std::fprintf(stderr,
                         "[hw] light visibility loop as one pass (#409)%s: %llu lamps in %llu passes, %llu sprites drawn (%llu lost), %llu loops ended half way through a lamp\n",
                         F.on ? "" : " OFF", static_cast<unsigned long long>(F.done), static_cast<unsigned long long>(F.passes), static_cast<unsigned long long>(F.drawn),
                         static_cast<unsigned long long>(F.lost), static_cast<unsigned long long>(F.breaks));
        }
        std::fprintf(stderr, "[hw] %llu pipelines, %.1f ms GPU in command buffers that were waited for (checks, readbacks)%s\n", static_cast<unsigned long long>(T.pipelines),
                     T.gpu_ms, g->failed || g->async_failed ? ", WITH ERRORS" : "");
    }
    std::fprintf(
        stderr,
        "[hw] state in the drawn primitives: blend %llu (PABE %llu), fog %llu, alpha test %llu (write on fail %llu), DATE %llu, frame mask %llu, Z test %llu (Z32 %llu, Z written %llu), "
        "CT16 %llu, CT24 %llu, FBA %llu, no colour clamp %llu, SCANMSK %llu, flat shading %llu\n",
        static_cast<unsigned long long>(T.f_abe), static_cast<unsigned long long>(T.f_pabe), static_cast<unsigned long long>(T.f_fog), static_cast<unsigned long long>(T.f_ate),
        static_cast<unsigned long long>(T.f_afail), static_cast<unsigned long long>(T.f_date), static_cast<unsigned long long>(T.f_mask), static_cast<unsigned long long>(T.f_z),
        static_cast<unsigned long long>(T.f_z32), static_cast<unsigned long long>(T.f_zlt), static_cast<unsigned long long>(T.f_ct16), static_cast<unsigned long long>(T.f_ct24),
        static_cast<unsigned long long>(T.f_fba), static_cast<unsigned long long>(T.f_noclamp), static_cast<unsigned long long>(T.f_scanmsk),
        static_cast<unsigned long long>(T.f_flat));
    std::fprintf(
        stderr,
        "[hw] blends left to framebuffer fetch, by first cause (no DATE or frame mask): C = Ad %llu, PABE %llu, wrap %llu, CT16 %llu, equation with 1 + C %llu, As or FIX above 0x80 %llu\n",
        static_cast<unsigned long long>(T.why[0]), static_cast<unsigned long long>(T.why[1]), static_cast<unsigned long long>(T.why[2]), static_cast<unsigned long long>(T.why[3]),
        static_cast<unsigned long long>(T.why[4]), static_cast<unsigned long long>(T.why[5]));
    std::vector<std::pair<std::uint64_t, std::uint64_t>> mask_fetch(T.mask_fetch.begin(), T.mask_fetch.end());
    std::sort(mask_fetch.begin(), mask_fetch.end());
    for (const auto &[key, n] : mask_fetch)
        if (n * 20 >= T.v_fetch_mask)
            std::fprintf(stderr, "[hw] frame mask with fetch: PSM %02X FBMSK %08X: %llu draws\n", static_cast<unsigned>(key >> 32), static_cast<unsigned>(key & 0xFFFFFFFFu),
                         static_cast<unsigned long long>(n));
    std::fprintf(
        stderr,
        "[hw] colour draws: %llu blend in the pipeline (dual-source), %llu with framebuffer fetch (%llu for DATE, %llu for a frame mask the colour write mask cannot do, %llu for a blend it cannot do), %llu with neither; %llu use a colour write mask for a whole-channel FBMSK or RGB_ONLY\n",
        static_cast<unsigned long long>(T.v_fixed), static_cast<unsigned long long>(T.v_fetch), static_cast<unsigned long long>(T.v_fetch_date),
        static_cast<unsigned long long>(T.v_fetch_mask), static_cast<unsigned long long>(T.v_fetch_blend), static_cast<unsigned long long>(T.v_plain),
        static_cast<unsigned long long>(T.v_wmask));
    if (T.checked) {
        std::fprintf(
            stderr,
            "[hw] checked %llu draws at 1x: %llu pixels in the rectangles, %llu changed by the CPU renderer; %llu pixels differ at all, %llu beyond 2 per channel (8 on CT16): "
            "%llu where the hardware path agrees with the exact integer model (the CPU renderer's float rounding), %llu where the Z test is decided by a unit of Z (listed cause), %llu where a point-sampled texel is decided within 1/64 texel of its boundary, or the alpha test by a value within 1 of its threshold (listed cause), %llu where an interpolated colour, alpha or fog value sits within a thousandth under an integer and the shader's rounding takes the next one (listed cause), %llu DEFECTS (%llu coverage, %llu colour) in %llu draws; worst %d\n",
            static_cast<unsigned long long>(T.checked), static_cast<unsigned long long>(T.pixels), static_cast<unsigned long long>(T.changed),
            static_cast<unsigned long long>(T.any_diff), static_cast<unsigned long long>(T.noise + T.zlsb + T.uv_edge + T.interp_edge + T.defect),
            static_cast<unsigned long long>(T.noise), static_cast<unsigned long long>(T.zlsb), static_cast<unsigned long long>(T.uv_edge),
            static_cast<unsigned long long>(T.interp_edge), static_cast<unsigned long long>(T.defect), static_cast<unsigned long long>(T.defect_cover),
            static_cast<unsigned long long>(T.defect_rgb), static_cast<unsigned long long>(T.draws_bad), T.worst);
        std::fprintf(stderr, "[hw] lines (a quad per line against the CPU renderer's DDA, no model): %llu pixels beyond the tolerance, %llu Z values\n",
                     static_cast<unsigned long long>(T.line_bad), static_cast<unsigned long long>(T.line_z));
        std::fprintf(
            stderr,
            "[hw] Z: %llu draws with the Z buffer on the frame, not compared; %llu pixels compared, %llu differ from the CPU renderer, beyond the tolerance (1; 512 for Z32): %llu agree with the model, %llu within 4 units, or a thousandth of the Z span of the triangle (rasteriser Z precision on slivers, listed cause), %llu decided by a texel at its boundary or the alpha test at its threshold (listed cause), %llu DEFECTS in %llu draws; worst %u\n",
            static_cast<unsigned long long>(T.z_aliased), static_cast<unsigned long long>(T.z_pixels), static_cast<unsigned long long>(T.z_diff1),
            static_cast<unsigned long long>(T.z_noise), static_cast<unsigned long long>(T.z_interp), static_cast<unsigned long long>(T.z_uv),
            static_cast<unsigned long long>(T.z_defect), static_cast<unsigned long long>(T.draws_z_bad), T.zworst);
        for (const std::string &s : g->samples) std::fprintf(stderr, "[hw]   %s\n", s.c_str());
    } else {
        std::fprintf(stderr, "[hw] scale %gx%g: no comparison (the targets are not synced from GS memory off 1x)\n", g->options.scale_x, g->options.scale_y);
    }
    return g->failed ? 1 : (T.defect || T.z_defect || T.k_missed || T.k_owner || T.k_px_bad || T.k_stale) ? 2 : 0;
}


// A seeded random walk over the GS state space, to reach what the captures do not: Z32 writes, DATE, PABE, FBA, no colour clamp, SCANMSK, partial masks on every frame format, all
// alpha equations, every alpha test and fail mode. Each primitive is checked as in a replay (same Metal draw, same comparison against the CPU renderer), with random memory behind it.
int selftest(unsigned count, std::uint32_t seed, const Options &o) {
    setenv("PS2_GS_RENDERER", "hw", 1);
    gs::init();
    if (!start(o)) return 1;
    std::uint64_t rng = 0x9E3779B97F4A7C15ull ^ (static_cast<std::uint64_t>(seed) << 17 | seed);
    const auto next = [&]() {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        return rng;
    };
    const auto pick = [&](std::uint32_t n) { return static_cast<std::uint32_t>((next() >> 11) % n); };
    std::uint8_t *mem = gs::memory();
    for (std::size_t i = 0; i < gs::kMemorySize; ++i) mem[i] = static_cast<std::uint8_t>(next() >> 24);
    memory_loaded();
    constexpr std::uint32_t kWidth = 320, kRows = 96;
    gs::write(0x1A, 1);  // PRMODECONT: the attributes come from PRIM
    for (unsigned it = 0; it < count; ++it) {
        const std::uint32_t fpsm = pick(3) == 0 ? PSMCT24 : pick(2) ? PSMCT32 : PSMCT16;
        const std::uint32_t zfmt = pick(3);  // 0 Z32, 1 Z24, 2 Z16
        const std::uint32_t zpsm = zfmt == 0 ? PSMZ32 : zfmt == 1 ? PSMZ24 : PSMZ16;
        const std::uint32_t fbmsk = pick(4) == 0 ? static_cast<std::uint32_t>(next()) : pick(8) == 0 ? 0xFF000000u : 0u;
        gs::write(0x4C, (0ull << 0) | (static_cast<std::uint64_t>(kWidth / 64) << 16) | (static_cast<std::uint64_t>(fpsm) << 24) | (static_cast<std::uint64_t>(fbmsk) << 32));
        gs::write(0x4E, 256ull | (static_cast<std::uint64_t>(zpsm & 0xF) << 24) | (static_cast<std::uint64_t>(pick(4) == 0) << 32));
        gs::write(0x40, 0ull | (static_cast<std::uint64_t>(kWidth - 1) << 16) | (0ull << 32) | (static_cast<std::uint64_t>(kRows - 1) << 48));
        gs::write(0x18, 0);
        const std::uint32_t ztst = pick(4), atst = pick(8), afail = pick(4);
        const std::uint64_t test = (pick(3) != 0 ? 1ull : 0ull) | (static_cast<std::uint64_t>(atst) << 1) | (static_cast<std::uint64_t>(pick(256)) << 4) |
                                   (static_cast<std::uint64_t>(afail) << 12) | (static_cast<std::uint64_t>(pick(5) == 0) << 14) | (static_cast<std::uint64_t>(pick(2)) << 15) |
                                   (static_cast<std::uint64_t>(pick(4) != 0) << 16) | (static_cast<std::uint64_t>(ztst) << 17);
        gs::write(0x47, test);
        gs::write(0x42, pick(3) | (static_cast<std::uint64_t>(pick(3)) << 2) | (static_cast<std::uint64_t>(pick(3)) << 4) | (static_cast<std::uint64_t>(pick(3)) << 6) |
                            (static_cast<std::uint64_t>(pick(256)) << 32));
        gs::write(0x46, pick(4) != 0);
        gs::write(0x49, pick(3) == 0);
        gs::write(0x4A, pick(4) == 0);
        gs::write(0x3D, next() & 0xFFFFFF);
        gs::write(0x22, pick(6) == 0 ? 2 + pick(2) : 0);
        const std::uint32_t prims[] = {0, 1, 1, 3, 3, 3, 4, 5, 6, 6};
        const std::uint32_t prim = prims[pick(10)];
        const bool iip = pick(2), fge = pick(3) == 0, abe = pick(3) != 0;
        // Textures: every format (and the Z formats read back as colour), all four CLAMP modes, point and bilinear, all TFX, TCC, TEXA and AEM, ST/Q and UV.
        const bool tme = pick(5) < 3, fst = pick(3) == 0;
        std::uint32_t tw_log = 3 + pick(6), th_log = 3 + pick(6);
        if (tme) {
            static const std::uint32_t psms[] = {PSMCT32, PSMCT24, PSMCT16, PSMCT16S, PSMT8, PSMT4, PSMT8H, PSMT4HL, PSMT4HH, PSMZ32, PSMZ24, PSMZ16, PSMZ16S};
            static const std::uint32_t cpsms[] = {PSMCT32, PSMCT24, PSMCT16, PSMCT16S};
            const std::uint32_t tpsm = psms[pick(13)];
            // A third of the textures read pages the draws wrote (#81): the frame's (at 0) or the Z buffer's (page 256), at a page or not.
            const std::uint32_t where = pick(6);
            const std::uint64_t tbp = where == 0 ? pick(15) * 32 + (pick(3) == 0 ? pick(32) : 0) : where == 1 ? 8192 + pick(15) * 32 : 1024 + pick(4096);
            const std::uint64_t tex0 = tbp | (static_cast<std::uint64_t>(1 + pick(8)) << 14) | (static_cast<std::uint64_t>(tpsm) << 20) |
                                       (static_cast<std::uint64_t>(tw_log) << 26) | (static_cast<std::uint64_t>(th_log) << 30) | (static_cast<std::uint64_t>(pick(2)) << 34) |
                                       (static_cast<std::uint64_t>(pick(4)) << 35) | (static_cast<std::uint64_t>(cpsms[pick(4)]) << 51) |
                                       (static_cast<std::uint64_t>(pick(32)) << 56);
            gs::write(0x06, tex0);
            const std::uint32_t wms = pick(4), wmt = pick(4);
            const auto region = [&](std::uint32_t mode, std::uint32_t log2, std::uint64_t &mn, std::uint64_t &mx) {
                const std::uint32_t size = 1u << log2;
                if (mode == 2) {
                    mn = pick(size), mx = mn + pick(size - mn);
                } else {
                    mn = (size - 1) & ~static_cast<std::uint32_t>(pick(size)), mx = pick(size) & ~static_cast<std::uint32_t>(mn);
                }
            };
            std::uint64_t minu = 0, maxu = 0, minv = 0, maxv = 0;
            region(wms, tw_log, minu, maxu);
            region(wmt, th_log, minv, maxv);
            gs::write(0x08, wms | (static_cast<std::uint64_t>(wmt) << 2) | (minu << 4) | (maxu << 14) | (minv << 24) | (maxv << 34));
            gs::write(0x14, pick(2) ? 0x20ull : 0ull);
            gs::write(0x3B, pick(256) | (static_cast<std::uint64_t>(pick(2)) << 15) | (static_cast<std::uint64_t>(pick(256)) << 32));
            for (std::uint32_t &e : g_state.clut) e = static_cast<std::uint32_t>(next() >> 20);
            clut_from_state();  // written directly, not through a CLD
            if (pick(3) == 0) {
                // A CLUT load (#82) from the frame's pages, which draws may have written: CSM1 or CSM2, a 32- or 16-bit CLUT, through TEX2 (the CLUT fields of TEX0 only).
                gs::write(0x1C, pick(5) | (static_cast<std::uint64_t>(pick(16)) << 6) | (static_cast<std::uint64_t>(pick(90)) << 12));
                const std::uint64_t cbp = pick(15) * 32 + pick(32) * (pick(2) ? 1 : 0), cpsm = cpsms[pick(4)];
                gs::write(0x16, (static_cast<std::uint64_t>(tpsm) << 20) | (cbp << 37) | (cpsm << 51) | (static_cast<std::uint64_t>(pick(2)) << 55) |
                                    (static_cast<std::uint64_t>(pick(32)) << 56) | (1ull << 61));
            }
        }
        gs::write(0x00, prim | (iip ? 0x8u : 0u) | (tme ? 0x10u : 0u) | (fge ? 0x20u : 0u) | (abe ? 0x40u : 0u) | (fst ? 0x100u : 0u));
        const int need = prim == 0 ? 1 : (prim == 1 || prim == 6) ? 2 : 3;
        const int sends = (prim == 4 || prim == 5) ? 4 : need;
        const std::uint32_t zmax = zfmt == 0 ? 0xFFFFFFFFu : zfmt == 1 ? 0xFFFFFFu : 0xFFFFu;
        const std::uint64_t zbase = next() % (static_cast<std::uint64_t>(zmax) + 1);
        const std::uint32_t margin = pick(4) == 0 ? 24 : 0;
        const std::uint32_t span_x = prim == 6 || prim == 1 || pick(2) ? 40 + pick(kWidth) : 8 + pick(30),
                            span_y = prim == 6 || prim == 1 || pick(2) ? 20 + pick(kRows - 16) : 8 + pick(20);
        const std::uint32_t ox = pick(kWidth - 20), oy = pick(kRows - 8);
        for (int i = 0; i < sends; ++i) {
            // RGBAQ: a random colour, and Q a float in [0.25, 4) (the divisor of S and T).
            const float qf = 0.25f + static_cast<float>(pick(3750)) / 1000.0f;
            std::uint32_t qbits;
            std::memcpy(&qbits, &qf, 4);
            gs::write(0x01, (next() & 0xFFFFFFFFull) | (static_cast<std::uint64_t>(qbits) << 32));
            if (tme) {
                const float sf = -0.5f + static_cast<float>(pick(3000)) / 1000.0f, tf = -0.5f + static_cast<float>(pick(3000)) / 1000.0f;
                std::uint32_t sb, tb;
                std::memcpy(&sb, &sf, 4);
                std::memcpy(&tb, &tf, 4);
                gs::write(0x02, sb | (static_cast<std::uint64_t>(tb) << 32));
                gs::write(0x03, pick((1u << tw_log) * 16 + 64) | (static_cast<std::uint64_t>(pick((1u << th_log) * 16 + 64)) << 16));
            }
            gs::write(0x0A, static_cast<std::uint64_t>(pick(256)) << 56);
            const std::uint32_t x = std::min<std::uint32_t>(ox + pick(span_x) + margin, 0xFFFFu / 16 - 1), y = std::min<std::uint32_t>(oy + pick(span_y), 0xFFFFu / 16 - 1);
            // Z gradients of a real scene (tens per pixel), around a base that sometimes needs the clamp.
            const std::uint64_t zr = zbase + pick(512);
            const std::uint32_t z = static_cast<std::uint32_t>(std::min<std::uint64_t>(zr, zmax + zmax / 8));
            gs::write(0x05, static_cast<std::uint64_t>(x * 16 + pick(16)) | (static_cast<std::uint64_t>(y * 16 + pick(16)) << 16) | (static_cast<std::uint64_t>(z) << 32));
        }
    }
    return finish();
}

}
