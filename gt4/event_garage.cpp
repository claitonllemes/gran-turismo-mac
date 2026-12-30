// Garage from an event's page (#426), with a switch of the launcher, off by default: a Garage button between Cancel and OK on the page with an event's
// rules. It opens the game's own garage; getting in a car, or leaving the garage, comes back to the same event, and the rules are compared again when the
// event is opened. The change of car is all the game's: its script checks the memory card, writes the two cars and saves as it does from Home.
//
// GT Mode's pages, Home, the garage and the events among them, are one script (projects/gtmode/gtmode.adc), a list of instructions for a virtual machine.
// The game reads it instruction by instruction, so two hooks can add more at its end: script_block() raises the count, and script_instruction() puts each
// one of ours in the file's buffer when its turn comes. They are written here by `Code`. No instruction of the game is changed or copied: ours keep some
// functions of the script under a second name and put in their place a function that calls them.
//
//   - EventInfoDialog (an event's rules) makes the button when it opens: a copy of its Cancel, with Home's text for the garage.
//   - The button closes the page as Cancel does; EventHallRoot (the list of events) then opens the garage the way Home's button does. The page's place in
//     the menus' stack is left alone, which is what brings the same event back.
//   - Leaving the garage and getting in a car both end in start_page(), to Home and to the garage. While one of them runs, and only if the garage was opened
//     from an event, start_page() goes to EventHallRoot instead. The garage opened from Home clears that.
//
// The option is read as the script is, when GT Mode opens and after each race.

#include "gt4/hooks.hpp"

#include "ps2/memory.hpp"
#include "ps2/system.hpp"

#include <bit>
#include <cstdint>
#include <cstring>
#include <initializer_list>
#include <span>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

namespace gt4 {

namespace {

// Writes instructions in the format of the script's file: a line number, the operation and its operands. A block (the file, or a function) has a numbered
// place for each name it uses. A value nil makes a jump crash, so what is tested is always a number.
class Code {
public:
    using Path = std::initializer_list<std::string_view>;

    explicit Code(std::uint32_t first_place) : used_(first_place), first_(first_place) {}
    // The body of a function: its parameters have the first places, and the one after them is the machine's.
    explicit Code(Path parameters) {
        for (const auto name : parameters) place(name);
        ++used_;
    }

    // Values: a variable or function of the modules (`outer::name` with each part given), a parameter or local variable, a constant.
    Code &global(Path path) { return global_place(path), op(kEval); }
    Code &global(std::string_view name) { return global({name}); }
    Code &local(std::string_view name) { return local_place(name), op(kEval); }
    Code &number(int value) { return op(kInt), u32(static_cast<std::uint32_t>(value)); }
    Code &real(float value) { return op(kFloat), u32(std::bit_cast<std::uint32_t>(value)); }
    Code &text(std::string_view value) { return op(kText), str(value); }
    Code &nil() { return op(kNil); }
    // What is done with the value before.
    Code &attribute(std::string_view name) { return attribute_place(name), op(kEval); }
    Code &child(std::string_view name) { return text(name), op(kBinary), str("[]"), op(kEval); }
    Code &is_nil() { return nil(), op(kBinary), str("=="); }
    Code &call(int arguments) { return op(kCall), u32(static_cast<std::uint32_t>(arguments)), op(kEval); }

    // A place, then a value, then assign().
    Code &global_place(Path path) {
        const std::string full = joined(path);
        op(kVariable), u32(static_cast<std::uint32_t>(path.size() + 1));
        for (const auto part : path) str(part);
        return str(full), u32(place(full));
    }
    Code &global_place(std::string_view name) { return global_place({name}); }
    Code &local_place(std::string_view name) { return op(kVariable), u32(1), str(name), u32(place(name)); }
    Code &attribute_place(std::string_view name) { return op(kAttribute), str(name); }
    Code &assign() { return op(kAssign), end(); }

    Code &end() { return op(kPop); }                      // the end of a statement
    Code &give() { return end(), op(kState), byte(1); }   // a function's return with the value before
    Code &finish() { return op(kState), byte(0); }        // the end of a module, and of the file
    // Jumps to land() when the value before is 0.
    std::size_t skip_if_zero() {
        op(kJumpIfZero), u32(0);
        return bytes_.size() - 4;
    }
    Code &land(std::size_t jump) { return std::memcpy(bytes_.data() + jump, &count_, 4), *this; }

    Code &open_module(Path path) {
        op(kModule), u32(static_cast<std::uint32_t>(path.size() + (path.size() > 1)));
        for (const auto part : path) str(part);
        if (path.size() > 1) str(joined(path));
        places_.clear(); // the same name is another variable in another module
        return *this;
    }
    Code &close_module() { return places_.clear(), finish(); }
    Code &variable(std::string_view name) { return op(kStatic), str(name), global_place(name); } // a variable of the module, then its first value
    Code &function(std::string_view name, Path parameters, const Code &body) {
        op(kFunction), str(name), str("gt4"), u32(static_cast<std::uint32_t>(parameters.size()));
        for (const auto parameter : parameters) str(parameter);
        u32(body.places()), u32(kStack), u32(body.count_);
        bytes_.insert(bytes_.end(), body.bytes_.begin(), body.bytes_.end());
        return *this;
    }

