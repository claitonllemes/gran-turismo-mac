//! The Controls screen (#40, #218): the controller is a photo with a mark on each of its
//! buttons, showing which PS2 button that one presses; clicking a mark picks another. The keyboard
//! is a folded table below, one key per PS2 button. `gt4-run --controls` reads the SDL names.
//!
//! The photo is the Xbox One controller; [`XBOX_ONE`] holds where each button sits in it, in the
//! photo's own pixels, so another controller is another photo and another table. The screen shows
//! one controller input per PS2 button at most twice (#167): a PS2 button takes the first free of
//! the two controller columns of the settings.
//!
//! The screen's state is in [`State`], kept in `Launcher::controls`.

use std::time::Duration;

use gpui::FontWeight;
use gpui::{
    AnyElement, Context, Div, ElementId, FocusHandle, InteractiveElement, KeyDownEvent, Modifiers,
    ModifiersChangedEvent, ObjectFit, ParentElement, SharedString, Styled, StyledImage, Window,
    div, img, prelude::FluentBuilder, px,
};
use gpui_component::button::Button;
use gpui_component::menu::{DropdownMenu, PopupMenuItem};

use prep::i18n::t;
use prep::tr;

use super::controls_keys::{self as keys, key_label};
use super::controls_pad::{self as pad, Press};
use crate::app::Launcher;
use crate::art::Icon;
use crate::settings::{BUTTONS, Controls};
use crate::state::Backend;
use crate::theme::{Palette, Tone};
use crate::ui::{self, any};

/// The PS2 buttons in the order of [`BUTTONS`](crate::settings::BUTTONS): the id, the label in
/// Portuguese and in English, and the short form a mark on the controller shows.
const PS2_BUTTONS: [(&str, &str, &str, &str); 16] = [
    ("up", "Direcional ↑", "D-pad ↑", "↑"),
    ("down", "Direcional ↓", "D-pad ↓", "↓"),
    ("left", "Direcional ←", "D-pad ←", "←"),
    ("right", "Direcional →", "D-pad →", "→"),
    ("cross", "✕ Cross", "✕ Cross", "✕"),
    ("circle", "○ Circle", "○ Circle", "○"),
    ("square", "□ Square", "□ Square", "□"),
    ("triangle", "△ Triangle", "△ Triangle", "△"),
    ("l1", "L1", "L1", "L1"),
    ("r1", "R1", "R1", "R1"),
    ("l2", "L2", "L2", "L2"),
    ("r2", "R2", "R2", "R2"),
    ("l3", "L3", "L3", "L3"),
    ("r3", "R3", "R3", "R3"),
    ("start", "Start", "Start", "Start"),
    ("select", "Select", "Select", "Select"),
];

/// One button of a controller: its SDL name, its name in Portuguese and in English, and where
/// its mark sits, in the photo's own pixels.
struct Input {
    sdl: &'static str,
    pt: &'static str,
    en: &'static str,
    x: f32,
    y: f32,
}

const fn input(sdl: &'static str, pt: &'static str, en: &'static str, x: f32, y: f32) -> Input {
    Input { sdl, pt, en, x, y }
}

/// The Xbox One controller's buttons on `assets/xbox-one.webp` (1500 x 1048). The triggers sit
/// behind the bumpers, so their marks float just above the photo's top edge.
static XBOX_ONE: [Input; 18] = [
    input("lefttrigger", "LT (gatilho)", "LT (trigger)", 345., -14.),
    input("righttrigger", "RT (gatilho)", "RT (trigger)", 1160., -14.),
    input("leftshoulder", "LB", "LB", 345., 70.),
    input("rightshoulder", "RB", "RB", 1160., 68.),
    input("guide", "Xbox", "Xbox", 748., 118.),
    input("back", "Ver (View)", "View", 640., 288.),
    input("start", "Menu", "Menu", 860., 288.),
    input("misc1", "Compartilhar (Share)", "Share", 748., 372.),
    input(
        "leftstick",
        "Analógico esquerdo (L3)",
        "Left stick (L3)",
        370.,
        292.,
    ),
    input(
        "rightstick",
        "Analógico direito (R3)",
        "Right stick (R3)",
        945.,
        512.,
    ),
    input("dpup", "Direcional ↑", "D-pad ↑", 552., 472.),
    input("dpdown", "Direcional ↓", "D-pad ↓", 552., 600.),
    input("dpleft", "Direcional ←", "D-pad ←", 487., 536.),
    input("dpright", "Direcional →", "D-pad →", 617., 536.),
    input("y", "Y", "Y", 1140., 187.),
    input("x", "X", "X", 1034., 288.),
    input("b", "B", "B", 1243., 298.),
    input("a", "A", "A", 1140., 392.),
];

