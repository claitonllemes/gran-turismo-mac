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

    runner::Options options;
    expect(runner::save_options(path, options), "the defaults must save");
    expect(read(path).find("vibration") == std::string::npos, "the default must not be written");
    expect(read(path).find("pausebackground") == std::string::npos, "the default pause in the background must not be written");

    // Every option comes back as it was saved.
    options.volume = 70, options.fov_steps = -24, options.camera_360 = true, options.wind = 50, options.steering = 1;
    options.arcade_courses = options.skip_intro = options.car_data = true;
    options.achievement_notices = options.vibration = options.pause_background = false;
    expect(runner::save_options(path, options), "changed options must save");
    const runner::Options back = runner::load_options(path);
    expect(back.volume == 70 && back.fov_steps == -24 && back.camera_360 && back.wind == 50 && back.steering == 1, "volume, fov, camera360, wind or steering changed");
    expect(back.arcade_courses && back.skip_intro && back.car_data && !back.achievement_notices && !back.vibration && !back.pause_background, "a switch changed");

    std::filesystem::remove(path);
    if (g_failures == 0) std::puts("options-check: ok");
    return g_failures ? 1 : 0;
}
