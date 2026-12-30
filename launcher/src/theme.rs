//! The launcher colours: one light "studio" theme built around the photographs, whose flat
//! #f1f1f1 backdrop is the window's background. The photos are light, so the launcher stays
//! light in the macOS dark appearance too: a dark frame around a white studio would split
//! every screen in two.

use gpui::{App, Hsla, Window, px, rgb};
use gpui_component::{Theme, ThemeMode};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Ok,
    Warn,
    Error,
    Info,
}

#[derive(Clone, Copy)]
pub struct Palette {
    /// The studio backdrop, the same grey as the photos' background.
    pub bg: Hsla,
    /// The white panels the options sit on.
    pub panel: Hsla,
    /// Fills inside a panel: chips, progress tracks, a hovered row.
    pub panel_2: Hsla,
    pub line: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    /// Near-black: the primary buttons and the chosen tab.
    pub ink: Hsla,
    /// The racing red, kept for small highlights (a capture waiting, a step running).
    pub accent: Hsla,
    pub accent_hover: Hsla,
    pub ok: Hsla,
    pub warn: Hsla,
    pub error: Hsla,
    pub info: Hsla,
    /// Gold, silver and bronze: the badges' metals, flat, for a place or a medal.
    pub medals: [Hsla; 3],
    /// The parts of a bar split in parts (`ui::parts_bar`): slots 1-5 and 7 of the data-viz skill's categorical palette,
    /// whose adjacent pairs pass its colour-blind check in every order that empty parts can leave.
    pub parts: [Hsla; 6],
    /// Home's notice of a new version (#394).
    pub news: News,
    /// Background and border of the notice banners: ok, warn, error, info.
    notes: [(Hsla, Hsla); 4],
}

/// A yellow pill's colours: a purer yellow than `warn`, whose orange dot on Home says something
/// needs doing. The text is dark brown, to be read over the yellow.
#[derive(Clone, Copy)]
pub struct News {
    pub bg: Hsla,
    pub hover: Hsla,
    pub active: Hsla,
    pub border: Hsla,
    pub dot: Hsla,
    pub text: Hsla,
}

fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

impl Palette {
    pub fn studio() -> Palette {
        Palette {
            bg: c(0xf1f1f1),
            panel: c(0xffffff),
            panel_2: c(0xf2f2f2),
            line: c(0xe4e4e4),
            text: c(0x161616),
            muted: c(0x7c7c7c),
            ink: c(0x161616),
            accent: c(0xd52b1e),
            accent_hover: c(0xe2473b),
            ok: c(0x00c853),
            warn: c(0xff9100),
            error: c(0xc93030),
            info: c(0x2f63c0),
            parts: [
                c(0x2a78d6),
                c(0xeb6834),
                c(0x1baf7a),
                c(0xeda100),
                c(0xe87ba4),
                c(0x6250d6),
            ],
            medals: [c(0xe6c35c), c(0xc3c9d1), c(0xd69a6c)],
            news: News {
                bg: c(0xfff6d6),
                hover: c(0xffefb8),
                active: c(0xffe79a),
                border: c(0xf0d98a),
                dot: c(0xf5b400),
                text: c(0x5c4300),
            },
            notes: [
                (c(0xeef7f1), c(0xc4e3d1)),
                (c(0xfbf4e6), c(0xead5a6)),
                (c(0xfcecec), c(0xefc0c0)),
                (c(0xedf2fb), c(0xc3d3ef)),
            ],
        }
    }

    pub fn current(_cx: &App) -> Palette {
        Palette::studio()
    }

    /// Background and border of a notice banner.
    pub fn note(&self, tone: Tone) -> (Hsla, Hsla) {
        self.notes[tone as usize]
    }
}

/// The interface font, embedded so the player's Mac does not need it installed. Outfit
/// (SIL Open Font License 1.1, `assets/fonts/OFL.txt`), from github.com/Outfitio/Outfit-Fonts.
/// One static file per weight the launcher draws: GPUI picks the weight among a family's
/// faces and does not set a variable font's weight axis, so the variable Outfit would draw
/// every weight the same.
pub const FONT: &str = "Outfit";

/// Registers the embedded Outfit faces; called once, before the window opens.
pub fn load_fonts(cx: &App) {
    let fonts = [
        include_bytes!("../assets/fonts/Outfit-Light.ttf").as_slice(),
        include_bytes!("../assets/fonts/Outfit-Regular.ttf").as_slice(),
        include_bytes!("../assets/fonts/Outfit-Medium.ttf").as_slice(),
        include_bytes!("../assets/fonts/Outfit-SemiBold.ttf").as_slice(),
        include_bytes!("../assets/fonts/Outfit-Bold.ttf").as_slice(),
    ];
    if let Err(error) = cx
        .text_system()
        .add_fonts(fonts.into_iter().map(std::borrow::Cow::Borrowed).collect())
    {
        log::warn!("Outfit not loaded, the system font stays: {error:#}");
    }
}

/// The focus ring's colour: ink while the controller drives (#273), clear otherwise, so a mouse
/// user never sees a ring around a control.
fn ring(visible: bool) -> Hsla {
    let mut ink = Palette::studio().ink;
    if !visible {
        ink.a = 0.;
    }
    ink
}

/// Shows or hides the components' focus ring, with [`crate::pad::set_visible`].
pub fn show_focus(visible: bool, cx: &mut App) {
    Theme::update(cx, |t| t.ring = ring(visible));
}

/// Applies the launcher's colours to the components, in the light mode the photos need.
pub fn sync(_window: &mut Window, cx: &mut App) {
    Theme::change(ThemeMode::Light, None, cx);
    let p = Palette::studio();
    let white: Hsla = c(0xffffff);
    let ink_hover: Hsla = c(0x3a3a3a);
    Theme::update(cx, |t| {
        t.font_size = px(14.);
        t.font_family = FONT.into();
        t.background = p.bg;
        t.foreground = p.text;
        t.border = p.line;
        t.muted_foreground = p.muted;
        t.ring = ring(crate::pad::visible());
        t.primary = p.ink;
        t.primary_hover = ink_hover;
        t.primary_active = p.ink;
        t.primary_foreground = white;
        t.button_primary = p.ink;
        t.button_primary_hover = ink_hover;
        t.button_primary_active = p.ink;
        t.button_primary_foreground = white;
        t.secondary = p.panel;
        t.secondary_hover = p.panel_2;
        t.secondary_active = p.line;
        t.secondary_foreground = p.text;
        t.button = p.panel;
        t.button_hover = p.panel_2;
        t.button_active = p.line;
        t.button_foreground = p.text;
    });
}
