#pragma once

// Interface of the GS frame census (implementation in census.cpp): the hooks the GS calls (draw, transfer, clut_load, vblank, reset)
// and the g_on switch that makes each of them one untaken branch when the census is off.

#include "gs.hpp"

#include <cstdint>

// GS frame census (#56): counts, per frame, what a hardware renderer would have to do with the GS
// stream (render targets, passes and their breaks, rendered textures, copies, blend kinds, mipmaps,
// CLUTs). PS2_GS_CENSUS=<file> turns it on; with it unset every hook is one untaken branch.
namespace ps2::gs::census {

extern const bool g_on;

void draw(const State &s, const Vertex *v, int n);
void transfer(const State &s, std::uint64_t trxdir);
void clut_load(std::uint64_t tex0, std::uint64_t texclut);
// Called once per vblank, on the thread that runs the GS, with the frame that starts now.
void vblank(std::uint64_t frame);
void reset();

}
