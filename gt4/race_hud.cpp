// The race HUD piece by piece (#422), from the in-game menu's Display section: the dials of either kind in every view, and the dials, the position, the laps
// and the times each shown or not. GT4's own Race HUD and Race map options (game_options.cpp) stay as they are: these rows only take away from what those
// show, and nothing of them goes into the save.
//
// Dials. GT4 has the round dials, for the views from the car, and a small panel with digits, for the chase camera. 0x0039CE60 turns the view into the kind
// (RaceDisplay + 36: 0 the round ones, 1 the digits), and each time the display is rebuilt 0x0039EC40 hands it to
//
//     0x003A1638  addiu sp, sp, -32   ; a0 = the display, a1 = the kind
//
// The hook at that entry changes a1 alone, so the game still knows its own choice and Standard brings it back. What 0x003A1970 decides after it stays:
// a car or a split screen with a panel of its own keeps it. A display is rebuilt when its byte + 49 is set, as the game does when the view changes.
//
// Items. The flags drawn are at the display + 88, which the game copies from + 92 when the display enters a driving mode (0 or 1 at + 32); a replay has
// flags of its own (+ 96) and is left alone. Each frame, before the HUD draws, + 88 gets + 92 without the hidden items.

#include "gt4/hooks.hpp"

#include "ps2/memory.hpp"
#include "ps2/system.hpp"

#include <cstdint>

namespace gt4 {

namespace {

constexpr std::uint32_t kMode = 32, kRefresh = 49, kDrawn = 88, kDriving = 92; // of RaceDisplay
constexpr std::uint32_t kReplay = 2;                                           // the first mode that is not driving
constexpr std::uint32_t kMeter = 0x8, kTimes = 0x10, kLaps = 0x20, kPosition = 0x40;
constexpr std::uint32_t kRound = 0, kDigits = 1;

// Emulation thread only.
ps2::Dials g_dials = ps2::Dials::view;
std::uint64_t g_frame = 0, g_rebuild_until = 0;
bool g_dials_used = false, g_items_used = false;

// A new choice, or a jump in the frame count (a loaded state has the dials of when it was saved), rebuilds the display. For two frames: a split screen has
// two displays.
void rebuild_dials(std::uint32_t display, ps2::Dials dials) {
    const std::uint64_t frame = ps2::frame_count();
    g_dials_used |= dials != ps2::Dials::view;
    if (!g_dials_used) [[likely]]
        return;
    if (dials != g_dials || frame < g_frame || frame > g_frame + 2) g_rebuild_until = frame + 2;
    g_dials = dials;
    g_frame = frame;
    if (frame <= g_rebuild_until) ps2::st8(display + kRefresh, 1);
}

}

void hud_items(std::uint32_t display) {
    const auto &options = ps2::g_gameplay;
    const ps2::Dials dials = options.dials.load(std::memory_order_relaxed);
    rebuild_dials(display, dials);

    std::uint32_t hidden = dials == ps2::Dials::off ? kMeter : 0;
    if (!options.hud_position.load(std::memory_order_relaxed)) hidden |= kPosition;
    if (!options.hud_laps.load(std::memory_order_relaxed)) hidden |= kLaps;
    if (!options.hud_times.load(std::memory_order_relaxed)) hidden |= kTimes;
    g_items_used |= hidden != 0;
    if (!g_items_used || ps2::ld32(display + kMode) >= kReplay) return;
    ps2::st32(display + kDrawn, ps2::ld32(display + kDriving) & ~hidden);
}

// 0x003A1638 `addiu sp, sp, -32` (the display is rebuilt): a1 = the kind of dials asked for.
bool hud_dials(ps2::Cpu &c) {
    const ps2::Dials dials = ps2::g_gameplay.dials.load(std::memory_order_relaxed);
    if (dials != ps2::Dials::analog && dials != ps2::Dials::digital) return false;
    if (c.r[5].w[0] > kDigits || ps2::ld32(c.r[4].w[0] + kMode) >= kReplay) return false;
    ps2::set32(c.r[5], dials == ps2::Dials::digital ? kDigits : kRound);
    return false;
}

}
