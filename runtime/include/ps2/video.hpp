#pragma once

// Display-only video options set by the runner: edge AA and MetalFX flags (set_video_options), and the picture and window aspect queries
// (set_wide_query, set_fill_query, picture_aspect). The state behind them lives in src/system.cpp.

#include <cstdint>

namespace ps2 {
// Display-only options, independent of emulated GS state and save states.
constexpr std::uint32_t kVideoEdgeAa = 1u << 0;
// Upscale the picture to the window with MetalFX's spatial scaler instead of the blit shader's filter.
constexpr std::uint32_t kVideoMetalFx = 1u << 1;
void set_video_options(std::uint32_t options);
std::uint32_t video_options();

// The aspect the window shows the picture at: 16:9 with --widescreen, or while the game says it draws 16:9 by itself (GT4's own Screen
// Settings, #64). A game hook registers the question once; it is asked on every present, so it must only read memory.
using WideQuery = bool (*)();
void set_wide_query(WideQuery query);
bool picture_wide();
// A picture that fills a screen of another shape (#136): a game hook registers the question once; it answers the width over height the
// picture is drawn for while it is not the game's own 4:3 or 16:9 (a race at the screen's shape), and 0 otherwise. Asked on every present
// from the render thread, so it must only read atomics.
using FillQuery = float (*)();
void set_fill_query(FillQuery query);
// The width over height the window shows the picture at: the fill ratio while there is one, else 16:9 or 4:3 (picture_wide).
float picture_aspect();
// The window's drawable width over height, 0 before there is a window (headless runs). Any thread.
float window_aspect();
}
