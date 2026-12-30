// The car being driven, repainted or restored from the in-game menu (#424): car_care.hpp has the interface, docs/game-notes.md the formats.
//
// The game has neither: a paint is chosen when the car is bought, and of the wear only the oil, the dirt and the body can be undone, in GT Auto. What a car
// is keeps in two places of the career, at [0x00622F4C]: its place in the garage list and, for the one being driven, its record.
//
//   record + 0x08     three settings sheets of 376 bytes: the car's code, its row in VARIATION (+ 16) and its paint (s8 + 24), the same in the three
//   record + 0x4A0    the condition: the odometer in meters, then as f32 the meters since the engine and the oil were new, the dirt and the wear of the body; a
//                     byte at + 20 stops the game from changing it, and stops this too
//   place             the paint in bits 2 to 8 of the word at + 8, the odometer at + 0x14. Its power, wear included, is written by the game when the
//                     player gets in or out of the car
//
// The engine and the oil also go below 0 (0x00350868 makes the power's factor of them): a new engine is at -300 km and 3% short until it is run in at 0,
// starts to lose power at 1,000 km and is 5% down at 11,000; GT Auto leaves new oil at -300 km, 5% more power until -100 km, then less and less until 0;
// from 5,000 km the oil takes power, 5% at 6,000. A restoration leaves the engine run in and the oil as GT Auto does, the best of both.
//
// VARIATION (table 0x2A) has a row per color, all with the id of the car's: the color's number from 1 at + 4, its name at + 12 (a place in the string list at
// [[0x0062378C]]). GENERIC_CAR says in bit 1 of its byte at + 18 that the last color is not shown in the shops: the black of the four race cars, among others.
// It can be neither given nor taken here, since it is a car of its own for the collection.

#include "gt4/car_care.hpp"

#include "gt4/achievements/disc_tables.hpp"

#include "ps2/memory.hpp"
#include "ps2/system.hpp"

#include <algorithm>
#include <atomic>
#include <bit>
#include <cstddef>
#include <mutex>

