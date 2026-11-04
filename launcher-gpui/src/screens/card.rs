//! A tela Memory card (#41). Ainda não portada: só o aviso.
//!
//! O estado da tela fica em [`State`], guardado em `Launcher::card`.

use gpui::{AnyElement, Context, Window};

use crate::app::Launcher;
use crate::theme::Palette;
use crate::ui;

/// O estado próprio da tela.
#[derive(Default)]
pub struct State {}

/// Chamado quando a aba abre.
pub fn on_enter(_this: &mut Launcher, _cx: &mut Context<Launcher>) {}

/// Chamado quando o jogo fecha: o jogo pode ter gravado no card.
pub fn on_game_exit(_this: &mut Launcher, _cx: &mut Context<Launcher>) {}

pub fn render(
    _this: &mut Launcher,
    p: &Palette,
    _window: &mut Window,
    _cx: &mut Context<Launcher>,
) -> Vec<AnyElement> {
    vec![ui::any(ui::card(
        p,
        "Memory card",
        vec![ui::any(ui::muted(
            p,
            "Esta tela ainda não foi portada para o GPUI (#41).",
        ))],
    ))]
}
