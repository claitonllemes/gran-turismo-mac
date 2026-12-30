#pragma once

// The achievements' catalogue as the game reads it (#390): `catalogue.txt`, compiled in. The format and the condition kinds are in README.md, beside this
// file; `launcher/src/achievements.rs` reads the same text, and its tests check every line of it.

#include <cstdint>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

namespace gt4::achievements {

enum class Level { Bronze, Silver, Gold, Legendary };

enum class Of { Events, Missions, Cars };

struct Set {
    std::string_view id;
    Of of;
    std::vector<std::string_view> members; // its own, then those of the sets it includes
};

enum class Kind {
    EventsWon,
    LicenseMedals,
    CoffeeBreaks,
    MissionsCompleted,
    MissionSets,
    ASpecKm,
    GamePercent,
    CourseTestsOneCar,
    CarDecades,
    CarsOwned,
    CarModels,
    UsedCarBought,
    Win,
    TopSpeed,
    CarPower,
    Acceleration,
    AchievementsEarned,
};

struct Condition {
    Kind kind;
    int set = -1;                                                  // index in Catalogue::sets
    std::uint32_t medal = 0;                                       // the race unit's result: 9 gold, 10 silver, 11 bronze
    std::uint32_t from = 0, to = 0;                                // decades
    std::optional<std::uint32_t> paint;                            // cars-owned
    bool championship = false;                                     // of=championship, else of=race
    bool player = false, first_car = false, stock = false;         // driver=player, car=first, parts=none
    bool started_last = false;                                     // start=last
    bool unknown = false;                                          // a number still written `?`: never true
    std::optional<float> ps_below, year_before, km_over;           // win
    std::optional<float> dirt_from, oil_km_over, points_from;      // win
    std::optional<float> kmh_over, ps_over, to_kmh, seconds_below; // top-speed, car-power, acceleration
};

struct Achievement {
    std::string_view id;
    Level level;
    std::string_view en, pt;         // the name
    std::string_view en_how, pt_how; // how to earn it
    Condition when;
    std::uint32_t target; // 1 for a fact
};

struct Catalogue {
    std::vector<Achievement> achievements;
    std::vector<Set> sets;
};

// The text compiled in.
std::string_view catalogue_text();

// Reads a catalogue; its strings point into `text`. On a mistake, `error` says where and the catalogue is empty.
Catalogue parse(std::string_view text, std::string &error);

}
