#pragma once

// Interface of the CPU reference rasteriser (implementation in raster.cpp): reset and draw of one primitive batch into GS memory.

#include "gs.hpp"

namespace ps2::gs::raster {

void reset();
void draw(const State &s, const Vertex *v, int count);

}
