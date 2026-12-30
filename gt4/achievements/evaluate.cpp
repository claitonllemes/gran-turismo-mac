#include "gt4/achievements/evaluate.hpp"

#include "gt4/achievements/disc_tables.hpp"
#include "gt4/achievements/prizes.hpp"
#include "ps2/memory.hpp"

#include <algorithm>
#include <bit>
#include <charconv>
#include <cstdio>
#include <set>

namespace gt4::achievements {

namespace {

constexpr std::uint32_t kUnits = 0x13E2C, kUnitCount = 768;
constexpr std::uint32_t kASpecMeters = 0x3B8;
constexpr std::uint32_t kKey = 0x13DFC;        // the save's key
constexpr std::uint32_t kVtable = 0x00687E50;  // the career's class
constexpr std::uint32_t kDays = 2922;                            // the diary's size: past it, the oldest days are lost
constexpr std::uint32_t kPlaces = 1000;                          // the garage's
constexpr std::uint32_t kMachineTests = 0x26650, kTable = 0x238; // 400 m, 1,000 m, top speed, Las Vegas 400 m
constexpr std::uint32_t kEntries = 10, kEntry = 48;
constexpr std::uint32_t kNoTime = 359999999;
constexpr std::uint32_t kPassed = 12; // a license result: 9 gold, 10 silver, 11 bronze, 12 passed

std::uint32_t career() { return ps2::ld32(kCareer); }

// A race unit's best result, 15 when it was never run: a place from 0, or a license's medal.
std::uint32_t best_result(std::uint32_t unit) {
    const std::uint32_t v = ps2::ld32(career() + kUnits + 4 * unit);
    return (v & 15) ? (v >> 4) & 15 : 15;
}

struct Day {
    std::uint8_t kind, a, b;
    std::uint32_t id;
};

std::uint32_t day_count() { return std::min(ps2::ld32(career() + kDiary + 8), kDays); }

Day day(std::uint32_t i) {
    const std::uint32_t at = career() + kDiary + 0x18 + 16 * i;
    return {ps2::ld8(at), ps2::ld8(at + 1), ps2::ld8(at + 2), ps2::ld32(at + 8)};
}

constexpr std::uint8_t kCarGot = 1, kUsed = 2, kPresent = 4; // a day's kind, and how the car was got
constexpr std::uint8_t kRaceRun = 3, kMissionRun = 5; // and 4, a license test: days with a result

// The car of the oldest "car got" day; 0 when there is none or the diary may have lost it.
std::uint32_t first_car() {
    const std::uint32_t n = day_count();
    for (std::uint32_t i = 0; n < kDays && i < n; ++i)
        if (const Day d = day(i); d.kind == kCarGot) return d.id;
    return 0;
}

std::uint32_t entry(std::uint32_t test, std::uint32_t i) { return career() + kMachineTests + kTable * test + 8 + kEntry * i; }

// The most Test Course tests (400 m, 1,000 m, top speed) that one car has in the rankings.
std::uint32_t tests_of_one_car() {
    std::unordered_map<std::uint64_t, std::uint32_t> tests;
    for (std::uint32_t t = 0; t < 3; ++t)
        for (std::uint32_t i = 0; i < kEntries; ++i) {
            const std::uint32_t at = entry(t, i), value = ps2::ld32(at);
            if (ps2::ld64(at + 8) != ~std::uint64_t{0} && value != 0 && value != kNoTime) tests[ps2::ld64(at + 8)] |= 1u << t;
        }
    std::uint32_t most = 0;
    for (const auto &[car, bits] : tests) most = std::max<std::uint32_t>(most, std::popcount(bits));
    return most;
}

float top_kmh() {
    float best = 0;
    for (std::uint32_t i = 0; i < kEntries; ++i)
        if (const std::uint32_t at = entry(2, i); ps2::ld64(at + 8) != ~std::uint64_t{0}) best = std::max(best, std::bit_cast<float>(ps2::ld32(at)) * 3.6f);
    return best;
}

std::string two_digits(std::uint32_t n) { return {static_cast<char>('0' + n / 10), static_cast<char>('0' + n % 10)}; }

std::string four_digits(std::uint32_t n) { return two_digits(n / 100) + two_digits(n % 100); }

}

bool career_in_memory() { return career() != 0 && career() < ps2::kRamSize && ps2::ld32(career()) == kVtable; }

float garage_ps(std::uint32_t at) { return static_cast<float>((ps2::ld32(at + 8) >> 9) & 0x3FFFF) / 100.0f; }

// Whether a car is one the editor gave. A repaint (#424) does not make it another, except for a model with a paint kept out of the shops, as the four
// black race cars: that paint is a car of its own, and no repaint gives or takes it.
bool Evaluator::same_gift(const Gift &gift, std::uint32_t car, std::uint32_t paint) const { return gift.car == car && (gift.paint == paint || !hidden_paint_.contains(car)); }

// The cars in the garage; without the editor's, for what the player has on their own.
std::vector<Car> Evaluator::garage(Results results) const {
    std::vector<Car> out;
    for (std::uint32_t i = 0; i < kPlaces; ++i) {
        const std::uint32_t at = career() + kGarage + 32 * i, how = ps2::ld32(at + 8);
        if (ps2::ld64(at) == ~std::uint64_t{0} || !(how & 1)) continue;
        const Car car{ps2::ld32(at), (how >> 2) & 0x7F, garage_ps(at)};
        const bool given =
            results == Results::Played && (unearned_.contains(car.id) || std::ranges::any_of(gifts_, [&](const Gift &g) { return same_gift(g, car.id, car.paint); }));
        if (!given) out.push_back(car);
    }
    return out;
}

bool Evaluator::resolve() {
    if (resolved_) return true;
    const auto races = table_labels(kRace), cars = table_labels(kGenericCar);
    const auto race_ids = table_ids(kRace), car_ids = table_ids(kGenericCar);
    if (races.empty() || cars.empty() || race_ids.empty() || car_ids.empty()) return false;
    resolved_ = true;
    // A race's unit is its row's place in RACE.
    for (std::size_t i = 0; i < race_ids.size() && i < kUnitCount; ++i) unit_of_[race_ids[i]] = static_cast<std::uint16_t>(i);
    const auto unit = [&](const std::string &label) {
        const auto id = races.find(label);
        const auto u = id == races.end() ? unit_of_.end() : unit_of_.find(id->second);
        return u == unit_of_.end() ? -1 : int{u->second};
    };
    // Licenses and missions: as it is, for the American disc, then for the Japanese one (the game's lookup, 0x00430D20).
    const auto unit_here = [&](const std::string &label) {
        for (const char *region : {"", "us", "jp"})
            if (const int u = unit(region + label); u >= 0) return u;
        return -1;
    };
    const auto series = [&](const char *name, std::uint32_t count, std::vector<std::uint16_t> &out) {
        for (std::uint32_t n = 1; n <= count; ++n) {
            const std::string label = name + four_digits(n);
            if (const int u = unit_here(label); u >= 0) out.push_back(static_cast<std::uint16_t>(u));
            else missing_.push_back(label);
        }
    };
    for (const char *license : {"l0b", "l0a", "lib", "lia", "l0s"}) series(license, 16, licenses_);
    series("l0c", 5, coffee_);
    series("l0m", 34, missions_);
    for (std::size_t i = 0; i < car_ids.size(); ++i)
        if (const auto row = table_row(kGenericCar, static_cast<std::uint32_t>(i)); row.size() > 18) {
            year_of_[car_ids[i]] = static_cast<std::uint16_t>(row[0x0C] | row[0x0D] << 8);
            if (row[18] & 2) hidden_paint_.insert(car_ids[i]);
        }
    std::set<std::uint16_t> completion(missions_.begin(), missions_.end());
    std::unordered_map<std::string, std::vector<std::uint16_t>> event_of; // what wins each event
    for (const Set &set : catalogue_.sets) {
        auto &events = events_.emplace_back();
        auto &models = cars_.emplace_back();
        for (const std::string_view member : set.members) {
            const std::string label(member);
            if (set.of == Of::Events && label.size() > 5) {
                // The game's own rule (its script's extractSubRaceCode): the races are the label with its last two digits from 01 on, or the event itself when
                // there are none; the two digits before them, when not 00, make it a championship, with a unit of its own.
                Event e;
                const std::string base = label.substr(0, label.size() - 2);
                for (std::uint32_t n = 1; n < 99; ++n) {
                    const int u = unit(base + two_digits(n));
                    if (u < 0) break;
                    e.races.push_back(static_cast<std::uint16_t>(u));
                }
                const int own = unit(label);
                if (e.races.empty() && own >= 0) e.races.push_back(static_cast<std::uint16_t>(own));
                if (!base.ends_with("00") && label.ends_with("00")) e.championship = own;
                if (e.races.empty()) missing_.push_back(label);
                event_of[label] = e.championship >= 0 ? std::vector{static_cast<std::uint16_t>(e.championship)} : e.races;
                completion.insert(e.races.begin(), e.races.end());
                if (e.championship >= 0) completion.insert(static_cast<std::uint16_t>(e.championship));
                events.push_back(std::move(e));
            } else if (set.of == Of::Cars) {
                auto &ids = models.emplace_back();
                for (std::string_view rest = member; !rest.empty();) {
                    const std::size_t at = rest.find('/');
                    const std::string_view start = rest.substr(0, at);
                    rest = at == rest.npos ? std::string_view{} : rest.substr(at + 1);
                    for (const auto &[name, id] : cars)
                        if (name.starts_with(start)) ids.push_back(id);
                }
                if (ids.empty()) missing_.push_back(label);
            }
        }
    }
    completion_.assign(completion.begin(), completion.end());
    // A prize whose car or event this disc does not have is left out.
    const auto prize = [&](const char *car, std::uint32_t worst, std::vector<std::uint16_t> units, std::size_t needed) {
        if (const auto id = cars.find(car); id != cars.end() && needed > 0) prizes_.push_back({id->second, worst, needed, std::move(units)});
    };
    const auto all_of = [&](const char *car, std::uint32_t worst, std::vector<std::uint16_t> units) {
        const std::size_t n = units.size();
        prize(car, worst, std::move(units), n);
    };
    for (const LicensePrize &p : kLicensePrizes) {
        std::vector<std::uint16_t> tests;
        for (std::uint32_t n = 1; n <= 16; ++n)
            if (const int u = unit_here(p.license + four_digits(n)); u >= 0) tests.push_back(static_cast<std::uint16_t>(u));
        all_of(p.car, p.medal, std::move(tests));
    }
    if (missions_.size() == 34)
        for (const MissionPrize &p : kMissionPrizes) all_of(p.car, 0, {missions_.begin() + p.from - 1, missions_.begin() + p.to});
    for (const EventPrize &p : kEventPrizes)
        if (const auto e = event_of.find(p.event); e != event_of.end()) all_of(p.car, 0, e->second);
    for (const PercentPrize &p : kPercentPrizes) prize(p.car, 0, completion_, (completion_.size() * p.percent + 99) / 100);
    return true;
}

void Evaluator::read_edits() {
    played_.clear();
    gifts_.clear();
    unearned_.clear();
    const std::uint32_t key = ps2::ld32(career() + kKey);
    for (const Gift &g : edits_.cars)
        if (g.career == key) gifts_.push_back(g);
    for (const Edit &e : edits_.results)
        if (e.career == key && e.unit < kUnitCount && best_result(e.unit) == e.now) played_[static_cast<std::uint16_t>(e.unit)] = e.was;
    if (played_.empty() && gifts_.empty()) return;
    std::unordered_set<std::uint32_t> got; // the models got in another way than as a prize
    const auto done = [&](std::uint32_t unit, std::uint32_t result) {
        if (const auto at = played_.find(static_cast<std::uint16_t>(unit)); at != played_.end()) at->second = std::min(at->second, result);
    };
    for (std::uint32_t i = 0, days = day_count(); i < days; ++i) {
        const Day d = day(i);
        if (d.kind == kCarGot && d.b != kPresent) got.insert(d.id);
        if (d.kind == kCarGot) std::erase_if(gifts_, [&](const Gift &g) { return same_gift(g, d.id, d.a); });
        if (d.kind < kRaceRun || d.kind > kMissionRun) continue;
        const auto unit = unit_of_.find(d.id);
        if (unit == unit_of_.end()) continue;
        done(unit->second, d.a);
        if (d.kind != kRaceRun || d.b >= kNoSeries) continue;
        for (const auto &events : events_) // the race that ended a championship: its own result is the day's b
            for (const Event &e : events)
                if (e.championship >= 0 && std::ranges::find(e.races, unit->second) != e.races.end()) done(static_cast<std::uint32_t>(e.championship), d.b);
    }
    if (played_.empty()) return;
    for (const Prize &p : prizes_) {
        if (earned(p, Results::Played)) got.insert(p.car);
        else if (earned(p, Results::All)) unearned_.insert(p.car);
    }
    std::erase_if(unearned_, [&](std::uint32_t car) { return got.contains(car); });
}

bool Evaluator::earned(const Prize &prize, Results results) const {
    return static_cast<std::size_t>(std::ranges::count_if(prize.units, [&](std::uint16_t u) { return result(u, results) <= prize.worst; })) >= prize.needed;
}

std::uint32_t Evaluator::result(std::uint16_t unit, Results results) const {
    const std::uint32_t best = best_result(unit);
    if (results == Results::All) return best;
    const auto at = played_.find(unit);
    return at == played_.end() ? best : std::max(best, at->second);
}

std::uint32_t Evaluator::count_first(const std::vector<std::uint16_t> &units, Results results) const {
    return static_cast<std::uint32_t>(std::ranges::count_if(units, [&](std::uint16_t u) { return result(u, results) == 0; }));
}

bool Evaluator::won(const Event &e, Results results) const {
    if (e.championship >= 0) return result(static_cast<std::uint16_t>(e.championship), results) == 0;
    return !e.races.empty() && count_first(e.races, results) == e.races.size();
}

std::uint32_t Evaluator::series_race(std::uint32_t race_id) const {
    const auto unit = unit_of_.find(race_id);
    if (unit == unit_of_.end()) return 0;
    for (const auto &events : events_)
        for (const Event &e : events)
            if (e.championship >= 0)
                if (const auto at = std::ranges::find(e.races, unit->second); at != e.races.end()) return static_cast<std::uint32_t>(at - e.races.begin()) + 1;
    return 0;
}

bool Evaluator::win(const Condition &when, const Race &race) const {
    if (when.championship ? race.series != 0 : race.place != 0) return false;
    if (when.player && !(when.championship ? race.series_player : race.player)) return false;
    if (when.stock && !race.stock) return false;
    if (when.started_last && !(race.cars > 1 && race.start + 1 == race.cars)) return false;
    if (when.points_from && static_cast<float>(race.points) < *when.points_from) return false;
    if (when.set >= 0) {
        const auto unit = unit_of_.find(race.id);
        if (unit == unit_of_.end()) return false;
        const auto has = [&](const Event &e) { return std::ranges::find(e.races, unit->second) != e.races.end(); };
        if (std::ranges::none_of(events_[static_cast<std::size_t>(when.set)], has)) return false;
    }
    const std::uint32_t record = career() + kDriven, car = ps2::ld32(record + 8), condition = record + 0x4A0;
    if (when.first_car && car != first_car()) return false;
    // A car that hides its power has 0 here: it proves nothing.
    if (when.ps_below && !(race.ps > 0 && race.ps < *when.ps_below)) return false;
    if (when.year_before) {
        const auto year = year_of_.find(car);
        if (year == year_of_.end() || year->second == 0 || static_cast<float>(year->second) >= *when.year_before) return false;
    }
    // The condition: odometer (u32, meters), engine, oil (meters since the change), dirt, body.
    if (when.km_over && !(static_cast<float>(ps2::ld32(condition)) > *when.km_over * 1000.0f)) return false;
    if (when.oil_km_over && !(std::bit_cast<float>(ps2::ld32(condition + 8)) > *when.oil_km_over * 1000.0f)) return false;
    if (when.dirt_from && !(std::bit_cast<float>(ps2::ld32(condition + 12)) >= *when.dirt_from)) return false;
    return true;
}

std::uint32_t Evaluator::progress(const Achievement &a, const Moment &now, Results results) const {
    const Condition &when = a.when;
    const Race *race = now.race;
    if (!resolved_ || when.unknown) return 0;
    const auto count = [&](const auto &list, auto &&good) { return static_cast<std::uint32_t>(std::ranges::count_if(list, good)); };
    std::uint32_t n = 0;
    switch (when.kind) {
    case Kind::EventsWon: n = count(events_[static_cast<std::size_t>(when.set)], [&](const Event &e) { return won(e, results); }); break;
    case Kind::LicenseMedals: n = count(licenses_, [&](std::uint16_t u) { return result(u, results) >= 9 && result(u, results) <= when.medal; }); break;
    case Kind::CoffeeBreaks: n = count(coffee_, [&](std::uint16_t u) { return result(u, results) <= kPassed; }); break;
    case Kind::MissionsCompleted: n = count_first(missions_, results); break;
    case Kind::MissionSets:
        for (std::string_view range : catalogue_.sets[static_cast<std::size_t>(when.set)].members) {
            const std::size_t dash = range.find('-');
            std::uint32_t from = 0, to = 0;
            std::from_chars(range.data(), range.data() + dash, from);
            std::from_chars(range.data() + dash + 1, range.data() + range.size(), to);
            bool all = dash != range.npos && from >= 1 && from <= to && to <= missions_.size();
            for (std::uint32_t m = from; all && m <= to; ++m) all = result(missions_[m - 1], results) == 0;
            n += all;
        }
        break;
    case Kind::ASpecKm: n = static_cast<std::uint32_t>(std::min<std::uint64_t>(ps2::ld64(career() + kASpecMeters) / 1000, a.target)); break;
    case Kind::GamePercent: n = completion_.empty() ? 0 : count_first(completion_, results) * 100 / completion_total(); break;
    case Kind::CourseTestsOneCar: n = tests_of_one_car(); break;
    case Kind::CarDecades: {
        std::set<std::uint32_t> decades;
        for (const Car &car : garage(results))
            if (const auto year = year_of_.find(car.id); year != year_of_.end())
                if (const std::uint32_t decade = year->second / 10u * 10u; decade >= when.from && decade <= when.to) decades.insert(decade);
        n = static_cast<std::uint32_t>(decades.size());
        break;
    }
    case Kind::CarsOwned: {
        const auto owned = garage(results);
        n = count(cars_[static_cast<std::size_t>(when.set)], [&](const auto &ids) {
            return std::ranges::any_of(owned, [&](const Car &car) { return (!when.paint || car.paint == *when.paint) && std::ranges::find(ids, car.id) != ids.end(); });
        });
        break;
    }
    case Kind::CarModels: {
        std::unordered_set<std::uint32_t> models;
        for (const Car &car : garage(results)) models.insert(car.id);
        n = static_cast<std::uint32_t>(models.size());
        break;
    }
    case Kind::UsedCarBought:
        for (std::uint32_t i = 0, days = day_count(); i < days && !n; ++i) n = day(i).kind == kCarGot && day(i).b == kUsed;
        break;
    case Kind::Win: n = race && win(when, *race); break;
    case Kind::TopSpeed: n = top_kmh() > *when.kmh_over; break;
    // The garage's own numbers, and the car just raced: its place there is only refreshed when the player gets out of it.
    case Kind::CarPower: n = (race && race->ps > *when.ps_over) || std::ranges::any_of(garage(results), [&](const Car &car) { return car.ps > *when.ps_over; }); break;
    case Kind::Acceleration: n = now.sprint && now.sprint->kmh >= *when.to_kmh && now.sprint->seconds < *when.seconds_below; break;
    case Kind::AchievementsEarned: break; // the career does not know: update() counts the list
    }
    return std::min(n, a.target);
}

}
