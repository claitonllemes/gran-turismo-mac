#pragma once

// The achievements in the window (#377): which notice is on screen and what it says, and the list the in-game menu shows. What is earned and which notices
// wait is gt4/achievements/; menu.cpp asks here and menu_draw.cpp draws. The thread that polls the window only.

#include "menu_draw.hpp"

#include <functional>

namespace menu::achievements {

// `chime` plays the notice's sound.
void init(bool notices, bool portuguese, std::function<void()> chime);

bool notices();
void set_notices(bool on);

// Puts the next notice on or takes the one on screen off; true when the picture must be drawn again. While `busy` (the menu, another message, a race) none
// shows, and one that was on screen comes back whole, without its sound.
bool tick(bool busy);

// The notice on screen now, into the view.
void show(draw::View &view);

// The list as the in-game menu's section: reads it when the menu opens, then fills the grid, the count and the texts of the chosen badge (-1 for none).
void read_list();
int listed();
void show_list(draw::View &view, int chosen);

}
