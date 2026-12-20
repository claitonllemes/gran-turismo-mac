// Pipelines: specialised pipelines and ubershaders, the recorded keys, the prebuild and the binary archive.
// Part of hwdraw (draw.hpp); what the draw_*.mm files share is in draw_state.hpp (#261).

#include "draw_state.hpp"

namespace ps2::gs::hwdraw::detail {

// PS2_HW_DEBUG_VIEW (#308): a diagnostic view of what is geometry and what is texture, compiled into the MSL as PS2_DEBUG_VIEW. 0 when unset (the source compiles
// as it always did), 1 `untextured` (vertex colour only), 2 `texel` (how much each texture is magnified), 3 `wire` (triangle edges over the picture).
int debug_view() {
    static const int view = [] {
        const char *e = std::getenv("PS2_HW_DEBUG_VIEW");
        if (!e || !*e) return 0;
        static const char *const names[] = {"untextured", "texel", "wire"};
        for (int i = 0; i < 3; ++i)
            if (std::strcmp(e, names[i]) == 0) return i + 1;
        std::fprintf(stderr, "[hw] PS2_HW_DEBUG_VIEW: unknown view '%s' (untextured, texel or wire); drawing normally\n", e);
        return 0;
    }();
    return view;
}

// The ubershader's key for a depth attachment kind (none, Depth32Float, an integer Z texture).
PipeKey uber_key(int kind) {
    PipeKey k;
    k.uber = true, k.fetch = true, k.z32 = kind == 2, k.depth = kind == 1;
    return k;
}

// The pipeline descriptor of a key (no binary archive listed), or nil with `error` set.
// The ubershader (`k.uber`) gives every discrete-state constant a dummy value and sets kUber: the shader then reads the state from the uniforms.
MTLRenderPipelineDescriptor *pipeline_descriptor(const PipeKey &k, NSError **error) {
    Draws &D = *g;
    const std::uint64_t key = k.pack();
    MTLFunctionConstantValues *fc = [[MTLFunctionConstantValues alloc] init];
    const auto u = [&](std::uint32_t v, int at) { [fc setConstantValue:&v type:MTLDataTypeUInt atIndex:at]; };
    const auto b = [&](bool v, int at) { [fc setConstantValue:&v type:MTLDataTypeBool atIndex:at]; };
    if (k.uber) {
        for (int i = 0; i < 26; ++i) {
            // The constants of the bool kind are 2..7, 9..12, 16..18, 20..22; the others are uints.
            const bool is_bool = (i >= 2 && i <= 7) || (i >= 9 && i <= 12) || (i >= 16 && i <= 18) || (i >= 20 && i <= 22) || i == 14 || i == 25;
            if (is_bool) b(i == 14 ? k.z32 : false, i);
            else u(0, i);
        }
        b(true, 26);
        b(false, 27);
        u(0, 28);
        u(0, 29);
        b(false, 30);
        u(0, 31);
    } else {
        u(k.prim, 0), u(k.fpsm, 1), b(k.iip, 2), b(k.fge, 3), b(k.abe, 4), b(k.pabe, 5), b(k.colclamp, 6), b(k.ate, 7), u(k.atst, 8), b(k.fail_draw, 9);
        b(k.date, 10), b(k.datm, 11), b(k.fba, 12), u(k.abcd, 13), b(k.z32, 14), u(k.ztst, 15), b(k.zwrite, 16), b(k.rgb_only, 17);
        b(k.tme, 18), u(k.tfx, 19), b(k.tcc, 20), b(k.bilinear, 21), b(k.fst, 22), u(k.wms, 23), u(k.wmt, 24), b(k.fixed, 25), b(false, 26), b(k.mip, 27), u(k.tsrc, 28),
            u(k.scanmsk, 29), b(k.snap0, 30), u(k.automip, 31);
    }
    id<MTLFunction> vs = [D.lib newFunctionWithName:@"vs" constantValues:fc error:error];
    id<MTLFunction> fs = vs ? [D.lib newFunctionWithName:k.fixed ? @"fs_dual" : k.fetch ? @"fs_fetch" : @"fs_plain" constantValues:fc error:error] : nil;
    if (!vs || !fs) return nil;
    MTLRenderPipelineDescriptor *d = [[MTLRenderPipelineDescriptor alloc] init];
    d.vertexFunction = vs;
    d.fragmentFunction = fs;
    d.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
    d.colorAttachments[0].writeMask = k.color_write ? static_cast<MTLColorWriteMask>(((k.wmask & 1) ? MTLColorWriteMaskRed : 0) | ((k.wmask & 2) ? MTLColorWriteMaskGreen : 0) |
                                                                                     ((k.wmask & 4) ? MTLColorWriteMaskBlue : 0) | ((k.wmask & 8) ? MTLColorWriteMaskAlpha : 0))
                                                    : MTLColorWriteMaskNone;
    if (k.fixed) {
        // (A - B) * C + D as source * sf (+|-) destination * df; C is the shader's second output. The alpha channel is the source alpha as it is.
        const MTLBlendFactor factors[4] = {MTLBlendFactorZero, MTLBlendFactorOne, MTLBlendFactorSource1Color, MTLBlendFactorOneMinusSource1Color};
        const MTLBlendOperation ops[3] = {MTLBlendOperationAdd, MTLBlendOperationSubtract, MTLBlendOperationReverseSubtract};
        MTLRenderPipelineColorAttachmentDescriptor *ca = d.colorAttachments[0];
        ca.blendingEnabled = YES;
        ca.rgbBlendOperation = ops[k.bop];
        ca.sourceRGBBlendFactor = factors[k.bsf];
        ca.destinationRGBBlendFactor = factors[k.bdf];
        ca.alphaBlendOperation = MTLBlendOperationAdd;
        ca.sourceAlphaBlendFactor = MTLBlendFactorOne;
        ca.destinationAlphaBlendFactor = MTLBlendFactorZero;
    }
    if (k.depth) d.depthAttachmentPixelFormat = MTLPixelFormatDepth32Float;
    d.label = [NSString stringWithFormat:@"GS %@ %016llx", k.uber ? @"uber" : @"draw", static_cast<unsigned long long>(key)];
    return d;
}

// The pipeline for a key, made on whatever thread calls this. The binary archive is asked first (a hit costs no compile); a miss compiles and adds the result to the archive.
id<MTLRenderPipelineState> make_pipeline(const PipeKey &k, double *ms, bool *hit) {
    Draws &D = *g;
    id<MTLRenderPipelineState> pso = nil;
    @autoreleasepool {
        const auto t0 = std::chrono::steady_clock::now();
        const std::uint64_t key = k.pack();
        NSError *error = nil;
        if (MTLRenderPipelineDescriptor *d = pipeline_descriptor(k, &error)) {
            bool from_archive = false;
            if (D.archive) {
                d.binaryArchives = @[ D.archive ];
                std::lock_guard<std::mutex> lock(D.archive_mutex);
                pso = [D.device newRenderPipelineStateWithDescriptor:d options:MTLPipelineOptionFailOnBinaryArchiveMiss reflection:nil error:&error];
                from_archive = pso != nil;
            }
            if (!pso) {
                error = nil;
                pso = [D.device newRenderPipelineStateWithDescriptor:d error:&error];
                if (pso && D.archive) {
                    std::lock_guard<std::mutex> lock(D.archive_mutex);
                    NSError *add_error = nil;
                    if ([D.archive addRenderPipelineFunctionsWithDescriptor:d error:&add_error]) ++D.archive_added;
                    else std::fprintf(stderr, "[hw] archive add %016llx: %s\n", static_cast<unsigned long long>(key), add_error.localizedDescription.UTF8String);
                }
            }
            if (from_archive) ++D.archive_hits;
            if (hit) *hit = from_archive;
        }
        if (!pso) std::fprintf(stderr, "[hw] pipeline %016llx: %s\n", static_cast<unsigned long long>(key), error ? error.localizedDescription.UTF8String : "no function");
        if (ms) *ms = std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - t0).count();
    }
    return pso;
}

