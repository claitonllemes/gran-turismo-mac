// gt4-run's window (implementation of window.hpp): SDL2 window with a CAMetalLayer, keyboard and controller polling with the
// default and --controls bindings, rumble, frame pacing, fullscreen, and the hand-off to the in-game menu. open_window() and
// run_window() are the entry points.

#include "window.hpp"

#include "chime.hpp"
#include "home_button.hpp"
#include "menu.hpp"

#include "gt4/car_care.hpp"
#include "gt4/game_options.hpp"

#include "ps2/system.hpp"

#include <SDL.h>
#include <SDL_metal.h>
#include <CoreFoundation/CoreFoundation.h>
#include <mach/mach.h>
#include <objc/message.h>
#include <objc/runtime.h>
#include <sys/resource.h>

#include <algorithm>
#include <array>
#include <atomic>
#include <bit>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <fstream>
#include <iterator>
#include <string>
#include <thread>
#include <utility>
#include <vector>

namespace {

enum Button : std::uint16_t {
    kSelect = 1u << 0,
    kL3 = 1u << 1,
    kR3 = 1u << 2,
    kStart = 1u << 3,
    kUp = 1u << 4,
    kRight = 1u << 5,
    kDown = 1u << 6,
    kLeft = 1u << 7,
    kL2 = 1u << 8,
    kR2 = 1u << 9,
    kL1 = 1u << 10,
    kR1 = 1u << 11,
    kTriangle = 1u << 12,
    kCircle = 1u << 13,
    kCross = 1u << 14,
    kSquare = 1u << 15,
};

struct KeyBinding {
    SDL_Scancode key;
    std::uint16_t button;
};

// a controller input is a button, or a trigger axis when button is SDL_CONTROLLER_BUTTON_INVALID
struct PadBinding {
    SDL_GameControllerButton button;
    SDL_GameControllerAxis axis;
    std::uint16_t mask;
};

std::vector<KeyBinding> g_keys = {
    {SDL_SCANCODE_UP, kUp},        {SDL_SCANCODE_DOWN, kDown},        {SDL_SCANCODE_LEFT, kLeft}, {SDL_SCANCODE_RIGHT, kRight}, {SDL_SCANCODE_Z, kCross}, {SDL_SCANCODE_X, kCircle},
    {SDL_SCANCODE_A, kSquare},     {SDL_SCANCODE_S, kTriangle},       {SDL_SCANCODE_Q, kL1},      {SDL_SCANCODE_W, kR1},        {SDL_SCANCODE_1, kL2},    {SDL_SCANCODE_2, kR2},
    {SDL_SCANCODE_RETURN, kStart}, {SDL_SCANCODE_BACKSPACE, kSelect},
};

constexpr SDL_GameControllerAxis kNoAxis = SDL_CONTROLLER_AXIS_INVALID;
constexpr SDL_GameControllerButton kNoButton = SDL_CONTROLLER_BUTTON_INVALID;

// GT4's own default setup drives with Cross (gas) and Square (brake) and shifts a manual gearbox with R2 and L2, so
// the triggers are the pedals: RT on Cross and LT on Square, with their pressure (#133). R2 and L2 have only their keys
// (#167). Outside a race the triggers are R2 and L2 whatever they are bound to (#168, poll_port). The launcher's
// defaults (launcher/src/settings.rs, BUTTONS) are the same.
std::vector<PadBinding> g_pad_buttons = {
    {SDL_CONTROLLER_BUTTON_A, kNoAxis, kCross},
    {SDL_CONTROLLER_BUTTON_B, kNoAxis, kCircle},
    {SDL_CONTROLLER_BUTTON_X, kNoAxis, kSquare},
    {SDL_CONTROLLER_BUTTON_Y, kNoAxis, kTriangle},
    {SDL_CONTROLLER_BUTTON_LEFTSHOULDER, kNoAxis, kL1},
    {SDL_CONTROLLER_BUTTON_RIGHTSHOULDER, kNoAxis, kR1},
    {kNoButton, SDL_CONTROLLER_AXIS_TRIGGERRIGHT, kCross},
    {kNoButton, SDL_CONTROLLER_AXIS_TRIGGERLEFT, kSquare},
    {SDL_CONTROLLER_BUTTON_LEFTSTICK, kNoAxis, kL3},
    {SDL_CONTROLLER_BUTTON_RIGHTSTICK, kNoAxis, kR3},
    {SDL_CONTROLLER_BUTTON_BACK, kNoAxis, kSelect},
    {SDL_CONTROLLER_BUTTON_START, kNoAxis, kStart},
    {SDL_CONTROLLER_BUTTON_DPAD_UP, kNoAxis, kUp},
    {SDL_CONTROLLER_BUTTON_DPAD_DOWN, kNoAxis, kDown},
    {SDL_CONTROLLER_BUTTON_DPAD_LEFT, kNoAxis, kLeft},
    {SDL_CONTROLLER_BUTTON_DPAD_RIGHT, kNoAxis, kRight},
};

constexpr struct {
    const char *name;
    std::uint16_t mask;
} kButtonNames[] = {
    {"select", kSelect}, {"l3", kL3}, {"r3", kR3}, {"start", kStart},       {"up", kUp},         {"right", kRight}, {"down", kDown},     {"left", kLeft}, {"l2", kL2},
    {"r2", kR2},         {"l1", kL1}, {"r1", kR1}, {"triangle", kTriangle}, {"circle", kCircle}, {"cross", kCross}, {"square", kSquare},
};

std::string trim(const std::string &text) {
    const auto first = text.find_first_not_of(" \t\r");
    if (first == std::string::npos) return {};
    return text.substr(first, text.find_last_not_of(" \t\r") - first + 1);
}

// One binding per line: "key <button> <SDL scancode name>" or "pad <button> <SDL controller button or axis name>".
// The file replaces every default binding; a button without a line is unbound.
bool load_controls(const std::string &path) {
    std::ifstream in(path);
    if (!in) {
        std::fprintf(stderr, "[controls] cannot read %s\n", path.c_str());
        return false;
    }
    std::vector<KeyBinding> keys;
    std::vector<PadBinding> pads;
    std::string line;
    for (int number = 1; std::getline(in, line); ++number) {
        line = trim(line.substr(0, line.find('#')));
        if (line.empty()) continue;
        const auto first = line.find(' ');
        const auto second = first == std::string::npos ? std::string::npos : line.find(' ', first + 1);
        if (second == std::string::npos) {
            std::fprintf(stderr, "[controls] %s:%d: expected \"key|pad <button> <name>\"\n", path.c_str(), number);
            return false;
        }
        const std::string kind = line.substr(0, first), button = line.substr(first + 1, second - first - 1), name = trim(line.substr(second + 1));
        std::uint16_t mask = 0;
        for (const auto &b : kButtonNames)
            if (button == b.name) mask = b.mask;
        if (!mask) {
            std::fprintf(stderr, "[controls] %s:%d: unknown PS2 button \"%s\"\n", path.c_str(), number, button.c_str());
            return false;
        }
        if (kind == "key") {
            const SDL_Scancode key = SDL_GetScancodeFromName(name.c_str());
            if (key == SDL_SCANCODE_UNKNOWN) {
                std::fprintf(stderr, "[controls] %s:%d: unknown key \"%s\"\n", path.c_str(), number, name.c_str());
                return false;
            }
            keys.push_back({key, mask});
        } else if (kind == "pad") {
            const SDL_GameControllerButton pad = SDL_GameControllerGetButtonFromString(name.c_str());
            const SDL_GameControllerAxis axis = pad == kNoButton ? SDL_GameControllerGetAxisFromString(name.c_str()) : kNoAxis;
            if (pad == kNoButton && axis != SDL_CONTROLLER_AXIS_TRIGGERLEFT && axis != SDL_CONTROLLER_AXIS_TRIGGERRIGHT) {
                std::fprintf(stderr, "[controls] %s:%d: unknown controller button \"%s\"\n", path.c_str(), number, name.c_str());
                return false;
            }
            pads.push_back({pad, axis, mask});
        } else {
            std::fprintf(stderr, "[controls] %s:%d: unknown kind \"%s\"\n", path.c_str(), number, kind.c_str());
            return false;
        }
    }
    g_keys = std::move(keys);
    g_pad_buttons = std::move(pads);
    std::fprintf(stderr, "[controls] %zu keys, %zu controller inputs from %s\n", g_keys.size(), g_pad_buttons.size(), path.c_str());
    return true;
}

SDL_Window *g_window = nullptr;
SDL_AudioDeviceID g_audio = 0;
// the keyboard drives the first controller port along with the first game controller, a second one is player 2
SDL_GameController *g_pads[2] = {};
std::uint64_t g_last = 0;
bool g_threaded = false;
std::atomic<int> g_volume{100};
// Steering response curve on the left stick's X (#165), set by the menu: 0 linear, 1 power 1.5, 2 quadratic.
std::atomic<int> g_steering{0};
// Whether the motors GT4 asks for reach the controllers (#415), set by the menu.
std::atomic<bool> g_vibration{true};
// The player's options and where the menu keeps them (runner/options.hpp); empty keeps none.
runner::Options g_player_options;
std::string g_options_path;

void keep_options() {
    if (!g_options_path.empty()) runner::save_options(g_options_path, g_player_options);
}

// Pausing by itself (#428): off in a scripted run. When each controller and the keyboard were last used, in SDL_GetTicks, 0 for never: a controller that goes away
// pauses the game only when it was the one in use, so one that sleeps beside a keyboard player, a replay or a B-spec race interrupts nothing. The thread that
// runs poll() only.
bool g_pauses = false;
Uint32 g_pad_used[2] = {}, g_keys_used = 0;
constexpr Uint32 kInUseMs = 60000;

bool in_use(int port) {
    if (!g_pad_used[port] || SDL_GetTicks() - g_pad_used[port] >= kInUseMs) return false;
    return port > 0 || g_pad_used[port] >= g_keys_used;
}

void toggle_fullscreen() {
    const bool full = SDL_GetWindowFlags(g_window) & SDL_WINDOW_FULLSCREEN;
    SDL_SetWindowFullscreen(g_window, full ? 0 : SDL_WINDOW_FULLSCREEN_DESKTOP);
    SDL_ShowCursor(full ? SDL_ENABLE : SDL_DISABLE);
}

// The GS presents straight to the window's CAMetalLayer through the hardware renderer's Metal backend.
bool attach_gpu() {
    SDL_MetalView view = SDL_Metal_CreateView(g_window);
    if (!view) {
        std::fprintf(stderr, "SDL: %s\n", SDL_GetError());
        return false;
    }
    int w = 0, h = 0;
    SDL_Metal_GetDrawableSize(g_window, &w, &h);
    ps2::WindowTarget target;
    target.layer = SDL_Metal_GetLayer(view);
    target.width = static_cast<std::uint32_t>(w);
    target.height = static_cast<std::uint32_t>(h);
    return target.layer && ps2::attach_window(target);
}

// A stick axis as the PS2 byte GT4 expects (#149). GT4's pad wrapper (0x00560250) runs every stick axis through a
// knot table (0x0064C4E8): bytes 90 to 165 read as centre, 29% of each half, and the rest is stretched to the end.
// That band was made for the DualShock 2's stick; on a Mac controller it leaves the steering dead and then too steep.
// So past a small host dead zone the reading starts just outside the band (166 or 89) and spans what is left of it
// in proportion: after GT4's curve, the game sees the stick almost linearly. Always on, on all four axes.
// `curve` shapes the travel past the dead zone before it becomes steps (#165): 0 linear, 1 v^1.5, 2 v^2; the first
// step and full tilt stay where they are, so only the steps in between move toward the end of the travel.
std::uint8_t axis(SDL_GameController *pad, SDL_GameControllerAxis a, int curve = 0) {
    constexpr int kDeadZone = 3277;  // 10% of the half travel
    constexpr int kTravel = 32767 - kDeadZone;
    const int v = std::clamp(static_cast<int>(SDL_GameControllerGetAxis(pad, a)), -32767, 32767);
    const int from_rest = std::abs(v) - kDeadZone;
    if (from_rest <= 0) return 0x80;
    int steps;  // 1..90
    if (curve == 0) {
        steps = std::max(1, (90 * from_rest + kTravel / 2) / kTravel);
    } else {
        const double t = std::min(1.0, static_cast<double>(from_rest) / kTravel);
        steps = std::max(1, static_cast<int>(std::lround(90.0 * (curve == 1 ? t * std::sqrt(t) : t * t))));
    }
    return static_cast<std::uint8_t>(v > 0 ? 165 + steps : 90 - steps);
}

// A stick axis in proportion, -1 to 1 past the same host dead zone, for hooks that read the host stick (#135).
float tilt(SDL_GameController *pad, SDL_GameControllerAxis a) {
    constexpr int kDeadZone = 3277;
    const int v = std::clamp(static_cast<int>(SDL_GameControllerGetAxis(pad, a)), -32767, 32767);
    const int from_rest = std::abs(v) - kDeadZone;
    if (from_rest <= 0) return 0.0f;
    const float t = static_cast<float>(from_rest) / static_cast<float>(32767 - kDeadZone);
    return v > 0 ? t : -t;
}

// The DualShock 2's large motor needs about 0x50 (of 0xFF) to start and, once turning, goes on down to about 0x38 (psx-spx). At full throttle
// GT4 asks for up to about 0x34 all the time, by the car: a DualShock 2 turns nothing with that and a Mac controller does (#416).
constexpr int kMotorStart = 0x50, kMotorStop = 0x38;

void rumble(int port) {
    static bool turning[2] = {};
    static double last_strong[2] = {};
    static bool last_weak[2] = {};
    static Uint32 sent[2] = {};
    SDL_GameController *pad = g_pads[port];
    if (!pad) return;
    // Off (#415) reads as motors at rest, so a running one gets its zero at once instead of the end of its 200 ms.
    const std::uint16_t motors = g_vibration.load(std::memory_order_relaxed) ? ps2::pad_rumble(port) : 0;
    const int large = motors >> 8;
    turning[port] = large >= (turning[port] ? kMotorStop : kMotorStart);
    const double strong = turning[port] ? std::sqrt(large / 255.0) : 0.0;
    const bool weak = motors & 1u;
    const Uint32 now = SDL_GetTicks();
    if (std::fabs(strong - last_strong[port]) <= 0.08 && weak == last_weak[port] && (!(strong > 0.0 || weak) || now - sent[port] < 100)) return;
    last_strong[port] = strong;
    last_weak[port] = weak;
    sent[port] = now;
    SDL_GameControllerRumble(pad, static_cast<Uint16>(strong * 65535.0), weak ? 0xFFFF : 0, strong > 0.0 || weak ? 200 : 0);
}

// a new controller takes the first free port, the second one plugs in player 2
void open_pad(int device) {
    const SDL_JoystickID id = SDL_JoystickGetDeviceInstanceID(device);
    for (SDL_GameController *pad : g_pads)
        if (pad && SDL_JoystickInstanceID(SDL_GameControllerGetJoystick(pad)) == id) return;
    for (int port = 0; port < 2; ++port)
        if (!g_pads[port]) {
            g_pads[port] = SDL_GameControllerOpen(device);
            return;
        }
}

void poll_port(int port) {
    static bool plugged[2] = {};
    SDL_GameController *pad = g_pads[port];
    // Not while the menu is open: a controller that goes away and comes back during that pause (#428) never left for the game.
    if (port > 0 && !menu::is_open() && plugged[port] != (pad != nullptr)) {
        plugged[port] = pad != nullptr;
        ps2::set_pad_connected(port, plugged[port]);
    }
    std::uint16_t pressed = 0;
    // Pressure per PS2 button bit: a pressed button with no analog input is fully pressed.
    std::array<std::uint8_t, 16> pressure;
    pressure.fill(0xFF);
    std::uint8_t lx = 0x80, ly = 0x80, rx = 0x80, ry = 0x80;
    float turn = 0.0f;
    const bool race = ps2::race_shows();
    if (port == 0) {
        // While a race shows, the keys on the D-pad also push the left stick all the way, since GT4 steers with it.
        // Only there (#257): GT4's menus read the D-pad and the stick as two separate steps, so one key press moved
        // the cursor two items.
        const Uint8 *keys = SDL_GetKeyboardState(nullptr);
        std::uint16_t typed = 0;
        for (const KeyBinding &b : g_keys)
            if (keys[b.key]) typed |= b.button;
        if (race) {
            if (typed & kLeft) lx = 0x00;
            if (typed & kRight) lx = 0xFF;
            if (typed & kUp) ly = 0x00;
            if (typed & kDown) ly = 0xFF;
        }
        pressed |= typed;
        if (typed) g_keys_used = SDL_GetTicks();
    }
    if (pad) {
        bool used = false;
        for (const PadBinding &b : g_pad_buttons)
            if (b.button != kNoButton && SDL_GameControllerGetButton(pad, b.button)) pressed |= b.mask, used = true;
        // A trigger gives its pressure to whatever button it is bound to (#133): GT4 accelerates with Cross by default,
        // so RT on Cross is an analog throttle. A key or a button that holds the same PS2 button presses it fully;
        // two triggers on one button give the deeper one. That binding holds only while a race shows (#168): in the
        // menus RT on Cross would pick and LT on Square go back, and button codes need R2/L2, so there RT is R2 and
        // LT is L2, as on a DualShock 2.
        const std::uint16_t digital = pressed;
        std::uint16_t analog = 0;
        for (const PadBinding &b : g_pad_buttons) {
            if (b.button != kNoButton) continue;
            const std::uint16_t mask = race ? b.mask : b.axis == SDL_CONTROLLER_AXIS_TRIGGERRIGHT ? kR2 : kL2;
            if (digital & mask) continue;
            const int v = SDL_GameControllerGetAxis(pad, b.axis);
            if (v <= 2000) continue;
            const auto value = static_cast<std::uint8_t>(std::max(1, v * 255 / 32767));
            std::uint8_t &p = pressure[static_cast<std::size_t>(std::countr_zero(mask))];
            p = analog & mask ? std::max(p, value) : value;
            analog |= mask;
        }
        pressed |= analog;
        for (const SDL_GameControllerAxis a : {SDL_CONTROLLER_AXIS_LEFTX, SDL_CONTROLLER_AXIS_LEFTY, SDL_CONTROLLER_AXIS_RIGHTX, SDL_CONTROLLER_AXIS_RIGHTY})
            used |= tilt(pad, a) != 0.0f;
        if (used || analog) g_pad_used[port] = SDL_GetTicks();
        if (lx == 0x80) lx = axis(pad, SDL_CONTROLLER_AXIS_LEFTX, g_steering.load(std::memory_order_relaxed));
        if (ly == 0x80) ly = axis(pad, SDL_CONTROLLER_AXIS_LEFTY);
        rx = axis(pad, SDL_CONTROLLER_AXIS_RIGHTX);
        ry = axis(pad, SDL_CONTROLLER_AXIS_RIGHTY);
        turn = tilt(pad, SDL_CONTROLLER_AXIS_RIGHTX);
    }
    // The menu owns the input while it is open; what was held when it closed stays muted until it is let go.
    static bool muted[2] = {};
    if (menu::is_open()) muted[port] = true;
    if (muted[port]) {
        if (!menu::is_open() && !pressed) muted[port] = false;
        pressed = 0;
        pressure.fill(0xFF);
        lx = ly = rx = ry = 0x80;
        turn = 0.0f;
    }
    // The 360-degree camera (gt4/camera.cpp) turns with the right stick X in proportion, not with GT4's byte.
    ps2::set_pad_tilt(0, turn, port);
    rumble(port);
    struct State {
        std::uint16_t pressed = 0;
        std::array<std::uint8_t, 4> axes{};
        std::array<std::uint8_t, 16> pressure{};
        bool sent = false;
        bool operator==(const State &) const = default;
    };
    static State last[2];
    const State state{pressed, {rx, ry, lx, ly}, pressure, true};
    if (state == last[port]) return;
    last[port] = state;
    for (int bit = 0; bit < 16; ++bit) ps2::set_pad_pressure(bit, pressure[static_cast<std::size_t>(bit)], port);
    ps2::set_pad_buttons(pressed, port);
    ps2::set_pad_axis(0, rx, port);
    ps2::set_pad_axis(1, ry, port);
    ps2::set_pad_axis(2, lx, port);
    ps2::set_pad_axis(3, ly, port);
}

// The longest step of poll() since the last speed line (#355): the event it handled, "events" for the system's queue itself (SDL_PollEvent runs the window's own
// callbacks), "pads" for the menu and the controllers. The thread that runs poll() and show_speed() only.
struct LongestPoll {
    std::uint64_t ticks = 0;
    const char *what = "";
    Uint32 event = 0;
} g_longest_poll;

struct PollClock {
    std::uint64_t mark = SDL_GetPerformanceCounter();
    void lap(const char *what, Uint32 event = 0) {
        const std::uint64_t now = SDL_GetPerformanceCounter();
        if (now - mark > g_longest_poll.ticks) g_longest_poll = {now - mark, what, event};
        mark = now;
    }
};

const char *event_name(Uint32 type) {
    switch (type) {
    case SDL_WINDOWEVENT: return "window event";
    case SDL_KEYDOWN:
    case SDL_KEYUP: return "key";
    case SDL_CONTROLLERBUTTONDOWN:
    case SDL_CONTROLLERBUTTONUP: return "button";
    case SDL_CONTROLLERDEVICEADDED: return "controller added";
    case SDL_CONTROLLERDEVICEREMOVED: return "controller removed";
    default: return "event";
    }
}

void poll() {
    SDL_Event e;
    PollClock clock;
    bool lost_focus = false;
    while (SDL_PollEvent(&e)) {
        clock.lap("events");
        if (e.type == SDL_QUIT) {
            // Cmd+Q, the window's close button or macOS asking the app to quit: SDL does not say which.
            std::fprintf(stderr, "[window] quit requested by the system, frontmost app %s\n", runner::frontmost_app().c_str());
            ps2::halt("window closed");
        }
        if (e.type == SDL_WINDOWEVENT) {
            const char *what = e.window.event == SDL_WINDOWEVENT_FOCUS_LOST     ? "lost focus"
                               : e.window.event == SDL_WINDOWEVENT_FOCUS_GAINED ? "gained focus"
                               : e.window.event == SDL_WINDOWEVENT_MINIMIZED    ? "minimized"
                               : e.window.event == SDL_WINDOWEVENT_RESTORED     ? "restored"
                               : e.window.event == SDL_WINDOWEVENT_HIDDEN       ? "hidden"
                               : e.window.event == SDL_WINDOWEVENT_SHOWN        ? "shown"
                               : e.window.event == SDL_WINDOWEVENT_CLOSE        ? "close requested"
                                                                                : nullptr;
            if (what) std::fprintf(stderr, "[window] %s at %u ms, frontmost app %s\n", what, SDL_GetTicks(), runner::frontmost_app().c_str());
            if (e.window.event == SDL_WINDOWEVENT_FOCUS_GAINED) menu::refocus();
            if (e.window.event == SDL_WINDOWEVENT_FOCUS_LOST) lost_focus = true;
        }
        if (e.type == SDL_CONTROLLERBUTTONDOWN && e.cbutton.button == SDL_CONTROLLER_BUTTON_GUIDE)
            std::fprintf(stderr, "[window] Home button pressed at %u ms (pad %d)\n", SDL_GetTicks(), e.cbutton.which);
        if (e.type == SDL_KEYDOWN && e.key.keysym.scancode == SDL_SCANCODE_F11 && !e.key.repeat) toggle_fullscreen();
        if (e.type == SDL_KEYDOWN && e.key.keysym.scancode == SDL_SCANCODE_ESCAPE && !e.key.repeat) menu::toggle();
        else if (e.type == SDL_KEYDOWN && menu::is_open()) menu::key(e.key.keysym.scancode);
        if (e.type == SDL_CONTROLLERBUTTONDOWN) menu::pad(static_cast<SDL_GameControllerButton>(e.cbutton.button));
        if (e.type == SDL_WINDOWEVENT && e.window.event == SDL_WINDOWEVENT_SIZE_CHANGED) {
            int w = 0, h = 0;
            SDL_Metal_GetDrawableSize(g_window, &w, &h);
            ps2::resize_window(static_cast<std::uint32_t>(w), static_cast<std::uint32_t>(h));
            menu::resized();
        }
        if (e.type == SDL_CONTROLLERDEVICEADDED) {
            open_pad(e.cdevice.which);
            menu::refocus();
        }
        if (e.type == SDL_CONTROLLERDEVICEREMOVED)
            for (int port = 0; port < 2; ++port)
                if (SDL_GameController *&pad = g_pads[port]; pad && e.cdevice.which == SDL_JoystickInstanceID(SDL_GameControllerGetJoystick(pad))) {
                    SDL_GameControllerClose(pad);
                    pad = nullptr;
                    const bool pauses = g_pauses && in_use(port);
                    g_pad_used[port] = 0;
                    std::fprintf(stderr, "[window] controller %d disconnected at %u ms%s\n", port + 1, SDL_GetTicks(), pauses ? ", pausing" : "");
                    if (pauses) menu::pause(menu::Cause::controller);
                    else menu::refocus();
                }
        clock.lap(event_name(e.type), e.type);
    }
    clock.lap("events");
    // Decided once the queue is empty (#428): a focus that went and came back meanwhile is no reason to stop.
    if (lost_focus && g_pauses && g_player_options.pause_background && !(SDL_GetWindowFlags(g_window) & SDL_WINDOW_INPUT_FOCUS)) menu::pause(menu::Cause::focus);
    menu::tick();
    poll_port(0);
    poll_port(1);
    // The FoV zoom (#163) also changes in a race through R3 + D-pad (gt4/fov.cpp): kept once R3 is let go.
    const int fov = ps2::g_gameplay.fov_steps.load(std::memory_order_relaxed);
    if (fov != g_player_options.fov_steps && !(ps2::pad_buttons(0) & kR3)) {
        g_player_options.fov_steps = fov;
        keep_options();
    }
    clock.lap("pads");
}

constexpr Uint32 kAudioBytesPerMs = 48 * 4;

// Audio queue health for the speed line (#113): the lowest queue a chunk found since the last line, and the chunks that found it empty (the device ran dry: a
// click or a dropout). g_audio_fed is false until the first chunk and again after a menu hold, where the queue drains on purpose.
std::atomic<Uint32> g_audio_min_bytes{UINT32_MAX};
std::atomic<std::uint64_t> g_audio_empty{0};
std::atomic<bool> g_audio_fed{false};

std::atomic<double> g_paced_ms{0.0};

struct PaceTimer {
    std::uint64_t start = SDL_GetPerformanceCounter();
    ~PaceTimer() {
        const double ms = static_cast<double>(SDL_GetPerformanceCounter() - start) * 1000.0 / static_cast<double>(SDL_GetPerformanceFrequency());
        g_paced_ms.store(g_paced_ms.load() + ms);
    }
};

// Set when the menu held the emulation: show_speed starts its second over, so the time in the menu is not counted as a slow second (#294). The thread that
// runs on_vblank only.
bool g_speed_restart = false;

// The menu holds the emulation at a vblank and keeps showing the last picture with the menu over it.
void hold_for_menu() {
    while (menu::is_open() && !ps2::halted()) {
        gt4::game_options::apply();  // GT4's own options the menu changed (#417), here because this thread owns the game's memory
        gt4::car_care::apply();      // the same for the car it repainted or restored (#424)
        if (g_threaded) {
            ps2::post_present();
        } else {
            poll();
            ps2::present_frame();
        }
        SDL_Delay(16);
    }
    gt4::game_options::apply();
    gt4::car_care::apply();
    g_last = 0;
    g_audio_fed.store(false, std::memory_order_relaxed);
    g_speed_restart = true;
}

// The game's clock is the display's while the window is on screen at about 60 Hz (#61): one emulated frame per display tick, so every picture is shown for exactly one tick
// (the audio clock, 59.94 Hz, drifted against the display and a picture landing near a tick boundary was repeated while another was dropped). The audio follows: queue_audio
// resamples the stream a little to keep its queue near kAudioTargetMs. PAL (50 Hz), a hidden window and a display that is not near 60 Hz keep the audio clock.
std::atomic<bool> g_tick_locked{false};
std::uint64_t g_tick_owed = 0;  // emulation thread only: the display tick the last emulated frame was paced to (0: not locked)
// Emulation thread only: the tick count when a wait for a tick timed out. The display clock is not tried again until a new tick arrives: retrying on every frame
// cost 40 ms each until display_alive gave up (250 ms), long enough to drain the audio queue and click on every switch away from the window (#113).
std::uint64_t g_tick_lost_at = UINT64_MAX;
constexpr double kAudioTargetMs = 50.0;

bool pace_to_display() {
    if (ps2::g_options.pal || std::getenv("PS2_NO_TICK_LOCK")) return false;
    const ps2::DisplayClock c = ps2::display_clock();
    if (c.hz < 59.0 || c.hz > 61.0) return false;
    if (c.ticks == g_tick_lost_at) return false;
    g_tick_lost_at = UINT64_MAX;
    if (!g_tick_owed || c.ticks > g_tick_owed + 3) g_tick_owed = c.ticks;  // first frame, or far behind (a stall): start over instead of catching up
    ++g_tick_owed;                                                          // this frame's tick; a frame that is late by less than that does not wait, so no step down to 30
    while (ps2::display_clock().ticks < g_tick_owed) {
        if (!ps2::wait_display_tick(g_tick_owed - 1, 40)) {  // no tick for 40 ms: the window went away, the audio clock takes over
            g_tick_owed = 0;
            g_tick_lost_at = ps2::display_clock().ticks;
            return false;
        }
    }
    return true;
}

void pace() {
    const PaceTimer timer;
    if (menu::is_open()) hold_for_menu(), g_tick_owed = 0;
    if (g_audio) {
        if (pace_to_display()) {
            g_tick_locked.store(true, std::memory_order_relaxed);
            return;
        }
        g_tick_locked.store(false, std::memory_order_relaxed);
        g_tick_owed = 0;
        // The audio device clock paces emulation: wait while more than ~80 ms of sound is queued.
        while (SDL_GetQueuedAudioSize(g_audio) > 80 * kAudioBytesPerMs) SDL_Delay(1);
        return;
    }
    const std::uint64_t frequency = SDL_GetPerformanceFrequency();
    const std::uint64_t period = frequency / (ps2::g_options.pal ? 50 : 60);
    const std::uint64_t now = SDL_GetPerformanceCounter();
    if (g_last && now - g_last < period) {
        SDL_Delay(static_cast<Uint32>((period - (now - g_last)) * 1000 / frequency));
        g_last += period;
    } else {
        g_last = now;
    }
}

double process_cpu_seconds() {
    rusage usage{};
    getrusage(RUSAGE_SELF, &usage);
    return static_cast<double>(usage.ru_utime.tv_sec + usage.ru_stime.tv_sec) + static_cast<double>(usage.ru_utime.tv_usec + usage.ru_stime.tv_usec) / 1e6;
}

// The process's memory in MB: `resident`, and `footprint`, what Activity Monitor shows and the system limits (compressed pages and most GPU memory count in it, clean file pages do not).
struct MemoryMb {
    double resident = 0, footprint = 0;
};

MemoryMb memory_mb() {
    task_vm_info_data_t task{};
    mach_msg_type_number_t count = TASK_VM_INFO_COUNT;
    if (task_info(mach_task_self(), TASK_VM_INFO, reinterpret_cast<task_info_t>(&task), &count) != KERN_SUCCESS) return {};
    return {static_cast<double>(task.resident_size) / (1024.0 * 1024.0), static_cast<double>(task.phys_footprint) / (1024.0 * 1024.0)};
}

// Running totals the speed line turns into per-second rates.
struct SpeedTotals {
    double cpu = 0, gpu = 0, emu = 0, vu = 0, gs = 0, paced = 0;
    ps2::EmulationWaits waits;
    std::uint64_t interpreted = 0;
    ps2::PresentPacing pacing;
    ps2::RenderProfile render;
    static SpeedTotals now() {
        return {process_cpu_seconds(), ps2::gpu_busy_ms(),     ps2::thread_waited_ms(0),     ps2::vu_thread_idle_ms(), ps2::thread_waited_ms(2),
                g_paced_ms.load(),     ps2::emulation_waits(), ps2::vu1_interpreted_calls(), ps2::present_pacing(),    ps2::render_profile()};
    }
};

// One line a second: fps, load, and where the emulation thread waited (#48). "idle emu" is the sum of the causes in brackets:
// present = post_present backpressure, pace = vblank pacing (audio or timer), fence = VU thread fence, download = GS->host reads,
// ring = a full command ring, state = save/load. "downloads" counts reads that waited for the render thread; "hit" came from the cache.
void show_speed() {
    static std::uint64_t start = 0, frames = 0;
    static SpeedTotals before;
    const std::uint64_t now = SDL_GetPerformanceCounter();
    if (!start || g_speed_restart) {
        g_speed_restart = false;
        frames = 0;
        start = now;
        before = SpeedTotals::now();
    }
    ++frames;
    const double seconds = static_cast<double>(now - start) / static_cast<double>(SDL_GetPerformanceFrequency());
    if (seconds < 1.0) return;
    const SpeedTotals after = SpeedTotals::now();
    const ps2::EmulationWaits &w0 = before.waits, &w1 = after.waits;
    const auto pct = [&](double from, double to) { return (to - from) / (seconds * 10.0); };
    const auto rate = [&](std::uint64_t from, std::uint64_t to) { return static_cast<double>(to - from) / seconds; };
    const Uint32 queued_bytes = g_audio ? SDL_GetQueuedAudioSize(g_audio) : 0;
    const double queued = queued_bytes / static_cast<double>(kAudioBytesPerMs);
    const double queued_min = std::min(g_audio_min_bytes.exchange(UINT32_MAX, std::memory_order_relaxed), queued_bytes) / static_cast<double>(kAudioBytesPerMs);
    static std::uint64_t empty_before = 0;
    const MemoryMb memory = memory_mb();
    const std::uint64_t empty_now = g_audio_empty.load(std::memory_order_relaxed);
    char title[1536];
    int used = std::snprintf(title, sizeof title, "Gran Turismo 4  %.1f fps  CPU %.0f%%  GPU %.0f%%  idle emu %.0f%% [present %.0f pace %.0f fence %.0f download %.0f ring %.0f",
                             static_cast<double>(frames) / seconds, (after.cpu - before.cpu) / seconds * 100.0, pct(before.gpu, after.gpu),
                             pct(before.emu + before.paced, after.emu + after.paced), pct(w0.present_ms, w1.present_ms), pct(before.paced, after.paced),
                             pct(w0.vu_fence_ms, w1.vu_fence_ms), pct(w0.download_ms, w1.download_ms), pct(w0.ring_ms, w1.ring_ms));
    const auto append = [&](const char *format, auto... args) {
        if (used > 0 && static_cast<std::size_t>(used) < sizeof title) used += std::snprintf(title + used, sizeof title - used, format, args...);
    };
    if (w1.state_ms > w0.state_ms) append(" state %.0f", pct(w0.state_ms, w1.state_ms));
    append("]  vu %.0f%%  gs %.0f%%  downloads %.0f/s hit %.0f/s readback %.0f/s  RAM %.0f MB footprint %.0f MB  audio %.0f ms (min %.0f empty %llu)", pct(before.vu, after.vu),
           pct(before.gs, after.gs), rate(w0.download_misses, w1.download_misses), rate(w0.download_hits, w1.download_hits), rate(w0.readbacks, w1.readbacks), memory.resident,
           memory.footprint, queued, queued_min, static_cast<unsigned long long>(empty_now - empty_before));
    empty_before = empty_now;
    if (after.interpreted > before.interpreted) append("  vu1 interpreted %.0f/s", rate(before.interpreted, after.interpreted));
    append("  clock %s", g_tick_locked.load(std::memory_order_relaxed) ? "display" : "audio");
    // PS2_HW_WAITS=1: the render thread's busy time split by message, in ms per emulated frame (the packets include the draw path's before / transfer / clut and
    // the GPU waits made inside them), to see what a frame below 60 fps spends it on.
    if (after.render.on && frames) {
        const ps2::RenderProfile &r0 = before.render, &r1 = after.render;
        const double per = 1.0 / static_cast<double>(frames);
        append("  render ms/frame: gifpkts %.1f (before %.1f after %.1f transfer %.1f clut %.1f) vblank %.1f present %.1f download %.1f", (r1.gif - r0.gif) * per,
               (r1.before - r0.before) * per, (r1.after - r0.after) * per, (r1.transfer - r0.transfer) * per, (r1.clut - r0.clut) * per, (r1.vblank - r0.vblank) * per,
               (r1.present - r0.present) * per, (r1.download - r0.download) * per);
    }
    // Always on with the hardware renderer (#355). The GPU's own time per emulated frame: `gs` the frames' command buffers, uploads and write-backs, `window` the read-out,
    // MetalFX, bloom and window passes, `busy` the two with their overlap counted once (what GPU % is made of). Then the render thread's waits on the GPU that blocked, by
    // class; and what held that thread longest in one piece, when over 20 ms: a late frame that is neither the GPU's nor a wait's.
    if (after.render.gpu_gs > before.render.gpu_gs && frames) {
        const ps2::RenderProfile &r0 = before.render, &r1 = after.render;
        const double per = 1.0 / static_cast<double>(frames);
        append("  gpu ms/f: gs %.1f window %.1f busy %.1f", (r1.gpu_gs - r0.gpu_gs) * per, (r1.gpu_window - r0.gpu_window) * per, (after.gpu - before.gpu) * per);
        double ms = 0;
        for (int i = 0; i < 4; ++i) ms += r1.wait_ms[i] - r0.wait_ms[i];
        append("  wait %.1f ms/f", ms * per);
        static constexpr const char *kNames[4] = {"write-back", "settle", "download", "semaphore"};
        bool any = false;
        for (int i = 0; i < 4; ++i)
            if (r1.wait_n[i] > r0.wait_n[i]) {
                append("%s%s %.1f %.0f/s", any ? " " : " (", kNames[i], (r1.wait_ms[i] - r0.wait_ms[i]) * per, rate(r0.wait_n[i], r1.wait_n[i]));
                any = true;
            }
        append("%s", any ? ")" : "");
        if (r1.long_msg_ms > 20.0) append("  longest message %.0f ms (%s)", r1.long_msg_ms, r1.long_msg);
    }
    if (const double ms = static_cast<double>(g_longest_poll.ticks) * 1000.0 / static_cast<double>(SDL_GetPerformanceFrequency()); ms > 20.0)
        append("  longest poll %.0f ms (%s 0x%x)", ms, g_longest_poll.what, static_cast<unsigned>(g_longest_poll.event));
    g_longest_poll = {};
    // Always on with the hardware renderer (#339): per frame command buffer, the ms from its commit to the driver starting it (queue, and the longest), the driver's start to
    // the GPU's (sched), the GPU's run, and the GPU's end to the completion handler (callback, and the longest; the in-flight semaphore is signalled there), then the state
    // that could pile up over a session. A second below 60 fps whose waits are on a buffer that completes late says here which part is long.
    if (after.render.cb_n > before.render.cb_n) {
        const ps2::RenderProfile &r0 = before.render, &r1 = after.render;
        const double per = 1.0 / static_cast<double>(r1.cb_n - r0.cb_n);
        append("  cb ms: queue %.1f (max %.1f) sched %.1f run %.1f callback %.1f (max %.1f) | targets %u textures %u %.0f MB gpu mem %.0f MB", (r1.cb_queue - r0.cb_queue) * per,
               r1.cb_queue_max, (r1.cb_sched - r0.cb_sched) * per, (r1.cb_run - r0.cb_run) * per, (r1.cb_callback - r0.cb_callback) * per, r1.cb_callback_max,
               static_cast<unsigned>(r1.targets), static_cast<unsigned>(r1.textures), r1.texture_mb, r1.alloc_mb);
    }
    // The display link's pacing over this second (#61): the interval between presented frames, in ms, and the ticks that repeated a picture or lost one.
    {
        std::uint32_t counts[64], total = 0;
        for (int i = 0; i < 64; ++i) total += counts[i] = after.pacing.histogram[i] - before.pacing.histogram[i];
        if (total) {
            const auto quantile = [&](double q) {
                std::uint32_t seen = 0;
                for (int i = 0; i < 64; ++i)
                    if ((seen += counts[i]) >= static_cast<std::uint32_t>(std::ceil(q * total))) return i;
                return 63;
            };
            int longest = 0;
            for (int i = 0; i < 64; ++i)
                if (counts[i]) longest = i;
            append("  shown %u p50 %d p99 %d max %d ms  repeat %llu drop %llu", total, quantile(0.5), quantile(0.99), longest,
                   static_cast<unsigned long long>(after.pacing.repeats - before.pacing.repeats), static_cast<unsigned long long>(after.pacing.dropped - before.pacing.dropped));
        }
    }
    SDL_SetWindowTitle(g_window, title);
    // PS2_SPEED_LOG: the same line once a second on stderr, tagged with the emulated frame, for measuring a scripted run. Without it, only a second below 58 fps
    // is written, as [slow] with the time on the window's clock, so a slowdown in play leaves its numbers in the log (#294). A second with a state save or load in
    // it is left out: the save itself stops the emulation for a moment.
    static const bool log = std::getenv("PS2_SPEED_LOG") != nullptr;
    const double fps = static_cast<double>(frames) / seconds;
    if (log) std::fprintf(stderr, "[speed] frame %llu %s\n", static_cast<unsigned long long>(ps2::frame_count()), title + std::strlen("Gran Turismo 4  "));
    else if (fps < 58.0 && w1.state_ms == w0.state_ms)
        std::fprintf(stderr, "[slow] at %u ms frame %llu %s\n", SDL_GetTicks(), static_cast<unsigned long long>(ps2::frame_count()), title + std::strlen("Gran Turismo 4  "));
    start = now;
    frames = 0;
    before = after;
}

void on_vblank() {
    show_speed();
    poll();
    ps2::present_frame();
    pace();
}

void queue_audio(const std::int16_t *samples, std::size_t frames) {
    const Uint32 queued = SDL_GetQueuedAudioSize(g_audio);
    if (queued > 500 * kAudioBytesPerMs) return;
    if (g_audio_fed.exchange(true, std::memory_order_relaxed)) {
        if (queued < g_audio_min_bytes.load(std::memory_order_relaxed)) g_audio_min_bytes.store(queued, std::memory_order_relaxed);
        if (!queued) g_audio_empty.fetch_add(1, std::memory_order_relaxed);
    }
    const int volume = g_volume.load(std::memory_order_relaxed);
    // Paced by the display, the game makes 60.00 frames of sound a second for a device that plays 59.94: the stream is resampled at a rate a little off 1 (at most
    // 0.5%, linear interpolation) to hold the queue near the target. The SPU2 hands over 32 frames at a time, so the resampler is continuous across chunks: `phase`
    // is the next output frame's position in input frames from this chunk's start (-1 is the previous chunk's last frame, kept in `prev`). The rate follows the queue
    // smoothed over about 0.5 s, so the device's 1024-frame pulls do not make the pitch twitch. The sink's thread only.
    static double phase = 0.0, smoothed_ms = -1.0;
    static std::int16_t prev[2] = {0, 0};
    static std::vector<std::int16_t> mixed;
    double step = 1.0;
    if (g_tick_locked.load(std::memory_order_relaxed)) {
        const double ms = queued / static_cast<double>(kAudioBytesPerMs);
        smoothed_ms = smoothed_ms < 0.0 ? ms : smoothed_ms + (ms - smoothed_ms) * std::min(1.0, static_cast<double>(frames) / 24000.0);
        step = 1.0 + std::clamp((smoothed_ms - kAudioTargetMs) * 1.25e-4, -0.005, 0.005);
    } else {
        smoothed_ms = -1.0;
        phase = 0.0;  // a jump of under one sample, once, when the lock lets go
    }
    const bool chime = runner::chiming();
    if (frames && phase == 0.0 && step == 1.0 && volume >= 100 && !chime) {
        SDL_QueueAudio(g_audio, samples, static_cast<Uint32>(frames * 4));
        prev[0] = samples[(frames - 1) * 2], prev[1] = samples[(frames - 1) * 2 + 1];
        return;
    }
    mixed.clear();
    double pos = phase;
    for (; pos <= static_cast<double>(frames) - 1.0; pos += step) {
        const long a = static_cast<long>(std::floor(pos));
        const double t = pos - static_cast<double>(a);
        const std::int16_t *s0 = a < 0 ? prev : samples + a * 2;
        const std::int16_t *s1 = a + 1 < static_cast<long>(frames) ? samples + (a + 1) * 2 : s0;
        for (int ch = 0; ch < 2; ++ch) mixed.push_back(static_cast<std::int16_t>((s0[ch] * (1.0 - t) + s1[ch] * t) * volume / 100.0));
    }
    phase = pos - static_cast<double>(frames);
    if (frames) prev[0] = samples[(frames - 1) * 2], prev[1] = samples[(frames - 1) * 2 + 1];
    if (chime) runner::mix_chime(mixed.data(), mixed.size() / 2, volume);
    if (!mixed.empty()) SDL_QueueAudio(g_audio, mixed.data(), static_cast<Uint32>(mixed.size() * 2));
}

// "key=value" lines, the stamp is compared as a whole so only its text matters
std::string read_text(const std::string &path) {
    std::ifstream in(path, std::ios::binary);
    return std::string(std::istreambuf_iterator<char>(in), std::istreambuf_iterator<char>());
}

// Without this, macOS treats the game as a background app once its window loses focus (App Nap):
// timers get coalesced and threads lose priority, so the ring timeouts and pace() oversleep and fps drops.
// The activity lasts for the whole process: NSActivityUserInitiated | NSActivityLatencyCritical.
void keep_awake() {
    using Send = id (*)(id, SEL);
    using Begin = id (*)(id, SEL, unsigned long long, id);
    const id info = reinterpret_cast<Send>(objc_msgSend)(reinterpret_cast<id>(objc_getClass("NSProcessInfo")), sel_registerName("processInfo"));
    const id reason = reinterpret_cast<id>(const_cast<__CFString *>(CFSTR("Gran Turismo 4 is running")));
    const id activity = reinterpret_cast<Begin>(objc_msgSend)(info, sel_registerName("beginActivityWithOptions:reason:"), 0x00FFFFFFull | 0xFF00000000ull, reason);
    if (activity) reinterpret_cast<Send>(objc_msgSend)(activity, sel_registerName("retain"));
}

}

