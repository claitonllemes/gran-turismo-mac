#include "metal.hpp"

#include "draw.hpp"
#include "pages.hpp"

#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#import <MetalFX/MetalFX.h>
#import <QuartzCore/CAMetalLayer.h>

#include <algorithm>
#include <cmath>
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

// The presentation pipelines (#87). `readout` is the PCRTC: every picture pixel reads one texel of a target (at the scale) or of the GS memory
// staging texture (1x), floor(origin + position * k); `scene` is the interlace weave (the previous read-out blended in, as the CPU path's
// copy_frame does: the per-channel average rounded down) and the MetalFX input; `fit` samples with a linear filter to fill the fitted rectangle
// of the window, with the menu overlay over it.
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

struct Readout { float2 origin; float2 k; };

fragment float4 readout_fs(VOut in [[stage_in]], texture2d<float, access::read> t [[texture(0)]], constant Readout &r [[buffer(0)]]) {
    const float2 p = clamp(floor(r.origin + in.position.xy * r.k), float2(0.0), float2(t.get_width() - 1, t.get_height() - 1));
    return float4(t.read(uint2(p)).rgb, 1.0);
}

fragment float4 scene_fs(VOut in [[stage_in]], texture2d<float, access::read> cur [[texture(0)]], texture2d<float, access::read> prev [[texture(1)]],
                         constant uint &blend [[buffer(0)]]) {
    const uint2 p = uint2(in.position.xy);
    float3 c = cur.read(p).rgb;
    if (blend != 0) {
        const uint3 a = uint3(rint(c * 255.0)), b = uint3(rint(prev.read(p).rgb * 255.0));
        c = float3((a + b) >> 1) / 255.0;
    }
    return float4(c, 1.0);
}

fragment float4 fit_fs(VOut in [[stage_in]], texture2d<float> t [[texture(0)]], texture2d<float, access::read> overlay [[texture(1)]], constant uint2 &osize [[buffer(0)]]) {
    constexpr sampler s(filter::linear, address::clamp_to_edge);
    float3 c = t.sample(s, in.uv).rgb;
    if (osize.x != 0) {
        const float4 o = overlay.read(min(uint2(in.uv * float2(osize)), osize - 1));
        c = mix(c, o.rgb, o.a);
    }
    return float4(clamp(c, 0.0, 1.0), 1.0);
}
)MSL";

// One frame in flight: its read-out, the GS memory staging texture behind it, the woven picture (window without MetalFX) and its copy of the
// overlay. The CPU writes `stage` and `overlay` only after the frame that used them last has completed (the in-flight semaphore).
struct Slot {
    id<MTLTexture> picture = nil, stage = nil, scene = nil, overlay = nil;
    std::uint64_t overlay_gen = 0;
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
    id<MTLRenderPipelineState> readout_rgba = nil;  // -> the read-out
    id<MTLRenderPipelineState> scene_rgba = nil;    // -> the woven picture, MetalFX's input
    id<MTLRenderPipelineState> fit_bgra = nil;      // -> the drawable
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

    // The read-out last presented, for the weave and for dumps taken while the window runs.
    id<MTLTexture> previous = nil;
    bool previous_halved = false;
    std::vector<std::uint32_t> stage_px;
    hwmetal::ReadoutStats readouts;

