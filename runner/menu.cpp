#include "menu.hpp"

#include "ps2/state_request.hpp"
#include "ps2/system.hpp"
#include "ps2/video.hpp"

#include <sys/stat.h>

#include <algorithm>
#include <atomic>
#include <cstdint>
#include <cstdio>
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

// A 5x7 font: seven rows of five bits, the leftmost pixel in bit 4. Only what the menu says, in capitals.
struct Glyph {
    char c;
    std::uint8_t rows[7];
};

constexpr Glyph kGlyphs[] = {
    {'A', {0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11}}, {'B', {0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E}},
    {'C', {0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E}}, {'D', {0x1E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1E}},
    {'E', {0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F}}, {'F', {0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10}},
    {'G', {0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F}}, {'H', {0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11}},
    {'I', {0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E}}, {'J', {0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C}},
    {'K', {0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11}}, {'L', {0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F}},
    {'M', {0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11}}, {'N', {0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11}},
    {'O', {0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E}}, {'P', {0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10}},
    {'Q', {0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D}}, {'R', {0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11}},
    {'S', {0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E}}, {'T', {0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04}},
    {'U', {0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E}}, {'V', {0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04}},
    {'W', {0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11}}, {'X', {0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11}},
    {'Y', {0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04}}, {'Z', {0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F}},
    {'0', {0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E}}, {'1', {0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E}},
    {'2', {0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F}}, {'3', {0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E}},
    {'4', {0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02}}, {'5', {0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E}},
    {'6', {0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E}}, {'7', {0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08}},
    {'8', {0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E}}, {'9', {0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C}},
    {'.', {0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C}}, {':', {0x00, 0x0C, 0x0C, 0x00, 0x0C, 0x0C, 0x00}},
    {'%', {0x18, 0x19, 0x02, 0x04, 0x08, 0x13, 0x03}}, {'<', {0x02, 0x04, 0x08, 0x10, 0x08, 0x04, 0x02}},
    {'>', {0x08, 0x04, 0x02, 0x01, 0x02, 0x04, 0x08}}, {'-', {0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00}},
    {'/', {0x01, 0x02, 0x02, 0x04, 0x08, 0x08, 0x10}}, {'!', {0x04, 0x04, 0x04, 0x04, 0x04, 0x00, 0x04}},
};

struct Color {
    std::uint8_t r, g, b, a;
};

constexpr Color kPanel{10, 14, 26, 232}, kBorder{120, 150, 210, 255}, kSelected{36, 98, 214, 255}, kText{240, 244, 252, 255},
    kDim{120, 128, 146, 255}, kAccent{255, 205, 70, 255};

// Straight RGBA, so the blit shader can mix it over the game.
struct Canvas {
    int w, h;
    std::vector<std::uint32_t> px;
    Canvas(int width, int height) : w(width), h(height), px(static_cast<std::size_t>(width) * height, 0) {}

    void put(int x, int y, Color c) {
        if (x < 0 || y < 0 || x >= w || y >= h || !c.a) return;
        std::uint32_t &d = px[static_cast<std::size_t>(y) * w + x];
        const int da = static_cast<int>(d >> 24), dr = static_cast<int>(d & 255), dg = static_cast<int>((d >> 8) & 255), db = static_cast<int>((d >> 16) & 255);
        const int inverse = 255 - c.a, alpha = c.a + da * inverse / 255;
        if (!alpha) return;
        const auto over = [&](int source, int below) { return static_cast<std::uint32_t>((source * c.a * 255 + below * da * inverse) / (alpha * 255)); };
        d = over(c.r, dr) | over(c.g, dg) << 8 | over(c.b, db) << 16 | static_cast<std::uint32_t>(alpha) << 24;
    }

    void rect(int x, int y, int width, int height, Color c) {
        for (int j = 0; j < height; ++j)
            for (int i = 0; i < width; ++i) put(x + i, y + j, c);
    }

    void frame(int x, int y, int width, int height, Color c) {
        rect(x, y, width, 2, c);
        rect(x, y + height - 2, width, 2, c);
        rect(x, y, 2, height, c);
        rect(x + width - 2, y, 2, height, c);
    }

    static int text_width(const std::string &text, int scale) { return text.empty() ? 0 : static_cast<int>(text.size()) * 6 * scale - scale; }

