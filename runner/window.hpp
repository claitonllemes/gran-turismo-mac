#pragma once

// Interface of gt4-run's window (implemented in window.cpp): ColorGrade, the colour grading and effect settings the window
// starts with, and open_window() and run_window().

#include "options.hpp"
#include "ps2/color_lut.hpp"

#include <functional>
#include <string>

// controls: a file from --controls that replaces the default key and controller bindings, or empty
// states_dir: where the menu keeps its quick states, or empty for none; stamp_file: the prep.stamp those states belong to
// Colour grading (#246): the folder the in-game menu lists .cube LUTs from (--luts), the file name of the LUT the window starts with
// (already set with ps2::set_color_lut; empty for none), its intensity in percent (--lut-amount) and the saturation in percent
// (--saturation, #253); the effects in percent, 0 off (--sharpen, --vignette, --grain, --crt, #252; --bloom, #332). The menu changes them live and
// keeps nothing: the launcher's choice holds at the next start.
struct ColorGrade {
    std::string luts_dir, lut;
    int amount = 100;
    int saturation = 100;
    int contrast = 100;  // --contrast, #333
    int sharpen = 0, vignette = 0, grain = 0, crt = 0, bloom = 0;
    int hdr = 0;  // percent, 0 off (--hdr, #330)
    ps2::DisplayEffects effects() const {
        return {static_cast<float>(sharpen) / 100.0f, static_cast<float>(vignette) / 100.0f, static_cast<float>(grain) / 100.0f, static_cast<float>(crt) / 100.0f,
                static_cast<float>(bloom) / 100.0f};
    }
};

// options_path: where the menu keeps the player's options (already applied as `options`), or empty to keep none
// pauses: whether the game may pause by itself (#428), false for a run that a script drives or measures
bool open_window(bool fullscreen, const std::string &controls, const std::string &states_dir, const std::string &stamp_file, const std::string &options_path,
                 const runner::Options &options, const ColorGrade &grade, bool pauses);
int run_window(const std::function<int()> &emulate);