bool open_window(bool fullscreen, const std::string &controls, const std::string &states_dir, const std::string &stamp_file, const std::string &options_path,
                 const runner::Options &options, const ColorGrade &grade, bool pauses) {
    g_pauses = pauses;
    g_options_path = options_path;
    g_player_options = options;
    g_volume.store(options.volume);
    g_steering.store(options.steering);
    g_vibration.store(options.vibration);
    if (SDL_Init(SDL_INIT_VIDEO | SDL_INIT_AUDIO | SDL_INIT_GAMECONTROLLER) != 0) {
        std::fprintf(stderr, "SDL: %s\n", SDL_GetError());
        return false;
    }
    keep_awake();
    if (!controls.empty() && !load_controls(controls)) return false;
    const Uint32 flags = SDL_WINDOW_RESIZABLE | SDL_WINDOW_ALLOW_HIGHDPI | SDL_WINDOW_METAL | (fullscreen ? SDL_WINDOW_FULLSCREEN_DESKTOP : 0u);
    g_window = SDL_CreateWindow("Gran Turismo 4", SDL_WINDOWPOS_CENTERED, SDL_WINDOWPOS_CENTERED, ps2::g_options.widescreen ? 1280 : 960, 720, flags);
    if (!g_window) {
        std::fprintf(stderr, "SDL: %s\n", SDL_GetError());
        return false;
    }
    SDL_AudioSpec want{}, have{};
    want.freq = 48000;
    want.format = AUDIO_S16SYS;
    want.channels = 2;
    want.samples = 1024;
    g_audio = SDL_OpenAudioDevice(nullptr, 0, &want, &have, 0);
    if (g_audio) {
        SDL_PauseAudioDevice(g_audio, 0);
        ps2::set_audio_sink(queue_audio);
    }
    for (int i = 0; i < SDL_NumJoysticks(); ++i)
        if (SDL_IsGameController(i)) open_pad(i);
    runner::claim_home_button();
    SDL_StopTextInput();  // SDL starts with it on, and each key then goes through macOS's text input too; nothing here reads text (#352)
    runner::warm_key_events();
    SDL_FlushEvents(SDL_KEYDOWN, SDL_KEYUP);
    if (fullscreen) SDL_ShowCursor(SDL_DISABLE);
    menu::Config config;
    config.states_dir = states_dir;
    config.stamp = stamp_file.empty() ? std::string() : read_text(stamp_file);
    config.volume = options.volume;
    config.steering = options.steering;
    config.vibration = options.vibration;
    config.pause_background = options.pause_background;
    config.luts_dir = grade.luts_dir;
    config.lut = grade.lut;
    config.lut_amount = grade.amount;
    config.saturation = grade.saturation;
    config.contrast = grade.contrast;
    config.sharpen = grade.sharpen, config.vignette = grade.vignette, config.grain = grade.grain, config.crt = grade.crt, config.bloom = grade.bloom;
    config.hdr = grade.hdr;
    config.achievement_notices = options.achievement_notices;
    menu::Actions actions;
    actions.toggle_fullscreen = toggle_fullscreen;
    actions.fullscreen = [] { return (SDL_GetWindowFlags(g_window) & SDL_WINDOW_FULLSCREEN) != 0; };
    actions.set_volume = [](int percent) {
        g_volume.store(percent);
        g_player_options.volume = percent;
        keep_options();
    };
    actions.fov_changed = [] {
        g_player_options.fov_steps = ps2::g_gameplay.fov_steps.load();
        keep_options();
    };
    actions.camera_changed = [] {
        g_player_options.camera_360 = ps2::g_gameplay.camera_360.load();
        g_player_options.chase_camera = ps2::g_gameplay.chase_camera.load();
        g_player_options.steady_view = ps2::g_gameplay.steady_view.load();
        keep_options();
    };
    actions.hud_changed = [] {
        g_player_options.dials = ps2::g_gameplay.dials.load();
        g_player_options.hud_position = ps2::g_gameplay.hud_position.load();
        g_player_options.hud_laps = ps2::g_gameplay.hud_laps.load();
        g_player_options.hud_times = ps2::g_gameplay.hud_times.load();
        g_player_options.lap_gap = ps2::g_gameplay.lap_gap.load();
        keep_options();
    };
    actions.care_changed = [] {
        g_player_options.care_notice = ps2::g_gameplay.care_notice.load();
        keep_options();
    };
    actions.set_steering = [](int curve) {
        g_steering.store(curve);
        g_player_options.steering = curve;
        keep_options();
    };
    actions.set_vibration = [](bool on) {
        g_vibration.store(on);
        g_player_options.vibration = on;
        keep_options();
    };
    actions.set_pause_background = [](bool on) {
        g_player_options.pause_background = on;
        keep_options();
    };
    actions.set_notices = [](bool on) {
        g_player_options.achievement_notices = on;
        keep_options();
    };
    actions.chime = [] { runner::play_chime(); };
    actions.wind_changed = [] {
        g_player_options.wind = ps2::g_gameplay.wind_volume.load();
        keep_options();
    };
    actions.courses_changed = [] {
        g_player_options.arcade_courses = ps2::g_gameplay.arcade_courses.load();
        keep_options();
    };
    actions.aids_changed = [] {
        g_player_options.asm_oversteer = ps2::g_gameplay.asm_oversteer.load();
        g_player_options.asm_understeer = ps2::g_gameplay.asm_understeer.load();
        g_player_options.tcs = ps2::g_gameplay.tcs.load();
        keep_options();
    };

    actions.quit = [] {
        std::fprintf(stderr, "[window] Quit chosen in the in-game menu\n");
        ps2::halt("window closed");
    };
    actions.home_button = [] { return static_cast<int>(runner::home_button()); };
    actions.open_home_button_settings = [] { runner::open_home_button_settings(); };
    actions.drawable_size = [](int &width, int &height) { SDL_Metal_GetDrawableSize(g_window, &width, &height); };
    actions.pad_connected = [] { return std::any_of(std::begin(g_pads), std::end(g_pads), [](SDL_GameController *pad) { return pad != nullptr; }); };
    menu::init(config, std::move(actions));
    return true;
}

