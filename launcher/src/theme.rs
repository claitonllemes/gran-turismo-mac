//! The launcher colours, in a dark and a light theme that follow the macOS
//! appearance.

use gpui::{App, Hsla, Window, px, rgb};
use gpui_component::{ActiveTheme, Theme};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Ok,
    Warn,
    Error,
    Info,
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: Hsla,
    pub nav: Hsla,
    pub panel: Hsla,
    pub panel_2: Hsla,
    pub line: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub accent: Hsla,
    pub accent_hover: Hsla,
    pub ok: Hsla,
    pub warn: Hsla,
    pub error: Hsla,
    pub info: Hsla,
    /// Background and border of the notice banners: ok, warn, error, info.
    notes: [(Hsla, Hsla); 4],
}

fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

impl Palette {
    pub fn dark() -> Palette {
        Palette {
            bg: c(0x13161e),
            nav: c(0x0f1218),
            panel: c(0x1b1f2a),
            panel_2: c(0x232836),
            line: c(0x2e3445),
            text: c(0xe9edf3),
            muted: c(0x8f98ab),
            accent: c(0xff4838),
            accent_hover: c(0xff6a5c),
            ok: c(0x3ccf8e),
            warn: c(0xf5b942),
            error: c(0xff5d5d),
            info: c(0x6aa8ff),
            notes: [
                (c(0x15291f), c(0x2a6b52)),
                (c(0x2a2213), c(0x6d5526)),
                (c(0x2c1616), c(0x7a3030)),
                (c(0x151f30), c(0x2d4670)),
            ],
        }
    }

    pub fn light() -> Palette {
        Palette {
            bg: c(0xf4f5f8),
            nav: c(0xe8eaef),
            panel: c(0xffffff),
            panel_2: c(0xeef0f4),
            line: c(0xd9dde5),
            text: c(0x1a1d24),
            muted: c(0x5d6576),
            accent: c(0xe8382a),
            accent_hover: c(0xf0574a),
            ok: c(0x1f9d63),
            warn: c(0xb7791f),
            error: c(0xd93a3a),
            info: c(0x2f6fd6),
            notes: [
                (c(0xe8f6ee), c(0xa8dcc1)),
                (c(0xfdf3e1), c(0xecd29b)),
                (c(0xfdeaea), c(0xefb2b2)),
                (c(0xe8f0fd), c(0xb3cbf2)),
            ],
        }
    }

    pub fn current(cx: &App) -> Palette {
        if cx.theme().is_dark() {
            Palette::dark()
        } else {
            Palette::light()
        }
    }

    /// Background and border of a notice banner.
    pub fn note(&self, tone: Tone) -> (Hsla, Hsla) {
        self.notes[tone as usize]
    }
}

/// Follows the window's appearance and applies the launcher's colors to the components.
pub fn sync(window: &mut Window, cx: &mut App) {
    Theme::change(window.appearance(), None, cx);
    let p = Palette::current(cx);
    let white: Hsla = c(0xffffff);
    Theme::update(cx, |t| {
        t.font_size = px(14.);
        t.background = p.bg;
        t.foreground = p.text;
        t.border = p.line;
        t.muted_foreground = p.muted;
        t.ring = p.accent;
        t.primary = p.accent;
        t.primary_hover = p.accent_hover;
        t.primary_active = p.accent;
        t.primary_foreground = white;
        t.button_primary = p.accent;
        t.button_primary_hover = p.accent_hover;
        t.button_primary_active = p.accent;
        t.button_primary_foreground = white;
        t.secondary = p.panel_2;
        t.secondary_hover = p.line;
        t.secondary_active = p.line;
        t.secondary_foreground = p.text;
        t.button = p.panel_2;
        t.button_hover = p.line;
        t.button_active = p.line;
        t.button_foreground = p.text;
    });
}
