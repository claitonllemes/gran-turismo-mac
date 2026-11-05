#include "metal.hpp"

#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#import <MetalFX/MetalFX.h>
#import <QuartzCore/CAMetalLayer.h>

#include <algorithm>
#include <atomic>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <mutex>

namespace ps2::gs::hwmetal {

namespace {

constexpr std::size_t kGsMemoryBytes = 4u << 20;
constexpr std::size_t kVertexRingBytes = 8u << 20;
constexpr int kFramesInFlight = 3;

// Both pipelines of the minimal pass. `copy` reads texel for texel (exact, for the offscreen target and the
// MetalFX input); `fit` samples with a linear filter, to fill the fitted rectangle of the window.
NSString *const kSource = @R"MSL(
#include <metal_stdlib>
using namespace metal;

struct VOut { float4 position [[position]]; float2 uv; };

vertex VOut picture_vs(uint vid [[vertex_id]]) {
    const float2 p = float2((vid << 1) & 2, vid & 2);
    VOut o;
    o.position = float4(p * 2.0 - 1.0, 0.0, 1.0);
    o.uv = float2(p.x, 1.0 - p.y);
    return o;
}

fragment float4 copy_fs(VOut in [[stage_in]], texture2d<float, access::read> t [[texture(0)]]) {
    return float4(t.read(uint2(in.position.xy)).rgb, 1.0);
}

fragment float4 fit_fs(VOut in [[stage_in]], texture2d<float> t [[texture(0)]]) {
    constexpr sampler s(filter::linear, address::clamp_to_edge);
    return float4(t.sample(s, in.uv).rgb, 1.0);
}
)MSL";

struct Slot {
    id<MTLTexture> picture = nil;
};

struct Backend {
    id<MTLDevice> device = nil;
    id<MTLCommandQueue> queue = nil;
    id<MTLBuffer> gs_memory = nil;
    id<MTLBuffer> vertex_ring = nil;
    CAMetalLayer *layer = nil;
    std::uint32_t surface_w = 0, surface_h = 0;

    // Built on a worker thread; `ready` is the group the work belongs to.
    dispatch_group_t ready = nullptr;
    id<MTLRenderPipelineState> copy_rgba = nil;  // -> RGBA8 targets
    id<MTLRenderPipelineState> fit_bgra = nil;   // -> the drawable
    std::atomic<bool> built{false};
    bool ok = false;

    Slot slots[kFramesInFlight];
    int next_slot = 0;
    dispatch_semaphore_t in_flight = nullptr;

    // MetalFX, rebuilt when a size changes.
    id<MTLFXSpatialScaler> scaler = nil;
    id<MTLTexture> fx_in = nil, fx_out = nil;
    std::uint32_t fx_in_w = 0, fx_in_h = 0, fx_out_w = 0, fx_out_h = 0;
    bool fx_refused = false;

