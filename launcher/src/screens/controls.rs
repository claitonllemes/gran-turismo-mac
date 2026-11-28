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
    canvas, div, img, prelude::FluentBuilder, px,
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

/// How a controller button's label is placed and how its line runs to the button, in points of
/// the photo as drawn (its top left is 0, 0; labels sit outside it).
#[derive(Clone, Copy)]
enum Route {
    /// In the left column, the line running sideways at the label's height: the button's own
    /// when `None`, or `Some` height when neighbours' labels would touch.
    Left(Option<f32>),
    /// The same in the right column.
    Right(Option<f32>),
    /// Above the photo: the line goes up from the button to `bend`, sideways to under the
    /// label centred on `cx` and up into it; straight up when `cx` is `None`.
    Up { cx: Option<f32>, bend: f32 },
    /// Below the grips, in the photo's empty middle: straight down.
    Down,
}

/// One button of a controller: its SDL name, its name in Portuguese and in English, the short
/// tag its label starts with, where it sits in the photo's pixels with its radius, and its
/// label's route.
struct Input {
    sdl: &'static str,
    pt: &'static str,
    en: &'static str,
    tag: &'static str,
    x: f32,
    y: f32,
    /// Read by the tests, which keep the lines off the other buttons.
    #[cfg_attr(not(test), allow(dead_code))]
    r: f32,
    route: Route,
}

#[allow(clippy::too_many_arguments)]
const fn input(
    sdl: &'static str,
    pt: &'static str,
    en: &'static str,
    tag: &'static str,
    x: f32,
    y: f32,
    r: f32,
    route: Route,
) -> Input {
    Input {
        sdl,
        pt,
        en,
        tag,
        x,
        y,
        r,
        route,
    }
}

/// The Xbox One controller's buttons on `assets/xbox-one.webp` (1500 x 1048). The labels stay
/// off the photo and a line runs from each to its button: sideways for most, up from the
/// buttons in the middle and the face's X, which the other face buttons would hide from the
/// side, and down from Share. The routes keep the lines apart and off the other buttons (the
/// tests check it); a label is 22 points high and the left and right ones are 24 apart or more.
static XBOX_ONE: [Input; 18] = [
    input(
        "lefttrigger",
        "LT (gatilho)",
        "LT (trigger)",
        "LT",
        400.,
        8.,
        6.,
        Route::Left(None),
    ),
    input(
        "leftshoulder",
        "LB",
        "LB",
        "LB",
        320.,
        97.,
        30.,
        Route::Left(None),
    ),
    input(
        "leftstick",
        "Analógico esquerdo (L3)",
        "Left stick (L3)",
        "LS",
        370.,
        292.,
        105.,
        Route::Left(None),
    ),
    input(
        "dpup",
        "Direcional ↑",
        "D-pad ↑",
        "D↑",
        552.,
        470.,
        38.,
        Route::Left(Some(118.)),
    ),
    input(
        "dpleft",
        "Direcional ←",
        "D-pad ←",
        "D←",
        487.,
        535.,
        38.,
        Route::Left(None),
    ),
    input(
        "dpdown",
        "Direcional ↓",
        "D-pad ↓",
        "D↓",
        552.,
        600.,
        38.,
        Route::Left(Some(167.)),
    ),
    input(
        "dpright",
        "Direcional →",
        "D-pad →",
        "D→",
        617.,
        535.,
        38.,
        Route::Left(Some(191.)),
    ),
    input(
        "back",
        "Ver (View)",
        "View",
        "View",
        640.,
        288.,
        28.,
        Route::Up {
            cx: Some(69.5),
            bend: -16.,
        },
    ),
    input(
        "guide",
        "Xbox",
        "Xbox",
        "Xbox",
        748.,
        118.,
        45.,
        Route::Up { cx: None, bend: 0. },
    ),
    input(
        "start",
        "Menu",
        "Menu",
        "Menu",
        860.,
        288.,
        28.,
        Route::Up {
            cx: Some(329.5),
            bend: -16.,
        },
    ),
    input(
        "x",
        "X",
        "X",
        "X",
        1034.,
        288.,
        52.,
        Route::Up {
            cx: Some(459.5),
            bend: -8.,
        },
    ),
    input(
        "misc1",
        "Compartilhar (Share)",
        "Share",
        "Share",
        748.,
        372.,
        28.,
        Route::Down,
    ),
    input(
        "righttrigger",
        "RT (gatilho)",
        "RT (trigger)",
        "RT",
        1110.,
        12.,
        6.,
        Route::Right(Some(6.)),
    ),
    input(
        "rightshoulder",
        "RB",
        "RB",
        "RB",
        1190.,
        88.,
        30.,
        Route::Right(Some(30.)),
    ),
    input(
        "y",
        "Y",
        "Y",
        "Y",
        1140.,
        187.,
        52.,
        Route::Right(Some(54.)),
    ),
    input("b", "B", "B", "B", 1243., 298., 52., Route::Right(None)),
    input("a", "A", "A", "A", 1140., 392., 52., Route::Right(None)),
    input(
        "rightstick",
        "Analógico direito (R3)",
        "Right stick (R3)",
        "RS",
        945.,
        512.,
        105.,
        Route::Right(None),
    ),
];

