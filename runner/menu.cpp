#include "menu.hpp"

#include "menu_draw.hpp"

#include "ps2/state_request.hpp"
#include "ps2/system.hpp"
#include "ps2/video.hpp"

#include <CoreFoundation/CoreFoundation.h>
#include <sys/stat.h>

#include <algorithm>
#include <atomic>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <ctime>
#include <filesystem>
#include <fstream>
#include <iterator>
#include <string>
#include <utility>
#include <vector>

namespace menu {

namespace {

namespace fs = std::filesystem;

// In the order they are drawn: the options in their groups, then the two pills, Resume and Back to the launcher.
enum Row { kSlot, kSave, kLoad, kFullscreen, kVolume, kWind, kZoom, kCamera, kSteering, kHomeButton, kContinue, kQuit, kRows };
constexpr int kOptionRows = kContinue;

constexpr int kSlots = 4;
constexpr Uint32 kToastMs = 2500;

Config g_config;
Actions g_actions;
std::atomic<bool> g_open{false};
int g_row = 0, g_slot = 0, g_volume = 100, g_steering = 0;
int g_home_button = 0;  // Actions::home_button, read when the menu opens
std::string g_toast;
draw::Tone g_tone = draw::Tone::info;
Uint32 g_toast_until = 0;
std::vector<std::uint32_t> g_pixels;  // the last drawing, kept so a redraw of the same size does not allocate

// Portuguese or English by the launcher's rule (launcher/src/main.rs): GT4_LANG forces one, else the first of the two in the macOS
// preferred languages, English when neither is there.
bool portuguese_tag(const char *tag, bool &found) {
    if (!tag) return false;
    if ((tag[0] == 'p' || tag[0] == 'P') && (tag[1] == 't' || tag[1] == 'T')) return found = true;
    if ((tag[0] == 'e' || tag[0] == 'E') && (tag[1] == 'n' || tag[1] == 'N')) found = true;
    return false;
}

bool detect_portuguese() {
    bool found = false;
    if (const char *forced = std::getenv("GT4_LANG")) {
        const bool pt = portuguese_tag(forced, found);
        if (found) return pt;
    }
    CFArrayRef languages = CFLocaleCopyPreferredLanguages();
    bool pt = false;
    for (CFIndex i = 0, n = languages ? CFArrayGetCount(languages) : 0; i < n && !found; ++i) {
        char tag[64] = {};
        if (CFStringGetCString(static_cast<CFStringRef>(CFArrayGetValueAtIndex(languages, i)), tag, sizeof tag, kCFStringEncodingUTF8))
            pt = portuguese_tag(tag, found);
    }
    if (languages) CFRelease(languages);
    return pt;
}

bool g_pt = false;

const char *t(const char *pt, const char *en) { return g_pt ? pt : en; }

// The save or load finishes on the emulation thread: it leaves a result for tick() to show.
std::atomic<int> g_result{0};
std::atomic<int> g_operation_slot{0};
std::string g_operation_tmp, g_operation_final;

bool states_enabled() { return !g_config.states_dir.empty(); }

std::string slot_file(int slot, const char *extension) { return (fs::path(g_config.states_dir) / ("slot" + std::to_string(slot + 1) + extension)).string(); }

enum class Slot { empty, other, ready };

Slot slot_state(int slot, std::string *when = nullptr) {
    if (!states_enabled()) return Slot::empty;
    struct stat info {};
    if (stat(slot_file(slot, ".state").c_str(), &info) != 0) return Slot::empty;
    std::ifstream stamp(slot_file(slot, ".stamp"));
    const std::string saved((std::istreambuf_iterator<char>(stamp)), std::istreambuf_iterator<char>());
    if (saved != g_config.stamp) return Slot::other;
    if (when) {
        char text[32];
        const std::time_t at = info.st_mtime;
        std::tm local{};
        localtime_r(&at, &local);
        std::strftime(text, sizeof text, g_pt ? "%d/%m/%Y %H:%M" : "%Y-%m-%d %H:%M", &local);
        *when = text;
    }
    return Slot::ready;
}

void on_complete(bool loading, bool success) {
    if (!loading) {
        std::error_code ignored;
        if (success) {
            fs::rename(g_operation_tmp, g_operation_final, ignored);
            std::ofstream(slot_file(g_operation_slot.load(), ".stamp"), std::ios::binary | std::ios::trunc) << g_config.stamp;
        } else {
            fs::remove(g_operation_tmp, ignored);
        }
    }
    g_result.store(loading ? (success ? 3 : 4) : (success ? 1 : 2));
}

void say(const std::string &text, draw::Tone tone = draw::Tone::info) {
    g_toast = text;
    g_tone = tone;
    g_toast_until = SDL_GetTicks() + kToastMs;
}

void render();

void close() {
    g_open.store(false);
    render();
}

void open() {
    g_row = kContinue;
    g_toast.clear();
    g_home_button = g_actions.home_button ? g_actions.home_button() : 0;
    g_open.store(true);
    render();
}

void save() {
    if (!states_enabled()) {
        say(t("Estados indisponíveis", "Save states unavailable"), draw::Tone::warn);
        render();
        return;
    }
    std::error_code error;
    fs::create_directories(g_config.states_dir, error);
    g_operation_slot.store(g_slot);
    g_operation_final = slot_file(g_slot, ".state");
    g_operation_tmp = g_operation_final + ".tmp";
    g_open.store(false);
    const std::string slot = std::to_string(g_slot + 1);
    if (ps2::request_state_operation(false, g_operation_tmp.c_str(), on_complete)) say(t("Salvando no slot ", "Saving to slot ") + slot);
    else say(t("Ocupado, tente de novo", "Busy, try again"), draw::Tone::warn);
    render();
}

void load() {
    if (const Slot state = slot_state(g_slot); state != Slot::ready) {
        say(state == Slot::other ? t("Este estado é de outra preparação", "This state is from another preparation")
                                 : t("Slot ", "Slot ") + std::to_string(g_slot + 1) + t(" vazio", " is empty"),
            draw::Tone::warn);
        render();
        return;
    }
    g_operation_slot.store(g_slot);
    g_operation_final = slot_file(g_slot, ".state");
    g_open.store(false);
    if (ps2::request_state_operation(true, g_operation_final.c_str(), on_complete))
        say(t("Carregando o slot ", "Loading slot ") + std::to_string(g_slot + 1));
    else say(t("Ocupado, tente de novo", "Busy, try again"), draw::Tone::warn);
    render();
}

void change(int row, int step) {
    if (row == kContinue || row == kQuit) g_row = row == kContinue ? kQuit : kContinue;
    else if (row == kSlot) g_slot = (g_slot + step + kSlots) % kSlots;
    else if (row == kVolume) {
        g_volume = std::clamp(g_volume + step * 10, 0, 100);
        if (g_actions.set_volume) g_actions.set_volume(g_volume);
    } else if (row == kZoom) {
        // FoV zoom (#163): 1/16 steps from 0.50X to 2.00X; a value the pad combination left between two goes to the next one.
        const int now = ps2::g_gameplay.fov_steps.load(), down = now >= 0 ? now / 8 * 8 : -((-now + 7) / 8 * 8);
        const int next = std::clamp(step > 0 ? down + 8 : (down == now ? now - 8 : down), -64, 128);
        if (next != now) {
            ps2::g_gameplay.fov_steps.store(next);
            if (g_actions.fov_changed) g_actions.fov_changed();
        }
    } else if (row == kCamera) {
        ps2::g_gameplay.camera_360.store(!ps2::g_gameplay.camera_360.load());
        if (g_actions.camera_changed) g_actions.camera_changed();
    } else if (row == kWind) {
        // 100% -> 50% -> 0% and back, either way round.
        const int now = ps2::g_gameplay.wind_volume.load(), index = now >= 100 ? 0 : now >= 50 ? 1 : 2;
        ps2::g_gameplay.wind_volume.store(100 - 50 * ((index + step + 3) % 3));
        if (g_actions.wind_changed) g_actions.wind_changed();
    } else if (row == kSteering) {
        // linear -> 1.5 -> 2 and back, either way round.
        g_steering = (g_steering + step + 3) % 3;
        if (g_actions.set_steering) g_actions.set_steering(g_steering);
    } else if (row == kFullscreen && g_actions.toggle_fullscreen) g_actions.toggle_fullscreen();
}

void activate() {
    switch (g_row) {
    case kContinue: close(); return;
    case kSlot: change(kSlot, 1); break;
    case kSave: save(); return;
    case kLoad: load(); return;
    case kFullscreen: change(kFullscreen, 1); break;
    case kCamera: change(kCamera, 1); break;
    case kWind: change(kWind, 1); break;
    case kSteering: change(kSteering, 1); break;
    case kHomeButton:
        // Settings comes to the front; the menu stays open, so the setting is read again when the player comes back.
        if (g_home_button != 0 && g_actions.open_home_button_settings) {
            g_actions.open_home_button_settings();
            say(t("Permita o Gran Turismo 4", "Allow Gran Turismo 4"));
        }
        break;
    case kQuit:
        g_open.store(false);
        if (g_actions.quit) g_actions.quit();
        return;
    default: break;
    }
    render();
}

std::string row_label(int row) {
    switch (row) {
    case kSlot: return "Slot";
    case kSave: return t("Salvar estado", "Save state");
    case kLoad: return t("Carregar estado", "Load state");
    case kFullscreen: return t("Tela cheia", "Fullscreen");
    case kVolume: return "Volume";
    case kWind: return t("Vento", "Wind");
    case kZoom: return "Zoom";
    case kCamera: return t("Câmera 360°", "360° camera");
    case kSteering: return t("Direção", "Steering");
    case kHomeButton: return t("Botão central", "Home button");
    case kContinue: return t("Continuar", "Resume");
    default: return t("Voltar ao launcher", "Back to launcher");
    }
}

const char *row_section(int row) {
    switch (row) {
    case kSlot: return t("ESTADO SALVO", "SAVE STATES");
    case kFullscreen: return t("TELA E SOM", "DISPLAY AND SOUND");
    case kZoom: return t("CORRIDA", "DRIVING");
    default: return "";
    }
}

draw::Row option_row(int row) {
    draw::Row r;
    r.section = row_section(row);
    r.label = row_label(row);
    r.disabled = (!states_enabled() && (row == kSlot || row == kSave || row == kLoad)) || (row == kHomeButton && g_home_button == 0);
    switch (row) {
    case kSlot: {
        r.control = draw::Control::stepper;
        r.value = std::to_string(g_slot + 1);
        std::string when;
        switch (slot_state(g_slot, &when)) {
        case Slot::ready: r.note = when; break;
        case Slot::other: r.note = t("De outra preparação", "From another preparation"); break;
        default: r.note = states_enabled() ? t("Vazio", "Empty") : t("Indisponível", "Unavailable"); break;
        }
        break;
    }
    case kFullscreen:
        r.control = draw::Control::toggle;
        r.on = g_actions.fullscreen && g_actions.fullscreen();
        break;
    case kVolume:
        r.control = draw::Control::stepper;
        r.value = std::to_string(g_volume) + "%";
        break;
    case kWind:
        r.control = draw::Control::stepper;
        r.value = std::to_string(ps2::g_gameplay.wind_volume.load()) + "%";
        break;
    case kZoom: {
        char k[16];
        std::snprintf(k, sizeof k, "%.2f×", 1.0 + ps2::g_gameplay.fov_steps.load() / 128.0);
        if (g_pt) std::replace(k, k + sizeof k, '.', ',');
        r.control = draw::Control::stepper;
        r.value = k;
        break;
    }
    case kCamera:
        r.control = draw::Control::toggle;
        r.on = ps2::g_gameplay.camera_360.load();
        break;
    case kSteering:
        r.control = draw::Control::stepper;
        r.value = g_steering == 2 ? t("Curva 2", "Curve 2") : g_steering == 1 ? t("Curva 1,5", "Curve 1.5") : "Linear";
        break;
    case kHomeButton:
        r.control = g_home_button == 1 ? draw::Control::accent : draw::Control::text;
        r.value = g_home_button == 2 ? t("Do jogo", "Game has it") : g_home_button == 1 ? t("Permitir", "Allow") : "";
        break;
    default: break;
    }
    return r;
}

void render() {
    const bool toast = !g_toast.empty() && static_cast<Sint32>(SDL_GetTicks() - g_toast_until) < 0;
    if (!g_open.load() && !toast) {
        ps2::set_overlay(nullptr, 0, 0);
        return;
    }
    // Drawn at the size the picture takes in the window, which follows the game's own 16:9 mode (#64) and a race at the screen's shape
    // (#136): the overlay is read pixel for pixel, so the text stays sharp at any window size.
    int window_w = 0, window_h = 0;
    if (g_actions.drawable_size) g_actions.drawable_size(window_w, window_h);
    if (window_w <= 0 || window_h <= 0) window_w = 1920, window_h = 1080;
    const float aspect = ps2::picture_aspect();
    const int width = std::max(1, static_cast<int>(std::min(static_cast<float>(window_w), static_cast<float>(window_h) * aspect)));
    const int height = std::max(1, static_cast<int>(static_cast<float>(width) / aspect));

    draw::View view;
    view.panel = g_open.load();
    if (toast) view.toast = g_toast, view.tone = g_tone;
    if (view.panel) {
        view.title = t("Pausa", "Paused");
        view.brand = "GRAN TURISMO 4";
        for (int row = 0; row < kOptionRows; ++row) view.rows.push_back(option_row(row));
        view.buttons[0] = row_label(kContinue);
        view.buttons[1] = row_label(kQuit);
        view.selected = g_row;
        view.hints = {{"↑ ↓", t("Mover", "Move")}, {"← →", t("Mudar", "Change")}, {"Enter", "OK"}, {"Esc", t("Fechar", "Close")}};
    }
    g_pixels.resize(static_cast<std::size_t>(width) * height);
    draw::render(view, width, height, g_pixels.data());
    ps2::set_overlay(g_pixels.data(), static_cast<std::uint32_t>(width), static_cast<std::uint32_t>(height));
}

}

void init(const Config &config, Actions actions) {
    g_config = config;
    g_actions = std::move(actions);
    g_volume = std::clamp(config.volume, 0, 100);
    g_steering = std::clamp(config.steering, 0, 2);
    g_pt = detect_portuguese();
}

bool is_open() { return g_open.load(); }

void refocus() {
    if (!g_open.load()) return;
    g_home_button = g_actions.home_button ? g_actions.home_button() : 0;
    render();
}

void resized() {
    if (g_open.load() || !g_toast.empty()) render();
}

void toggle() {
    if (g_open.load()) close();
    else open();
}

void key(SDL_Scancode scancode) {
    if (!g_open.load()) return;
    switch (scancode) {
    // The two pills sit side by side: up from either goes to the last option, down from either wraps to the first.
    case SDL_SCANCODE_UP: g_row = g_row >= kContinue ? kOptionRows - 1 : g_row == 0 ? kContinue : g_row - 1; break;
    case SDL_SCANCODE_DOWN: g_row = g_row >= kContinue ? 0 : g_row + 1; break;
    case SDL_SCANCODE_LEFT: change(g_row, -1); break;
    case SDL_SCANCODE_RIGHT: change(g_row, 1); break;
    case SDL_SCANCODE_RETURN:
    case SDL_SCANCODE_KP_ENTER: activate(); return;
    default: return;
    }
    render();
}

void pad(SDL_GameControllerButton button) {
    switch (button) {
    case SDL_CONTROLLER_BUTTON_GUIDE: toggle(); return;
    case SDL_CONTROLLER_BUTTON_B: if (g_open.load()) close(); return;
    case SDL_CONTROLLER_BUTTON_A: if (g_open.load()) activate(); return;
    case SDL_CONTROLLER_BUTTON_DPAD_UP: key(SDL_SCANCODE_UP); return;
    case SDL_CONTROLLER_BUTTON_DPAD_DOWN: key(SDL_SCANCODE_DOWN); return;
    case SDL_CONTROLLER_BUTTON_DPAD_LEFT: key(SDL_SCANCODE_LEFT); return;
    case SDL_CONTROLLER_BUTTON_DPAD_RIGHT: key(SDL_SCANCODE_RIGHT); return;
    default: return;
    }
}

void tick() {
    if (const int result = g_result.exchange(0)) {
        const std::string slot = std::to_string(g_operation_slot.load() + 1);
        static const char *kPt[] = {"", "Estado salvo no slot ", "Falha ao salvar no slot ", "Estado carregado do slot ", "Falha ao carregar o slot "};
        static const char *kEn[] = {"", "Saved to slot ", "Could not save to slot ", "Loaded slot ", "Could not load slot "};
        say((g_pt ? kPt : kEn)[result] + slot, result % 2 ? draw::Tone::ok : draw::Tone::error);
        render();
    } else if (!g_toast.empty() && static_cast<Sint32>(SDL_GetTicks() - g_toast_until) >= 0) {
        g_toast.clear();
        render();
    }
}

}