    std::mutex mutex;
    std::atomic<double> gpu_ms{0.0};
    std::atomic<std::uint64_t> frames{0};
    double gpu_ms_total = 0.0;
};

Backend *g = nullptr;

bool wanted() {
    const char *r = std::getenv("PS2_GS_RENDERER");
    return r && std::strcmp(r, "hw") == 0;
}

NSURL *archive_url() {
    NSArray<NSURL *> *dirs = [[NSFileManager defaultManager] URLsForDirectory:NSCachesDirectory inDomains:NSUserDomainMask];
    if (!dirs.count) return nil;
    NSURL *dir = [dirs.firstObject URLByAppendingPathComponent:@"GT4" isDirectory:true];
    [[NSFileManager defaultManager] createDirectoryAtURL:dir withIntermediateDirectories:true attributes:nil error:nil];
    // The source's hash is in the name: a changed shader never meets an archive built from the old one.
    return [dir URLByAppendingPathComponent:[NSString stringWithFormat:@"hw-metal-%016lx.archive", static_cast<unsigned long>(kSource.hash)]];
}

id<MTLRenderPipelineState> make_pipeline(id<MTLLibrary> lib, NSString *fragment, MTLPixelFormat format, id<MTLBinaryArchive> archive, bool fresh) {
    MTLRenderPipelineDescriptor *d = [[MTLRenderPipelineDescriptor alloc] init];
    d.label = fragment;
    d.vertexFunction = [lib newFunctionWithName:@"picture_vs"];
    d.fragmentFunction = [lib newFunctionWithName:fragment];
    d.colorAttachments[0].pixelFormat = format;
    if (archive) d.binaryArchives = @[ archive ];
    NSError *error = nil;
    id<MTLRenderPipelineState> pso = [g->device newRenderPipelineStateWithDescriptor:d error:&error];
    if (!pso) {
        std::fprintf(stderr, "[hw] pipeline %s: %s\n", fragment.UTF8String, error.localizedDescription.UTF8String);
        return nil;
    }
    if (archive && fresh && ![archive addRenderPipelineFunctionsWithDescriptor:d error:&error])
        std::fprintf(stderr, "[hw] archive %s: %s\n", fragment.UTF8String, error.localizedDescription.UTF8String);
    return pso;
}

// On a worker thread: the library from source, then the pipelines, through the binary archive.
void build_pipelines() {
    @autoreleasepool {
        NSError *error = nil;
        MTLCompileOptions *options = [[MTLCompileOptions alloc] init];
        id<MTLLibrary> lib = [g->device newLibraryWithSource:kSource options:options error:&error];
        if (!lib) {
            std::fprintf(stderr, "[hw] MSL: %s\n", error.localizedDescription.UTF8String);
            return;
        }
        NSURL *url = archive_url();
        const bool existed = url && [[NSFileManager defaultManager] fileExistsAtPath:url.path];
        MTLBinaryArchiveDescriptor *ad = [[MTLBinaryArchiveDescriptor alloc] init];
        if (existed) ad.url = url;
        id<MTLBinaryArchive> archive = [g->device newBinaryArchiveWithDescriptor:ad error:&error];
        if (!archive && existed) {
            // A file that does not load: start another.
            ad.url = nil;
            archive = [g->device newBinaryArchiveWithDescriptor:ad error:&error];
        }
        const bool fresh = archive && !(existed && ad.url);
        g->copy_rgba = make_pipeline(lib, @"copy_fs", MTLPixelFormatRGBA8Unorm, archive, fresh);
        g->fit_bgra = make_pipeline(lib, @"fit_fs", MTLPixelFormatBGRA8Unorm, archive, fresh);
        if (fresh && archive && url && g->copy_rgba && g->fit_bgra) {
            if (![archive serializeToURL:url error:&error]) std::fprintf(stderr, "[hw] archive save: %s\n", error.localizedDescription.UTF8String);
        }
        g->built = g->copy_rgba && g->fit_bgra;
    }
}

bool pipelines_ready(bool wait) {
    if (!g || !g->ready) return false;
    if (dispatch_group_wait(g->ready, wait ? DISPATCH_TIME_FOREVER : DISPATCH_TIME_NOW) != 0) return false;
    return g->built;
}

id<MTLTexture> texture(MTLPixelFormat format, std::uint32_t w, std::uint32_t h, MTLTextureUsage usage, MTLStorageMode storage) {
    MTLTextureDescriptor *d = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:format width:w height:h mipmapped:false];
    d.usage = usage;
    d.storageMode = storage;
    return [g->device newTextureWithDescriptor:d];
}

// The slot's texture holding the picture, written by the CPU (shared storage).
id<MTLTexture> upload(Slot &slot, const std::uint32_t *rgba, std::uint32_t w, std::uint32_t h) {
    if (!slot.picture || slot.picture.width != w || slot.picture.height != h)
        slot.picture = texture(MTLPixelFormatRGBA8Unorm, w, h, MTLTextureUsageShaderRead, MTLStorageModeShared);
    [slot.picture replaceRegion:MTLRegionMake2D(0, 0, w, h) mipmapLevel:0 withBytes:rgba bytesPerRow:static_cast<NSUInteger>(w) * 4];
    return slot.picture;
}

