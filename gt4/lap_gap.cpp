// The live gap to the best lap (#432), from the in-game menu's Display section: under the race time, how far ahead of (green, -) or behind (red, +) the
// best lap of this race the player is at the same point of the course. Nothing shows before a first whole lap.
//
// The measure. Each frame 0x0039ECD0 brings the times of the HUD up to date; the hook is where it stores the race's clock:
//
//     0x0039ED38  sw v0, 108(v1)   ; v0 = the race's clock in ms, s0 = the display, s6 = the car
//
//   car + 0x18    the car as it is driven: + 0x5A8 (f32) meters along the course, which start again at the line, + 0x5B0 (u8) the lap, 0 before the line
//   car + 0x1A4   laps done, + 0x1B0 the sum of their times in ms, + 0x1B4 each of them
//
// So the lap's time is the clock less that sum, and it is kept every 8 m of the course. A lap's own record becomes the reference when the game's time for it is
// the best so far. Any jump (a restart, a loaded state, the other car of a split screen) drops it all.
//
// The drawing. A time of the HUD is drawn by 0x003A43A8 (a0 = the piece: + 4 and + 6 its place, + 24 the color, + 32 its icon). For the race's
// time the hook at its entry makes the function return to that entry, where it is run once more with the piece moved, and once more returned from, with the
// piece as it was; at 0x003A4444 the digits are a string at sp, which the second run changes. The font is the game's, and there is no picture of our own.

#include "gt4/hooks.hpp"

#include "ps2/memory.hpp"
#include "ps2/system.hpp"

#include <algorithm>
#include <array>
#include <bit>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstdlib>

