#pragma once

#include "options.hpp"

#include <functional>
#include <string>

// controls: a file from --controls that replaces the default key and controller bindings, or empty
// states_dir: where the menu keeps its quick states, or empty for none; stamp_file: the prep.stamp those states belong to
// options_path: where the menu keeps the player's options (already applied as `options`), or empty to keep none
bool open_window(bool fullscreen, const std::string &controls, const std::string &states_dir, const std::string &stamp_file,
                 const std::string &options_path, const runner::Options &options);
int run_window(const std::function<int()> &emulate);
