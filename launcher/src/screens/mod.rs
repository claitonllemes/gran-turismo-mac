//! One screen per tab. Each has its own file, with `on_enter` when the
//! tab opens, `render` and, if needed, the state in `State`.

pub mod card;
pub mod controls;
mod controls_keys;
mod controls_pad;
pub mod home;
pub mod prepare;
pub mod settings;