void store_spec(std::uint64_t key, id<MTLRenderPipelineState> pso, double ms, bool hit) {
    std::lock_guard<std::mutex> lock(g->spec_mutex);
    Draws::Spec &sp = g->specs[key];
    sp.pso = pso;
    sp.ms = ms;
    sp.archive_hit = hit;
    sp.state.store(pso ? 1 : 2, std::memory_order_release);  // last: a reader that sees 1 sees `pso`
}

// A drawn primitive's key, counted (drawing thread).
Draws::Seen &note_key(const PipeKey &k) {
    Draws::Seen &s = g->seen[k.pack()];
    ++s.draws;
    s.key = k;
    return s;
}

// The specialised pipeline of a key. It is not there the first time the key is seen: `block` false starts its build on a worker thread and returns null (the caller draws with the
// ubershader and asks again on the next draw); `block` true builds it on this thread and waits (the old behaviour, a stall in a frame). The lock is taken once per key: later
// calls read the entry's state without it (#284).
id<MTLRenderPipelineState> specialised(Draws::Seen &s, bool block) {
    if (s.pso) return s.pso;
    Draws &D = *g;
    const PipeKey &k = s.key;
    const std::uint64_t key = k.pack();
    if (!s.spec) {
        std::lock_guard<std::mutex> lock(D.spec_mutex);
        auto [it, fresh] = D.specs.try_emplace(key);
        s.spec = &it->second;
        if (!fresh) {
            if (it->second.state.load(std::memory_order_acquire) == 1) s.pso = it->second.pso;
            return s.pso;  // building or failed: the ubershader
        }
        ++D.totals.pipelines;
    } else {
        if (s.spec->state.load(std::memory_order_acquire) == 1) s.pso = s.spec->pso;
        return s.pso;
    }
    if (block) {
        double ms = 0.0;
        bool hit = false;
        id<MTLRenderPipelineState> pso = make_pipeline(k, &ms, &hit);
        store_spec(key, pso, ms, hit);
        s.pso = pso;
        ++D.totals.stalls;
        D.totals.stall_ms += ms;
        return pso;
    }
    const PipeKey kc = k;
    dispatch_group_async(D.building, D.build_queue, ^{
        if (g->closing.load()) return;
        double ms = 0.0;
        bool hit = false;
        id<MTLRenderPipelineState> pso = make_pipeline(kc, &ms, &hit);
        store_spec(key, pso, ms, hit);
    });
    return nil;
}