// #225: on a cold pipeline archive the renderer's start compiles every ubershader, which takes minutes. It runs on a thread of its own while this one keeps the window
// answering and draws a card saying why it waits and that closing the window throws the work away. Before this, the start ran inside the first primitive on the render thread,
// which left the window black and frozen. With a warm archive it takes about 2 s and stays where it was.
void start_graphics_waiting() {
    std::fprintf(stderr, "[window] the pipeline archive is not on disk: building the renderer's shaders, the first start takes minutes\n");
    std::atomic<bool> done{false};
    std::thread worker([&] {
        ps2::start_graphics();
        done.store(true);
    });
    const Uint32 began = SDL_GetTicks();
    int shown = -1;
    while (!done.load()) {
        SDL_Event e;
        while (SDL_PollEvent(&e)) {
            if (e.type != SDL_QUIT) continue;
            std::fprintf(stderr, "[window] closed while the renderer's shaders were building at %u ms: that work is lost\n", SDL_GetTicks() - began);
            std::fflush(nullptr);
            std::_Exit(0);
        }
        const int seconds = static_cast<int>((SDL_GetTicks() - began) / 1000);
        if (seconds != shown) {
            shown = seconds;
            menu::show_wait_notice(seconds);
        }
        SDL_Delay(50);
    }
    worker.join();
    menu::hide_wait_notice();
    std::fprintf(stderr, "[window] renderer shaders built in %.1f s\n", (SDL_GetTicks() - began) / 1000.0);
}

