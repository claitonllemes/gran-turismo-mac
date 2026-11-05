#pragma once
#include <cstdint>

namespace ps2 {
// Display-only options, independent of emulated GS state and save states.
constexpr std::uint32_t kVideoEdgeAa = 1u << 0;
// Upscale the picture to the window with MetalFX's spatial scaler instead of the blit shader's filter.
constexpr std::uint32_t kVideoMetalFx = 1u << 1;
void set_video_options(std::uint32_t options);
std::uint32_t video_options();
}
