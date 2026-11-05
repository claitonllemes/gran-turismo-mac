#pragma once

#include "gs.hpp"

#include <cstdint>
#include <cstdio>

// GS capture (#66): PS2_GS_RECORD=<frame>,<file>[,<frames>] writes, at the vblank that starts
// <frame>, the GS state that drawing depends on, then every message the GS takes (GIF data,
// resets, downloads, vblanks with the display registers) until <frames> more vblanks have
// passed. `gs-replay` runs the file through either renderer without the game. Every hook runs
// on the thread that draws, so the capture has the order the renderer saw; with the variable
// unset each one is a test of a null pointer.
namespace ps2::gs::record {

// The kinds of message, the same numbers as the render queue's.
enum : std::uint32_t { kGif = 1, kGifReset = 2, kReset = 3, kSoftReset = 4, kVblank = 5, kDownload = 7 };

extern std::FILE *g_out;

void write(std::uint32_t type, std::uint32_t arg0, std::uint32_t arg1, const void *data, std::uint32_t bytes);

inline void message(std::uint32_t type, std::uint32_t arg0, std::uint32_t arg1 = 0, const void *data = nullptr, std::uint32_t bytes = 0) {
    if (g_out) [[unlikely]]
        write(type, arg0, arg1, data, bytes);
}

// Once per vblank, after the GPU has flushed, with the frame that starts now.
void vblank(std::uint64_t frame, const DisplayRegs &regs);

}