// Adds the specialised keys asked for since the last write to the recorded keys' file (#62); nothing when there are none.
void save_keys() {
    if (!g || !g->keys_url) return;
    std::vector<std::uint64_t> all;
    {
        std::lock_guard<std::mutex> lock(g->spec_mutex);
        std::size_t added = 0;
        for (const auto &kv : g->specs)
            if (kv.second.state != 2) added += g->keys_known.insert(kv.first).second;
        if (!added) return;
        all.assign(g->keys_known.begin(), g->keys_known.end());
    }
    std::sort(all.begin(), all.end());
    const std::string path = g->keys_url.path.UTF8String, partial = path + ".partial";
    std::FILE *f = std::fopen(partial.c_str(), "w");
    if (!f) {
        std::fprintf(stderr, "[hw] cannot write %s\n", partial.c_str());
        return;
    }
    for (const std::uint64_t k : all) std::fprintf(f, "%016llx\n", static_cast<unsigned long long>(k));
    const bool ok = std::fclose(f) == 0;
    if (!ok || std::rename(partial.c_str(), path.c_str()) != 0) std::fprintf(stderr, "[hw] cannot write %s\n", path.c_str());
}

// Reads the recorded keys and builds each one's specialised pipeline on the worker threads, a few at a time so the game keeps most of the cores (#62).
// Each key is in `specs` as building from now on: a draw that meets one first uses the ubershader, as it would for a key seen for the first time.
void prebuild() {
    Draws &D = *g;
    NSArray<NSURL *> *dirs = [[NSFileManager defaultManager] URLsForDirectory:NSCachesDirectory inDomains:NSUserDomainMask];
    if (!dirs.count) return;
    NSURL *dir = [dirs.firstObject URLByAppendingPathComponent:@"GT4" isDirectory:true];
    [[NSFileManager defaultManager] createDirectoryAtURL:dir withIntermediateDirectories:true attributes:nil error:nil];
    D.keys_url = [dir URLByAppendingPathComponent:[NSString stringWithFormat:@"hw-keys-v%d.txt", kKeyLayout]];
    std::vector<std::uint64_t> keys;
    if (std::FILE *f = std::fopen(D.keys_url.path.UTF8String, "r")) {
        unsigned long long k = 0;
        while (std::fscanf(f, "%llx", &k) == 1) keys.push_back(k);
        std::fclose(f);
    }
    std::vector<std::uint64_t> fresh;
    {
        std::lock_guard<std::mutex> lock(D.spec_mutex);
        for (const std::uint64_t k : keys) {
            if (PipeKey::unpack(k).uber || PipeKey::unpack(k).pack() != k) continue;  // not a key this layout makes
            D.keys_known.insert(k);
            if (D.specs.try_emplace(k).second) fresh.push_back(k);
        }
    }
    if (fresh.empty()) return;
    D.prebuild_count = fresh.size();
    D.prebuild_t0 = std::chrono::steady_clock::now();
    D.prebuilding = dispatch_group_create();
    // Expected, not measured: a third of the cores (4 on an M3 Pro) leaves the EE, the audio and the drawing thread theirs while a cold archive is filled.
    const long width = std::max<long>(2, static_cast<long>([NSProcessInfo processInfo].activeProcessorCount) / 3);
    dispatch_semaphore_t slots = dispatch_semaphore_create(width);
    dispatch_queue_t feeder = dispatch_queue_create("ps2.gs.prebuild", dispatch_queue_attr_make_with_qos_class(DISPATCH_QUEUE_SERIAL, QOS_CLASS_UTILITY, 0));
    std::fprintf(stderr, "[hw] building %zu recorded draw pipelines, %ld at a time\n", fresh.size(), width);
    dispatch_group_t group = D.prebuilding;
    dispatch_queue_t workers = D.build_queue;
    dispatch_group_async(group, feeder, ^{
        for (const std::uint64_t key : fresh) {
            dispatch_semaphore_wait(slots, DISPATCH_TIME_FOREVER);
            dispatch_group_async(group, workers, ^{
                if (g->closing.load()) {
                    dispatch_semaphore_signal(slots);
                    return;
                }
                double ms = 0.0;
                bool hit = false;
                id<MTLRenderPipelineState> pso = make_pipeline(PipeKey::unpack(key), &ms, &hit);
                store_spec(key, pso, ms, hit);
                const std::int64_t us = std::chrono::duration_cast<std::chrono::microseconds>(std::chrono::steady_clock::now() - g->prebuild_t0).count();
                for (std::int64_t at = g->prebuild_us.load(); at < us && !g->prebuild_us.compare_exchange_weak(at, us);) {}
                dispatch_semaphore_signal(slots);
            });
        }
    });
    // When the last one is ready (#127): until then the draws of a recorded key not built yet go to the ubershader.
    const std::size_t count = fresh.size();
    dispatch_group_notify(group, feeder, ^{
        std::fprintf(stderr, "[hw] %zu recorded draw pipelines ready %.2f s after the start of the build\n", count, static_cast<double>(g->prebuild_us.load()) / 1e6);
    });
}

}  // namespace ps2::gs::hwdraw::detail

