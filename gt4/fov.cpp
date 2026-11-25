// FoV zoom in races (#134). R3 + D-pad up zooms in, R3 + D-pad down zooms out, L3 + R3 puts the game's own view back.
//
// The race cameras set their projection in 0x0037A170 (a virtual of the camera): t = tan(fov / 2) from the camera's field
// of view in degrees at camera + 0xC (0x0057D380 is the tangent), then 0x00378F18 stores x = 1, y = 1 and focal = 1 / t
// at camera + 0x1C, + 0x20 and + 0x24. The 1 is an immediate:
//
//     0x0037A1A4  lui   at, 0x3F80        ; 1.0f
//     0x0037A1A8  mtc1  at, f12           ; <- hook
//     0x0037A1B8  div.s f14, f12, f0      ; focal = 1 / t
//     0x0037A1BC  jal   0x00378F18
//     0x0037A1C0  mov.s f13, f12          ; delay slot: y = x
//
// The hook gives `at` the bits of a factor k instead of 1.0, so the projection becomes x = y = k and focal = k / t with the
// game's own div.s: k above 1 zooms in (a narrower field of view), below 1 zooms out. With k = 1 it writes the same bits
// the lui did, so the game is unchanged until the zoom is changed. Only the driving cameras run that function: not
// the menus, the presentation cameras at the start of a race or the license fail screen's replay (#134).
//
// k = 1 + n / 128 with n from -64 to +128 (0.5 to 2.0, exact in f32), one step per game frame while the combination is
// held, stopping at both ends: the whole range up takes about 2 s. It follows player 1's pad as the runtime has it from the
// runner or from --press (not the game's RAM), and it is read only where the projection is set, so it steps only while a
// race camera draws. k lives in ps2::g_gameplay.fov_steps, which the runner's in-game menu (ZOOM row) also changes and
// keeps in options.txt with the combination's changes (#163), so it lasts across races, menus and starts until L3 + R3.
// The D-pad still reaches the game, as nothing in a race uses up or down; in a menu the combination only moves the cursor.
//
// The site, the constant's meaning and the rule (step, range, combination) come from GT4Recomp
// (moesuito/gt4-staticrecomp, native/fov_adjust.hpp, docs/FOV-ADJUST.md, MIT), after the "FoV Adjustment" PCSX2 patch by
// Duchi/Vyerq and Blitznoz (facts only); the code here is our own.

#include "gt4/hooks.hpp"

#include "ps2/system.hpp"

#include <bit>
#include <cstdint>
#include <cstdio>
#include <cstdlib>

namespace gt4 {

namespace {

// PS2 button bits as the runtime keeps them (set = held).
constexpr std::uint16_t kL3 = 1u << 1, kR3 = 1u << 2, kUp = 1u << 4, kDown = 1u << 6;
constexpr int kStepsPerUnit = 128, kMinSteps = -64, kMaxSteps = 128;

std::uint64_t g_frame = ~0ull;

int next_steps(int steps, std::uint16_t held) {
    if (!(held & kR3)) return steps;
    if (held & kL3) return 0;
    const bool up = held & kUp, down = held & kDown;
    if (up == down) return steps;
    const int next = steps + (up ? 1 : -1);
    return next < kMinSteps ? kMinSteps : next > kMaxSteps ? kMaxSteps : next;
}

}

// 0x0037A1A8, `mtc1 at, f12` right after `lui at, 0x3F80`: at = k.
bool fov_zoom(ps2::Cpu &c) {
    const std::uint64_t frame = ps2::frame_count();
    if (frame != g_frame) {
        // PS2_FOV_LOG=1: when a race camera starts setting its projection, and every change of k.
        static const bool log = std::getenv("PS2_FOV_LOG") != nullptr;
        if (log && frame > g_frame + 2) std::fprintf(stderr, "[fov] frame %llu: race camera\n", static_cast<unsigned long long>(frame));
        g_frame = frame;
        const int now = ps2::g_gameplay.fov_steps.load(std::memory_order_relaxed);
        const int steps = next_steps(now, ps2::pad_buttons(0));
        if (steps != now) {
            if (log) std::fprintf(stderr, "[fov] frame %llu: k %.4f\n", static_cast<unsigned long long>(frame), 1.0 + steps / 128.0);
            ps2::g_gameplay.fov_steps.store(steps, std::memory_order_relaxed);
        }
    }
    const int steps = ps2::g_gameplay.fov_steps.load(std::memory_order_relaxed);
    if (steps == 0) return false;
    const float k = 1.0f + static_cast<float>(steps) / static_cast<float>(kStepsPerUnit);
    ps2::set32(c.r[1], std::bit_cast<std::uint32_t>(k));
    return false;
}

}
