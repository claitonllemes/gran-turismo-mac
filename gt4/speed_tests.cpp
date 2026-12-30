#include "gt4/speed_tests.hpp"

#include "gt4/achievements/evaluate.hpp"

#include "ps2/memory.hpp"
#include "ps2/system.hpp"

#include <algorithm>
#include <cerrno>
#include <cstdio>
#include <cstring>
#include <fstream>
#include <sstream>
#include <unistd.h>

namespace gt4::speed_tests {

namespace {

// The machine tests' rankings in the career: a table each, its ten entries from + 8.
constexpr std::uint32_t kRankings = 0x26650, kTable = 0x238, kEntry = 48, kTests = 4, kEntries = 10;
constexpr float kEach = 0.1f;           // seconds between two speeds
constexpr std::size_t kMost = 6000;     // speeds in a run: ten minutes
constexpr std::size_t kRuns = 200;      // runs in the file; the rankings hold 40
constexpr const char *kHeader = "gt4-speed-tests 1";

std::vector<Entry> rankings() {
    std::vector<Entry> all;
    if (!achievements::career_in_memory()) return all;
    const std::uint32_t first = ps2::ld32(achievements::kCareer) + kRankings + 8;
    for (std::uint32_t test = 0; test < kTests; ++test)
        for (std::uint32_t n = 0; n < kEntries; ++n) {
            const std::uint32_t at = first + kTable * test + kEntry * n;
            const Entry e{.test = test, .value = ps2::ld32(at), .date = ps2::ld32(at + 4), .car = ps2::ld32(at + 8)};
            if (e.car != 0xFFFFFFFF && e.value != 0) all.push_back(e);
        }
    return all;
}

Recorder &recorder() {
    static Recorder r(&rankings);
    return r;
}

void keep(const std::optional<Run> &run) {
    const std::string &path = ps2::g_options.speed_tests_path;
    if (!run || path.empty()) return;
    std::ostringstream old;
    if (std::ifstream file(path, std::ios::binary); file) old << file.rdbuf();
    const std::string text = with_run(old.str(), *run), partial = path + ".partial";
    std::FILE *f = std::fopen(partial.c_str(), "wb");
    bool good = f && std::fwrite(text.data(), 1, text.size(), f) == text.size() && std::fflush(f) == 0 && ::fsync(::fileno(f)) == 0;
    if (f) good &= std::fclose(f) == 0;
    good = good && std::rename(partial.c_str(), path.c_str()) == 0;
    if (good) std::fprintf(stderr, "[speed tests] test %u, car %u: %zu speeds\n", run->entry.test, run->entry.car, run->speeds.size());
    else std::fprintf(stderr, "[speed tests] cannot write %s: %s\n", path.c_str(), std::strerror(errno));
}

}

std::optional<Run> Recorder::step(float clock, float speed) {
    std::optional<Run> last;
    if (clock <= 0 && (!on_ || clock_ > 0)) {
        last = over();
        before_ = ranking_();
        speeds_.clear();
        on_ = true;
    } else if (clock < clock_) {
        on_ = false; // a state loaded in the middle of a run
    }
    if (on_) {
        for (float at; speeds_.size() < kMost && (at = kEach * static_cast<float>(speeds_.size())) <= clock;) {
            const float part = clock > clock_ ? (at - clock_) / (clock - clock_) : 1.0f;
            const float kmh = (speed_ + (speed - speed_) * std::clamp(part, 0.0f, 1.0f)) * 3.6f;
            speeds_.push_back(static_cast<std::uint16_t>(std::clamp(kmh * 10.0f + 0.5f, 0.0f, 65535.0f)));
        }
    }
    clock_ = clock;
    speed_ = speed;
    return last;
}

std::optional<Run> Recorder::over() {
    if (!on_ || clock_ <= 0) return std::nullopt;
    for (const Entry &e : ranking_()) {
        if (std::ranges::find(before_, e) != before_.end()) continue;
        on_ = false;
        return Run{.entry = e, .speeds = std::move(speeds_)};
    }
    return std::nullopt;
}

std::string with_run(const std::string &text, const Run &run) {
    char key[64];
    std::snprintf(key, sizeof key, "run %u %x %x ", run.entry.test, run.entry.car, run.entry.value);
    std::vector<std::string> runs;
    std::istringstream lines(text);
    for (std::string line; std::getline(lines, line);)
        if (line.starts_with("run ") && !line.starts_with(key)) runs.push_back(std::move(line));
    if (runs.size() >= kRuns) runs.erase(runs.begin(), runs.end() - (kRuns - 1));
    std::string out = std::string(kHeader) + "\n# Written by the game; what each line holds is in gt4/speed_tests.hpp\n";
    for (const std::string &line : runs) out += line + "\n";
    out += key;
    for (std::size_t n = 0; n < run.speeds.size(); ++n) out += (n ? " " : "") + std::to_string(run.speeds[n]);
    return out + "\n";
}

void step(float clock, float speed, bool driving) {
    if (driving) keep(recorder().step(clock, speed));
}

void over() { keep(recorder().over()); }

void forget() { recorder().forget(); }

}
