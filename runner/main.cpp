// gt4-run's entry point: parses the command line (usage() lists every flag), builds the runtime configuration, loads the generated
// code, and runs the emulation either headless or through the window in window.cpp.

#include "ps2/color_lut.hpp"
#include "ps2/system.hpp"
#include "ps2/video.hpp"
#include "options.hpp"
#include "window.hpp"

#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <filesystem>
#include <string>
#include <vector>

void register_generated_code();
void register_generated_vu();

namespace {

// --aspect (#136): "auto" follows the window, "W:H" or a decimal is a fixed width over height, from 16:10 to 16:9 (wider screens are a later
// issue). 16:9 is the game's own picture, the default. Returns false for anything else.
bool parse_aspect(const std::string &text, float &out) {
    if (text == "auto") {
        out = -1.0f;
        return true;
    }
    char *end = nullptr;
    double ratio = std::strtod(text.c_str(), &end);
    if (end != text.c_str() && *end == ':') {
        const char *rest = end + 1;
        const double height = std::strtod(rest, &end);
        if (end == rest || !(height > 0.0)) return false;
        ratio /= height;
    }
    if (*end != '\0' || !(ratio >= 1.6 - 1e-6 && ratio <= 16.0 / 9.0 + 1e-6)) return false;
    out = std::abs(ratio - 16.0 / 9.0) < 1e-6 ? 0.0f : static_cast<float>(ratio);
    return true;
}

int usage() {
    std::fprintf(stderr, "usage: gt4-run <elf> [--arg text]... [--frames n] [--run n] [--ntsc] [--misses file]\n"
                         "              [--disc image.iso] [--memcard card.ps2] [--pal | --ntsc] [--trace-syscalls] [--trace-io] [--trace-threads]\n"
                         "              [--trace-iop] [--trace-iop-hle] [--frames-dir dir] [--frame-every n]\n"
                         "              [--press frame:button[+button][:frames]]... [--window] [--fullscreen] [--controls file]\n"
                         "              [--save-state frame:file] [--load-state file] [--widescreen] [--progressive] [--aspect auto|W:H]\n"
                         "              [--patches file] [--record-input file] [--play-input file]\n"
                         "              [--states dir] [--stamp prep.stamp] [--options file] [--upscale off|metalfx] [--renderer hw|cpu]\n"
                         "              [--achievements file] [--save-edits file] [--speed-tests file]\n"
                         "              [--luts dir] [--lut file.cube] [--lut-amount percent] [--saturation percent] [--contrast percent]\n"
                         "              [--sharpen percent] [--vignette percent] [--grain percent] [--crt percent] [--bloom percent] [--hdr]\n");
    return 2;
}

}

