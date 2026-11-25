// GT4's pedals: full trigger range (#133). GT4 turns the pressure p (0-255) of the button bound to the throttle or
// the brake into min(100 * min(2p, 256) / d, 256), with d = 35 for the throttle and 65 for the brake: full throttle at
// p = 45 and full brake at p = 84, about 18% and 33% of a trigger's travel. That curve suits the DualShock 2's short
// pressure-sensitive buttons; on a trigger it leaves most of the travel dead, so it is always replaced (like 32-bit
// colour in #159, a PS2 trait that shows only as a defect here): the pedal becomes min(100p / 99, 256), full at
// p = 254, in proportion across the whole travel. A digital press (p = 255) is a full pedal either way.
//
// The formula is from a PCSX2 patch by Silent and Aero_, as adapted in moesuito/gt4-staticrecomp
// (native/trigger_range.hpp, MIT); the code here is our own.

#include "gt4/hooks.hpp"

#include "ps2/system.hpp"

namespace gt4 {

// 0x0043BF00 (throttle) and 0x0043BF60 (brake) are the same block of the pad mapper 0x0043BE..: v1 = 2p (`sll v1, v1, 1`),
// v0 = v1 < 256 (`slti`), a3 = d (`addiu a3, zero, 35` or 65), then `movz v1, a1, v0` clamps v1 to 256 (a1), and
// v1 * 100 / a3, clamped to 256, is stored shifted by 4 at 8(s2) (throttle) or 10(s2) (brake). Here, before the
// clamp: v1 = p, which is always under 256 (v0 = 1), and the divisor is 99.
bool pedal_range(ps2::Cpu &c) {
    ps2::set32(c.r[3], c.r[3].w[0] >> 1);
    ps2::set32(c.r[2], 1);
    ps2::set32(c.r[7], 99);
    return false;
}

}
