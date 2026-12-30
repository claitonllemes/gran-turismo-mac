#pragma once

// The notices of what was earned (#377): which ones wait, in which order, and which go together. The runner's window asks for the next one when it can show it
// and draws it (runner/achievements.cpp); it may do so from any thread.

#include "gt4/achievements/kept.hpp"

#include <cstdint>
#include <optional>
#include <string>
#include <vector>

namespace gt4::achievements {

struct Notice {
    std::vector<const Achievement *> of; // the highest level first: its badge and its name are the ones to show
    bool career = false;                 // a summary: what a career already played proves
    bool editor = false;                 // the first one has the Editor tag
};

class Notices {
public:
    // What one moment of the game earned. A career already played gives one summary, and so does what an earlier session left with no notice shown. Anything else
    // gives one notice each, except the license medals, a ladder: gold everywhere earns all three with one. The one for the
    // whole list comes last. A cleared Editor tag gives none.
    void add(const Catalogue &catalogue, const Kept &kept, const std::vector<News> &news, bool played_before);

    // Takes the next one out and marks it as shown in the list, which is written.
    std::optional<Notice> next(Kept &kept);

    std::size_t waiting() const { return waiting_.size(); }

private:
    bool waits(const Achievement &a) const;

    std::vector<Notice> waiting_;
    bool first_ = true;
};

// One line of the list the in-game menu shows.
struct Entry {
    const Achievement *achievement;
    bool earned = false, editor = false;
    std::string date;           // when it was earned
    std::uint32_t progress = 0; // towards the target, in the career last played, while it is not earned
};

// For the window, from any thread (hooks.cpp). A notice counts as shown as soon as it is taken: take it only when there is room for it. The list is in the
// catalogue's order.
bool notice_waits(); // one atomic read
std::optional<Notice> next_notice();
std::vector<Entry> list();

}
