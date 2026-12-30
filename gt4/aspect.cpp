// Races at the screen's shape (#136): with `gt4-run --aspect auto` (the launcher's "Fill the screen in races") or a fixed W:H, a race
// fills a screen that is not 16:9, such as a MacBook's built-in display in full screen (16:10), and the HUD keeps its 16:9 layout. Menus,
// movies and photo mode keep the game's 16:9 picture with bars. Only ratios from 16:10 to 16:9 are taken for now; the hooks below are
// written for any ratio R, wider ones being a later issue (no ultrawide monitor to check them on).
//
// The game draws a 640-column frame for a 16:9 screen and the window stretches it to R while the race shows. So:
//
// - 3D (aspect_camera): RaceBase::initMonitor (0x00388A80) builds the race camera's 4x4 monitor matrix on its stack and hands it to the
//   camera through a virtual call, `jalr v0` at 0x00388B30 with `move a1, sp` in its delay slot. The hook just before it scales the
//   stack copy, which the camera copies: for R below 16:9 the y output column (1, 5, 9, 13) by R / (16/9), which keeps the game's
//   horizontal view and shows more above and below (Vert+); above 16:9 the x column (0, 4, 8, 12) by (16/9) / R (Hor+). The photo
//   pause calls initMonitor too. R is chosen there, so a window resized during a race changes it at the next race.
// - HUD (aspect_hud): RaceDisplay::render (0x0039F498, a0 = this) draws through the ortho matrix at this + 0x70, the game's 16:9 canvas
//   (left -106.667, right 746.667, top 480, bottom 0). Its entry makes it the largest 16:9 box centred on a screen of ratio R: below
//   16:9 top / bottom = 240 +/- 240 (16/9) / R, above it left / right = 320 -/+ 240 R. Only that canvas (or one this hook wrote) is
//   touched; at 16:9 the game's own words come back. Split-screen canvases are left alone, and a split-screen race is not filled.
// - Race font (aspect_font): RaceDisplay::render loads the font's x scale in 16:9 as `lui at, 0x3F40` (0.75 = (4/3) / (16/9)) at
//   0x0039F554; the hook after it gives (4/3) / R, so the glyphs keep their shape.
// - Mirror (aspect_mirror, aspect_mirror_rect): the rear-view mirror's rectangle is computed from the frame's width w (s0) and height h
//   (v0) after 0x0033EF70: 260 w / 640 wide, 58 h / 448 high, centred on the frame horizontally and at 49 h / 448 vertically, and
//   stored as x, y, width, height (f32) at a3 = s1 + 0xE2E0. The first hook (0x0033EF9C) notes w and h, the second (0x0033F048,
//   after the four stores) maps the rectangle into the centred 16:9 box like the HUD: below 16:9 its y and height by R / (16/9) around
//   the frame's middle row, above 16:9 its x and width by (16/9) / R around the middle column.
// - 2D screens over the race (aspect_ortho, aspect_text, aspect_text_end): the pre-race screens (menu context render, ortho call
//   returning to 0x002151A8) and the pause menu, pit menu and results (strobe renderer 0x003EC0B0, call returning to 0x003EC200) set a
//   0..640 x 480..0 canvas through the ortho function 0x004A5A90 (f12 left, f13 right, f14 bottom, f15 top). While the race is filled,
//   its entry widens that canvas by the same factor as the HUD's around its centre, and the strobe text, which is sized by the text style
//   parser (0x00490290, x and y scale at context + 0x24 / + 0x28) and not by the canvas, is scaled by the inverse on the same axis from
//   that ortho call to the renderer's next call after its draw (0x003EC240). The race monitor's strobe call (return 0x003DA294, seen at
//   the renderer's saved ra, sp + 0x60) is left as the game draws it.
//
// Scene (aspect_fill, read by the window): the race is filled while RaceDisplay::render ran in the last 30 frames (the HUD pauses about
// 23 at a race start) and photo mode is not on. Photo mode is a new display request (0x006184D0: + 0x24 pending, + 0x2C mode, + 0x30
// row) for row 2, the photo and movie row; it ends at the next race camera setup (leaving the photo pause runs initMonitor again).
//
// Nothing here writes save data: the camera matrix is a stack copy, the HUD matrix and the text scales belong to live objects, and the
// font and mirror values are registers. With the setting off (R = 16:9, the default) no hook writes anything, so the frames are the same
// as without these hooks. PS2_ASPECT_LOG=1 prints each race camera setup, each change of the filled state and each display request.
//
// The sites, the formulas and the scene rule come from GT4Recomp (moesuito/gt4-staticrecomp, native/display_aspect.hpp,
// native/display_aspect.cpp, native/display_aspect_hook.cpp, docs/decisions/0071-native-aspect-ratios-runtime-hooks.md,
// docs/ULTRAWIDE-NATIVE-STUDY.md, MIT); the code here is our own. Two differences: their font and mirror constants are patched into
// the ELF and read from a block in RAM, here the font hook sets the register; and the mirror's whole rectangle is mapped into the 16:9
// box (theirs changes only its width above 16:9), so it keeps its place and size under the HUD at 16:10 too.

