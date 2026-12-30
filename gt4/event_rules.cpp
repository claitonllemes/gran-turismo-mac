// Event rules (#423), with two options of the launcher, off by default: classic events up to 1979, and no car rules in a single race that was already won.
//
// Which car an event takes is decided by the menus' script, not by the game's code: `getViolatedRegulatoin` in projects/gtmode/gtmode.adc compares the car
// with the race's row in RACE (table 0x23) through one getter per rule, and the event's page writes its rules from the same getters. So a rule changed in
// the row as it is read changes the check, the page and the list of allowed cars together. The rows are read in one place, where race_length.cpp has its
// hook (0x00447140); it calls event_rules() below. The rules, by offset in the row, all 0 (the list: all ones) when there is none:
//
//   + 0x08  u64  the list of allowed cars, a row of ALLOW_ENTRY (60 cars at most)
//   + 0x38  u16  oldest and, at + 0x3A, newest model year
//   + 0x46  u8   drivetrain;  + 0x48 aspiration;  + 0x49 kind of car (road, race, open)
//   + 0x92  u8   least power / 10;  + 0x93 least price;  + 0x94 most weight / 10;  + 0x95 most length;  + 0x96 country
//
// The license (+ 0x45) and the tires (+ 0x4A) are not rules about the car and stay.
//
// The second option leaves out the championships, which give their prize car again on every win. A single race loses its rules while both its best result
// and the one that counts for the event's car are 1st. The game keeps the second apart because it offers to clear it, in an event with every race won, to
// win the car again: the rules are then back until the race is won with them. The script checks the car only when the event is opened, so a car that is on
// the event's page when its wins are cleared can still run the races until the player leaves the page. Completion cannot improve. A result that the save
// editor wrote (#376) does not count. What such a race could still earn is an achievement for how a race is won (in a car of less than 100 PS, for one):
// car_rules_skipped() tells achievements/hooks.cpp about it, until the game is closed because of that page.

#include "gt4/achievements/disc_tables.hpp"
#include "gt4/achievements/edits.hpp"
#include "gt4/car_care.hpp"
#include "gt4/hooks.hpp"

#include "ps2/memory.hpp"
#include "ps2/system.hpp"

#include <algorithm>
#include <bitset>
#include <cstdint>

namespace gt4 {

namespace {

constexpr std::uint32_t kAllowed = 0x08, kOldest = 0x38, kNewest = 0x3A;
constexpr std::uint32_t kByteRules[] = {0x46, 0x48, 0x49, 0x92, 0x93, 0x94, 0x95, 0x96};
constexpr std::uint64_t kNoList = ~std::uint64_t{0};
constexpr std::uint32_t kClassicEnds = 1970, kClassicEndsLater = 1979;

// The rows of the events, one after the other in RACE; the Special Condition Events are further on and have no car rules. A race's unit in the career is
// its row's place in the table: 16 for the first event, am_sunday_0001.
constexpr std::uint32_t kFirstEvent = 2804, kLastEvent = 3300, kFirstUnit = 16;
constexpr std::uint32_t kLastRace = 3448; // the last Special Condition Event
constexpr std::uint32_t kCareer = 0x00622F4C, kUnits = 0x13E2C, kKey = 0x13DFC;

bool classic(std::uint32_t row) { return (row >= 2862 && row <= 2867) || (row >= 3004 && row <= 3009); } // World Classics, Europe Classic Car League

// Which rows are single races. A label ends in four digits, the championship and the race, and the first two are 00 in a single race.
using Singles = std::bitset<kLastEvent - kFirstEvent + 1>;
Singles read_singles() {
    Singles out;
    for (const auto &[label, row] : achievements::table_labels(achievements::kRace))
        if (row >= kFirstEvent && row <= kLastEvent && label.size() > 4) out[row - kFirstEvent] = label.compare(label.size() - 4, 2, "00") == 0;
    return out;
}

// Whether the row is a single race won in the game. Its unit has its best result, a place from 0, in bits 4 to 7, and in bits 12 to 15 the one that counts
// for the event's car, 15 once cleared.
bool won(std::uint32_t row) {
    static const Singles singles = read_singles();
    static const achievements::Edits edits = achievements::load_edits(ps2::g_options.save_edits_path);
    if (!singles[row - kFirstEvent]) return false;
    const std::uint32_t unit = row - kFirstEvent + kFirstUnit, career = ps2::ld32(kCareer);
    if ((ps2::ld32(career + kUnits + 4 * unit) & 0xF0F0) != 0) return false;
    const std::uint32_t key = ps2::ld32(career + kKey);
    return std::ranges::none_of(edits.results, [&](const achievements::Edit &e) { return e.career == key && e.unit == unit && e.now == 0; });
}

// Takes the car rules off the row; false when it has none.
bool skip(std::uint32_t at) {
    bool any = ps2::ld64(at + kAllowed) != kNoList || ps2::ld32(at + kOldest) != 0;
    for (const std::uint32_t rule : kByteRules) any |= ps2::ld8(at + rule) != 0;
    if (!any) return false;
    ps2::st64(at + kAllowed, kNoList);
    ps2::st32(at + kOldest, 0);
    for (const std::uint32_t rule : kByteRules) ps2::st8(at + rule, 0);
    return true;
}

std::bitset<kLastEvent - kFirstEvent + 1> g_skipped; // the rows that lost their rules since the start

}

void event_rules(std::uint32_t at, std::uint32_t row) {
    if (row < kFirstEvent || row > kLastRace) return;
    car_care::check_needs();
    if (row > kLastEvent) return;
    if (ps2::g_gameplay.classics_1979.load(std::memory_order_relaxed) && classic(row) && ps2::ld16(at + kNewest) == kClassicEnds) {
        ps2::st16(at + kNewest, kClassicEndsLater);
    }
    if (ps2::g_gameplay.won_any_car.load(std::memory_order_relaxed) && won(row) && skip(at)) g_skipped[row - kFirstEvent] = true;
}

bool car_rules_skipped(std::uint32_t row) { return row >= kFirstEvent && row <= kLastEvent && g_skipped[row - kFirstEvent]; }

}