/// The photo's size in pixels.
const PHOTO: (f32, f32) = (1500., 1048.);
/// The photo's width on screen, in points: 1.9x of detail in the file at Retina.
const PHOTO_W: f32 = 400.;
/// A label's size, and the gap between it and the photo.
const CALLOUT_W: f32 = 120.;
const CALLOUT_H: f32 = 22.;
const GAP: f32 = 28.;
/// Where the photo's top left sits in the diagram: the left column and the row of labels
/// above the photo.
const LEFT: f32 = CALLOUT_W + GAP;
const TOP: f32 = 56.;
/// The labels above the photo are centred at this height (the photo's own points) and the line
/// ends at their bottom; the one below sits in the grips' gap.
const UP_CY: f32 = -34.;
const DOWN_CY: f32 = 218.;
/// The lines are dotted: a dot of `LINE_W` points every `DASH` points. `DOT` is the dot on the
/// button.
const LINE_W: f32 = 2.;
const DASH: f32 = 5.;
const DOT: f32 = 8.;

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

/// A label and the line to its button, in the photo's points.
struct Callout {
    /// The label's centre.
    label: (f32, f32),
    /// The line from the label's edge to the button, as corners.
    path: Vec<(f32, f32)>,
    /// The button's centre.
    target: (f32, f32),
}

fn callout(input: &Input) -> Callout {
    let scale = PHOTO_W / PHOTO.0;
    let (tx, ty) = (input.x * scale, input.y * scale);
    let sideways = |edge: f32, centre_x: f32, height: Option<f32>| {
        let y = height.unwrap_or(ty);
        let mut path = vec![(edge, y), (tx, y)];
        if (y - ty).abs() > 0.5 {
            path.push((tx, ty));
        }
        ((centre_x, y), path)
    };
    let ((label, path), target) = match input.route {
        Route::Left(height) => (sideways(-GAP, -GAP - CALLOUT_W / 2., height), (tx, ty)),
        Route::Right(height) => (
            sideways(PHOTO_W + GAP, PHOTO_W + GAP + CALLOUT_W / 2., height),
            (tx, ty),
        ),
        Route::Up { cx, bend } => {
            let bottom = UP_CY + CALLOUT_H / 2.;
            match cx {
                Some(cx) => (
                    (
                        (cx, UP_CY),
                        vec![(cx, bottom), (cx, bend), (tx, bend), (tx, ty)],
                    ),
                    (tx, ty),
                ),
                None => (((tx, UP_CY), vec![(tx, bottom), (tx, ty)]), (tx, ty)),
            }
        }
        Route::Down => (
            (
                (tx, DOWN_CY),
                vec![(tx, DOWN_CY - CALLOUT_H / 2.), (tx, ty)],
            ),
            (tx, ty),
        ),
    };
    Callout {
        label,
        path,
        target,
    }
}

