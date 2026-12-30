// Reading and writing of the player's options file (implementation of options.hpp): load_options() and save_options(), one
// "name value" per line.

#include "options.hpp"

#include <algorithm>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <fstream>
#include <sstream>

namespace runner {

namespace {

ps2::Aid read_aid(const std::string &value) { return value == "off" ? ps2::Aid::off : value == "on" ? ps2::Aid::on : ps2::Aid::car; }

ps2::Dials read_dials(const std::string &value) {
    return value == "analog" ? ps2::Dials::analog : value == "digital" ? ps2::Dials::digital : value == "off" ? ps2::Dials::off : ps2::Dials::view;
}

void write_aid(std::ostream &out, const char *name, ps2::Aid aid) {
    if (aid != ps2::Aid::car) out << name << (aid == ps2::Aid::on ? " on\n" : " off\n");
}

}

Options load_options(const std::string &path) {
    Options options;
    std::ifstream in(path);
    std::string line;
    while (std::getline(in, line)) {
        std::istringstream fields(line.substr(0, line.find('#')));
        std::string name, value;
        if (!(fields >> name >> value)) continue;
        if (name == "volume") options.volume = std::clamp(std::atoi(value.c_str()), 0, 100);
        else if (name == "fov") options.fov_steps = std::clamp(static_cast<int>(std::lround((std::atof(value.c_str()) - 1.0) * 128.0)), -64, 128);
        else if (name == "camera360") options.camera_360 = std::atoi(value.c_str()) != 0;
        else if (name == "chasecamera") options.chase_camera = std::clamp(std::atoi(value.c_str()), 0, 2);
        else if (name == "steadyview") options.steady_view = std::atoi(value.c_str()) != 0;
        else if (name == "dials") options.dials = read_dials(value);
        else if (name == "hudposition") options.hud_position = std::atoi(value.c_str()) != 0;
        else if (name == "hudlaps") options.hud_laps = std::atoi(value.c_str()) != 0;
        else if (name == "lapgap") options.lap_gap = std::atoi(value.c_str()) != 0;
        else if (name == "hudtimes") options.hud_times = std::atoi(value.c_str()) != 0;
        else if (name == "wind") options.wind = std::clamp(std::atoi(value.c_str()), 0, 100);
        else if (name == "arcadecourses") options.arcade_courses = std::atoi(value.c_str()) != 0;
        else if (name == "skipintro") options.skip_intro = std::atoi(value.c_str()) != 0;
        else if (name == "cardata") options.car_data = std::atoi(value.c_str()) != 0;
        else if (name == "racelaps") options.race_laps = std::clamp(std::atoi(value.c_str()), 1, 10);
        else if (name == "shortseries") options.short_series = std::atoi(value.c_str()) != 0;
        else if (name == "arcadelaps") options.arcade_laps = std::atoi(value.c_str()) != 0;
        else if (name == "classics1979") options.classics_1979 = std::atoi(value.c_str()) != 0;
        else if (name == "wonanycar") options.won_any_car = std::atoi(value.c_str()) != 0;
        else if (name == "eventgarage") options.event_garage = std::atoi(value.c_str()) != 0;
        else if (name == "ownedcars") options.owned_cars = std::atoi(value.c_str()) != 0;
        else if (name == "asmoversteer") options.asm_oversteer = read_aid(value);
        else if (name == "asmundersteer") options.asm_understeer = read_aid(value);
        else if (name == "tcs") options.tcs = read_aid(value);
        else if (name == "achievementnotices") options.achievement_notices = std::atoi(value.c_str()) != 0;
        else if (name == "vibration") options.vibration = std::atoi(value.c_str()) != 0;
        else if (name == "carenotice") options.care_notice = std::atoi(value.c_str()) != 0;
        else if (name == "pausebackground") options.pause_background = std::atoi(value.c_str()) != 0;
        else if (name == "steering") options.steering = value == "1.5" ? 1 : value == "2" ? 2 : 0;
        else std::fprintf(stderr, "[options] %s: unknown option \"%s\" left out\n", path.c_str(), name.c_str());
    }
    return options;
}

bool save_options(const std::string &path, const Options &options) {
    const std::string partial = path + ".partial";
    {
        std::ofstream out(partial, std::ios::trunc);
        out << "# Written by gt4-run's in-game menu\n"
            << "volume " << options.volume << "\n";
        if (options.fov_steps != 0) {
            char k[32];
            std::snprintf(k, sizeof k, "%.7g", 1.0 + options.fov_steps / 128.0);
            out << "fov " << k << "\n";
        }
        if (options.camera_360) out << "camera360 1\n";
        if (options.chase_camera) out << "chasecamera " << options.chase_camera << "\n";
        if (options.steady_view) out << "steadyview 1\n";
        if (options.dials != ps2::Dials::view)
            out << "dials " << (options.dials == ps2::Dials::analog ? "analog" : options.dials == ps2::Dials::digital ? "digital" : "off") << "\n";
        if (!options.hud_position) out << "hudposition 0\n";
        if (!options.hud_laps) out << "hudlaps 0\n";
        if (!options.hud_times) out << "hudtimes 0\n";
        if (options.lap_gap) out << "lapgap 1\n";
        if (options.wind != 100) out << "wind " << options.wind << "\n";
        if (options.steering != 0) out << "steering " << (options.steering == 1 ? "1.5" : "2") << "\n";
        if (options.arcade_courses) out << "arcadecourses 1\n";
        if (options.skip_intro) out << "skipintro 1\n";
        if (options.car_data) out << "cardata 1\n";
        if (options.race_laps != 1) out << "racelaps " << options.race_laps << "\n";
        if (options.short_series) out << "shortseries 1\n";
        if (options.arcade_laps) out << "arcadelaps 1\n";
        if (options.classics_1979) out << "classics1979 1\n";
        if (options.won_any_car) out << "wonanycar 1\n";
        if (options.event_garage) out << "eventgarage 1\n";
        if (options.owned_cars) out << "ownedcars 1\n";
        write_aid(out, "asmoversteer", options.asm_oversteer);
        write_aid(out, "asmundersteer", options.asm_understeer);
        write_aid(out, "tcs", options.tcs);
        if (!options.achievement_notices) out << "achievementnotices 0\n";
        if (!options.vibration) out << "vibration 0\n";
        if (!options.care_notice) out << "carenotice 0\n";
        if (!options.pause_background) out << "pausebackground 0\n";
        if (!out) {
            std::fprintf(stderr, "[options] cannot write %s\n", partial.c_str());
            return false;
        }
    }
    if (std::rename(partial.c_str(), path.c_str()) != 0) {
        std::fprintf(stderr, "[options] cannot replace %s\n", path.c_str());
        return false;
    }
    return true;
}

}
