#pragma once

// GT4's light flares (gt4/flares.cpp): how many lights the table the game is about to read back holds.

#include <cstdint>

namespace ps2 {

// Emulation thread, just before the game's download of the table (runtime/src/gs/transfer.cpp reads it there).
void set_flare_lights(std::uint32_t lights);

}
