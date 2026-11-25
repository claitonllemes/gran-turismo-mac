//! The Controls screen (#40): each PS2 button on a key and on up to two controller
//! inputs (#167), with the SDL names that `gt4-run --controls` reads.
//!
//! The screen's state is in [`State`], kept in `Launcher::controls`.

use std::collections::BTreeMap;
use std::time::Duration;

use gpui::{
    AnyElement, Context, Div, ElementId, FocusHandle, InteractiveElement, KeyDownEvent, Modifiers,
    ModifiersChangedEvent, ParentElement, SharedString, Styled, Window, div,
    prelude::FluentBuilder, px,
};
use gpui_component::button::Button;
use gpui_component::menu::{DropdownMenu, PopupMenuItem};

use prep::i18n::t;
use prep::tr;

use super::controls_keys::{self as keys, key_label};
use super::controls_pad::{self as pad, Press};
use crate::app::Launcher;
use crate::settings::Controls;
use crate::state::Backend;
use crate::theme::{Palette, Tone};
use crate::ui::{self, any};

/// The PS2 buttons in the order of [`BUTTONS`](crate::settings::BUTTONS), with the screen label
/// in Portuguese and in English.
const PS2_BUTTONS: [(&str, &str, &str); 16] = [
    ("up", "Direcional ↑", "D-pad ↑"),
    ("down", "Direcional ↓", "D-pad ↓"),
    ("left", "Direcional ←", "D-pad ←"),
    ("right", "Direcional →", "D-pad →"),
    ("cross", "✕ Cross", "✕ Cross"),
    ("circle", "○ Circle", "○ Circle"),
    ("square", "□ Square", "□ Square"),
    ("triangle", "△ Triangle", "△ Triangle"),
    ("l1", "L1", "L1"),
    ("r1", "R1", "R1"),
    ("l2", "L2", "L2"),
    ("r2", "R2", "R2"),
    ("l3", "L3", "L3"),
    ("r3", "R3", "R3"),
    ("start", "Start", "Start"),
    ("select", "Select", "Select"),
];

/// Controller inputs: SDL name and Xbox / PlayStation label, in Portuguese and in English.
const PAD_INPUTS: [(&str, &str, &str); 19] = [
    ("a", "A / ✕", "A / ✕"),
    ("b", "B / ○", "B / ○"),
    ("x", "X / □", "X / □"),
    ("y", "Y / △", "Y / △"),
    ("leftshoulder", "LB / L1", "LB / L1"),
    ("rightshoulder", "RB / R1", "RB / R1"),
    ("lefttrigger", "LT / L2 (gatilho)", "LT / L2 (trigger)"),
    ("righttrigger", "RT / R2 (gatilho)", "RT / R2 (trigger)"),
    ("leftstick", "Analógico esquerdo (L3)", "Left stick (L3)"),
    ("rightstick", "Analógico direito (R3)", "Right stick (R3)"),
    ("dpup", "Direcional ↑", "D-pad ↑"),
    ("dpdown", "Direcional ↓", "D-pad ↓"),
    ("dpleft", "Direcional ←", "D-pad ←"),
    ("dpright", "Direcional →", "D-pad →"),
    ("start", "Start / Options", "Start / Options"),
    ("back", "Back / Share", "Back / Share"),
    ("guide", "Guide / PS", "Guide / PS"),
    ("touchpad", "Touchpad", "Touchpad"),
    ("misc1", "Share / Capture", "Share / Capture"),
];

/// The PS2 column's width; the three input columns share the rest, so the table fits the
/// window and long names end in "…" instead of running off the card.
const LABEL_W: f32 = 112.;

/// How long the screen waits for a controller button.
const PAD_WAIT: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Key,
    Pad,
    /// The second controller column (#167).
    PadAlt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Capture {
    button: &'static str,
    kind: Kind,
}

/// The screen's own state.
#[derive(Default)]
pub struct State {
    /// The screen's focus: keys only reach the focused element.
    focus: Option<FocusHandle>,
    /// The key or controller button the screen is waiting for.
    capturing: Option<Capture>,
    /// Grows with each capture; the controller wait checks it before binding.
    generation: u64,
    /// The modifiers in the last event, to know which one went down.
    modifiers: Modifiers,
    /// The blue banner: how to capture, or "X moved from Y".
    note: Option<SharedString>,
}

