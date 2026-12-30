// achievements-check: the achievements' conditions on a made-up career, or on a real one (#390), the file of what was earned (#376) and its notices (#377).
//
//   achievements-check                 every kind of condition: not met, just met, already met; exit 1 at the first failure
//   achievements-check <save state> [save-edits.txt]
//                                      the career in a state's memory (docs/testing.md): how far each achievement is, and what comes from the save editor
//
// The made-up career lives in the runtime's PS2 memory at the game's own addresses, with a RACE and a GENERIC_CAR table that hold the catalogue's labels, so the
// whole path is covered: the catalogue's text, the tables' format, the labels turned into places in the save, the conditions.

#include "gt4/achievements/disc_tables.hpp"
#include "gt4/achievements/evaluate.hpp"
#include "gt4/achievements/notices.hpp"
#include "gt4/achievements/sprint.hpp"
#include "gt4/hooks.hpp"

#include "ps2/memory.hpp"
#include "ps2/system.hpp"

#include <bit>
#include <cstdio>
#include <cstdlib>
#include <filesystem>
#include <fstream>
#include <iterator>
#include <map>
#include <unistd.h>

using namespace gt4::achievements;

namespace {

constexpr std::uint32_t kObject = 0x00A0CC10, kRamInState = 0x5B4;
int checks = 0;

void check(bool good, const std::string &what) {
    ++checks;
    if (good) return;
    std::fprintf(stderr, "achievements-check: FAILED: %s\n", what.c_str());
    std::exit(1);
}

std::map<std::string, std::uint32_t> unit;     // race label to unit; its id is the unit + 1000
std::map<std::string, std::uint32_t> car_id;   // car label to id
std::uint32_t heap = 0x00B00000;

std::uint32_t take(std::uint32_t size) {
    const std::uint32_t at = heap;
    heap = (heap + size + 63) & ~63u;
    return at;
}

void put(std::uint32_t at, const std::vector<std::uint8_t> &bytes) {
    for (std::size_t i = 0; i < bytes.size(); ++i) ps2::st8(at + static_cast<std::uint32_t>(i), bytes[i]);
}

void append32(std::vector<std::uint8_t> &out, std::uint32_t v) {
    for (int i = 0; i < 4; ++i) out.push_back(static_cast<std::uint8_t>(v >> (8 * i)));
}

// A table's two files as the disc has them, hung from the database object. The dictionary gives every byte its own value as an 8-bit code, so the rows' three
// ways of packing can be written by hand: row 0 is plain, row 1 a plain row with changed bytes, the others are packed whole.
void make_table(std::uint32_t table, const std::vector<std::pair<std::string, std::uint32_t>> &labels, const std::vector<std::vector<std::uint8_t>> &rows) {
    std::vector<std::uint8_t> names{'G', 'T', 'I', 'D'}, text;
    append32(names, static_cast<std::uint32_t>(labels.size()));
    append32(names, 0);
    append32(names, table);
    for (const auto &[label, id] : labels) {
        append32(names, static_cast<std::uint32_t>(text.size()));
        append32(names, id);
        text.push_back(static_cast<std::uint8_t>(label.size() + 1));
        text.push_back(0);
        text.insert(text.end(), label.begin(), label.end());
        text.push_back(0);
    }
    names.insert(names.end(), text.begin(), text.end());

    const std::uint32_t size = static_cast<std::uint32_t>(rows[0].size());
    std::vector<std::uint8_t> file{'G', 'T', 'D', 'B', 1, 0, 8, 0}, stream;
    append32(file, static_cast<std::uint32_t>(rows.size()));
    append32(file, size);
    for (std::size_t r = 0; r < rows.size(); ++r) {
        append32(file, labels[r].second);
        append32(file, static_cast<std::uint32_t>(stream.size()));
        stream.push_back(0xEE);
        if (r == 0) {
            stream.push_back(0);
        } else if (r == 1) {
            stream.push_back(2 << 6);
            for (std::uint32_t i = 0; i < (size + 7) / 8; ++i) stream.push_back(0xFF);
            stream.insert(stream.end(), rows[r].begin(), rows[r].end());
        } else {
            stream.push_back(1 << 6);
            stream.insert(stream.end(), rows[r].begin(), rows[r].end());
        }
    }
    append32(file, 8 + 512);
    append32(file, 0);
    for (int b = 0; b < 256; ++b) file.insert(file.end(), {static_cast<std::uint8_t>(b), 8});
    append32(file, 8 + size);
    append32(file, 1);
    file.insert(file.end(), rows[0].begin(), rows[0].end());
    file.insert(file.end(), stream.begin(), stream.end());
    append32(file, 0);

    for (const auto &[list, bytes] : {std::pair{0x88u, &names}, std::pair{0x134u, &file}}) {
        const std::uint32_t at = take(static_cast<std::uint32_t>(bytes->size())), object = take(16);
        put(at, *bytes);
        ps2::st32(object, at);
        ps2::st32(kDatabase + list + 4 * table, object);
    }
}

void set_unit(const std::string &label, std::uint32_t kind, std::uint32_t result) { ps2::st32(kObject + 0x13E2C + 4 * unit.at(label), kind | result << 4 | result << 8); }

// A career just started, where nothing is earned.
void fresh() {
    for (std::uint32_t i = 0; i < 0x40000; i += 4) ps2::st32(kObject + i, 0);
    for (std::uint32_t u = 0; u < 768; ++u) ps2::st32(kObject + 0x13E2C + 4 * u, 0xFFF0);
    for (std::uint32_t i = 0; i < 1000; ++i) ps2::st64(kObject + kGarage + 32 * i, ~0ull);
    for (std::uint32_t t = 0; t < 4; ++t)
        for (std::uint32_t e = 0; e < 10; ++e) {
            const std::uint32_t at = kObject + 0x26650 + 0x238 * t + 8 + 48 * e;
            ps2::st32(at, t == 2 ? 0 : 359999999);
            ps2::st64(at + 8, ~0ull);
        }
}

void own(std::uint32_t place, const std::string &car, float ps, std::uint32_t paint = 0) {
    const std::uint32_t at = kObject + kGarage + 32 * place;
    ps2::st64(at, car_id.at(car));
    ps2::st64(at + 8, 1u | paint << 2 | static_cast<std::uint64_t>(ps * 100.0f) << 9);
}

void add_day(std::uint8_t kind, std::uint8_t a, std::uint8_t b, std::uint32_t id) {
    const std::uint32_t n = ps2::ld32(kObject + kDiary + 8), at = kObject + kDiary + 0x18 + 16 * n;
    ps2::st32(at, kind | a << 8 | b << 16);
    ps2::st32(at + 8, id);
    ps2::st32(kObject + kDiary + 8, n + 1);
}

void drive(const std::string &car, float km, float oil_km, float dirt) {
    const std::uint32_t record = kObject + kDriven;
    ps2::st64(record + 8, car_id.at(car));
    ps2::st32(record + 0x4A0, static_cast<std::uint32_t>(km * 1000.0f));
    ps2::st32(record + 0x4A8, std::bit_cast<std::uint32_t>(oil_km * 1000.0f));
    ps2::st32(record + 0x4AC, std::bit_cast<std::uint32_t>(dirt));
}

void machine_test(std::uint32_t test, std::uint32_t entry, std::uint32_t value, const std::string &car) {
    const std::uint32_t at = kObject + 0x26650 + 0x238 * test + 8 + 48 * entry;
    ps2::st32(at, value);
    ps2::st64(at + 8, car_id.at(car));
}

struct Checker {
    Evaluator evaluator;