namespace gt4::car_care {

namespace {

constexpr std::uint32_t kCareer = 0x00622F4C, kCareerVtable = 0x00687E50;
constexpr std::uint32_t kKey = 0x13DFC, kNeedsSave = 0x3ADC0, kCredits = 0x13E18, kGarage = 0xBC38, kPlace = 0x13DF8, kRecord = 0x13938;
constexpr std::uint32_t kPlaces = 1000, kPlaceSize = 32;
constexpr std::uint32_t kSheets = 0x08, kSheetSize = 376, kVariation = 16, kPaint = 24, kCondition = 0x4A0, kFrozen = 20;
// ALLOW_ENTRY's rows, which are in memory only while the menus are: a race frees them.
constexpr std::uint32_t kMenusTable = achievements::kDatabase + 0x134 + 4 * 0x4B;
// From where the car needs care: the oil by the game's own test, when it starts to take power; the engine and the body halfway to the most they lose (2.5%
// of the power, and the stiffness between 500 and 3,000 km).
constexpr float kOldOil = 5'000'000.0f, kWornEngine = 6'000'000.0f, kWornBody = 1'750'000.0f;
constexpr float kNewOil = -300'000.0f; // 0x00343928, GT Auto's oil change
constexpr std::uint32_t kVariationTable = 0x2A, kColorNames = 0x0062378C;

// The prices. A repaint is 2% of the car's, a restoration 10% but not less than the game's Rigidity Refresher, which only does the body.
constexpr std::uint32_t kLeastRepaint = 2'000, kLeastRestore = 50'000;

constexpr std::uint64_t kCreditsMask = 0x7A726F706C6C525E; // the game keeps them XORed with this (0x004359B0, 0x004359E0)

std::atomic<int> g_repaint{-1};
std::atomic<bool> g_restore{false};
std::atomic<unsigned> g_needs{0};

bool in_ram(std::uint32_t at, std::uint32_t size = 0x40) { return at >= 0x100000 && at < ps2::kRamSize - size && at % 4 == 0; }

struct Where {
    std::uint32_t career = 0, place = 0, record = 0;
};

// The car being driven; no career when there is none or the game is not in its menus.
Where where() {
    const std::uint32_t career = ps2::ld32(kCareer);
    if (!in_ram(career, 0x40000) || ps2::ld32(career) != kCareerVtable || ps2::ld32(career + kKey) == 0 || ps2::ld32(kMenusTable) == 0) return {};
    const std::uint32_t index = ps2::ld32(career + kPlace);
    if (index >= kPlaces) return {.career = career};
    const Where at{career, career + kGarage + kPlaceSize * index, career + kRecord};
    const bool in_use = (ps2::ld32(at.place + 8) & 1) != 0 && ps2::ld64(at.place) == ps2::ld64(at.record + kSheets);
    return in_use ? at : Where{.career = career};
}

std::string color_name(std::uint32_t index) {
    const std::uint32_t list = ps2::ld32(kColorNames), names = in_ram(list) ? ps2::ld32(list) : 0;
    if (!in_ram(names) || index >= ps2::ld32(names + 4)) return {};
    std::uint32_t at = names + 16 + 4 * ps2::ld32(names + 4) + ps2::ld32(names + 16 + 4 * index) + 2;
    std::string out;
    for (; out.size() < 40 && ps2::ld8(at); ++at) out.push_back(static_cast<char>(ps2::ld8(at)));
    return out;
}

// What the disc says of a model. Reading its tables takes a while, and the menu asks at every drawing: the last model is kept.
struct Model {
    std::uint32_t car = ~0u, variation = 0, price = 0;
    std::vector<std::string> paints;
};

const Model &model(std::uint32_t car, std::uint32_t variation) {
    static Model kept;
    if (kept.car == car && kept.variation == variation) return kept;
    kept = {.car = car, .variation = variation};
    bool hidden = false;
    const auto cars = achievements::table_ids(achievements::kGenericCar);
    if (const auto at = std::ranges::find(cars, car); at != cars.end()) {
        const auto row = achievements::table_row(achievements::kGenericCar, static_cast<std::uint32_t>(at - cars.begin()));
        if (row.size() > 18) {
            kept.price = static_cast<std::uint32_t>(row[8] | row[9] << 8 | row[10] << 16) | static_cast<std::uint32_t>(row[11]) << 24;
            hidden = (row[18] & 2) != 0;
        }
    }
    const auto ids = achievements::table_ids(kVariationTable);
    for (std::size_t i = 0; i < ids.size(); ++i) {
        if (ids[i] != variation) continue;
        const auto row = achievements::table_row(kVariationTable, static_cast<std::uint32_t>(i));
        if (row.size() < 16 || row[4] == 0) return kept = {.car = car, .variation = variation};
        if (kept.paints.size() < row[4]) kept.paints.resize(row[4]);
        kept.paints[row[4] - 1u] = color_name(static_cast<std::uint32_t>(row[12] | row[13] << 8));
    }
    if (hidden && !kept.paints.empty()) kept.paints.pop_back();
    return kept;
}

int paint_of(const Where &at) { return static_cast<std::int8_t>(ps2::ld8(at.record + kSheets + kPaint)); }

bool worn(const Where &at) {
    const std::uint32_t condition = at.record + kCondition;
    if (ps2::ld8(condition + kFrozen) != 0) return false;
    bool any = ps2::ld32(condition) != 0;
    for (std::uint32_t field = 1; field < 5; ++field) any |= std::bit_cast<float>(ps2::ld32(condition + 4 * field)) > 0.0f;
    return any;
}

std::uint64_t credits(const Where &at) { return ps2::ld64(at.career + kCredits) ^ kCreditsMask; }

bool pay(const Where &at, std::uint32_t price) {
    const std::uint64_t have = credits(at);
    if (have < price) return false;
    ps2::st64(at.career + kCredits, (have - price) ^ kCreditsMask);
    ps2::st32(at.career + kNeedsSave, 1);
    return true;
}


Car look() {
    static std::mutex model_kept; // the window's thread and the emulation's both ask
    const std::lock_guard lock(model_kept);
    const Where at = where();
    Car out{.menus = at.career != 0};
    if (!at.record) return out;
    const Model &disc = model(ps2::ld32(at.record + kSheets), ps2::ld32(at.record + kSheets + kVariation));
    out.known = !disc.paints.empty();
    out.paints = disc.paints;
    out.paint = paint_of(at);
    out.worn = worn(at);
    out.credits = credits(at);
    out.repaint = std::max(disc.price / 50, kLeastRepaint);
    out.restore = std::max(disc.price / 10, kLeastRestore);
    return out;
}

}

Car read() {
    Car car = look();
    // What was asked for and apply() is about to do.
    if (const int paint = g_repaint.load(); car.known && paint >= 0) car.paint = paint, car.credits -= std::min<std::uint64_t>(car.credits, car.repaint);
    if (g_restore.load() && car.worn) car.worn = false, car.credits -= std::min<std::uint64_t>(car.credits, car.restore);
    return car;
}

void ask_repaint(int paint) { g_repaint.store(paint); }
void ask_restore() { g_restore.store(true); }
bool pending() { return g_repaint.load() >= 0 || g_restore.load(); }

void apply() {
    if (!pending()) return;
    const Car car = look();
    const Where at = where();
    const int paint = g_repaint.load(), paints = static_cast<int>(car.paints.size());
    if (car.known && paint >= 0 && paint < paints && car.paint >= 0 && car.paint < paints && paint != car.paint && pay(at, car.repaint)) {
        for (std::uint32_t sheet = 0; sheet < 3; ++sheet) ps2::st8(at.record + kSheets + kSheetSize * sheet + kPaint, static_cast<std::uint8_t>(paint));
        ps2::st32(at.place + 8, (ps2::ld32(at.place + 8) & ~(0x7Fu << 2)) | static_cast<std::uint32_t>(paint) << 2);
    }
    if (g_restore.load() && car.known && car.worn && pay(at, car.restore)) {
        for (std::uint32_t field = 0; field < 5; ++field) ps2::st32(at.record + kCondition + 4 * field, 0);
        ps2::st32(at.record + kCondition + 8, std::bit_cast<std::uint32_t>(kNewOil));
        ps2::st32(at.place + 0x14, 0);
    }
    g_restore.store(false);
    g_repaint.store(-1);
}

void check_needs() {
    if (!ps2::g_gameplay.care_notice.load(std::memory_order_relaxed)) return;
    static std::uint32_t told_key = 0, told_place = 0;
    static unsigned told = 0;
    const Where at = where();
    if (!at.record || ps2::ld8(at.record + kCondition + kFrozen) != 0) return;
    if (const std::uint32_t key = ps2::ld32(at.career + kKey); key != told_key || at.place != told_place) told_key = key, told_place = at.place, told = 0;
    const auto past = [&](std::uint32_t field, float limit) { return std::bit_cast<float>(ps2::ld32(at.record + kCondition + 4 * field)) > limit; };
    const unsigned needs = (past(1, kWornEngine) ? kEngine : 0u) | (past(2, kOldOil) ? kOil : 0u) | (past(4, kWornBody) ? kBody : 0u);
    if (needs & ~told) g_needs.store(needs);
    told = needs;
}

unsigned take_needs() { return g_needs.load(std::memory_order_relaxed) ? g_needs.exchange(0) : 0; }

}
