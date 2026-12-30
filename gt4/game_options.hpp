#pragma once

// GT4's own options (its Options screen), read and changed from the runner's in-game menu (#417). They live in the save's options block, so
// a change shows on the game's Options screen and reaches the memory card when the game saves; nothing goes to options.txt.

#include <cstdint>

namespace gt4::game_options {

enum class Option {
    speed_unit,     // 0 km/h, 1 mph
    transmission,   // 0 manual, 1 automatic; the race's car takes it at the start, so a change applies from the next race
    race_hud,       // 0 Normal, 1 Simple
    map,            // 0 off, 1 on
    steering,       // 0 off, 1 on
    race_music,     // 0 to 16, the scale of the game's Sound screen
    race_effects,   // 0 to 16
    count,
};

constexpr int kVolumeSteps = 16;

// The thread that polls the window. False until a save is loaded: the load copies the save's options over the live ones.
bool available();
// The value the game has, or the one asked for that apply() has not written yet.
int get(Option option);
void set(Option option, int value);

// Emulation thread, while the menu holds it: writes what set() asked for into the game.
void apply();
// EE thread, at the entry of RaceDisplay::render (the hook aspect_hud): brings a change to the race that is running.
void race_frame(std::uint32_t display);

}
