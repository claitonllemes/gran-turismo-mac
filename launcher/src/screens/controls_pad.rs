//! O controle na tela Controles, lido pelo `gilrs` numa thread própria.
//!
//! O `gilrs` no macOS abre uma thread com o IOHIDManager que nunca termina,
//! então há um só leitor, aberto na primeira vez que a tela abre. Ele só
//! repassa o botão quando alguém espera por um ([`listen`]).

use std::sync::{Mutex, MutexGuard, OnceLock};
use std::thread;

use gilrs::{Button, EventType, Gilrs};
use smol::channel::{Receiver, Sender};

/// Um botão apertado no controle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    /// O nome do SDL da entrada (`a`, `leftshoulder`, `dpup`…).
    Input(&'static str),
    /// Um botão que o `gilrs` não conhece ou que não tem nome no SDL.
    Unknown,
}

/// Quem espera o próximo botão.
static WAITING: Mutex<Option<Sender<Press>>> = Mutex::new(None);
/// Por que o leitor não abriu.
static ERROR: Mutex<Option<String>> = Mutex::new(None);
static STARTED: OnceLock<()> = OnceLock::new();

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Abre o leitor, uma vez só. Abrir antes de capturar deixa o `gilrs` ver
/// os controles já ligados.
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

/// O próximo botão apertado em qualquer controle chega pelo canal. Um
/// `listen` novo tira o anterior.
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

/// Botão do `gilrs` → nome do SDL. O `gilrs` lê o mesmo banco de mapeamentos
/// do SDL (`gamecontrollerdb`) e dá nomes próprios: `South` é o `a`,
/// `LeftTrigger` é o ombro (`leftshoulder`) e `LeftTrigger2` é o gatilho
/// (`lefttrigger`). `C` e `Z` não existem no SDL.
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
        for (_, _, pad) in crate::settings::BUTTONS {
            assert!(names.contains(&pad), "{pad}");
        }
    }
}
