#include "gt4/achievements/catalogue.hpp"

#include <charconv>
#include <cstdlib>
#include <utility>

// The file itself, in the library's read-only data. CMakeLists.txt gives its path and builds this file again when it changes.
asm(".section __TEXT,__const\n"
    ".globl _gt4_catalogue_begin\n_gt4_catalogue_begin:\n"
    ".incbin \"" GT4_CATALOGUE "\"\n"
    ".globl _gt4_catalogue_end\n_gt4_catalogue_end:\n"
    ".byte 0\n"
    ".text\n");
extern "C" const char gt4_catalogue_begin[], gt4_catalogue_end[];

namespace gt4::achievements {

namespace {

using Text = std::string_view;

Text trim(Text s) {
    while (!s.empty() && (s.front() == ' ' || s.front() == '\t')) s.remove_prefix(1);
    while (!s.empty() && (s.back() == ' ' || s.back() == '\t' || s.back() == '\r')) s.remove_suffix(1);
    return s;
}

// The part of `s` before `separator`; `s` keeps the rest.
Text cut(Text &s, char separator) {
    const std::size_t at = s.find(separator);
    const Text head = s.substr(0, at);
    s = at == Text::npos ? Text{} : s.substr(at + 1);
    return head;
}

struct Block {
    Text name;
    std::vector<std::pair<Text, Text>> keys;