    std::uint32_t count() const { return count_; }
    std::uint32_t places() const { return used_ - first_; }
    std::span<const std::uint8_t> instruction(std::uint32_t k) const {
        const std::size_t end = k + 1 < count_ ? starts_[k + 1] : bytes_.size();
        return std::span(bytes_).subspan(starts_[k], end - starts_[k]);
    }

private:
    enum Operation : std::uint8_t {
        kAssign = 1,
        kAttribute = 3,
        kBinary = 5,
        kCall = 6,
        kEval = 8,
        kFloat = 9,
        kFunction = 10,
        kInt = 12,
        kJumpIfZero = 15,
        kModule = 21,
        kNil = 22,
        kPop = 24,
        kState = 27,
        kStatic = 28,
        kText = 29,
        kVariable = 36,
    };
    static constexpr std::uint32_t kStack = 16; // values a function of ours has at once, at most

    static std::string joined(Path path) {
        std::string out;
        for (const auto part : path) out.append(out.empty() ? "" : "::").append(part);
        return out;
    }
    Code &op(Operation operation) {
        starts_.push_back(bytes_.size());
        return ++count_, u32(count_), byte(operation);
    }
    Code &byte(std::uint8_t value) { return bytes_.push_back(value), *this; }
    Code &u32(std::uint32_t value) {
        for (int k = 0; k < 4; ++k) byte(static_cast<std::uint8_t>(value >> 8 * k));
        return *this;
    }
    Code &str(std::string_view value) {
        byte(static_cast<std::uint8_t>(value.size())), byte(static_cast<std::uint8_t>(value.size() >> 8));
        bytes_.insert(bytes_.end(), value.begin(), value.end());
        return *this;
    }
    std::uint32_t place(std::string_view name) {
        for (const auto &[known, at] : places_)
            if (known == name) return at;
        places_.emplace_back(name, used_);
        return used_++;
    }