namespace ps2::gs::hwdraw {

void wait_prebuild() {
    if (!g || !g->prebuilding) return;
    dispatch_group_wait(g->prebuilding, DISPATCH_TIME_FOREVER);
    std::size_t ready = 0, hits = 0;
    {
        std::lock_guard<std::mutex> lock(g->spec_mutex);
        for (const auto &kv : g->specs) ready += kv.second.state == 1, hits += kv.second.archive_hit;
    }
    const double s = static_cast<double>(g->prebuild_us.load()) / 1e6;
    std::fprintf(stderr, "[hw] %zu recorded draw pipelines built in %.1f s; %zu specialised pipelines ready, %zu of them from the archive\n", g->prebuild_count, s, ready, hits);
}

// Writes the archive. Nothing may be compiling a pipeline that lists the archive meanwhile: Metal then writes a file with a pipeline's fragment stage missing and fails
// ("expecting 'fragment' stage in pipeline no. N", #144), so every pipeline added in that run is lost.
void write_archive() {
    save_keys();
    if (!g || !g->archive || !g->archive_url) return;
    std::lock_guard<std::mutex> lock(g->archive_mutex);
    const int added = g->archive_added.load();
    if (added == g->archive_saved) return;
    NSError *error = nil;
    if ([g->archive serializeToURL:g->archive_url error:&error]) {
        g->archive_saved = added;
        return;
    }
    // #127: an archive loaded from its file, with pipelines added since, fails to write now and then with the same error even when nothing is compiling (short runs from
    // the 2.5x grid state: 14 of 16 failed, the failing pipeline's number moving between runs; an archive made from nothing in the run was written in 8 of 8). The loaded file
    // stays as it was, so the pipelines added are lost in every later run too. The archive is then made again from nothing with every pipeline this run has (the
    // ubershaders and the specialised pipelines ready), and that one is written instead; a recorded key not built in this run is built and added by the next. Each
    // descriptor lists the archive file opened again, then the archive that failed (this run's additions), so the binaries are copied, not compiled (#157). Without the
    // file opened again a pipeline that came from it was compiled unless Metal's compiler cache had it (the archive that failed to write no longer answers lookups), and
    // a game started from the app (its own compiler cache, where the ubershaders were never compiled) spent minutes at quit on the ubershaders (72 s for the first), with
    // the window unable to close. Measured 2026-11-20, app bundles with an empty compiler cache, grid state: 168 pipelines in 0.6 s in 3 of 3 runs (171 s before).
    std::fprintf(stderr, "[hw] archive save: %s\n", error.localizedDescription.UTF8String);
    const auto t0 = std::chrono::steady_clock::now();
    std::vector<PipeKey> keys{uber_key(0), uber_key(1), uber_key(2)};
    {
        std::lock_guard<std::mutex> lock(g->spec_mutex);
        for (const auto &kv : g->specs)
            if (kv.second.state == 1) keys.push_back(PipeKey::unpack(kv.first));
    }
    MTLBinaryArchiveDescriptor *ad = [[MTLBinaryArchiveDescriptor alloc] init];
    error = nil;
    id<MTLBinaryArchive> fresh = [g->device newBinaryArchiveWithDescriptor:ad error:&error];
    // The file as it was loaded (a failed write leaves it as it is), opened again: the archive that failed to write is listed after it, for this run's additions.
    NSArray<id<MTLBinaryArchive>> *from = @[ g->archive ];
    if ([[NSFileManager defaultManager] fileExistsAtPath:g->archive_url.path]) {
        MTLBinaryArchiveDescriptor *od = [[MTLBinaryArchiveDescriptor alloc] init];
        od.url = g->archive_url;
        if (id<MTLBinaryArchive> file = [g->device newBinaryArchiveWithDescriptor:od error:nil]) from = @[ file, g->archive ];
    }
    int put = 0;
    for (const PipeKey &k : keys) {
        @autoreleasepool {
            NSError *e = nil;
            MTLRenderPipelineDescriptor *d = fresh ? pipeline_descriptor(k, &e) : nil;
            if (d) d.binaryArchives = from;  // the binaries come from the archives, not from a compile (above)
            put += d && [fresh addRenderPipelineFunctionsWithDescriptor:d error:&e];
        }
    }
    if (fresh && [fresh serializeToURL:g->archive_url error:&error]) {
        g->archive = fresh;  // later additions (the write after the ubershaders is the only one before a run's end) go to an archive not loaded from a file
        g->archive_saved = added;
        std::fprintf(stderr, "[hw] archive written again from nothing: %d of %zu pipelines in %.1f s\n", put, keys.size(),
                     std::chrono::duration<double>(std::chrono::steady_clock::now() - t0).count());
    } else {
        std::fprintf(stderr, "[hw] archive written again from nothing: failed too (%s)\n", error ? error.localizedDescription.UTF8String : "no archive");
    }
}

void save_archive() {
    if (!g) return;
    // The run is over: no new build starts, and the ones in flight (a game run quits with recorded keys still building, #144) end before the archive is written.
    g->closing = true;
    if (g->prebuilding) dispatch_group_wait(g->prebuilding, DISPATCH_TIME_FOREVER);
    if (g->building) dispatch_group_wait(g->building, DISPATCH_TIME_FOREVER);
    write_archive();
}

void pipeline_report() {
    if (!g) return;
    const Totals &T = g->totals;
    std::fprintf(stderr,
                 "[hw] draws by pipeline: %llu specialised, %llu ubershader (the key's pipeline was not ready); %llu draws waited for a compile on the drawing thread (%.0f ms)\n",
                 static_cast<unsigned long long>(T.draws_spec), static_cast<unsigned long long>(T.draws_uber), static_cast<unsigned long long>(T.stalls), T.stall_ms);
    if (g->replace)
        std::fprintf(stderr, "[hw] replacements (#240): %llu texture regions hashed, %llu textures matched, %llu draws read a replacement\n",
                     static_cast<unsigned long long>(T.repl_hashed), static_cast<unsigned long long>(T.repl_matched), static_cast<unsigned long long>(T.repl_draws));
}

// Where the pipelines' binary archive lives (Caches/GT4/hw-draw-<hash of the MSL source>.archive), or nil without a caches folder.
NSURL *archive_file_url(bool create_dir) {
    std::uint64_t h = 0xCBF29CE484222325ull;
    for (const char *c = kSource.UTF8String; *c; ++c) h = (h ^ static_cast<unsigned char>(*c)) * 0x100000001B3ull;
    NSArray<NSURL *> *dirs = [[NSFileManager defaultManager] URLsForDirectory:NSCachesDirectory inDomains:NSUserDomainMask];
    if (!dirs.count) return nil;
    NSURL *dir = [dirs.firstObject URLByAppendingPathComponent:@"GT4" isDirectory:true];
    if (create_dir) [[NSFileManager defaultManager] createDirectoryAtURL:dir withIntermediateDirectories:true attributes:nil error:nil];
    return [dir URLByAppendingPathComponent:[NSString stringWithFormat:@"hw-draw-%016llx.archive", static_cast<unsigned long long>(h)]];
}

bool pipelines_cached() {
    if (std::getenv("PS2_HW_NO_ARCHIVE") || detail::debug_view()) return true;  // nothing is kept, so nothing to warn about
    @autoreleasepool {
        NSURL *url = archive_file_url(false);
        return !url || [[NSFileManager defaultManager] fileExistsAtPath:url.path];
    }
}

// One line per key seen: the packed key, the draws that used it, how long its specialised pipeline took to be ready and the decoded state.
void write_keys(const char *path) {
    std::FILE *f = std::fopen(path, "w");
    if (!f) {
        std::fprintf(stderr, "[hw] cannot write %s\n", path);
        return;
    }
    std::fputs("# key\tdraws\tbuild_ms\tarchive\tstate\n", f);
    std::vector<std::pair<std::uint64_t, const Draws::Seen *>> order;
    for (const auto &kv : g->seen) order.push_back({kv.first, &kv.second});
    std::sort(order.begin(), order.end(), [](const auto &a, const auto &b) { return a.second->draws != b.second->draws ? a.second->draws > b.second->draws : a.first < b.first; });
    for (const auto &[key, seen] : order) {
        const PipeKey &k = seen->key;
        const auto it = g->specs.find(key);
        const double ms = it != g->specs.end() ? it->second.ms : 0.0;
        const bool hit = it != g->specs.end() && it->second.archive_hit;
        const char *kind = k.fixed ? "dual-source blend" : k.fetch ? "fetch" : "plain";
        std::fprintf(
            f,
            "%016llx\t%llu\t%.1f\t%s\t%s prim %u fpsm %u iip %d fge %d abe %d pabe %d colclamp %d ate %d atst %u fail_draw %d date %d datm %d fba %d abcd %02X z32 %d ztst %u zwrite %d rgb_only %d "
            "depth %d color_write %d wmask %X tme %d tcc %d bilinear %d fst %d tfx %u wms %u wmt %u blend op %u sf %u df %u\n",
            static_cast<unsigned long long>(key), static_cast<unsigned long long>(seen->draws), ms, hit ? "hit" : "compiled", kind, k.prim, k.fpsm, k.iip, k.fge, k.abe, k.pabe,
            k.colclamp, k.ate, k.atst, k.fail_draw, k.date, k.datm, k.fba, k.abcd, k.z32, k.ztst, k.zwrite, k.rgb_only, k.depth, k.color_write, k.wmask, k.tme, k.tcc, k.bilinear,
            k.fst, k.tfx, k.wms, k.wmt, k.bop, k.bsf, k.bdf);
    }
    std::fclose(f);
}

}  // namespace ps2::gs::hwdraw
