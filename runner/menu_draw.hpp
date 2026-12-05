#pragma once

// Interface of the in-game menu's drawing (implemented in menu_draw.cpp): the Row and View data the menu passes in, and render(),
// which paints them into an RGBA buffer. The state and the texts live in menu.cpp.

#include <cstdint>
#include <string>
#include <utility>
#include <vector>

// Draws the in-game menu in the launcher's style (#206, #207): the launcher's grey studio frame with the sections on the left like
// its sidebar, the chosen section's options in a white card, the launcher's Outfit font, the chosen item in near-black. It only draws
// what it is given: menu.cpp owns the state, the texts and the language.
namespace menu::draw {

enum class Control {
    none,     // an action, such as saving a state
    stepper,  // < value >, changed with left and right
    toggle,   // a switch
    text,     // a value that only reads
    accent,   // a value that asks for an action, in the launcher's red
};

struct Row {
    std::string label;
    Control control = Control::none;
    std::string value;
    std::string note;  // a muted line before the value, such as when a slot was saved
    bool on = false;   // a toggle's state
    bool disabled = false;
};

enum class Tone { ok, warn, error, info };

struct View {
    bool panel = false;  // false draws only the toast, over the running game
    std::string title, brand;
    std::vector<std::string> sections;
    int section = 0;
    std::vector<Row> rows;  // the chosen section's options
    int selected = 0;
    std::string hint;  // what the chosen option does, under the rows
    // Key caps and what they do, along the panel's bottom.
    std::vector<std::pair<std::string, std::string>> keys;
    std::string toast;
    Tone tone = Tone::info;
    // A card in the middle of the picture, over black, for a wait that has nothing to draw yet (#225): `title`, a paragraph, a muted line under it (the time
    // spent) and the toast as a banner at the bottom of the card. Takes the place of the panel.
    bool notice = false;
    std::string body, detail;
};

// Draws `view` over a transparent `width` x `height` picture into `rgba` (straight alpha, R in the low byte, what ps2::set_overlay
// takes). The layout scales with the height, so drawing at the picture's size on screen keeps the text sharp.
void render(const View &view, int width, int height, std::uint32_t *rgba);

}