/// The photo's size in pixels.
const PHOTO: (f32, f32) = (1500., 1048.);
/// The photo's width on screen, in points: 2.3x of detail in the file at Retina.
const PHOTO_W: f32 = 640.;
/// Room above the photo for the triggers' marks.
const TOP: f32 = 24.;
/// A mark's size.
const MARK_W: f32 = 42.;
const MARK_H: f32 = 22.;

/// The PS2 column's width in the keyboard table.
const LABEL_W: f32 = 140.;

/// How long the screen waits for a controller button.
const PAD_WAIT: Duration = Duration::from_secs(10);

/// The screen's own state.
#[derive(Default)]
pub struct State {
    /// The screen's focus: keys only reach the focused element.
    focus: Option<FocusHandle>,
    /// The PS2 button whose key the screen is waiting for.
    capturing: Option<&'static str>,
    /// Waiting for a button on the controller, to say which one it is.
    detecting: bool,
    /// The controller button that was just pressed: its mark is outlined.
    selected: Option<&'static str>,
    /// Grows with each capture; the controller wait checks it before it answers.
    generation: u64,
    /// The modifiers in the last event, to know which one went down.
    modifiers: Modifiers,
    /// The blue banner: how to capture, or "X moved from Y".
    note: Option<SharedString>,
}

impl State {
    fn stop(&mut self, note: Option<SharedString>) {
        self.capturing = None;
        self.detecting = false;
        self.selected = None;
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

fn ps2_label(button: &str) -> &'static str {
    PS2_BUTTONS
        .iter()
        .find(|(id, ..)| *id == button)
        .map_or("", |&(_, pt, en, _)| t(pt, en))
}

fn ps2_short(button: &str) -> &'static str {
    PS2_BUTTONS
        .iter()
        .find(|(id, ..)| *id == button)
        .map_or("", |&(.., short)| short)
}

fn input_label(input: &Input) -> &'static str {
    t(input.pt, input.en)
}

/// The PS2 button a controller input presses, in either controller column.
fn owner(controls: &Controls, input: &str) -> Option<&'static str> {
    BUTTONS.iter().map(|&(id, ..)| id).find(|id| {
        [&controls.pad, &controls.pad_alt].iter().any(|column| {
            column
                .get(*id)
                .is_some_and(|name| name.eq_ignore_ascii_case(input))
        })
    })
}

fn taken(column: &std::collections::BTreeMap<String, String>, button: &str) -> bool {
    column.get(button).is_some_and(|name| !name.is_empty())
}

/// Puts a controller input on a PS2 button, or on none (`None`). The input leaves the button it
/// was on; the new button takes it in its first free controller column, and when both are
/// taken the second column's input is replaced and returned.
fn assign_input(controls: &mut Controls, input: &str, button: Option<&str>) -> Option<String> {
    for column in [&mut controls.pad, &mut controls.pad_alt] {
        column.retain(|_, name| !name.eq_ignore_ascii_case(input));
    }
    let button = button?;
    if !taken(&controls.pad, button) {
        controls.pad.insert(button.to_string(), input.to_string());
        None
    } else if !taken(&controls.pad_alt, button) {
        controls
            .pad_alt
            .insert(button.to_string(), input.to_string());
        None
    } else {
        controls
            .pad_alt
            .insert(button.to_string(), input.to_string())
    }
}