    void text(int x, int y, const std::string &text, int scale, Color c) {
        for (char ch : text) {
            if (ch >= 'a' && ch <= 'z') ch = static_cast<char>(ch - 32);
            for (const Glyph &g : kGlyphs)
                if (g.c == ch)
                    for (int row = 0; row < 7; ++row)
                        for (int col = 0; col < 5; ++col)
                            if (g.rows[row] & (0x10 >> col)) rect(x + col * scale, y + row * scale, scale, scale, c);
            x += 6 * scale;
        }
    }
};

enum Row { kContinue, kSlot, kSave, kLoad, kFullscreen, kVolume, kZoom, kCamera, kWind, kSteering, kHomeButton, kQuit, kRows };

constexpr int kSlots = 4;
constexpr Uint32 kToastMs = 2500;

Config g_config;
Actions g_actions;
std::atomic<bool> g_open{false};
int g_row = 0, g_slot = 0, g_volume = 100, g_steering = 0;
int g_home_button = 0;  // Actions::home_button, read when the menu opens
std::string g_toast;
Uint32 g_toast_until = 0;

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
        std::strftime(text, sizeof text, "%Y-%m-%d %H:%M", &local);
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

void say(const std::string &text) {
    g_toast = text;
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
        say("ESTADOS INDISPONIVEIS");
        render();
        return;
    }
    std::error_code error;
    fs::create_directories(g_config.states_dir, error);
    g_operation_slot.store(g_slot);
    g_operation_final = slot_file(g_slot, ".state");
    g_operation_tmp = g_operation_final + ".tmp";
    g_open.store(false);
    say(ps2::request_state_operation(false, g_operation_tmp.c_str(), on_complete) ? "SALVANDO..." : "OCUPADO, TENTE DE NOVO");
    render();
}

void load() {
    if (const Slot state = slot_state(g_slot); state != Slot::ready) {
        say(state == Slot::other ? "ESTADO DE OUTRA PREPARACAO" : "SLOT VAZIO");
        render();
        return;
    }
    g_operation_slot.store(g_slot);
    g_operation_final = slot_file(g_slot, ".state");
    g_open.store(false);
    say(ps2::request_state_operation(true, g_operation_final.c_str(), on_complete) ? "CARREGANDO..." : "OCUPADO, TENTE DE NOVO");
    render();
}

void change(int row, int step) {
    if (row == kSlot) g_slot = (g_slot + step + kSlots) % kSlots;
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
            say("PERMITA O GRAN TURISMO 4");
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
    case kContinue: return "CONTINUAR";
    case kSlot: return "SLOT";
    case kSave: return "SALVAR ESTADO";
    case kLoad: return "CARREGAR ESTADO";
    case kFullscreen: return "TELA CHEIA";
    case kVolume: return "VOLUME";
    case kZoom: return "ZOOM";
    case kCamera: return "CAMERA 360";
    case kWind: return "VENTO";
    case kSteering: return "DIRECAO";
    case kHomeButton: return "BOTAO CENTRAL";
    default: return "VOLTAR AO LAUNCHER";
    }
}

std::string row_value(int row) {
    if (row == kSlot) return "< " + std::to_string(g_slot + 1) + " >";
    if (row == kFullscreen) return g_actions.fullscreen && g_actions.fullscreen() ? "SIM" : "NAO";
    if (row == kVolume) return "< " + std::to_string(g_volume) + "% >";
    if (row == kZoom) {
        char k[16];
        std::snprintf(k, sizeof k, "%.2fX", 1.0 + ps2::g_gameplay.fov_steps.load() / 128.0);
        return std::string("< ") + k + " >";
    }
    if (row == kCamera) return ps2::g_gameplay.camera_360.load() ? "SIM" : "NAO";
    if (row == kWind) return "< " + std::to_string(ps2::g_gameplay.wind_volume.load()) + "% >";
    if (row == kSteering) return g_steering == 2 ? "< CURVA 2 >" : g_steering == 1 ? "< CURVA 1.5 >" : "< LINEAR >";
    if (row == kHomeButton) return g_home_button == 2 ? "DO JOGO" : g_home_button == 1 ? "PERMITIR" : "";
    return {};
}