MTLRenderPassDescriptor *pass_to(id<MTLTexture> target, MTLLoadAction load) {
    MTLRenderPassDescriptor *p = [MTLRenderPassDescriptor renderPassDescriptor];
    p.colorAttachments[0].texture = target;
    p.colorAttachments[0].loadAction = load;
    p.colorAttachments[0].clearColor = MTLClearColorMake(0, 0, 0, 1);
    p.colorAttachments[0].storeAction = MTLStoreActionStore;
    return p;
}

void draw_picture(id<MTLCommandBuffer> cb, id<MTLRenderPipelineState> pso, id<MTLTexture> from, id<MTLTexture> to, MTLLoadAction load, MTLViewport view,
                  NSString *label) {
    id<MTLRenderCommandEncoder> enc = [cb renderCommandEncoderWithDescriptor:pass_to(to, load)];
    enc.label = label;
    [enc setViewport:view];
    [enc setRenderPipelineState:pso];
    [enc setFragmentTexture:from atIndex:0];
    [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
    [enc endEncoding];
}

void finish(id<MTLCommandBuffer> cb) {
    Backend *b = g;
    [cb addCompletedHandler:^(id<MTLCommandBuffer> done) {
        if (done.status == MTLCommandBufferStatusError) std::fprintf(stderr, "[hw] command buffer: %s\n", done.error.localizedDescription.UTF8String);
        const double ms = (done.GPUEndTime - done.GPUStartTime) * 1000.0;
        if (ms > 0) {
            double old = b->gpu_ms.load();
            while (!b->gpu_ms.compare_exchange_weak(old, old + ms)) {}
        }
        b->frames.fetch_add(1);
        dispatch_semaphore_signal(b->in_flight);
    }];
}

// MetalFX on this device's own queue, so the command buffer that draws the picture also scales it.
bool prepare_fx(std::uint32_t in_w, std::uint32_t in_h, std::uint32_t out_w, std::uint32_t out_h) {
    if (g->fx_refused || ![MTLFXSpatialScalerDescriptor supportsDevice:g->device]) return false;
    if (g->scaler && g->fx_in_w == in_w && g->fx_in_h == in_h && g->fx_out_w == out_w && g->fx_out_h == out_h) return true;
    g->scaler = nil;
    g->fx_in = g->fx_out = nil;
    MTLFXSpatialScalerDescriptor *d = [[MTLFXSpatialScalerDescriptor alloc] init];
    d.inputWidth = in_w;
    d.inputHeight = in_h;
    d.outputWidth = out_w;
    d.outputHeight = out_h;
    d.colorTextureFormat = MTLPixelFormatRGBA8Unorm;
    d.outputTextureFormat = MTLPixelFormatBGRA8Unorm;
    // The GS writes display-referred values straight to a non-sRGB drawable.
    d.colorProcessingMode = MTLFXSpatialScalerColorProcessingModePerceptual;
    id<MTLFXSpatialScaler> scaler = [d newSpatialScalerWithDevice:g->device];
    if (!scaler) {
        std::fprintf(stderr, "[hw] MetalFX refused %ux%u -> %ux%u\n", in_w, in_h, out_w, out_h);
        // Sizes that fail once fail every frame: stop asking until the window changes.
        return false;
    }
    g->fx_in = texture(MTLPixelFormatRGBA8Unorm, in_w, in_h, MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead | scaler.colorTextureUsage, MTLStorageModePrivate);
    g->fx_out = texture(MTLPixelFormatBGRA8Unorm, out_w, out_h, MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead | scaler.outputTextureUsage, MTLStorageModePrivate);
    g->scaler = scaler;
    g->fx_in_w = in_w;
    g->fx_in_h = in_h;
    g->fx_out_w = out_w;
    g->fx_out_h = out_h;
    std::fprintf(stderr, "[hw] MetalFX %ux%u -> %ux%u\n", in_w, in_h, out_w, out_h);
    return true;
}

}

