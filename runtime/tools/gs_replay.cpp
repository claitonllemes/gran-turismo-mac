// gs-replay: runs a GS capture (PS2_GS_RECORD, #66) through the renderer without the game.
//
//   gs-replay <capture> [--frames-dir <dir>] [--every <n>] [--profile <file>]
//             [--snapshot <file> [--stop-after <step>]]
//   gs-replay <capture> --metal <out.tsv> [--metal-scales 1,2.5,4,5] [--metal-repeats <n>] [--metal-dump <dir>]
//   gs-replay diff <capture> [--a NAME=value]... [--b NAME=value]... [--a-exe <gs-replay>]
//                  [--b-exe <gs-replay>] [--work <dir>]
//
// PS2_GS=cpu|gpu|both picks the renderer and PS2_SCALE the scale, as in gt4-run;
// PS2_GS_CENSUS and PS2_GPU_PROFILE work on the replayed frames. `diff` finds the first step after
// which two replays differ (by default this binary on both sides, with each side's variables) and
// prints its GS state; it exits with 0 when they match all the way and 2 when they differ.
// `--metal` is the Metal prototype of #56 part 2: the CPU renderer replays the capture while every
// batch is recorded, then the recorded frames are drawn with Metal render pipelines at each scale
// and timed on the GPU (one line per frame, scale and schedule in <out.tsv>, a summary on stderr).

#include "ps2/gs_replay.hpp"

#include <mach-o/dyld.h>

#include <algorithm>
#include <climits>
#include <cstdio>
#include <cstdlib>
#include <string>

namespace {

const char *kUsage =
    "usage: gs-replay <capture> [--frames-dir <dir>] [--every <n>] [--profile <file>] [--snapshot <file> [--stop-after <step>]]\n"
    "       gs-replay <capture> --metal <out.tsv> [--metal-scales 1,2.5,4,5] [--metal-repeats <n>] [--metal-dump <dir>]\n"
    "       gs-replay diff <capture> [--a NAME=value]... [--b NAME=value]... [--a-exe <gs-replay>] [--b-exe <gs-replay>] [--work <dir>]\n";

std::string self() {
    char path[PATH_MAX];
    std::uint32_t size = sizeof path;
    if (_NSGetExecutablePath(path, &size) != 0) return "gs-replay";
    char real[PATH_MAX];
    return realpath(path, real) ? real : path;
}

int diff(int argc, char **argv) {
    ps2::GsDiff d;
    d.a.exe = d.b.exe = self();
    d.work_dir = ".";
    for (int i = 2; i < argc; ++i) {
        const std::string a = argv[i];
        if (a == "--a" && i + 1 < argc) d.a.env.push_back(argv[++i]);
        else if (a == "--b" && i + 1 < argc) d.b.env.push_back(argv[++i]);
        else if (a == "--a-exe" && i + 1 < argc) d.a.exe = argv[++i];
        else if (a == "--b-exe" && i + 1 < argc) d.b.exe = argv[++i];
        else if (a == "--work" && i + 1 < argc) d.work_dir = argv[++i];
        else if (d.capture.empty() && a[0] != '-') d.capture = a;
        else {
            std::fputs(kUsage, stderr);
            return 64;
        }
    }
    if (d.capture.empty()) {
        std::fputs(kUsage, stderr);
        return 64;
    }
    return ps2::diff_gs(d);
}

}

int main(int argc, char **argv) {
    if (argc > 1 && std::string(argv[1]) == "diff") return diff(argc, argv);
    ps2::GsReplay options;
    for (int i = 1; i < argc; ++i) {
        const std::string a = argv[i];
        if (a == "--frames-dir" && i + 1 < argc) options.frames_dir = argv[++i];
        else if (a == "--every" && i + 1 < argc) options.every = static_cast<std::uint32_t>(std::strtoul(argv[++i], nullptr, 10));
        else if (a == "--snapshot" && i + 1 < argc) options.snapshot = argv[++i];
        else if (a == "--stop-after" && i + 1 < argc) options.stop_after = std::strtoull(argv[++i], nullptr, 10);
        else if (a == "--profile" && i + 1 < argc) options.profile = argv[++i];
        else if (a == "--metal" && i + 1 < argc) options.metal = argv[++i];
        else if (a == "--metal-repeats" && i + 1 < argc) options.metal_repeats = std::max(1, std::atoi(argv[++i]));
        else if (a == "--metal-dump" && i + 1 < argc) options.metal_dump = argv[++i];
        else if (a == "--metal-scales" && i + 1 < argc) {
            options.metal_scales.clear();
            for (char *p = argv[++i]; *p;) {
                char *end;
                const double v = std::strtod(p, &end);
                if (end == p || v <= 0) break;
                options.metal_scales.push_back(v);
                p = *end == ',' ? end + 1 : end;
            }
        }
        else if (options.capture.empty() && a[0] != '-') options.capture = a;
        else {
            std::fputs(kUsage, stderr);
            return 64;
        }
    }
    if (options.capture.empty()) {
        std::fputs(kUsage, stderr);
        return 64;
    }
    return ps2::replay_gs(options);
}
