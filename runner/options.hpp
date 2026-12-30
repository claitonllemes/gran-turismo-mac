#pragma once

// Interface of the player's options file (implemented in options.cpp): the Options struct the menu changes and keeps, and
// load_options() and save_options().

#include "ps2/system.hpp"

#include <string>

// The player's options that the in-game menu changes and keeps (`gt4-run --options file`, epic #132): one
// "name value" per line. The launcher passes the file in the GT4 folder; without --options nothing is kept.
namespace runner {

struct Options {
    int volume = 100;
    // FoV zoom (#163): k = 1 + fov_steps / 128, -64 to 128; kept as "fov <k>".
    int fov_steps = 0;
    // 360-degree chase camera on the right stick (#135): kept as "camera360 1" when on.
    bool camera_360 = false;
    // Cameras (#422): "chasecamera 1" (loose) or "chasecamera 2" (looser), and "steadyview 1".
    int chase_camera = 0;
    bool steady_view = false;
    // Race HUD (#422): "dials analog", "dials digital" or "dials off", and "hudposition 0", "hudlaps 0" and "hudtimes 0" for what is hidden.
    ps2::Dials dials = ps2::Dials::view;
    bool hud_position = true, hud_laps = true, hud_times = true;
    bool lap_gap = false; // the live gap to the best lap (#432), "lapgap 1"
    // Wind volume (#164): 100, 50 or 0 percent; kept as "wind <percent>" when not 100.
    int wind = 100;
    // Steering response curve on the left stick's X (#165): 0 linear, 1 power 1.5, 2 quadratic; kept as
    // "steering <exponent>" (1.5 or 2) when not linear.
    int steering = 0;
    // Every course in Arcade (#231): kept as "arcadecourses 1" when on. The launcher's switch writes the same line.
    bool arcade_courses = false;
    // Skip the intro (#277): kept as "skipintro 1" when on. Only the launcher sets it; the game reads it at start.
    bool skip_intro = false;
    // Real car data (#419): kept as "cardata 1" when on. Only the launcher sets it; the game reads it at start.
    bool car_data = false;
    // Race length (#420): "racelaps <1 to 10>" when not 1, "shortseries 1" and "arcadelaps 1" when on. Only the launcher sets them; the game reads them at start.
    int race_laps = 1;
    bool short_series = false, arcade_laps = false;
    // Event rules (#423): "classics1979 1" and "wonanycar 1" when on. Only the launcher sets them; the game reads them at start.
    bool classics_1979 = false, won_any_car = false;
    // Garage button on an event's page (#426): "eventgarage 1" when on. Only the launcher sets it; the game reads it at start.
    bool event_garage = false;
    // The cars already owned, marked in the game's shops (#436): "ownedcars 1" when on. Only the launcher sets it; the game reads it at start.
    bool owned_cars = false;
    // Driving aids (#421): "asmoversteer", "asmundersteer" and "tcs", each "off" or "on"; no line leaves the car's own setting.
    ps2::Aid asm_oversteer = ps2::Aid::car, asm_understeer = ps2::Aid::car, tcs = ps2::Aid::car;
    // The achievements' notices and their sound (#377), on by default: kept as "achievementnotices 0" when off.
    bool achievement_notices = true;
    // The controllers' vibration (#415), on by default: kept as "vibration 0" when off. The launcher's switch writes the same line.
    bool vibration = true;
    // The notice that the car needs care before a race (#431), off by default: kept as "carenotice 1" when on.
    bool care_notice = false;
    // Pause when the window loses the focus (#428), on by default: kept as "pausebackground 0" when off.
    bool pause_background = true;
};

// The options in `path`, or the defaults for a missing file and for any line that does not read.
Options load_options(const std::string &path);
// Replaces `path` whole (written beside it, then renamed); false when it cannot.
bool save_options(const std::string &path, const Options &options);

}