bool init() {
    if (!wanted()) return false;
    if (g) return true;
    @autoreleasepool {
        id<MTLDevice> device = MTLCreateSystemDefaultDevice();
        if (!device) {
            std::fprintf(stderr, "[hw] no Metal device\n");
            return false;
        }
        auto *b = new Backend;
        b->device = device;
        b->queue = [device newCommandQueue];
        b->queue.label = @"GS hardware renderer";
        // Shared storage: the arena writes in place, the GPU reads the same pages.
        b->gs_memory = [device newBufferWithLength:kGsMemoryBytes options:MTLResourceStorageModeShared];
        b->vertex_ring = [device newBufferWithLength:kVertexRingBytes options:MTLResourceStorageModeShared];
        b->gs_memory.label = @"GS local memory";
        b->vertex_ring.label = @"Vertex ring";
        b->in_flight = dispatch_semaphore_create(kFramesInFlight);
        b->ready = dispatch_group_create();
        g = b;
        dispatch_group_async(b->ready, dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{ build_pipelines(); });
        std::fprintf(stderr, "[hw] Metal renderer on %s\n", device.name.UTF8String);
    }
    return true;
}

bool active() { return g != nullptr; }

bool attach_surface(void *layer, std::uint32_t width, std::uint32_t height) {
    if (!g || !layer) return false;
    std::lock_guard<std::mutex> lock(g->mutex);
    CAMetalLayer *l = (__bridge CAMetalLayer *)layer;
    l.device = g->device;
    l.pixelFormat = MTLPixelFormatBGRA8Unorm;
    l.framebufferOnly = YES;
    l.drawableSize = CGSizeMake(width, height);
    g->layer = l;
    g->surface_w = width;
    g->surface_h = height;
    return true;
}

void resize_surface(std::uint32_t width, std::uint32_t height) {
    if (!g) return;
    std::lock_guard<std::mutex> lock(g->mutex);
    g->surface_w = width;
    g->surface_h = height;
    if (g->layer) g->layer.drawableSize = CGSizeMake(width, height);
    g->fx_refused = false;
}

bool has_surface() { return g && g->layer && g->surface_w && g->surface_h; }

id<MTLDevice> device() { return g ? g->device : nil; }
id<MTLCommandQueue> queue() { return g ? g->queue : nil; }
id<MTLBuffer> vertex_ring_buffer() { return g ? g->vertex_ring : nil; }

std::uint8_t *gs_memory() { return g ? static_cast<std::uint8_t *>(g->gs_memory.contents) : nullptr; }
std::size_t gs_memory_bytes() { return kGsMemoryBytes; }
std::uint8_t *vertex_ring() { return g ? static_cast<std::uint8_t *>(g->vertex_ring.contents) : nullptr; }
std::size_t vertex_ring_bytes() { return kVertexRingBytes; }

bool present(const std::uint32_t *rgba, std::uint32_t width, std::uint32_t height, bool widescreen, bool metalfx) {
    if (!has_surface() || !width || !height) return false;
    @autoreleasepool {
        std::lock_guard<std::mutex> lock(g->mutex);
        if (dispatch_semaphore_wait(g->in_flight, dispatch_time(DISPATCH_TIME_NOW, 100 * NSEC_PER_MSEC)) != 0) return false;
        id<CAMetalDrawable> drawable = [g->layer nextDrawable];
        if (!drawable) {
            dispatch_semaphore_signal(g->in_flight);
            return false;
        }
        id<MTLCommandBuffer> cb = [g->queue commandBuffer];
        cb.label = @"Frame";
        if (!pipelines_ready(false)) {
            // Still compiling: a black frame keeps the window alive.
            id<MTLRenderCommandEncoder> enc = [cb renderCommandEncoderWithDescriptor:pass_to(drawable.texture, MTLLoadActionClear)];
            enc.label = @"Clear";
            [enc endEncoding];
        } else {
            const float aspect = widescreen ? 16.0f / 9.0f : 4.0f / 3.0f;
            const std::uint32_t vw = std::max(1u, static_cast<std::uint32_t>(std::min(static_cast<float>(g->surface_w), static_cast<float>(g->surface_h) * aspect)));
            const std::uint32_t vh = std::max(1u, static_cast<std::uint32_t>(static_cast<float>(vw) / aspect));
            const MTLViewport view{static_cast<double>((g->surface_w - vw) / 2), static_cast<double>((g->surface_h - vh) / 2), static_cast<double>(vw),
                                   static_cast<double>(vh), 0.0, 1.0};
            Slot &slot = g->slots[g->next_slot];
            g->next_slot = (g->next_slot + 1) % kFramesInFlight;
            id<MTLTexture> picture = upload(slot, rgba, width, height);
            id<MTLTexture> shown = picture;
            if (metalfx && prepare_fx(width, height, vw, vh)) {
                // The picture at the GS size, scaled by MetalFX, all on this command buffer.
                draw_picture(cb, g->copy_rgba, picture, g->fx_in, MTLLoadActionDontCare, MTLViewport{0, 0, double(width), double(height), 0, 1}, @"Picture");
                g->scaler.colorTexture = g->fx_in;
                g->scaler.outputTexture = g->fx_out;
                g->scaler.inputContentWidth = width;
                g->scaler.inputContentHeight = height;
                [g->scaler encodeToCommandBuffer:cb];
                shown = g->fx_out;
            }
            draw_picture(cb, g->fit_bgra, shown, drawable.texture, MTLLoadActionClear, view, @"Window");
        }
        finish(cb);
        [cb presentDrawable:drawable];
        [cb commit];
    }
    return true;
}

