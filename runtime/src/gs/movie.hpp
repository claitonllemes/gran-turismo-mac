#pragma once

// Interface of movie-field detection (implementation in movie.cpp): draw / transfer / vblank hooks, the Field the presenter reads
// back with fields(), reset and Stats.

#include "gs.hpp"

#include <cstdint>
#include <vector>

// Movies uploaded one field per vsync (#154). GT4's opening movie is an MPEG-2 stream of field-stacked 640x448 pictures: the game uploads one
// 640x224 half (one field) into GS memory per vsync and copies it 1:1, point-sampled, into the 224-line field buffer, with the usual half-row
// field offset (texel row y read at y + 0.25 in one field and y + 0.75 in the other). Read out as fields at the internal scale that is 3x6 blocks
// and, with the weave, two misplaced copies of every edge. Here the CPU side recognises such a copy at the draw and keeps the last fields shown;
// the presenter (hw/metal.mm) weaves and deinterlaces them into a full 448-line picture and scales that, instead of reading the field out.
//
// A draw is a movie field when it fills the field buffer's scissor with a 1:1 point-sampled copy (one texel per pixel on both axes, constant
// offset, no flip) of a CT32 / CT24 texture in GS memory that no drawn target owns, writes the colour opaquely (no blend, or (Cs - Cd) * As + Cd
// with As = 0x80 at every texel, vertex colour 0x80 when modulated, no alpha / destination test, a Z test that always passes) and nothing else
// writes colour into that buffer before it is shown. Anything else drawn, uploaded or copied into the buffer cancels it for that field, which
// then shows as before: nothing drawn over a movie is lost.
namespace ps2::gs::movie {

// One field of the history, newest first in `fields`. `parity` 0: the top field (even lines of the picture), 1: the bottom field.
struct Field {
    std::uint64_t serial = 0;
    int parity = 0;
    std::uint32_t width = 0, height = 0;
    const std::uint32_t *rgba = nullptr;  // width x height, RGBA8 (alpha 0xFF)
};

// After a primitive was drawn (kick), with the state it was drawn with. Only while the hardware renderer presents.
void draw_setup(const State &s, int needed);
// What draw() decides for a primitive that cannot be a movie copy depends only on the setup registers (g_setup_generation) and on which buffers and
// uploads are live; written() then has nothing left to cancel. After such a primitive, the next one under the same setup and the same live set does
// the same (nothing), so it returns at once. g_epoch counts the events that make a buffer or an upload live (the only ones written() reacts to).
extern std::uint64_t g_epoch, g_idle_epoch;
extern std::uint32_t g_idle_generation;
inline void draw(const State &s, int needed) {
    if (g_setup_generation != g_idle_generation || g_epoch != g_idle_epoch) draw_setup(s, needed);
}
// A transfer starts (TRXDIR): an upload or a local copy into a movie field's buffer cancels it.
void transfer(const State &s, std::uint64_t dir);
// At every vblank: a copy into the same buffer after it is another field.
void vblank();
// For a read-out of `src` (the presenter's, or a frame dump's): when it shows a whole movie field, that field joins the history (once) and the
// fields to deinterlace are returned, newest first, alternating parity, at most 4. Otherwise 0, and the history is cleared (the movie is over,
// or something was drawn over it).
int fields(const DisplaySource &src, Field (&out)[4]);
// A state load or a reset: forget everything.
void reset();

// Counters for the replay's report.
struct Stats {
    std::uint64_t copies = 0, stale = 0, fields = 0, shown = 0, cancelled = 0,
                  snapshots = 0;  // copies: 1:1 opaque copies seen; stale: new ones whose texture was not freshly uploaded
};
Stats stats();

}