    // The menu overlay as the runner last set it; `overlay_gen` counts the changes, each slot copies it when it differs.
    std::mutex overlay_mutex;
    std::vector<std::uint32_t> overlay_px;
    std::uint32_t overlay_w = 0, overlay_h = 0;
    std::uint64_t overlay_gen = 1;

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
        g->readout_rgba = make_pipeline(lib, @"readout_fs", MTLPixelFormatRGBA8Unorm, archive, fresh);
        g->scene_rgba = make_pipeline(lib, @"scene_fs", MTLPixelFormatRGBA8Unorm, archive, fresh);
        g->fit_bgra = make_pipeline(lib, @"fit_fs", MTLPixelFormatBGRA8Unorm, archive, fresh);
        const bool all = g->readout_rgba && g->scene_rgba && g->fit_bgra;
        if (fresh && archive && url && all) {
            if (![archive serializeToURL:url error:&error]) std::fprintf(stderr, "[hw] archive save: %s\n", error.localizedDescription.UTF8String);
        }
        g->built = all;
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

MTLRenderPassDescriptor *pass_to(id<MTLTexture> target, MTLLoadAction load) {
    MTLRenderPassDescriptor *p = [MTLRenderPassDescriptor renderPassDescriptor];
    p.colorAttachments[0].texture = target;
    p.colorAttachments[0].loadAction = load;
    p.colorAttachments[0].clearColor = MTLClearColorMake(0, 0, 0, 1);
    p.colorAttachments[0].storeAction = MTLStoreActionStore;
    return p;
}

// A pass of one full-screen triangle over `to` (the viewport), reading `a` (and `b`), with the fragment bytes.
void draw_picture(id<MTLCommandBuffer> cb, id<MTLRenderPipelineState> pso, id<MTLTexture> a, id<MTLTexture> b, id<MTLTexture> to, MTLLoadAction load, MTLViewport view,
                  const void *bytes, NSUInteger length, NSString *label) {
    id<MTLRenderCommandEncoder> enc = [cb renderCommandEncoderWithDescriptor:pass_to(to, load)];
    enc.label = label;
    [enc setViewport:view];
    [enc setRenderPipelineState:pso];
    [enc setFragmentTexture:a atIndex:0];
    [enc setFragmentTexture:b ? b : a atIndex:1];
    [enc setFragmentBytes:bytes length:length atIndex:0];
    [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
    [enc endEncoding];
}

// The first picture pixel (on one axis) whose centre falls at or after GS coordinate v, with `s` picture pixels per GS pixel: the same rule as
// the targets, where target pixel X belongs to GS pixel floor((X + 0.5) / scale).
std::uint32_t edge(double v, double s) { return static_cast<std::uint32_t>(std::max(0.0, std::ceil(v * s - 0.5))); }

// The PCRTC read-out into the slot's picture at the internal scale (#87). Each page of the read rectangle comes from the colour target that
// owns it (#80), sampled at the scale, or from GS memory (decoded at 1x into the staging texture) when GS memory has its newest contents. A
// page owned by a target whose layout does not match the read-out (another page size, a base inside a page, past the texture) is shown from
// GS memory and counted: a game run keeps GS memory current there while the CPU rasteriser still draws (#59).
id<MTLTexture> read_out(id<MTLCommandBuffer> cb, Slot &slot, const DisplaySource &d, std::uint32_t &W, std::uint32_t &H) {
    using namespace hwpages;
    double sx = 1.0, sy = 1.0;
    hwdraw::scale(sx, sy);
    const std::uint32_t fy = d.halved ? 2u : 1u;
    const std::uint32_t w = d.width, hs = (d.height + fy - 1) / fy;  // the buffer rows the read-out shows
    W = std::max(1u, edge(w, sx));
    H = std::max(1u, edge(d.height, sy));
    if (!slot.picture || slot.picture.width != W || slot.picture.height != H)
        slot.picture = texture(MTLPixelFormatRGBA8Unorm, W, H, MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead, MTLStorageModePrivate);

    struct Piece {
        std::uint32_t x0, y0, x1, y1;  // GS pixels of the buffer, inclusive
        id<MTLTexture> tex;            // a target, or nil for GS memory
        double ox, oy;                 // where the buffer's pixel (0, 0) is in the target, in its GS pixels
    };
    std::vector<Piece> pieces;
    std::uint32_t pw, ph;
    page_dims(d.psm, pw, ph);
    const std::uint32_t pr = per_row(d.bw, pw);
    const std::uint32_t gx1 = d.dbx + w - 1, gy1 = d.dby + hs - 1;
    bool memory_pages = false;
    ReadoutStats &st = g->readouts;
    ++st.readouts;
    for (std::uint32_t r = d.dby / ph; r <= gy1 / ph; ++r)
        for (std::uint32_t col = d.dbx / pw; col <= gx1 / pw; ++col) {
            Piece pc{std::max(col * pw, d.dbx), std::max(r * ph, d.dby), std::min(col * pw + pw - 1, gx1), std::min(r * ph + ph - 1, gy1), nil, 0.0, 0.0};
            const std::uint32_t page = static_cast<std::uint32_t>((static_cast<std::uint64_t>(d.bp) / 32 + col + static_cast<std::uint64_t>(r) * pr) % kPages);
            hwdraw::PageTarget t;
            if (d.bp % 32 == 0 && hwdraw::page_target(page, t)) {
                std::uint32_t tpw, tph;
                page_dims(t.psm, tpw, tph);
                bool usable = t.bp % 32 == 0 && tpw == pw && tph == ph;
                if (usable) {
                    // The page's place in the target: its logical page there, from the target's own base.
                    const std::uint32_t logical = (page + kPages - (t.bp / 32) % kPages) % kPages, tpr = per_row(t.bw, pw);
                    const std::uint32_t tx = (logical % tpr) * pw, ty = (logical / tpr) * ph;
                    usable = tx + pw <= t.w1 && ty + ph <= t.h1;
                    if (usable) {
                        pc.tex = t.tex;
                        pc.ox = static_cast<double>(tx) - static_cast<double>(col * pw);
                        pc.oy = static_cast<double>(ty) - static_cast<double>(r * ph);
                    }
                }
                if (usable) ++st.from_targets;
                else ++st.unusable;
            } else {
                ++st.from_memory;
            }
            memory_pages = memory_pages || !pc.tex;
            pieces.push_back(pc);
        }

    if (memory_pages) {
        // GS memory at 1x, as the CPU path reads it out, for the pieces no target has.
        if (!slot.stage || slot.stage.width != w || slot.stage.height != hs)
            slot.stage = texture(MTLPixelFormatRGBA8Unorm, w, hs, MTLTextureUsageShaderRead, MTLStorageModeShared);
        g->stage_px.resize(static_cast<std::size_t>(w) * hs);
        for (const Piece &pc : pieces) {
            if (pc.tex) continue;
            for (std::uint32_t y = pc.y0; y <= pc.y1; ++y)
                for (std::uint32_t x = pc.x0; x <= pc.x1; ++x) {
                    std::uint32_t c = read_pixel(d.psm, d.bp, d.bw, x, y);
                    if (d.psm == PSMCT16 || d.psm == PSMCT16S) c = ((c & 0x1Fu) << 3) | ((c & 0x3E0u) << 6) | ((c & 0x7C00u) << 9);
                    g->stage_px[static_cast<std::size_t>(y - d.dby) * w + (x - d.dbx)] = c | 0xFF000000u;
                }
        }
        [slot.stage replaceRegion:MTLRegionMake2D(0, 0, w, hs) mipmapLevel:0 withBytes:g->stage_px.data() bytesPerRow:static_cast<NSUInteger>(w) * 4];
    }

    id<MTLRenderCommandEncoder> enc = [cb renderCommandEncoderWithDescriptor:pass_to(slot.picture, MTLLoadActionClear)];
    enc.label = @"Read-out";
    [enc setViewport:MTLViewport{0.0, 0.0, double(W), double(H), 0.0, 1.0}];
    [enc setRenderPipelineState:g->readout_rgba];
    const double ys = sy * fy;  // picture rows per buffer row
    for (const Piece &pc : pieces) {
        const double rx0 = pc.x0 - d.dbx, ry0 = pc.y0 - d.dby;
        const std::uint32_t X0 = std::min(edge(rx0, sx), W), X1 = std::min(edge(pc.x1 - d.dbx + 1.0, sx), W);
        const std::uint32_t Y0 = std::min(edge(ry0, ys), H), Y1 = std::min(edge(pc.y1 - d.dby + 1.0, ys), H);
        if (X1 <= X0 || Y1 <= Y0) continue;
        struct {
            float origin[2], k[2];
        } args;
        if (pc.tex) {
            // Picture pixel X shows buffer x = dbx + (X + 0.5) / sx, which is target texel floor((x + ox) * sx).
            args = {{static_cast<float>((d.dbx + pc.ox) * sx), static_cast<float>((d.dby + pc.oy) * sy)}, {1.0f, 1.0f / static_cast<float>(fy)}};
            [enc setFragmentTexture:pc.tex atIndex:0];
        } else {
            args = {{0.0f, 0.0f}, {static_cast<float>(1.0 / sx), static_cast<float>(1.0 / ys)}};
            [enc setFragmentTexture:slot.stage atIndex:0];
        }
        [enc setFragmentBytes:&args length:sizeof args atIndex:0];
        [enc setScissorRect:MTLScissorRect{X0, Y0, X1 - X0, Y1 - Y0}];
        [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
    }
    [enc endEncoding];
    return slot.picture;
}

// The slot's copy of the menu overlay, refreshed when the runner changed it; nil and a zero size when there is none.
id<MTLTexture> overlay_for(Slot &slot, std::uint32_t size[2]) {
    std::lock_guard<std::mutex> lock(g->overlay_mutex);
    size[0] = g->overlay_w, size[1] = g->overlay_h;
    if (!g->overlay_w) return nil;
    if (slot.overlay_gen != g->overlay_gen) {
        if (!slot.overlay || slot.overlay.width != g->overlay_w || slot.overlay.height != g->overlay_h)
            slot.overlay = texture(MTLPixelFormatRGBA8Unorm, g->overlay_w, g->overlay_h, MTLTextureUsageShaderRead, MTLStorageModeShared);
        [slot.overlay replaceRegion:MTLRegionMake2D(0, 0, g->overlay_w, g->overlay_h) mipmapLevel:0 withBytes:g->overlay_px.data()
                        bytesPerRow:static_cast<NSUInteger>(g->overlay_w) * 4];
        slot.overlay_gen = g->overlay_gen;
    }
    return slot.overlay;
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

bool present(const DisplaySource &src, bool widescreen, bool metalfx) {
    if (!has_surface() || !src.width || !src.height) return false;
    hwdraw::flush();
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
            const MTLViewport view{static_cast<double>((g->surface_w - std::min(vw, g->surface_w)) / 2), static_cast<double>((g->surface_h - std::min(vh, g->surface_h)) / 2),
                                   static_cast<double>(vw), static_cast<double>(vh), 0.0, 1.0};
            Slot &slot = g->slots[g->next_slot];
            g->next_slot = (g->next_slot + 1) % kFramesInFlight;
            std::uint32_t W = 0, H = 0;
            id<MTLTexture> picture = read_out(cb, slot, src, W, H);
            // The interlace weave: in field mode the previous read-out (the other field) is blended in, as the CPU path's copy_frame does.
            static const bool weave_off = std::getenv("PS2_NO_DEINTERLACE") != nullptr;
            const bool blend = src.halved && g->previous_halved && g->previous && g->previous.width == W && g->previous.height == H && !weave_off;
            const std::uint32_t blend_arg = blend ? 1u : 0u;
            const MTLViewport full{0, 0, double(W), double(H), 0, 1};
            id<MTLTexture> shown = picture;
            // MetalFX only upscales: a picture at the internal scale that already fills the window (or more) goes to the linear fit (#61's rule).
            if (metalfx && vw >= W && vh >= H && (vw > W || vh > H) && prepare_fx(W, H, vw, vh)) {
                // The woven picture at the internal size, scaled by MetalFX, all on this command buffer.
                draw_picture(cb, g->scene_rgba, picture, blend ? g->previous : nil, g->fx_in, MTLLoadActionDontCare, full, &blend_arg, sizeof blend_arg, @"Weave");
                g->scaler.colorTexture = g->fx_in;
                g->scaler.outputTexture = g->fx_out;
                g->scaler.inputContentWidth = W;
                g->scaler.inputContentHeight = H;
                [g->scaler encodeToCommandBuffer:cb];
                shown = g->fx_out;
            } else if (blend) {
                if (!slot.scene || slot.scene.width != W || slot.scene.height != H)
                    slot.scene = texture(MTLPixelFormatRGBA8Unorm, W, H, MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead, MTLStorageModePrivate);
                draw_picture(cb, g->scene_rgba, picture, g->previous, slot.scene, MTLLoadActionDontCare, full, &blend_arg, sizeof blend_arg, @"Weave");
                shown = slot.scene;
            }
            std::uint32_t osize[2] = {0, 0};
            id<MTLTexture> overlay = overlay_for(slot, osize);
            draw_picture(cb, g->fit_bgra, shown, overlay, drawable.texture, MTLLoadActionClear, view, osize, sizeof osize, @"Window");
            g->previous = picture;
            g->previous_halved = src.halved;
        }
        finish(cb);
        [cb presentDrawable:drawable];
        [cb commit];
    }
    return true;
}

bool display(const DisplaySource &src, std::vector<std::uint32_t> &rgba, std::uint32_t &width, std::uint32_t &height, bool compose) {
    if (!g || !src.width || !src.height) return false;
    if (!pipelines_ready(true)) return false;
    bool done = false;
    @autoreleasepool {
        std::lock_guard<std::mutex> lock(g->mutex);
        dispatch_semaphore_wait(g->in_flight, DISPATCH_TIME_FOREVER);
        id<MTLCommandBuffer> cb = [g->queue commandBuffer];
        cb.label = @"Display copy";
        id<MTLTexture> picture = nil;
        std::uint32_t W = 0, H = 0;
        if (compose) {
            Slot &slot = g->slots[g->next_slot];
            g->next_slot = (g->next_slot + 1) % kFramesInFlight;
            picture = read_out(cb, slot, src, W, H);
        } else if (g->previous) {
            picture = g->previous;
            W = static_cast<std::uint32_t>(picture.width), H = static_cast<std::uint32_t>(picture.height);
        }
        if (!picture) {
            dispatch_semaphore_signal(g->in_flight);
            return false;
        }
        const NSUInteger bytes = static_cast<NSUInteger>(W) * H * 4;
        id<MTLBuffer> out = [g->device newBufferWithLength:bytes options:MTLResourceStorageModeShared];
        id<MTLBlitCommandEncoder> blit = [cb blitCommandEncoder];
        [blit copyFromTexture:picture
                  sourceSlice:0
                  sourceLevel:0
                 sourceOrigin:MTLOriginMake(0, 0, 0)
                   sourceSize:MTLSizeMake(W, H, 1)
                     toBuffer:out
            destinationOffset:0
       destinationBytesPerRow:static_cast<NSUInteger>(W) * 4
     destinationBytesPerImage:bytes];
        [blit endEncoding];
        finish(cb);
        // A completion handler wakes this thread; the bytes are in a shared buffer.
        dispatch_semaphore_t read = dispatch_semaphore_create(0);
        [cb addCompletedHandler:^(id<MTLCommandBuffer>) { dispatch_semaphore_signal(read); }];
        [cb commit];
        dispatch_semaphore_wait(read, DISPATCH_TIME_FOREVER);
        if (cb.status == MTLCommandBufferStatusCompleted) {
            rgba.resize(static_cast<std::size_t>(W) * H);
            std::memcpy(rgba.data(), out.contents, bytes);
            width = W, height = H;
            done = true;
        }
    }
    return done;
}

void set_overlay(const std::uint32_t *rgba, std::uint32_t width, std::uint32_t height) {
    if (!g) return;
    std::lock_guard<std::mutex> lock(g->overlay_mutex);
    if (!rgba || !width || !height) {
        g->overlay_w = g->overlay_h = 0;
    } else {
        g->overlay_px.assign(rgba, rgba + static_cast<std::size_t>(width) * height);
        g->overlay_w = width;
        g->overlay_h = height;
    }
    ++g->overlay_gen;
}

ReadoutStats readout_stats() { return g ? g->readouts : ReadoutStats{}; }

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
    const ReadoutStats &r = g->readouts;
    if (r.readouts)
        std::fprintf(stderr, "[hw] %llu read-outs: pages from targets %llu, from GS memory %llu, owned by a target the read-out cannot use %llu\n", static_cast<unsigned long long>(r.readouts),
                     static_cast<unsigned long long>(r.from_targets), static_cast<unsigned long long>(r.from_memory), static_cast<unsigned long long>(r.unusable));
}

}
