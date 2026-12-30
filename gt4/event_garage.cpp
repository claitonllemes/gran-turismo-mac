// Garage from an event's page (#426), with a switch of the launcher, off by default: a Garage button between Cancel and OK on the page with an event's
// rules. It opens the game's own garage; getting in a car, or leaving the garage, comes back to the same event, and the rules are compared again when the
// event is opened. The change of car is all the game's: its script checks the memory card, writes the two cars and saves as it does from Home.
//
// It is instructions of ours after the ones of GT Mode's script (menu_script.hpp):
//
//   - EventInfoDialog (an event's rules) makes the button when it opens: a copy of its Cancel, with Home's text for the garage.
//   - The button closes the page as Cancel does; EventHallRoot (the list of events) then opens the garage the way Home's button does. The page's place in
//     the menus' stack is left alone, which is what brings the same event back.
//   - Leaving the garage and getting in a car both end in start_page(), to Home and to the garage. While one of them runs, and only if the garage was opened
//     from an event, start_page() goes to EventHallRoot instead. The garage opened from Home clears that.

#include "gt4/menu_script.hpp"

namespace gt4 {

namespace {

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

}

void add_event_garage(Code &file) {
    add_start_page(file);
    add_button(file);
    add_way_in(file);
    add_garage(file);
}

}
