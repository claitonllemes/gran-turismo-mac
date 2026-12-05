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
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::menu::{DropdownMenu, PopupMenuItem};

use prep::i18n::t;
use prep::tr;

use super::controls_keys::{self as keys, key_label};
use crate::app::Launcher;
use crate::art::{Icon, Shade};
use crate::pad::{self, Press};
use crate::settings::{BUTTONS, Controls, Pad};
use crate::state::Backend;
use crate::theme::{Palette, Tone};
use crate::ui::{self, any};

/// The PS2 buttons in the order of [`BUTTONS`](crate::settings::BUTTONS): the id, the label in
/// Portuguese and in English, and the short text a label on the controller shows for the ones
/// that have no icon (see [`value`]).
const PS2_BUTTONS: [(&str, &str, &str, &str); 16] = [
    ("up", "Direcional acima", "D-pad up", "↑"),
    ("down", "Direcional abaixo", "D-pad down", "↓"),
    ("left", "Direcional à esquerda", "D-pad left", "←"),
    ("right", "Direcional à direita", "D-pad right", "→"),
    ("cross", "Cross", "Cross", "✕"),
    ("circle", "Circle", "Circle", "○"),
    ("square", "Square", "Square", "□"),
    ("triangle", "Triangle", "Triangle", "△"),
    ("l1", "L1", "L1", "L1"),
    ("r1", "R1", "R1", "R1"),
    ("l2", "L2", "L2", "L2"),
    ("r2", "R2", "R2", "R2"),
    ("l3", "L3", "L3", "L3"),
    ("r3", "R3", "R3", "R3"),
    ("start", "Start", "Start", "Start"),
    ("select", "Select", "Select", "Select"),
];

/// One button of a controller: its SDL name, its name in Portuguese and in English, the short
/// tag its row starts with and the tag's colour (the face buttons keep the controller's own).
struct Input {
    sdl: &'static str,
    pt: &'static str,
    en: &'static str,
    tag: &'static str,
    tint: Option<u32>,
    /// An icon in place of the tag's text: the D-pad's arrows and the PS5's face symbols.
    icon: Option<Icon>,
}

const fn input(
    sdl: &'static str,
    pt: &'static str,
    en: &'static str,
    tag: &'static str,
    tint: Option<u32>,
    icon: Option<Icon>,
) -> Input {
    Input {
        sdl,
        pt,
        en,
        tag,
        tint,
        icon,
    }
}

/// The Xbox One controller's buttons.
static XBOX_ONE: [Input; 18] = [
    input(
        "lefttrigger",
        "LT (gatilho)",
        "LT (trigger)",
        "LT",
        None,
        None,
    ),
    input("leftshoulder", "LB", "LB", "LB", None, None),
    input(
        "leftstick",
        "Analógico esquerdo (L3)",
        "Left stick (L3)",
        "LS",
        None,
        None,
    ),
    input(
        "dpup",
        "Direcional acima",
        "D-pad up",
        "↑",
        None,
        Some(Icon::ArrowUp),
    ),
    input(
        "dpdown",
        "Direcional abaixo",
        "D-pad down",
        "↓",
        None,
        Some(Icon::ArrowDown),
    ),
    input(
        "dpleft",
        "Direcional à esquerda",
        "D-pad left",
        "←",
        None,
        Some(Icon::ArrowLeft),
    ),
    input(
        "dpright",
        "Direcional à direita",
        "D-pad right",
        "→",
        None,
        Some(Icon::ArrowRight),
    ),
    input("back", "Ver (View)", "View", "View", None, None),
    input("guide", "Xbox", "Xbox", "Xbox", None, None),
    input("start", "Menu", "Menu", "Menu", None, None),
    input(
        "misc1",
        "Compartilhar (Share)",
        "Share",
        "Share",
        None,
        None,
    ),
    input(
        "righttrigger",
        "RT (gatilho)",
        "RT (trigger)",
        "RT",
        None,
        None,
    ),
    input("rightshoulder", "RB", "RB", "RB", None, None),
    input("y", "Y", "Y", "Y", Some(0xd9a400), None),
    input("x", "X", "X", "X", Some(0x1b8be0), None),
    input("b", "B", "B", "B", Some(0xe0382b), None),
    input("a", "A", "A", "A", Some(0x3fae49), None),
    input(
        "rightstick",
        "Analógico direito (R3)",
        "Right stick (R3)",
        "RS",
        None,
        None,
    ),
];