impl State {
    fn stop(&mut self, note: Option<SharedString>) {
        self.capturing = None;
        self.generation += 1;
        self.note = note;
    }
}

/// Called when the tab closes: drops a pending capture.
pub fn on_leave(this: &mut Launcher) {
    this.controls.stop(None);
}

/// Called when the tab opens.
pub fn on_enter(this: &mut Launcher, _cx: &mut Context<Launcher>) {
    this.controls.stop(None);
    pad::start();
}

fn ps2_label(button: &str) -> &str {
    PS2_BUTTONS
        .iter()
        .find(|(id, ..)| *id == button)
        .map_or(button, |&(_, pt, en)| t(pt, en))
}

fn pad_label(input: &str) -> &str {
    PAD_INPUTS
        .iter()
        .find(|(sdl, ..)| sdl.eq_ignore_ascii_case(input))
        .map_or(input, |&(_, pt, en)| t(pt, en))
}

/// Binds a PS2 button to a key or input, or removes it (`None`).
/// The same key or input is taken off another button.
fn bind(
    this: &mut Launcher,
    kind: Kind,
    button: &'static str,
    name: Option<String>,
    cx: &mut Context<Launcher>,
) {
    this.controls.stop(None);
    let mut settings = this.backend.settings.clone();
    let controls = &mut settings.controls;
    match name.filter(|name| !name.is_empty()) {
        Some(name) => {
            // A controller input is in one place only, across both columns.
            let columns: &[Kind] = match kind {
                Kind::Key => &[Kind::Key],
                Kind::Pad | Kind::PadAlt => &[Kind::Pad, Kind::PadAlt],
            };
            for &column in columns {
                let map = column_map(controls, column);
                let others: Vec<String> = map
                    .iter()
                    .filter(|(other, current)| {
                        (*other != button || column != kind) && current.eq_ignore_ascii_case(&name)
                    })
                    .map(|(other, _)| other.clone())
                    .collect();
                for other in others {
                    map.remove(&other);
                    if other == button {
                        continue;
                    }
                    let shown = match kind {
                        Kind::Key => key_label(Some(&name)),
                        Kind::Pad | Kind::PadAlt => pad_label(&name).to_string(),
                    };
                    this.controls.note = Some(
                        tr!(
                            "{shown} saiu de {}.",
                            "{shown} was removed from {}.",
                            ps2_label(&other)
                        )
                        .into(),
                    );
                }
            }
            column_map(controls, kind).insert(button.to_string(), name);
        }
        None => {
            column_map(controls, kind).remove(button);
        }
    }
    let result = this.backend.save_settings(settings);
    this.attempt(result, cx);
}

fn column_map(controls: &mut Controls, kind: Kind) -> &mut BTreeMap<String, String> {
    match kind {
        Kind::Key => &mut controls.keys,
        Kind::Pad => &mut controls.pad,
        Kind::PadAlt => &mut controls.pad_alt,
    }
}

fn waiting(this: &Launcher, button: &'static str, kind: Kind) -> bool {
    this.controls.capturing == Some(Capture { button, kind })
}

/// Clicking the key waits for a key; clicking again gives up.
fn capture_key(
    this: &mut Launcher,
    button: &'static str,
    window: &mut Window,
    cx: &mut Context<Launcher>,
) {
    if waiting(this, button, Kind::Key) {
        this.controls.stop(None);
    } else {
        this.controls.stop(Some(
            t(
                "Esc cancela. F11 fica para a tela cheia.",
                "Esc cancels. F11 is kept for fullscreen.",
            )
            .into(),
        ));
        this.controls.capturing = Some(Capture {
            button,
            kind: Kind::Key,
        });
        if let Some(focus) = &this.controls.focus {
            focus.focus(window, cx);
        }
    }
    cx.notify();
}