int run_window(const std::function<int()> &emulate) {
    ps2::init_graphics();
    if (!attach_gpu()) {
        std::fprintf(stderr, "[window] cannot present to the Metal layer\n");
        return 1;
    }
    std::fprintf(stderr, "[window] presenting through Metal\n");
    const bool threads = !std::getenv("PS2_ONE_THREAD") && !std::getenv("PS2_TIME") && ps2::g_options.frames_dir.empty();
    g_threaded = threads;
    if (threads && !ps2::graphics_cached()) start_graphics_waiting();
    if (!threads) {
        ps2::g_options.on_vblank = on_vblank;
        return emulate();
    }
    ps2::g_options.on_vblank = [] {
        ps2::post_present();
        pace();
    };
    ps2::start_render_thread();
    if (!std::getenv("PS2_NO_VU_THREAD")) {
        ps2::start_vu_thread();
        std::thread(ps2::run_vu_thread).detach();
    }
    std::atomic<bool> done{false};
    int result = 0;
    std::thread emulation([&] {
        result = emulate();
        done.store(true);
        ps2::wake_render_thread();
    });
    while (!done.load()) {
        poll();
        if (ps2::render_pending(true, {}, show_speed, 8.0) == ps2::Rendered::idle) ps2::wait_render_work(4);
    }
    emulation.join();
    // The emulation thread printed its report without touching the GPU's state (#315): what is queued is drawn here, then the GPU part of the report.
    while (ps2::render_pending(true, {}, show_speed, 8.0) != ps2::Rendered::idle) {}
    ps2::exit_report();
    SDL_Quit();
    std::fflush(nullptr);
    std::_Exit(result);
}
