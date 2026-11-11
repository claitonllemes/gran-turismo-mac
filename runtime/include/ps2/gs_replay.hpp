#pragma once

#include <cstdint>
#include <string>
#include <vector>

namespace ps2 {

// Replays a GS capture (PS2_GS_RECORD, #66) without the game. The renderer and scale come from
// the usual variables (PS2_GS, PS2_SCALE), and the census and GPU profile work as in the game.
struct GsReplay {
    std::string capture;
    // Where to write frame_<n>.ppm, named as `gt4-run --frames-dir` names them; empty for none.
    std::string frames_dir;
    // A frame every this many vblanks, counted from the capture's first frame.
    std::uint32_t every = 1;
    // Where to save the drawing state and GS memory, right after step `stop_after` (each GS
    // operation that can change memory is a step: a primitive, a local copy, a piece of an
    // upload), or at the end of the replay when it is 0. For `gs-replay diff`.
    std::string snapshot;
    std::uint64_t stop_after = 0;
    // Where to write the GPU profile of every replayed frame (PS2_GPU_PROFILE's format, one line
    // per pass); a summary per frame and per kind of pass is printed at the end. The compute
    // renderer gives every pass its own timestamps in this mode, so compare shares and runs made
    // the same way, not totals against normal mode.
    std::string profile;
    // Metal prototype (#56 part 2): replays on the CPU renderer while recording every batch, then
    // draws the recorded frames with Metal at each scale and writes GPU time per frame here.
    std::string metal;
    std::vector<double> metal_scales{1.0, 2.5, 4.0, 5.0};
    int metal_repeats = 5;
    // Where the prototype writes its main targets and the CPU renderer's, at the first scale.
    std::string metal_dump;
    // The hardware renderer's draw path (#69): replays on the CPU renderer while Metal draws every
    // untextured primitive from the same memory and the result is compared draw by draw (exact at 1x;
    // other scales only run). `hw_out` gets one line per draw.
    bool hw = false;
    double hw_scale_x = 1.0, hw_scale_y = 1.0;
    std::string hw_out;
    // How the draws get their pipelines (#72): async (default), uber, sync or compare; and where to write the list of keys seen.
    std::string hw_pipelines;
    std::string hw_keys;
    // Draw the way a game run does (#87, --hw-game): at 1x from the target table alone, without staging each draw from GS memory or reading it back, and without the CPU
    // rasteriser (#117), so the GPU is fed and timed as in the game. PS2_HW_CPU=1 keeps the CPU rasteriser and the 1x compare of the picture with its read-out.
    bool hw_game = false;
    // Check the hardware renderer's target table against the CPU renderer's GS memory (#80): slow.
    bool hw_check_targets = false;
    // Every this many frames, a GS state round trip through the hardware renderer (#88): its pages compared with the CPU renderer's memory, written back, saved and loaded again.
    unsigned hw_states = 0;
    // Instead of a capture: this many seeded random primitives through the same check (--hw-selftest).
    unsigned hw_selftest = 0;
    std::uint32_t hw_seed = 1;
};

int replay_gs(const GsReplay &options);

// One side of a diff: the gs-replay to run and the variables it runs with (NAME=value).
struct GsDiffSide {
    std::string exe;
    std::vector<std::string> env;
};

// Finds the step after which two replays of a capture stop having the same GS memory, from the
// same memory before it, and reports that step's drawing state and what differs.
struct GsDiff {
    std::string capture;
    GsDiffSide a, b;
    // Where the snapshots and the cropped pictures of the step's target go.
    std::string work_dir;
};

int diff_gs(const GsDiff &options);

}