    Text get(Text key) const {
        for (const auto &[k, v] : keys)
            if (k == key) return v;
        return {};
    }
    std::vector<Text> list(Text key) const {
        std::vector<Text> out;
        for (const auto &[k, v] : keys)
            if (k == key)
                for (Text rest = v; !rest.empty();) out.push_back(trim(cut(rest, '|')));
        return out;
    }
};

constexpr std::pair<Text, Kind> kKinds[] = {
    {"events-won", Kind::EventsWon},
    {"license-medals", Kind::LicenseMedals},
    {"coffee-breaks", Kind::CoffeeBreaks},
    {"missions-completed", Kind::MissionsCompleted},
    {"mission-sets", Kind::MissionSets},
    {"a-spec-km", Kind::ASpecKm},
    {"game-percent", Kind::GamePercent},
    {"course-tests-one-car", Kind::CourseTestsOneCar},
    {"car-decades", Kind::CarDecades},
    {"cars-owned", Kind::CarsOwned},
    {"car-models", Kind::CarModels},
    {"used-car-bought", Kind::UsedCarBought},
    {"win", Kind::Win},
    {"top-speed", Kind::TopSpeed},
    {"car-power", Kind::CarPower},
    {"acceleration", Kind::Acceleration},
    {"achievements-earned", Kind::AchievementsEarned},
};

int find_set(const Catalogue &c, Text id) {
    for (std::size_t i = 0; i < c.sets.size(); ++i)
        if (c.sets[i].id == id) return static_cast<int>(i);
    return -1;
}

std::optional<float> number(Text s) {
    const std::string copy(s);
    char *end = nullptr;
    const float v = std::strtof(copy.c_str(), &end);
    if (copy.empty() || *end) return std::nullopt;
    return v;
}

bool whole(Text s, std::uint32_t &out) {
    const auto [end, error] = std::from_chars(s.data(), s.data() + s.size(), out);
    return error == std::errc{} && end == s.data() + s.size();
}

// `win of=race ps-below=100`. False with the word that is wrong in `error`.
bool condition(Text text, const Catalogue &c, Condition &out, std::string &error) {
    const Text name = cut(text, ' ');
    const auto *kind = std::begin(kKinds);
    while (kind != std::end(kKinds) && kind->first != name) ++kind;
    if (kind == std::end(kKinds)) return error = "unknown condition " + std::string(name), false;
    out.kind = kind->second;
    const std::pair<Text, std::optional<float> *> numbers[] = {
        {"ps-below", &out.ps_below}, {"year-before", &out.year_before}, {"km-over", &out.km_over}, {"dirt-from", &out.dirt_from},         {"oil-km-over", &out.oil_km_over},
        {"kmh-over", &out.kmh_over}, {"ps-over", &out.ps_over},         {"to-kmh", &out.to_kmh},   {"seconds-below", &out.seconds_below}, {"a-spec-points-from", &out.points_from},
    };
    while (!(text = trim(text)).empty()) {
        Text value = cut(text, ' ');
        const std::string word(value);
        const Text key = cut(value, '=');
        bool good = false;
        for (const auto &[known, place] : numbers)
            if (key == known) good = value == "?" ? (out.unknown = true) : (*place = number(value)).has_value();
        if (key == "from") good = whole(value, out.from);
        if (key == "to") good = whole(value, out.to);
        if (key == "paint") good = whole(value, out.paint.emplace());
        if (key == "set") good = (out.set = find_set(c, value)) >= 0;
        if (key == "medal") good = (out.medal = value == "gold" ? 9 : value == "silver" ? 10 : value == "bronze" ? 11 : 0) != 0;
        if (key == "of") good = (out.championship = value == "championship") || value == "race";
        if (key == "driver") good = out.player = value == "player";
        if (key == "car") good = out.first_car = value == "first";
        if (key == "parts") good = out.stock = value == "none";
        if (key == "start") good = out.started_last = value == "last";
        if (!good) return error = word, false;
    }
    return true;
}

}

std::string_view catalogue_text() { return {gt4_catalogue_begin, static_cast<std::size_t>(gt4_catalogue_end - gt4_catalogue_begin)}; }

Catalogue parse(std::string_view text, std::string &error) {
    std::vector<Block> blocks;
    for (int n = 1; !text.empty(); ++n) {
        Text line = trim(cut(text, '\n'));
        if (line.empty() || line.front() == '#') continue;
        if (line.front() == '[' && line.back() == ']') {
            blocks.push_back({line.substr(1, line.size() - 2), {}});
            continue;
        }
        const bool pair = line.find('=') != Text::npos && !blocks.empty();
        const Text key = trim(cut(line, '='));
        if (!pair) return error = "line " + std::to_string(n), Catalogue{};
        blocks.back().keys.emplace_back(key, trim(line));
    }
    Catalogue c;
    constexpr Text kSet = "set ";
    const auto fail = [&](const Block &b, const std::string &what) {
        error = "[" + std::string(b.name) + "] " + what;
        return Catalogue{};
    };
    // Sets first: a condition names one, and one includes only sets above it.
    for (const Block &b : blocks) {
        if (!b.name.starts_with(kSet)) continue;
        const Text of = b.get("of");
        if (of != "events" && of != "missions" && of != "cars") return fail(b, "of");
        Set set{trim(b.name.substr(kSet.size())), of == "events" ? Of::Events : of == "missions" ? Of::Missions : Of::Cars, b.list("members")};
        for (const Text id : b.list("includes")) {
            const int other = find_set(c, id);
            if (other < 0) return fail(b, "includes");
            const auto &more = c.sets[other].members;
            set.members.insert(set.members.end(), more.begin(), more.end());
        }
        c.sets.push_back(std::move(set));
    }
    for (const Block &b : blocks) {
        if (b.name.starts_with(kSet)) continue;
        const Text level = b.get("level");
        Achievement a{b.name, Level::Bronze, b.get("en"), b.get("pt"), b.get("en.how"), b.get("pt.how"), {}, 1};
        if (level == "silver") a.level = Level::Silver;
        else if (level == "gold") a.level = Level::Gold;
        else if (level == "legendary") a.level = Level::Legendary;
        else if (level != "bronze") return fail(b, "level");
        std::string what;
        if (!condition(b.get("when"), c, a.when, what)) return fail(b, "when: " + what);
        if (const Text target = b.get("target"); !target.empty() && !whole(target, a.target)) return fail(b, "target");
        c.achievements.push_back(a);
    }
    return c;
}

}