    const Achievement &get(const std::string &id) const {
        for (const Achievement &a : evaluator.catalogue().achievements)
            if (a.id == id) return a;
        check(false, "no achievement " + id);
        std::abort();
    }
    void is(const std::string &id, std::uint32_t count, const char *when, const Race *race = nullptr) const {
        const std::uint32_t got = evaluator.progress(get(id), {.race = race});
        check(got == count, id + ", " + when + ": " + std::to_string(got) + " instead of " + std::to_string(count));
    }
    // Not met one step before, met at it, and still met when asked again.
    void turns(const std::string &id, std::uint32_t target, auto &&last_step) const {
        is(id, target - 1, "one step before");
        last_step();
        is(id, target, "at the last step");
        is(id, target, "asked again");
        check(evaluator.earned(get(id)), id + " is earned");
    }
};

int on_a_state(const char *path, const char *edits, Evaluator evaluator) {
    std::ifstream in(path, std::ios::binary);
    const std::vector<char> state((std::istreambuf_iterator<char>(in)), {});
    if (state.size() < kRamInState + ps2::kRamSize) return std::fprintf(stderr, "achievements-check: %s is not a state\n", path), 1;
    std::memcpy(ps2::g_ram, state.data() + kRamInState, ps2::kRamSize);
    const std::uint32_t career = ps2::ld32(kCareer);
    if (career >= ps2::kRamSize || ps2::ld32(career) != 0x00687E50) return std::fprintf(stderr, "achievements-check: no career in %s\n", path), 1;
    if (!evaluator.resolve()) return std::fprintf(stderr, "achievements-check: no disc tables in memory\n"), 1;
    for (const std::string &label : evaluator.missing()) std::printf("not on this disc: %s\n", label.c_str());
    if (edits) evaluator.set_edits(load_edits(edits));
    evaluator.read_edits();
    std::uint32_t earned = 0, all = 0;
    for (const Achievement &a : evaluator.catalogue().achievements) {
        const std::uint32_t n = evaluator.progress(a);
        const std::uint32_t played = evaluator.progress(a, {}, Results::Played);
        std::printf("%s %-22.*s %u / %u%s\n", n >= a.target ? "*" : " ", static_cast<int>(a.id.size()), a.id.data(), n, a.target,
                    played == n ? "" : (", " + std::to_string(played) + " without the save editor").c_str());
        earned += n >= a.target;
        ++all;
    }
    std::printf("%u of %u earned; the game's completion counts %u results\n", earned, all, evaluator.completion_total());
    return evaluator.missing().empty() ? 0 : 1;
}

// What a set's event needs to be won: its own unit for a championship, else every race.
std::vector<std::string> to_win(const std::string &event) {
    const std::string base = event.substr(0, event.size() - 2);
    if (!base.ends_with("00") && event.ends_with("00")) return {event};
    std::vector<std::string> out;
    for (int n = 1; n < 99; ++n) {
        const std::string label = base + (n < 10 ? "0" : "") + std::to_string(n);
        if (!unit.contains(label)) break;
        out.push_back(label);
    }
    if (out.empty()) out.push_back(event);
    return out;
}

std::string text_of(const std::string &path) {
    std::ifstream in(path, std::ios::binary);
    return std::string(std::istreambuf_iterator<char>(in), {});
}

void write(const std::string &path, const std::string &text) { std::ofstream(path, std::ios::binary) << text; }

// Which notices wait (#377), from an empty folder and back to one.
void check_notices(Evaluator &evaluator, const std::vector<std::string> &tests, const std::string &path) {
    const Catalogue &c = evaluator.catalogue();
    const auto happens = [&](Kept &kept, Notices &notices, bool career) { notices.add(c, kept, update(kept, evaluator, {}, "2026-12-23"), career); };
    const auto text = [](const std::optional<Notice> &n) {
        std::string out = !n ? "none" : n->career ? "career:" : "";
        if (n)
            for (const Achievement *a : n->of) out += (a == n->of.front() ? "" : "+") + std::string(a->id);
        return out + (n && n->editor ? " editor" : "");
    };
    const auto next = [&](Kept &kept, Notices &notices, const std::string &expected, const char *when) {
        const std::string got = text(notices.next(kept));
        check(got == expected, std::string("notice ") + when + ": " + got + " instead of " + expected);
    };
    const auto again = [&] { std::filesystem::remove(path), fresh(); };

    // One, and the medals' ladder beside something else: the ladder is one notice, the last.
    again();
    {
        Kept kept(path);
        Notices notices;
        happens(kept, notices, false);
        next(kept, notices, "none", "with nothing earned");
        add_day(1, 0, 2, car_id["civic_97"]);
        happens(kept, notices, false);
        check(!kept.find("first-keys")->shown, "waiting is not shown yet");
        next(kept, notices, "first-keys", "for one");
        check(kept.find("first-keys")->shown && text_of(path).find("first-keys 2026-12-23 shown") != std::string::npos, "taken is shown, in the file");
        next(kept, notices, "none", "twice");
        for (const std::string &test : tests) set_unit(test, 1, 9);
        set_unit("pr_gtworld_1000", 2, 0);
        happens(kept, notices, false);
        check(notices.waiting() == 2, "several wait");
        next(kept, notices, "world-champion", "for the first of several");
        next(kept, notices, "gold-license+silver-license+bronze-license", "for the three licenses");
        happens(kept, notices, false), happens(kept, notices, true);
        next(kept, notices, "none", "for a state or another card with the same");
    }
    // A step of the ladder at a time.
    again();
    for (const std::string &test : tests) set_unit(test, 1, 11);
    {
        Kept kept(path);
        Notices notices;
        happens(kept, notices, false);
        next(kept, notices, "bronze-license", "for bronze alone");
        for (const std::string &test : tests) set_unit(test, 1, 9);
        happens(kept, notices, false);
        next(kept, notices, "gold-license+silver-license", "for the rest of the ladder");
    }
    // A career already played: one summary, that a second load before it shows makes longer. The game closes before the notice of what comes next.
    again();
    add_day(1, 0, 2, car_id["civic_97"]);
    {
        Kept kept(path);
        Notices notices;
        happens(kept, notices, true);
        for (const std::string &test : tests) set_unit(test, 1, 10);
        happens(kept, notices, true);
        check(notices.waiting() == 1, "one summary for two loads");
        next(kept, notices, "career:silver-license+first-keys+bronze-license", "for a career, the highest level first");
        set_unit("pr_gtworld_1000", 2, 0);
        happens(kept, notices, false);
        check(notices.waiting() == 1, "an event after it has its own");
    }
    // The next session finds it with no notice shown: a summary, before what the first event earns.
    for (const std::string &test : tests) set_unit(test, 1, 9);
    {
        Kept kept(path);
        Notices notices;
        happens(kept, notices, false);
        next(kept, notices, "career:world-champion", "left from another session");
        next(kept, notices, "gold-license", "for the event itself");
        next(kept, notices, "none", "after both");
    }
    // The editor's tag is in the notice; losing it gives none.
    again();
    ps2::st32(kObject + 0x13DFC, 0xE00451B0);
    set_unit("pr_gtworld_1000", 2, 0);
    evaluator.set_edits({.results = {{0xE00451B0, unit.at("pr_gtworld_1000"), 15, 0}}, .cars = {}});
    {
        Kept kept(path);
        Notices notices;
        happens(kept, notices, true);
        next(kept, notices, "career:world-champion editor", "from the save editor");
        add_day(3, 2, 0, 1000 + unit.at("pr_gtworld_1010"));
        happens(kept, notices, false);
        check(!kept.find("world-champion")->editor, "the tag is gone");
        next(kept, notices, "none", "for a tag that goes");
    }
    evaluator.set_edits({});
    again();
    for (const std::string &test : tests) set_unit(test, 1, 9);
}

// The achievement for all the others, which counts the list and not the career.
void check_whole_list(Evaluator &evaluator, const std::vector<std::string> &tests, const std::string &path) {
    const Catalogue &c = evaluator.catalogue();
    const std::string last(c.achievements.back().id);
    check(c.achievements.back().when.kind == Kind::AchievementsEarned && c.achievements.back().target == c.achievements.size() - 1, "the last one needs every other");
    // Everything but the licenses, one with the Editor tag, and an id of a newer build, which does not count.
    std::filesystem::remove(path);
    fresh();
    Kept kept(path);
    Notices notices;
    kept.earn("from-the-future", "2026-12-23", false);
    for (const Achievement &a : c.achievements)
        if (a.when.kind != Kind::LicenseMedals && a.id != last) kept.earn(a.id, "2026-12-23", a.id == "world-champion"), kept.mark_shown(a.id);
    kept.mark_shown("from-the-future");
    const auto happens = [&](const char *date) {
        const auto news = update(kept, evaluator, {}, date);
        notices.add(c, kept, news, false);
        return news;
    };
    check(happens("2026-12-24").empty() && !kept.find(last), "three are missing");
    check(kept.progress(last) == c.achievements.size() - 4, "its progress, with a career that has nothing in it");
    for (const std::string &test : tests) set_unit(test, 1, 9);
    const auto news = happens("2026-12-25");
    check(news.size() == 4 && news.back().id == last && kept.find(last), "earned in the same moment as the last of the others");
    check(kept.find(last)->editor && kept.progress(last) == 0, "with the tag while one of them has it");
    const auto licenses = notices.next(kept), whole = notices.next(kept);
    check(licenses && licenses->of.size() == 3 && whole && whole->of.front()->id == last && whole->editor && !notices.waiting(), "its notice is the last");
    kept.clear_editor("world-champion");
    const auto cleared = happens("2026-12-26");
    check(cleared.size() == 1 && cleared[0].id == last && cleared[0].cleared && !kept.find(last)->editor, "the tag goes with the last of theirs");
    check(happens("2026-12-27").empty() && kept.find(last)->date == "2026-12-25", "once");
}

// The file of what was earned (#376), in a folder of its own.
void check_kept(Evaluator &evaluator, const std::vector<std::string> &tests) {
    namespace fs = std::filesystem;
    const fs::path dir = fs::temp_directory_path() / ("achievements-check-" + std::to_string(::getpid()));
    fs::create_directories(dir);
    const std::string path = dir / "achievements.txt";
    const auto start = [&] { fs::remove_all(dir), fs::create_directories(dir); };
    const auto look = [&](Kept &kept, const char *date) { return update(kept, evaluator, {}, date); };
    const auto file = [](const std::string &lines) {
        return "gt4-achievements 1\n# Written by the game; what each line holds is in gt4/achievements/README.md\n" + lines + "end\n";
    };
    ps2::st32(kCareer, 0);
    check(!career_in_memory(), "no career before the game builds it");
    ps2::st32(kCareer, kObject);
    ps2::st32(kObject, 0x00687E50);
    check(career_in_memory(), "a career in memory");

    // A first run: nothing earned, no file; then the first achievement, once.
    start();
    fresh();
    {
        Kept kept(path);
        check(look(kept, "2026-12-23").empty() && !fs::exists(path), "a new career writes nothing");
        add_day(1, 0, 2, car_id["civic_97"]);
        own(0, "civic_97", 160);
        const auto news = look(kept, "2026-12-23");
        check(news.size() == 1 && news[0].id == "first-keys" && !news[0].editor && !news[0].cleared, "the first used car");
        check(
            text_of(path) ==
                file(
                    "earned first-keys 2026-12-23 new\nprogress timeline 1\nprogress collector 1\nprogress out-of-space 1\nprogress private-dealership 1\nprogress nothing-left-to-prove 1\n"),
            "the file after it:\n" + text_of(path));
        const auto written = fs::last_write_time(path);
        check(look(kept, "2026-12-24").empty() && fs::last_write_time(path) == written, "nothing new: nothing is written");
        kept.mark_shown("first-keys");
        kept.save();
    }
    check(
        text_of(path) ==
            file(
                "earned first-keys 2026-12-23 shown\nprogress timeline 1\nprogress collector 1\nprogress out-of-space 1\nprogress private-dealership 1\nprogress nothing-left-to-prove 1\n"),
        "its notice was shown");

    // A state from before it, then a new career: the list stays, no news again.
    fresh();
    {
        Kept kept(path);
        check(look(kept, "2026-12-25").empty() && kept.find("first-keys"), "a state from before an achievement does not take it away");
        check(kept.progress("timeline") == 1, "a career with nothing in it leaves the progress");
        add_day(1, 0, 2, car_id["civic_97"]);
        check(look(kept, "2026-12-25").empty() && kept.find("first-keys")->date == "2026-12-23", "earned again: the first date stays, no news");
        own(0, "s500_63", 44), own(1, "civic_97", 160);
        look(kept, "2026-12-25");
        check(kept.progress("timeline") == 2, "the progress follows the career, with nothing earned");
    }
    check(Kept(path).progress("timeline") == 2, "and is in the file");

    // A career already played: everything at once.
    start();
    fresh();
    for (const std::string &test : tests) set_unit(test, 1, 9);
    {
        Kept kept(path);
        check(look(kept, "2026-12-23").size() == 3, "all gold earns the three licenses at once");
        check(text_of(path) ==
                  file("earned bronze-license 2026-12-23 new\nearned silver-license 2026-12-23 new\nearned gold-license 2026-12-23 new\nprogress nothing-left-to-prove 3\n"),
              "in the file");
    }

    check_notices(evaluator, tests, path);
    check_whole_list(evaluator, tests, path);

    // The Editor tag: B-1 to B-3 had silver, nothing and nothing before the editor made them gold.
    start();
    const std::uint32_t key = 0xE00451B0;
    ps2::st32(kObject + 0x13DFC, key);
    const auto edit = [&](std::uint32_t career, const std::string &label, std::uint32_t was, std::uint32_t now) { return Edit{career, unit.at(label), was, now}; };
    evaluator.set_edits({.results = {edit(key, tests[0], 10, 9), edit(key, tests[1], 15, 9), edit(key, tests[2], 15, 9)}, .cars = {}});
    const auto test_day = [&](const std::string &label, std::uint8_t result) { add_day(4, result, 14, 1000 + unit.at(label)); };
    {
        Kept kept(path);
        const auto news = look(kept, "2026-12-23");
        check(news.size() == 3 && news[0].editor && news[1].editor && news[2].editor, "what needs the editor's medals has the tag");
        check(text_of(path).find("earned bronze-license 2026-12-23 new editor\n") != std::string::npos, "in the file, too");
        test_day(tests[1], 11);
        check(look(kept, "2026-12-24").empty(), "one of two tests done in the game");
        test_day(tests[2], 9);
        const auto bronze = look(kept, "2026-12-25");
        check(bronze.size() == 1 && bronze[0].id == "bronze-license" && bronze[0].cleared && !bronze[0].editor, "bronze or better in both: the bronze tag goes");
        check(kept.find("bronze-license")->date == "2026-12-23" && kept.find("silver-license")->editor, "its date stays; silver keeps the tag");
        test_day(tests[1], 9);
        check(look(kept, "2026-12-26").size() == 1 && !kept.find("silver-license")->editor && kept.find("gold-license")->editor, "B-1 was silver before the editor");
        test_day(tests[0], 9);
        check(look(kept, "2026-12-27").size() == 1 && !kept.find("gold-license")->editor, "all three gold in the game");
        ps2::st32(kObject + kDiary + 8, 0);
        check(look(kept, "2026-12-28").empty() && !kept.find("gold-license")->editor, "a tag that is gone does not come back");
    }
    // The same results in another career, or changed by the game after the editor, are the player's.
    start();
    evaluator.set_edits({.results = {edit(key + 1, tests[0], 15, 9), edit(key, tests[1], 15, 11)}, .cars = {}});
    {
        Kept kept(path);
        for (const News &n : look(kept, "2026-12-23")) check(!n.editor, std::string(n.id) + " has no tag");
    }
    // Events and missions (#380) by the same lines: a championship's own result comes from the day of its last race.
    start();
    fresh();
    ps2::st32(kObject + 0x13DFC, key);
    set_unit("pr_gtworld_1000", 2, 0), set_unit("usl0m0001", 3, 0);
    evaluator.set_edits({.results = {edit(key, "pr_gtworld_1000", 15, 0), edit(key, "usl0m0001", 2, 0)}, .cars = {}});
    {
        Kept kept(path);
        check(look(kept, "2026-12-23").size() == 1 && kept.find("world-champion")->editor, "a championship from the editor");
        add_day(3, 0, 14, 1000 + unit.at("pr_gtworld_1010"));
        check(look(kept, "2026-12-23").empty(), "its last race won, but not the championship");
        add_day(3, 2, 0, 1000 + unit.at("pr_gtworld_1010"));
        check(look(kept, "2026-12-23").size() == 1 && !kept.find("world-champion")->editor, "the championship won in the game");
        const Achievement &missions = *std::ranges::find(evaluator.catalogue().achievements, "mission-accomplished", &Achievement::id);
        check(evaluator.progress(missions) == 1 && evaluator.progress(missions, {}, Results::Played) == 0, "a mission from the editor");
        add_day(5, 0, 15, 1000 + unit.at("usl0m0001"));
        evaluator.read_edits();
        check(evaluator.progress(missions, {}, Results::Played) == 1, "won in the game");
    }
    // A black car that the editor put in the garage is not the player's, until a day of the diary gets the same one in the same paint.
    fresh();
    ps2::st32(kObject + 0x13DFC, key);
    const char *black[] = {"_787b_91", "r92cp_92", "r390_race_98", "gt_one_race_exxon_99"};
    for (std::uint32_t i = 0; i < 4; ++i) own(i, black[i], 800, 1);
    evaluator.set_edits({.results = {}, .cars = {{key, car_id[black[3]], 1}, {key + 1, car_id[black[0]], 1}}});
    {
        Kept kept(path);
        look(kept, "2026-12-23");
        check(kept.find("shadows-of-le-mans") && kept.find("shadows-of-le-mans")->editor, "a black car from the editor");
        add_day(1, 0, 2, car_id[black[3]]);
        look(kept, "2026-12-24");
        check(kept.find("shadows-of-le-mans")->editor, "the same car bought in another paint");
        add_day(1, 1, 2, car_id[black[3]]);
        look(kept, "2026-12-25");
        check(!kept.find("shadows-of-le-mans")->editor, "bought in black");
    }
    // A prize car of an event that the editor won: the 100th model is the player's when the event is won in the game, or the model is bought.
    for (const bool bought : {false, true}) {
        start();
        fresh();
        ps2::st32(kObject + 0x13DFC, key);
        for (std::uint32_t i = 0; i < 99; ++i) ps2::st64(kObject + kGarage + 32 * i, 2000 + i), ps2::st64(kObject + kGarage + 32 * i + 8, 1);
        own(99, "a112_abarth_79", 69);
        for (const char *sunday : {"am_sunday_0001", "am_sunday_0002", "am_sunday_0003"}) set_unit(sunday, 2, 0);
        evaluator.set_edits({.results = {edit(key, "am_sunday_0003", 15, 0)}, .cars = {}});
        add_day(1, 0, 4, car_id["a112_abarth_79"]);
        Kept kept(path);
        look(kept, "2026-12-23");
        check(kept.find("collector") && kept.find("collector")->editor, "a prize car of the editor's win");
        if (bought) add_day(1, 0, 2, car_id["a112_abarth_79"]);
        else add_day(3, 0, 14, 1000 + unit.at("am_sunday_0003"));
        look(kept, "2026-12-24");
        check(!kept.find("collector")->editor, bought ? "the same model bought" : "the event won in the game");
    }
    evaluator.set_edits({});
    check(parse_edits("# note\nresult e00451b0 590 15 9\nresult e00451b0 591 9 11\nresult zz 1 2 3\ndays e00451b0 10 400\n").results.size() == 1, "the editor's lines");
    check(parse_edits("car e00451b0 296 1\ncar e00451b0 296\n").cars.size() == 1, "the editor's cars");
    check(load_edits(dir / "none.txt").results.empty(), "no file of the editor");

    // What this build does not know is kept, whatever changes.
    start();
    const std::string newer = "earned from-the-future 2027-01-01 shown editor star\nprogress another-one 12\nseason 3 winter\n";
    write(path, file(newer));
    fresh();
    add_day(1, 0, 2, car_id["civic_97"]);
    {
        Kept kept(path);
        look(kept, "2026-12-23");
    }
    check(
        text_of(path) ==
            file(
                "earned from-the-future 2027-01-01 shown editor star\nearned first-keys 2026-12-23 new\nprogress another-one 12\nprogress nothing-left-to-prove 1\nseason 3 winter\n"),
        "an unknown id, word and line:\n" + text_of(path));

    // Damaged files: set aside whole, never over an earlier one, and what still reads is kept.
    const std::string good = file("earned first-keys 2026-12-23 shown\n");
    int n = 0;
    for (const std::string &bad :
         {std::string(), std::string("\x00\xff\x07", 3), good.substr(0, good.size() - 4), good.substr(0, good.size() - 12),
          file("earned first-keys 2026-12-23 shown\nearned gold-license yesterday new\n"), file("earned first-keys 2026-12-23 shown\nprogress timeline -1\n")}) {
        write(path, bad);
        Kept kept(path);
        ++n;
        const std::string aside = path + ".damaged" + (n == 1 ? "" : "-" + std::to_string(n));
        check(text_of(aside) == bad && fs::exists(aside), "damaged file " + std::to_string(n) + " is set aside");
        const bool reads = bad.find("first-keys 2026-12-23 shown\n") != std::string::npos;
        check(kept.earned().size() == reads, "what reads in damaged file " + std::to_string(n));
        check(text_of(path) == (reads ? good : file("")), "a good file takes its place");
    }

    // A file that cannot be read or written never stops the game, and is not replaced.
    start();
    fs::create_directories(path);
    {
        Kept kept(path);
        kept.earn("first-keys", "2026-12-23", false);
        kept.save();
        check(kept.find("first-keys") && fs::is_directory(path), "in memory only");
    }
    fs::remove_all(dir);
}

}

