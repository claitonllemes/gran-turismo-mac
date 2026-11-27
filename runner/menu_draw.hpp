#pragma once

#include <cstdint>
#include <string>
#include <vector>

// Draws the in-game menu in the launcher's style (#206): a white rounded panel, the launcher's Outfit font, the chosen row in
// near-black. It only draws what it is given: menu.cpp owns the state, the texts and the language.
namespace menu::draw {

enum class Control {
    none,     // an action, such as saving a state
    stepper,  // < value >, changed with left and right
    toggle,   // a switch
    text,     // a value that only reads
    accent,   // a value that asks for an action, in the launcher's red
};

struct Row {
    std::string section;  // starts a new group under this small title when not empty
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
    std::vector<Row> rows;
    std::string buttons[2];  // the two pills under the rows
    // The highlighted item: a row index, or rows.size() + 0 / 1 for a button.
    int selected = 0;
    // Key caps and what they do, along the panel's bottom.
    std::vector<std::pair<std::string, std::string>> hints;
    std::string toast;
    Tone tone = Tone::info;
};

// Draws `view` over a transparent `width` x `height` picture into `rgba` (straight alpha, R in the low byte, what ps2::set_overlay
// takes). The layout scales with the height, so drawing at the picture's size on screen keeps the text sharp.
void render(const View &view, int width, int height, std::uint32_t *rgba);

}