/// Waits for a controller button for up to [`PAD_WAIT`], for either controller column.
fn capture_pad(this: &mut Launcher, button: &'static str, kind: Kind, cx: &mut Context<Launcher>) {
    if waiting(this, button, kind) {
        this.controls.stop(None);
        return cx.notify();
    }
    let receiver = match pad::listen() {
        Ok(receiver) => receiver,
        Err(error) => {
            this.controls.stop(Some(error.into()));
            return cx.notify();
        }
    };
    this.controls.stop(Some(
        t(
            "Aperte um botão no controle.",
            "Press a button on the controller.",
        )
        .into(),
    ));
    this.controls.capturing = Some(Capture { button, kind });
    let generation = this.controls.generation;
    let timer = cx.background_executor().timer(PAD_WAIT);
    cx.spawn(async move |this, cx| {
        let press = smol::future::or(async { receiver.recv().await.ok() }, async {
            timer.await;
            None
        })
        .await;
        let _ = this.update(cx, |this, cx| {
            if this.controls.generation != generation {
                return;
            }
            match press {
                Some(Press::Input(name)) => bind(this, kind, button, Some(name.into()), cx),
                Some(Press::Unknown) => {
                    this.controls.stop(Some(
                        t(
                            "Esse botão do controle não tem nome no SDL. Escolha na lista.",
                            "That controller button has no SDL name. Pick it from the list.",
                        )
                        .into(),
                    ));
                    cx.notify();
                }
                None => {
                    this.controls.stop(Some(
                        t(
                            "Nenhum botão do controle chegou. Escolha na lista.",
                            "No controller button came in. Pick it from the list.",
                        )
                        .into(),
                    ));
                    cx.notify();
                }
            }
        });
    })
    .detach();
    cx.notify();
}

fn key_capture(this: &Launcher) -> Option<&'static str> {
    this.controls
        .capturing
        .filter(|capture| capture.kind == Kind::Key)
        .map(|capture| capture.button)
}

fn on_key_down(this: &mut Launcher, event: &KeyDownEvent, cx: &mut Context<Launcher>) {
    let Some(button) = key_capture(this) else {
        return;
    };
    cx.stop_propagation();
    if event.is_held {
        return;
    }
    let key = event.keystroke.key.as_str();
    if key == "escape" {
        this.controls.stop(None);
        return cx.notify();
    }
    match keys::sdl_key(key) {
        Some(name) => bind(this, Kind::Key, button, Some(name), cx),
        None => {
            this.controls.note = Some(
                tr!(
                    "A tecla {key} não pode ser usada. Escolha outra.",
                    "The {key} key cannot be used. Choose another."
                )
                .into(),
            );
            cx.notify();
        }
    }
}

/// Shift, Control, Option and Command alone do not generate `KeyDownEvent`.
fn on_modifiers_changed(
    this: &mut Launcher,
    event: &ModifiersChangedEvent,
    cx: &mut Context<Launcher>,
) {
    let before = std::mem::replace(&mut this.controls.modifiers, event.modifiers);
    let Some(button) = key_capture(this) else {
        return;
    };
    let Some(modifier) = keys::pressed_modifier(before, event.modifiers) else {
        return;
    };
    match keys::modifier_name(modifier, keys::device_flags()) {
        Some(name) => bind(this, Kind::Key, button, Some(name.into()), cx),
        None => {
            this.controls.note = Some(
                t(
                    "A tecla fn não pode ser usada. Escolha outra.",
                    "The fn key cannot be used. Choose another.",
                )
                .into(),
            );
            cx.notify();
        }
    }
}

fn reset(this: &mut Launcher, cx: &mut Context<Launcher>) {
    this.controls.stop(None);
    let mut settings = this.backend.settings.clone();
    settings.controls = Backend::default_controls();
    let result = this.backend.save_settings(settings);
    this.attempt(result, cx);
}

/// Small button of the table, with the font set the way `ui::button` does it.
fn cell_button(
    id: impl Into<ElementId>,
    label: Div,
    accessible: impl Into<SharedString>,
) -> Button {
    Button::new(id)
        .accessibility_label(accessible.into())
        .rounded(px(8.))
        .h(px(30.))
        .px(px(10.))
        .child(label)
}

