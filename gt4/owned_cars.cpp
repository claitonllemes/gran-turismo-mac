// Cars already owned, marked in the game's shops (#436), with a switch of the launcher, off by default: Home's word for the garage, in the orange of the
// lots' SOLD OUT, on each car of the used car lots that the player has, and under the price of a dealer's car. A dealer's thumbnails have an orange line and
// a check, so what is missing from a maker shows at a glance. It is made when the page opens, from the garage as it is then, and nothing is written into the
// save.
//
// The pages' part is instructions of ours after the ones of GT Mode's script (menu_script.hpp): the marks are copies of the pages' own widgets, put once in
// what the script copies for each car, and shown or hidden after its functions run. The garage's part is here: the script can only copy the whole garage into
// a list (`pickup`), too slow to compare with every car of a shop, so `MCarData::NotForSell`, which takes a car's label, answers whether the garage has the
// car when it gets a second argument. The game always gives it one.

#include "gt4/hooks.hpp"
#include "gt4/menu_script.hpp"

#include "ps2/memory.hpp"

namespace gt4 {

namespace {

constexpr std::string_view kMark = "native_mark", kAddMark = "native_add_mark", kPut = "native_put";
constexpr std::string_view kPack = "LANRoot"; // the smallest pack of pictures with a check, 704 bytes: image/option/check.png and nothing else

// Whether the player has the car whose label `label` puts there.
template <typename Label>
Code &owned(Code &f, Label label) {
    f.global({"main", "menu", "MCarData", "NotForSell"});
    return label(f).number(1).call(2);
}

// The orange of SOLD OUT.
Code &orange(Code &f) { return f.global({"main", "menu", "MColorObject"}).real(230 / 255.F).real(134 / 255.F).real(0).real(1).call(4); }

// Makes the local variable `mark` a copy of a text of the page, with Home's word for the garage, and puts it in the local variable `into`.
void add_text(Code &f, Code::Path like, std::string_view into, float y, float scale) {
    f.local_place("mark").global(like).attribute("doCopy").call(0).assign();
    f.local("mark").attribute_place("name").text(kMark).assign();
    f.local("mark").attribute_place("scale_x").real(scale).assign();
    f.local("mark").attribute_place("scale_y").real(scale).assign();
    f.local("mark").attribute_place("color");
    orange(f).assign();
    f.local("mark").attribute_place("text").local(kContext).attribute("translate").global("HomeRoot").text("Garage").call(2).assign();
    f.local(into).attribute("appendChild").local(kContext).local("mark").call(2).end();
    f.local("mark").attribute_place("y").real(y).assign(); // a place is the parent's, so it is given after
}

// A function of the open module that puts a widget in an item, then in its place there: a place is the parent's, so it is given after.
void add_put(Code &file) {
    Code f({kContext, "item", "mark", "x", "y", "w", "h"});
    f.local("item").attribute("appendChild").local(kContext).local("mark").call(2).end();
    for (const std::string_view side : {"x", "y", "w", "h"}) f.local("mark").attribute_place(side).local(side).assign();
    f.nil().give();
    file.function(kPut, {kContext, "item", "mark", "x", "y", "w", "h"}, f);
}

// Calls it for the local variables `item` and `mark`.
void put(Code &f, float x, float y, float w, float h) { f.global(kPut).local(kContext).local("item").local("mark").real(x).real(y).real(w).real(h).call(7).end(); }

// An orange rectangle in the item.
void add_square(Code &f, float x, float y, float w, float h) {
    f.local_place("mark").global({"hidden", "ColItem", "shadow"}).attribute("doCopy").call(0).assign();
    f.local("mark").attribute("setColor");
    orange(f).call(1).end();
    put(f, x, y, w, h);
}

// Calls add_mark(context, item) for each item of a list whose car the player has.
template <typename Label>
void mark_owned(Code &f, Code::Path list, Label label) {
    f.local_place("list").global(list).assign();
    f.local_place("i").number(0).assign();
    const auto again = f.here();
    const auto done = f.local("i").local("list").attribute("countChild").call(0).binary("<").skip_if_zero();
    f.local_place("item").local("list").attribute("getChild").local("i").call(1).assign();
    const auto missing = owned(f, label).skip_if_zero();
    f.global(kAddMark).local(kContext).local("item").call(2).end();
    f.land(missing).local_place("i").increment();
    f.jump(again).land(done);
}

// The used car lots: the word under the car's price, low enough for SOLD OUT, which crosses the price, not to cover it.
void add_lots(Code &file) {
    constexpr std::string_view game = "native_on_initialize";
    file.open_module({kProject, "UsedCarRoot"});
    file.variable(game).global("onInitialize").assign();

    Code m({kContext, "item"});
    add_text(m, {"hidden", "Item", "Price"}, "item", 44, 0.7F);
    m.nil().give();
    file.function(kAddMark, {kContext, "item"}, m);

    Code f({kContext});
    f.global(game).local(kContext).call(1).end();
    mark_owned(f, {"ScrollBox", "SelectBox"}, [](Code &g) -> Code & { return g.local("item").child("gcar").attribute("getCarLabel").call(0); });
    f.nil().give();
    file.function("onInitialize", {kContext}, f).close_module();
}

// The dealers' page, which also shows the car chosen in a lot: the word under the price, and a line and a check on each thumbnail.
void add_dealers(Code &file) {
    constexpr std::string_view game = "native_on_initialize", game_car = "native_set_car", word = "native_word", left = "native_on_finalize", used = "used";
    file.open_module({kProject, "BuyCarRoot"});
    file.variable(game).global("onInitialize").assign();
    file.variable(game_car).global("set_car").assign();
    file.variable(left).global("onFinalize").assign();
    file.variable(word).nil().assign();

    add_put(file);
    // A line along the bottom of the thumbnail (50 x 32), and a check in its corner: the game's own, black, on a square.
    Code m({kContext, "item"});
    add_square(m, 1, 29, 48, 3);
    add_square(m, 38, 2, 10, 12);
    m.local_place("mark").global({"hidden", "CarItem", "image"}).attribute("doCopy").call(0).assign();
    m.local("mark").attribute_place("from_disk").number(0).assign();
    m.local("mark").attribute_place("image_path").text("image/option/check.png").assign();
    put(m, 38, 2, 10, 12);
    m.nil().give();
    file.function(kAddMark, {kContext, "item"}, m);

    Code e({kContext});
    e.local(kContext).attribute("unloadGpb").text(kPack).call(1).end();
    e.global(left).local(kContext).call(1).give();
    file.function("onFinalize", {kContext}, e);

    Code f({kContext});
    f.local(kContext).attribute("loadGpb").text("/projects/option").text(kPack).call(2).end();
    f.global(game).local(kContext).call(1).end();
    const auto lot = f.global("current_type").text(used).binary("!=").skip_if_zero();
    mark_owned(f, {"CarScroll", "SelectBox"}, [](Code &g) -> Code & { return g.global("current_car_list").local("i").at(); });
    f.land(lot).nil().give();
    file.function("onInitialize", {kContext}, f);

    // Each time the page shows a car. A lot's car has its mileage where a dealer's has the word, which goes below it.
    Code s({kContext});
    s.global(game_car).local(kContext).call(1).end();
    const auto made = s.global(word).is_nil().skip_if_zero();
    s.local_place("info").global("Info").assign();
    add_text(s, {"Info", "Price"}, "info", 30, 0.8F);
    s.global_place(word).local("mark").assign();
    s.land(made).global(word).attribute_place("visible");
    owned(s, [](Code &g) -> Code & { return g.global("current_car"); }).assign();
    s.global(word).attribute_place("y").real(30).assign();
    const auto dealer = s.global("current_type").text(used).binary("==").skip_if_zero();
    s.global(word).attribute_place("y").real(46).assign();
    s.land(dealer).nil().give();
    file.function("set_car", {kContext}, s).close_module();
}

// The career's list of cars: 1,000 places of 32 bytes, a car's code (the same in every color) and, in bit 0 of the word at + 8, whether the place is taken.
constexpr std::uint32_t kCareer = 0x00622F4C, kGarage = 0xBC38, kCars = 1000, kCarSize = 32;

bool in_garage(std::uint32_t code) {
    const std::uint32_t garage = ps2::ld32(kCareer) + kGarage;
    for (std::uint32_t k = 0; k < kCars; ++k)
        if (const std::uint32_t car = garage + k * kCarSize; (ps2::ld32(car + 8) & 1) != 0 && ps2::ld32(car) == code) return true;
    return false;
}

bool g_asked = false;     // the call now running is ours
std::uint32_t g_code = 0; // the code of the car it asks for

}

void add_owned_cars(Code &file) {
    add_lots(file);
    add_dealers(file);
}

// 0x00130300 `addiu sp, sp, -96`: entry of the script's MCarData::NotForSell, a1 = how many arguments.
bool owned_asked(ps2::Cpu &c) {
    g_asked = c.r[5].w[0] == 2;
    return false;
}

// 0x00448A14 `move a1, s3`: a car's label was found among the game's, v1 = its code.
bool owned_code(ps2::Cpu &c) {
    if (g_asked) g_code = c.r[3].w[0];
    return false;
}

// 0x001303B4 `move a0, s2`: v0 = the answer, not 0 for yes.
bool owned_answer(ps2::Cpu &c) {
    if (g_asked) c.r[2].d[0] = in_garage(g_code);
    g_asked = false;
    return false;
}

}
