// Wind volume in the in-car views (#164), with the runner's WIND setting (100% by default, as on a PS2).
//
// In the roof and bumper views GT4 plays a long aerodynamic loop (SPU2 sample 0x279C0, about 5 s) whose volume rises
// with speed and can cover the engine. Every frame the per-car sound update 0x003B5E80 fills a parameter block on its
// stack and hands it (a1 = sp) to the car sound mixer 0x00392640. The wind's volume is the block's +128:
//
//     0x003B6478  ...                      ; f20 = 0x003F3A68(car, 7)
//     0x003B6480  jal   0x0034FBC0         ; a curve read from the car's sound table at sp + 768
//     0x003B648C  mul.s f20, f20, f0
//     0x003B649C  swc1  f20, 128(sp)       ; the wind's volume
//
// It is 0 in the chase view and for every car but the player's; in the roof and bumper views it grows with speed
// (about 0.3 to 1.4 on Tsukuba). The mixer smooths it per layer (this + 1128: up at once, down by 0.05 a frame) and
// turns it into the voice's level, so scaling the stored value scales the wind and nothing else: the engine layers,
// tyres and the other cars come from other fields of the block. Found by dumping the block in the chase and in-car
// views of the same recorded lap (deterministic, so the dumps differ only by the view) and checked by zeroing it: the
// frames stay identical and the audio drops only in the in-car stretches.
//
// GT4Recomp's PR #260 (moesuito/gt4-staticrecomp) wanted the same setting at other addresses; on this binary those are
// a "car sounds off" flag and the volume of every car sound (#164 has the details). Nothing here comes from it.

#include "gt4/hooks.hpp"

#include "ps2/fpu.hpp"
#include "ps2/system.hpp"

#include <bit>
#include <cstdint>

namespace gt4 {

// 0x003B649C, `swc1 f20, 128(sp)`: f20 *= WIND / 100 before the game stores it.
bool wind_volume(ps2::Cpu &c) {
    const int percent = ps2::g_gameplay.wind_volume.load(std::memory_order_relaxed);
    if (percent >= 100) return false;
    c.f[20] = percent <= 0 ? 0u : ps2::fp::mul(c.f[20], std::bit_cast<std::uint32_t>(static_cast<float>(percent) / 100.0f));
    return false;
}

}
