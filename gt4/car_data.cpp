// Real car data (#419), with the launcher's switch of that name (off by default, as on a PS2).
//
// The weight or the front share of the weight of a few cars is wrong on the disc. Both are in a car's row of CHASSIS, table 6 of the database
// (disc_tables.hpp): the weight in kg at + 6, again at + 12 (0 for cars whose dimensions the game hides), the front share in % at + 28. Every read of a row
// goes through 0x004492D8, which leaves the unpacked row in the caller's buffer and a copy in the table's cache:
//
//     0x004493CC  ld s0, 0(sp)      ; v0 = the row's size, 0 when there is none; s2 = the table's object, s6 = the row's id, s3 = the caller's buffer
//
// The hook there changes the caller's copy, after the cache has its own, so the cache and the table keep the disc's numbers. The menus read the row too,
// so they show the weight the car drives with.
//
// Three kinds of race keep the disc's numbers, because they play back or compare with inputs recorded with them:
//
//   license tests and missions    the race's row in RACE (table 0x23) is one of the last 119, from kFirstTest on
//   a replay from a memory card   the only race with no race project, the object at [0x006187A8]
//
// The race's parameters are at [0x00621CB4]: its RACE row's id at + 0x68, and at + 0x70 the course, 0 in the menus that have such an object.
// The setting is read once, at start, so a race and the replay watched right after it always have the same cars.
//
// A value is here only with a published figure for the real car (#419 has the sources), and only when the row still has the disc's number.

#include "gt4/achievements/disc_tables.hpp"
#include "gt4/hooks.hpp"

#include "ps2/memory.hpp"
#include "ps2/system.hpp"

#include <cstdint>

namespace gt4 {

namespace {

constexpr std::uint32_t kChassis = 0x06, kRows = 0x134;
constexpr std::uint32_t kWeight = 6, kWeightShown = 12, kFront = 28, kRowSize = 37;
constexpr std::uint32_t kRace = 0x00621CB4, kRaceRow = 0x68, kRaceCourse = 0x70, kRaceProject = 0x006187A8;
constexpr std::uint32_t kFirstTest = 3458; // usl0b0001, license B-1

struct Correction {
    std::uint32_t row;
    std::uint16_t disc_kg, kg;
    std::uint8_t disc_front, front;
};

// clang-format off: one car per row
constexpr Correction kCorrections[] = {
    {1431, 1050, 1278, 52, 52}, // Ford Focus RS '02
    {1445,  940,  940, 60, 53}, // Toyota Corolla Levin GT-Apex (AE86) '83
    {1464, 1510, 1510, 60, 53}, // Toyota Supra RZ '97
    {1848, 1270, 1417, 58, 59}, // Chrysler PT Cruiser '00
    {1894, 1450, 1450, 60, 51}, // Toyota Supra SZ-R '97
    {2004, 1250, 1250, 60, 56}, // Nissan 240SX '96
    {2035, 1525, 1525, 55, 51}, // BMW 330i '05
    {2103, 1890, 1376, 65, 65}, // Volvo 240 GLT Estate '88
    {2171,  940,  940, 60, 53}, // Toyota Sprinter Trueno GT-Apex (AE86) '83
    {2318, 1768, 1768, 47, 49}, // Mercedes-Benz SLR McLaren '03
    {2364, 1280, 1280, 55, 50}, // Mazda Savanna RX-7 GT-Limited (FC) '85
    {2365, 1250, 1250, 55, 50}, // Mazda Savanna RX-7 GT-X (FC) '90
    {2366, 1200, 1200, 55, 50}, // Mazda Savanna RX-7 Infini III (FC) '90
};
// clang-format on

bool in_ram(std::uint32_t at) { return at >= 0x100000 && at < ps2::kRamSize - 0x100; }

// Whether what is on screen, or being set up, takes the corrected numbers.
bool applies() {
    const std::uint32_t race = ps2::ld32(kRace);
    if (!in_ram(race) || ps2::ld32(race + kRaceCourse) == 0) return true; // a menu
    return ps2::ld32(kRaceProject) != 0 && ps2::ld32(race + kRaceRow) < kFirstTest;
}

}

// 0x004493CC `ld s0, 0(sp)` (a table's row is in the caller's buffer): the corrected numbers for the cars above.
bool car_data(ps2::Cpu &c) {
    if (!ps2::g_gameplay.car_data.load(std::memory_order_relaxed)) return false;
    if (c.r[2].w[0] != kRowSize || c.r[18].w[0] != ps2::ld32(achievements::kDatabase + kRows + 4 * kChassis)) return false;
    const std::uint32_t row = c.r[22].w[0], at = c.r[19].w[0];
    for (const Correction &car : kCorrections) {
        if (car.row != row) continue;
        if (ps2::ld16(at + kWeight) != car.disc_kg || ps2::ld8(at + kFront) != car.disc_front || !applies()) return false;
        ps2::st16(at + kWeight, car.kg);
        if (ps2::ld16(at + kWeightShown) != 0) ps2::st16(at + kWeightShown, car.kg);
        ps2::st8(at + kFront, car.front);
        return false;
    }
    return false;
}

}
