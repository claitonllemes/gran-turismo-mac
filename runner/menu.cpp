// In-game menu (implementation of menu.hpp): owns the menu state, the sections and their options, the Portuguese and English texts,
// save and load of quick states, LUT stepping, and the keyboard and controller navigation. It builds a draw::View and
// menu_draw.cpp renders it.

#include "menu.hpp"

#include "achievements.hpp"

#include "menu_draw.hpp"

#include "gt4/car_care.hpp"
#include "gt4/game_options.hpp"

#include "ps2/color_lut.hpp"
#include "ps2/state_request.hpp"
#include "ps2/system.hpp"
#include "ps2/video.hpp"

#include <CoreFoundation/CoreFoundation.h>
#include <sys/stat.h>

#include <algorithm>
#include <atomic>
#include <cctype>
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

// The sidebar's sections, in order (#207). A new option goes into the table below, under one of them.
enum Section { kHome, kDisplay, kSound, kDriving, kGarage, kController, kAchievements, kSections };

constexpr int kSlots = 4;
constexpr Uint32 kToastMs = 2500, kCareMs = 6000;

Config g_config;
Actions g_actions;
std::atomic<bool> g_open{false};
int g_section = kHome, g_row = 0;  // g_row counts within the section
int g_badge = -1;                 // the chosen badge of the achievements' grid, -1 while a row is chosen
int g_slot = 0, g_volume = 100, g_steering = 0;
bool g_vibration = true;  // #415
bool g_pause_background = true;  // #428
enum class Why { player, controller, focus } g_why = Why::player;  // what opened the menu (#428), for Resume's hint
int g_paint = -1;             // the color chosen on the Repaint row (#424), -1 for the car's own
bool g_restore_asked = false;  // the restoration waits for a second Enter
int g_home_button = 0;  // Actions::home_button, read when the menu opens
std::string g_toast;
draw::Tone g_tone = draw::Tone::info;
Uint32 g_toast_until = 0;
std::vector<std::uint32_t> g_pixels;  // the last drawing, kept so a redraw of the same size does not allocate
// Colour grading (#246): the .cube files of Config::luts_dir (listed when the menu opens), the one on now (a file name, empty when
// off) and its intensity. Live only: the launcher's choice is the one a next start takes.
std::vector<std::string> g_luts;
std::string g_lut;
int g_lut_amount = 100;
int g_saturation = 100;  // #253, 50-150
int g_contrast = 100;    // #333, 50-150
// The window pass's effects (#252), 0-100 each, 0 off.
int g_sharpen = 0, g_vignette = 0, g_grain = 0, g_crt = 0, g_bloom = 0;
int g_hdr = 0;  // #330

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
        if (CFStringGetCString(static_cast<CFStringRef>(CFArrayGetValueAtIndex(languages, i)), tag, sizeof tag, kCFStringEncodingUTF8)) pt = portuguese_tag(tag, found);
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
    struct stat info{};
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

void say(const std::string &text, draw::Tone tone = draw::Tone::info, Uint32 for_ms = kToastMs) {
    g_toast = text;
    g_tone = tone;
    g_toast_until = SDL_GetTicks() + for_ms;
}

void render();

