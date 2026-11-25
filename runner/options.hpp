#pragma once

#include <string>

// The player's options that the in-game menu changes and keeps (`gt4-run --options file`, epic #132): one
// "name value" per line. The launcher passes the file in the GT4 folder; without --options nothing is kept.
namespace runner {

struct Options {
    int volume = 100;
};

// The options in `path`, or the defaults for a missing file and for any line that does not read.
Options load_options(const std::string &path);
// Replaces `path` whole (written beside it, then renamed); false when it cannot.
bool save_options(const std::string &path, const Options &options);

}