/// Where a group's card sits: in the column at the photo's left or right, or above it.
#[derive(Clone, Copy)]
enum Side {
    /// `cy` is the card's centre height (photo points); the button's own when `None`.
    Left(Option<f32>),
    Right(Option<f32>),
    /// Centred above the photo, over the button the line ends on.
    Top,
}

/// Buttons that sit together on the controller share one card and one line, so the diagram has
/// seven lines instead of eighteen. `target` is where the dotted line ends, in the photo's
/// pixels; `columns` lays the rows out in a grid.
struct Group {
    rows: &'static [&'static str],
    columns: usize,
    side: Side,
    target: (f32, f32),
    /// The line leaves the target down and to the right for this many points before it runs
    /// sideways (zero: it runs sideways from the target). For a target the other buttons close in.
    diagonal: f32,
}

/// The groups of [`XBOX_ONE`], in the order of the diagram. The tests keep the cards apart and
/// the lines off the other buttons.
static XBOX_GROUPS: [Group; 7] = [
    // The left bumper and trigger.
    Group {
        rows: &["lefttrigger", "leftshoulder"],
        columns: 1,
        side: Side::Left(Some(-45.)),
        target: (320., 97.),
        diagonal: 0.,
    },
    Group {
        rows: &["leftstick"],
        columns: 1,
        side: Side::Left(None),
        target: (364., 288.),
        diagonal: 0.,
    },
    // The D-pad's four directions; the line ends on its centre.
    Group {
        rows: &["dpup", "dpdown", "dpleft", "dpright"],
        columns: 1,
        side: Side::Left(Some(190.)),
        target: (553., 536.),
        diagonal: 0.,
    },
    // View, Xbox, Menu and Share, over the Xbox button.
    Group {
        rows: &["back", "guide", "start", "misc1"],
        columns: 2,
        side: Side::Top,
        target: (750., 137.),
        diagonal: 0.,
    },
    Group {
        rows: &["righttrigger", "rightshoulder"],
        columns: 1,
        side: Side::Right(Some(-45.)),
        target: (1190., 88.),
        diagonal: 0.,
    },
    // The face buttons: the line ends on the middle of the diamond, which closes in on every
    // side but the gap between B and A, so it comes in diagonally through that gap.
    Group {
        rows: &["y", "x", "b", "a"],
        columns: 1,
        side: Side::Right(None),
        target: (1139., 294.),
        diagonal: 45.,
    },
    Group {
        rows: &["rightstick"],
        columns: 1,
        side: Side::Right(Some(232.)),
        target: (950., 516.),
        diagonal: 0.,
    },
];