/// Binds a PS2 button to a key, or removes it (`None`). The same key is taken off another button.
fn bind_key(
    this: &mut Launcher,
    button: &'static str,
    name: Option<String>,
    cx: &mut Context<Launcher>,
) {
    this.controls.stop(None);
    let mut settings = this.backend.settings.clone();
    let keys = &mut settings.controls.keys;
    match name.filter(|name| !name.is_empty()) {
        Some(name) => {
            let others: Vec<String> = keys
                .iter()
                .filter(|(other, current)| *other != button && current.eq_ignore_ascii_case(&name))
                .map(|(other, _)| other.clone())
                .collect();
            for other in others {
                keys.remove(&other);
                let shown = key_label(Some(&name));
                this.controls.note = Some(
                    tr!(
                        "{shown} saiu de {}.",
                        "{shown} was removed from {}.",
                        ps2_label(&other)
                    )
                    .into(),
                );
            }
            keys.insert(button.to_string(), name);
        }
        None => {
            keys.remove(button);
        }
    }
    let result = this.backend.save_settings(settings);
    this.attempt(result, cx);
}

/// Puts a controller button on a PS2 button, or on none.
fn assign(
    this: &mut Launcher,
    input: &'static Input,
    button: Option<&'static str>,
    cx: &mut Context<Launcher>,
) {
    this.controls.stop(None);
    let mut settings = this.backend.settings.clone();
    let replaced = assign_input(&mut settings.controls, input.sdl, button);
    if let (Some(replaced), Some(button)) = (replaced, button) {
        let shown = XBOX_ONE
            .iter()
            .find(|other| other.sdl.eq_ignore_ascii_case(&replaced))
            .map_or(replaced.clone(), |other| input_label(other).to_string());
        let target = ps2_label(button);
        this.controls.note = Some(
            tr!(
                "{shown} saiu de {target}, que já tinha dois botões do controle.",
                "{shown} was removed from {target}, which already had two controller buttons."
            )
            .into(),
        );
    }
    let result = this.backend.save_settings(settings);
    this.attempt(result, cx);
}

/// Removes a controller input that is not on the photo (one set by hand in `launcher.json`).
fn unassign_name(this: &mut Launcher, name: String, cx: &mut Context<Launcher>) {
    this.controls.stop(None);
    let mut settings = this.backend.settings.clone();
    assign_input(&mut settings.controls, &name, None);
    let result = this.backend.save_settings(settings);
    this.attempt(result, cx);
}

fn waiting(this: &Launcher, button: &'static str) -> bool {
    this.controls.capturing == Some(button)
}

/// Clicking the key waits for a key; clicking again gives up.
fn capture_key(
    this: &mut Launcher,
    button: &'static str,
    window: &mut Window,
    cx: &mut Context<Launcher>,
) {
    if waiting(this, button) {
        this.controls.stop(None);
    } else {
        this.controls.stop(Some(
            t(
                "Esc cancela. F11 fica para a tela cheia.",
                "Esc cancels. F11 is kept for fullscreen.",
            )
            .into(),
        ));
        this.controls.capturing = Some(button);
        if let Some(focus) = &this.controls.focus {
            focus.focus(window, cx);
        }
    }
    cx.notify();
}

/// Waits for a button on the controller for up to [`PAD_WAIT`] and outlines its mark, so the
/// player finds out which button of an unfamiliar controller is which.
fn detect(this: &mut Launcher, cx: &mut Context<Launcher>) {
    if this.controls.detecting {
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
    this.controls.detecting = true;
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
            let found = match press {
                Some(Press::Input(name)) => XBOX_ONE.iter().find(|input| input.sdl == name),
                _ => None,
            };
            match (press, found) {
                (_, Some(input)) => {
                    let name = input_label(input);
                    this.controls.stop(Some(
                        tr!(
                            "Esse é o {name}. Clique na marca dele para escolher o botão do PS2.",
                            "That is {name}. Click its mark to choose the PS2 button."
                        )
                        .into(),
                    ));
                    this.controls.selected = Some(input.sdl);
                }
                (Some(_), None) => this.controls.stop(Some(
                    t(
                        "Esse botão do controle não está no desenho.",
                        "That controller button is not on the drawing.",
                    )
                    .into(),
                )),
                (None, None) => this.controls.stop(Some(
                    t(
                        "Nenhum botão do controle chegou.",
                        "No controller button came in.",
                    )
                    .into(),
                )),
            }
            cx.notify();
        });
    })
    .detach();
    cx.notify();
}

