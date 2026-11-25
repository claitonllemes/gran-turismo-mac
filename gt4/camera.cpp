// 360-degree chase camera on the right stick (#135), with the runner's CAMERA 360 setting (off by default).
//
// The chase camera follows the car's heading with a lag. Every frame its update (0x00345658) asks 0x0036CC40 for the
// angle between the car's heading f12 and the camera's own heading f13 (both normalised to -pi..pi by 0x0036CB90,
// result wrap(f12 - f13)), and moves the camera's heading a part of that way:
//
//     0x003456D0  jal   0x0036CC40
//     0x003456D4  lwc1  f13, 0(s0)        ; delay slot: the camera's heading
//     0x003456D8  ...                     ; heading += difference * f23, kept at 0(s0)
//
// The hook at the entry of 0x0036CC40, only for that call (ra = 0x003456D8), adds pi * tilt to f13 with the guest float
// add: the camera then settles at the car's heading minus that angle, so it orbits the car with the right stick X and
// at full tilt looks at the car from the front. Let go, the offset is 0 and the game's own lag swings it back. The same
// function's other callers (the second call in the update, at ra 0x00345730, and the rest of the game) are untouched.
// The update runs for every car's chase camera state (six calls a frame in a six-car race), so all of them turn; only
// the player's is on screen, and the cars themselves do not change (frames match again once the stick is let go).
//
// The tilt is the host's right stick X in proportion (ps2::pad_tilt), not the byte GT4 sees: since #149 that byte jumps
// from the centre to the edge of GT4's own dead band (90-165) as soon as the stick leaves the host dead zone, which
// suits GT4's steering curve and would make the camera jump by about 54 degrees. Port 0 only: in split screen the
// second player's chase camera would also follow player 1's stick (not handled).
//
// The right stick Y is GT4's default analog throttle and brake, so with the setting on it would work the pedals while
// the player looks around. The pad mapper (0x0043BE1C) reads each analog channel in the table at 0x006A64C0 (slot s0)
// and hands its value a3 and the function assigned to it a2 to 0x004386F0 (ra = 0x0043BE74); a2 = 3 is the throttle
// (8(s2)) and 4 the brake (10(s2)), and a value of 0 stores nothing. The hook at that entry gives a3 = 0 for the right
// stick Y channels (0x01 the whole axis, 0x12 and 0x13 its halves) when they are assigned to either pedal, so the
// buttons (Cross and Square by default, any button with a trigger on it since #133) keep the pedals.
//
// The sites and the rule come from GT4Recomp (moesuito/gt4-staticrecomp, native/camera_360.hpp,
// native/camera_360_hook.cpp, docs/CAMERA-360.md, MIT); the code here is our own.

#include "gt4/hooks.hpp"

#include "ps2/fpu.hpp"
#include "ps2/memory.hpp"
#include "ps2/system.hpp"

#include <bit>
#include <cstdint>
#include <cstdio>
#include <cstdlib>

namespace gt4 {

namespace {

constexpr std::uint32_t kChaseCall = 0x003456D8, kPadMapperCall = 0x0043BE74, kChannels = 0x006A64C0;
constexpr int kRightX = 0;
constexpr float kPi = 3.14159265f;

}

// 0x0036CC40, `addiu sp, sp, -32` (entry of the heading difference): f13 += pi * tilt.
bool camera_turn(ps2::Cpu &c) {
    if (c.r[31].w[0] != kChaseCall || !ps2::g_gameplay.camera_360.load(std::memory_order_relaxed)) return false;
    const float tilt = ps2::pad_tilt(kRightX, 0);
    // PS2_CAMERA_LOG=1: each car's heading, its chase camera's heading and the stick's tilt, once a second.
    static const bool log = std::getenv("PS2_CAMERA_LOG") != nullptr;
    if (log && ps2::frame_count() % 60 == 0)
        std::fprintf(stderr, "[camera] frame %llu: car %.3f camera %.3f tilt %.3f\n", static_cast<unsigned long long>(ps2::frame_count()),
                     std::bit_cast<float>(c.f[12]), std::bit_cast<float>(c.f[13]), tilt);
    if (tilt == 0.0f) return false;
    c.f[13] = ps2::fp::add(c.f[13], std::bit_cast<std::uint32_t>(kPi * tilt));
    return false;
}

// 0x004386F0, `addiu sp, sp, -16` (entry of the analog function store): no pedal from the right stick Y.
bool camera_pedals(ps2::Cpu &c) {
    if (c.r[31].w[0] != kPadMapperCall || !ps2::g_gameplay.camera_360.load(std::memory_order_relaxed)) return false;
    const auto function = static_cast<std::int32_t>(c.r[6].w[0]);
    if (function != 3 && function != 4) return false;
    const std::uint32_t slot = c.r[16].w[0];
    if (slot >= 12) return false;
    const std::uint8_t channel = ps2::ld8(kChannels + slot);
    if (channel == 0x01 || channel == 0x12 || channel == 0x13) ps2::set32(c.r[7], 0);
    return false;
}

}
