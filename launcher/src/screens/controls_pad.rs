//! The controller on the Controls screen, read by `gilrs` on its own thread.
//!
//! `gilrs` on macOS opens a thread with the IOHIDManager that never ends,
//! so there is a single reader, opened the first time the screen opens. It only
//! forwards the button when someone is waiting for one ([`listen`]).

use std::sync::{Mutex, MutexGuard, OnceLock};
use std::thread;

use gilrs::{Button, EventType, Gilrs};
use smol::channel::{Receiver, Sender};

/// A button pressed on the controller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    /// The input's SDL name (`a`, `leftshoulder`, `dpup`…).
    Input(&'static str),
    /// A button `gilrs` does not know or that has no SDL name.
    Unknown,
}

/// Whoever is waiting for the next button.
static WAITING: Mutex<Option<Sender<Press>>> = Mutex::new(None);
/// Why the reader did not open.
static ERROR: Mutex<Option<String>> = Mutex::new(None);
static STARTED: OnceLock<()> = OnceLock::new();

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Opens the reader, only once. Opening before capturing lets `gilrs` see
/// the controllers already connected.
pub fn start() {
    STARTED.get_or_init(|| {
        let spawned = thread::Builder::new().name("gamepad".into()).spawn(read);
        if let Err(error) = spawned {
            *lock(&ERROR) = Some(prep::tr!(
                "não abriu a thread do controle: {error}",
                "could not start the controller thread: {error}"
            ));
        }
    });
}

/// The next button pressed on any controller arrives through the channel. A
/// new `listen` removes the previous one.
pub fn listen() -> Result<Receiver<Press>, String> {
    start();
    if let Some(error) = lock(&ERROR).clone() {
        return Err(error);
    }
    let (sender, receiver) = smol::channel::bounded(1);
    *lock(&WAITING) = Some(sender);
    Ok(receiver)
}

fn read() {
    let mut gilrs = match Gilrs::new() {
        Ok(gilrs) => gilrs,
        Err(gilrs::Error::NotImplemented(gilrs)) => gilrs,
        Err(error) => {
            *lock(&ERROR) = Some(prep::tr!(
                "não abriu o leitor de controles: {error}",
                "could not open the controller reader: {error}"
            ));
            return;
        }
    };
    loop {
        let Some(event) = gilrs.next_event_blocking(None) else {
            continue;
        };
        let EventType::ButtonPressed(button, _) = event.event else {
            continue;
        };
        let press = sdl_button(button).map_or(Press::Unknown, Press::Input);
        if let Some(sender) = lock(&WAITING).take() {
            let _ = sender.try_send(press);
        }
    }
}

/// `gilrs` button → SDL name. `gilrs` reads the same mapping database
/// as SDL (`gamecontrollerdb`) and gives its own names: `South` is `a`,
/// `LeftTrigger` is the shoulder (`leftshoulder`) and `LeftTrigger2` is the trigger
/// (`lefttrigger`). `C` and `Z` do not exist in SDL.
pub fn sdl_button(button: Button) -> Option<&'static str> {
    Some(match button {
        Button::South => "a",
        Button::East => "b",
        Button::West => "x",
        Button::North => "y",
        Button::LeftTrigger => "leftshoulder",
        Button::RightTrigger => "rightshoulder",
        Button::LeftTrigger2 => "lefttrigger",
        Button::RightTrigger2 => "righttrigger",
        Button::Select => "back",
        Button::Start => "start",
        Button::Mode => "guide",
        Button::LeftThumb => "leftstick",
        Button::RightThumb => "rightstick",
        Button::DPadUp => "dpup",
        Button::DPadDown => "dpdown",
        Button::DPadLeft => "dpleft",
        Button::DPadRight => "dpright",
        Button::C | Button::Z | Button::Unknown => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gilrs_names_become_sdl_names() {
        assert_eq!(sdl_button(Button::South), Some("a"));
        assert_eq!(sdl_button(Button::East), Some("b"));
        assert_eq!(sdl_button(Button::West), Some("x"));
        assert_eq!(sdl_button(Button::North), Some("y"));
        assert_eq!(sdl_button(Button::LeftTrigger), Some("leftshoulder"));
        assert_eq!(sdl_button(Button::LeftTrigger2), Some("lefttrigger"));
        assert_eq!(sdl_button(Button::RightTrigger2), Some("righttrigger"));
        assert_eq!(sdl_button(Button::Select), Some("back"));
        assert_eq!(sdl_button(Button::DPadUp), Some("dpup"));
        assert_eq!(sdl_button(Button::Unknown), None);
        assert_eq!(sdl_button(Button::C), None);
    }

    #[test]
    fn every_default_pad_input_comes_from_gilrs() {
        let all = [
            Button::South,
            Button::East,
            Button::North,
            Button::West,
            Button::LeftTrigger,
            Button::LeftTrigger2,
            Button::RightTrigger,
            Button::RightTrigger2,
            Button::Select,
            Button::Start,
            Button::Mode,
            Button::LeftThumb,
            Button::RightThumb,
            Button::DPadUp,
            Button::DPadDown,
            Button::DPadLeft,
            Button::DPadRight,
        ];
        let names: Vec<_> = all.into_iter().filter_map(sdl_button).collect();
        for (_, _, pad, alt) in crate::settings::BUTTONS {
            for pad in [pad, alt].into_iter().filter(|name| !name.is_empty()) {
                assert!(names.contains(&pad), "{pad}");
            }
        }
    }
}