fn cell(p: &Palette) -> Div {
    div()
        .min_w_0()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.))
        .py(px(4.))
        .px(px(6.))
        .border_t_1()
        .border_color(p.line)
}

fn header(p: &Palette, text: &'static str) -> Div {
    ui::small(p, text).px(px(6.)).py(px(4.))
}

/// One controller column's cell: the input's menu and the button that waits for a press.
fn pad_cell(
    this: &Launcher,
    p: &Palette,
    column: &BTreeMap<String, String>,
    kind: Kind,
    id: &'static str,
    label: &'static str,
    cx: &mut Context<Launcher>,
) -> Div {
    let input = column.get(id).cloned().unwrap_or_default();
    let waiting_pad = waiting(this, id, kind);
    let suffix = match kind {
        Kind::PadAlt => "-alt",
        _ => "",
    };
    let pad_text = if input.is_empty() {
        "—"
    } else {
        pad_label(&input)
    };
    let menu_entity = cx.entity();
    let current = input.clone();
    let pad_menu = cell_button(
        SharedString::from(format!("pad{suffix}-{id}")),
        div()
            .min_w_0()
            .truncate()
            .text_size(px(13.))
            .child(pad_text.to_string()),
        tr!(
            "Controle de {label}: {pad_text}",
            "Controller for {label}: {pad_text}"
        ),
    )
    .w_full()
    .dropdown_caret(true)
    .dropdown_menu(move |menu, _, _| {
        let mut menu = menu.min_w(px(220.)).max_h(px(380.)).scrollable(true);
        let choices = std::iter::once(("", "—"))
            .chain(PAD_INPUTS.iter().map(|&(sdl, pt, en)| (sdl, t(pt, en))));
        for (sdl, name) in choices {
            let entity = menu_entity.clone();
            menu = menu.item(
                PopupMenuItem::new(name)
                    .checked(current.eq_ignore_ascii_case(sdl))
                    .on_click(move |_, _, cx| {
                        entity.update(cx, |this, cx| {
                            bind(this, kind, id, Some(sdl.to_string()), cx)
                        });
                    }),
            );
        }
        menu
    });
    let pad_wait = cell_button(
        SharedString::from(format!("pad{suffix}-wait-{id}")),
        div()
            .text_size(px(14.))
            .child(if waiting_pad { "…" } else { "🎮" }),
        tr!(
            "Apertar no controle para {label}",
            "Press on the controller for {label}"
        ),
    )
    .tooltip(t("Apertar no controle", "Press on Controller"))
    .when(waiting_pad, |button| {
        button.border_1().border_color(p.accent)
    })
    .on_click(cx.listener(move |this, _, _, cx| capture_pad(this, id, kind, cx)));
    // The menu's popover wraps the button in its own element, which does not take the button's
    // flex style: this column stretches it to the cell's free width.
    cell(p)
        .flex_1()
        .child(div().flex().flex_col().flex_1().min_w_0().child(pad_menu))
        .child(pad_wait)
}

