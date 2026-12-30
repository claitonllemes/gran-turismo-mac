#pragma once

// What was earned, kept in a file of its own (#376): `achievements.txt` in the GT4 folder, passed as `--achievements`. The game is its only writer. The
// format is in README.md, beside this file.

#include "gt4/achievements/evaluate.hpp"

#include <cstdint>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

namespace gt4::achievements {

struct Earned {
    std::string id;
    std::string date;    // YYYY-MM-DD, by the Mac's clock
    bool shown = false;  // its notice was shown (#377)
    bool editor = false; // something it needs came from the launcher's save editor and was not done in the game yet
    std::string rest;    // words of the line that this build does not know, kept
};

class Kept {
public:
    // Reads the file; a missing one is empty. A damaged one is renamed (`.damaged`) and what still reads in it is kept. With an empty path, or a file that
    // can be neither read nor set aside, everything stays in memory only.
    explicit Kept(std::string path);

    const std::vector<Earned> &earned() const { return earned_; }
    const Earned *find(std::string_view id) const;
    std::uint32_t progress(std::string_view id) const; // of the career last played; 0 when the file has none

    void earn(std::string_view id, std::string_view date, bool editor); // nothing when it is there already
    void clear_editor(std::string_view id);
    void mark_shown(std::string_view id);
    void set_progress(std::string_view id, std::uint32_t count); // 0 takes the line out

    // Writes the file, beside it and renamed, when something changed. A failure is reported and tried again at the next change.
    void save();

private:
    Earned *get(std::string_view id);
    void read(std::string_view text, bool &damaged);

    std::string path_;
    std::vector<Earned> earned_;
    std::vector<std::pair<std::string, std::uint32_t>> progress_;
    std::vector<std::string> others_; // lines of a kind this build does not know, kept
    bool changed_ = false;
};

// Something that changed in the list at one moment of the game.
struct News {
    std::string_view id; // in the catalogue
    bool editor;         // earned with the Editor tag
    bool cleared;        // it was there with the tag, and lost it
};

// Compares the career in memory with the list: adds what is earned, clears the tags of what was done in the game, keeps the progress, and writes the file if
// any of it changed. What counts the list itself (`achievements-earned`) comes last, after what this moment earned. Needs a resolved evaluator.
std::vector<News> update(Kept &kept, Evaluator &evaluator, const Moment &now, std::string_view date);

std::string today();

}