// From 0 to 100 km/h: the time from the speeds a test goes through, then the limit.
void check_sprint(const Checker &c) {
    constexpr float kTo = 100 / 3.6f;
    // Still for `wait` seconds after the start, then a constant pull that takes `pull` to 100 km/h; the time it gives, 0 for none.
    const auto run = [](SprintTimer &timer, float wait, float pull, float from = 0) {
        float time = 0;
        for (int i = 0; i <= 600; ++i) {
            const float clock = static_cast<float>(i) / 60;
            if (const auto t = timer.step(clock, from + std::max(0.0f, clock - wait) * kTo / pull, kTo)) {
                check(time == 0, "one time for each standstill");
                time = *t;
            }
        }
        return time;
    };
    const auto near = [](float a, float b) { return std::abs(a - b) < 0.02f; };
    SprintTimer timer;
    check(near(run(timer, 0, 2.5f), 2.5f), "0 to 100 km/h from the start");
    check(near(run(timer, 4, 2.99f), 2.99f), "the wait on the line does not count");
    check(near(run(timer, 0, 9.5f), 9.5f), "a slow car");
    check(run(timer, 0, 20) == 0, "a car that never gets there");
    check(run(timer, 0, 2, 5) == 0, "a rolling start");
    // A state loaded in the middle of a run: what the car did before is not known.
    timer.step(0, 0, kTo), timer.step(1, 20, kTo), timer.forget();
    check(!timer.step(1.1f, 30, kTo), "no time after a state is loaded in the middle");
    timer.step(5, 0, kTo);
    check(timer.step(6, kTo, kTo).has_value(), "and one again once the car stood still");

    const auto earned = [&](float kmh, float seconds) {
        const Sprint sprint{.kmh = kmh, .seconds = seconds};
        return c.evaluator.earned(c.get("blink-of-an-eye"), {.sprint = &sprint});
    };
    check(earned(100, 2.99f), "blink-of-an-eye in 2.99 s");
    check(!earned(100, 3) && !earned(100, 3.5f), "blink-of-an-eye needs less than 3 s");
    check(!earned(80, 2), "blink-of-an-eye needs 100 km/h");
    c.is("blink-of-an-eye", 0, "no test");
}