pub fn render(
    this: &mut Launcher,
    p: &Palette,
    _window: &mut Window,
    cx: &mut Context<Launcher>,
) -> Vec<AnyElement> {
    let focus = this
        .controls
        .focus
        .get_or_insert_with(|| cx.focus_handle())
        .clone();
    let controls = this.backend.settings.controls.clone();

    let mut rows: Vec<AnyElement> = vec![any(div()
        .flex()
        .flex_row()
        .child(header(p, "PS2").w(px(LABEL_W)).flex_none())
        .child(header(p, t("Teclado", "Keyboard")).flex_1().min_w_0())
        .child(header(p, t("Controle", "Controller")).flex_1().min_w_0())
        .child(
            header(p, t("Controle (outro)", "Controller (other)"))
                .flex_1()
                .min_w_0(),
        ))];
    for (id, pt, en) in PS2_BUTTONS {
        let label = t(pt, en);
        let key = controls.keys.get(id).filter(|key| !key.is_empty());
        let waiting_key = waiting(this, id, Kind::Key);

        let key_text = if waiting_key {
            t("Aperte uma tecla…", "Press a key…").to_string()
        } else {
            key_label(key.map(String::as_str))
        };
        let key_button = cell_button(
            SharedString::from(format!("key-{id}")),
            div()
                .min_w_0()
                .truncate()
                .font_family(ui::MONO)
                .text_size(px(12.))
                .when(waiting_key, |text| text.text_color(p.accent_hover))
                .child(key_text.clone()),
            tr!(
                "Tecla de {label}: {key_text}",
                "Key for {label}: {key_text}"
            ),
        )
        .flex_1()
        .min_w_0()
        .when(waiting_key, |button| {
            button.border_1().border_color(p.accent)
        })
        .on_click(cx.listener(move |this, _, window, cx| capture_key(this, id, window, cx)));
        let clear = key.is_some().then(|| {
            cell_button(
                SharedString::from(format!("clear-{id}")),
                div().text_size(px(14.)).child("×"),
                tr!("Tirar a tecla de {label}", "Remove the key for {label}"),
            )
            .tooltip(t("Sem tecla", "No key"))
            .on_click(cx.listener(move |this, _, _, cx| bind(this, Kind::Key, id, None, cx)))
        });

        rows.push(any(div()
            .flex()
            .flex_row()
            .child(cell(p).w(px(LABEL_W)).flex_none().child(label))
            .child(cell(p).flex_1().child(key_button).children(clear))
            .child(pad_cell(this, p, &controls.pad, Kind::Pad, id, label, cx))
            .child(pad_cell(
                this,
                p,
                &controls.pad_alt,
                Kind::PadAlt,
                id,
                label,
                cx,
            ))));
    }

    let mut items: Vec<AnyElement> = vec![any(ui::muted(
        p,
        t(
            "O teclado e o primeiro controle comandam o jogador 1; um segundo controle vira o \
         jogador 2. O direcional no teclado também move o analógico esquerdo, que é o que o \
         GT4 usa para virar. Um botão do PS2 pode ter duas entradas do controle: RT em ✕ \
         acelera e LT em □ freia, na medida do gatilho. No câmbio manual o GT4 sobe marcha \
         com R2 e desce com L2, que não têm entrada do controle por padrão.",
            "The keyboard and the first controller drive player 1; a second controller becomes \
         player 2. The arrow keys also move the left stick, which is what GT4 uses to \
         steer. A PS2 button can have two controller inputs: RT on ✕ accelerates and LT on □ \
         brakes, as far as the trigger is pulled. With a manual gearbox GT4 shifts up with R2 \
         and down with L2, which have no controller input by default.",
        ),
    )
    .text_size(px(12.)))];
    if let Some(note) = this.controls.note.clone() {
        items.push(any(ui::note(p, Tone::Info, note)));
    }
    items.push(any(div().flex().flex_col().mt(px(8.)).children(rows)));
    items.push(any(ui::row().child(
        ui::button("controls-reset", t("Voltar ao padrão", "Restore Defaults"))
            .on_click(cx.listener(|this, _, _, cx| reset(this, cx))),
    )));

    vec![any(ui::card(p, t("Controles", "Controls"), items)
        .track_focus(&focus)
        .on_key_down(cx.listener(|this, event, _, cx| on_key_down(this, event, cx)))
        .on_modifiers_changed(cx.listener(|this, event, _, cx| {
            on_modifiers_changed(this, event, cx)
        })))]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::BUTTONS;

    #[test]
    fn ps2_buttons_follow_the_settings_order() {
        let ids: Vec<_> = PS2_BUTTONS.iter().map(|(id, ..)| *id).collect();
        let settings: Vec<_> = BUTTONS.iter().map(|(id, ..)| *id).collect();
        assert_eq!(ids, settings);
    }

    #[test]
    fn default_pad_inputs_are_in_the_list() {
        for (_, _, input, alt) in BUTTONS {
            for input in [input, alt].into_iter().filter(|name| !name.is_empty()) {
                assert!(PAD_INPUTS.iter().any(|(sdl, ..)| *sdl == input), "{input}");
            }
        }
        assert_eq!(pad_label("leftshoulder"), "LB / L1");
        assert_eq!(pad_label("paddle1"), "paddle1");
    }
}