int main(int argc, char **argv) {
    if (argc < 2) return usage();
    std::vector<std::string> args{argv[1]};
    bool window = false, fullscreen = false;
    std::string load_path, record_path, play_path, controls, states_dir, stamp_file, options_path, lut_path;
    ColorGrade grade;
    std::uint64_t run_frames = 0;
    // The Metal backend draws and presents in every run (#62); --renderer cpu (PS2_GS=cpu) leaves the drawing to the CPU rasteriser at 1x.
    setenv("PS2_GS_RENDERER", "hw", 1);
    for (int i = 2; i < argc; ++i) {
        const std::string a = argv[i];
        if (a == "--arg" && i + 1 < argc) args.push_back(argv[++i]);
        else if (a == "--frames" && i + 1 < argc) ps2::g_options.max_frames = std::strtoull(argv[++i], nullptr, 10);
        else if (a == "--run" && i + 1 < argc) run_frames = std::strtoull(argv[++i], nullptr, 10);
        else if (a == "--ntsc" || a == "--pal") {
            ps2::g_options.pal = a == "--pal";
            ps2::g_options.rate_forced = true;
        } else if (a == "--misses" && i + 1 < argc) ps2::g_options.misses_path = argv[++i];
        else if (a == "--trace-syscalls") ps2::g_options.trace_syscalls = true;
        else if (a == "--widescreen") ps2::g_options.widescreen = true;
        else if (a == "--progressive") ps2::g_options.progressive = true;
        else if (a == "--aspect" && i + 1 < argc) {
            float aspect = 0.0f;
            if (!parse_aspect(argv[++i], aspect)) return usage();
            ps2::g_gameplay.race_aspect.store(aspect);
        } else if (a == "--renderer" && i + 1 < argc) {
            // hw: the hardware renderer (default, epic #63); cpu: the CPU rasteriser (raster.cpp, 1x), the reference
            const std::string which = argv[++i];
            if (which != "hw" && which != "cpu") return usage();
            if (which == "cpu") setenv("PS2_GS", "cpu", 1);
        } else if (a == "--upscale" && i + 1 < argc) {
            const std::string how = argv[++i];
            if (how != "off" && how != "metalfx") return usage();
            const std::uint32_t options = ps2::video_options() & ~ps2::kVideoMetalFx;
            ps2::set_video_options(how == "metalfx" ? options | ps2::kVideoMetalFx : options);
        } else if (a == "--patches" && i + 1 < argc) {
            if (!ps2::load_patches(argv[++i])) return usage();
        } else if (a == "--trace-io") ps2::g_options.trace_io = true;
        else if (a == "--trace-threads") ps2::g_options.trace_threads = true;
        else if (a == "--disc" && i + 1 < argc) ps2::g_options.disc_path = argv[++i];
        else if (a == "--memcard" && i + 1 < argc) ps2::g_options.memcard_path = argv[++i];
        else if (a == "--trace-iop") ps2::g_options.trace_iop_modules = true;
        else if (a == "--trace-iop-hle") ps2::g_options.trace_iop_hle = true;
        else if (a == "--frames-dir" && i + 1 < argc) ps2::g_options.frames_dir = argv[++i];
        else if (a == "--press" && i + 1 < argc) {
            ps2::Press press;
            if (!ps2::parse_press(argv[++i], press)) return usage();
            ps2::g_options.presses.push_back(press);
        } else if (a == "--axis" && i + 1 < argc) {
            ps2::AxisPress press;
            if (!ps2::parse_axis(argv[++i], press)) return usage();
            ps2::g_options.axis_presses.push_back(press);
        } else if (a == "--window") window = true;
        else if (a == "--controls" && i + 1 < argc) controls = argv[++i];
        else if (a == "--states" && i + 1 < argc) states_dir = argv[++i];
        else if (a == "--stamp" && i + 1 < argc) stamp_file = argv[++i];
        else if (a == "--options" && i + 1 < argc) options_path = argv[++i];
        // Achievements (#376): the list the game writes, and what the launcher's save editor changed.
        else if (a == "--achievements" && i + 1 < argc) ps2::g_options.achievements_path = argv[++i];
        else if (a == "--save-edits" && i + 1 < argc) ps2::g_options.save_edits_path = argv[++i];
        // The speed over each Power & Speed test, which the game writes.
        else if (a == "--speed-tests" && i + 1 < argc) ps2::g_options.speed_tests_path = argv[++i];
        // Colour grading (#246): the folder the menu lists, the LUT to start with and how much of it.
        else if (a == "--luts" && i + 1 < argc) grade.luts_dir = argv[++i];
        else if (a == "--lut" && i + 1 < argc) lut_path = argv[++i];
        else if (a == "--lut-amount" && i + 1 < argc) {
            char *end = nullptr;
            const long percent = std::strtol(argv[++i], &end, 10);
            if (*end != '\0' || percent < 0 || percent > 100) return usage();
            grade.amount = static_cast<int>(percent);
        }
        // Saturation after the LUT (#253), 50 to 150.
        else if (a == "--saturation" && i + 1 < argc) {
            char *end = nullptr;
            const long percent = std::strtol(argv[++i], &end, 10);
            if (*end != '\0' || percent < 50 || percent > 150) return usage();
            grade.saturation = static_cast<int>(percent);
        }
        // Contrast after the saturation (#333), 50 to 150.
        else if (a == "--contrast" && i + 1 < argc) {
            char *end = nullptr;
            const long percent = std::strtol(argv[++i], &end, 10);
            if (*end != '\0' || percent < 50 || percent > 150) return usage();
            grade.contrast = static_cast<int>(percent);
        }
        // The window pass's effects (#252), 0 to 100 each, 0 off.
        else if ((a == "--sharpen" || a == "--vignette" || a == "--grain" || a == "--crt" || a == "--bloom") && i + 1 < argc) {
            char *end = nullptr;
            const long percent = std::strtol(argv[++i], &end, 10);
            if (*end != '\0' || percent < 0 || percent > 100) return usage();
            (a == "--sharpen"    ? grade.sharpen
             : a == "--vignette" ? grade.vignette
             : a == "--grain"    ? grade.grain
             : a == "--crt"      ? grade.crt
                                 : grade.bloom) = static_cast<int>(percent);
        } else if (a == "--hdr") {
            grade.hdr = 100;  // HDR window output (#330), on or off: the highlight lift always uses the display's whole headroom
        } else if (a == "--fullscreen") window = fullscreen = true;
        else if (a == "--frame-every" && i + 1 < argc) ps2::g_options.frame_every = static_cast<std::uint32_t>(std::strtoul(argv[++i], nullptr, 10));
        else if (a == "--save-state" && i + 1 < argc) {
            const std::string spec = argv[++i];
            const auto colon = spec.find(':');
            if (colon == std::string::npos) return usage();
            ps2::g_options.save_state_frame = std::strtoull(spec.substr(0, colon).c_str(), nullptr, 10);
            ps2::g_options.save_state_path = spec.substr(colon + 1);
        } else if (a == "--load-state" && i + 1 < argc) load_path = argv[++i];
        else if (a == "--record-input" && i + 1 < argc) record_path = argv[++i];
        else if (a == "--play-input" && i + 1 < argc) play_path = argv[++i];
        else return usage();
    }

    const runner::Options options = options_path.empty() ? runner::Options{} : runner::load_options(options_path);
    ps2::g_gameplay.fov_steps.store(options.fov_steps);
    ps2::g_gameplay.camera_360.store(options.camera_360);
    ps2::g_gameplay.chase_camera.store(options.chase_camera);
    ps2::g_gameplay.steady_view.store(options.steady_view);
    ps2::g_gameplay.dials.store(options.dials);
    ps2::g_gameplay.hud_position.store(options.hud_position);
    ps2::g_gameplay.hud_laps.store(options.hud_laps);
    ps2::g_gameplay.hud_times.store(options.hud_times);
    ps2::g_gameplay.lap_gap.store(options.lap_gap);
    ps2::g_gameplay.care_notice.store(options.care_notice);
    ps2::g_gameplay.wind_volume.store(options.wind);
    ps2::g_gameplay.arcade_courses.store(options.arcade_courses);
    ps2::g_gameplay.skip_intro.store(options.skip_intro);
    ps2::g_gameplay.car_data.store(options.car_data);
    ps2::g_gameplay.race_laps.store(options.race_laps);
    ps2::g_gameplay.short_series.store(options.short_series);
    ps2::g_gameplay.arcade_laps.store(options.arcade_laps);
    ps2::g_gameplay.classics_1979.store(options.classics_1979);
    ps2::g_gameplay.won_any_car.store(options.won_any_car);
    ps2::g_gameplay.event_garage.store(options.event_garage);
    ps2::g_gameplay.owned_cars.store(options.owned_cars);
    ps2::g_gameplay.asm_oversteer.store(options.asm_oversteer);
    ps2::g_gameplay.asm_understeer.store(options.asm_understeer);
    ps2::g_gameplay.tcs.store(options.tcs);
    // A LUT that does not read is reported and left off; the game starts anyway.
    if (!lut_path.empty()) {
        ps2::ColorLut lut;
        std::string error;
        if (ps2::load_cube(lut_path, lut, error)) {
            ps2::set_color_lut(&lut);
            grade.lut = std::filesystem::path(lut_path).filename().string();
            std::fprintf(stderr, "[grade] %s, %u points, %d%%\n", lut_path.c_str(), lut.size, grade.amount);
        } else {
            std::fprintf(stderr, "[grade] %s left off: %s\n", lut_path.c_str(), error.c_str());
        }
    }
    ps2::set_color_lut_amount(static_cast<float>(grade.amount) / 100.0f);
    ps2::set_color_saturation(static_cast<float>(grade.saturation) / 100.0f);
    if (grade.saturation != 100) std::fprintf(stderr, "[grade] saturation %d%%\n", grade.saturation);
    ps2::set_color_contrast(static_cast<float>(grade.contrast) / 100.0f);
    if (grade.contrast != 100) std::fprintf(stderr, "[grade] contrast %d%%\n", grade.contrast);
    ps2::set_display_effects(grade.effects());
    ps2::set_hdr(static_cast<float>(grade.hdr) / 100.0f);
    if (grade.hdr) std::fprintf(stderr, "[fx] hdr on (display headroom up to %.2fx)\n", ps2::hdr_headroom());
    if (grade.sharpen || grade.vignette || grade.grain || grade.crt || grade.bloom)
        std::fprintf(stderr, "[fx] sharpen %d%%, vignette %d%%, grain %d%%, crt %d%%, bloom %d%%\n", grade.sharpen, grade.vignette, grade.grain, grade.crt, grade.bloom);
    // A run that records or plays input, or that stops by itself, never pauses by itself (#428).
    const bool scripted = !record_path.empty() || !play_path.empty() || !ps2::g_options.presses.empty() || !ps2::g_options.axis_presses.empty() || run_frames ||
                          ps2::g_options.max_frames || !ps2::g_options.save_state_path.empty();
    if (window && !open_window(fullscreen, controls, states_dir, stamp_file, options_path, options, grade, !scripted)) return 1;
    register_generated_code();
    register_generated_vu();
    const auto emulate = [&]() -> int {
        std::uint32_t entry = 0;
        if (!ps2::load_elf(argv[1], entry)) {
            std::fprintf(stderr, "cannot load %s\n", argv[1]);
            return 1;
        }
        ps2::boot(entry, args);
        if (!load_path.empty() && !ps2::load_state(load_path)) return 1;
        // From the frame the state was loaded or the game started (#146).
        if (!play_path.empty() && !ps2::play_input(play_path)) return 1;
        if (!record_path.empty() && !ps2::record_input(record_path)) return 1;
        if (run_frames) ps2::g_options.max_frames = ps2::frame_count() + run_frames;
        return ps2::run();
    };
    if (window) return run_window(emulate);
    return emulate();
}
