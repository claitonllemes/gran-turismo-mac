// GT4 widescreen. With `gt4-run --widescreen`, the game enters its own
// 16:9 mode (wide_mode), and the text, which GT4 leaves stretched in 16:9, comes out at the
// right aspect ratio (text_width and text_scale), and the 16:9 video preset comes back
// after the game loads the save's settings (screen_preset), which
// takes the race's 3D camera to 16:9.
//
// The text fix comes from Aero_'s research on the "Widescreen 16:9" patch for
// SCUS-97328 in PCSX2/pcsx2_patches; here it becomes C++ called by the translated
// code, without writing instructions to memory.

#include "gt4/hooks.hpp"

#include "ps2/system.hpp"
#include "ps2/video.hpp"

namespace gt4 {

namespace {

// The game's screen mode byte: nonzero in 16:9.
constexpr std::uint32_t kWideMode = 0x006184F0u;

bool wide() { return ps2::ld8(kWideMode) != 0; }

// The game's video preset table, 48 bytes per mode, filled in at
// initialization: 0 = 4:3, 1 = 16:9, 2 = 4:3 progressive, 3 = 16:9 progressive.
constexpr std::uint32_t kPresets = 0x00622E90u;
constexpr std::uint32_t kPresetWords = 11;        // 44 bytes: what 0x00439108 copies
constexpr std::uint32_t kAppScreen = 0x00622F4Cu; // pointer to the application object
constexpr std::uint32_t kScreenObject = 0x38CB0u; // screen object inside the application object
constexpr std::uint32_t kScreenPreset = 36;       // preset corrente dentro do objeto de tela

// Video preset that came from the save, kept to give it back on saving. On a
// card without a save (the first one) nothing is loaded and there is nothing to give back.
std::uint32_t g_saved_preset[kPresetWords];
bool g_have_saved_preset = false;

// The game's own 16:9 flag in the screen object (written by the Screen Settings setter 0x00437110, read by the race HUD and photo
// mode). It is part of the settings block the save carries, at buffer + 0x0C. The hooks here never write it: under --widescreen it
// keeps the save's value, so it is the player's own Aspect Ratio choice.
constexpr std::uint32_t kScreenWide = 0x14;

// Index (0 to 3) of the table preset equal to `words`, or 4 if none is.
std::uint32_t preset_mode(const std::uint32_t *words) {
    for (std::uint32_t i = 0; i < 4; ++i) {
        bool same = true;
        for (std::uint32_t w = 0; w < kPresetWords; ++w)
            if (ps2::ld32(kPresets + 48 * i + 4 * w) != words[w]) same = false;
        if (same) return i;
    }
    return 4;
}

std::uint32_t preset_mode(std::uint32_t at) {
    std::uint32_t words[kPresetWords];
    for (std::uint32_t w = 0; w < kPresetWords; ++w) words[w] = ps2::ld32(at + 4 * w);
    return preset_mode(words);
}

// The window shows the picture at 16:9 while the game is in its own 16:9 mode, which without --widescreen is the Screen Settings
// choice (#64); with --widescreen it always is.
[[maybe_unused]] const bool g_wide_query = (ps2::set_wide_query(&wide), true);

}

// 0x00439108 copies the requested video mode into the screen structure (a0):
// a1 nonzero is 16:9 and a2 is progressive. Both the boot and the game's screen
// option go through here, so requesting 16:9 here puts the whole game in
// 16:9 without changing the save. Without --widescreen the game's option applies.
bool wide_mode(ps2::Cpu &c) {
    if (ps2::g_options.widescreen) ps2::set32(c.r[5], 1);
    return false;
}

// 0x004390D0 answers whether the screen structure (a0) is in 16:9 (width /
// height >= 1.5). The save brings the structure ready-made and copies it without going through
// 0x00439108, so with --widescreen the answer is always yes.
bool wide_query(ps2::Cpu &c) {
    if (!ps2::g_options.widescreen) return false;
    ps2::set32(c.r[2], 1);
    c.pc = c.r[31].w[0];
    return true;
}

// Text drawing: f26 has just received the character's width
// (`lwc1 f26, 0x24(s2)` at 0x00492A30). In 16:9 it becomes 3/4: 640 pixels of 4:3
// take up the width of 16:9.
bool text_width(ps2::Cpu &c) {
    if (wide()) c.f[26] = ps2::fp::mul(c.f[26], 0x3F400000u); // 0.75
    return false;
}

// 0x0043ABE4 comes right after 0x00437608, which on thread 19 copies the
// save's settings over the screen object, including the current video
// preset. The 3D camera takes the projection ratio from that preset
// (275 x 0.97 / 205 = 1.3012 in 4:3, 425 x 0.98 / 240 = 1.735 in 16:9), and the
// save carries the 4:3 one, which undid the 16:9 that 0x00439108 set at initialization.
// With --widescreen the 16:9 preset (interlaced or progressive, like the save's)
// comes back, as if the game's screen option were set to 16:9.
bool screen_preset(ps2::Cpu &c) {
    if (!ps2::g_options.widescreen) return false;
    const std::uint32_t dst = c.r[16].w[0] + kScreenObject + kScreenPreset;
    const std::uint32_t found = preset_mode(dst);
    const std::uint32_t mode = found < 4 ? found : 0;
    for (std::uint32_t w = 0; w < kPresetWords; ++w) {
        g_saved_preset[w] = ps2::ld32(dst + 4 * w);
        ps2::st32(dst + 4 * w, ps2::ld32(kPresets + 48 * (mode | 1u) + 4 * w));
    }
    g_have_saved_preset = true;
    return false;
}

// 0x00437580 is the end of the copy of the settings block (4544 bytes from
// object + 8) to the save buffer, which is in a0 (r4). The 16:9 preset
// above belongs to the live game, not to a player's choice: the save gets the preset that matches the
// game's own 16:9 flag (kScreenWide, copied to buffer + 0x0C), as the game's Screen Settings would leave it.
// The preset is at buffer + 28. While the player has not changed the Aspect Ratio, that is the save's own
// preset, so --widescreen does not change the save; after a change in the menu, it is the one the player
// picked (#64), not the one the save came with. With nothing loaded (first save on an empty card), it is
// the table preset of the same variant, interlaced or progressive.
bool screen_save(ps2::Cpu &c) {
    if (!ps2::g_options.widescreen) return false;
    const std::uint32_t screen = ps2::ld32(kAppScreen) + kScreenObject;
    if (c.r[16].w[0] != screen) return false;
    const std::uint32_t out = c.r[4].w[0] + (kScreenPreset - 8);
    const std::uint32_t wide_bit = ps2::ld8(c.r[4].w[0] + (kScreenWide - 8)) != 0 ? 1u : 0u;
    const std::uint32_t saved_mode = g_have_saved_preset ? preset_mode(g_saved_preset) : 4;
    if (saved_mode < 4 ? (saved_mode & 1u) == wide_bit : g_have_saved_preset && wide_bit == 0) {
        for (std::uint32_t w = 0; w < kPresetWords; ++w) ps2::st32(out + 4 * w, g_saved_preset[w]);
        return false;
    }
    const std::uint32_t live = preset_mode(screen + kScreenPreset);
    const std::uint32_t mode = (live < 4 ? live & 2u : 0u) | wide_bit;
    for (std::uint32_t w = 0; w < kPresetWords; ++w) ps2::st32(out + 4 * w, ps2::ld32(kPresets + 48 * mode + 4 * w));
    return false;
}

// 0x0044DBC0 receives the text scale (f12, f13), copies the input f12
// to f2 and multiplies f2 by the object's horizontal factor, which it reads with
// `lwc1 f12, 0x18(v0)` (0x0044DBD8). The original patch erases that read;
// here, right after it, f12 goes back to being the input one. In 4:3 nothing changes.
bool text_scale(ps2::Cpu &c) {
    if (wide()) c.f[12] = c.f[2];
    return false;
}

}
