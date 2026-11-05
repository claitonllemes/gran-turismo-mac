#pragma once

#include <cstddef>
#include <cstdint>
#include <vector>

#ifdef __OBJC__
#import <Metal/Metal.h>
#endif

// The Metal backend of the hardware renderer (#57, epic #63). It has its own MTLDevice and command queue
// and presents to the window's CAMetalLayer itself; the wgpu compute renderer (gpu.cpp) stays as it is,
// unchanged, until #62 removes both. Chosen at start with PS2_GS_RENDERER=hw (gt4-run --renderer hw).
//
// For now the pass is the minimal one: clear, then the displayed picture (decoded by the CPU rasteriser
// until the draw passes of #58 exist), optionally scaled by MetalFX on the same command buffer. What
// stays for the draw passes: the GS local memory and the vertex ring are shared MTLBuffers here, ready to
// be written in place; the MSL is compiled at runtime on a worker thread and kept in an MTLBinaryArchive.
namespace ps2::gs::hwmetal {

// PS2_GS_RENDERER=hw and the device came up. False means the caller keeps the default renderer.
bool init();
bool active();

// The CAMetalLayer the runner hands over, and its size in pixels.
bool attach_surface(void *layer, std::uint32_t width, std::uint32_t height);
void resize_surface(std::uint32_t width, std::uint32_t height);
bool has_surface();

// Shared storage the draw passes will use; the arena writes into these in place.
std::uint8_t *gs_memory();
std::size_t gs_memory_bytes();
std::uint8_t *vertex_ring();
std::size_t vertex_ring_bytes();

// Clears the window and draws the picture (RGBA bytes) fitted to the aspect ratio, through MetalFX when
// `metalfx` is set and the scaler accepts the sizes. Returns once the command buffer is committed.
bool present(const std::uint32_t *rgba, std::uint32_t width, std::uint32_t height, bool widescreen, bool metalfx);

// The same pass into an offscreen target at the picture's own size, read back through a shared buffer
// (frame dumps, headless runs). Waits for the pipelines and the GPU.
bool display(std::vector<std::uint32_t> &rgba, std::uint32_t width, std::uint32_t height);

// GPU time of the committed command buffers, milliseconds since the last call (the speed line).
double busy_ms();
void stats();

#ifdef __OBJC__
// The backend's device, queue and vertex ring, for the draw passes (hw/draw.mm).
id<MTLDevice> device();
id<MTLCommandQueue> queue();
id<MTLBuffer> vertex_ring_buffer();
#endif

}
