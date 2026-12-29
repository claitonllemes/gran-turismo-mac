// The lights of the flare visibility table, for the download cache of windowed runs.
//
// At night, and by day with the sun in view, the game measures on the GS how visible each light is, one texel per light,
// and reads the 64x8 table back once per frame. Waiting for the GPU there costs most of a frame, so a windowed run answers
// with the table of a frame or two before (runtime/src/gs/transfer.cpp). That is only right while the lights are the same:
// when one leaves or the camera cuts, every light after it takes its neighbour's brightness and goes out for a moment.
//
// 0x00497EF8 (a0 = the flare renderer, a1 = the buffer) reads the table. The word at a0 + 8 counts the lights measured
// so far; it is set to 0 after the read, and 0x00497F48 then counts with it the flares it draws.

#include "gt4/hooks.hpp"

#include "ps2/flares.hpp"

namespace gt4 {

// 0x00497EF8 `addiu sp, sp, -16` (entry of the table's read).
bool flare_table(ps2::Cpu &c) {
    ps2::set_flare_lights(ps2::ld32(c.r[4].w[0] + 8u));
    return false;
}

}
