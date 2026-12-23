#pragma once

// The controller Home / Guide button on macOS (implemented in home_button.mm): claim_home_button() takes it from the system gesture,
// home_button() reports whether the game may keep it, open_home_button_settings() opens System Settings, and frontmost_app().

#include <string>

namespace runner {

// Takes the controller's Home / Guide button from the macOS system gesture so it only opens the in-game menu.
// Call on the main thread once SDL's game controller subsystem is up. Logs what it finds under [home].
void claim_home_button();

// Whether macOS lets the game keep the Home button (#120).
enum class HomeButton {
    unknown,  // before macOS 27, no controller connected, or gt4-run not in its app bundle: nothing to set
    system,   // macOS 27 keeps the button for itself and ignores the game: the player has to allow it in System Settings
    game,     // the per-app setting defers to the game (or turns the system action off): the button only opens the menu
};

// Reads the per-app Home button setting. Talks to the system, so not for every frame.
HomeButton home_button();

// Opens System Settings on the per-app Home button setting (macOS 27), where the player lets the game take the button.
// Returns false before macOS 27 or when Settings could not be opened.
bool open_home_button_settings();

// The application macOS has in front, for the focus log: bundle identifier (or name) and pid.
std::string frontmost_app();

// Sends one arrow and one letter through the app's key handling, so that what AppKit loads for the first key press is loaded here (#352): it looks every function key up in
// the menus and fills the Window menu for that, 46-75 ms on the thread that draws the game. The caller drops the SDL key events it makes.
void warm_key_events();

} // namespace runner
