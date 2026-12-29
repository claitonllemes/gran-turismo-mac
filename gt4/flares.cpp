// The lights of the flare visibility table, for the download cache of windowed runs.
//
// At night, and by day with the sun in view, the game measures on the GS how visible each light is, one texel per light,
// and reads the 64x8 table back once per frame. Waiting for the GPU there costs most of a frame, so a windowed run answers
// with the table of a frame or two before (runtime/src/gs/transfer.cpp). The lights in view change all the time, and one
// that comes or leaves moves every light after it to another texel, so the cache is told which light each texel is.
//
// 0x003B7EE8 (a0 = the flare renderer) measures one light. It is called from two places, whose saved registers hold the
// light's object, the same address every frame: 0x003B7B70, a light of the course (s3; its type, then its position in the
// world), and the loop before 0x003B87A8, a light of a car (s0). The word at a0 + 8 counts the lights measured so far, so
// it is the texel this one gets; a light that turns out to be off the screen is not counted, and the next one takes it.
// 0x00497EF8 (a0 = the flare renderer, a1 = the buffer) reads the table. It sets the count to 0 after the read, and
// 0x00497F48 then counts with it the flares it draws.

#include "gt4/hooks.hpp"

#include "ps2/flares.hpp"

namespace gt4 {

static std::uint32_t g_lights[ps2::kMaxFlareLights];

// 0x003B7EE8 `lui at, 0x4120` (entry of a light's measurement).
bool flare_light(ps2::Cpu &c) {
    const std::uint32_t at = ps2::ld32(c.r[4].w[0] + 8u), from = c.r[31].w[0];
    if (at < ps2::kMaxFlareLights) g_lights[at] = from == 0x003B7C40u ? c.r[19].w[0] : from == 0x003B87A8u ? c.r[16].w[0] : 0u;
    return false;
}

// 0x00497EF8 `addiu sp, sp, -16` (entry of the table's read).
bool flare_table(ps2::Cpu &c) {
    ps2::set_flare_lights(ps2::ld32(c.r[4].w[0] + 8u), g_lights);
    return false;
}

}
