// Skip the opening movie (#277), with the launcher's Skip the intro switch (off by default, as on a PS2).
//
// GT4's game options (the 0x11C0-byte block 0x004363A0 sets up, kept in the save) have a field that the menu scripts read
// as `opening_after_autoload`, at + 0x1164. Its default is 1: after the boot loads the save from the memory card, the
// boot script plays the opening movie. The scripts reach it through the property accessor 0x00186AF8, registered with that
// name at 0x0018E244; its read half turns the field into a script value:
//
//     0x00186B7C  lw    v0, 16(v1)          ; the game options
//     0x00186B80  jal   0x002FE278          ; script integer from a1
//     0x00186B84  lw    a1, 4452(v0)        ; the field, in the delay slot
//
// With the option on, the hook at the entry of 0x002FE278, for that call only (ra 0x00186B88), makes a1 0, so the script
// sees `opening_after_autoload` off: after "Sony Computer Entertainment America presents" and the save's loading screen
// the game goes straight to where the save resumes (the GT Mode map, by vsync ~780), without the Polyphony Digital logo,
// the movie or the title screen (with it off, the movie runs to vsync ~11850). Only the script's read changes: the field
// itself, and so the save, is never written. A boot without a save to load (an empty card) does not take this path and
// plays the movie as before.

#include "gt4/hooks.hpp"

#include "ps2/system.hpp"

#include <cstdint>

namespace gt4 {

namespace {

constexpr std::uint32_t kOpeningAfterAutoloadRead = 0x00186B88;

}

// 0x002FE278 `addiu sp, sp, -48` (entry of the script integer constructor): a1 = 0 for the opening_after_autoload read.
bool skip_intro(ps2::Cpu &c) {
    if (c.r[31].w[0] != kOpeningAfterAutoloadRead || !ps2::g_gameplay.skip_intro.load(std::memory_order_relaxed)) return false;
    ps2::set32(c.r[5], 0);
    return false;
}

}
