#pragma once

// Interface of the GIF (implementation in gif.cpp): transfer / render entry points per path, PATH3 mask and idle hooks from VIF1,
// signal scanning, the GIF registers and their save-state hooks.

#include <cstdint>

namespace ps2::state {
class Stream;
}

namespace ps2::gif {

void state(ps2::state::Stream &s);

void reset();
void stats();
void transfer(int path, const std::uint8_t *data, std::uint32_t qwc);
// An XGKICK's packet on PATH1, read straight from VU memory: `rest` is the part that wrapped to its start (rest_qwc 0 when none did). It stays one message to the render thread.
void kick(const std::uint8_t *data, std::uint32_t qwc, const std::uint8_t *rest, std::uint32_t rest_qwc);
void render(int path, const std::uint8_t *data, std::uint32_t qwc);
void render_reset();
// The packet state of the paths on the thread that draws, for GS captures (#66).
void render_state(ps2::state::Stream &s);
void scan_signals(int path, const std::uint8_t *data, std::uint32_t qwc);
bool busy(int path);
std::uint32_t read(std::uint32_t a);
void write(std::uint32_t a, std::uint32_t v);
// MSKPATH3 from VIF1, reported back to the EE in GIF_STAT.M3P
void set_path3_masked(bool masked);
// Forgets PATH3 data held back by the mask, on the thread that holds it
void drop_held();
// VIF1 has run out of work (its DMA ended), so an unmasked PATH3 has the GIF to itself
void vif1_idle();

}