fn on_key_down(this: &mut Launcher, event: &KeyDownEvent, cx: &mut Context<Launcher>) {
    let Some(button) = this.controls.capturing else {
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
        Some(name) => bind_key(this, button, Some(name), cx),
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
    let Some(button) = this.controls.capturing else {
        return;
    };
    let Some(modifier) = keys::pressed_modifier(before, event.modifiers) else {
        return;
    };
    match keys::modifier_name(modifier, keys::device_flags()) {
        Some(name) => bind_key(this, button, Some(name.into()), cx),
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

/// Small button of the keyboard table, with the font set the way `ui::button` does it.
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

/// Where a mark's top left corner sits in the diagram, in points: its centre is the button's
/// place in the photo.
fn mark_corner(input: &Input) -> (f32, f32) {
    let scale = PHOTO_W / PHOTO.0;
    (
        input.x * scale - MARK_W / 2.,
        TOP + input.y * scale - MARK_H / 2.,
    )
}

/// One controller button's mark over the photo: the PS2 button it presses, and a menu to pick
/// another.
fn mark(
    p: &Palette,
    controls: &Controls,
    selected: bool,
    input: &'static Input,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let current = owner(controls, input.sdl);
    let (left, top) = mark_corner(input);
    let text = current.map_or("—", ps2_short);
    let name = input_label(input);
    let target = current.map_or(t("nenhum", "none"), ps2_label);
    let entity = cx.entity();
    let button = Button::new(SharedString::from(format!("pad-{}", input.sdl)))
        .accessibility_label(tr!("{name}: {target}", "{name}: {target}"))
        .rounded(px(999.))
        .h(px(MARK_H))
        .w_full()
        .px(px(2.))
        .when(selected, |button| button.border_2().border_color(p.accent))
        .child(
            div()
                .text_size(px(if text.chars().count() > 3 { 10.5 } else { 12. }))
                .font_weight(FontWeight::SEMIBOLD)
                .when(current.is_none(), |mark| mark.text_color(p.muted))
                .child(text),
        )
        .tooltip(tr!("{name} → {target}", "{name} → {target}"))
        .dropdown_menu(move |menu, _, _| {
            let mut menu = menu.min_w(px(180.)).max_h(px(380.)).scrollable(true);
            let choices = std::iter::once(("", t("Nenhum", "None")))
                .chain(PS2_BUTTONS.iter().map(|&(id, pt, en, _)| (id, t(pt, en))));
            for (id, label) in choices {
                let entity = entity.clone();
                menu = menu.item(
                    PopupMenuItem::new(label)
                        .checked(current.unwrap_or("") == id)
                        .on_click(move |_, _, cx| {
                            entity.update(cx, |this, cx| {
                                assign(this, input, (!id.is_empty()).then_some(id), cx)
                            });
                        }),
                );
            }
            menu
        });
    // The menu's popover wraps the button in its own element, which does not take the button's
    // size: the wrapper gives the mark its place and size, and the button fills its width.
    any(div()
        .absolute()
        .left(px(left))
        .top(px(top))
        .w(px(MARK_W))
        .h(px(MARK_H))
        .flex()
        .flex_col()
        .child(button))
}

/// The controller photo with a mark on each button.
fn diagram(
    this: &Launcher,
    p: &Palette,
    controls: &Controls,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let photo_h = PHOTO_W * PHOTO.1 / PHOTO.0;
    let selected = this.controls.selected;
    let marks: Vec<AnyElement> = XBOX_ONE
        .iter()
        .map(|input| mark(p, controls, selected == Some(input.sdl), input, cx))
        .collect();
    any(div().flex().flex_row().justify_center().child(
        div()
            .relative()
            .flex_none()
            .w(px(PHOTO_W))
            .h(px(TOP + photo_h + 4.))
            .child(
                img(crate::art::xbox_one())
                    .absolute()
                    .left_0()
                    .top(px(TOP))
                    .w(px(PHOTO_W))
                    .h(px(photo_h))
                    .object_fit(ObjectFit::Contain),
            )
            .children(marks),
    ))
}

/// The controller inputs the photo does not have (one written by hand in `launcher.json`, or
/// left by an older launcher), each with the PS2 button it presses and a way to remove it.
fn strays(controls: &Controls) -> Vec<(String, &'static str)> {
    let mut found = Vec::new();
    for column in [&controls.pad, &controls.pad_alt] {
        for &(id, ..) in &BUTTONS {
            let Some(name) = column.get(id).filter(|name| !name.is_empty()) else {
                continue;
            };
            if !XBOX_ONE
                .iter()
                .any(|input| input.sdl.eq_ignore_ascii_case(name))
            {
                found.push((name.clone(), id));
            }
        }
    }
    found
}

fn keyboard_rows(
    this: &Launcher,
    p: &Palette,
    controls: &Controls,
    cx: &mut Context<Launcher>,
) -> Vec<AnyElement> {
    let mut rows: Vec<AnyElement> = vec![any(div()
        .flex()
        .flex_row()
        .child(header(p, "PS2").w(px(LABEL_W)).flex_none())
        .child(header(p, t("Teclado", "Keyboard")).flex_1().min_w_0()))];
    for &(id, pt, en, _) in &PS2_BUTTONS {
        let label = t(pt, en);
        let key = controls.keys.get(id).filter(|key| !key.is_empty());
        let waiting_key = waiting(this, id);
        let key_text = if waiting_key {
            t("Aperte uma tecla", "Press a key").to_string()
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
            .on_click(cx.listener(move |this, _, _, cx| bind_key(this, id, None, cx)))
        });
        rows.push(any(div()
            .flex()
            .flex_row()
            .child(cell(p).w(px(LABEL_W)).flex_none().child(label))
            .child(cell(p).flex_1().child(key_button).children(clear))));
    }
    rows.push(any(ui::muted(
        p,
        t(
            "As setas do teclado também movem o analógico esquerdo, que é o que o GT4 usa para virar.",
            "The arrow keys also move the left stick, which is what GT4 uses to steer.",
        ),
    )
    .text_size(px(12.))
    .mt(px(8.))));
    rows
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

    let mut items: Vec<AnyElement> = vec![any(ui::muted(
        p,
        t(
            "Cada marca mostra o botão do PS2 que aquele botão do controle aperta; clique nela \
             para escolher outro. O primeiro controle comanda o jogador 1 e um segundo vira o \
             jogador 2. O GT4 acelera com ✕ e freia com □, e RT e LT apertam ✕ e □ na medida \
             do gatilho. No câmbio manual ele sobe marcha com R2 e desce com L2, que não têm \
             botão do controle por padrão.",
            "Each mark shows the PS2 button that controller button presses; click it to pick \
             another. The first controller drives player 1 and a second one becomes player 2. \
             GT4 accelerates with ✕ and brakes with □, and RT and LT press ✕ and □ as far as the \
             trigger is pulled. With a manual gearbox it shifts up with R2 and down with L2, \
             which have no controller button by default.",
        ),
    )
    .text_size(px(12.)))];
    if let Some(note) = this.controls.note.clone() {
        items.push(any(ui::note(p, Tone::Info, note)));
    }
    items.push(diagram(this, p, &controls, cx));
    for (name, id) in strays(&controls) {
        let target = ps2_label(id);
        let remove = name.clone();
        items.push(any(ui::row()
            .child(ui::small(
                p,
                tr!(
                    "{name} não está no desenho e aperta {target}.",
                    "{name} is not on the drawing and presses {target}."
                ),
            ))
            .child(
                ui::button(
                    SharedString::from(format!("stray-{name}-{id}")),
                    t("Remover", "Remove"),
                )
                .on_click(
                    cx.listener(move |this, _, _, cx| unassign_name(this, remove.clone(), cx)),
                ),
            )));
    }
    items.push(any(ui::row()
        .child(
            ui::button(
                "controls-detect",
                if this.controls.detecting {
                    t("Aperte no controle", "Press on the controller")
                } else {
                    t("Identificar um botão", "Identify a button")
                },
            )
            .on_click(cx.listener(|this, _, _, cx| detect(this, cx))),
        )
        .child(
            ui::button("controls-reset", t("Voltar ao padrão", "Restore Defaults"))
                .on_click(cx.listener(|this, _, _, cx| reset(this, cx))),
        )));

    let keys_set = controls.keys.values().filter(|key| !key.is_empty()).count();
    let keyboard = keyboard_rows(this, p, &controls, cx);
    vec![
        any(ui::card(p, "Xbox One", items)
            .track_focus(&focus)
            .on_key_down(cx.listener(|this, event, _, cx| on_key_down(this, event, cx)))
            .on_modifiers_changed(
                cx.listener(|this, event, _, cx| on_modifiers_changed(this, event, cx)),
            )),
        super::settings::fold(
            p,
            "controls-keyboard",
            Icon::Keyboard,
            t("Teclado", "Keyboard"),
            tr!("{keys_set} teclas", "{keys_set} keys"),
            &this.controls_keyboard,
            |this| vec![&mut this.controls_keyboard],
            0,
            keyboard,
            cx,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ps2_buttons_follow_the_settings_order() {
        let ids: Vec<_> = PS2_BUTTONS.iter().map(|(id, ..)| *id).collect();
        let settings: Vec<_> = BUTTONS.iter().map(|(id, ..)| *id).collect();
        assert_eq!(ids, settings);
    }

    #[test]
    fn every_default_pad_input_has_a_mark() {
        for (_, _, input, alt) in BUTTONS {
            for input in [input, alt].into_iter().filter(|name| !name.is_empty()) {
                assert!(XBOX_ONE.iter().any(|mark| mark.sdl == input), "{input}");
            }
        }
        assert!(strays(&Controls::default()).is_empty());
    }

    #[test]
    fn every_mark_has_its_own_input_and_place() {
        for (i, a) in XBOX_ONE.iter().enumerate() {
            for b in &XBOX_ONE[i + 1..] {
                assert_ne!(a.sdl, b.sdl);
                let ((ax, ay), (bx, by)) = (mark_corner(a), mark_corner(b));
                let apart = (ax - bx).abs() >= MARK_W || (ay - by).abs() >= MARK_H;
                assert!(apart, "{} and {} overlap", a.sdl, b.sdl);
            }
        }
    }

    #[test]
    fn marks_stay_inside_the_diagram() {
        let height = TOP + PHOTO_W * PHOTO.1 / PHOTO.0;
        for mark in &XBOX_ONE {
            let (x, y) = mark_corner(mark);
            assert!(x >= 0. && x + MARK_W <= PHOTO_W, "{} sideways", mark.sdl);
            assert!(y >= 0. && y + MARK_H <= height, "{} vertically", mark.sdl);
        }
    }

    #[test]
    fn an_input_moves_between_buttons() {
        let mut controls = Controls::default();
        // A is on Cross by default; moving it to Circle takes it off Cross.
        assert_eq!(owner(&controls, "a"), Some("cross"));
        assert_eq!(assign_input(&mut controls, "a", Some("circle")), None);
        assert_eq!(owner(&controls, "a"), Some("circle"));
        // Circle had B in the first column, so A took the second.
        assert_eq!(controls.pad["circle"], "b");
        assert_eq!(controls.pad_alt["circle"], "a");
        // Cross keeps the trigger it had in the second column.
        assert_eq!(owner(&controls, "righttrigger"), Some("cross"));
    }

    #[test]
    fn a_third_input_replaces_the_second() {
        let mut controls = Controls::default();
        assert_eq!(
            assign_input(&mut controls, "x", Some("cross")),
            Some("righttrigger".into())
        );
        assert_eq!(owner(&controls, "x"), Some("cross"));
        assert_eq!(owner(&controls, "righttrigger"), None);
        // X left Square, which still has its trigger.
        assert_eq!(owner(&controls, "lefttrigger"), Some("square"));
    }

    #[test]
    fn an_input_can_be_cleared() {
        let mut controls = Controls::default();
        assert_eq!(assign_input(&mut controls, "leftstick", None), None);
        assert_eq!(owner(&controls, "leftstick"), None);
        assert!(!controls.pad.contains_key("l3"));
    }

    #[test]
    fn strays_are_inputs_without_a_mark() {
        let mut controls = Controls::default();
        controls.pad.insert("l2".into(), "touchpad".into());
        assert_eq!(strays(&controls), vec![("touchpad".to_string(), "l2")]);
    }
}