#include "gt4/game_options.hpp"
#include "gt4/hooks.hpp"

#include "ps2/memory.hpp"
#include "ps2/system.hpp"
#include "ps2/video.hpp"

#include <algorithm>
#include <atomic>
#include <bit>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstdlib>

namespace gt4 {

namespace {

constexpr float kGame = 16.0f / 9.0f;
constexpr float kMinRatio = 1.6f;          // 16:10
constexpr double kSnap = 0.005;            // within 0.5% of 16:9 is 16:9 (1366 x 768 is 1.7786)

constexpr std::uint32_t kHudMatrix = 0x70;  // RaceDisplay + this: 16 f32, RaceDisplay::setProjectionMatrix's layout
constexpr std::uint32_t kRequest = 0x006184D0, kRequestPending = 0x24, kRequestMode = 0x2C, kRequestRow = 0x30;
constexpr std::uint32_t kPhotoRow = 2;
constexpr std::uint64_t kRaceWindow = 30;   // frames after the last RaceDisplay::render that still count as the race
constexpr std::uint32_t kMenuOrthoCall = 0x002151A8, kStrobeOrthoCall = 0x003EC200, kStrobeCaller = 0x60, kMonitorStrobeCall = 0x003DA294;
constexpr std::uint32_t kTextX = 0x24, kTextY = 0x28;
constexpr std::uint32_t kCanvasRight = 0x44200000u, kCanvasBottom = 0x43F00000u;  // 640.0f, 480.0f (left and top are 0)

bool log_on() {
    static const bool on = std::getenv("PS2_ASPECT_LOG") != nullptr;
    return on;
}

std::uint32_t bits(float v) { return std::bit_cast<std::uint32_t>(v); }
float value(std::uint32_t w) { return std::bit_cast<float>(w); }

// EE thread: the ratio the last race camera was set up for (16:9 before the first one and with the setting off).
float g_ratio = kGame;
// The window asks from its own thread: the filled ratio and the last frame it holds for.
std::atomic<float> g_fill_ratio{0.0f};
std::atomic<std::uint64_t> g_fill_until{0};
bool g_filled_logged = false;

// Photo mode, from the display requests (EE thread).
bool g_photo = false, g_have_request = false;
std::uint32_t g_request[3] = {};

// The last RaceDisplay::render had a split-screen canvas: neither its font nor its mirror is changed.
bool g_split = false;

// The frame's width and height the mirror's rectangle is computed from.
std::uint32_t g_mirror_w = 0, g_mirror_h = 0;

// The strobe text window: open from a widened strobe ortho call to the end of that overlay's draw.
bool g_text_open = false;
double g_text_x = 1.0, g_text_y = 1.0;

// The ratio a race is set up for now: 16:9 with the setting off, while the game draws 4:3, or (Auto) before there is a window.
float wanted_ratio() {
    float r = ps2::g_gameplay.race_aspect.load(std::memory_order_relaxed);
    if (r == 0.0f || !ps2::picture_wide()) return kGame;
    if (r < 0.0f) r = ps2::window_aspect();
    if (!(r > 0.0f)) return kGame;
    r = std::clamp(r, kMinRatio, kGame);
    return std::fabs(r / kGame - 1.0f) <= kSnap ? kGame : r;
}

bool filled_now() { return g_fill_ratio.load(std::memory_order_relaxed) > 0.0f && ps2::frame_count() <= g_fill_until.load(std::memory_order_relaxed); }

void note_fill(bool on) {
    if (on == g_filled_logged) return;
    g_filled_logged = on;
    if (log_on()) std::fprintf(stderr, "[aspect] frame %llu: race %s\n", static_cast<unsigned long long>(ps2::frame_count()), on ? "fills the screen" : "back to 16:9");
}

// Reads the display request; true when it is a new one (pending rises, or the mode or row changes).
bool new_request() {
    const std::uint32_t now[3] = {ps2::ld32(kRequest + kRequestPending), ps2::ld32(kRequest + kRequestMode), ps2::ld32(kRequest + kRequestRow)};
    const bool fresh = g_have_request && ((now[0] && !g_request[0]) || now[1] != g_request[1] || now[2] != g_request[2]);
    g_have_request = true;
    std::copy(now, now + 3, g_request);
    if (fresh && log_on())
        std::fprintf(stderr, "[aspect] frame %llu: display request pending %u mode %u row %u\n", static_cast<unsigned long long>(ps2::frame_count()), now[0], now[1], now[2]);
    return fresh;
}

// --- HUD canvas ---

struct Canvas {
    double left, right, top, bottom;
};

constexpr Canvas kGameCanvas{-320.0 / 3.0, 2240.0 / 3.0, 480.0, 0.0};
constexpr int kZero[10] = {1, 2, 3, 4, 6, 7, 8, 9, 11, 14};

// The four words setProjectionMatrix writes for a canvas, in single precision as it does.
struct HudWords {
    std::uint32_t m0 = 0, m5 = 0, m12 = 0, m13 = 0;
    bool operator==(const HudWords &) const = default;
};

HudWords hud_words(const Canvas &c) {
    const float l = static_cast<float>(c.left), r = static_cast<float>(c.right), t = static_cast<float>(c.top), b = static_cast<float>(c.bottom);
    return {bits(2.0f / (r - l)), bits(2.0f / (b - t)), bits((l + r) / (l - r)), bits((t + b) / (t - b))};
}

Canvas hud_canvas(float ratio) {
    if (ratio > kGame) return {320.0 - 240.0 * ratio, 320.0 + 240.0 * ratio, 480.0, 0.0};
    const double half = 240.0 * kGame / ratio;
    return {kGameCanvas.left, kGameCanvas.right, 240.0 + half, 240.0 - half};
}

bool decode(const std::uint32_t w[16], Canvas &c) {
    for (const int i : kZero)
        if (w[i]) return false;
    if (w[10] != bits(-1.0f) || w[15] != bits(1.0f)) return false;
    const double m0 = value(w[0]), m5 = value(w[5]), m12 = value(w[12]), m13 = value(w[13]);
    if (!(m0 > 0.0) || !(m5 < 0.0) || !std::isfinite(m12) || !std::isfinite(m13)) return false;
    const double width = 2.0 / m0, height = -2.0 / m5, sx = -m12 * width, sy = m13 * height;
    c = {(sx - width) / 2.0, (sx + width) / 2.0, (sy + height) / 2.0, (sy - height) / 2.0};
    return true;
}

bool close_to(double a, double b) { return std::fabs(a - b) <= 0.05; }

bool game_canvas(const Canvas &c) {
    return close_to(c.left, kGameCanvas.left) && close_to(c.right, kGameCanvas.right) && close_to(c.top, kGameCanvas.top) && close_to(c.bottom, kGameCanvas.bottom);
}

// RaceSplitDisplayBase::initialize's halves: -106.667..320 x 480 high, or 0..640 x 240 high.
bool split_canvas(const Canvas &c) {
    return (close_to(c.left, kGameCanvas.left) && close_to(c.right, 320.0) && close_to(c.top - c.bottom, 480.0)) ||
           (close_to(c.left, 0.0) && close_to(c.right, 640.0) && close_to(c.top - c.bottom, 240.0));
}

// The game's own words of up to eight RaceDisplay matrices and the words written there last, so that 16:9 gives them back exactly and a
// new object at a reused address is taken as the game's again.
struct Slot {
    std::uint32_t address = 0;
    bool used = false;
    HudWords original, written;
};
Slot g_slots[8];
int g_next_slot = 0;

// Returns false for a split-screen canvas.
bool apply_hud(std::uint32_t self) {
    const std::uint32_t at = self + kHudMatrix;
    std::uint32_t w[16];
    for (std::uint32_t i = 0; i < 16; ++i) w[i] = ps2::ld32(at + 4 * i);
    Canvas canvas{};
    const bool decoded = decode(w, canvas);
    if (decoded && split_canvas(canvas)) return false;
    const HudWords now{w[0], w[5], w[12], w[13]};
    Slot *slot = nullptr;
    for (Slot &s : g_slots)
        if (s.used && s.address == at) slot = &s;
    const bool ours = slot && now == slot->written && w[10] == bits(-1.0f) && w[15] == bits(1.0f);
    if (!ours) {
        if (!decoded || !game_canvas(canvas)) return true;  // the 4:3 canvas or anything else: left alone
        if (!slot) {
            slot = &g_slots[g_next_slot];
            g_next_slot = (g_next_slot + 1) % 8;
        }
        *slot = {at, true, now, now};
    }
    const HudWords target = g_ratio == kGame ? slot->original : hud_words(hud_canvas(g_ratio));
    if (target == now) return true;
    ps2::st32(at + 0, target.m0);
    ps2::st32(at + 20, target.m5);
    ps2::st32(at + 48, target.m12);
    ps2::st32(at + 52, target.m13);
    slot->written = target;
    return true;
}

// One axis of an ortho canvas widened by `factor` around its centre.
void widen(std::uint32_t &low, std::uint32_t &high, double factor) {
    const double a = value(low), b = value(high), centre = (a + b) / 2.0;
    low = bits(static_cast<float>(centre + (a - centre) * factor));
    high = bits(static_cast<float>(centre + (b - centre) * factor));
}

std::uint32_t scaled(std::uint32_t word, double factor) { return factor == 1.0 ? word : bits(static_cast<float>(value(word) * factor)); }

// The ratio a filled picture is shown at, or 0: asked by the window on every present.
float fill_query() {
    const float r = g_fill_ratio.load(std::memory_order_relaxed);
    return r > 0.0f && ps2::frame_count() <= g_fill_until.load(std::memory_order_relaxed) ? r : 0.0f;
}

[[maybe_unused]] const bool g_registered = (ps2::set_fill_query(&fill_query), true);

}

// 0x00388B2C, `move a0, s1` before `jalr v0` / `move a1, sp`: the monitor matrix at sp, scaled for the screen's ratio.
bool aspect_camera(ps2::Cpu &c) {
    g_ratio = wanted_ratio();
    g_photo = false;
    new_request();
    const std::uint32_t sp = c.r[29].w[0];
    if (log_on()) std::fprintf(stderr, "[aspect] frame %llu: race camera set up for %.4f\n", static_cast<unsigned long long>(ps2::frame_count()), static_cast<double>(g_ratio));
    if (g_ratio == kGame) return false;
    const bool narrower = g_ratio < kGame;
    const float k = narrower ? g_ratio / kGame : kGame / g_ratio;
    // The y output column (1, 5, 9, 13) below 16:9, the x one (0, 4, 8, 12) above it.
    for (std::uint32_t i = narrower ? 1 : 0; i < 16; i += 4) ps2::st32(sp + 4 * i, bits(value(ps2::ld32(sp + 4 * i)) * k));
    return false;
}

// 0x0039F498, `addiu sp, sp, -64` (entry of RaceDisplay::render): the HUD canvas, and the race shows.
// It also tells the runner a race shows (ps2::note_race, #168), whatever the aspect setting.
// The options changed in the in-game menu also reach the race here (game_options.cpp, #417).
bool aspect_hud(ps2::Cpu &c) {
    game_options::race_frame(c.r[4].w[0]);
    hud_items(c.r[4].w[0]);
    if (new_request()) g_photo = g_request[2] == kPhotoRow;
    g_split = !apply_hud(c.r[4].w[0]);
    ps2::note_race();
    const std::uint64_t frame = ps2::frame_count();
    if (g_ratio != kGame && !g_split && !g_photo) {
        g_fill_ratio.store(g_ratio, std::memory_order_relaxed);
        g_fill_until.store(frame + kRaceWindow, std::memory_order_relaxed);
    } else if (g_photo) {
        g_fill_until.store(0, std::memory_order_relaxed);
    }
    note_fill(filled_now());
    return false;
}

// 0x0039F558, `mtc1 at, f12` after `lui at, 0x3F40`: the race font's x scale in 16:9.
bool aspect_font(ps2::Cpu &c) {
    if (g_ratio != kGame && !g_split) ps2::set32(c.r[1], bits(4.0f / 3.0f / g_ratio));
    return false;
}

// 0x0033EF9C, `sll v1, v1, 1` after `addiu t0, zero, 640`: the frame's width (s0) and height (v0) the mirror is placed in.
bool aspect_mirror(ps2::Cpu &c) {
    g_mirror_w = c.r[16].w[0];
    g_mirror_h = c.r[2].w[0];
    return false;
}

// 0x0033F048, `lui v0, 1` after the stores of the mirror's rectangle at a3: the rectangle mapped into the centred 16:9 box.
bool aspect_mirror_rect(ps2::Cpu &c) {
    if (g_ratio == kGame || g_split) return false;
    const std::uint32_t rect = c.r[7].w[0];
    const bool narrower = g_ratio < kGame;
    const std::uint32_t at = rect + (narrower ? 4 : 0), size = rect + (narrower ? 12 : 8);
    const float k = narrower ? g_ratio / kGame : kGame / g_ratio;
    const float middle = static_cast<float>(narrower ? g_mirror_h : g_mirror_w) / 2.0f;
    ps2::st32(at, bits(middle + (value(ps2::ld32(at)) - middle) * k));
    ps2::st32(size, bits(value(ps2::ld32(size)) * k));
    return false;
}

// 0x004A5A90, `sub.s f5, f12, f13` (entry of the ortho function): the canvas of the 2D screens drawn over a filled race.
bool aspect_ortho(ps2::Cpu &c) {
    const std::uint32_t ra = c.r[31].w[0];
    if (ra != kMenuOrthoCall && ra != kStrobeOrthoCall) return false;
    if (ra == kStrobeOrthoCall) {
        g_text_open = false;
        if (ps2::ld32(c.r[29].w[0] + kStrobeCaller) == kMonitorStrobeCall) return false;
    }
    if (!filled_now()) return false;
    const float r = g_fill_ratio.load(std::memory_order_relaxed);
    if (c.f[12] != 0 || c.f[13] != kCanvasRight || c.f[14] != kCanvasBottom || c.f[15] != 0) return false;
    if (r > kGame) widen(c.f[12], c.f[13], r / kGame);
    else widen(c.f[14], c.f[15], kGame / r);
    if (ra == kStrobeOrthoCall) {
        g_text_open = true;
        g_text_x = r > kGame ? kGame / r : 1.0;
        g_text_y = r < kGame ? r / kGame : 1.0;
    }
    return false;
}

// 0x004903A4, `beqz s0, ...` after the text style parser's loop: its x and y text scales, while a widened strobe overlay draws.
bool aspect_text(ps2::Cpu &c) {
    if (!g_text_open) return false;
    const std::uint32_t context = c.r[18].w[0];
    ps2::st32(context + kTextX, scaled(ps2::ld32(context + kTextX), g_text_x));
    ps2::st32(context + kTextY, scaled(ps2::ld32(context + kTextY), g_text_y));
    return false;
}

// 0x003EC240, `jal 0x004A5400` after the strobe renderer's draw: the end of the text window.
bool aspect_text_end(ps2::Cpu &) {
    g_text_open = false;
    return false;
}

}
