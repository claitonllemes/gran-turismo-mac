#pragma once

#include <cstdint>

// MetalFX spatial upscaling on wgpu-native's own Metal objects. The pointers are the `id<MTLDevice>` and
// `id<MTLTexture>` that wgpu-native hands out (wgpuDeviceGetNativeMetalDevice, wgpuTextureGetNativeMetalTexture);
// they stay owned by wgpu-native.
//
// MetalFX has to run on wgpu's own MTLCommandQueue: Metal orders hazard-tracked textures only between command
// buffers of one queue, and wgpu's command buffers cannot wait on an event from another. wgpu-native v29 returns
// NULL from wgpuQueueGetNativeMetalCommandQueue (wgpu-hal no longer exposes it), so capture_queue_begin/end
// bracket wgpuAdapterRequestDevice and keep the queue wgpu-hal creates for the device.
namespace ps2::gs::gpu::metalfx {

void capture_queue_begin();
// `native` is what wgpuQueueGetNativeMetalCommandQueue gave, used when it is not null.
void capture_queue_end(void *device, void *native);
// MetalFX works on this device and wgpu's queue is known.
bool supported(void *device);
// Makes a scaler from `input`'s size and format to `output`'s, or keeps the one made for the same sizes.
// False when MetalFX refuses them; the caller then draws without it.
bool prepare(void *device, void *input, void *output);
// Commits a command buffer on wgpu's queue that upscales `input` into `output`, after the submit that drew
// `input` and before the next one, which reads `output`.
void upscale(void *input, void *output);
// Drops the scaler.
void reset();

}
