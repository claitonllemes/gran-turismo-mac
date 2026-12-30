#pragma once

// Which achievements the career earns (#390): the catalogue's conditions on the career the running game holds in its memory. Only reads: nothing here
// writes to the game's memory. Addresses and offsets are in docs/game-notes.md, "The career in memory and the diary".

#include "gt4/achievements/catalogue.hpp"
#include "gt4/achievements/edits.hpp"

#include <cstdint>
#include <unordered_map>
#include <unordered_set>
#include <vector>

namespace gt4::achievements {

inline constexpr std::uint32_t kCareer = 0x00622F4C; // pointer to the career
inline constexpr std::uint32_t kDiary = 0x568;       // the diary's object in it
inline constexpr std::uint32_t kGarage = 0xBC38;     // 1,000 places of 32 bytes
inline constexpr std::uint32_t kDriven = 0x13938;    // the record of the car being driven
inline constexpr std::uint32_t kDrivenPlace = 0x13DF8;
inline constexpr std::uint32_t kPartsInRecord = 0x494; // 96 bits: the parts the car has, those it came with included
inline constexpr std::uint32_t kNoSeries = 14;         // the diary's place in a championship, for a race that ends none

// Whether a career is in memory: before the game builds it, or in a state from then, there is none to read.
bool career_in_memory();

// The power in a garage place, in PS; 0 for a car that hides it.
float garage_ps(std::uint32_t place_address);

// A race that just ended, for what only that moment tells.
struct Race {
    std::uint32_t id = 0;             // the race's row id in RACE
    std::uint32_t place = 15;         // from 0
    std::uint32_t series = kNoSeries; // the place in the championship that this race ended, from 0
    bool player = false;              // driven in A-spec from start to end
    bool series_player = false;       // and so was every race of the championship
    float ps = 0;                     // the car's power as it started, 0 when not known
    bool stock = false;               // the car has only the parts it came with
    std::uint32_t start = 0;          // the player's place on the grid, from 0
    std::uint32_t cars = 0;           // on the grid
    std::uint32_t points = 0;         // the A-spec points the game gives the win, 0 to 200
};

// A speed just reached from a standstill, with the player at the wheel, in a Power & Speed test (sprint.hpp).
struct Sprint {
    float kmh = 0, seconds = 0;
};

// What just happened, for the conditions that only that moment tells.
struct Moment {
    const Race *race = nullptr;
    const Sprint *sprint = nullptr;
};

// Which of the career's results count: all, or without what the launcher's save editor gave and the player did not do in the game since (#376).
enum class Results { All, Played };

// A car in the garage.
struct Car {
    std::uint32_t id, paint;
    float ps;
};

class Evaluator {
public:
    explicit Evaluator(Catalogue catalogue) : catalogue_(std::move(catalogue)) {}

    const Catalogue &catalogue() const { return catalogue_; }

    // Turns the catalogue's labels into places in the save, the first time the disc's tables are in memory. False while they are not.
    bool resolve();

    // How far an achievement is, up to its target; a fact is 0 or 1. Needs resolve(). Always 0 for
    // `achievements-earned`, which update() (kept.hpp) counts in the list.
    std::uint32_t progress(const Achievement &a, const Moment &now = {}, Results results = Results::All) const;
    bool earned(const Achievement &a, const Moment &now = {}) const { return progress(a, now) >= a.target; }

    // What the save editor changed, in any career; read_edits() then finds what still comes from it in the career in memory. The diary says what the player
    // did in the game: a day of the same race, license test or mission, with a result as good, or one that got the same car in the same paint.
    void set_edits(Edits edits) { edits_ = std::move(edits); }
    void read_edits();

    // The place of a race in its championship, from 1; 0 when it is in none.
    std::uint32_t series_race(std::uint32_t race_id) const;

    // What the game's completion counts: every race of every event, a championship's own result, and every mission.
    std::uint32_t completion_total() const { return static_cast<std::uint32_t>(completion_.size()); }

    // Labels of the catalogue that the disc does not have; empty on the disc the catalogue was made for.
    const std::vector<std::string> &missing() const { return missing_; }

private:
    struct Event {
        std::vector<std::uint16_t> races; // units
        int championship = -1;            // its own unit
    };
    // A car the game gives when so many of these units have a result as good.
    struct Prize {
        std::uint32_t car, worst;
        std::size_t needed;
        std::vector<std::uint16_t> units;
    };
    std::uint32_t result(std::uint16_t unit, Results results) const;
    bool earned(const Prize &prize, Results results) const;
    std::uint32_t count_first(const std::vector<std::uint16_t> &units, Results results) const;
    bool won(const Event &e, Results results) const;
    bool win(const Condition &when, const Race &race) const;
    bool same_gift(const Gift &gift, std::uint32_t car, std::uint32_t paint) const;
    std::vector<Car> garage(Results results) const;

    Catalogue catalogue_;
    bool resolved_ = false;
    std::vector<std::string> missing_;
    std::vector<std::vector<Event>> events_;                 // by set
    std::vector<std::vector<std::vector<std::uint32_t>>> cars_; // by set, by member: car ids
    std::vector<std::uint16_t> licenses_, coffee_, missions_, completion_;
    std::unordered_map<std::uint32_t, std::uint16_t> unit_of_; // race id to unit
    std::unordered_map<std::uint32_t, std::uint16_t> year_of_; // car id to year
    std::unordered_set<std::uint32_t> hidden_paint_;           // the models with a paint that no shop shows
    Edits edits_;
    std::vector<Gift> gifts_;                    // the cars of this career that only the editor gave
    std::vector<Prize> prizes_;                  // by what earns them
    std::unordered_set<std::uint32_t> unearned_; // the models that the game gave only for wins of the editor
    std::unordered_map<std::uint16_t, std::uint32_t> played_; // the units the editor changed: the best result the player has without it
};

}
