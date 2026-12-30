// Achievements (#390): when the game writes something into the career, the catalogue's conditions are read again, and what is earned goes to the list in the
// GT4 folder (#376, kept.hpp). Nothing is written into the career or the save, and only 0x003F6A20 runs per frame, inside a test.
//
//   0x0042F0E0  the diary's append, entry        a won race or championship: the car's power and the parts it came with (below)
//   0x0042F17C  the diary's append, all written  every event of GT Mode: evaluate; a race waits for the next one
//   0x0010FBB8  after a race, the car's condition is copied: s2 and s3 point to the meters driven in A-spec and in B-spec. Evaluate with the race
//   0x001103E0  the player leaves an event, the distance is in the totals: evaluate
//   0x003F6A20  a step of a Power & Speed test, for its car: the time from a standstill to 100 km/h (sprint.hpp). The speed is recorded there too, for the
//               launcher's chart (gt4/speed_tests.hpp), and the run is over at the next one, at a day of the diary or when the player leaves
//   0x0043AC14  a save is loaded (s0 = the career it went into): evaluate, what is earned comes from the career already played
//
// Arcade reaches only 0x001103E0, where it adds nothing. A save state goes through none of them: the runtime says when one was loaded, and its career is
// one already played, looked at before the next event so that the two are told apart.
//
// The power and the parts. The garage keeps a car's power, but refreshes it only when the player gets in or out of it, and the parts of a car count those it
// was built with. So for a won race the game itself is asked, by three of its functions, on a frame of our own on the thread's stack:
//
//     0x0043DC20(record)              an empty car record
//     0x00440EC8(record, car)         made into the car as it leaves the factory, with its parts' bits
//     0x00434FD0(place, record)       writes a garage place's power from a record: here the one being driven, and a copy of its place
//
// The hook puts the function in pc with ra at the append's entry, so each one returns to the hook, which starts the next and at last lets the append run with
// its own a0, a1, ra and sp. What it has to remember is in the frame, not here: a thread switch or a save state in between is as harmless as in any other call.

#include "gt4/achievements/evaluate.hpp"
#include "gt4/achievements/notices.hpp"
#include "gt4/achievements/sprint.hpp"
#include "gt4/hooks.hpp"
#include "gt4/speed_tests.hpp"

#include "ps2/memory.hpp"
#include "ps2/state_request.hpp"
#include "ps2/system.hpp"

#include <atomic>
#include <bit>
#include <cstdio>
#include <mutex>
#include <string>

namespace gt4 {

namespace {

using namespace achievements;

constexpr std::uint32_t kAppend = 0x0042F0E0, kEmptyRecord = 0x0043DC20, kFactoryCar = 0x00440EC8, kPower = 0x00434FD0;
constexpr std::uint8_t kRaceDay = 3;

// A race's object: its cars (count, then at + 8 their pointers, the player's first), what the game's own kind of race knows, the A-spec points of the win.
constexpr std::uint32_t kCars = 0x60, kKind = 0x84, kPoints = 0x96C;
constexpr std::uint32_t kGrid = 0x3444;   // of a car: its place on the grid, from 0
constexpr std::uint32_t kMode = 0xCC8;    // of the kind of race: 0 the player drives, 2 a replay of a test, 4 the page before it
constexpr std::uint32_t kClock = 0xF898;  // of a test's conductor: since the start, 3,000 a second
constexpr std::uint32_t kSpeed = 0x6D0;   // of a car being driven: meters per second, what the speedometer shows

// The frame on the PS2 stack: what the append was called with, the garage place, the record.
constexpr std::uint32_t kMagic = 0x43484341; // "ACHC"
constexpr std::uint32_t kStep = 4, kSelf = 8, kA0 = 12, kA1 = 16, kRa = 20, kPlace = 32, kRecord = 64, kFrame = 64 + 0x4D0;

struct State {
    Evaluator evaluator;
    std::mutex list; // held for `kept` and `notices`, which the window reads too (#377); the rest is the emulation thread's
    Kept kept;
    Notices notices;
    bool ready = false; // the catalogue was read
    Race race;
    bool race_waits = false;       // its day is in the diary, its end is not reached yet
    bool series_driven = false;    // every race of the championship so far was seen, and in A-spec
    float ps = 0;                  // asked for the race whose day is about to be written
    bool stock = false;
    SprintTimer sprint;
    const Achievement *acceleration = nullptr; // the one with that condition