namespace gt4 {

namespace {

constexpr std::uint32_t kMode = 32, kReplay = 2, kClock = 5624;                           // of RaceDisplay; the last is the race's time
constexpr std::uint32_t kDriven = 0x18, kLapsDone = 0x1A4, kLapsSum = 0x1B0;              // of a car
constexpr std::uint32_t kAlong = 0x5A8, kLap = 0x5B0;                                     // of the car as it is driven
constexpr std::uint32_t kY = 6, kColor = 24, kIcon = 32;                     // of a time of the HUD
constexpr std::uint32_t kDrawTime = 0x003A43A8, kAhead = 0x8050DC50, kBehind = 0x805060F0; // A B G R
constexpr float kStep = 8.0f;                                                             // meters
constexpr int kBelow = 26, kHoldMs = 3000, kJumpMs = 1000;

// The time of a lap at each step of the course, in ms.
struct Trace {
    std::array<float, 4096> at;
    std::uint32_t count = 0;
};

// Emulation thread only.
Trace g_lap, g_best;
bool g_whole = false; // the lap was followed from the line
std::uint32_t g_car = 0, g_done = 0, g_sum = 0, g_best_ms = 0;
std::int32_t g_clock = 0, g_hold_until = 0, g_hold = 0;
float g_along = 0, g_time = 0;

std::uint32_t g_display = 0; // the one to draw on, 0 when there is nothing to show
std::int32_t g_shown = 0;
bool g_exact = false;

std::uint32_t g_pass = 0, g_return = 0;
std::array<std::uint32_t, 4> g_piece;

void start_lap() {
    g_lap.count = 0;
    g_whole = false;
    g_along = g_time = 0;
}

void follow(float along, float time) {
    if (g_lap.count == 0) {
        if (along > 100.0f) return; // not at the line yet, or a lap joined halfway
        g_whole = true;
        g_lap.at[g_lap.count++] = time;
        g_along = along, g_time = time;
        return;
    }
    if (along <= g_along) return; // backwards, or still
    for (; g_lap.count < g_lap.at.size(); ++g_lap.count) {
        const float next = kStep * static_cast<float>(g_lap.count);
        if (next > along) break;
        g_lap.at[g_lap.count] = g_time + (time - g_time) * std::max(0.0f, next - g_along) / (along - g_along);
    }
    g_along = along, g_time = time;
}

}

// 0x0039ED38 `sw v0, 108(v1)`.
bool lap_gap(ps2::Cpu &c) {
    g_display = 0;
    if (!ps2::g_gameplay.lap_gap.load(std::memory_order_relaxed)) [[likely]] {
        g_car = 0;
        return false;
    }
    const std::uint32_t display = c.r[16].w[0], car = c.r[22].w[0], driven = ps2::ld32(car + kDriven);
    const std::int32_t clock = c.r[2].sw[0];
    const std::uint32_t done = ps2::ld32(car + kLapsDone), sum = ps2::ld32(car + kLapsSum);
    if (car != g_car || done < g_done || done > g_done + 1 || clock < g_clock || clock > g_clock + kJumpMs) {
        start_lap();
        g_best.count = g_best_ms = 0;
        g_hold_until = 0;
    } else if (done != g_done) {
        const std::uint32_t time = sum - g_sum;
        if (g_best_ms != 0) g_hold = static_cast<std::int32_t>(time - g_best_ms), g_hold_until = clock + kHoldMs;
        if (g_whole && (g_best_ms == 0 || time < g_best_ms)) g_best = g_lap, g_best_ms = time;
        start_lap();
    }
    g_car = car, g_done = done, g_sum = sum, g_clock = clock;
    if (ps2::ld32(display + kMode) >= kReplay || ps2::ld8(driven + kLap) == 0) return false;

    const float along = std::bit_cast<float>(ps2::ld32(driven + kAlong));
    const float time = static_cast<float>(clock) - static_cast<float>(sum);
    if (!(along >= 0.0f && along < kStep * static_cast<float>(g_lap.at.size() - 1))) return false;
    follow(along, time);

    if (clock < g_hold_until) {
        g_display = display, g_shown = g_hold, g_exact = true;
        return false;
    }
    const std::uint32_t step = static_cast<std::uint32_t>(along / kStep);
    if (g_lap.count == 0 || step + 1 >= g_best.count) return false;
    const float there = std::lerp(g_best.at[step], g_best.at[step + 1], along / kStep - static_cast<float>(step));
    g_display = display, g_shown = static_cast<std::int32_t>(std::lround(time - there)), g_exact = false;
    return false;
}

// 0x003A43A8 `addiu sp, sp, -112`: a time of the HUD is drawn, a0 = the piece.
bool lap_gap_draw(ps2::Cpu &c) {
    if (g_display == 0 && g_pass == 0) [[likely]]
        return false;
    const std::uint32_t piece = g_pass == 0 ? c.r[4].w[0] : g_piece[0];
    if (g_pass == 0) {
        if (piece != g_display + kClock) return false;
        g_pass = 1, g_piece[0] = piece, g_return = c.r[31].w[0];
        ps2::set32(c.r[31], kDrawTime);
        return false;
    }
    if (g_pass == 1) {
        g_pass = 2;
        g_piece[1] = ps2::ld16(piece + kY), g_piece[2] = ps2::ld32(piece + kColor), g_piece[3] = ps2::ld32(piece + kIcon);
        ps2::st16(piece + kY, static_cast<std::uint16_t>(g_piece[1] + kBelow));
        ps2::st32(piece + kColor, g_shown < 0 ? kAhead : kBehind);
        ps2::st32(piece + kIcon, 0);
        ps2::set32(c.r[4], piece);
        ps2::set32(c.r[31], kDrawTime);
        return false;
    }
    g_pass = 0;
    ps2::st16(piece + kY, static_cast<std::uint16_t>(g_piece[1]));
    ps2::st32(piece + kColor, g_piece[2]);
    ps2::st32(piece + kIcon, g_piece[3]);
    ps2::set32(c.r[31], g_return);
    c.pc = g_return;
    return true;
}

// 0x003A4444 `lui at, 0x3F80`: the digits are at sp.
bool lap_gap_text(ps2::Cpu &c) {
    if (g_pass != 2) [[likely]]
        return false;
    char text[16];
    const int ms = std::min(std::abs(g_shown), 599999);
    const int size = g_exact ? std::snprintf(text, sizeof text, "%c%d.%03d", g_shown < 0 ? '-' : '+', ms / 1000, ms % 1000)
                             : std::snprintf(text, sizeof text, "%c%d.%02d", g_shown < 0 ? '-' : '+', ms / 1000, ms % 1000 / 10);
    for (int i = 0; i <= size; ++i) ps2::st8(c.r[29].w[0] + static_cast<std::uint32_t>(i), static_cast<std::uint8_t>(text[i]));
    return false;
}

}
