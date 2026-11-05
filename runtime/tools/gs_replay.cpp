// gs-replay: runs a GS capture (PS2_GS_RECORD, #66) through the renderer without the game.
//
//   gs-replay <capture> [--frames-dir <dir>] [--every <n>]
//
// PS2_GS=cpu|gpu|both picks the renderer and PS2_SCALE the scale, as in gt4-run;
// PS2_GS_CENSUS and PS2_GPU_PROFILE work on the replayed frames.

#include "ps2/gs_replay.hpp"

#include <cstdio>
#include <cstdlib>
#include <string>

int main(int argc, char **argv) {
    ps2::GsReplay options;
    for (int i = 1; i < argc; ++i) {
        const std::string a = argv[i];
        if (a == "--frames-dir" && i + 1 < argc) options.frames_dir = argv[++i];
        else if (a == "--every" && i + 1 < argc) options.every = static_cast<std::uint32_t>(std::strtoul(argv[++i], nullptr, 10));
        else if (options.capture.empty() && a[0] != '-') options.capture = a;
        else {
            std::fprintf(stderr, "usage: gs-replay <capture> [--frames-dir <dir>] [--every <n>]\n");
            return 2;
        }
    }
    if (options.capture.empty()) {
        std::fprintf(stderr, "usage: gs-replay <capture> [--frames-dir <dir>] [--every <n>]\n");
        return 2;
    }
    return ps2::replay_gs(options);
}
