#include "metalfx.hpp"

#import <Metal/Metal.h>
#import <MetalFX/MetalFX.h>
#import <objc/runtime.h>

#include <cstdio>
#include <vector>

namespace ps2::gs::gpu::metalfx {

namespace {

id<MTLFXSpatialScaler> g_scaler = nil;
id<MTLCommandQueue> g_queue = nil;

// Queues made while capturing, by any Metal device, and the methods replaced to see them.
NSMutableArray<id<MTLCommandQueue>> *g_made = nil;
struct Hook {
    Method method;
    IMP original;
};
std::vector<Hook> g_hooks;

// One queue can pass through two of the hooks: Metal's newCommandQueueWithMaxCommandBufferCount: calls
// newCommandQueueWithDescriptor:.
id<MTLCommandQueue> remember(id<MTLCommandQueue> queue) {
    if (queue && ![g_made containsObject:queue]) [g_made addObject:queue];
    return queue;
}

IMP original(SEL selector, Class cls) {
    Method m = class_getInstanceMethod(cls, selector);
    for (const Hook &h : g_hooks)
        if (h.method == m) return h.original;
    return nullptr;
}

id<MTLCommandQueue> made_plain(id self, SEL sel) {
    return remember(reinterpret_cast<id<MTLCommandQueue> (*)(id, SEL)>(original(sel, object_getClass(self)))(self, sel));
}

id<MTLCommandQueue> made_counted(id self, SEL sel, NSUInteger count) {
    return remember(reinterpret_cast<id<MTLCommandQueue> (*)(id, SEL, NSUInteger)>(original(sel, object_getClass(self)))(self, sel, count));
}

id<MTLCommandQueue> made_described(id self, SEL sel, id descriptor) {
    return remember(reinterpret_cast<id<MTLCommandQueue> (*)(id, SEL, id)>(original(sel, object_getClass(self)))(self, sel, descriptor));
}

bool fits(MTLTextureUsage have, MTLTextureUsage need) { return (have & need) == need; }

}

void capture_queue_begin() {
    g_made = [NSMutableArray array];
    @autoreleasepool {
        NSArray<id<MTLDevice>> *devices = MTLCopyAllDevices();
        for (id<MTLDevice> d in devices) {
            const Class cls = object_getClass(d);
            const std::pair<SEL, IMP> hooks[] = {{@selector(newCommandQueue), reinterpret_cast<IMP>(made_plain)},
                                                 {@selector(newCommandQueueWithMaxCommandBufferCount:), reinterpret_cast<IMP>(made_counted)},
                                                 {@selector(newCommandQueueWithDescriptor:), reinterpret_cast<IMP>(made_described)}};
            for (const auto &[selector, replacement] : hooks) {
                Method m = class_getInstanceMethod(cls, selector);
                if (!m || original(selector, cls)) continue;
                g_hooks.push_back({m, method_setImplementation(m, replacement)});
            }
        }
    }
}

void capture_queue_end(void *device, void *native) {
    for (const Hook &h : g_hooks) method_setImplementation(h.method, h.original);
    g_hooks.clear();
    id<MTLDevice> dev = (__bridge id<MTLDevice>)device;
    g_queue = (__bridge id<MTLCommandQueue>)native;
    if (!g_queue) {
        // wgpu-hal makes one queue per device; more than one would leave it unclear which one wgpu submits to.
        NSMutableArray<id<MTLCommandQueue>> *mine = [NSMutableArray array];
        for (id<MTLCommandQueue> q in g_made)
            if (q.device == dev) [mine addObject:q];
        if (mine.count == 1) g_queue = mine.firstObject;
        else std::fprintf(stderr, "[gpu] MetalFX: %lu Metal queues made with the device, cannot tell wgpu's\n", static_cast<unsigned long>(mine.count));
    }
    g_made = nil;
}

bool supported(void *device) {
    return device && g_queue && [MTLFXSpatialScalerDescriptor supportsDevice:(__bridge id<MTLDevice>)device];
}

bool prepare(void *device, void *input, void *output) {
    id<MTLTexture> in = (__bridge id<MTLTexture>)input, out = (__bridge id<MTLTexture>)output;
    if (!device || !in || !out) return false;
    if (g_scaler && g_scaler.inputWidth == in.width && g_scaler.inputHeight == in.height && g_scaler.outputWidth == out.width &&
        g_scaler.outputHeight == out.height && g_scaler.colorTextureFormat == in.pixelFormat && g_scaler.outputTextureFormat == out.pixelFormat)
        return true;
    g_scaler = nil;
    @autoreleasepool {
        MTLFXSpatialScalerDescriptor *d = [[MTLFXSpatialScalerDescriptor alloc] init];
        d.inputWidth = in.width;
        d.inputHeight = in.height;
        d.outputWidth = out.width;
        d.outputHeight = out.height;
        d.colorTextureFormat = in.pixelFormat;
        d.outputTextureFormat = out.pixelFormat;
        // The GS writes display-referred values straight to a non-sRGB drawable.
        d.colorProcessingMode = MTLFXSpatialScalerColorProcessingModePerceptual;
        id<MTLFXSpatialScaler> scaler = [d newSpatialScalerWithDevice:(__bridge id<MTLDevice>)device];
        if (!scaler) {
            std::fprintf(stderr, "[gpu] MetalFX refused %lux%lu -> %lux%lu\n", static_cast<unsigned long>(in.width),
                         static_cast<unsigned long>(in.height), static_cast<unsigned long>(out.width), static_cast<unsigned long>(out.height));
            return false;
        }
        if (!fits(in.usage, scaler.colorTextureUsage) || !fits(out.usage, scaler.outputTextureUsage) || out.storageMode != MTLStorageModePrivate) {
            std::fprintf(stderr, "[gpu] MetalFX: texture usage %lx/%lx, needs %lx/%lx\n", static_cast<unsigned long>(in.usage),
                         static_cast<unsigned long>(out.usage), static_cast<unsigned long>(scaler.colorTextureUsage),
                         static_cast<unsigned long>(scaler.outputTextureUsage));
            return false;
        }
        if (in.hazardTrackingMode == MTLHazardTrackingModeUntracked || out.hazardTrackingMode == MTLHazardTrackingModeUntracked) {
            std::fprintf(stderr, "[gpu] MetalFX: wgpu's textures are untracked, nothing would order the upscale\n");
            return false;
        }
        g_scaler = scaler;
        std::fprintf(stderr, "[gpu] MetalFX %lux%lu -> %lux%lu\n", static_cast<unsigned long>(in.width), static_cast<unsigned long>(in.height),
                     static_cast<unsigned long>(out.width), static_cast<unsigned long>(out.height));
    }
    return true;
}

void upscale(void *input, void *output) {
    if (!g_scaler || !g_queue) return;
    @autoreleasepool {
        id<MTLCommandBuffer> cb = [g_queue commandBuffer];
        cb.label = @"MetalFX";
        g_scaler.colorTexture = (__bridge id<MTLTexture>)input;
        g_scaler.outputTexture = (__bridge id<MTLTexture>)output;
        g_scaler.inputContentWidth = g_scaler.inputWidth;
        g_scaler.inputContentHeight = g_scaler.inputHeight;
        [g_scaler encodeToCommandBuffer:cb];
        [cb commit];
        g_scaler.colorTexture = nil;
        g_scaler.outputTexture = nil;
    }
}

void reset() { g_scaler = nil; }

}