/// Paints the lines as dots, one quad each, in a single canvas over the photo.
fn lines(colour: gpui::Hsla, paths: Vec<Vec<(f32, f32)>>) -> AnyElement {
    any(canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            for path in &paths {
                for pair in path.windows(2) {
                    let (from, to) = (pair[0], pair[1]);
                    let length = (to.0 - from.0).abs() + (to.1 - from.1).abs();
                    let steps = (length / DASH).round().max(1.) as u32;
                    for step in 0..=steps {
                        let k = step as f32 / steps as f32;
                        let at = (from.0 + (to.0 - from.0) * k, from.1 + (to.1 - from.1) * k);
                        let origin = bounds.origin
                            + gpui::point(
                                px(at.0 + LEFT - LINE_W / 2.),
                                px(at.1 + TOP - LINE_W / 2.),
                            );
                        window.paint_quad(
                            gpui::fill(
                                gpui::Bounds::new(origin, gpui::size(px(LINE_W), px(LINE_W))),
                                colour,
                            )
                            .corner_radii(px(LINE_W / 2.)),
                        );
                    }
                }
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full())
}

/// One controller button's label, at the end of a line from the button: its tag, the PS2
/// button it presses, and a menu to pick another.
fn label(
    p: &Palette,
    controls: &Controls,
    selected: bool,
    input: &'static Input,
    callout: &Callout,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let current = owner(controls, input.sdl);
    let left = callout.label.0 - CALLOUT_W / 2. + LEFT;
    let top = callout.label.1 - CALLOUT_H / 2. + TOP;
    let text = current.map_or("—", ps2_short);
    let name = input_label(input);
    let target = current.map_or(t("nenhum", "none"), ps2_label);
    let entity = cx.entity();
    let button = Button::new(SharedString::from(format!("pad-{}", input.sdl)))
        .accessibility_label(tr!("{name}: {target}", "{name}: {target}"))
        .rounded(px(999.))
        .h(px(CALLOUT_H))
        .w_full()
        .px(px(10.))
        .when(selected, |button| button.border_2().border_color(p.accent))
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(p.muted)
                        .child(input.tag),
                )
                .child(
                    div()
                        .text_size(px(if text.chars().count() > 3 { 11. } else { 13. }))
                        .font_weight(FontWeight::SEMIBOLD)
                        .when(current.is_none(), |value| value.text_color(p.muted))
                        .child(text),
                ),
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
    // size: the wrapper gives the label its place and size, and the button fills its width.
    any(div()
        .absolute()
        .left(px(left))
        .top(px(top))
        .w(px(CALLOUT_W))
        .h(px(CALLOUT_H))
        .flex()
        .flex_col()
        .child(button))
}

