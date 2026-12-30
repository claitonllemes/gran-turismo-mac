// speed-tests-check: the recorder of the Power & Speed tests (speed_tests.hpp) on made-up runs, and the text of its file. Prints what differs; exits 1 if
// anything does.

#include "gt4/speed_tests.hpp"

#include <algorithm>
#include <cstdio>

namespace {

int g_failures = 0;

void check(bool ok, const char *what) {
    if (ok) return;
    ++g_failures;
    std::fprintf(stderr, "speed-tests-check: %s\n", what);
}

}

int main() {
    using namespace gt4::speed_tests;
    std::vector<Entry> ranking{{.test = 0, .value = 12000, .date = 1, .car = 7}};
    Recorder r([&] { return ranking; });
    // A run at 60 steps a second that gains 10 m/s each second.
    const auto drive = [&](float seconds) {
        std::optional<Run> last = r.step(0, 0);
        for (int n = 1; static_cast<float>(n) / 60 <= seconds; ++n) r.step(static_cast<float>(n) / 60, static_cast<float>(n) / 6);
        return last;
    };
    check(!drive(2), "nothing before the first run");
    check(!r.over(), "a run that the ranking did not take is not kept");
    ranking.insert(ranking.begin(), {.test = 0, .value = 9000, .date = 2, .car = 9});
    // Another run starts: the one before it is over.
    const std::optional<Run> run = drive(1);
    check(run && run->entry == ranking.front(), "the run is the ranking's new entry");
    check(run && run->speeds.size() == 21, "a speed each tenth of a second");
    check(run && run->speeds[0] == 0 && run->speeds[10] == 360 && run->speeds[20] == 720, "the speeds are in tenths of km/h");
    check(!r.over(), "the entry of the run before is not this one's");
    ranking.push_back({.test = 2, .value = 5, .date = 3, .car = 9});
    check(r.over().has_value(), "a run is over when the player leaves");
    check(!r.over(), "and only once");
    // Not from its start: a state loaded in the middle of a run.
    drive(3);
    r.step(1, 10);
    r.step(1.5f, 15);
    ranking.push_back({.test = 1, .value = 6, .date = 4, .car = 9});
    check(!r.over(), "a run seen only in part is not kept");

    const Run one{.entry = {.test = 2, .value = 0x42f66ffb, .date = 0, .car = 0x128}, .speeds = {0, 105}};
    std::string text = with_run("", one);
    check(text.ends_with("\nrun 2 128 42f66ffb 0 105\n") && text.starts_with("gt4-speed-tests 1\n"), "the file's lines");
    check(with_run(text, one) == text, "the same run is there once");
    for (std::uint32_t n = 0; n < 250; ++n) text = with_run(text, {.entry = {.test = 0, .value = n + 1, .date = 0, .car = 1}, .speeds = {0}});
    check(static_cast<int>(std::count(text.begin(), text.end(), '\n')) == 202 && text.find("42f66ffb") == std::string::npos, "the older runs go");
    if (!g_failures) std::puts("speed-tests-check: ok");
    return g_failures ? 1 : 0;
}
