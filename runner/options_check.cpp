// options-check: load_options() and save_options() (options.hpp) on a file of its own in the temporary folder. Prints what differs; exits 1 if anything does.

#include "options.hpp"

#include <cstdio>
#include <filesystem>
#include <fstream>
#include <sstream>
#include <string>
#include <unistd.h>

namespace {

int g_failures = 0;

void expect(bool ok, const char *what) {
    if (ok) return;
    ++g_failures;
    std::fprintf(stderr, "options-check: %s\n", what);
}

std::string read(const std::string &path) {
    std::ostringstream text;
    text << std::ifstream(path).rdbuf();
    return text.str();
}

runner::Options load(const std::string &path, const char *text) {
    std::ofstream(path, std::ios::trunc) << text;
    return runner::load_options(path);
}

}

int main() {
    const std::string path = (std::filesystem::temp_directory_path() / ("gt4-options-check-" + std::to_string(getpid()) + ".txt")).string();

    // Vibration (#415): on unless the file says 0, and only written when off.
    expect(runner::load_options(path).vibration, "a missing file must leave the vibration on");
    expect(load(path, "volume 80\n").vibration, "a file without the line must leave the vibration on");
    expect(!load(path, "vibration 0\n").vibration, "vibration 0 must turn it off");
    expect(load(path, "vibration 1\n").vibration, "vibration 1 must leave it on");
    expect(load(path, "# vibration 0\n").vibration, "a comment must not count");

    // The pause in the background (#428): the same rule.
    expect(load(path, "volume 80\n").pause_background, "a file without the line must leave the pause in the background on");
    expect(!load(path, "pausebackground 0\n").pause_background, "pausebackground 0 must turn it off");

    // The lap multiplier (#420) stays in the range the race's byte was planned for.
    expect(load(path, "volume 80\n").race_laps == 1 && load(path, "racelaps 0\n").race_laps == 1 && load(path, "racelaps 99\n").race_laps == 10, "racelaps must be 1 to 10");

    // Driving aids (#421): the car's own setting unless the line says off or on.
    expect(load(path, "volume 80\n").tcs == ps2::Aid::car && load(path, "tcs 5\n").tcs == ps2::Aid::car, "without off or on, an aid must be the car's");
    expect(load(path, "tcs off\n").tcs == ps2::Aid::off && load(path, "asmoversteer on\n").asm_oversteer == ps2::Aid::on, "an aid must read off and on");

    // The dials (#422) follow the view unless the line names a kind.
    expect(load(path, "volume 80\n").dials == ps2::Dials::view && load(path, "dials 1\n").dials == ps2::Dials::view && load(path, "dials off\n").dials == ps2::Dials::off,
           "dials must be a kind or the view's");

    // The chase camera (#422) has three steps.
    expect(load(path, "volume 80\n").chase_camera == 0 && load(path, "chasecamera 9\n").chase_camera == 2, "chasecamera must be 0 to 2");

    runner::Options options;
    expect(runner::save_options(path, options), "the defaults must save");
    expect(read(path).find("vibration") == std::string::npos, "the default must not be written");
    expect(read(path).find("pausebackground") == std::string::npos, "the default pause in the background must not be written");

    // Every option comes back as it was saved.
    options.volume = 70, options.fov_steps = -24, options.camera_360 = true, options.wind = 50, options.steering = 1;
    options.arcade_courses = options.skip_intro = options.car_data = options.short_series = options.arcade_laps = options.classics_1979 = options.won_any_car =
        options.event_garage = options.owned_cars = true;
    options.race_laps = 3;
    options.chase_camera = 1, options.steady_view = true;
    options.dials = ps2::Dials::digital, options.hud_position = options.hud_times = false, options.lap_gap = true;
    options.asm_oversteer = options.tcs = ps2::Aid::off, options.asm_understeer = ps2::Aid::on;
    options.achievement_notices = options.vibration = options.pause_background = false;
    options.care_notice = true;
    expect(runner::save_options(path, options), "changed options must save");
    const runner::Options back = runner::load_options(path);
    expect(back.volume == 70 && back.fov_steps == -24 && back.camera_360 && back.wind == 50 && back.steering == 1, "volume, fov, camera360, wind or steering changed");
    expect(back.arcade_courses && back.skip_intro && back.car_data && back.short_series && back.arcade_laps && back.classics_1979 && back.won_any_car && back.event_garage &&
               back.owned_cars && back.race_laps == 3 && !back.achievement_notices && !back.vibration && !back.pause_background && back.care_notice,
           "a switch changed");

    expect(back.chase_camera == 1 && back.steady_view, "a camera option changed");
    expect(back.dials == ps2::Dials::digital && !back.hud_position && back.hud_laps && !back.hud_times && back.lap_gap, "a race HUD option changed");
    expect(back.asm_oversteer == ps2::Aid::off && back.asm_understeer == ps2::Aid::on && back.tcs == ps2::Aid::off, "a driving aid changed");

    std::filesystem::remove(path);
    if (g_failures == 0) std::puts("options-check: ok");
    return g_failures ? 1 : 0;
}
