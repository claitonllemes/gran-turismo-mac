// Every course in Arcade (#231), with the runner's ARCADE COURSES setting (off by default, as on a PS2).
//
// Arcade lists only the courses the save has unlocked. The menu scripts ask through the `isCourseAvailable` script method
// 0x00166670, which turns the course's name into its code and calls GT4's course-available check:
//
//     0x00166750  jal   0x0042EAE8          ; a0 = the save's Available lists (+ 0x36550), a1 = s2, the course code
//     0x00166754  move  a1, s2
//     0x00166758  move  a0, sp              ; v0 = 1 when the course is available
//
//     0x0042EAE8  addiu sp, sp, -16         ; a2 = a0 + 8200, a3 = 128, then on to 0x0042EA80,
//     ...                                   ; the search of a code list that 0x0042EAC8 shares (1024 entries)
//
// With the setting on, the hook answers 1 at the entry of 0x0042EAE8 for that caller only and returns to it, so the
// Arcade lists show every course. It only changes the answer: the save's lists are read by nothing here and written by
// nothing, so turning the setting off gives the save's own lists back. GT Mode does not use this check to list its
// events' courses. `isCourseAvailable` is the function's only caller in the translated code; other callers, if a
// function pointer reaches it, get GT4's own answer.
//
// The address and what the check does come from F1NATIK/GT4-Recomp (GPL-3.0): facts only, the code here is our own.

#include "gt4/hooks.hpp"

#include "ps2/system.hpp"

#include <cstdint>

namespace gt4 {

namespace {

constexpr std::uint32_t kIsCourseAvailableCall = 0x00166758;

}

// 0x0042EAE8 `addiu sp, sp, -16` (entry of the course-available check): v0 = 1 and back to the caller.
bool arcade_courses(ps2::Cpu &c) {
    if (c.r[31].w[0] != kIsCourseAvailableCall || !ps2::g_gameplay.arcade_courses.load(std::memory_order_relaxed)) return false;
    ps2::set32(c.r[2], 1);
    c.pc = c.r[31].w[0];
    return true;
}

}
