#pragma once

// What the launcher's save editor changed (#376): `save-edits.txt` in the GT4 folder, passed as `--save-edits`. The launcher is its only writer
// (`launcher/src/memcard/edits.rs`); the game reads it to tell what was not done in the game. The format is in README.md, beside this file.

#include <cstdint>
#include <string>
#include <string_view>
#include <vector>

namespace gt4::achievements {

// A race unit's best result that the editor made better: the one from before it, and the one it wrote. Lower is better, 15 is none.
struct Edit {
    std::uint32_t career; // the save's key, which a new game draws and keeps
    std::uint32_t unit, was, now;
};

// A car that the editor put in the garage.
struct Gift {
    std::uint32_t career, car, paint; // the car's id, and the paint's number in the garage
};

struct Edits {
    std::vector<Edit> results;
    std::vector<Gift> cars;
};

Edits parse_edits(std::string_view text); // a line that does not read is left out
Edits load_edits(const std::string &path); // none for a missing file

}