bool display(std::vector<std::uint32_t> &rgba, std::uint32_t width, std::uint32_t height) {
    if (!g || !width || !height || rgba.size() < static_cast<std::size_t>(width) * height) return false;
    if (!pipelines_ready(true)) return false;
    bool done = false;
    @autoreleasepool {
        std::lock_guard<std::mutex> lock(g->mutex);
        dispatch_semaphore_wait(g->in_flight, DISPATCH_TIME_FOREVER);
        Slot &slot = g->slots[g->next_slot];
        g->next_slot = (g->next_slot + 1) % kFramesInFlight;
        id<MTLTexture> picture = upload(slot, rgba.data(), width, height);
        id<MTLTexture> target = texture(MTLPixelFormatRGBA8Unorm, width, height, MTLTextureUsageRenderTarget, MTLStorageModePrivate);
        const NSUInteger bytes = static_cast<NSUInteger>(width) * height * 4;
        id<MTLBuffer> out = [g->device newBufferWithLength:bytes options:MTLResourceStorageModeShared];
        id<MTLCommandBuffer> cb = [g->queue commandBuffer];
        cb.label = @"Display copy";
        draw_picture(cb, g->copy_rgba, picture, target, MTLLoadActionClear, MTLViewport{0, 0, double(width), double(height), 0, 1}, @"Picture");
        id<MTLBlitCommandEncoder> blit = [cb blitCommandEncoder];
        [blit copyFromTexture:target
                  sourceSlice:0
                  sourceLevel:0
                 sourceOrigin:MTLOriginMake(0, 0, 0)
                   sourceSize:MTLSizeMake(width, height, 1)
                     toBuffer:out
            destinationOffset:0
       destinationBytesPerRow:static_cast<NSUInteger>(width) * 4
     destinationBytesPerImage:bytes];
        [blit endEncoding];
        finish(cb);
        // A completion handler wakes this thread; the bytes are in a shared buffer.
        dispatch_semaphore_t read = dispatch_semaphore_create(0);
        [cb addCompletedHandler:^(id<MTLCommandBuffer>) { dispatch_semaphore_signal(read); }];
        [cb commit];
        dispatch_semaphore_wait(read, DISPATCH_TIME_FOREVER);
        if (cb.status == MTLCommandBufferStatusCompleted) {
            std::memcpy(rgba.data(), out.contents, bytes);
            done = true;
        }
    }
    return done;
}

double busy_ms() {
    if (!g) return 0.0;
    const double ms = g->gpu_ms.exchange(0.0);
    g->gpu_ms_total += ms;
    return ms;
}

void stats() {
    if (!g) return;
    const double total = g->gpu_ms_total + g->gpu_ms.load();
    const std::uint64_t frames = g->frames.load();
    if (frames) std::fprintf(stderr, "[hw] %llu command buffers, %.3f ms GPU each\n", static_cast<unsigned long long>(frames), total / static_cast<double>(frames));
}

}
