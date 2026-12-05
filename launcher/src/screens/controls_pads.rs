//! The controllers the Controls screen draws: each one's buttons (SDL name, labels, tag), where each sits in its photo
//! (`XBOX_DISCS`, `PS5_DISCS`), the groups that share a card and a line in the diagram, and the `Layout` that ties them to the
//! photo. `PS2_BUTTONS` holds the PS2 side. Another controller is another photo and another set of these tables.

use crate::art::Icon;
use crate::settings::Pad;

/// The PS2 buttons in the order of [`BUTTONS`](crate::settings::BUTTONS): the id, the label in
/// Portuguese and in English, and the short text a label on the controller shows for the ones
/// that have no icon (see `value` in `controls.rs`).
pub const PS2_BUTTONS: [(&str, &str, &str, &str); 16] = [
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
pub struct Input {
    pub sdl: &'static str,
    pub pt: &'static str,
    pub en: &'static str,
    pub tag: &'static str,
    pub tint: Option<u32>,
    /// An icon in place of the tag's text: the D-pad's arrows and the PS5's face symbols.
    pub icon: Option<Icon>,
}

pub const fn input(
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
pub static XBOX_ONE: [Input; 18] = [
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
pub enum Side {
    /// `cy` is the card's centre height (photo points); the button's own when `None`.
    Left(Option<f32>),
    Right(Option<f32>),
    /// Centred above the photo, over the button the line ends on.
    Top,
}

/// Buttons that sit together on the controller share one card and one line, so the diagram has
/// seven lines instead of eighteen. `target` is where the dotted line ends, in the photo's
/// pixels; `columns` lays the rows out in a grid.
pub struct Group {
    pub rows: &'static [&'static str],
    pub columns: usize,
    pub side: Side,
    pub target: (f32, f32),
    /// The line leaves the target down and to the right for this many points before it runs
    /// sideways (zero: it runs sideways from the target). For a target the other buttons close in.
    pub diagonal: f32,
}

/// The groups of [`XBOX_ONE`], in the order of the diagram. The tests keep the cards apart and
/// the lines off the other buttons.
pub static XBOX_GROUPS: [Group; 7] = [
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
pub static PS5: [Input; 19] = [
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

pub static PS5_GROUPS: [Group; 7] = [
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
pub type Discs = [(&'static str, f32, f32, f32)];

pub static XBOX_DISCS: [(&str, f32, f32, f32); 18] = [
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

pub static PS5_DISCS: [(&str, f32, f32, f32); 19] = [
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
pub struct Layout {
    pub inputs: &'static [Input],
    pub groups: &'static [Group],
    /// The photo's size in pixels.
    pub photo: (f32, f32),
    pub image: fn() -> std::sync::Arc<gpui::Image>,
    #[cfg_attr(not(test), allow(dead_code, reason = "read only by the tests"))]
    pub discs: &'static Discs,
}

pub static XBOX_LAYOUT: Layout = Layout {
    inputs: &XBOX_ONE,
    groups: &XBOX_GROUPS,
    photo: (1500., 1048.),
    image: crate::art::xbox_one,
    discs: &XBOX_DISCS,
};

pub static PS5_LAYOUT: Layout = Layout {
    inputs: &PS5,
    groups: &PS5_GROUPS,
    photo: (1429., 1003.),
    image: crate::art::ps5,
    discs: &PS5_DISCS,
};

pub fn layout(pad: Pad) -> &'static Layout {
    match pad {
        Pad::XboxOne => &XBOX_LAYOUT,
        Pad::Ps5 => &PS5_LAYOUT,
    }
}
