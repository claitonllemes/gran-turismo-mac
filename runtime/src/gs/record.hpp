#pragma once

// Interface of GS capture (implementation in record.cpp): the message kinds, the write / message hooks the GS calls, vblank, the
// replay step counter and the Snapshot read / write.

#include "gs.hpp"

#include <cstdint>
#include <cstdio>
#include <string>
#include <vector>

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

// Steps for the draw-by-draw diff (`gs-replay diff`): on replay, each GS operation that can change
// local memory counts one step, and `--stop-after <n>` saves the memory and the drawing state right
// after step n. Off in the game.
enum class Step : std::uint32_t { primitive, copy, image };

extern bool g_counting;

void count(Step kind);

inline void step(Step kind) {
    if (g_counting) [[unlikely]]
        count(kind);
}

// What a replay saves after a step, or at its end: the drawing state and GS memory.
struct Snapshot {
    // The step it was taken after, and how many the replay had counted (the same at the end).
    std::uint64_t step = 0, steps = 0, frame = 0;
    // Primitives drawn since the GS reset, the number PS2_CAPTURE's draws.tsv counts with.
    std::uint64_t primitives = 0;
    Step kind = Step::primitive;
    State state{};
    // Local memory at 1x, as the CPU renderer has it.
    std::vector<std::uint8_t> memory;
};

bool write_snapshot(const std::string &path, const Snapshot &s);
bool read_snapshot(const std::string &path, Snapshot &s);

}
