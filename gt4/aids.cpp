// Driving aids set once for every car (#421): the ASM and TCS rows of the in-game menu's Driving section, in GT Mode's races.
//
// A car's record has three settings sheets, and a race start copies the one in use into the race's entry of that car, at + 32. The race then unpacks the
// copy for the physics, and a replay, watched or saved, takes it from the same entry:
//
//     0x0034D804  addiu t1, v0, -2488   ; just before the call that unpacks it: s1 = the entry, s2 = the race, s3 = the car's place in the race's list
//
// The hook there writes the levels the options ask for into the entry's copy, so the car's record, its settings pages and the save keep the player's. The
// levels are bytes of the sheet, 0 for an aid that is off, which is also what GT4's own Driving Aids page stores.
//
// Left alone: the other cars, replays and the scene behind a race's page (they are not mode 0; a replay's entry has the levels of its race), license tests
// and missions (rows of RACE from kFirstTest on), and Arcade (rows before kFirstEvent), whose Driving Options page already has one choice for every car.

#include "gt4/achievements/disc_tables.hpp"
#include "gt4/hooks.hpp"

#include "ps2/memory.hpp"
#include "ps2/system.hpp"

#include <algorithm>
#include <cstdint>

namespace gt4 {

namespace {

constexpr std::uint32_t kRace = 0x00621CB4, kRaceRow = 0x68;
constexpr std::uint32_t kFirstEvent = 2804, kFirstTest = 3458; // am_sunday_0001, license B-1
constexpr std::uint32_t kMode = 0xCBDC;                        // of the race: 0 driven, 2 a replay, 4 the scene behind its page
constexpr std::uint32_t kSheet = 32;                           // of the entry

// A level of the sheet and where its part's row has the factory one.
struct Level {
    std::uint32_t at, factory;
};
constexpr std::uint32_t kAsmTable = 0x04, kAsmPart = 224, kTcsTable = 0x05, kTcsPart = 232; // ASCC and TCSC: the part's row is a u32 of the sheet
constexpr Level kOversteer[] = {{343, 7}, {344, 13}}, kUndersteer[] = {{345, 18}, {346, 24}}, kTcs[] = {{342, 9}};

template <std::size_t N>
void set(std::uint32_t sheet, const Level (&levels)[N], std::uint32_t table, std::uint32_t part, ps2::Aid aid) {
    if (aid == ps2::Aid::car) return;
    if (aid == ps2::Aid::off) {
        for (const Level &level : levels) ps2::st8(sheet + level.at, 0);
        return;
    }
    if (ps2::ld8(sheet + levels[0].at) != 0) return; // on already, at the level the player gave it
    const auto ids = achievements::table_ids(table);
    const auto id = std::find(ids.begin(), ids.end(), ps2::ld32(sheet + part));
    if (id == ids.end()) return;
    const auto row = achievements::table_row(table, static_cast<std::uint32_t>(id - ids.begin()));
    for (const Level &level : levels)
        if (level.factory < row.size()) ps2::st8(sheet + level.at, row[level.factory]);
}

}

// 0x0034D804 `addiu t1, v0, -2488` (a car of the race is about to be set up).
bool driving_aids(ps2::Cpu &c) {
    const ps2::Aid oversteer = ps2::g_gameplay.asm_oversteer.load(std::memory_order_relaxed);
    const ps2::Aid understeer = ps2::g_gameplay.asm_understeer.load(std::memory_order_relaxed);
    const ps2::Aid tcs = ps2::g_gameplay.tcs.load(std::memory_order_relaxed);
    if (oversteer == ps2::Aid::car && understeer == ps2::Aid::car && tcs == ps2::Aid::car) return false;
    if (c.r[19].w[0] != 0 || ps2::ld8(c.r[18].w[0] + kMode) != 0) return false;
    const std::uint32_t row = ps2::ld32(ps2::ld32(kRace) + kRaceRow);
    if (row < kFirstEvent || row >= kFirstTest) return false;

    const std::uint32_t sheet = c.r[17].w[0] + kSheet;
    set(sheet, kOversteer, kAsmTable, kAsmPart, oversteer);
    set(sheet, kUndersteer, kAsmTable, kAsmPart, understeer);
    set(sheet, kTcs, kTcsTable, kTcsPart, tcs);
    return false;
}

}