    std::uint32_t used_ = 0, first_ = 0, count_ = 0;
    std::vector<std::pair<std::string, std::uint32_t>> places_;
    std::vector<std::size_t> starts_;
    std::vector<std::uint8_t> bytes_;
};

constexpr std::string_view kProject = "GTmodeProject", kContext = "context";
// Ours in the project's module: the garage was opened from an event, the button was pressed, a way out of the garage is running.
constexpr std::string_view kFromEvent = "native_from_event", kPressed = "native_pressed", kLeaving = "native_leaving";

// The project's variables, and start_page() with the way back to the event.
void add_start_page(Code &file) {
    constexpr std::string_view game = "native_start_page", next = "next_page";
    file.open_module({kProject});
    for (const auto flag : {kFromEvent, kPressed, kLeaving}) file.variable(flag).number(0).assign();
    file.variable(game).global("start_page").assign();
    Code f({kContext, next});
    const auto as_asked = f.global(kLeaving).skip_if_zero();
    f.local_place(next).global("EventHallRoot").assign();
    f.land(as_asked).global(game).local(kContext).local(next).call(2).give();
    file.function("start_page", {kContext, next}, f).close_module();
}

// The button, made once and with its text set on every opening, since the page writes Cancel's own again.
void add_button(Code &file) {
    constexpr std::string_view game = "native_on_initialize", button = "native_button", pressed = "native_button_pressed";
    file.open_module({kProject, "EventInfoDialog"});
    file.variable(game).global("onInitialize").assign();
    file.variable(button).nil().assign();

    Code press({kContext});
    const auto free = press.global({"main", "game"}).attribute("isSuspended").call(0).skip_if_zero(); // a championship left halfway keeps its car
    press.global({"main", "sound"}).attribute("play").text("disable").call(1).end();
    press.number(2).give();
    press.land(free).global({"main", "sound"}).attribute("play").text("ok").call(1).end();
    press.global_place("result").number(0).assign();
    press.global_place(kPressed).number(1).assign();
    press.global("close").local(kContext).call(1).end();
    press.number(2).give();
    file.function(pressed, {kContext}, press);

    Code f({kContext});
    f.global(game).local(kContext).call(1).end();
    const auto made = f.global(button).is_nil().skip_if_zero();
    f.global_place(button).global({"Pane", "Buttons", "Cancel"}).attribute("doCopy").call(0).assign();
    f.global(button).attribute_place("name").text("Garage").assign();
    f.global(button).attribute("defineStatic").text("onActivate").global(pressed).call(2).end();
    // Three buttons of 120 in the page's 444.
    f.global({"Pane", "Buttons", "Cancel"}).attribute_place("x").real(42).assign();
    f.global(button).attribute_place("x").real(162).assign();
    f.global({"Pane", "Buttons", "OK"}).attribute_place("x").real(282).assign();
    f.global({"Pane", "Buttons"}).attribute("appendChild").local(kContext).global(button).call(2).end();
    f.land(made).global(button).child("TextFace").attribute_place("text");
    f.local(kContext).attribute("translate").global("HomeRoot").text("Garage").call(2).assign();
    f.nil().give();
    file.function("onInitialize", {kContext}, f).close_module();
}

// The list of events: its onActivate() has the page of rules open until it is closed, and then the button opens the garage.
void add_way_in(Code &file) {
    constexpr std::string_view game = "native_on_activate", result = "result";
    file.open_module({kProject, "EventHallRoot"}).variable(game).global("onActivate").assign();
    Code f({kContext, "event", "object"});
    f.local_place(result).global(game).local(kContext).local("event").local("object").call(3).assign();
    const auto not_pressed = f.global(kPressed).skip_if_zero();
    f.global_place(kPressed).number(0).assign();
    f.global({"GarageRoot", "resetCondition"}).call(0).end();
    f.global({"GarageRoot", "open"}).local(kContext).call(1).end();
    f.global_place(kFromEvent).number(1).assign();
    f.land(not_pressed).local(result).give();
    file.function("onActivate", {kContext, "event", "object"}, f).close_module();
}

// A function of the open module that ends in start_page(): the page is the event's while it runs, if the garage was opened from one.
void add_way_back(Code &file, std::string_view name) {
    constexpr std::string_view result = "result";
    const std::string game = "native_" + std::string(name);
    file.variable(game).global(name).assign();
    Code f({kContext});
    f.global_place(kLeaving).global(kFromEvent).assign();
    f.local_place(result).global(game).local(kContext).call(1).assign();
    f.global_place(kLeaving).number(0).assign();
    f.local(result).give();
    file.function(name, {kContext}, f);
}

void add_garage(Code &file) {
    constexpr std::string_view game = "native_open";
    file.open_module({kProject, "GarageRoot"}).variable(game).global("open").assign();
    Code f({kContext});
    f.global_place(kFromEvent).number(0).assign();
    f.global(game).local(kContext).call(1).give();
    file.function("open", {kContext}, f);
    add_way_back(file, "onCancel");
    file.close_module();

    file.open_module({kProject, "CarViewRoot", "Pane", "Change"}); // Get In
    add_way_back(file, "onActivate");
    file.close_module();
}

// gtmode.adc on this disc: its instructions, all but the last one, which ends the file and goes after ours, and its places and stack.
constexpr std::uint32_t kInstructions = 12151, kPlaces = 831, kStack = 641;
// A file object: its buffer, how many bytes are in it and how many were used.
constexpr std::uint32_t kBuffer = 236, kFilled = 240, kUsed = 244, kBufferSize = 2048;

Code g_more(kPlaces);
std::uint32_t g_block = 0; // the block that gets them, while it is read

}

// 0x002F4B9C `jal 0x002F4988`: the count of a block's instructions was read at sp + 16, s5 = the block, with its places at + 36 and its stack at + 40.
bool script_block(ps2::Cpu &c) {
    if (!ps2::g_gameplay.event_garage.load(std::memory_order_relaxed)) return false;
    const std::uint32_t block = c.r[21].w[0], count = c.r[29].w[0] + 16;
    if (ps2::ld32(count) != kInstructions + 1 || ps2::ld32(block + 36) != kPlaces || ps2::ld32(block + 40) != kStack) return false;
    g_more = Code(kPlaces);
    add_start_page(g_more);
    add_button(g_more);
    add_way_in(g_more);
    add_garage(g_more);
    g_more.finish();
    for (std::uint32_t k = 0; k < g_more.count(); ++k)
        if (g_more.instruction(k).size() > kBufferSize) return false; // a function too long for the buffer
    ps2::st32(count, kInstructions + g_more.count());
    ps2::st32(block + 36, kPlaces + g_more.places());
    g_block = block;
    return false;
}

// 0x002F4C68 `move a1, s2`: the next instruction of a block is about to be read, s5 = the block, s1 = which one it is, s4 = the file.
bool script_instruction(ps2::Cpu &c) {
    const std::uint32_t which = c.r[17].w[0];
    if (c.r[21].w[0] != g_block || which < kInstructions || which - kInstructions >= g_more.count()) return false;
    const auto next = g_more.instruction(which - kInstructions);
    const std::uint32_t file = ps2::ld32(c.r[20].w[0]), buffer = ps2::ld32(file + kBuffer);
    for (std::uint32_t k = 0; k < next.size(); ++k) ps2::st8(buffer + k, next[k]);
    ps2::st32(file + kFilled, static_cast<std::uint32_t>(next.size()));
    ps2::st32(file + kUsed, 0);
    if (which == kInstructions + g_more.count() - 1) g_block = 0;
    return false;
}

}
