#pragma once

// The speed over a Power & Speed test, for the launcher's chart. The save keeps only the result of the ten best runs of each test, so the run is recorded
// here, and written to `speed-tests.txt` in the GT4 folder (`--speed-tests`) when the game puts it in its ranking. The game is the file's only writer:
//
//     gt4-speed-tests 1
//     run <test> <car> <value> <speed> <speed> ...
//
// The test is 0 for 400 m, 1 for 1,000 m, 2 for top speed, 3 for Las Vegas; the car's id and the value are the ranking's own, in hexadecimal, so that a run
// is known by them; the speeds are in tenths of km/h, one each tenth of a second from the green light.

#include <array>
#include <cstdint>
#include <functional>
#include <optional>
#include <string>
#include <utility>
#include <vector>

namespace gt4::speed_tests {

struct Entry {
    std::uint32_t test, value, date, car;
    bool operator==(const Entry &) const = default;
};

struct Run {
    Entry entry;
    std::vector<std::uint16_t> speeds;
};

// Watches the steps of the tests. `ranking` reads the game's rankings: a run is over when they have an entry that was not there at its start.
class Recorder {
public:
    explicit Recorder(std::function<std::vector<Entry>()> ranking) : ranking_(std::move(ranking)) {}

    // One step: the test's clock in seconds, 0 until the green light, and the speed in meters per second. The run before it, when this one is another.
    std::optional<Run> step(float clock, float speed);
    // The player leaves the test, or does something else: the last run, if the ranking took it.
    std::optional<Run> over();
    // The career changed under the run: what came before no longer counts.
    void forget() { on_ = false; }

private:
    std::function<std::vector<Entry>()> ranking_;
    std::vector<Entry> before_;
    std::vector<std::uint16_t> speeds_;
    float clock_ = 0, speed_ = 0;
    bool on_ = false;
};

// The file's text with `run` in it: the older ones go when there are too many.
std::string with_run(const std::string &text, const Run &run);

// For the game's hooks (achievements/hooks.cpp), on the emulation thread. `driving`: not a replay, nor the page before the test.
void step(float clock, float speed, bool driving);
void over();
void forget();

}