/// The controller photo with a label for each button, outside it, and a line to the button.
fn diagram(
    this: &Launcher,
    p: &Palette,
    controls: &Controls,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let photo_h = PHOTO_W * PHOTO.1 / PHOTO.0;
    let selected = this.controls.selected;
    let mut paths: Vec<Vec<(f32, f32)>> = Vec::new();
    let mut dots: Vec<AnyElement> = Vec::new();
    let mut labels: Vec<AnyElement> = Vec::new();
    for input in XBOX_ONE.iter() {
        let callout = callout(input);
        let chosen = selected == Some(input.sdl);
        paths.push(callout.path.clone());
        // A white ring keeps the dot visible on the black controller.
        dots.push(any(div()
            .absolute()
            .left(px(callout.target.0 + LEFT - DOT / 2.))
            .top(px(callout.target.1 + TOP - DOT / 2.))
            .size(px(DOT))
            .rounded(px(999.))
            .border_1()
            .border_color(gpui::white())
            .bg(if chosen { p.accent } else { p.ink })));
        labels.push(label(p, controls, chosen, input, &callout, cx));
    }
    any(div().flex().flex_row().justify_center().child(
        div()
            .relative()
            .flex_none()
            .w(px(LEFT + PHOTO_W + GAP + CALLOUT_W))
            .h(px(TOP + photo_h + 4.))
            .child(
                img(crate::art::xbox_one())
                    .absolute()
                    .left(px(LEFT))
                    .top(px(TOP))
                    .w(px(PHOTO_W))
                    .h(px(photo_h))
                    .object_fit(ObjectFit::Contain),
            )
            .child(lines(p.muted, paths))
            .children(dots)
            .children(labels),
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

    let mut items: Vec<AnyElement> = Vec::new();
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
        )
        .child(super::settings::info_icon(
            p,
            "controls",
            t(
                "Cada rótulo mostra o botão do PS2 que aquele botão do controle aperta; clique \
                 nele para escolher outro. O primeiro controle comanda o jogador 1 e um segundo \
                 vira o jogador 2. O GT4 acelera com ✕ e freia com □, e RT e LT apertam ✕ e □ \
                 na medida do gatilho. No câmbio manual ele sobe marcha com R2 e desce com L2, \
                 que não têm botão do controle por padrão.",
                "Each label shows the PS2 button that controller button presses; click it to \
                 pick another. The first controller drives player 1 and a second one becomes \
                 player 2. GT4 accelerates with ✕ and brakes with □, and RT and LT press ✕ and \
                 □ as far as the trigger is pulled. With a manual gearbox it shifts up with R2 \
                 and down with L2, which have no controller button by default.",
            ),
        ))));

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
    fn every_default_pad_input_has_a_label() {
        for (_, _, input, alt) in BUTTONS {
            for input in [input, alt].into_iter().filter(|name| !name.is_empty()) {
                assert!(XBOX_ONE.iter().any(|mark| mark.sdl == input), "{input}");
            }
        }
        assert!(strays(&Controls::default()).is_empty());
    }

    /// The thin rectangle a straight piece of a line covers, grown by `grow` all round.
    fn bar(from: (f32, f32), to: (f32, f32), grow: f32) -> (f32, f32, f32, f32) {
        (
            from.0.min(to.0) - LINE_W / 2. - grow,
            from.1.min(to.1) - LINE_W / 2. - grow,
            from.0.max(to.0) + LINE_W / 2. + grow,
            from.1.max(to.1) + LINE_W / 2. + grow,
        )
    }

    fn overlap(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)) -> bool {
        a.0 < b.2 && b.0 < a.2 && a.1 < b.3 && b.1 < a.3
    }

    fn label_rect(callout: &Callout) -> (f32, f32, f32, f32) {
        let (x, y) = callout.label;
        (
            x - CALLOUT_W / 2.,
            y - CALLOUT_H / 2.,
            x + CALLOUT_W / 2.,
            y + CALLOUT_H / 2.,
        )
    }

    #[test]
    fn every_button_has_its_own_name_and_label_place() {
        let callouts: Vec<_> = XBOX_ONE.iter().map(callout).collect();
        for (i, a) in XBOX_ONE.iter().enumerate() {
            for (j, b) in XBOX_ONE.iter().enumerate().skip(i + 1) {
                assert_ne!(a.sdl, b.sdl);
                // A hand's breadth between labels: they are 22 high and 2 apart at least.
                let (ra, rb) = (label_rect(&callouts[i]), label_rect(&callouts[j]));
                assert!(!overlap(ra, rb), "{} and {} labels overlap", a.sdl, b.sdl);
            }
        }
    }

    #[test]
    fn labels_and_lines_stay_inside_the_diagram() {
        let (width, height) = (
            LEFT + PHOTO_W + GAP + CALLOUT_W,
            TOP + PHOTO_W * PHOTO.1 / PHOTO.0,
        );
        for input in XBOX_ONE.iter() {
            let callout = callout(input);
            let (l, t, r, b) = label_rect(&callout);
            assert!(
                l + LEFT >= 0. && r + LEFT <= width,
                "{} sideways",
                input.sdl
            );
            assert!(
                t + TOP >= 0. && b + TOP <= height,
                "{} vertically",
                input.sdl
            );
        }
    }

    #[test]
    fn lines_do_not_cross_each_other_or_other_labels_or_buttons() {
        let scale = PHOTO_W / PHOTO.0;
        let callouts: Vec<_> = XBOX_ONE.iter().map(callout).collect();
        for (i, a) in XBOX_ONE.iter().enumerate() {
            for (j, b) in XBOX_ONE.iter().enumerate() {
                if i == j {
                    continue;
                }
                for pair in callouts[i].path.windows(2) {
                    let own = bar(pair[0], pair[1], 1.);
                    // Another's label.
                    assert!(
                        !overlap(own, label_rect(&callouts[j])),
                        "{} line runs into {}'s label",
                        a.sdl,
                        b.sdl
                    );
                    // Another's line (each pair once).
                    if j > i {
                        for other in callouts[j].path.windows(2) {
                            assert!(
                                !overlap(own, bar(other[0], other[1], 1.)),
                                "{} and {} lines cross",
                                a.sdl,
                                b.sdl
                            );
                        }
                    }
                    // Another's button: the line stays out of its disc, with a point to spare.
                    let (cx, cy) = (b.x * scale, b.y * scale);
                    let r = b.r * scale + 2.;
                    let nearest = (
                        cx.clamp(pair[0].0.min(pair[1].0), pair[0].0.max(pair[1].0)),
                        cy.clamp(pair[0].1.min(pair[1].1), pair[0].1.max(pair[1].1)),
                    );
                    let distance = ((nearest.0 - cx).powi(2) + (nearest.1 - cy).powi(2)).sqrt();
                    assert!(distance >= r, "{} line runs over {}", a.sdl, b.sdl);
                }
            }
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
