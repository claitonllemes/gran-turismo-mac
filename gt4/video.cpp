// GT4's race video output. The game's Screen Settings has a "Video Output"
// option (Normal, Progressive 480p, HDTV 1080i) that only applies while
// racing: menus stay 480i. With `gt4-run --progressive`, races run in 480p
// even when the save says Normal, so every race frame is a full 640x448
// picture instead of two 224-line fields. The save is not touched: the hook
// changes the register the game just loaded, not the setting in memory.

#include "gt4/hooks.hpp"

#include "ps2/system.hpp"

namespace gt4 {

// 0x00436640 enters the race video mode. It loads the setting from the screen
// object (`lw v1, 0x16B0(s1)` at 0x0043665C: 0 Normal, 1 480p, 2 1080i) and
// branches on it at 0x00436660: 1 calls 0x001074D0 with the 480p mode (6,
// 640x448, which reaches SetGsCrt(0, 0x50, 1)), 0 with the 480i one. The
// callers ignore its return value, which it reads again from memory.
bool race_video(ps2::Cpu &c) {
    if (ps2::g_options.progressive && c.r[3].w[0] == 0) ps2::set32(c.r[3], 1);
    return false;
}

}