void list_luts() {
    g_luts.clear();
    std::error_code error;
    if (g_config.luts_dir.empty()) return;
    for (fs::directory_iterator it(g_config.luts_dir, error), end; !error && it != end; it.increment(error)) {
        std::string ext = it->path().extension().string();
        std::transform(ext.begin(), ext.end(), ext.begin(), [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
        if (ext == ".cube" && it->is_regular_file(error)) g_luts.push_back(it->path().filename().string());
    }
    std::sort(g_luts.begin(), g_luts.end());
}

// The LUT's name as the row shows it: without ".cube", cut to fit the row.
std::string lut_name(const std::string &file) {
    std::string name = fs::path(file).stem().string();
    if (name.size() > 24) {
        std::size_t cut = 24;
        while (cut > 0 && (static_cast<unsigned char>(name[cut]) & 0xC0) == 0x80) --cut;  // not inside a UTF-8 character
        name.resize(cut);
    }
    return name;
}

// Left / right on the LUT row: off, then each file in order, round. A file that does not read is said and skipped.
void step_lut(int step) {
    const int count = static_cast<int>(g_luts.size()) + 1;
    const auto found = std::find(g_luts.begin(), g_luts.end(), g_lut);
    int at = g_lut.empty() || found == g_luts.end() ? 0 : static_cast<int>(found - g_luts.begin()) + 1;
    for (int tries = 0; tries < count; ++tries) {
        at = (at + step + count) % count;
        if (at == 0) {
            g_lut.clear();
            ps2::set_color_lut(nullptr);
            return;
        }
        const std::string &file = g_luts[static_cast<std::size_t>(at - 1)];
        ps2::ColorLut lut;
        std::string error;
        if (ps2::load_cube((fs::path(g_config.luts_dir) / file).string(), lut, error)) {
            g_lut = file;
            ps2::set_color_lut(&lut);
            return;
        }
        std::fprintf(stderr, "[grade] %s skipped: %s\n", file.c_str(), error.c_str());
        say(lut_name(file) + t(": não deu para ler", ": could not be read"), draw::Tone::warn);
    }
}

void close() {
    g_open.store(false);
    render();
}

void open() {
    g_section = kHome;
    g_row = 0;  // Resume
    g_badge = -1;
    g_paint = -1;
    g_restore_asked = false;
    g_why = Why::player;
    g_toast.clear();
    g_home_button = g_actions.home_button ? g_actions.home_button() : 0;
    list_luts();
    achievements::read_list();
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
    if (ps2::request_state_operation(true, g_operation_final.c_str(), on_complete)) say(t("Carregando o slot ", "Loading slot ") + std::to_string(g_slot + 1));
    else say(t("Ocupado, tente de novo", "Busy, try again"), draw::Tone::warn);
    render();
}

// One option of the menu. A new option is one entry in kOptions: its section, its texts, how it shows and what left/right and
// Enter do. Functions left empty fall back: Enter on a stepper or a toggle changes it forwards, nothing is disabled.
struct Option {
    Section section;
    const char *label_pt, *label_en;
    const char *hint_pt, *hint_en;
    draw::Control control = draw::Control::none;
    std::string (*value)() = nullptr;       // a stepper's or a text's value
    bool (*on)() = nullptr;                 // a toggle's state
    void (*change)(int step) = nullptr;     // left (-1) and right (+1); a toggle flips
    bool (*activate)() = nullptr;           // Enter; returns true when it closed the menu or quit, so nothing redraws after it
    bool (*disabled)() = nullptr;
    std::string (*note)() = nullptr;        // the muted text before the value
    std::string (*hint)() = nullptr;        // a hint that depends on the state, in place of hint_pt / hint_en
    draw::Control (*control_now)() = nullptr;  // a control that depends on the state, in place of `control`
};

bool no_states() { return !states_enabled(); }

std::string percent(int value) { return std::to_string(value) + "%"; }

// An effect's intensity (#252): Off at 0, else the percent.
std::string effect_value(int value) { return value ? percent(value) : std::string(t("Desligado", "Off")); }

// One step of an effect's intensity, applied to the window pass at once with the others.
void step_effect(int &value, int step) {
    value = std::clamp(value + step * 10, 0, 100);
    ps2::set_display_effects({static_cast<float>(g_sharpen) / 100.0f, static_cast<float>(g_vignette) / 100.0f, static_cast<float>(g_grain) / 100.0f,
                              static_cast<float>(g_crt) / 100.0f, static_cast<float>(g_bloom) / 100.0f});
}

// GT4's own options (#417): a row shows the game's value and changes it, as its Options screen does. Greyed out without a save, because loading one brings
// its options over the live ones.
using GameOption = gt4::game_options::Option;

bool no_save() { return !gt4::game_options::available(); }

template <GameOption option>
bool game_on() {
    return gt4::game_options::get(option) != 0;
}

template <GameOption option>
void game_flip(int) {
    if (!no_save()) gt4::game_options::set(option, !gt4::game_options::get(option));
}

template <GameOption option>
std::string game_volume() {
    return std::to_string(gt4::game_options::get(option));
}

template <GameOption option>
void game_volume_step(int step) {
    if (!no_save()) gt4::game_options::set(option, std::clamp(gt4::game_options::get(option) + step, 0, gt4::game_options::kVolumeSteps));
}

std::string game_hint(const char *pt, const char *en) {
    if (no_save()) return t("É uma opção do próprio GT4 e vem com o save: carregue um primeiro.", "One of GT4's own options, which come with the save: load one first.");
    return t(pt, en);
}

// A driving aid (#421): as the car has it, off or on, for every car.
template <std::atomic<ps2::Aid> ps2::Gameplay::*aid>
std::string aid_value() {
    switch ((ps2::g_gameplay.*aid).load()) {
    case ps2::Aid::off: return t("Desligado", "Off");
    case ps2::Aid::on: return t("Ligado", "On");
    default: return t("Do carro", "Car's own");
    }
}

template <std::atomic<ps2::Aid> ps2::Gameplay::*aid>
void aid_step(int step) {
    (ps2::g_gameplay.*aid).store(static_cast<ps2::Aid>((static_cast<int>((ps2::g_gameplay.*aid).load()) + step + 3) % 3));
    if (g_actions.aids_changed) g_actions.aids_changed();
}

// The car being driven (#424). A row that can do nothing says why.
using gt4::car_care::Car;

std::string credits(std::uint64_t value) {
    std::string digits = std::to_string(value);
    for (std::size_t at = digits.size(); at > 3; at -= 3) digits.insert(at - 3, 1, g_pt ? '.' : ',');
    return "Cr " + digits;
}

// Why the car cannot be repainted or restored now; empty when it can.
std::string car_refusal(const Car &car) {
    if (!car.menus)
        return t("Só nos menus do modo Gran Turismo, com um save carregado; nunca durante uma corrida.",
                 "Only in Gran Turismo mode's menus with a save loaded, never during a race.");
    if (!car.known) return t("Você ainda não está com um carro.", "You are not in a car yet.");
    return {};
}

bool paintable(const Car &car) { return car.known && car.paints.size() > 1 && car.paint >= 0 && car.paint < static_cast<int>(car.paints.size()); }

int chosen_paint(const Car &car) { return g_paint >= 0 && g_paint < static_cast<int>(car.paints.size()) ? g_paint : car.paint; }

std::string paint_value() {
    const Car car = gt4::car_care::read();
    const int paint = chosen_paint(car);
    if (!car.known) return "–";
    if (paint < 0 || paint >= static_cast<int>(car.paints.size())) return t("Preto especial", "Special black");
    const std::string &name = car.paints[static_cast<std::size_t>(paint)];
    return name.empty() ? std::to_string(paint + 1) : name;
}

std::string paint_note() {
    const Car car = gt4::car_care::read();
    return paintable(car) && chosen_paint(car) != car.paint ? credits(car.repaint) : std::string();
}

void paint_step(int step) {
    const Car car = gt4::car_care::read();
    if (!paintable(car)) return;
    const int count = static_cast<int>(car.paints.size());
    g_paint = (chosen_paint(car) + step + count) % count;
}

bool paint_buy() {
    const Car car = gt4::car_care::read();
    if (!paintable(car) || chosen_paint(car) == car.paint) return false;
    if (car.credits < car.repaint) {
        say(t("Créditos insuficientes", "Not enough credits"), draw::Tone::warn);
        return false;
    }
    gt4::car_care::ask_repaint(chosen_paint(car));
    say(t("Carro repintado: ", "Car repainted: ") + paint_value());
    return false;
}

std::string paint_hint() {
    const Car car = gt4::car_care::read();
    if (std::string why = car_refusal(car); !why.empty()) return why;
    if (car.paints.size() < 2) return t("Este carro só foi vendido em uma cor.", "This car was sold in one color only.");
    if (!paintable(car))
        return t("Esta pintura preta é um carro à parte na coleção e não pode ser trocada.", "This black paint is a car of its own in the collection and cannot be changed.");
    if (chosen_paint(car) == car.paint) return t("A cor atual do carro. Escolha outra das cores de fábrica dele.", "The car's color now. Choose another of its factory colors.");
    return t("Enter pinta o carro por ", "Enter paints the car for ") + credits(car.repaint) +
           t(". A página aberta mostra a cor nova quando você sair dela. Salve o jogo para manter.",
             ". The page that is open shows the new color once you leave it. Save the game to keep it.");
}

bool restore_buy() {
    const Car car = gt4::car_care::read();
    if (!car.known || !car.worn) return false;
    if (car.credits < car.restore) {
        say(t("Créditos insuficientes", "Not enough credits"), draw::Tone::warn);
        return false;
    }
    if (!g_restore_asked) {
        g_restore_asked = true;
        say(t("Enter de novo para pagar ", "Enter again to pay ") + credits(car.restore));
        return false;
    }
    g_restore_asked = false;
    gt4::car_care::ask_restore();
    say(t("Carro restaurado", "Car restored"));
    return false;
}

std::string restore_hint() {
    const Car car = gt4::car_care::read();
    if (std::string why = car_refusal(car); !why.empty()) return why;
    if (!car.worn) return t("O carro já está como novo.", "The car is already as new.");
    return t("Motor, carroceria, óleo, limpeza e quilometragem voltam ao estado de novo. As peças e os ajustes ficam. Salve o jogo para manter.",
             "Engine, body, oil, dirt and mileage go back to new. Parts and settings stay. Save the game to keep it.");
}

// The notice of what the car needs before a race (#431).
std::string needs_text(unsigned needs) {
    using namespace gt4::car_care;
    std::string text;
    const auto add = [&](unsigned need, const char *pt, const char *en) {
        if (needs & need) text += (text.empty() ? "" : " · ") + std::string(t(pt, en));
    };
    add(kOil, "Troca de óleo vencida", "Oil change due");
    add(kEngine, "Motor gasto", "Engine worn");
    add(kBody, "Carroceria gasta", "Body worn");
    return text;
}

// An item of the race HUD (#422), shown or not.
template <std::atomic<bool> ps2::Gameplay::*item>
bool hud_shown() {
    return (ps2::g_gameplay.*item).load();
}

template <std::atomic<bool> ps2::Gameplay::*item>
void hud_flip(int) {
    (ps2::g_gameplay.*item).store(!(ps2::g_gameplay.*item).load());
    if (g_actions.hud_changed) g_actions.hud_changed();
}

// clang-format off: the options table keeps one line per field group and its lambdas inline.
const Option kOptions[] = {
    // Home: what a pause is usually for.
    {.section = kHome, .label_pt = "Continuar", .label_en = "Resume", .hint_pt = "", .hint_en = "",
     .activate = [] { close(); return true; },
     .hint = [] {
         switch (g_why) {
         case Why::controller:
             return std::string(t("O jogo pausou porque o controle foi desconectado. Continue com ele de volta ou pelo teclado.",
                                  "The game paused because the controller was disconnected. Resume once it is back, or with the keyboard."));
         case Why::focus:
             return std::string(t("O jogo pausou porque a janela perdeu o foco. A opção Pausar em segundo plano, em Tela, desliga isso.",
                                  "The game paused because its window lost the focus. Pause in the background, under Display, turns this off."));
         default: return std::string(t("Volta ao jogo de onde parou.", "Back to the game where it stopped."));
         }
     }},
    {.section = kHome, .label_pt = "Slot", .label_en = "Slot", .hint_pt = "O slot onde salvar e de onde carregar o estado. São 4.",
     .hint_en = "The slot to save the state to and load it from. There are 4.",
     .control = draw::Control::stepper,
     .value = [] { return std::to_string(g_slot + 1); },
     .change = [](int step) { g_slot = (g_slot + step + kSlots) % kSlots; },
     .disabled = no_states,
     .note = [] {
         std::string when;
         switch (slot_state(g_slot, &when)) {
         case Slot::ready: return when;
         case Slot::other: return std::string(t("De outra preparação", "From another preparation"));
         default: return std::string(states_enabled() ? t("Vazio", "Empty") : t("Indisponível", "Unavailable"));
         }
     }},
    {.section = kHome, .label_pt = "Salvar estado", .label_en = "Save state",
     .hint_pt = "Guarda este momento exato do jogo no slot escolhido.", .hint_en = "Keeps this exact moment of the game in the chosen slot.",
     .activate = [] { save(); return true; }, .disabled = no_states},
    {.section = kHome, .label_pt = "Carregar estado", .label_en = "Load state",
     .hint_pt = "Volta ao momento guardado no slot escolhido.", .hint_en = "Goes back to the moment kept in the chosen slot.",
     .activate = [] { load(); return true; }, .disabled = no_states},
    {.section = kHome, .label_pt = "Voltar ao launcher", .label_en = "Back to launcher",
     .hint_pt = "Fecha o jogo. O que não foi salvo no cartão de memória se perde.",
     .hint_en = "Closes the game. Anything not saved to the memory card is lost.",
     .activate = [] {
         g_open.store(false);
         if (g_actions.quit) g_actions.quit();
         return true;
     }},

    // Display.
    {.section = kDisplay, .label_pt = "Tela cheia", .label_en = "Fullscreen", .hint_pt = "O jogo ocupa a tela inteira. F11 também alterna.",
     .hint_en = "The game fills the whole screen. F11 switches it too.",
     .control = draw::Control::toggle,
     .on = [] { return g_actions.fullscreen && g_actions.fullscreen(); },
     .change = [](int) { if (g_actions.toggle_fullscreen) g_actions.toggle_fullscreen(); }},
    {.section = kDisplay, .label_pt = "Pausar em segundo plano", .label_en = "Pause in the background",
     .hint_pt = "Pausa quando a janela perde o foco, como ao trocar de app. Desligado, o jogo continua atrás das outras janelas.",
     .hint_en = "Pauses when the window loses the focus, as when you switch apps. Off, the game goes on behind the other windows.",
     .control = draw::Control::toggle,
     .on = [] { return g_pause_background; },
     .change = [](int) {
         g_pause_background = !g_pause_background;
         if (g_actions.set_pause_background) g_actions.set_pause_background(g_pause_background);
     }},
    // GT4's own HUD options (#417), its Options screen's Race page.
    {.section = kDisplay, .label_pt = "HUD da corrida", .label_en = "Race HUD", .hint_pt = "", .hint_en = "",
     .control = draw::Control::stepper,
     .value = [] { return std::string(game_on<GameOption::race_hud>() ? t("Simples", "Simple") : "Normal"); },
     .change = game_flip<GameOption::race_hud>,
     .disabled = no_save,
     .hint = [] {
         return game_hint("Simples esconde as voltas, os nomes dos carros, a marcha sugerida e o medidor de força G. É a opção do próprio GT4 e fica no save.",
                          "Simple hides the laps, the cars' names, the suggested gear and the G meter. It is GT4's own option and stays in the save.");
     }},
    {.section = kDisplay, .label_pt = "Mapa na corrida", .label_en = "Race map", .hint_pt = "", .hint_en = "",
     .control = draw::Control::toggle,
     .on = game_on<GameOption::map>, .change = game_flip<GameOption::map>, .disabled = no_save,
     .hint = [] {
         return game_hint("O mapa do circuito durante a corrida. É a opção do próprio GT4 e fica no save.",
                          "The course map during a race. It is GT4's own option and stays in the save.");
     }},
    // The race HUD piece by piece (#422), over GT4's own two options above.
    {.section = kDisplay, .label_pt = "Mostradores", .label_en = "Dials",
     .hint_pt = "Os ponteiros ou os números em qualquer visão, ou nada. Padrão usa os ponteiros nas visões do carro e os números na câmera de perseguição.",
     .hint_en = "The round dials or the digits in every view, or none. Standard has the round ones in the views from the car and the digits in the chase camera.",
     .control = draw::Control::stepper,
     .value = []() -> std::string {
         switch (ps2::g_gameplay.dials.load()) {
         case ps2::Dials::analog: return t("Ponteiros", "Round");
         case ps2::Dials::digital: return t("Números", "Digits");
         case ps2::Dials::off: return t("Nenhum", "None");
         default: return t("Padrão", "Standard");
         }
     },
     .change = [](int step) {
         ps2::g_gameplay.dials.store(static_cast<ps2::Dials>((static_cast<int>(ps2::g_gameplay.dials.load()) + step + 4) % 4));
         if (g_actions.hud_changed) g_actions.hud_changed();
     }},
    {.section = kDisplay, .label_pt = "Posição na corrida", .label_en = "Race position",
     .hint_pt = "A posição, no alto à esquerda, enquanto você dirige.", .hint_en = "The position, at the top left, while you drive.",
     .control = draw::Control::toggle,
     .on = hud_shown<&ps2::Gameplay::hud_position>, .change = hud_flip<&ps2::Gameplay::hud_position>},
    {.section = kDisplay, .label_pt = "Voltas na corrida", .label_en = "Race laps",
     .hint_pt = "A volta atual e o total, no alto à esquerda. O HUD Simples já as esconde.", .hint_en = "The lap and the total, at the top left. The Simple race HUD hides them already.",
     .control = draw::Control::toggle,
     .on = hud_shown<&ps2::Gameplay::hud_laps>, .change = hud_flip<&ps2::Gameplay::hud_laps>},
    {.section = kDisplay, .label_pt = "Tempos na corrida", .label_en = "Race times",
     .hint_pt = "O tempo da corrida, a melhor volta e a última.", .hint_en = "The race time, the best lap and the last one.",
     .control = draw::Control::toggle,
     .on = hud_shown<&ps2::Gameplay::hud_times>, .change = hud_flip<&ps2::Gameplay::hud_times>},
    {.section = kDisplay, .label_pt = "Diferença para a melhor volta", .label_en = "Gap to the best lap",
     .hint_pt = "Sob o tempo da corrida, quanto você está à frente (verde) ou atrás (vermelho) da sua melhor volta nesta corrida.",
     .hint_en = "Under the race time, how far ahead of (green) or behind (red) your best lap of this race you are.",
     .control = draw::Control::toggle,
     .on = hud_shown<&ps2::Gameplay::lap_gap>, .change = hud_flip<&ps2::Gameplay::lap_gap>,
     .disabled = [] { return !ps2::g_gameplay.hud_times.load(); }},
    {.section = kDisplay, .label_pt = "Cores (LUT)", .label_en = "Colour LUT", .hint_pt = "", .hint_en = "",
     .control = draw::Control::stepper,
     .value = [] { return g_lut.empty() ? std::string(t("Desligada", "Off")) : lut_name(g_lut); },
     .change = step_lut,
     .disabled = [] { return g_config.luts_dir.empty(); },
     .hint = [] {
         if (g_config.luts_dir.empty()) return std::string(t("O jogo foi aberto sem a pasta de LUTs.", "The game was opened without a LUT folder."));
         if (g_luts.empty())
             return std::string(t("Nenhum arquivo .cube na pasta luts. O launcher abre a pasta, em Vídeo.",
                                  "No .cube file in the luts folder. The launcher opens the folder, under Video."));
         return std::string(t("Gradua as cores com um .cube da pasta luts. LUTs de câmera (S-Log, V-Log, LogC) deixam a imagem lavada. "
                              "Vale até fechar o jogo; o launcher guarda a escolha.",
                              "Grades the colours with a .cube from the luts folder. Camera LUTs (S-Log, V-Log, LogC) wash the picture out. "
                              "It lasts until the game closes; the launcher keeps the choice."));
     }},
    {.section = kDisplay, .label_pt = "Intensidade da LUT", .label_en = "LUT intensity",
     .hint_pt = "Quanto da LUT aparece: 0% é a imagem original, 100% é a LUT inteira.",
     .hint_en = "How much of the LUT shows: 0% is the original picture, 100% the whole LUT.",
     .control = draw::Control::stepper,
     .value = [] { return percent(g_lut_amount); },
     .change = [](int step) {
         g_lut_amount = std::clamp(g_lut_amount + step * 10, 0, 100);
         ps2::set_color_lut_amount(static_cast<float>(g_lut_amount) / 100.0f);
     },
     .disabled = [] { return g_lut.empty(); }},
    {.section = kDisplay, .label_pt = "Saturação", .label_en = "Saturation",
     .hint_pt = "A força das cores, com ou sem LUT: 100% deixa como está. Acima de 100% sobem mais as cores apagadas. "
                "Vale até fechar o jogo; o launcher guarda a escolha.",
     .hint_en = "How strong the colours are, with or without a LUT: 100% leaves them. Above 100% the dull colours rise most. "
                "It lasts until the game closes; the launcher keeps the choice.",
     .control = draw::Control::stepper,
     .value = [] { return percent(g_saturation); },
     .change = [](int step) {
         g_saturation = std::clamp(g_saturation + step * 10, 50, 150);
         ps2::set_color_saturation(static_cast<float>(g_saturation) / 100.0f);
     }},
    {.section = kDisplay, .label_pt = "Contraste", .label_en = "Contrast",
     .hint_pt = "Uma curva em S na luminosidade, depois da saturação: acima de 100% aprofunda as sombras e levanta as luzes, abaixo suaviza. "
                "Mantém o matiz e não estoura. Vale até fechar o jogo; o launcher guarda a escolha.",
     .hint_en = "An S-curve on brightness, after the saturation: above 100% it deepens shadows and lifts highlights, below it flattens. "
                "It keeps the hue and does not clip. It lasts until the game closes; the launcher keeps the choice.",
     .control = draw::Control::stepper,
     .value = [] { return percent(g_contrast); },
     .change = [](int step) {
         g_contrast = std::clamp(g_contrast + step * 10, 50, 150);
         ps2::set_color_contrast(static_cast<float>(g_contrast) / 100.0f);
     }},
        // The effects (#252, #332), after the colours, in the order the window pass runs them (the bloom, in the pass, comes before the colours).
    {.section = kDisplay, .label_pt = "Nitidez", .label_en = "Sharpen",
     .hint_pt = "Realça os detalhes, mais nas texturas que nas bordas. Com MetalFX, que já realça, comece baixo. "
                "Vale até fechar o jogo; o launcher guarda a escolha.",
     .hint_en = "Brings out detail, more in textures than on edges. MetalFX already sharpens: with it, start low. "
                "It lasts until the game closes; the launcher keeps the choice.",
     .control = draw::Control::stepper,
     .value = [] { return effect_value(g_sharpen); },
     .change = [](int step) { step_effect(g_sharpen, step); }},
    {.section = kDisplay, .label_pt = "Brilho (bloom)", .label_en = "Bloom",
     .hint_pt = "Um brilho suave ao redor das partes muito claras: faróis, sol, reflexos. O HUD claro também brilha. Custa GPU a cada quadro. "
                "Vale até fechar o jogo; o launcher guarda a escolha.",
     .hint_en = "A soft glow around the very bright parts: headlights, the sun, reflections. The bright HUD glows too. It costs GPU every frame. "
                "It lasts until the game closes; the launcher keeps the choice.",
     .control = draw::Control::stepper,
     .value = [] { return effect_value(g_bloom); },
     .change = [](int step) { step_effect(g_bloom, step); }},
    {.section = kDisplay, .label_pt = "Vinheta", .label_en = "Vignette",
     .hint_pt = "Escurece os cantos da imagem. Vale até fechar o jogo; o launcher guarda a escolha.",
     .hint_en = "Darkens the corners of the picture. It lasts until the game closes; the launcher keeps the choice.",
     .control = draw::Control::stepper,
     .value = [] { return effect_value(g_vignette); },
     .change = [](int step) { step_effect(g_vignette, step); }},
    {.section = kDisplay, .label_pt = "Granulação", .label_en = "Film grain",
     .hint_pt = "Grão de filme que muda a cada quadro, mais fraco no claro. Vale até fechar o jogo; o launcher guarda a escolha.",
     .hint_en = "Film grain that changes every frame, weaker in bright parts. It lasts until the game closes; the launcher keeps the choice.",
     .control = draw::Control::stepper,
     .value = [] { return effect_value(g_grain); },
     .change = [](int step) { step_effect(g_grain, step); }},
    {.section = kDisplay, .label_pt = "CRT", .label_en = "CRT",
     .hint_pt = "Linhas de varredura e a máscara de uma TV de tubo; o HUD do jogo também as ganha, este menu não. "
                "Vale até fechar o jogo; o launcher guarda a escolha.",
     .hint_en = "Scanlines and a tube TV's mask; the game's HUD gets them too, this menu does not. "
                "It lasts until the game closes; the launcher keeps the choice.",
     .control = draw::Control::stepper,
     .value = [] { return effect_value(g_crt); },
     .change = [](int step) { step_effect(g_crt, step); }},
    // HDR output (#330): last, after the effects it follows in the window pass; greyed out on a display with no EDR headroom.
    {.section = kDisplay, .label_pt = "HDR", .label_en = "HDR",
     .hint_pt = "Realces acima do branco do papel em telas com HDR (faróis, sol, reflexos); sem tela com margem, não faz nada. "
                "Vale até fechar o jogo; o launcher guarda a escolha.",
     .hint_en = "Highlights above paper white on displays with HDR headroom (headlights, sun, reflections); with no headroom it does nothing. "
                "It lasts until the game closes; the launcher keeps the choice.",
     .control = draw::Control::toggle,
     .on = [] { return g_hdr > 0; },
     .change = [](int) {
         g_hdr = g_hdr > 0 ? 0 : 100;
         ps2::set_hdr(static_cast<float>(g_hdr) / 100.0f);
     },
     .disabled = [] { return ps2::hdr_headroom() <= 1.0f; }},

    // Sound.
    {.section = kSound, .label_pt = "Volume", .label_en = "Volume", .hint_pt = "O volume do jogo, de 0 a 100%.",
     .hint_en = "The game's volume, from 0 to 100%.",
     .control = draw::Control::stepper,
     .value = [] { return percent(g_volume); },
     .change = [](int step) {
         g_volume = std::clamp(g_volume + step * 10, 0, 100);
         if (g_actions.set_volume) g_actions.set_volume(g_volume);
     }},
    // GT4's own race volumes (#417), on its scale; the Volume row scales everything together after them.
    {.section = kSound, .label_pt = "Música da corrida", .label_en = "Race music", .hint_pt = "", .hint_en = "",
     .control = draw::Control::stepper,
     .value = game_volume<GameOption::race_music>, .change = game_volume_step<GameOption::race_music>, .disabled = no_save,
     .hint = [] {
         return game_hint("O volume da música nas corridas, de 0 a 16. É a opção do próprio GT4 e fica no save.",
                          "The music's volume in races, from 0 to 16. It is GT4's own option and stays in the save.");
     }},
    {.section = kSound, .label_pt = "Efeitos da corrida", .label_en = "Race effects", .hint_pt = "", .hint_en = "",
     .control = draw::Control::stepper,
     .value = game_volume<GameOption::race_effects>, .change = game_volume_step<GameOption::race_effects>, .disabled = no_save,
     .hint = [] {
         return game_hint("O volume dos motores, pneus e batidas nas corridas, de 0 a 16. É a opção do próprio GT4 e fica no save.",
                          "The volume of engines, tires and crashes in races, from 0 to 16. It is GT4's own option and stays in the save.");
     }},
    {.section = kSound, .label_pt = "Vento", .label_en = "Wind", .hint_pt = "O som do vento no seu carro: 100%, 50% ou desligado.",
     .hint_en = "The wind noise on your car: 100%, 50% or off.",
     .control = draw::Control::stepper,
     .value = [] { return percent(ps2::g_gameplay.wind_volume.load()); },
     .change = [](int step) {
         // Wind volume (#164): 100% -> 50% -> 0% and back, either way round.
         const int now = ps2::g_gameplay.wind_volume.load(), index = now >= 100 ? 0 : now >= 50 ? 1 : 2;
         ps2::g_gameplay.wind_volume.store(100 - 50 * ((index + step + 3) % 3));
         if (g_actions.wind_changed) g_actions.wind_changed();
     }},

    // Driving.
    {.section = kDriving, .label_pt = "Zoom", .label_en = "Zoom",
     .hint_pt = "O campo de visão nas corridas. No controle: R3 com o direcional para cima ou para baixo; L3 + R3 volta ao normal.",
     .hint_en = "The field of view in races. On the controller: R3 with the D-pad up or down; L3 + R3 resets it.",
     .control = draw::Control::stepper,
     .value = [] {
         char k[16];
         std::snprintf(k, sizeof k, "%.2f×", 1.0 + ps2::g_gameplay.fov_steps.load() / 128.0);
         if (g_pt) std::replace(k, k + sizeof k, '.', ',');
         return std::string(k);
     },
     .change = [](int step) {
         // FoV zoom (#163): 1/16 steps from 0.50X to 2.00X; a value the pad combination left between two goes to the next one.
         const int now = ps2::g_gameplay.fov_steps.load(), down = now >= 0 ? now / 8 * 8 : -((-now + 7) / 8 * 8);
         const int next = std::clamp(step > 0 ? down + 8 : (down == now ? now - 8 : down), -64, 128);
         if (next != now) {
             ps2::g_gameplay.fov_steps.store(next);
             if (g_actions.fov_changed) g_actions.fov_changed();
         }
     }},
    {.section = kDriving, .label_pt = "Câmera 360°", .label_en = "360° camera",
     .hint_pt = "Gira a câmera de perseguição com o analógico direito, que então deixa de acionar os pedais.",
     .hint_en = "Turns the chase camera with the right stick, which then no longer works the pedals.",
     .control = draw::Control::toggle,
     .on = [] { return ps2::g_gameplay.camera_360.load(); },
     .change = [](int) {
         ps2::g_gameplay.camera_360.store(!ps2::g_gameplay.camera_360.load());
         if (g_actions.camera_changed) g_actions.camera_changed();
     }},
    {.section = kDriving, .label_pt = "Câmera de perseguição", .label_en = "Chase camera",
     .hint_pt = "O quanto a câmera demora a acompanhar o carro nas curvas. Solta e Mais solta mostram mais a lateral do carro.",
     .hint_en = "How long the camera takes to follow the car in corners. Loose and Looser show more of the car's side.",
     .control = draw::Control::stepper,
     .value = []() -> std::string {
         switch (ps2::g_gameplay.chase_camera.load()) {
         case 1: return t("Solta", "Loose");
         case 2: return t("Mais solta", "Looser");
         default: return t("Padrão", "Standard");
         }
     },
     .change = [](int step) {
         ps2::g_gameplay.chase_camera.store((ps2::g_gameplay.chase_camera.load() + step + 3) % 3);
         if (g_actions.camera_changed) g_actions.camera_changed();
     }},
    {.section = kDriving, .label_pt = "Primeira visão estável", .label_en = "Steady first view",
     .hint_pt = "Uma batida não borra nem sacode mais a imagem na primeira visão, a do para-choque.",
     .hint_en = "A crash no longer blurs or shakes the picture in the first view, the one from the bumper.",
     .control = draw::Control::toggle,
     .on = [] { return ps2::g_gameplay.steady_view.load(); },
     .change = [](int) {
         ps2::g_gameplay.steady_view.store(!ps2::g_gameplay.steady_view.load());
         if (g_actions.camera_changed) g_actions.camera_changed();
     }},
    // GT4's own options (#417).
    {.section = kDriving, .label_pt = "Unidade de velocidade", .label_en = "Speed unit", .hint_pt = "", .hint_en = "",
     .control = draw::Control::stepper,
     .value = [] { return std::string(game_on<GameOption::speed_unit>() ? "mph" : "km/h"); },
     .change = game_flip<GameOption::speed_unit>,
     .disabled = no_save,
     .hint = [] {
         return game_hint("Velocidades e distâncias em quilômetros ou milhas, no jogo todo. É a opção do próprio GT4 e fica no save.",
                          "Speeds and distances in kilometers or miles, in the whole game. It is GT4's own option and stays in the save.");
     }},
    {.section = kDriving, .label_pt = "Câmbio", .label_en = "Transmission", .hint_pt = "", .hint_en = "",
     .control = draw::Control::stepper,
     .value = [] { return std::string(game_on<GameOption::transmission>() ? "Auto" : "Manual"); },
     .change = game_flip<GameOption::transmission>,
     .disabled = no_save,
     .hint = [] {
         return game_hint("Vale a partir da próxima corrida. É a opção do próprio GT4 e fica no save.",
                          "Applies from the next race. It is GT4's own option and stays in the save.");
     }},
    // Driving aids (#421): read when a race starts.
    {.section = kDriving, .label_pt = "ASM contra sobre-esterço", .label_en = "ASM oversteer",
     .hint_pt = "Freia as rodas quando a traseira escapa. Vale para todo carro no modo GT, a partir da próxima corrida. Os ajustes do carro e o save não mudam.",
     .hint_en = "Brakes the wheels when the rear slides out. For every car in GT Mode, from the next race. The car's own settings and the save do not change.",
     .control = draw::Control::stepper,
     .value = aid_value<&ps2::Gameplay::asm_oversteer>, .change = aid_step<&ps2::Gameplay::asm_oversteer>},
    {.section = kDriving, .label_pt = "ASM contra subesterço", .label_en = "ASM understeer",
     .hint_pt = "Freia as rodas quando a frente escapa. Vale para todo carro no modo GT, a partir da próxima corrida. Os ajustes do carro e o save não mudam.",
     .hint_en = "Brakes the wheels when the front runs wide. For every car in GT Mode, from the next race. The car's own settings and the save do not change.",
     .control = draw::Control::stepper,
     .value = aid_value<&ps2::Gameplay::asm_understeer>, .change = aid_step<&ps2::Gameplay::asm_understeer>},
    {.section = kDriving, .label_pt = "Controle de tração (TCS)", .label_en = "Traction control (TCS)",
     .hint_pt = "Evita que as rodas patinem ao acelerar. Vale para todo carro no modo GT, a partir da próxima corrida. Os ajustes do carro e o save não mudam.",
     .hint_en = "Keeps the wheels from spinning under power. For every car in GT Mode, from the next race. The car's own settings and the save do not change.",
     .control = draw::Control::stepper,
     .value = aid_value<&ps2::Gameplay::tcs>, .change = aid_step<&ps2::Gameplay::tcs>},
    {.section = kDriving, .label_pt = "Todos os circuitos no Arcade", .label_en = "Every course in Arcade",
     .hint_pt = "O Arcade oferece todos os circuitos, mesmo os que o save não liberou. O save não muda.",
     .hint_en = "Arcade offers every course, even those the save has not unlocked. The save does not change.",
     .control = draw::Control::toggle,
     .on = [] { return ps2::g_gameplay.arcade_courses.load(); },
     .change = [](int) {
         // Read when Arcade builds a course list, so the change shows the next time one opens.
         ps2::g_gameplay.arcade_courses.store(!ps2::g_gameplay.arcade_courses.load());
         if (g_actions.courses_changed) g_actions.courses_changed();
     }},

    // Garage: the car being driven (#424).
    {.section = kGarage, .label_pt = "Pintura", .label_en = "Repaint", .hint_pt = "", .hint_en = "",
     .control = draw::Control::stepper,
     .value = paint_value, .change = paint_step, .activate = paint_buy,
     .disabled = [] { return !paintable(gt4::car_care::read()); },
     .note = paint_note, .hint = paint_hint},
    {.section = kGarage, .label_pt = "Restauração completa", .label_en = "Full restoration", .hint_pt = "", .hint_en = "",
     .activate = restore_buy,
     .disabled = [] { const Car car = gt4::car_care::read(); return !car.known || !car.worn; },
     .note = [] { const Car car = gt4::car_care::read(); return car.known && car.worn ? credits(car.restore) : std::string(); },
     .hint = restore_hint},
    {.section = kGarage, .label_pt = "Aviso de manutenção", .label_en = "Care notice",
     .hint_pt = "Avisa ao abrir um evento que o óleo venceu ou que o motor ou a carroceria estão gastos. Uma vez por carro, nunca durante uma corrida.",
     .hint_en = "Tells you, when you open an event, that the oil is old or that the engine or the body is worn. Once per car, never during a race.",
     .control = draw::Control::toggle,
     .on = [] { return ps2::g_gameplay.care_notice.load(); },
     .change = [](int) {
         ps2::g_gameplay.care_notice.store(!ps2::g_gameplay.care_notice.load());
         if (g_actions.care_changed) g_actions.care_changed();
     }},

    // Controller.
    {.section = kController, .label_pt = "Direção", .label_en = "Steering",
     .hint_pt = "A resposta do analógico esquerdo. As curvas dão mais precisão perto do centro.",
     .hint_en = "How the left stick responds. The curves give more precision near the centre.",
     .control = draw::Control::stepper,
     .value = [] { return std::string(g_steering == 2 ? t("Curva 2", "Curve 2") : g_steering == 1 ? t("Curva 1,5", "Curve 1.5") : "Linear"); },
     .change = [](int step) {
         // Steering curve (#165): linear -> 1.5 -> 2 and back, either way round.
         g_steering = (g_steering + step + 3) % 3;
         if (g_actions.set_steering) g_actions.set_steering(g_steering);
     }},
    // Vibration (#415): GT4 has a switch of its own per player in the save (Options, Vibration); a motor turns only with both on.
    {.section = kController, .label_pt = "Vibração", .label_en = "Vibration",
     .hint_pt = "A vibração dos dois controles. A opção Vibration do próprio GT4 também precisa estar ligada.",
     .hint_en = "The vibration of both controllers. GT4's own Vibration option must be on too.",
     .control = draw::Control::toggle,
     .on = [] { return g_vibration; },
     .change = [](int) {
         g_vibration = !g_vibration;
         if (g_actions.set_vibration) g_actions.set_vibration(g_vibration);
     }},
    {.section = kController, .label_pt = "Botão central", .label_en = "Home button", .hint_pt = "", .hint_en = "",
     .value = [] { return std::string(g_home_button == 2 ? t("Do jogo", "Game has it") : g_home_button == 1 ? t("Permitir", "Allow") : ""); },
     .activate = [] {
         // Settings comes to the front; the menu stays open, so the setting is read again when the player comes back.
         if (g_home_button != 0 && g_actions.open_home_button_settings) {
             g_actions.open_home_button_settings();
             say(t("Permita o Gran Turismo 4", "Allow Gran Turismo 4"));
         }
         return false;
     },
     .disabled = [] { return g_home_button == 0; },
     .hint = [] {
         return std::string(g_home_button == 2   ? t("O botão central do controle abre e fecha este menu.", "The controller's Home button opens and closes this menu.")
                            : g_home_button == 1 ? t("O macOS fica com o botão central. Enter abre os Ajustes para permitir o Gran Turismo 4.",
                                                     "macOS keeps the Home button. Enter opens System Settings to allow Gran Turismo 4.")
                                                 : t("Nenhum controle com botão central conectado.", "No controller with a Home button connected."));
     },
     .control_now = [] { return g_home_button == 1 ? draw::Control::accent : draw::Control::text; }},

    // Achievements (#377): this row, then the grid of badges, which is not made of options (render, move_badge).
    {.section = kAchievements, .label_pt = "Avisos e som", .label_en = "Notices and sound",
     .hint_pt = "Mostra um aviso, com um som curto, quando você ganha uma conquista. O som segue o volume do jogo.",
     .hint_en = "Shows a notice, with a short sound, when you earn an achievement. The sound follows the game's volume.",
     .control = draw::Control::toggle,
     .on = [] { return achievements::notices(); },
     .change = [](int) {
         achievements::set_notices(!achievements::notices());
         if (g_actions.set_notices) g_actions.set_notices(achievements::notices());
     }},
};
// clang-format on

const char *section_name(int section) {
    switch (section) {
    case kHome: return t("Início", "Home");
    case kDisplay: return t("Tela", "Display");
    case kSound: return t("Som", "Sound");
    case kDriving: return t("Corrida", "Driving");
    case kGarage: return t("Garagem", "Garage");
    case kController: return t("Controle", "Controller");
    default: return t("Conquistas", "Achievements");
    }
}

// The options of the chosen section, in table order.
std::vector<const Option *> section_options() {
    std::vector<const Option *> list;
    for (const Option &option : kOptions)
        if (option.section == g_section) list.push_back(&option);
    return list;
}

// Up, down, left and right in the achievements' section: its row is above the grid, and the grid's ends lead back to it. False when the key is the row's.
bool move_badge(SDL_Scancode key) {
    const int count = achievements::listed(), columns = draw::badge_columns(count);
    if (g_section != kAchievements || count == 0) return false;
    const bool up = key == SDL_SCANCODE_UP, down = key == SDL_SCANCODE_DOWN;
    if (g_badge < 0) {
        if (!up && !down) return false;
        g_badge = down ? 0 : (count - 1) / columns * columns;
    } else if (up || down) {
        const int next = g_badge + (up ? -columns : columns), last_row = (count - 1) / columns;
        // Down from above a short last row goes to its end.
        g_badge = next < 0 ? -1 : next < count ? next : g_badge / columns < last_row ? count - 1 : -1;
    } else if (key == SDL_SCANCODE_LEFT || key == SDL_SCANCODE_RIGHT) {
        g_badge = (g_badge + (key == SDL_SCANCODE_LEFT ? count - 1 : 1)) % count;
    } else {
        return key == SDL_SCANCODE_RETURN || key == SDL_SCANCODE_KP_ENTER;
    }
    return true;
}

const Option *chosen() {
    if (g_badge >= 0) return nullptr;
    const std::vector<const Option *> list = section_options();
    return g_row >= 0 && g_row < static_cast<int>(list.size()) ? list[g_row] : nullptr;
}

draw::Control control_of(const Option &option) { return option.control_now ? option.control_now() : option.control; }

void change(int step) {
    if (const Option *option = chosen(); option && option->change) option->change(step);
}

// Enter; false when it closed the menu, which then must not draw again.
bool activate() {
    const Option *option = chosen();
    if (!option) return true;
    if (option->activate) return !option->activate();
    const draw::Control control = control_of(*option);
    if (option->change && (control == draw::Control::stepper || control == draw::Control::toggle)) option->change(1);
    return true;
}

void switch_section(int step) {
    g_section = (g_section + step + kSections) % kSections;
    g_row = 0;
    g_badge = -1;
}

bool toast_on() { return !g_toast.empty() && static_cast<Sint32>(SDL_GetTicks() - g_toast_until) < 0; }

void render() {
    const bool toast = toast_on();
    draw::View view;
    if (!g_open.load() && !toast) achievements::show(view);
    if (!g_open.load() && !toast && view.earned.badge.empty()) {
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

    view.panel = g_open.load();
    if (toast) view.toast = g_toast, view.tone = g_tone;
    if (view.panel) {
        view.title = t("Pausa", "Paused");
        view.brand = "GRAN TURISMO 4";
        for (int section = 0; section < kSections; ++section) view.sections.push_back(section_name(section));
        view.section = g_section;
        for (const Option *option : section_options()) {
            draw::Row row;
            row.label = t(option->label_pt, option->label_en);
            row.control = control_of(*option);
            if (option->value) row.value = option->value();
            if (option->on) row.on = option->on();
            if (option->note) row.note = option->note();
            row.disabled = option->disabled && option->disabled();
            view.rows.push_back(row);
        }
        view.selected = g_badge >= 0 ? -1 : g_row;
        if (g_section == kAchievements) achievements::show_list(view, g_badge);
        if (const Option *option = chosen()) view.hint = option->hint ? option->hint() : t(option->hint_pt, option->hint_en);
        // The keys of what the player holds: the controller's when one is connected.
        const bool pad = g_actions.pad_connected && g_actions.pad_connected();
        if (g_badge >= 0) view.keys = {{pad ? "LB RB" : "Q E", t("Seção", "Section")}, {"↑ ↓ ← →", t("Mover", "Move")}, {pad ? "B" : "Esc", t("Fechar", "Close")}};
        else if (pad) view.keys = {{"LB RB", t("Seção", "Section")}, {"↑ ↓", t("Mover", "Move")}, {"← →", t("Mudar", "Change")}, {"A", "OK"}, {"B", t("Fechar", "Close")}};
        else view.keys = {{"Q E", t("Seção", "Section")}, {"↑ ↓", t("Mover", "Move")}, {"← →", t("Mudar", "Change")}, {"Enter", "OK"}, {"Esc", t("Fechar", "Close")}};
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
    g_vibration = config.vibration;
    g_pause_background = config.pause_background;
    g_lut = config.lut;
    g_lut_amount = std::clamp(config.lut_amount, 0, 100);
    g_saturation = std::clamp(config.saturation, 50, 150);
    g_contrast = std::clamp(config.contrast, 50, 150);
    g_sharpen = std::clamp(config.sharpen, 0, 100);
    g_vignette = std::clamp(config.vignette, 0, 100);
    g_grain = std::clamp(config.grain, 0, 100);
    g_crt = std::clamp(config.crt, 0, 100);
    g_bloom = std::clamp(config.bloom, 0, 100);
    g_hdr = std::clamp(config.hdr, 0, 100);
    g_pt = detect_portuguese();
    achievements::init(config.achievement_notices, g_pt, g_actions.chime);
}

bool is_open() { return g_open.load(); }

void refocus() {
    if (!g_open.load()) return;
    g_home_button = g_actions.home_button ? g_actions.home_button() : 0;
    render();
}

void show_wait_notice(int elapsed_seconds) {
    int width = 0, height = 0;
    if (g_actions.drawable_size) g_actions.drawable_size(width, height);
    if (width <= 0 || height <= 0) width = 1920, height = 1080;
    draw::View view;
    view.notice = true;
    view.brand = "GRAN TURISMO 4";
    view.title = t("Preparando os gráficos", "Preparing the graphics");
    view.body =
        t("Este é o primeiro início com estes shaders, e o Mac está compilando os da GPU. Leva alguns minutos e só acontece desta vez: os próximos inícios abrem em segundos.",
          "This is the first start with these shaders, and the Mac is compiling the GPU's. It takes a few minutes and happens only this once: later starts open in seconds.");
    char spent[64];
    std::snprintf(spent, sizeof spent, "%s %d:%02d", t("Tempo decorrido", "Time so far"), elapsed_seconds / 60, elapsed_seconds % 60);
    view.detail = spent;
    view.toast = t("Fechar a janela agora descarta o trabalho feito", "Closing the window now throws the work away");
    view.tone = draw::Tone::warn;
    g_pixels.resize(static_cast<std::size_t>(width) * height);
    draw::render(view, width, height, g_pixels.data());
    ps2::set_overlay(g_pixels.data(), static_cast<std::uint32_t>(width), static_cast<std::uint32_t>(height));
}

void hide_wait_notice() { ps2::set_overlay(nullptr, 0, 0); }

void resized() { render(); }

void toggle() {
    if (g_open.load()) close();
    else open();
}

void pause(Cause cause) {
    if (g_open.load()) {
        if (cause == Cause::focus) return;
    } else {
        open();
    }
    g_why = cause == Cause::controller ? Why::controller : Why::focus;
    if (cause == Cause::controller) say(t("Controle desconectado", "Controller disconnected"), draw::Tone::warn);
    render();
}

void key(SDL_Scancode scancode) {
    if (!g_open.load()) return;
    if (scancode != SDL_SCANCODE_RETURN && scancode != SDL_SCANCODE_KP_ENTER) g_restore_asked = false;
    if (move_badge(scancode)) {
        render();
        return;
    }
    const int rows = static_cast<int>(section_options().size());
    switch (scancode) {
    case SDL_SCANCODE_UP: g_row = (g_row + rows - 1) % std::max(1, rows); break;
    case SDL_SCANCODE_DOWN: g_row = (g_row + 1) % std::max(1, rows); break;
    case SDL_SCANCODE_LEFT: change(-1); break;
    case SDL_SCANCODE_RIGHT: change(1); break;
    case SDL_SCANCODE_Q: switch_section(-1); break;
    case SDL_SCANCODE_E: switch_section(1); break;
    case SDL_SCANCODE_TAB: switch_section((SDL_GetModState() & KMOD_SHIFT) ? -1 : 1); break;
    case SDL_SCANCODE_RETURN:
    case SDL_SCANCODE_KP_ENTER:
        if (!activate()) return;
        break;
    default: return;
    }
    render();
}

void pad(SDL_GameControllerButton button) {
    switch (button) {
    case SDL_CONTROLLER_BUTTON_GUIDE: toggle(); return;
    case SDL_CONTROLLER_BUTTON_B:
        if (g_open.load()) close();
        return;
    case SDL_CONTROLLER_BUTTON_A: key(SDL_SCANCODE_RETURN); return;
    case SDL_CONTROLLER_BUTTON_LEFTSHOULDER: key(SDL_SCANCODE_Q); return;
    case SDL_CONTROLLER_BUTTON_RIGHTSHOULDER: key(SDL_SCANCODE_E); return;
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
    if (!g_open.load() && !toast_on())
        if (const unsigned needs = gt4::car_care::take_needs()) {
            say(needs_text(needs), draw::Tone::warn, kCareMs);
            render();
        }
    // An achievement's notice waits for the menu, for what a save or load says and for the end of a race.
    if (achievements::tick(g_open.load() || toast_on() || ps2::race_shows())) render();
}

}