/// The PS5 DualSense's buttons, under the SDL names SDL gives it: Create is `back`, Options is
/// `start`, PS is `guide` and the microphone button is `misc1`. The face buttons wear their
/// symbols as tags, drawn in the same family as the PS2 side.
static PS5: [Input; 19] = [
    input(
        "lefttrigger",
        "L2 (gatilho)",
        "L2 (trigger)",
        "L2",
        None,
        None,
    ),
    input("leftshoulder", "L1", "L1", "L1", None, None),
    input(
        "leftstick",
        "Analógico esquerdo (L3)",
        "Left stick (L3)",
        "L3",
        None,
        None,
    ),
    input(
        "dpup",
        "Direcional acima",
        "D-pad up",
        "↑",
        None,
        Some(Icon::ArrowUp),
    ),
    input(
        "dpdown",
        "Direcional abaixo",
        "D-pad down",
        "↓",
        None,
        Some(Icon::ArrowDown),
    ),
    input(
        "dpleft",
        "Direcional à esquerda",
        "D-pad left",
        "←",
        None,
        Some(Icon::ArrowLeft),
    ),
    input(
        "dpright",
        "Direcional à direita",
        "D-pad right",
        "→",
        None,
        Some(Icon::ArrowRight),
    ),
    input("back", "Create", "Create", "Create", None, None),
    input("touchpad", "Touchpad", "Touchpad", "Touchpad", None, None),
    input("start", "Options", "Options", "Options", None, None),
    input("guide", "PS", "PS", "PS", None, None),
    input("misc1", "Microfone (Mute)", "Mute", "Mute", None, None),
    input(
        "righttrigger",
        "R2 (gatilho)",
        "R2 (trigger)",
        "R2",
        None,
        None,
    ),
    input("rightshoulder", "R1", "R1", "R1", None, None),
    input(
        "y",
        "Triangle",
        "Triangle",
        "△",
        None,
        Some(Icon::Ps2Triangle),
    ),
    input("x", "Square", "Square", "□", None, Some(Icon::Ps2Square)),
    input("b", "Circle", "Circle", "○", None, Some(Icon::Ps2Circle)),
    input("a", "Cross", "Cross", "✕", None, Some(Icon::Ps2Cross)),
    input(
        "rightstick",
        "Analógico direito (R3)",
        "Right stick (R3)",
        "R3",
        None,
        None,
    ),
];

static PS5_GROUPS: [Group; 7] = [
    // The left trigger and bumper.
    Group {
        rows: &["lefttrigger", "leftshoulder"],
        columns: 1,
        side: Side::Left(None),
        target: (280., 40.),
        diagonal: 0.,
    },
    Group {
        rows: &["dpup", "dpdown", "dpleft", "dpright"],
        columns: 1,
        side: Side::Left(Some(130.)),
        target: (268., 272.),
        diagonal: 0.,
    },
    Group {
        rows: &["leftstick"],
        columns: 1,
        side: Side::Left(Some(232.)),
        target: (488., 475.),
        diagonal: 0.,
    },
    // Create, the touchpad, Options, PS and Mute, over the touchpad.
    Group {
        rows: &["back", "touchpad", "start", "guide", "misc1"],
        columns: 3,
        side: Side::Top,
        target: (718., 175.),
        diagonal: 0.,
    },
    Group {
        rows: &["righttrigger", "rightshoulder"],
        columns: 1,
        side: Side::Right(None),
        target: (1160., 40.),
        diagonal: 0.,
    },
    // The face buttons: the diamond closes in on its middle, as the Xbox's does.
    Group {
        rows: &["y", "x", "b", "a"],
        columns: 1,
        side: Side::Right(None),
        target: (1158., 272.),
        diagonal: 55.,
    },
    Group {
        rows: &["rightstick"],
        columns: 1,
        side: Side::Right(Some(240.)),
        target: (942., 475.),
        diagonal: 0.,
    },
];

