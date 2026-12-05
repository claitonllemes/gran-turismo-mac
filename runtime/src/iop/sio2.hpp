#pragma once

// Interface of the SIO2 (implementation in sio2.cpp): register read / write, DMA arming, the pad input setters (buttons, axes,
// pressure, connected) and the readback of buttons, reset and save-state hooks.

#include <cstdint>

namespace ps2::state {
class Stream;
}

namespace ps2::iop::sio2 {

void state(ps2::state::Stream &s);

void reset();
std::uint32_t read(std::uint32_t a);
void write(std::uint32_t a, std::uint32_t v);
void arm_dma(int channel, std::uint32_t madr, std::uint32_t block_words, std::uint32_t blocks);
void set_buttons(int pad, std::uint16_t pressed_mask);
// The buttons last set from the host, any thread.
std::uint16_t buttons(int pad);
void set_axis(int pad, int axis, std::uint8_t value);
void set_pressure(int pad, int button, std::uint8_t value);
// What the game reads from a pad at its next poll: the held buttons (set bit = held), the axes (rx, ry, lx, ly) and the
// pressure byte per button bit. EE thread (#146).
struct Input {
    std::uint16_t buttons = 0;
    std::uint8_t axes[4] = {0x80, 0x80, 0x80, 0x80};
    std::uint8_t pressure[16] = {};
};
Input input(int pad);
void set_connected(int pad, bool connected);
std::uint16_t rumble(int pad);
void flush_cards(bool at_exit = false);

}
