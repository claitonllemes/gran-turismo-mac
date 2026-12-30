#pragma once

// Native GT4 hooks: C++ functions that the translated code calls before
// a game instruction. The list lives in `gt4/hooks/<disc code>.txt`
// (`address instruction name`) and `eerecomp --hooks` generates the call:
//
//     if (gt4::<name>(c)) return;
//
// The hook sees and changes the EE registers in `c` and the PS2 memory. It returns
// false to continue with the game's instruction, or true after setting `c.pc`
// to where the game continues (usually `c.r[31].w[0]`, the function's return), to
// replace the rest of the function.

#include "ps2/generated.hpp"

namespace gt4 {

bool wide_mode(ps2::Cpu &c);
bool wide_query(ps2::Cpu &c);
bool text_width(ps2::Cpu &c);
bool text_scale(ps2::Cpu &c);
bool screen_preset(ps2::Cpu &c);
bool screen_save(ps2::Cpu &c);
bool race_video(ps2::Cpu &c);
bool license_demo(ps2::Cpu &c);
bool pedal_range(ps2::Cpu &c);
bool fov_zoom(ps2::Cpu &c);
bool camera_turn(ps2::Cpu &c);
bool camera_pedals(ps2::Cpu &c);
bool camera_steady(ps2::Cpu &c);
bool aspect_camera(ps2::Cpu &c);
bool aspect_hud(ps2::Cpu &c);
bool hud_dials(ps2::Cpu &c);
bool lap_gap(ps2::Cpu &c);
bool lap_gap_draw(ps2::Cpu &c);
bool lap_gap_text(ps2::Cpu &c);
// Called by aspect_hud with the RaceDisplay about to draw (race_hud.cpp).
void hud_items(std::uint32_t display);
bool aspect_font(ps2::Cpu &c);
bool aspect_mirror(ps2::Cpu &c);
bool aspect_mirror_rect(ps2::Cpu &c);
bool aspect_ortho(ps2::Cpu &c);
bool aspect_text(ps2::Cpu &c);
bool aspect_text_end(ps2::Cpu &c);
bool wind_volume(ps2::Cpu &c);
bool arcade_courses(ps2::Cpu &c);
bool skip_intro(ps2::Cpu &c);
bool car_data(ps2::Cpu &c);
bool race_length(ps2::Cpu &c);
bool arcade_laps(ps2::Cpu &c);
bool script_block(ps2::Cpu &c);
bool script_instruction(ps2::Cpu &c);
bool owned_asked(ps2::Cpu &c);
bool owned_code(ps2::Cpu &c);
bool owned_answer(ps2::Cpu &c);
bool check_asked(ps2::Cpu &c);
bool check_opened(ps2::Cpu &c);
// Called by race_length with where a race's row is in memory and which one it is (event_rules.cpp).
void event_rules(std::uint32_t at, std::uint32_t row);
// Whether the race of this row lost its event's car rules at some point since the game started.
bool car_rules_skipped(std::uint32_t row);
bool driving_aids(ps2::Cpu &c);
bool flare_light(ps2::Cpu &c);
bool flare_table(ps2::Cpu &c);
bool achievements_diary(ps2::Cpu &c);
bool achievements_day(ps2::Cpu &c);
bool achievements_race(ps2::Cpu &c);
bool achievements_sprint(ps2::Cpu &c);
bool achievements_distance(ps2::Cpu &c);
bool achievements_loaded(ps2::Cpu &c);

}
