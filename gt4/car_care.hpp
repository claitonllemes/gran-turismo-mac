#pragma once

// The car being driven, looked after from the runner's in-game menu (#424): repainted in another of its factory colors, or restored to new. Both cost
// credits, both change the career in memory as the game's own shops do, and reach the memory card when the game saves.

#include <cstdint>
#include <string>
#include <vector>

namespace gt4::car_care {

struct Car {
    bool menus = false;               // GT4 is in its menus with a save loaded; in a race there is a copy of the car, which comes back over any change
    bool known = false;               // there is a car, and its colors were found
    std::vector<std::string> paints;  // the names of the colors it is sold in
    int paint = 0;                    // the one it has; past the list for the black race cars
    bool worn = false;                // it was driven since it was new
    std::uint64_t credits = 0;
    std::uint32_t repaint = 0, restore = 0;  // what each costs
};

// The thread that polls the window, while the menu holds the emulation.
Car read();
// Asks for one, which apply() does when the car can still take it and the credits cover it.
void ask_repaint(int paint);
void ask_restore();
// Whether something asked for was not done yet.
bool pending();

// Emulation thread, while the menu holds it.
void apply();

// What the car being driven needs before a race (#431), as bits.
enum Need : unsigned { kOil = 1, kEngine = 2, kBody = 4 };
// EE thread, when the menus read an event's race (event_rules.cpp): leaves what the car needs for take_needs(), once per car and need until it is seen to.
void check_needs();
// The thread that polls the window: what to tell the player now, 0 for nothing.
unsigned take_needs();

}
