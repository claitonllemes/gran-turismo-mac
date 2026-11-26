// Wind volume (#164), with the runner's WIND setting (100% by default, as on a PS2).
//
// GT4 plays two wind sounds for the player's car, both growing with speed, that can cover the engine. Every frame the
// per-car sound update 0x003B5E80 fills a parameter block on its stack and hands it (a1 = sp) to the car sound mixer
// 0x00392640; the two winds are the volumes at +88 and +128 of that block, stored next to each other:
//
//     0x003B6478  ...                      ; f20 = 0x003F3A68(car, 7)
//     0x003B6480  jal   0x0034FBC0         ; a curve read from the car's sound table at sp + 768
//     0x003B648C  mul.s f20, f20, f0
//     0x003B649C  swc1  f20, 128(sp)       ; the in-car wind
//     0x003B64A0  jal   0x003F3A68         ; f20 = 0x003F3A68(car, 8)
//     0x003B64B0  jal   0x0034FA90         ; another curve from the same table (sp + 736)
//     0x003B64C0  mul.s f20, f20, f0
//     0x003B64DC  swc1  f20, 88(sp)        ; the air-flow wind
//
// - +128, the in-car wind (a long loop, SPU2 sample 0x279C0): 0 in the chase view, grows with speed in the roof and
//   bumper views (about 0.3 to 1.4 on Tsukuba).
// - +88, the air-flow wind: heard in every view and doubled in the roof and bumper views; it grows with speed (about 4.4
//   at 300 km/h on the Test Course in the chase view) and drops to 0 at once in another car's slipstream.
//
// Both are 0 for every car but the player's. The mixer smooths each layer (up at once, down by 0.05 a frame) and turns
// it into its voice's level, so scaling the stored values scales the two winds and nothing else: the engine layers,
// tyres and the other cars come from other fields of the block. Found by dumping the block on recorded laps (the replay
// is deterministic, so runs differ only by what was changed) and checked by zeroing each field: the frames stay
// identical and the audio drops only where that wind plays.
//
// GT4Recomp's PR #260 (moesuito/gt4-staticrecomp) wanted the same setting at other addresses; on this binary those are
// a "car sounds off" flag and the volume of every car sound (#164 has the details). Nothing here comes from it.

#include "gt4/hooks.hpp"

#include "ps2/fpu.hpp"
#include "ps2/system.hpp"

#include <bit>
#include <cstdint>

namespace gt4 {

// 0x003B649C `swc1 f20, 128(sp)` and 0x003B64DC `swc1 f20, 88(sp)`: f20 *= WIND / 100 before the game stores it.
bool wind_volume(ps2::Cpu &c) {
    const int percent = ps2::g_gameplay.wind_volume.load(std::memory_order_relaxed);
    if (percent >= 100) return false;
    c.f[20] = percent <= 0 ? 0u : ps2::fp::mul(c.f[20], std::bit_cast<std::uint32_t>(static_cast<float>(percent) / 100.0f));
    return false;
}

}