/// Each button's place and radius on the photo, in its pixels: what the lines must keep off
/// (read by the tests).
type Discs = [(&'static str, f32, f32, f32)];

static XBOX_DISCS: [(&str, f32, f32, f32); 18] = [
    ("lefttrigger", 400., 8., 6.),
    ("leftshoulder", 320., 97., 30.),
    ("leftstick", 364., 288., 105.),
    ("dpup", 553., 462., 38.),
    ("dpdown", 553., 608., 38.),
    ("dpleft", 478., 537., 38.),
    ("dpright", 626., 537., 38.),
    ("back", 641., 285., 28.),
    ("guide", 750., 137., 45.),
    ("start", 858., 287., 28.),
    ("misc1", 750., 369., 28.),
    ("righttrigger", 1110., 12., 6.),
    ("rightshoulder", 1190., 88., 30.),
    ("y", 1139., 199., 55.),
    ("x", 1035., 290., 55.),
    ("b", 1241., 297., 55.),
    ("a", 1140., 389., 55.),
    ("rightstick", 950., 516., 105.),
];

static PS5_DISCS: [(&str, f32, f32, f32); 19] = [
    ("lefttrigger", 270., 28., 15.),
    ("leftshoulder", 260., 65., 15.),
    ("leftstick", 488., 475., 92.),
    ("dpup", 270., 187., 42.),
    ("dpdown", 272., 358., 42.),
    ("dpleft", 180., 272., 42.),
    ("dpright", 355., 272., 42.),
    ("back", 380., 105., 30.),
    ("touchpad", 718., 175., 120.),
    ("start", 1045., 105., 30.),
    ("guide", 715., 470., 25.),
    ("misc1", 715., 543., 25.),
    ("righttrigger", 1160., 28., 15.),
    ("rightshoulder", 1160., 65., 15.),
    ("y", 1158., 170., 48.),
    ("x", 1053., 272., 48.),
    ("b", 1262., 272., 48.),
    ("a", 1158., 375., 48.),
    ("rightstick", 942., 475., 92.),
];

/// A controller as the screen draws it: its photo, its buttons and the groups they sit in.
struct Layout {
    inputs: &'static [Input],
    groups: &'static [Group],
    /// The photo's size in pixels.
    photo: (f32, f32),
    image: fn() -> std::sync::Arc<gpui::Image>,
    #[cfg_attr(not(test), allow(dead_code, reason = "read only by the tests"))]
    discs: &'static Discs,
}

static XBOX_LAYOUT: Layout = Layout {
    inputs: &XBOX_ONE,
    groups: &XBOX_GROUPS,
    photo: (1500., 1048.),
    image: crate::art::xbox_one,
    discs: &XBOX_DISCS,
};

static PS5_LAYOUT: Layout = Layout {
    inputs: &PS5,
    groups: &PS5_GROUPS,
    photo: (1429., 1003.),
    image: crate::art::ps5,
    discs: &PS5_DISCS,
};

fn layout(pad: Pad) -> &'static Layout {
    match pad {
        Pad::XboxOne => &XBOX_LAYOUT,
        Pad::Ps5 => &PS5_LAYOUT,
    }
}

/// The photo's width on screen, in points: 1.9x of detail in the file at Retina.
const PHOTO_W: f32 = 400.;
/// A card's padding and its rows: a row is 28 high and as wide as `ROW_W[columns - 1]`.
const CARD_PAD: f32 = 6.;
const ROW_H: f32 = 28.;
const ROW_GAP: f32 = 2.;
const ROW_W: [f32; 3] = [116., 92., 92.];
/// The column at each side of the photo (a one-column card's width) and the air between it and
/// the photo.
const COLUMN_W: f32 = 2. * CARD_PAD + 116.;
const GAP: f32 = 44.;
/// Where the photo's top left sits in the diagram: the left column, and the room above for the
/// cards over the photo.
const LEFT: f32 = COLUMN_W + GAP;
const TOP: f32 = 90.;
/// The card above the photo is centred at this height (photo points).
const TOP_CY: f32 = -45.;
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

/// Waiting for a key: the controller leaves the screen alone, but for B, which gives up (#273).
pub fn capturing(this: &Launcher) -> bool {
    this.controls.capturing.is_some()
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
        let shown = layout(this.backend.settings.controller)
            .inputs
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
                Some(Press::Input(name)) => layout(this.backend.settings.controller)
                    .inputs
                    .iter()
                    .find(|input| input.sdl == name),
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

/// Shows another controller: the choice is kept in `launcher.json`.
fn select_pad(this: &mut Launcher, pad: Pad, cx: &mut Context<Launcher>) {
    this.controls.stop(None);
    let mut settings = this.backend.settings.clone();
    settings.controller = pad;
    let result = this.backend.save_settings(settings);
    this.attempt(result, cx);
}

/// One of the controller choices in the panel's header: the shown one is the dark button.
fn pad_button(pad: Pad, label: &'static str, shown: Pad, cx: &mut Context<Launcher>) -> AnyElement {
    let button = Button::new(SharedString::from(format!("pad-choice-{label}")))
        .accessibility_label(label)
        .rounded(px(999.))
        .h(px(28.))
        .px(px(14.))
        .child(div().text_size(px(13.)).child(label))
        .on_click(cx.listener(move |this, _, _, cx| select_pad(this, pad, cx)));
    any(if pad == shown {
        button.primary()
    } else {
        button
    })
}

/// The white panel with its small title on the left and the controller choice on the right.
fn panel(p: &Palette, title: &str, choice: AnyElement, children: Vec<AnyElement>) -> Div {
    div()
        .flex()
        .flex_col()
        .bg(p.panel)
        .rounded(px(14.))
        .px(px(22.))
        .py(px(18.))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .mb(px(10.))
                .child(
                    div()
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.muted)
                        .child(title.to_uppercase()),
                )
                .child(choice),
        )
        .children(children)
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

/// A group's card and its line, in the photo's points.
struct Placed {
    /// The card's left, top, right and bottom.
    card: (f32, f32, f32, f32),
    /// The line from the card's edge to the button, as corners.
    path: Vec<(f32, f32)>,
    /// The button's centre.
    target: (f32, f32),
}

fn place(layout: &Layout, group: &Group) -> Placed {
    let scale = PHOTO_W / layout.photo.0;
    let (tx, ty) = (group.target.0 * scale, group.target.1 * scale);
    let rows = group.rows.len().div_ceil(group.columns) as f32;
    let width = 2. * CARD_PAD
        + group.columns as f32 * ROW_W[group.columns - 1]
        + (group.columns as f32 - 1.) * ROW_GAP;
    let height = 2. * CARD_PAD + rows * ROW_H + (rows - 1.) * ROW_GAP;
    let sideways = |edge: f32, left: f32, cy: Option<f32>| {
        let y = cy.unwrap_or(ty + group.diagonal);
        let mut path = vec![(edge, y)];
        if group.diagonal > 0. {
            path.push((tx + group.diagonal, y));
        } else {
            path.push((tx, y));
        }
        if (y - ty).abs() > 0.5 {
            path.push((tx, ty));
        }
        ((left, y - height / 2., left + width, y + height / 2.), path)
    };
    let (card, path) = match group.side {
        Side::Left(cy) => sideways(-GAP, -GAP - width, cy),
        Side::Right(cy) => sideways(PHOTO_W + GAP, PHOTO_W + GAP, cy),
        Side::Top => {
            let bottom = TOP_CY + height / 2.;
            (
                (
                    tx - width / 2.,
                    TOP_CY - height / 2.,
                    tx + width / 2.,
                    bottom,
                ),
                vec![(tx, bottom), (tx, ty)],
            )
        }
    };
    Placed {
        card,
        path,
        target: (tx, ty),
    }
}

/// What a PS2 button shows on a row: an icon for the ones that have a symbol or a direction,
/// otherwise its short text.
enum Value {
    Icon(Icon),
    Text(&'static str),
}

fn value(button: &str) -> Value {
    match button {
        "up" => Value::Icon(Icon::ArrowUp),
        "down" => Value::Icon(Icon::ArrowDown),
        "left" => Value::Icon(Icon::ArrowLeft),
        "right" => Value::Icon(Icon::ArrowRight),
        "cross" => Value::Icon(Icon::Ps2Cross),
        "circle" => Value::Icon(Icon::Ps2Circle),
        "square" => Value::Icon(Icon::Ps2Square),
        "triangle" => Value::Icon(Icon::Ps2Triangle),
        other => Value::Text(ps2_short(other)),
    }
}

/// A PS2 button as a row's value (`None`: no button, a dash): its icon or its text.
fn value_element(p: &Palette, button: Option<&str>) -> AnyElement {
    match button.map(value) {
        None => any(img(crate::art::icon(Icon::Minus, Shade::Muted)).size(px(16.))),
        Some(Value::Icon(icon)) => any(img(crate::art::icon(icon, Shade::Ink)).size(px(16.))),
        Some(Value::Text(text)) => any(div()
            .text_size(px(13.))
            .font_weight(FontWeight::NORMAL)
            .text_color(p.text)
            .child(text)),
    }
}

/// A PS2 button with its name, for the menu and the keyboard table: a 16-point slot for the icon
/// (empty for the buttons that have none, so the names line up) and the name.
fn ps2_row(p: &Palette, button: Option<&str>) -> Div {
    let name = button.map_or(t("Nenhum", "None"), ps2_label);
    let icon = match button.map(value) {
        Some(Value::Text(_)) => None,
        _ => Some(value_element(p, button)),
    };
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .child(div().flex_none().w(px(16.)).children(icon))
        .child(name)
}

/// A row's tag: an icon where the controller has one (the D-pad's arrows, the PS5's symbols,
/// in the muted shade), otherwise text.
fn tag(p: &Palette, input: &Input) -> AnyElement {
    if let Some(icon) = input.icon {
        return any(img(crate::art::icon(icon, Shade::Muted)).size(px(14.)));
    }
    let colour: gpui::Hsla = input.tint.map_or(p.muted, |hex| gpui::rgb(hex).into());
    any(div()
        .text_size(px(12.))
        .when(input.tint.is_some(), |tag| {
            tag.font_weight(FontWeight::BOLD)
        })
        .text_color(colour)
        .child(input.tag))
}

/// One controller button's row: its tag, the PS2 button it presses, and a menu to pick another.
fn row(
    p: &Palette,
    controls: &Controls,
    selected: bool,
    input: &'static Input,
    width: f32,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let current = owner(controls, input.sdl);
    let name = input_label(input);
    let target = current.map_or(t("nenhum", "none"), ps2_label);
    let entity = cx.entity();
    let palette = *p;
    let button = Button::new(SharedString::from(format!("pad-{}", input.sdl)))
        .accessibility_label(tr!("{name}: {target}", "{name}: {target}"))
        .rounded(px(8.))
        .h(px(ROW_H))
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
                .child(tag(p, input))
                .child(value_element(p, current)),
        )
        .tooltip(tr!("{name} → {target}", "{name} → {target}"))
        .dropdown_menu(move |menu, _, _| {
            let mut menu = menu.min_w(px(200.)).max_h(px(380.)).scrollable(true);
            let choices = std::iter::once(None).chain(BUTTONS.iter().map(|&(id, ..)| Some(id)));
            for choice in choices {
                let entity = entity.clone();
                menu = menu.item(
                    PopupMenuItem::element(move |_, _| ps2_row(&palette, choice))
                        .checked(current == choice)
                        .on_click(move |_, _, cx| {
                            entity.update(cx, |this, cx| assign(this, input, choice, cx));
                        }),
                );
            }
            menu
        });
    // The menu's popover wraps the button in its own element, which does not take the button's
    // size: the wrapper gives the row its width and height, and the button fills it.
    any(div()
        .flex_none()
        .w(px(width))
        .h(px(ROW_H))
        .flex()
        .flex_col()
        .child(button))
}

/// Paints the lines as dots, one quad each, in a single canvas over the photo.
fn lines(colour: gpui::Hsla, paths: Vec<Vec<(f32, f32)>>) -> AnyElement {
    any(canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            for path in &paths {
                for pair in path.windows(2) {
                    let (from, to) = (pair[0], pair[1]);
                    let length = (to.0 - from.0).hypot(to.1 - from.1);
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

/// The controller photo with a card for each group of buttons, off the photo, and a dotted
/// line from the card to the controller.
fn diagram(
    this: &Launcher,
    p: &Palette,
    controls: &Controls,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let layout = layout(this.backend.settings.controller);
    let photo_h = PHOTO_W * layout.photo.1 / layout.photo.0;
    let selected = this.controls.selected;
    let mut paths: Vec<Vec<(f32, f32)>> = Vec::new();
    let mut dots: Vec<AnyElement> = Vec::new();
    let mut cards: Vec<AnyElement> = Vec::new();
    for group in layout.groups.iter() {
        let placed = place(layout, group);
        let chosen = group.rows.iter().any(|sdl| selected == Some(*sdl));
        paths.push(placed.path.clone());
        // A white ring keeps the dot visible on the black controller.
        dots.push(any(div()
            .absolute()
            .left(px(placed.target.0 + LEFT - DOT / 2.))
            .top(px(placed.target.1 + TOP - DOT / 2.))
            .size(px(DOT))
            .rounded(px(999.))
            .border_1()
            .border_color(gpui::white())
            .bg(if chosen { p.accent } else { p.ink })));
        let width = ROW_W[group.columns - 1];
        let rows: Vec<AnyElement> = group
            .rows
            .chunks(group.columns)
            .map(|chunk| {
                any(div()
                    .flex()
                    .flex_row()
                    .gap(px(ROW_GAP))
                    .children(chunk.iter().map(|sdl| {
                        let input = layout
                            .inputs
                            .iter()
                            .find(|input| input.sdl == *sdl)
                            .unwrap();
                        row(p, controls, selected == Some(*sdl), input, width, cx)
                    })))
            })
            .collect();
        let (left, top, right, bottom) = placed.card;
        cards.push(any(div()
            .absolute()
            .left(px(left + LEFT))
            .top(px(top + TOP))
            .w(px(right - left))
            .h(px(bottom - top))
            .p(px(CARD_PAD))
            .flex()
            .flex_col()
            .gap(px(ROW_GAP))
            .rounded(px(12.))
            .bg(p.panel_2)
            .children(rows)));
    }
    any(div().flex().flex_row().justify_center().child(
        div()
            .relative()
            .flex_none()
            .w(px(LEFT + PHOTO_W + GAP + COLUMN_W))
            .h(px(TOP + photo_h + 6.))
            .child(
                img((layout.image)())
                    .absolute()
                    .left(px(LEFT))
                    .top(px(TOP))
                    .w(px(PHOTO_W))
                    .h(px(photo_h))
                    .object_fit(ObjectFit::Contain),
            )
            .child(lines(p.muted, paths))
            .children(dots)
            .children(cards),
    ))
}

/// The controller inputs the photo does not have (one written by hand in `launcher.json`, or
/// left by an older launcher), each with the PS2 button it presses and a way to remove it.
fn strays(controls: &Controls, layout: &Layout) -> Vec<(String, &'static str)> {
    let mut found = Vec::new();
    for column in [&controls.pad, &controls.pad_alt] {
        for &(id, ..) in &BUTTONS {
            let Some(name) = column.get(id).filter(|name| !name.is_empty()) else {
                continue;
            };
            if !layout
                .inputs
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
            .child(
                cell(p)
                    .w(px(LABEL_W))
                    .flex_none()
                    .child(ps2_row(p, Some(id))),
            )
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

    let pad = this.backend.settings.controller;
    let mut items: Vec<AnyElement> = Vec::new();
    if let Some(note) = this.controls.note.clone() {
        items.push(any(ui::note(p, Tone::Info, note)));
    }
    items.push(diagram(this, p, &controls, cx));
    for (name, id) in strays(&controls, layout(pad)) {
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
        any(panel(
            p,
            t("Controle", "Controller"),
            any(div()
                .flex()
                .flex_row()
                .gap(px(6.))
                .child(pad_button(Pad::XboxOne, "Xbox One", pad, cx))
                .child(pad_button(Pad::Ps5, "PS5", pad, cx))),
            items,
        )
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
                for layout in LAYOUTS {
                    assert!(
                        layout.inputs.iter().any(|mark| mark.sdl == input),
                        "{input}"
                    );
                }
            }
        }
        for layout in LAYOUTS {
            assert!(strays(&Controls::default(), layout).is_empty());
        }
    }

    const LAYOUTS: [&Layout; 2] = [&XBOX_LAYOUT, &PS5_LAYOUT];

    /// The thin rectangle a straight piece of a line covers, grown by `grow` all round.
    fn bar(from: (f32, f32), to: (f32, f32), grow: f32) -> (f32, f32, f32, f32) {
        (
            from.0.min(to.0) - LINE_W / 2. - grow,
            from.1.min(to.1) - LINE_W / 2. - grow,
            from.0.max(to.0) + LINE_W / 2. + grow,
            from.1.max(to.1) + LINE_W / 2. + grow,
        )
    }

    /// How far a point is from a straight piece of a line, of any slope.
    fn distance_to_segment(point: (f32, f32), from: (f32, f32), to: (f32, f32)) -> f32 {
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let length2 = dx * dx + dy * dy;
        let k = if length2 == 0. {
            0.
        } else {
            (((point.0 - from.0) * dx + (point.1 - from.1) * dy) / length2).clamp(0., 1.)
        };
        let (nx, ny) = (from.0 + k * dx, from.1 + k * dy);
        ((point.0 - nx).powi(2) + (point.1 - ny).powi(2)).sqrt()
    }

    fn overlap(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)) -> bool {
        a.0 < b.2 && b.0 < a.2 && a.1 < b.3 && b.1 < a.3
    }

    #[test]
    fn every_button_is_in_one_group_and_on_the_photo() {
        for layout in LAYOUTS {
            let mut seen = Vec::new();
            for group in layout.groups {
                for sdl in group.rows {
                    assert!(layout.inputs.iter().any(|input| input.sdl == *sdl), "{sdl}");
                    assert!(!seen.contains(sdl), "{sdl} twice");
                    seen.push(*sdl);
                }
            }
            assert_eq!(seen.len(), layout.inputs.len());
            assert_eq!(layout.discs.len(), layout.inputs.len());
            for (sdl, ..) in layout.discs {
                assert!(seen.contains(sdl), "{sdl}");
            }
        }
    }

    #[test]
    fn cards_stay_apart_and_inside_the_diagram() {
        for layout in LAYOUTS {
            let (width, height) = (
                LEFT + PHOTO_W + GAP + COLUMN_W,
                TOP + PHOTO_W * layout.photo.1 / layout.photo.0,
            );
            let placed: Vec<_> = layout.groups.iter().map(|g| place(layout, g)).collect();
            for (i, a) in placed.iter().enumerate() {
                let (l, t, r, b) = a.card;
                assert!(l + LEFT >= 0. && r + LEFT <= width, "card {i} sideways");
                assert!(t + TOP >= 0. && b + TOP <= height, "card {i} vertically");
                for (j, other) in placed.iter().enumerate().skip(i + 1) {
                    // At least 16 points of air between two cards.
                    let (l, t, r, b) = other.card;
                    let grown = (l - 16., t - 16., r + 16., b + 16.);
                    assert!(!overlap(a.card, grown), "cards {i} and {j} are too close");
                }
            }
        }
    }

    #[test]
    fn lines_stay_off_other_cards_lines_and_buttons() {
        for layout in LAYOUTS {
            let scale = PHOTO_W / layout.photo.0;
            let placed: Vec<_> = layout.groups.iter().map(|g| place(layout, g)).collect();
            for (i, group) in layout.groups.iter().enumerate() {
                for pair in placed[i].path.windows(2) {
                    let own = bar(pair[0], pair[1], 1.);
                    for (j, other) in placed.iter().enumerate() {
                        if i == j {
                            continue;
                        }
                        assert!(!overlap(own, other.card), "line {i} runs into card {j}");
                        if j > i {
                            for piece in other.path.windows(2) {
                                assert!(
                                    !overlap(own, bar(piece[0], piece[1], 1.)),
                                    "lines {i} and {j} cross"
                                );
                            }
                        }
                    }
                    // The other groups' buttons: the line keeps a couple of points off their discs.
                    for &(sdl, x, y, r) in layout.discs {
                        if group.rows.contains(&sdl) {
                            continue;
                        }
                        let (cx, cy) = (x * scale, y * scale);
                        let distance = distance_to_segment((cx, cy), pair[0], pair[1]);
                        assert!(distance >= r * scale + 2., "line {i} runs over {sdl}");
                    }
                }
            }
        }
    }

    #[test]
    fn every_ps2_button_has_a_value_to_show() {
        for (id, ..) in BUTTONS {
            match value(id) {
                Value::Icon(_) => {}
                Value::Text(text) => assert!(!text.is_empty(), "{id}"),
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
        assert_eq!(
            strays(&controls, &XBOX_LAYOUT),
            vec![("touchpad".to_string(), "l2")]
        );
        // The DualSense has a touchpad.
        assert!(strays(&controls, &PS5_LAYOUT).is_empty());
    }
}
