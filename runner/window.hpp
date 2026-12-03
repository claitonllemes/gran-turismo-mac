#pragma once

#include "options.hpp"

#include <functional>
#include <string>

// controls: a file from --controls that replaces the default key and controller bindings, or empty
// states_dir: where the menu keeps its quick states, or empty for none; stamp_file: the prep.stamp those states belong to
// Colour grading (#246): the folder the in-game menu lists .cube LUTs from (--luts), the file name of the LUT the window starts with
// (already set with ps2::set_color_lut; empty for none), its intensity in percent (--lut-amount) and the saturation in percent
// (--saturation, #253). The menu changes them live and keeps nothing: the launcher's choice holds at the next start.
struct ColorGrade {
    std::string luts_dir, lut;
    int amount = 100;
    int saturation = 100;
};

// options_path: where the menu keeps the player's options (already applied as `options`), or empty to keep none
bool open_window(bool fullscreen, const std::string &controls, const std::string &states_dir, const std::string &stamp_file,
                 const std::string &options_path, const runner::Options &options, const ColorGrade &grade);
int run_window(const std::function<int()> &emulate);
