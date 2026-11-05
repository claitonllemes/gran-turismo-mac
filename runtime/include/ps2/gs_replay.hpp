#pragma once

#include <cstdint>
#include <string>

namespace ps2 {

// Replays a GS capture (PS2_GS_RECORD, #66) without the game. The renderer and scale come from
// the usual variables (PS2_GS, PS2_SCALE), and the census and GPU profile work as in the game.
struct GsReplay {
    std::string capture;
    // Where to write frame_<n>.ppm, named as `gt4-run --frames-dir` names them; empty for none.
    std::string frames_dir;
    // A frame every this many vblanks, counted from the capture's first frame.
    std::uint32_t every = 1;
};

int replay_gs(const GsReplay &options);

}