    State() : evaluator({}), kept(ps2::g_options.achievements_path) {
        std::string error;
        Catalogue c = parse(catalogue_text(), error);
        ready = error.empty();
        if (!ready) std::fprintf(stderr, "[achievements] the catalogue: %s\n", error.c_str());
        evaluator = Evaluator(std::move(c));
        for (const Achievement &a : evaluator.catalogue().achievements)
            if (a.when.kind == Kind::Acceleration) acceleration = &a;
    }
};

State &state() {
    static State s;
    return s;
}

std::atomic<std::size_t> g_waiting{0}; // notices, so that the window asks for none without the lock

bool resolved(State &s) {
    if (!s.ready) return false;
    if (!s.evaluator.resolve()) return false;
    if (!s.evaluator.missing().empty()) {
        std::fprintf(stderr, "[achievements] off: the disc has no %s\n", s.evaluator.missing().front().c_str());
        s.ready = false;
    }
    return s.ready;
}

// `played_before`: the career was already played when it came into memory, so what it earns gets one summary notice, not one each (#377).
void evaluate(const Moment &now, bool played_before) {
    State &s = state();
    if (!career_in_memory() || !resolved(s)) return;
    if (played_before) s.evaluator.set_edits(load_edits(ps2::g_options.save_edits_path));
    const std::lock_guard lock(s.list);
    const std::vector<News> news = update(s.kept, s.evaluator, now, today());
    s.notices.add(s.evaluator.catalogue(), s.kept, news, played_before);
    g_waiting.store(s.notices.waiting());
    for (const News &n : news)
        std::fprintf(stderr, "[achievements] %s %.*s%s%s\n", n.cleared ? "done in the game" : "earned", static_cast<int>(n.id.size()), n.id.data(), n.editor ? " (editor)" : "",
                     played_before ? " (career)" : "");
}

void state_loaded() {
    state().race_waits = false;
    state().series_driven = false; // who drove the races before it is not known
    state().sprint.forget();
    speed_tests::forget();
    evaluate({}, true);
}

[[maybe_unused]] const bool g_registered = (ps2::set_state_loaded(&state_loaded), true);

// Calls a function of the game that returns to the append's entry, with the frame still in place.
bool ask(ps2::Cpu &c, std::uint32_t frame, std::uint32_t step, std::uint32_t function, std::uint32_t a0, std::uint32_t a1) {
    ps2::st32(frame + kStep, step);
    ps2::set32(c.r[4], a0);
    ps2::set32(c.r[5], a1);
    ps2::set32(c.r[31], kAppend);
    c.pc = function;
    return true;
}

}

bool achievements::notice_waits() { return g_waiting.load() != 0; }

std::optional<Notice> achievements::next_notice() {
    if (!notice_waits()) return std::nullopt;
    State &s = state();
    const std::lock_guard lock(s.list);
    std::optional<Notice> n = s.notices.next(s.kept);
    g_waiting.store(s.notices.waiting());
    return n;
}

std::vector<Entry> achievements::list() {
    State &s = state();
    const std::lock_guard lock(s.list);
    std::vector<Entry> out;
    for (const Achievement &a : s.evaluator.catalogue().achievements) {
        const Earned *e = s.kept.find(a.id);
        out.push_back({.achievement = &a, .earned = e != nullptr, .editor = e && e->editor, .date = e ? e->date : "", .progress = e ? 0 : s.kept.progress(a.id)});
    }
    return out;
}

bool achievements_diary(ps2::Cpu &c) {
    const std::uint32_t sp = c.r[29].w[0], career = ps2::ld32(kCareer);
    if (ps2::ld32(sp) == kMagic && ps2::ld32(sp + kSelf) == sp) {
        State &s = state();
        const std::uint32_t record = sp + kRecord, car = ps2::ld32(sp + kPlace), driven = career + kDriven;
        switch (ps2::ld32(sp + kStep)) {
        case 1:
            ask(c, sp, 2, kFactoryCar, record, car);
            c.r[5].d[0] = ps2::ld64(sp + kPlace); // the car's code is 64 bits
            return true;
        case 2:
            s.stock = true;
            for (std::uint32_t i = 0; i < 12; i += 4) s.stock &= ps2::ld32(record + kPartsInRecord + i) == ps2::ld32(driven + kPartsInRecord + i);
            return ask(c, sp, 3, kPower, sp + kPlace, driven);
        default: break;
        }
        s.ps = garage_ps(sp + kPlace);
        ps2::st32(sp, 0);
        ps2::set32(c.r[4], ps2::ld32(sp + kA0));
        ps2::set32(c.r[5], ps2::ld32(sp + kA1));
        ps2::set32(c.r[31], ps2::ld32(sp + kRa));
        ps2::set32(c.r[29], sp + kFrame);
        return false;
    }
    const std::uint32_t day = c.r[5].w[0];
    if (c.r[4].w[0] != career + kDiary || ps2::ld8(day) != kRaceDay) return false;
    State &s = state();
    s.ps = 0;
    s.stock = false;
    const std::uint32_t place = ps2::ld32(career + kDrivenPlace);
    // Only a win asks for them: the race, or the championship that it ends, which points can win from any place.
    if ((ps2::ld8(day + 1) != 0 && ps2::ld8(day + 2) != 0) || place >= 1000 || !resolved(s)) return false;
    const std::uint32_t frame = sp - kFrame;
    ps2::st32(frame, kMagic);
    ps2::st32(frame + kSelf, frame);
    ps2::st32(frame + kA0, c.r[4].w[0]);
    ps2::st32(frame + kA1, day);
    ps2::st32(frame + kRa, c.r[31].w[0]);
    for (std::uint32_t i = 0; i < 32; i += 8) ps2::st64(frame + kPlace + i, ps2::ld64(career + kGarage + 32 * place + i));
    ps2::set32(c.r[29], frame);
    return ask(c, frame, 1, kEmptyRecord, frame + kRecord, 0);
}

bool achievements_day(ps2::Cpu &c) {
    if (c.r[18].w[0] != ps2::ld32(kCareer) + kDiary) return false;
    speed_tests::over();
    const std::uint32_t day = c.r[19].w[0];
    State &s = state();
    if (ps2::ld8(day) == kRaceDay) {
        s.race = {.id = ps2::ld32(day + 8), .place = ps2::ld8(day + 1), .series = ps2::ld8(day + 2), .ps = s.ps, .stock = s.stock};
        s.race_waits = true;
        return false;
    }
    evaluate({}, false);
    return false;
}

bool achievements_race(ps2::Cpu &c) {
    State &s = state();
    if (!s.race_waits) return false;
    s.race_waits = false;
    const std::uint32_t a_spec = ps2::ld32(c.r[18].w[0]), b_spec = ps2::ld32(c.r[19].w[0]);
    s.race.player = a_spec > 0 && b_spec == 0;
    if (resolved(s) && s.evaluator.series_race(s.race.id) <= 1) s.series_driven = true;
    s.series_driven &= s.race.player;
    s.race.series_player = s.series_driven;
    const std::uint32_t race = c.r[17].w[0], cars = ps2::ld32(race + kCars);
    s.race.cars = ps2::ld32(cars);
    s.race.start = ps2::ld32(ps2::ld32(ps2::ld32(cars + 8)) + kGrid);
    s.race.points = ps2::ld8(race + kPoints);
    // A race run without its event's car rules (#423) earns nothing for the way it was won.
    evaluate({.race = car_rules_skipped(s.race.id) ? nullptr : &s.race}, false);
    return false;
}

bool achievements_sprint(ps2::Cpu &c) {
    State &s = state();
    const std::uint32_t conductor = c.r[4].w[0], car = c.r[5].w[0];
    const float clock = static_cast<float>(ps2::ld32(conductor + kClock)) / 3000.0f, speed = std::bit_cast<float>(ps2::ld32(car + kSpeed));
    const bool driving = ps2::ld32(ps2::ld32(ps2::ld32(conductor) + kKind) + kMode) == 0;
    speed_tests::step(clock, speed, driving);
    if (!s.acceleration) return false;
    const float to_kmh = *s.acceleration->when.to_kmh;
    const auto seconds = s.sprint.step(clock, speed, to_kmh / 3.6f);
    if (!seconds || !driving) return false;
    const Sprint sprint{.kmh = to_kmh, .seconds = *seconds};
    // Only one fast enough is worth a look at the whole list, in the middle of a run.
    if (resolved(s) && s.evaluator.earned(*s.acceleration, {.sprint = &sprint})) evaluate({.sprint = &sprint}, false);
    return false;
}

bool achievements_distance(ps2::Cpu &) {
    speed_tests::over();
    evaluate({}, false);
    return false;
}

bool achievements_loaded(ps2::Cpu &c) {
    // A trade loads the other card's career into a temporary object.
    if (c.r[16].w[0] != ps2::ld32(kCareer)) return false;
    state().race_waits = false;
    speed_tests::forget();
    evaluate({}, true);
    return false;
}

}
