#pragma once

// Interface of the Metal backend (hwmetal; implementation in metal.mm): device and queue, the CAMetalLayer surface, the shared GS memory
// and vertex ring buffers, present / display (read-out to a window or to RGBA), the menu overlay and the colour LUT.

#include <cstddef>
#include <cstdint>
#include <vector>

#include "../gs.hpp"
#include "ps2/color_lut.hpp"

#ifdef __OBJC__
#import <Metal/Metal.h>
#endif

// The Metal backend of the hardware renderer (#57, epic #63). It has its own MTLDevice and command queue
// and presents to the window's CAMetalLayer itself. On with PS2_GS_RENDERER=hw, which gt4-run always sets (#62);
// with PS2_GS=cpu it only presents GS memory as the CPU rasteriser draws it. gs-replay leaves it off.
//
// Presenting (#87): the picture is read out of the hardware renderer's targets, not decoded by the CPU rasteriser. Each page of the PCRTC
// rectangle comes from the colour target that owns it (#80's table, sampled at the internal scale) or, when GS memory has its newest
// contents, from GS memory at 1x. Then the interlace weave (the previous read-out blended in field mode, unless the targets are at the field mode's
// vertical scale, #126, where a field is a whole picture and the bottom field is read out half a field row lower), optionally MetalFX, and the
// fit to the window with the menu overlay on top, all on one command buffer. The GS local memory and the vertex ring are shared
// MTLBuffers here, ready to be written in place; the MSL is compiled at runtime on a worker thread and kept in an MTLBinaryArchive.
namespace ps2::gs::hwmetal {

// PS2_GS_RENDERER=hw and the device came up. False means no Metal backend: the CPU rasteriser draws, nothing is presented.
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

// Reads the picture out of the targets (above), through MetalFX when `metalfx` is set and the scaler accepts the sizes, and publishes it for the
// display link (#61), which fits it to the aspect ratio in the window at every tick of the display. Runs on the thread that draws (the targets are
// its). Returns once the command buffer is committed; never waits for the display, and does nothing while the window is not being displayed.
// A movie uploaded one field per vsync (#154, gs/movie.hpp) is shown deinterlaced and scaled to the window instead of read out.
bool present(const DisplaySource &src, float aspect, bool metalfx);

// The read-out at the internal scale, read back through a shared buffer (frame dumps, headless runs, gs-replay's check). With `compose`
// it is read out now, on the drawing thread; without, it is the picture last presented (a dump taken from another thread while the
// window runs). Waits for the pipelines and the GPU.
bool display(const DisplaySource &src, std::vector<std::uint32_t> &rgba, std::uint32_t &width, std::uint32_t &height, bool compose = true);

// The menu overlay (straight-alpha RGBA, stretched over the picture area); null or a zero size removes it. Any thread.
void set_overlay(const std::uint32_t *rgba, std::uint32_t width, std::uint32_t height);

// Colour grading (#246, ps2/color_lut.hpp): the 3D LUT the window pass shows the picture through before the overlay, and how much
// of it. The lattice becomes a 3D texture on the caller's thread (or in init() when the LUT comes first); null removes it. Any thread.
void set_color_lut(const ColorLut *lut);
void set_color_lut_amount(float amount);
// Saturation after the LUT (#253), 0.5 to 1.5; 1 leaves the colour. Any thread.
void set_color_saturation(float saturation);
// Contrast (#333), 0.5 to 1.5; 1 leaves the colour. Any thread.
void set_color_contrast(float contrast);
// The window pass's effects (#252), 0 to 1 each, 0 off. Any thread.
void set_display_effects(float sharpen, float vignette, float grain, float crt, float bloom);
// HDR window output (#330), 0 to 1, 0 off (the SDR drawable as before): above 0, on a display with EDR headroom, the layer becomes RGBA16Float in
// extended linear sRGB and the window pass expands the picture's highlights by up to the headroom times this. Display-only. Any thread.
void set_hdr(float strength);
// The most the main screen's headroom can reach, a multiple of SDR white: 1 when the display has none (the option is then hidden and does nothing).
float hdr_headroom();
// The window pass on a picture into an offscreen out_w x out_h target, read back as RGBA (ps2::window_pass), `passes` times, with the
// GPU time of one pass (their span over their number, into a private target) in `gpu_ms` when given. Waits for the GPU.
bool window_pass(const std::uint32_t *rgba, std::uint32_t width, std::uint32_t height, std::uint32_t out_w, std::uint32_t out_h, bool graded, std::uint32_t lines,
                 std::uint32_t frame, std::vector<std::uint32_t> &out, int passes, double *gpu_ms);

// Where the pages of the read-outs since start came from: owned by a target and read from it, from GS memory, and owned by a target whose
// layout the read-out cannot use (shown from GS memory, which a game run keeps current while the CPU rasteriser runs).
struct ReadoutStats {
    std::uint64_t readouts = 0, from_targets = 0, from_memory = 0, unusable = 0;
    std::uint64_t waited = 0;  // read-outs that waited on the GPU for the draws of a target they show (#371)
};
ReadoutStats readout_stats();

// How the window was fed (#61), running totals; see gs::PresentPacing.
PresentPacing present_pacing();
// The display link as a clock (#61): the ticks so far and their rate in Hz (0 while the window gets none), and a wait for a tick after the given count.
struct DisplayClock {
    std::uint64_t ticks = 0;
    double hz = 0.0;
};
DisplayClock display_clock();
bool wait_display_tick(std::uint64_t after, int timeout_ms);

// GPU time, milliseconds since the start; the speed line takes the difference between two reads. `busy` is the union of every command buffer's
// GPUStartTime..GPUEndTime, so overlapping ones count once; `gs` and `window` are sums of their own times: the GS work (frames, uploads,
// write-backs) and the window side (read-out, MetalFX, bloom, the window pass) (#355).
struct GpuTotals {
    double busy = 0, gs = 0, window = 0;
};
GpuTotals gpu_totals();
void stats();

#ifdef __OBJC__
// The backend's device, queue and vertex ring, for the draw passes (hw/draw_*.mm).
id<MTLDevice> device();
id<MTLCommandQueue> queue();
id<MTLBuffer> vertex_ring_buffer();
// A completed command buffer's GPU time into gpu_totals(); called from its completion handler or after waitUntilCompleted.
enum class GpuWork { Gs, Window };
void gpu_span(id<MTLCommandBuffer> cb, GpuWork work);
#endif

}
