//! Home, Settings and Preparation, and the Settings sections that have their own file
//! (Controls, Memory card). Each has `on_enter` when it opens, `render` and, if needed, the
//! state in `State`.

pub mod card;
pub mod controls;
mod controls_keys;
mod controls_pad;
pub mod home;
pub mod prepare;
pub mod settings;
