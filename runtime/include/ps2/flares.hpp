#pragma once

// GT4's light flares (gt4/flares.cpp): which lights the table the game is about to read back holds.

#include <cstdint>

namespace ps2 {

inline constexpr std::uint32_t kMaxFlareLights = 128;

// Emulation thread, just before the game's download of the table (runtime/src/gs/transfer.cpp reads them there). `ids`: the light of each texel, one of `lights`; 0 is a
// light that is not known.
void set_flare_lights(std::uint32_t lights, const std::uint32_t *ids);

}
