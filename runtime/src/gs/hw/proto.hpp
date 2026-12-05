#pragma once

// Interface of the gs-replay --metal prototype (#56, hwproto): the recording hooks the GS calls (start, draw, transfer, clut_load,
// vblank) and `run`, which draws and times the recorded frames. Implemented in the proto*.mm files; how it works is below.

#include "../gs.hpp"

#include <cstdint>
#include <string>
#include <vector>

// Metal prototype for the go / no-go of #56 part 2 (epic #63). On a `gs-replay --metal` run the CPU
// renderer replays the capture while this records every batch of every frame (vertices, drawing
// state, textures decoded from GS memory, which pages each batch reads and writes). After the replay
// it draws the recorded frames with Metal render pipelines into offscreen targets, on its own
// MTLDevice, at the scales asked for, and times each frame on the GPU in three schedules:
//
// - direct: one render pass per pass of the census model, in the order the GS drew them;
// - reordered: the census model with renaming (passes of one target merged when no dependency is in
//   the way, versions of a target in their own textures), in an order that keeps the dependencies;
// - atlas: as reordered, and passes that redraw the whole of a small target (GT4's 64x32 colour LUT
//   scratch) each take a slot of one atlas texture, so they share one pass. This needs the whole
//   frame recorded before it is encoded.
//
// On the way it checks GT4's colour LUT loop on its own (#75): from GS memory as the CPU renderer had it when the loop began, only the loop's batches are encoded in the atlas schedule and each strip is
// compared with the CPU renderer's memory right after it, at 1x. A fifth schedule, atlas_lut, times the loop alone. The recording cost on the GS thread is printed per frame.
//
// It is a timing prototype, not the renderer of #58: render targets are RGBA8 (also for CT16), Z is
// Depth32Float, mipmaps use the base level, dithering is not drawn and region repeat only on the
// address path. Textures read from render targets are drawn: in their own layout by sampling the
// target, and in another layout (an 8-bit view of a 32-bit target, GT4's colour LUT) through GS
// address math in the shader, with palettes from uploaded CLUTs or read from a drawn target.
namespace ps2::gs::hwproto {

extern bool g_on;

// Records from now on; `frame` is the frame the replay starts in.
void start(std::uint64_t frame);
void draw(const State &s, const Vertex *v, int n);
void transfer(const State &s, std::uint64_t trxdir);
void clut_load(std::uint64_t tex0, std::uint64_t texclut);
// Once per vblank, with the frame that starts now.
void vblank(std::uint64_t frame);

struct Options {
    std::vector<double> scales{1.0, 2.5, 4.0, 5.0};
    int repeats = 5;
    // One line per frame, scale and schedule; a summary goes to stderr.
    std::string out;
    // Where to write the main target of the last frame at the first scale (PPM), for a visual check.
    std::string dump_dir;
};

int run(const Options &o);

}
