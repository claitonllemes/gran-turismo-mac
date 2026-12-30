//! Home, Achievements, Career, Settings and the Settings sections that have their own file (Video, Controls, Memory
//! card, Game, Support),
//! plus the installation's details modal (`prepare`) and the launcher's updates (`updates`). Each has `render`, `on_enter` when it
//! opens and, if needed, the state in `State`.

pub mod achievements;
pub mod card;
pub mod career;
pub mod controls;
mod controls_keys;
mod controls_pads;
pub mod game;
pub mod home;
pub mod prepare;
pub mod settings;
pub mod support;
pub mod updates;
pub mod video;