void render() {
    // The panel is laid out for the aspect the picture is shown at, which follows the game's own 16:9 mode too (#64) and a race at the
    // screen's shape (#136).
    const int height = 540, width = static_cast<int>(static_cast<float>(height) * ps2::picture_aspect() + 0.5f);
    const bool toast = !g_toast.empty() && static_cast<Sint32>(SDL_GetTicks() - g_toast_until) < 0;
    if (!g_open.load() && !toast) {
        ps2::set_overlay(nullptr, 0, 0);
        return;
    }
    Canvas canvas(width, height);
    if (g_open.load()) {
        constexpr int panel_w = 520, panel_h = 520, row_h = 32, scale = 3;
        const int px = (width - panel_w) / 2, py = (height - panel_h) / 2;
        canvas.rect(0, 0, width, height, {0, 0, 0, 90});
        canvas.rect(px, py, panel_w, panel_h, kPanel);
        canvas.frame(px, py, panel_w, panel_h, kBorder);
        canvas.text(px + (panel_w - Canvas::text_width("PAUSA", 4)) / 2, py + 22, "PAUSA", 4, kAccent);
        for (int row = 0; row < kRows; ++row) {
            const int y = py + 80 + row * row_h;
            const bool disabled = (!states_enabled() && (row == kSave || row == kLoad)) || (row == kHomeButton && g_home_button == 0);
            if (row == g_row) canvas.rect(px + 16, y, panel_w - 32, row_h - 4, kSelected);
            const Color color = disabled ? kDim : kText;
            canvas.text(px + 32, y + 4, row_label(row), scale, color);
            const std::string value = row_value(row);
            const Color value_color = row == kHomeButton && g_home_button == 1 ? kAccent : color;
            if (!value.empty()) canvas.text(px + panel_w - 32 - Canvas::text_width(value, scale), y + 4, value, scale, value_color);
        }
        std::string info = "SLOT " + std::to_string(g_slot + 1) + ": ";
        std::string when;
        switch (slot_state(g_slot, &when)) {
        case Slot::ready: info += when; break;
        case Slot::other: info += "DE OUTRA PREPARACAO"; break;
        default: info += states_enabled() ? "VAZIO" : "INDISPONIVEL"; break;
        }
        const bool showing_toast = toast;
        if (showing_toast) info = g_toast;
        canvas.text(px + (panel_w - Canvas::text_width(info, 2)) / 2, py + 80 + kRows * row_h + 10, info, 2, showing_toast ? kAccent : kDim);
        const std::string hint = "SETAS MOVEM  ENTER OK  ESC VOLTA";
        canvas.text(px + (panel_w - Canvas::text_width(hint, 2)) / 2, py + panel_h - 24, hint, 2, kDim);
    } else {
        const int w = Canvas::text_width(g_toast, 3) + 48;
        const int x = (width - w) / 2, y = height - 90;
        canvas.rect(x, y, w, 48, kPanel);
        canvas.frame(x, y, w, 48, kBorder);
        canvas.text(x + 24, y + 14, g_toast, 3, kText);
    }
    ps2::set_overlay(canvas.px.data(), static_cast<std::uint32_t>(width), static_cast<std::uint32_t>(height));
}

}

void init(const Config &config, Actions actions) {
    g_config = config;
    g_actions = std::move(actions);
    g_volume = std::clamp(config.volume, 0, 100);
    g_steering = std::clamp(config.steering, 0, 2);
}

bool is_open() { return g_open.load(); }

void refocus() {
    if (!g_open.load()) return;
    g_home_button = g_actions.home_button ? g_actions.home_button() : 0;
    render();
}

void toggle() {
    if (g_open.load()) close();
    else open();
}

void key(SDL_Scancode scancode) {
    if (!g_open.load()) return;
    switch (scancode) {
    case SDL_SCANCODE_UP: g_row = (g_row + kRows - 1) % kRows; break;
    case SDL_SCANCODE_DOWN: g_row = (g_row + 1) % kRows; break;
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
        static const char *kMessages[] = {"", "ESTADO SALVO NO SLOT ", "FALHA AO SALVAR NO SLOT ", "ESTADO CARREGADO DO SLOT ", "FALHA AO CARREGAR O SLOT "};
        say(kMessages[result] + slot);
        render();
    } else if (!g_toast.empty() && static_cast<Sint32>(SDL_GetTicks() - g_toast_until) >= 0) {
        g_toast.clear();
        render();
    }
}

}