// The hooks at the end of a race, called as the game calls them, with the game's three functions played by the test: who drove a championship and with which
// parts, also around a save state. The list is the hooks' own, in memory only, so what must not be earned comes first.
void check_hooks() {
    constexpr std::uint32_t kStack = 0x01F00000, kReturn = 0x0042F2A8, kStockParts = 0x5A5A5A5A;
    fresh();
    ps2::st32(kObject, 0x00687E50);
    own(0, "civic_97", 160);
    drive("civic_97", 100, 0, 0);
    const std::uint32_t day = take(16), meters = take(16), race = take(0xA00), cars = take(16), order = take(4), car = take(0x3500);
    ps2::st32(race + 0x60, cars), ps2::st32(cars, 6), ps2::st32(cars + 8, order), ps2::st32(order, car), ps2::st32(car + 0x3444, 5);
    const auto parts = [](std::uint32_t record, std::uint32_t bits) {
        for (std::uint32_t i = 0; i < 12; i += 4) ps2::st32(record + kPartsInRecord + i, bits);
    };
    const auto finish = [&](const std::string &label, std::uint8_t place, std::uint8_t series, bool player) {
        ps2::st32(day, 3 | place << 8 | series << 16);
        ps2::st32(day + 8, 1000 + unit.at(label));
        ps2::Cpu c{};
        ps2::set32(c.r[4], kObject + kDiary), ps2::set32(c.r[5], day), ps2::set32(c.r[29], kStack), ps2::set32(c.r[31], kReturn);
        int asked = 0;
        while (gt4::achievements_diary(c)) {
            check(++asked <= 3 && c.r[31].w[0] == 0x0042F0E0, "the game's functions return to the hook");
            if (c.pc == 0x00440EC8) parts(c.r[4].w[0], kStockParts);
        }
        check(c.r[4].w[0] == kObject + kDiary && c.r[5].w[0] == day && c.r[29].w[0] == kStack && c.r[31].w[0] == kReturn, "the append goes on as it was called");
        check(asked == (place == 0 || series == 0 ? 3 : 0), "only a race or a championship won asks the game");
        add_day(3, place, series, 1000 + unit.at(label));
        ps2::set32(c.r[18], kObject + kDiary), ps2::set32(c.r[19], day);
        gt4::achievements_day(c);
        ps2::st32(meters, player ? 3000 : 0), ps2::st32(meters + 4, player ? 0 : 3000);
        ps2::set32(c.r[17], race), ps2::set32(c.r[18], meters), ps2::set32(c.r[19], meters + 4);
        gt4::achievements_race(c);
    };
    // The Japan Championship from one of its races to the last, which ends second in the race and first overall.
    const auto championship = [&](int from, bool player) {
        for (int n = from; n <= 5; ++n) finish("jprjapan_050" + std::to_string(n), n == 5 ? 1 : 0, n == 5 ? 0 : kNoSeries, player);
    };
    const auto earned = [] {
        for (const Entry &e : list())
            if (e.achievement->id == "factory-fresh") return e.earned;
        return false;
    };
    parts(kObject + kDriven, kStockParts);
    championship(5, true);
    check(!earned(), "a championship seen only from its last race");
    championship(1, false);
    check(!earned(), "a championship in B-spec");
    parts(kObject + kDriven, kStockParts | 1);
    championship(1, true);
    check(!earned(), "a championship with a part bought");

    // A state from before a race that showed, loaded in the middle of a championship: the race no longer shows, and who drove before it is not known.
    parts(kObject + kDriven, kStockParts);
    const std::string state = std::filesystem::temp_directory_path() / ("achievements-check-" + std::to_string(::getpid()) + ".state");
    ps2::set_frame_count(20'000);
    check(ps2::save_state(state), "a state is saved");
    finish("jprjapan_0501", 0, kNoSeries, true);
    ps2::set_frame_count(100'000);
    ps2::note_race();
    check(ps2::race_shows(), "a race shows");
    const bool loaded = ps2::load_state(state);
    std::filesystem::remove(state);
    check(loaded && ps2::frame_count() == 20'000, "the state is loaded");
    check(!ps2::race_shows(), "the race from before the load no longer shows");
    championship(2, true);
    check(!earned(), "a championship whose first races were before the state");

    championship(1, true);
    check(earned(), "a championship won on points, without its last race");
}

int main(int argc, char **argv) {
    std::string error;
    Catalogue catalogue = parse(catalogue_text(), error);
    if (!error.empty()) return std::fprintf(stderr, "achievements-check: the catalogue: %s\n", error.c_str()), 1;
    if (argc > 1) return on_a_state(argv[1], argc > 2 ? argv[2] : nullptr, Evaluator(std::move(catalogue)));

    check(catalogue.achievements.size() == 50, "50 achievements");
    for (const char *wrong : {"en = no block", "[a]\nlevel = tin", "[a]\nlevel = gold\nwhen = nothing", "[a]\nlevel = gold\nwhen = win of=race ps-below=x",
                              "[a]\nlevel = gold\nwhen = events-won set=none", "[set a]\nof = horses"}) {
        error.clear();
        check(parse(wrong, error).achievements.empty() && !error.empty(), std::string("a mistake is refused: ") + wrong);
    }

    // The tables. Championships get as many races as their label says, single events three or, when the label is a race's own, that one.
    std::vector<std::pair<std::string, std::uint32_t>> races, cars;
    std::vector<std::vector<std::uint8_t>> race_rows, car_rows;
    const auto add_race = [&](const std::string &label) {
        if (!unit.emplace(label, static_cast<std::uint32_t>(races.size())).second) return;
        races.emplace_back(label, 1000 + static_cast<std::uint32_t>(races.size()));
        race_rows.push_back({0, 0});
    };
    for (const Set &set : catalogue.sets)
        if (set.of == Of::Events)
            for (const std::string_view member : set.members) {
                const std::string event(member), base = event.substr(0, event.size() - 2);
                const int of_series = std::atoi(event.substr(event.size() - 4, 2).c_str()), count = event.ends_with("01") ? 1 : of_series ? of_series : 3;
                if (event.ends_with("00") && of_series) add_race(event);
                for (int n = 1; n <= count; ++n) add_race(base + (n < 10 ? "0" : "") + std::to_string(n));
            }
    const auto add_series = [&](const std::string &name, int count) {
        for (int n = 1; n <= count; ++n) add_race(name + "00" + (n < 10 ? "0" : "") + std::to_string(n));
    };
    for (const char *license : {"usl0b", "usl0a", "uslib", "uslia", "usl0s"}) add_series(license, 16);
    add_series("usl0c", 5);
    add_series("usl0m", 34);
    check(races.size() <= 768, "the races fit the save");
    const std::pair<const char *, std::uint16_t> models[] = {
        {"kpgc10_skyline_gtr_70", 1970},
        {"kpgc110_skyline_gtr_73", 1973},
        {"r32_skyline_gtr_89", 1989},
        {"r33_gtr_97", 1997},
        {"r34_gtr_02", 2002},
        {"r32_skyline_gts_89", 1989},
        {"s500_63", 1963},
        {"model_t_15", 1915},
        {"civic_97", 1997},
        {"_787b_91", 1991},
        {"a112_abarth_79", 1979},
        {"lupo_14_02", 2002},
        {"r92cp_92", 1992},
        {"r390_race_98", 1998},
        {"gt_one_race_exxon_99", 1999},
    };
    for (const auto &[label, year] : models) {
        const std::uint32_t id = 50 + static_cast<std::uint32_t>(cars.size());
        car_id[label] = id;
        cars.emplace_back(label, id);
        std::vector<std::uint8_t> row(24, 7);
        row[12] = static_cast<std::uint8_t>(year);
        row[13] = static_cast<std::uint8_t>(year >> 8);
        car_rows.push_back(row);
    }

    Checker c{Evaluator(std::move(catalogue))};
    check(!c.evaluator.resolve(), "no tables in memory yet");
    make_table(kRace, races, race_rows);
    make_table(kGenericCar, cars, car_rows);
    ps2::st32(kCareer, kObject);
    check(c.evaluator.resolve(), "the tables are read");
    check(c.evaluator.missing().empty(), c.evaluator.missing().empty() ? "" : "missing " + c.evaluator.missing().front());

    fresh();
    for (const Achievement &a : c.evaluator.catalogue().achievements) c.is(std::string(a.id), 0, "a new career");

    // Licenses: a better medal counts for the ones below; passing without a medal counts for none.
    std::vector<std::string> tests;
    for (const char *license : {"usl0b", "usl0a", "uslib", "uslia", "usl0s"})
        for (int n = 1; n <= 16; ++n) tests.push_back(std::string(license) + "00" + (n < 10 ? "0" : "") + std::to_string(n));
    for (std::size_t i = 1; i < tests.size(); ++i) set_unit(tests[i], 1, 11);
    set_unit(tests[0], 1, 12);
    c.turns("bronze-license", 80, [&] { set_unit(tests[0], 1, 9); });
    c.is("silver-license", 1, "one gold");
    for (const std::string &test : tests) set_unit(test, 1, 9);
    set_unit(tests[7], 1, 10);
    c.is("silver-license", 80, "all but one gold");
    c.turns("gold-license", 80, [&] { set_unit(tests[7], 1, 9); });
    c.is("strong-coffee", 0, "the licenses are not the Coffee Breaks");
    for (int n = 1; n <= 4; ++n) set_unit("usl0c000" + std::to_string(n), 1, n == 1 ? 12 : 9);
    c.turns("strong-coffee", 5, [&] { set_unit("usl0c0005", 1, 12); });

    // Missions: only first place; a set is complete with all of its missions.
    const auto mission = [&](int n, std::uint32_t place) { set_unit(std::string("usl0m00") + (n < 10 ? "0" : "") + std::to_string(n), 3, place); };
    for (int n = 1; n <= 9; ++n) mission(n, 0);
    mission(10, 1);
    c.turns("first-mission", 1, [&] { mission(10, 0); });
    for (int n = 11; n <= 23; ++n) mission(n, 0);
    c.turns("mission-underway", 3, [&] { mission(24, 0); });
    for (int n = 25; n <= 33; ++n) mission(n, 0);
    c.turns("mission-accomplished", 34, [&] { mission(34, 0); });

    // Events, every set: the last race, or a championship's own result.
    for (const Achievement &a : c.evaluator.catalogue().achievements) {
        if (a.when.kind != Kind::EventsWon || a.target == 1) continue;
        const Set &set = c.evaluator.catalogue().sets[static_cast<std::size_t>(a.when.set)];
        check(set.members.size() == a.target, std::string(a.id) + " counts its whole set");
        fresh();
        std::string last;
        for (const std::string_view event : set.members)
            for (const std::string &race : to_win(std::string(event))) set_unit(last = race, 2, 0);
        set_unit(last, 2, 1);
        c.turns(std::string(a.id), a.target, [&] { set_unit(last, 2, 0); });
    }
    fresh();
    for (int n = 1; n <= 10; ++n) set_unit(std::string("pr_gtworld_10") + (n < 10 ? "0" : "") + std::to_string(n), 2, 0);
    c.is("world-champion", 0, "every race won, but not the championship");
    c.turns("world-champion", 1, [&] { set_unit("pr_gtworld_1000", 2, 0); });
    c.turns("king-of-formula", 1, [&] { set_unit("ex_formula_1500", 2, 0); });
    c.turns("all-nighter", 1, [&] { set_unit("en_sarthe24h_0001", 2, 0); });

    // The whole game: licenses do not count, and one result missing is not 100%.
    fresh();
    std::uint32_t total = 0;
    std::string some;
    for (const auto &[label, u] : unit)
        if (!label.starts_with("usl") || label.starts_with("usl0m")) set_unit(some = label, label.starts_with("usl") ? 3 : 2, 0), ++total;
    check(c.evaluator.completion_total() == total, "the completion counts " + std::to_string(total));
    set_unit("am_sunday_0002", 2, 2);
    c.turns("legendary", 100, [&] { set_unit("am_sunday_0002", 2, 0); });
    // The steps on the way: the first result that reaches the part, and not the one before it.
    for (const auto &[step, percent] : {std::pair{"getting-serious", 25u}, std::pair{"halfway-there", 50u}}) {
        fresh();
        std::uint32_t won = 0;
        const std::uint32_t needed = (total * percent + 99) / 100;
        for (const auto &[label, u] : unit) {
            if (label.starts_with("usl") && !label.starts_with("usl0m")) continue;
            const auto win = [&] { set_unit(label, label.starts_with("usl") ? 3 : 2, 0); };
            if (++won < needed) win();
            if (won == needed) c.turns(step, percent, win);
        }
    }

    fresh();
    ps2::st64(kObject + 0x3B8, 4'999'999);
    c.turns("the-long-road", 5000, [&] { ps2::st64(kObject + 0x3B8, 5'000'000); });

    // The garage.
    fresh();
    own(0, "s500_63", 44), own(1, "kpgc10_skyline_gtr_70", 160), own(2, "r32_skyline_gts_89", 215), own(3, "civic_97", 162.2f), own(4, "model_t_15", 20);
    c.turns("timeline", 5, [&] { own(999, "r34_gtr_02", 280); });
    c.is("bloodline", 2, "a GTS is not a GT-R");
    own(5, "kpgc110_skyline_gtr_73", 160), own(6, "r33_gtr_97", 280);
    c.turns("bloodline", 5, [&] { own(7, "r32_skyline_gtr_89", 280); });
    ps2::st32(kObject + kGarage + 32 * 7 + 8, 0);
    c.is("bloodline", 4, "a sold car keeps its place, not in use");
    own(8, "civic_97", 1000);
    c.turns("raw-power", 1, [&] { own(8, "civic_97", 1000.5f); });
    // The black race cars: the ordinary one, in another paint, is not one of them.
    own(20, "_787b_91", 803, 1), own(21, "r92cp_92", 953, 1), own(22, "r390_race_98", 800, 1), own(23, "gt_one_race_exxon_99", 776);
    c.is("shadows-of-le-mans", 3, "a GT-ONE that is not black");
    c.turns("shadows-of-le-mans", 4, [&] { own(24, "gt_one_race_exxon_99", 776, 1); });
    // Different models, whatever the paint; the table does not matter.
    fresh();
    const auto model = [&](std::uint32_t place, std::uint32_t id, std::uint32_t paint = 0) {
        ps2::st64(kObject + kGarage + 32 * place, id);
        ps2::st64(kObject + kGarage + 32 * place + 8, 1u | paint << 2);
    };
    for (std::uint32_t i = 0; i < 499; ++i) model(i, 2000 + i);
    model(600, 2000, 3);
    c.is("collector", 100, "499 models");
    c.is("out-of-space", 250, "499 models");
    c.turns("private-dealership", 500, [&] { model(601, 2600); });
    fresh();
    add_day(1, 0, 1, car_id["civic_97"]), add_day(3, 0, 2, 1000), add_day(1, 0, 4, car_id["s500_63"]);
    c.turns("first-keys", 1, [&] { add_day(1, 0, 2, car_id["s500_63"]); });

    // The machine tests.
    fresh();
    machine_test(0, 0, 13'000, "civic_97"), machine_test(1, 3, 25'000, "civic_97"), machine_test(2, 0, std::bit_cast<std::uint32_t>(300.0f / 3.6f), "s500_63");
    machine_test(3, 0, 13'000, "civic_97");
    c.is("300-club", 0, "300 km/h is not past 300");
    c.turns("spec-sheet", 3, [&] { machine_test(2, 1, std::bit_cast<std::uint32_t>(50.0f), "civic_97"); });
    c.turns("300-club", 1, [&] { machine_test(2, 0, std::bit_cast<std::uint32_t>(83.5f), "s500_63"); });
    c.turns("400-club", 1, [&] { machine_test(2, 0, std::bit_cast<std::uint32_t>(111.2f), "s500_63"); });

    // The way of racing: each fact alone, then B-spec, a lost race, and no race at all.
    fresh();
    const auto id = [&](const char *label) { return 1000 + unit.at(label); };
    const Race won{.id = id("am_sunday_0001"), .place = 0, .player = true, .series_player = true, .ps = 150};
    Race race = won;
    const auto needs_the_player = [&](const char *a) {
        c.is(a, 1, "met", &race);
        c.is(a, 0, "no race");
        Race other = race;
        other.player = other.series_player = false;
        c.is(a, 0, "in B-spec", &other);
        other = race;
        other.place = 1, other.series = other.series == 0 ? 1 : other.series;
        c.is(a, 0, "second place", &other);
    };
    drive("civic_97", 90'000, 0, 0);
    for (const char *a : {"factory-fresh", "featherweight", "museum-piece", "first-love", "used-and-abused", "sloppy-owner"}) c.is(a, 0, "an ordinary win", &race);
    race.ps = 100;
    c.is("featherweight", 0, "100 PS", &race);
    race.ps = 0;
    c.is("featherweight", 0, "a car that hides its power", &race);
    race.ps = 99.9f;
    needs_the_player("featherweight");
    race = won;
    drive("kpgc10_skyline_gtr_70", 0, 0, 0);
    c.is("museum-piece", 0, "a car of 1970", &race);
    drive("s500_63", 0, 0, 0);
    needs_the_player("museum-piece");
    drive("civic_97", 90'001, 0, 0);
    needs_the_player("used-and-abused");
    drive("civic_97", 0, 5'001, 0.79f);
    c.is("sloppy-owner", 0, "not dirty enough", &race);
    drive("civic_97", 0, 5'000, 0.8f);
    c.is("sloppy-owner", 0, "the oil not old enough", &race);
    drive("civic_97", 0, 5'001, 0.8f);
    needs_the_player("sloppy-owner");
    race.stock = true;
    c.is("factory-fresh", 0, "a race is not a championship", &race);
    race.series = 0, race.id = id("jprjapan_0505");
    needs_the_player("factory-fresh");
    race.place = 3;
    c.is("factory-fresh", 1, "the championship won without the last race", &race);
    race.series_player = false;
    c.is("factory-fresh", 0, "an earlier race of it was in B-spec", &race);
    race = won;
    race.series = 0, race.id = id("pr_gtworld_1010");
    c.is("first-love", 0, "no first car in the diary", &race);
    add_day(4, 9, 14, 1), add_day(1, 0, 2, car_id["civic_97"]), add_day(1, 0, 1, car_id["s500_63"]);
    needs_the_player("first-love");
    race.id = id("jprjapan_0505");
    c.is("first-love", 0, "a championship of another hall", &race);
    race.id = id("pr_gtworld_1010");
    drive("s500_63", 0, 0, 0);
    c.is("first-love", 0, "the second car", &race);
    drive("civic_97", 0, 0, 0);
    ps2::st32(kObject + kDiary + 8, 2922);
    c.is("first-love", 0, "a full diary has lost its first days", &race);
    race.ps = 1001;
    c.is("raw-power", 1, "the car just raced", &race);

    // A comeback: last on the grid of any size, for enough points.
    race = won;
    race.start = 5, race.cars = 6, race.points = 100;
    needs_the_player("last-to-first");
    race.points = 99;
    c.is("last-to-first", 0, "99 points", &race);
    race.points = 200, race.start = 4;
    c.is("last-to-first", 0, "started fifth of six", &race);
    race.start = 0, race.cars = 1;
    c.is("last-to-first", 0, "alone on the track", &race);
    race.start = 1, race.cars = 2;
    c.is("last-to-first", 1, "second of two", &race);

    check_sprint(c);

    check(c.evaluator.series_race(id("pr_gtworld_1001")) == 1 && c.evaluator.series_race(id("pr_gtworld_1010")) == 10, "a race's place in its championship");
    check(c.evaluator.series_race(id("am_sunday_0002")) == 0 && c.evaluator.series_race(5) == 0, "a single race is in no championship");
    check_hooks();
    check_kept(c.evaluator, tests);
    std::printf("achievements-check: %d checks passed\n", checks);
    return 0;
}
