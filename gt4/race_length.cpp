// Race length (#420), with three options of the launcher, all neutral by default: a lap multiplier, shorter long championships and 99 laps in Arcade.
//
// A race is described by its row in RACE, table 0x23 of the database (disc_tables.hpp): the laps in the byte at + 0x43 (0 in a race against the clock),
// the prize by place in six u16 from + 0x20 and the championship's in a seventh at + 0x2C, all in hundreds of credits. Everything that needs a race (the
// event's pages, the race itself, the payment) reads the row through one function, 0x004470E8 (a0 = the object, whose first bytes are the row, a1 = the
// row's code), and keeps it until it is asked for another one:
//
//     0x00447140  move a0, s0      ; the row is unpacked: s0 = the object, s1 = the code (the row's id in its low word)
//
// The hook there changes the laps, and the prizes in the same proportion, so a lap pays what it pays on the disc.
//
//   the multiplier                the events of GT Mode and the Special Condition Events, except those that are long already: the endurance races and the
//                                 two championships below
//   shorter long championships    1,000 Miles! (25, 95, 99 and 35 laps) and the Formula GT World Championship (15 races of 15 to 127): a fifth of the laps
//
// License tests, missions, the attract race and Arcade use other rows. A replay from a memory card reads the row too and keeps the disc's: the file has
// the number of laps of its race, which the game puts over the row's (0x003DD838 copies it to + 176 of the race's information, as it does with the laps
// chosen in Arcade), so a replay has the laps it was recorded with whatever the options say now.
//
// The options are read once, at start, so a championship, which cannot be saved halfway, has the same length from its first race to its last.
//
// Arcade's laps, and those of its two player battle, are sliders of the Options menu with `range [2] { digit {1} digit {50} }` in the layout
// projects/option/option.mproject, the only ones of the game with that range. The menus set a slider's range in 0x002DFA10 (a0 = the slider, a1 and a2 =
// the ends).

#include "gt4/hooks.hpp"

#include "ps2/memory.hpp"
#include "ps2/system.hpp"

#include <algorithm>
#include <cstdint>

namespace gt4 {

namespace {

constexpr std::uint32_t kLaps = 0x43, kPrizes = 0x20, kPlaces = 6, kSeriesPrize = 0x2C;
constexpr std::uint32_t kRaceProject = 0x006187A8; // 0 in a replay from a memory card, once its race is being set up
constexpr std::uint32_t kSetUpCall = 0x003BFD74, kInformationCall = 0x003BB490, kReplayCall = 0x003DD87C;
constexpr std::uint32_t kMaxLaps = 255, kMaxPrize = 0x7FFF; // the laps are a byte; the menus read a prize as a signed 16-bit number
constexpr std::uint32_t kShorter = 5;
constexpr std::uint32_t kLayoutRange = 0x002DFB9C, kArcadeLaps = 99;

struct Rows {
    std::uint32_t first, last;
    bool contains(std::uint32_t row) const { return row >= first && row <= last; }
};
constexpr Rows kEvents = {2804, 3300}, kSpecialConditions = {3383, 3448};
constexpr Rows kEndurance = {2958, 2973}, kFormulaGt = {2924, 2939}, kThousandMiles = {3016, 3020};

// Whether the row is read for a replay from a memory card. The frame of 0x004470E8 (32 bytes) has its return address at + 24, and the one of its caller
// 0x003BB478 is right above, with its own at + 8.
bool for_card_replay(std::uint32_t sp) {
    const std::uint32_t caller = ps2::ld32(sp + 24);
    if (caller == kSetUpCall) return ps2::ld32(kRaceProject) == 0;
    return caller == kInformationCall && ps2::ld32(sp + 40) == kReplayCall;
}

// Writes a prize again, `part` / `whole` of it.
void scale_prize(std::uint32_t at, std::uint32_t part, std::uint32_t whole) {
    ps2::st16(at, static_cast<std::uint16_t>(std::min((ps2::ld16(at) * part + whole / 2) / whole, kMaxPrize)));
}

}

// 0x00447140 `move a0, s0` (a race's row is unpacked): the laps and the prizes the options ask for.
bool race_length(ps2::Cpu &c) {
    event_rules(c.r[16].w[0], c.r[17].w[0]); // the same row, for #423
    const std::uint32_t times = static_cast<std::uint32_t>(ps2::g_gameplay.race_laps.load(std::memory_order_relaxed));
    const bool shorter = ps2::g_gameplay.short_series.load(std::memory_order_relaxed);
    if (times <= 1 && !shorter) return false;
    const std::uint32_t at = c.r[16].w[0], row = c.r[17].w[0], laps = ps2::ld8(at + kLaps);
    if (laps == 0 || for_card_replay(c.r[29].w[0])) return false;

    std::uint32_t part = 1, whole = 1;
    if (kFormulaGt.contains(row) || kThousandMiles.contains(row)) {
        if (shorter) whole = kShorter;
    } else if ((kEvents.contains(row) && !kEndurance.contains(row)) || kSpecialConditions.contains(row)) {
        part = times;
    }
    if (part == whole) return false;
    const std::uint32_t now = std::min((laps * part + whole / 2) / whole, kMaxLaps);
    ps2::st8(at + kLaps, static_cast<std::uint8_t>(now));
    for (std::uint32_t place = 0; place < kPlaces; ++place) scale_prize(at + kPrizes + 2 * place, now, laps);
    scale_prize(at + kSeriesPrize, part, whole); // the same in every race of the championship
    return false;
}

// 0x002DFA10 `addiu sp, sp, -32` (a slider's range is set): 1 to 50, set by the layout's reader, goes to 99.
bool arcade_laps(ps2::Cpu &c) {
    if (c.r[31].w[0] != kLayoutRange || c.r[5].w[0] != 1 || c.r[6].w[0] != 50 || !ps2::g_gameplay.arcade_laps.load(std::memory_order_relaxed)) return false;
    c.r[6].d[0] = kArcadeLaps;
    return false;
}

}
