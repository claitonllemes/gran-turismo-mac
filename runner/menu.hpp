#pragma once

// Interface of the in-game menu (implemented in menu.cpp): Actions (callbacks into the window), Config, init(), the input entry
// points key() and pad(), tick(), and the wait notice.

#include <SDL.h>

#include <functional>
#include <string>

// The in-game menu: pauses the emulation and draws over the game through ps2::set_overlay, in the launcher's style (#206).
// Everything except is_open() and the state completion runs on the thread that polls the window.
namespace menu {

struct Actions {
    std::function<void()> toggle_fullscreen;
    std::function<bool()> fullscreen;
    std::function<void(int percent)> set_volume;
    // FoV zoom (#163): keeps the step count the menu set in ps2::g_gameplay.
    std::function<void()> fov_changed;
    // 360-degree camera (#135): keeps the on/off the menu set in ps2::g_gameplay.
    std::function<void()> camera_changed;
    // The race HUD's dials and items (#422): keeps the choices the menu set in ps2::g_gameplay.
    std::function<void()> hud_changed;
    // The notice that the car needs care (#431) was switched: keep it.
    std::function<void()> care_changed;
    // Wind volume (#164): keeps the percent the menu set in ps2::g_gameplay.
    std::function<void()> wind_changed;
    // Every course in Arcade (#231): keeps the on/off the menu set in ps2::g_gameplay.
    std::function<void()> courses_changed;
    // Driving aids (#421): keeps the choices the menu set in ps2::g_gameplay.
    std::function<void()> aids_changed;
    // Steering response curve (#165): 0 linear, 1 power 1.5, 2 quadratic.
    std::function<void(int curve)> set_steering;
    // The controllers' vibration (#415), for both ports.
    std::function<void(bool on)> set_vibration;
    // Pause when the window loses the focus (#428): keeps the on/off, which the window reads.
    std::function<void(bool on)> set_pause_background;
    // The achievements' notices (#377): keeps the on/off, and plays their sound.
    std::function<void(bool on)> set_notices;
    std::function<void()> chime;
    std::function<void()> quit;
    // The controller's Home button (#120): 0 nothing to set, 1 macOS keeps it, 2 the game has it. Read when the menu opens.
    std::function<int()> home_button;
    // Opens System Settings where the player lets the game take the Home button.
    std::function<void()> open_home_button_settings;
    // The window's drawable size in pixels: the menu is drawn at the size the picture takes in it.
    std::function<void(int &width, int &height)> drawable_size;
    // True while a game controller is connected: the menu then shows the controller's buttons in its key hints.
    std::function<bool()> pad_connected;
};

struct Config {
    // Where the quick states go; empty hides saving and loading.
    std::string states_dir;
    // The text of prep.stamp: a state only loads under the preparation that wrote it.
    std::string stamp;
    int volume = 100;
    int steering = 0;
    bool vibration = true;  // #415
    bool pause_background = true;  // #428
    // Colour grading (#246): the folder of .cube LUTs, the file name of the LUT on now (empty: off) and its intensity in percent;
    // the saturation in percent (#253).
    std::string luts_dir, lut;
    int lut_amount = 100;
    int saturation = 100;
    int contrast = 100;  // #333
    // The window pass's effects in percent, 0 off (#252).
    int sharpen = 0, vignette = 0, grain = 0, crt = 0, bloom = 0;
    int hdr = 0;  // HDR output strength in percent, 0 off (#330)
    bool achievement_notices = true;  // #377
};

void init(const Config &config, Actions actions);

// True while the menu is on screen, which is also while the emulation is held.
bool is_open();
void toggle();
// Opens the menu because of something that is not the player's choice (#428) and says why. Already open, it stays where it is.
enum class Cause { controller, focus };
void pause(Cause cause);
void key(SDL_Scancode key);
void pad(SDL_GameControllerButton button);
// Shows what a finished save or load reports and the achievements' notices, and takes each off the screen after a moment.
void tick();
// The window changed size: the menu is drawn again at the new size.
void resized();
// The window got the focus back, for instance from System Settings, or a controller came or went: reads the Home button setting again and draws the keys of
// what the player holds.
void refocus();
// #225: a card over black while the renderer builds its GPU shaders on the first start (minutes, once). Called about once a second with the seconds spent so far
// from the thread that polls the window; hide_wait_notice takes it off before the game's first picture.
void show_wait_notice(int elapsed_seconds);
void hide_wait_notice();

}
