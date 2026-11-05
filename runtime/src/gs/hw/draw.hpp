#pragma once

#include "../gs.hpp"

#include <cstdint>
#include <string>

// Untextured draws on Metal render pipelines (#69, sub-issue of #58, epic #63).
//
// Targets: a colour target (RGBA8, the same bytes for every GS frame format; CT16 holds the 5-bit values
// expanded, as the CPU renderer reads them) and a Z target (Depth32Float, or R32Uint for Z32) per
// (base, width, format) of the GS, private and without ShaderWrite, at a scale per axis. Vertices are the
// GS's own fixed-point values in the shared ring; the vertex shader converts them with the GS pixel-center
// rule and expands sprites, lines and points to quads. Pipelines come from the GS state: function
// constants for the discrete state, a uniform buffer for the values.
//
// `gs-replay --renderer hw` checks it draw by draw: the CPU renderer replays the capture as usual, and
// before each untextured primitive the rectangle it touches is copied from GS memory into the Metal
// targets, drawn, read back and compared with what the CPU renderer wrote. At 1x that is exact work;
// other scales only run (no error from the API, GPU time).
namespace ps2::gs::hwdraw {

extern bool g_on;

struct Options {
    double scale_x = 1.0, scale_y = 1.0;
    // One line per untextured draw (index, frame, primitive, rectangle, differences); empty for none.
    std::string out;
};

// After hwmetal::init(). False means the device or the MSL did not come up.
bool start(const Options &o);
// Before the CPU renderer draws the primitive: draws it with Metal and returns true when it did
// (textured primitives are #58's next step and return false, counted as such).
bool before(const State &s, const Vertex *v, int count);
// After the CPU renderer drew it: reads the Metal targets back and compares.
void after();
void vblank(std::uint64_t frame);
// A seeded random walk over the GS state space (no capture): each primitive is drawn and checked as in a replay.
int selftest(unsigned count, std::uint32_t seed, const Options &o);
// The report; the exit code is 0 when every untextured draw is within the tolerance or has a listed cause.
int finish();

}
