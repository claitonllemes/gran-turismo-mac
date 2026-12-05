//! The Settings screen, in five sections picked in a sidebar that collapses to its icons: Video (the window, resolution, text font, MetalFX,
//! 32-bit colour, 480p), Controls, Memory card, Game and Support (their own files in `screens/`).
//!
//! Each change writes `launcher.json` right away; the game reads the settings when
//! it opens. The screen has no state of its own: the settings live in `Backend`.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    Animation, AnimationExt, AnyElement, ClipboardItem, Context, FontWeight, InteractiveElement,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, Window, canvas, div,
    ease_in_out, img, prelude::FluentBuilder, px,
};
use gpui_component::Disableable;
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::menu::{DropdownMenu, PopupMenuItem};
use gpui_component::popover::Popover;
use gpui_component::switch::Switch;
use gpui_component::tooltip::Tooltip;

use gpui::Anchor;
use prep::i18n::t;
use prep::kit::Engine;
use prep::tr;

use crate::app::{Launcher, Screen};
use crate::art::{Icon, Shade};
use crate::pad;
use crate::settings::{NEW_PROGRESS_EDITOR, Resolution, Settings, TextFont};
use crate::state::Busy;
use crate::theme::{Palette, Tone};
use crate::ui::{self, any, muted, note, small};

/// The sections of Settings, each its own page under the header, in order of use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Video,
    Controls,
    Card,
    Game,
    Support,
}

impl Tab {
    const ALL: [Tab; 5] = [
        Tab::Video,
        Tab::Controls,
        Tab::Card,
        Tab::Game,
        Tab::Support,
    ];

    fn icon(self) -> Icon {
        match self {
            Tab::Video => Icon::Video,
            Tab::Controls => Icon::Controls,
            Tab::Card => Icon::Card,
            Tab::Game => Icon::Game,
            Tab::Support => Icon::Support,
        }
    }

    /// The section's name, in the sidebar and as the header's title.
    pub fn label(self) -> &'static str {
        match self {
            Tab::Video => t("Vídeo", "Video"),
            Tab::Controls => t("Controles", "Controls"),
            Tab::Card => "Memory card",
            Tab::Game => t("Jogo", "Game"),
            Tab::Support => t("Suporte", "Support"),
        }
    }
}

/// Called when the screen opens: the open section gets its own `on_enter`.
pub fn on_enter(this: &mut Launcher, cx: &mut Context<Launcher>) {
    enter(this, this.settings_tab, cx);
}

/// Called when the screen closes.
pub fn on_leave(this: &mut Launcher) {
    leave(this, this.settings_tab);
}

/// Leaving Controls cancels a pending capture: otherwise a pad press within 10 s rebinds a
/// button from another section.
fn leave(this: &mut Launcher, tab: Tab) {
    if tab == Tab::Controls {
        super::controls::on_leave(this);
    }
}

fn enter(this: &mut Launcher, tab: Tab, cx: &mut Context<Launcher>) {
    match tab {
        Tab::Video => this.luts = crate::luts::list(&this.backend.root),
        Tab::Controls => super::controls::on_enter(this, cx),
        Tab::Card => super::card::on_enter(this, cx),
        Tab::Game => super::game::on_enter(this, cx),
        _ => {}
    }
}

/// The section `by` places away in the sidebar's order, round the ends: the controller's LB and
/// RB (#273).
pub fn step(this: &mut Launcher, by: i8, cx: &mut Context<Launcher>) {
    let at = Tab::ALL
        .iter()
        .position(|&tab| tab == this.settings_tab)
        .unwrap_or(0);
    let count = Tab::ALL.len() as isize;
    let next = (at as isize + isize::from(by)).rem_euclid(count) as usize;
    open(this, Tab::ALL[next], cx);
}

fn open(this: &mut Launcher, tab: Tab, cx: &mut Context<Launcher>) {
    if tab == this.settings_tab {
        return;
    }
    leave(this, this.settings_tab);
    this.settings_tab = tab;
    this.error = None;
    this.notice = None;
    enter(this, tab, cx);
    cx.notify();
}

/// The sidebar is a panel floating inside the window, as in macOS 26: inset from the top, left
/// and bottom edges, with the traffic lights and its toggle in its top row. Its width open, and
/// collapsed to its icons; collapsed it still holds the traffic lights with a gap before its edge.
const INSET: f32 = 8.;
const SIDEBAR_W: f32 = 212.;
const SIDEBAR_COLLAPSED_W: f32 = 88.;
const SIDEBAR_RADIUS: f32 = 14.;

/// Where the traffic lights are, on every screen: inside the Settings panel's top-left corner,
/// and in the same place over Home's photo so they do not move between screens. They are about
/// 60 points wide and 14 high.
pub const LIGHTS: (f32, f32) = (INSET + 14., INSET + 14.);
/// The traffic lights' centre line, which the toggle and the breadcrumb share.
const TOP_ROW_Y: f32 = LIGHTS.1 + 7.;

/// The toggle's gap to the open panel's top and right edges: the same on both sides, so its
/// hover sits square in the panel's corner, with its radius concentric to the panel's.
const TOGGLE_PAD: f32 = 8.;
/// The toggle's side (its hover is square), centred on the traffic lights' line.
const TOGGLE: f32 = 2. * (TOP_ROW_Y - INSET - TOGGLE_PAD);
const TOGGLE_Y: f32 = TOP_ROW_Y - TOGGLE / 2.;
const TOGGLE_RADIUS: f32 = SIDEBAR_RADIUS - TOGGLE_PAD;

fn panel_width(collapsed: bool) -> f32 {
    if collapsed {
        SIDEBAR_COLLAPSED_W
    } else {
        SIDEBAR_W
    }
}

/// The room the sidebar takes from the left edge, its inset included.
pub fn sidebar_width(collapsed: bool) -> f32 {
    INSET + panel_width(collapsed)
}

/// How open the sidebar is, 0 collapsed to 1 open: during the [`FOLD`] after the toggle it
/// eases between the two, like the foldable panels.
fn openness(this: &Launcher) -> f32 {
    let collapsed = this.backend.settings.sidebar_collapsed;
    let eased = match this.sidebar_moved {
        Some(at) if at.elapsed() < FOLD => {
            ease_in_out(at.elapsed().as_secs_f32() / FOLD.as_secs_f32())
        }
        _ => 1.,
    };
    if collapsed { 1. - eased } else { eased }
}

/// Still collapsing or expanding: the window draws the next frame.
pub fn sidebar_moving(this: &Launcher) -> bool {
    this.sidebar_moved.is_some_and(|at| at.elapsed() < FOLD)
}

/// The time fraction at which [`ease_in_out`] reaches `eased`, so a reversed toggle carries on
/// from the same width.
fn eased_back(eased: f32) -> f32 {
    let (mut lo, mut hi) = (0f32, 1f32);
    for _ in 0..20 {
        let mid = (lo + hi) / 2.;
        if ease_in_out(mid) < eased {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (lo + hi) / 2.
}

fn lerp(from: f32, to: f32, k: f32) -> f32 {
    from + (to - from) * k
}

/// The sections down the left: back to Home on top, the sections, and the app's version at the
/// bottom. Collapsed, each icon names itself in a tooltip. The toggle that collapses it is the
/// [`toolbar`]'s, on the traffic lights' line.
pub fn sidebar(this: &Launcher, p: &Palette, cx: &mut Context<Launcher>) -> gpui::Div {
    let k = openness(this);
    let width = lerp(SIDEBAR_COLLAPSED_W, SIDEBAR_W, k);
    let inner = width - 2. - 24.;
    let current = this.settings_tab;
    let back = item(
        p,
        "settings-back",
        Icon::Back,
        t("Início", "Home"),
        false,
        false,
        k,
        inner,
    )
    .on_click(cx.listener(|this, _, _, cx| this.go(Screen::Home, cx)));
    let sections = Tab::ALL.into_iter().map(|tab| {
        item(
            p,
            SharedString::from(format!("settings-tab-{tab:?}")),
            tab.icon(),
            tab.label(),
            tab == current,
            tab == Tab::Card && this.backend.settings.is_new(NEW_PROGRESS_EDITOR),
            k,
            inner,
        )
        .on_click(cx.listener(move |this, _, _, cx| open(this, tab, cx)))
    });
    // Collapsed the icons sit straight on the window: the white panel fades in as it opens.
    let mut bg = p.panel;
    bg.a *= k;
    let mut edge = p.line;
    edge.a *= k;
    let panel = div()
        .flex()
        .flex_col()
        .h_full()
        .w(px(width))
        .overflow_hidden()
        .rounded(px(SIDEBAR_RADIUS))
        .border_1()
        .border_color(edge)
        .bg(bg)
        // The first row starts under the traffic lights and the open panel's toggle, at the same
        // height open or collapsed, so the icons never move up or down.
        .pt(px(TOGGLE_Y + TOGGLE + 10. - INSET))
        .pb(px(12.))
        .px(px(12.))
        .gap(px(4.))
        .child(back)
        .child(div().h(px(14.)))
        .children(sections)
        .child(div().flex_1())
        .child(about(this, p, k, inner, cx));
    div()
        .flex_none()
        .h_full()
        .pt(px(INSET))
        .pb(px(INSET))
        .pl(px(INSET))
        .child(panel)
}

/// The button that collapses or expands the sidebar.
fn sidebar_toggle(
    p: &Palette,
    collapsed: bool,
    cx: &mut Context<Launcher>,
) -> gpui::Stateful<gpui::Div> {
    let label = if collapsed {
        t("Expandir a barra", "Expand Sidebar")
    } else {
        t("Recolher a barra", "Collapse Sidebar")
    };
    // On the white panel open, on the grey window collapsed.
    let hover_bg = if collapsed { p.line } else { p.panel_2 };
    div()
        .id("settings-sidebar-toggle")
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(TOGGLE))
        .rounded(px(TOGGLE_RADIUS))
        .cursor_pointer()
        .hover(move |style| style.bg(hover_bg))
        .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
        .child(
            img(crate::art::icon(
                if collapsed {
                    Icon::Expand
                } else {
                    Icon::Collapse
                },
                Shade::Muted,
            ))
            .size(px(18.)),
        )
        .on_click(cx.listener(|this, _, _, cx| {
            // Reversing mid-way starts from where it is.
            let k = openness(this);
            let collapsing = !this.backend.settings.sidebar_collapsed;
            let done = if collapsing { 1. - k } else { k };
            this.sidebar_moved = Some(Instant::now() - FOLD.mul_f32(eased_back(done)));
            change(this, cx, |s| s.sidebar_collapsed = !s.sidebar_collapsed)
        }))
}

/// The title bar's controls, over the drag strip so they take clicks: the sidebar's toggle and
/// the breadcrumb (Settings > the section). Each is only as wide as its content, so the rest of
/// the strip still moves the window. `fullscreen` is the window's state: macOS hides the traffic
/// lights there.
pub fn toolbar(
    this: &Launcher,
    p: &Palette,
    fullscreen: bool,
    cx: &mut Context<Launcher>,
) -> Vec<AnyElement> {
    let collapsed = this.backend.settings.sidebar_collapsed;
    let k = openness(this);
    // Open, the toggle is in the panel's top right. Collapsed, the panel only has room for the
    // traffic lights, so it sits just past the panel's edge, before the breadcrumb; in
    // fullscreen there are no lights, so it takes their place, centred over the icons' column,
    // and the breadcrumb starts past the panel's edge as it does open.
    let (toggle_closed, crumb_closed) = if fullscreen {
        (
            INSET + 1. + 12. + (ITEM - TOGGLE) / 2.,
            sidebar_width(true) + 20.,
        )
    } else {
        (
            sidebar_width(true) + 8.,
            sidebar_width(true) + 8. + TOGGLE + 8.,
        )
    };
    let toggle_x = lerp(toggle_closed, INSET + SIDEBAR_W - TOGGLE_PAD - TOGGLE, k);
    let crumb_x = lerp(crumb_closed, sidebar_width(false) + 20., k);
    let breadcrumb = div()
        .absolute()
        .top(px(TOGGLE_Y))
        .left(px(crumb_x))
        .h(px(TOGGLE))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.))
        .text_size(px(13.))
        .child(muted(p, t("Ajustes", "Settings")))
        .child(img(crate::art::icon(Icon::Closed, Shade::Muted)).size(px(14.)))
        .child(div().text_color(p.text).child(this.settings_tab.label()));
    let toggle = sidebar_toggle(p, collapsed, cx)
        .absolute()
        .top(px(TOGGLE_Y))
        .left(px(toggle_x));
    vec![any(toggle), any(breadcrumb)]
}

/// The foot of the sidebar: an (i) in the icons' column and, open, the version and build beside
/// it, faint; it grows with the panel like the rows above (`k` and `inner` as in [`item`]).
/// Clicked it opens a popover above it with the app, its version and build, the DEV badge for a repository engine,
/// the full versions (the commit, the build the game was installed with) and a button that
/// copies them for a problem report.
fn about(
    this: &Launcher,
    p: &Palette,
    k: f32,
    inner: f32,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let lines: Vec<SharedString> = super::home::version_lines(this)
        .into_iter()
        .map(SharedString::from)
        .collect();
    let build = this
        .backend
        .build
        .as_ref()
        .map_or("?".to_string(), |b| b.number.to_string());
    let short: SharedString = format!("{} · {build}", env!("CARGO_PKG_VERSION")).into();
    let dev = matches!(this.backend.engine, Engine::Source(_));
    let launcher = cx.entity().downgrade();
    let palette = *p;
    let trigger = Button::new("settings-about")
        .ghost()
        // The controller starts in the section's content, not in the sidebar.
        .tab_stop(false)
        .accessibility_label(t("Sobre", "About"))
        .tooltip(t("Sobre", "About"))
        .h(px(ITEM))
        .w(px(lerp(ITEM, inner, k)))
        // The icon keeps its place, open or collapsed, as in the rows above.
        .px(px((ITEM - 18.) / 2.))
        .rounded(px(ITEM_RADIUS))
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(12.))
                .child(
                    img(crate::art::icon(Icon::Info, Shade::Muted))
                        .flex_none()
                        .size(px(18.)),
                )
                .when(k > 0., |row| {
                    row.child(
                        div()
                            .min_w_0()
                            .whitespace_nowrap()
                            .text_size(px(12.))
                            .text_color(p.muted)
                            .opacity(k)
                            .child(short.clone()),
                    )
                }),
        );
    any(Popover::new("settings-about-popover")
        .anchor(Anchor::BottomLeft)
        .offset(px(6.))
        // The launcher's corners, like the sidebar and the cards.
        .rounded(px(SIDEBAR_RADIUS))
        .trigger(trigger)
        .content(move |_, _, cx| {
            let p = &palette;
            let copied = lines.join("\n");
            let launcher = launcher.clone();
            let popover = cx.entity().downgrade();
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .w(px(300.))
                .p(px(4.))
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(p.text)
                        .font_weight(FontWeight::MEDIUM)
                        .child(t("Gran Turismo 4 para macOS", "Gran Turismo 4 for macOS")),
                )
                .child(version_row(p, short.clone(), dev))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .mt(px(6.))
                        .pt(px(8.))
                        .border_t_1()
                        .border_color(p.line)
                        .text_size(px(12.))
                        .line_height(px(17.))
                        .text_color(p.muted)
                        .children(lines.clone()),
                )
                .child(
                    // A row, so the button is only as wide as its label.
                    div().flex().flex_row().mt(px(8.)).child(
                        ui::button("settings-about-copy", t("Copiar", "Copy")).on_click(
                            move |_, window, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
                                let _ = launcher.update(cx, |this, cx| {
                                    this.show_notice(
                                        t("Versões copiadas.", "Versions copied."),
                                        cx,
                                    );
                                });
                                let _ = popover.update(cx, |state, cx| state.dismiss(window, cx));
                            },
                        ),
                    ),
                )
        }))
}

/// `0.1.0 · 161`, with a DEV badge when the engine is the repository (`cargo run`) and not the
/// app's kit.
fn version_row(p: &Palette, short: SharedString, dev: bool) -> gpui::Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.))
        .child(small(p, short))
        .when(dev, |row| row.child(badge(p, "DEV")))
}

/// A small red tag after a name: DEV for a repository engine, BETA for an option still being tuned.
fn badge(p: &Palette, label: &'static str) -> gpui::Div {
    div()
        .flex_none()
        .px(px(5.))
        .rounded(px(4.))
        .bg(p.accent)
        .text_color(gpui::white())
        .text_size(px(10.))
        .font_weight(FontWeight::BOLD)
        .child(label)
}

/// One sidebar row: the icon and, open, the name; the open section is the ink pill. Collapsed
/// (`k` 0) it is a square around the icon; open (`k` 1) it spans the `inner` width with the name
/// after the icon, and in between it eases from one to the other. It always starts at the
/// column's left edge, under the traffic lights, so the icons never move sideways.
#[allow(
    clippy::too_many_arguments,
    reason = "a row is drawn from all of its parts at once"
)]
fn item(
    p: &Palette,
    id: impl Into<gpui::ElementId>,
    icon: Icon,
    label: &'static str,
    active: bool,
    new: bool,
    k: f32,
    inner: f32,
) -> gpui::Stateful<gpui::Div> {
    // On the white panel open, on the grey window collapsed.
    let hover_bg = if k < 0.5 { p.line } else { p.panel_2 };
    let hover_text = p.text;
    let shade = if active { Shade::White } else { Shade::Muted };
    let width = lerp(ITEM, inner, k);
    div()
        .id(id)
        .flex()
        .flex_row()
        .flex_none()
        .relative()
        .items_center()
        .gap(px(12.))
        .h(px(ITEM))
        .w(px(width))
        // The icon keeps its place, open or collapsed: only the row's width changes.
        .pl(px((ITEM - 18.) / 2.))
        .overflow_hidden()
        .rounded(px(ITEM_RADIUS))
        .cursor_pointer()
        .text_size(px(14.))
        .when(k == 0., |row| {
            row.tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
        })
        .map(|row| {
            if active {
                row.bg(p.ink)
                    .text_color(gpui::white())
                    .font_weight(FontWeight::MEDIUM)
            } else {
                row.text_color(p.muted)
                    .hover(move |style| style.bg(hover_bg).text_color(hover_text))
            }
        })
        .child(img(crate::art::icon(icon, shade)).flex_none().size(px(18.)))
        // On the icon's top right corner, so it shows collapsed too.
        .when(new, |row| {
            row.child(
                new_dot(p)
                    .absolute()
                    .left(px((ITEM - 18.) / 2. + 15.))
                    .top(px((ITEM - 18.) / 2. - 2.)),
            )
        })
        .when(k > 0., |row| {
            row.child(
                div()
                    .min_w_0()
                    .flex_none()
                    .whitespace_nowrap()
                    .opacity(k)
                    .child(label),
            )
        })
}

/// The dot that marks something new: a sidebar section or a panel title.
pub(crate) fn new_dot(p: &Palette) -> gpui::Div {
    div().flex_none().size(px(6.)).rounded_full().bg(p.accent)
}

/// A sidebar row's height, and its side collapsed.
const ITEM: f32 = 36.;
/// A sidebar row's corners.
const ITEM_RADIUS: f32 = 9.;

pub fn render(
    this: &mut Launcher,
    p: &Palette,
    _window: &mut Window,
    cx: &mut Context<Launcher>,
) -> Vec<AnyElement> {
    match this.settings_tab {
        Tab::Video => video(this, p, cx),
        Tab::Controls => super::controls::render(this, p, _window, cx),
        Tab::Card => super::card::render(this, p, _window, cx),
        Tab::Game => super::game::render(this, p, cx),
        Tab::Support => super::support::render(this, p, cx),
    }
}

/// What most players change first, in panels that start folded: how sharp (resolution), how big
/// (fullscreen) and what shape (widescreen, and filling a 16:10 screen in races). The image options that
/// stay on their defaults for almost everyone fold under Advanced, with a line saying which
/// are on. Each option says in one line what it does; the (i) beside its name adds what the
/// line leaves out. The game reads the settings when it opens, which only needs saying while
/// it is open.
fn video(this: &Launcher, p: &Palette, cx: &mut Context<Launcher>) -> Vec<AnyElement> {
    let settings = this.backend.settings.clone();
    let mut out = Vec::new();
    if this.backend.busy == Busy::Playing {
        out.push(any(note(
            p,
            Tone::Info,
            t(
                "O jogo está aberto: as mudanças valem na próxima vez que ele abrir.",
                "The game is open: changes apply the next time it opens.",
            ),
        )
        .my(px(0.))));
    }
    out.push(resolution(this, p, &settings, cx));
    let mut display = vec![
        toggle(
            p,
            "fullscreen",
            t("Tela cheia", "Fullscreen"),
            t(
                "Abre o jogo em tela cheia.",
                "Opens the game in fullscreen.",
            ),
            t(
                "Durante o jogo, F11 ou o menu (Esc) alternam entre janela e tela cheia.",
                "While playing, F11 or the menu (Esc) switch between window and fullscreen.",
            ),
            settings.fullscreen,
            true,
            |s, on| s.fullscreen = on,
            cx,
        ),
        toggle(
            p,
            "widescreen",
            "Widescreen",
            t("Janela e imagem em 16:9.", "16:9 window and picture."),
            t(
                "O jogo desenha em 16:9 mesmo com o save em 4:3, e o save não muda.",
                "The game draws in 16:9 even with a 4:3 save, and the save does not change.",
            ),
            settings.widescreen,
            true,
            |s, on| s.widescreen = on,
            cx,
        ),
    ];
    // Filling the screen needs the 16:9 picture, so it shows under widescreen only when it is on.
    if settings.widescreen {
        display.push(any(div().pl(px(20.)).child(toggle(
            p,
            "fill-screen",
            t("Preencher a tela nas corridas", "Fill the screen in races"),
            t(
                "Numa tela 16:10, como a do MacBook, a corrida ocupa a tela toda.",
                "On a 16:10 screen, such as a MacBook's, races use the whole screen.",
            ),
            t(
                "O 3D mostra mais em cima e embaixo; o HUD, o texto e o retrovisor ficam como em \
                 16:9. Menus, vídeos e o modo foto continuam com faixas. Uma mudança vale na \
                 corrida seguinte.",
                "The 3D shows more above and below; the HUD, text and mirror stay as in 16:9. \
                 Menus, movies and photo mode keep their bars. A change applies from the next \
                 race.",
            ),
            settings.fill_screen,
            true,
            |s, on| s.fill_screen = on,
            cx,
        ))));
    }
    display.push(option_row(
        p,
        "text-font",
        t("Fonte do texto", "Text font"),
        match settings.text_font {
            TextFont::Original => t(
                "A letra do próprio GT4, nítida.",
                "GT4's own lettering, sharp.",
            ),
            TextFont::Outfit => t(
                "Os menus e o HUD na fonte do launcher.",
                "Menus and HUD in the launcher's font.",
            ),
        },
        t(
            "As duas são desenhadas a partir do seu disco, nos espaços e no espaçamento do GT4. O \
             Outfit não tem itálico: os números do HUD ficam retos. Na primeira vez com o \
             Outfit, o texto é preparado em cerca de meio minuto antes do jogo abrir.",
            "Both are drawn from your disc, in GT4's boxes and spacing. Outfit has no italic: the \
             HUD's numbers stand upright. The first time with Outfit, the text is prepared in \
             about half a minute before the game opens.",
        ),
        text_font_menu(p, &settings, cx),
    ));
    let mut shown = vec![
        if settings.fullscreen {
            t("Tela cheia", "Fullscreen")
        } else {
            t("Janela", "Window")
        },
        if settings.widescreen {
            "Widescreen"
        } else {
            "4:3"
        },
    ];
    if settings.text_font != TextFont::Original {
        shown.push(settings.text_font.label());
    }
    out.push(fold(
        p,
        "video-display",
        Icon::Video,
        t("Tela", "Display"),
        shown.join(" · "),
        &this.video_display,
        video_folds,
        1,
        display,
        cx,
    ));
    out.push(colour(this, p, &settings, cx));
    out.push(effects(this, p, &settings, cx));
    out.push(advanced(this, p, &settings, cx));
    out
}

/// Video's panels, in order: one open folds the others.
fn video_folds(this: &mut Launcher) -> Vec<&mut Fold> {
    vec![
        &mut this.video_resolution,
        &mut this.video_display,
        &mut this.video_color,
        &mut this.video_effects,
        &mut this.video_advanced,
    ]
}

/// Colour grading (#246): the LUT the game's picture is shown through, from the player's `.cube`
/// files in `luts/`, its intensity, the saturation (#253, with or without a LUT) and the folder. Off
/// by default; the game's menu (Esc) has the same three rows to compare while driving, without
/// keeping them.
fn colour(
    this: &Launcher,
    p: &Palette,
    settings: &Settings,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let chosen = settings.lut.as_deref();
    let found = chosen.and_then(|file| this.luts.iter().find(|lut| lut.file == file));
    let hint: String = match (chosen, found) {
        (Some(file), None) => tr!(
            "{} não está na pasta luts: o jogo abre sem LUT.",
            "{} is not in the luts folder: the game opens without a LUT.",
            file
        ),
        (Some(_), Some(lut)) if lut.problem.is_some() => tr!(
            "Este arquivo não serve ({}): o jogo abre sem LUT.",
            "This file does not work ({}): the game opens without a LUT.",
            lut.problem.as_deref().unwrap_or("")
        ),
        (None, _) if this.luts.is_empty() => t(
            "Ponha arquivos .cube na pasta luts para escolher um aqui.",
            "Put .cube files in the luts folder to choose one here.",
        )
        .into(),
        _ => t(
            "Muda as cores da imagem do jogo, como um filtro de cor.",
            "Changes the colours of the game's picture, like a colour filter.",
        )
        .into(),
    };
    let mut rows = vec![option_row(
        p,
        "lut",
        "LUT",
        hint,
        t(
            "Arquivos .cube 3D (17, 33 ou 65 pontos) feitos para imagens Rec.709. LUTs de \
                 conversão de câmera (S-Log, V-Log, LogC para Rec.709) esperam uma imagem log e \
                 deixam o jogo lavado. Vídeos e corridas mudam; o menu do jogo não. No menu do \
                 jogo (Esc), em Tela, dá para trocar a LUT e a intensidade jogando; a escolha \
                 guardada é a daqui.",
            "3D .cube files (17, 33 or 65 points) made for Rec.709 pictures. Camera \
                 conversion LUTs (S-Log, V-Log, LogC to Rec.709) expect a log picture and wash \
                 the game out. Movies and races change; the game's menu does not. The game's \
                 menu (Esc) has the LUT and the intensity under Display, to switch them while \
                 playing; the choice kept is the one here.",
        ),
        lut_menu(p, &this.luts, chosen, cx),
    )];
    // The intensity adjusts the LUT, so it shows under it, set in, only while one is chosen.
    if chosen.is_some() {
        rows.push(any(div().pl(px(20.)).child(option_row(
            p,
            "lut-amount",
            t("Intensidade", "Intensity"),
            t(
                "Quanto da LUT aparece sobre a imagem original.",
                "How much of the LUT shows over the original picture.",
            ),
            t(
                "Em 100% a imagem é a da LUT; abaixo disso, uma mistura com a original.",
                "At 100% the picture is the LUT's; below that, a mix with the original.",
            ),
            amount_menu(p, settings, cx),
        ))));
    }
    rows.extend([
        option_row(
            p,
            "saturation",
            t("Saturação", "Saturation"),
            t(
                "A força das cores, com ou sem LUT.",
                "How strong the colours are, with or without a LUT.",
            ),
            t(
                "100% deixa as cores como estão. Acima disso sobem mais as cores apagadas e menos \
                 as que já são fortes, para não estourar; abaixo, todas perdem cor por igual. \
                 Vem depois da LUT. O menu do jogo (Esc) também tem, em Tela.",
                "100% leaves the colours as they are. Above that the dull colours rise most and \
                 the strong ones least, so they do not clip; below it, all lose colour alike. It \
                 comes after the LUT. The game's menu (Esc) has it too, under Display.",
            ),
            saturation_menu(p, settings, cx),
        ),
        option_row(
            p,
            "lut-folder",
            t("Pasta das LUTs", "LUT folder"),
            t(
                "Os arquivos .cube ficam na pasta de dados do jogo.",
                "The .cube files live in the game's data folder.",
            ),
            t(
                "A pasta luts dentro da pasta de dados do GT4. A lista aqui se atualiza quando \
                 o launcher volta para a frente.",
                "The luts folder inside GT4's data folder. The list here updates when the \
                 launcher comes back to the front.",
            ),
            any(
                ui::button("lut-folder-open", t("Abrir pasta", "Open folder")).on_click(
                    cx.listener(|this, _, _, cx| {
                        let result = crate::luts::open_folder(&this.backend.root);
                        this.luts = crate::luts::list(&this.backend.root);
                        this.attempt(result, cx);
                    }),
                ),
            ),
        ),
    ]);
    let mut summary = match chosen {
        Some(file) => format!("{} · {}%", crate::luts::name(file), settings.lut_amount()),
        None => t("Desligada", "Off").to_string(),
    };
    if settings.saturation() != 100 {
        summary += &tr!(
            " · saturação {}%",
            " · saturation {}%",
            settings.saturation()
        );
    }
    fold(
        p,
        "video-colour",
        Icon::Sliders,
        t("Cor", "Colour"),
        summary,
        &this.video_color,
        video_folds,
        2,
        rows,
        cx,
    )
}

/// The window pass's effects (#252): sharpen, vignette, film grain and CRT, each from Off to 100%,
/// in the order the game applies them, after the colours. Off by default; the game's menu (Esc)
/// has the same four rows to compare while driving, without keeping them.
fn effects(
    this: &Launcher,
    p: &Palette,
    settings: &Settings,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let rows = vec![
        option_row(
            p,
            "sharpen",
            t("Nitidez", "Sharpen"),
            t(
                "Realça os detalhes da imagem.",
                "Brings out the picture's detail.",
            ),
            t(
                "Adaptativa: puxa mais as texturas que as bordas fortes e as áreas lisas, para \
                 não criar halos. O MetalFX (em Avançado) já deixa a imagem mais nítida; com \
                 ele ligado, comece baixo.",
                "Adaptive: it pushes textures more than hard edges and flat areas, so it does \
                 not draw halos. MetalFX (under Advanced) already sharpens; with it on, start \
                 low.",
            ),
            effect_menu(
                p,
                "sharpen-menu",
                t("nitidez", "sharpen"),
                settings.sharpen,
                |s, v| s.sharpen = v,
                cx,
            ),
        ),
        option_row(
            p,
            "vignette",
            t("Vinheta", "Vignette"),
            t(
                "Escurece os cantos da imagem.",
                "Darkens the corners of the picture.",
            ),
            t(
                "Redonda na tela, em qualquer proporção. O HUD nos cantos também escurece.",
                "Round on the screen, at any shape. The HUD in the corners darkens too.",
            ),
            effect_menu(
                p,
                "vignette-menu",
                t("vinheta", "vignette"),
                settings.vignette,
                |s, v| s.vignette = v,
                cx,
            ),
        ),
        option_row(
            p,
            "grain",
            t("Granulação", "Film grain"),
            t(
                "Um grão de filme que muda a cada quadro.",
                "Film grain that changes every frame.",
            ),
            t(
                "Ruído de brilho, mais fraco nas partes claras. Cobre a imagem toda, HUD \
                 incluído.",
                "Brightness noise, weaker in the bright parts. It covers the whole picture, \
                 the HUD included.",
            ),
            effect_menu(
                p,
                "grain-menu",
                t("granulação", "film grain"),
                settings.grain,
                |s, v| s.grain = v,
                cx,
            ),
        ),
        option_row(
            p,
            "crt",
            "CRT",
            t(
                "Linhas de varredura e a máscara de uma TV de tubo.",
                "Scanlines and a tube TV's mask.",
            ),
            t(
                "As linhas seguem as linhas do jogo. Com menos de 3 pixels da tela por linha do \
                 jogo, como em 1080p, elas não ficam regulares e somem; a máscara fica. Em 1440p \
                 e 4K aparecem as duas.",
                "The lines follow the game's lines. With fewer than 3 screen pixels per game \
                 line, as at 1080p, they cannot be even and fade out; the mask stays. At 1440p \
                 and 4K both show.",
            ),
            effect_menu(p, "crt-menu", "CRT", settings.crt, |s, v| s.crt = v, cx),
        ),
    ];
    let on = settings.effects();
    let summary = if on.is_empty() {
        t("Desligados", "Off").to_string()
    } else {
        on.iter()
            .map(|&(name, value)| {
                let label = match name {
                    "sharpen" => t("Nitidez", "Sharpen"),
                    "vignette" => t("Vinheta", "Vignette"),
                    "grain" => t("Granulação", "Grain"),
                    _ => "CRT",
                };
                format!("{label} {value}%")
            })
            .collect::<Vec<_>>()
            .join(" · ")
    };
    fold(
        p,
        "video-effects",
        Icon::Sparkles,
        t("Efeitos", "Effects"),
        summary,
        &this.video_effects,
        video_folds,
        3,
        rows,
        cx,
    )
}

/// An effect's menu: Off, then 10% to 100% in steps of 10.
fn effect_menu(
    p: &Palette,
    id: &'static str,
    name: &'static str,
    current: u32,
    set: fn(&mut Settings, u32),
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let muted = p.muted;
    let current = current.min(100);
    let launcher = cx.entity();
    let label = |value: u32| {
        if value == 0 {
            t("Desligado", "Off").to_string()
        } else {
            format!("{value}%")
        }
    };
    any(menu_button(
        id,
        label(current),
        tr!("Mudar {}: {}", "Change {}: {}", name, label(current)),
        false,
    )
    .dropdown_menu(move |menu, _, _| {
        let mut menu = menu.min_w(px(140.)).max_h(px(360.)).scrollable(true);
        for value in (0..=10).map(|step| step * 10) {
            let launcher = launcher.clone();
            menu = menu.item(
                PopupMenuItem::element(move |_, _| {
                    menu_line(value == current, label(value), None, muted)
                })
                .on_click(move |_, _, cx| {
                    launcher.update(cx, |this, cx| change(this, cx, |s| set(s, value)));
                }),
            );
        }
        menu
    }))
}

/// A button with the current choice and the launcher's caret, for a dropdown menu.
fn menu_button(id: &'static str, label: String, accessibility: String, disabled: bool) -> Button {
    Button::new(id)
        .accessibility_label(accessibility)
        .disabled(disabled)
        .rounded(px(9.))
        .h(px(34.))
        .pl(px(14.))
        .pr(px(10.))
        .min_w(px(112.))
        .max_w(px(240.))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.))
                .w_full()
                .min_w_0()
                .child(div().text_size(px(14.)).truncate().child(label))
                .child(
                    img(crate::art::icon(Icon::Open, Shade::Muted))
                        .flex_none()
                        .size(px(15.)),
                ),
        )
}

/// A menu line: the check on the chosen one, the text, and a muted detail on the right.
fn menu_line(chosen: bool, text: String, detail: Option<String>, muted: gpui::Hsla) -> gpui::Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.))
        .w_full()
        .child(div().flex_none().size(px(15.)).when(chosen, |slot| {
            slot.child(img(crate::art::icon(Icon::Check, Shade::Ink)).size(px(15.)))
        }))
        .child(div().flex_1().child(text))
        .when_some(detail, |line, detail| {
            line.child(div().text_size(px(12.)).text_color(muted).child(detail))
        })
}

/// The LUT's menu: Off, then every `.cube` of the folder; a file whose header the game would not
/// take is listed, greyed, with the reason.
fn lut_menu(
    p: &Palette,
    luts: &[crate::luts::Lut],
    chosen: Option<&str>,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let muted = p.muted;
    let launcher = cx.entity();
    let label = chosen
        .map(|file| crate::luts::name(file).to_string())
        .unwrap_or_else(|| t("Desligada", "Off").to_string());
    let chosen = chosen.map(str::to_string);
    let luts = luts.to_vec();
    any(menu_button(
        "lut-menu",
        label.clone(),
        tr!("Mudar a LUT: {}", "Change LUT: {}", label),
        false,
    )
    .dropdown_menu(move |menu, _, _| {
        let mut menu = menu.min_w(px(260.)).max_h(px(360.)).scrollable(true);
        let off = launcher.clone();
        let none = chosen.is_none();
        menu = menu.item(
            PopupMenuItem::element(move |_, _| {
                menu_line(none, t("Desligada", "Off").to_string(), None, muted)
            })
            .on_click(move |_, _, cx| {
                off.update(cx, |this, cx| change(this, cx, |s| s.lut = None));
            }),
        );
        for lut in &luts {
            let launcher = launcher.clone();
            let file = lut.file.clone();
            let name = lut.name().to_string();
            let problem = lut.problem.clone();
            let on = chosen.as_deref() == Some(file.as_str());
            let unusable = problem.is_some();
            menu = menu.item(
                PopupMenuItem::element(move |_, _| {
                    menu_line(on, name.clone(), problem.clone(), muted)
                })
                .disabled(unusable)
                .on_click(move |_, _, cx| {
                    let file = file.clone();
                    launcher.update(cx, |this, cx| change(this, cx, |s| s.lut = Some(file)));
                }),
            );
        }
        menu
    }))
}

/// The intensity's menu, 100% down to 10% in steps of 10.
fn amount_menu(p: &Palette, settings: &Settings, cx: &mut Context<Launcher>) -> AnyElement {
    let muted = p.muted;
    let current = settings.lut_amount();
    let launcher = cx.entity();
    any(menu_button(
        "lut-amount-menu",
        format!("{current}%"),
        tr!("Mudar a intensidade: {}%", "Change intensity: {}%", current),
        false,
    )
    .dropdown_menu(move |menu, _, _| {
        let mut menu = menu.min_w(px(140.));
        for amount in (1..=10).rev().map(|step| step * 10) {
            let launcher = launcher.clone();
            menu = menu.item(
                PopupMenuItem::element(move |_, _| {
                    menu_line(amount == current, format!("{amount}%"), None, muted)
                })
                .on_click(move |_, _, cx| {
                    launcher.update(cx, |this, cx| change(this, cx, |s| s.lut_amount = amount));
                }),
            );
        }
        menu
    }))
}

/// The saturation's menu, 150% down to 50% in steps of 10.
fn saturation_menu(p: &Palette, settings: &Settings, cx: &mut Context<Launcher>) -> AnyElement {
    let muted = p.muted;
    let current = settings.saturation();
    let launcher = cx.entity();
    any(menu_button(
        "saturation-menu",
        format!("{current}%"),
        tr!("Mudar a saturação: {}%", "Change saturation: {}%", current),
        false,
    )
    .dropdown_menu(move |menu, _, _| {
        let mut menu = menu.min_w(px(140.)).max_h(px(360.)).scrollable(true);
        for saturation in (5..=15).rev().map(|step| step * 10) {
            let launcher = launcher.clone();
            menu = menu.item(
                PopupMenuItem::element(move |_, _| {
                    menu_line(saturation == current, format!("{saturation}%"), None, muted)
                })
                .on_click(move |_, _, cx| {
                    launcher.update(cx, |this, cx| {
                        change(this, cx, |s| s.saturation = saturation)
                    });
                }),
            );
        }
        menu
    }))
}

/// The first panel: the resolution, with the size the game draws at in its header and one line
/// under the choice on what it costs.
fn resolution(
    this: &Launcher,
    p: &Palette,
    settings: &Settings,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let chosen = settings.resolution;
    let summary = format!(
        "{} · {}",
        chosen.label(),
        chosen.internal_size(settings.widescreen)
    );
    let rows = vec![option_row(
        p,
        "resolution-row",
        t("Resolução", "Resolution"),
        resolution_hint(chosen),
        t(
            "O tamanho em que o jogo é desenhado na GPU, com pelo menos as linhas da resolução \
             escolhida.",
            "The size the game is drawn at on the GPU, with at least the lines of the chosen \
             resolution.",
        ),
        resolution_menu(p, settings, cx),
    )];
    fold(
        p,
        "video-resolution",
        Icon::Scan,
        t("Resolução", "Resolution"),
        summary,
        &this.video_resolution,
        video_folds,
        0,
        rows,
        cx,
    )
}

/// The line under the resolution, for the chosen one.
fn resolution_hint(resolution: Resolution) -> &'static str {
    match resolution {
        Resolution::P1080 => t(
            "O padrão: nítido e leve para a GPU.",
            "The default: sharp and light on the GPU.",
        ),
        Resolution::P1440 => t(
            "Mais nítido, e pesa mais na GPU.",
            "Sharper, and heavier on the GPU.",
        ),
        Resolution::P2160 => t(
            "Desenha como 1440p e amplia com o MetalFX, para manter 60 fps.",
            "Drawn as 1440p and scaled up with MetalFX, to keep 60 fps.",
        ),
    }
}

/// A button with the chosen resolution; all three resolutions in its menu, each with the size the game
/// draws at, and a check on the chosen one. gpui-component's own caret and check are icons from an
/// asset source the launcher does not load, so both are the launcher's Lucide icons.
fn resolution_menu(p: &Palette, settings: &Settings, cx: &mut Context<Launcher>) -> AnyElement {
    let muted = p.muted;
    let current = settings.resolution;
    let widescreen = settings.widescreen;
    let launcher = cx.entity();
    any(Button::new("resolution")
        .accessibility_label(tr!(
            "Mudar a resolução: {}",
            "Change Resolution: {}",
            current.label()
        ))
        .rounded(px(9.))
        .h(px(34.))
        .pl(px(14.))
        .pr(px(10.))
        .min_w(px(112.))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.))
                .w_full()
                .child(div().text_size(px(14.)).child(current.label()))
                .child(img(crate::art::icon(Icon::Open, Shade::Muted)).size(px(15.))),
        )
        .dropdown_menu(move |menu, _, _| {
            let mut menu = menu.min_w(px(230.));
            for resolution in Resolution::ALL {
                let launcher = launcher.clone();
                let size = resolution.internal_size(widescreen);
                let chosen = resolution == current;
                menu = menu.item(
                    PopupMenuItem::element(move |_, _| {
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.))
                            .w_full()
                            .child(div().flex_none().size(px(15.)).when(chosen, |slot| {
                                slot.child(
                                    img(crate::art::icon(Icon::Check, Shade::Ink)).size(px(15.)),
                                )
                            }))
                            .child(div().flex_1().child(resolution.label()))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(muted)
                                    .child(size.clone()),
                            )
                    })
                    .on_click(move |_, _, cx| {
                        launcher.update(cx, |this, cx| {
                            change(this, cx, |s| s.resolution = resolution)
                        });
                    }),
                );
            }
            menu
        }))
}

/// A button with the chosen text font (#262); both in its menu, a check on the chosen one.
fn text_font_menu(p: &Palette, settings: &Settings, cx: &mut Context<Launcher>) -> AnyElement {
    let p = *p;
    let current = settings.text_font;
    let launcher = cx.entity();
    any(Button::new("text-font")
        .accessibility_label(tr!(
            "Mudar a fonte do texto: {}",
            "Change Text font: {}",
            current.label()
        ))
        .rounded(px(9.))
        .h(px(34.))
        .pl(px(14.))
        .pr(px(10.))
        .min_w(px(112.))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.))
                .w_full()
                .child(div().text_size(px(14.)).child(current.label()))
                .child(img(crate::art::icon(Icon::Open, Shade::Muted)).size(px(15.))),
        )
        .dropdown_menu(move |menu, _, _| {
            let mut menu = menu.min_w(px(160.));
            for font in TextFont::ALL {
                let launcher = launcher.clone();
                let chosen = font == current;
                menu = menu.item(
                    PopupMenuItem::element(move |_, _| {
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.))
                            .w_full()
                            .child(div().flex_none().size(px(15.)).when(chosen, |slot| {
                                slot.child(
                                    img(crate::art::icon(Icon::Check, Shade::Ink)).size(px(15.)),
                                )
                            }))
                            .child(div().flex_1().child(font.label()))
                            .when(font.beta(), |row| row.child(badge(&p, "BETA")))
                    })
                    .on_click(move |_, _, cx| {
                        launcher.update(cx, |this, cx| change(this, cx, |s| s.text_font = font));
                    }),
                );
            }
            menu
        }))
}

/// The image options past the console's picture, folded by default: the header names the ones
/// that are on, so their state shows without unfolding.
fn advanced(
    this: &Launcher,
    p: &Palette,
    settings: &Settings,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let on: Vec<&str> = [
        (settings.color32, t("Cor de 32 bits", "32-bit colour")),
        (settings.progressive, "480p"),
        (settings.upscale(), "MetalFX"),
    ]
    .into_iter()
    .filter_map(|(on, name)| on.then_some(name))
    .collect();
    let summary = if on.is_empty() {
        t("Como no PS2", "As on the PS2").to_string()
    } else {
        on.join(" · ")
    };
    let metalfx_forced = settings.resolution.metalfx();
    let options = {
        vec![
            toggle(
                p,
                "color32",
                t("Cor de 32 bits", "32-bit colour"),
                t(
                    "Corridas sem faixas nem pontilhado no céu e na pintura.",
                    "Races without banding or dither dots in skies and paint.",
                ),
                t(
                    "As corridas saem com 8 bits por cor, em vez dos 5 bits da tela do PS2. Os \
                     menus não mudam. Desligado, a imagem fica como no console.",
                    "Races show 8 bits per colour instead of the PS2 screen's 5. The menus do \
                     not change. Off, the picture stays as on the console.",
                ),
                settings.color32,
                true,
                |s, on| s.color32 = on,
                cx,
            ),
            toggle(
                p,
                "progressive",
                t("Progressivo (480p)", "Progressive (480p)"),
                t(
                    "Corridas em quadros inteiros, sem linhas dobradas.",
                    "Races in full frames, without doubled lines.",
                ),
                t(
                    "Usa o modo 480p do próprio jogo. Os menus do jogo seguem em 480i, e o save \
                     não muda.",
                    "Uses the game's own 480p mode. The game's menus stay 480i, and the save \
                     does not change.",
                ),
                settings.progressive,
                true,
                |s, on| s.progressive = on,
                cx,
            ),
            toggle(
                p,
                "metalfx",
                "MetalFX",
                if metalfx_forced {
                    t("Sempre ligado em 4K.", "Always on at 4K.")
                } else {
                    t(
                        "Bordas e texto mais definidos quando a janela é maior que a imagem.",
                        "Crisper edges and text when the window is larger than the picture.",
                    )
                },
                if metalfx_forced {
                    t(
                        "Em 4K o jogo desenha como 1440p e o MetalFX amplia até a tela.",
                        "At 4K the game draws as 1440p and MetalFX scales it up to the screen.",
                    )
                } else {
                    t(
                        "O ampliador da Apple. Não acrescenta detalhe como uma resolução maior.",
                        "Apple's upscaler. It does not add detail like a higher resolution does.",
                    )
                },
                settings.upscale(),
                !metalfx_forced,
                |s, on| s.metalfx = on,
                cx,
            ),
        ]
    };
    fold(
        p,
        "video-advanced",
        Icon::Sliders,
        t("Avançado", "Advanced"),
        summary,
        &this.video_advanced,
        video_folds,
        4,
        options,
        cx,
    )
}

/// A foldable panel's state, kept in [`Launcher`]: whether it is open, when that last changed
/// (the height animates for [`FOLD`] after it) and the height its options take open, measured
/// on each frame they are drawn.
pub struct Fold {
    pub open: bool,
    /// A dot after the title: the panel holds a feature the player has not looked at yet.
    pub new: bool,
    changed: Option<Instant>,
    /// Grows with each change, so each animation is a new element and starts from its beginning.
    turn: u32,
    height: Rc<Cell<f32>>,
}

impl Default for Fold {
    /// Folded.
    fn default() -> Fold {
        Fold::new(false)
    }
}

impl Fold {
    pub fn new(open: bool) -> Fold {
        Fold {
            open,
            new: false,
            changed: None,
            turn: 0,
            height: Rc::new(Cell::new(0.)),
        }
    }

    fn flip(&mut self) {
        self.open = !self.open;
        self.changed = Some(Instant::now());
        self.turn += 1;
    }

    /// Still unfolding or folding. Coming back to the screen later shows the panel as it is,
    /// without playing the last change again.
    fn moving(&self) -> bool {
        self.changed.is_some_and(|at| at.elapsed() < FOLD)
    }
}

/// Flips the panel at `slot` of its screen's `panels`. Opening one folds the one that was open,
/// so a screen shows at most one unfolded panel; folding the open one leaves all folded.
fn open_one(panels: Vec<&mut Fold>, slot: usize) {
    let opening = !panels[slot].open;
    for (i, panel) in panels.into_iter().enumerate() {
        if i == slot || (opening && panel.open) {
            panel.flip();
        }
    }
}

/// How long a panel takes to unfold or fold.
const FOLD: Duration = Duration::from_millis(240);

/// A panel that folds (`group` lists its screen's panels and `slot` is its place in it, so that
/// one open panel folds the others): its icon and title, a chevron and, folded, a line saying what is set;
/// unfolded, a hairline across the whole panel under the title, then the options. GPUI does not
/// animate an automatic height, so the options are measured as they are drawn (a canvas over
/// them) and the panel animates an explicit height between 0 and that, with the options fading
/// with it; at rest the height is automatic again.
#[allow(
    clippy::too_many_arguments,
    reason = "a row is drawn from all of its parts at once"
)]
pub(crate) fn fold(
    p: &Palette,
    id: &'static str,
    icon: Icon,
    title: &'static str,
    summary: String,
    state: &Fold,
    group: fn(&mut Launcher) -> Vec<&mut Fold>,
    slot: usize,
    children: Vec<AnyElement>,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let open = state.open;
    let header = div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.))
        .px(px(22.))
        .py(px(16.))
        .cursor_pointer()
        .map(|header| ui::pad_focus(header, p.panel_2))
        .on_click(cx.listener(move |this, _, _, cx| {
            open_one(group(this), slot);
            cx.notify();
        }))
        .child(
            img(crate::art::icon(icon, Shade::Muted))
                .flex_none()
                .size(px(16.)),
        )
        .child(
            div()
                .flex_1()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.muted)
                .child(title.to_uppercase())
                .when(state.new, |title| title.child(new_dot(p))),
        )
        .when(!open, |row| row.child(small(p, summary)))
        .child(
            img(crate::art::icon(
                if open { Icon::Open } else { Icon::Closed },
                Shade::Muted,
            ))
            .flex_none()
            .size(px(16.)),
        );
    let moving = state.moving();
    let measured = state.height.clone();
    // The options at their own height, with the canvas that measures them.
    let options = div()
        .relative()
        .flex_none()
        .border_t_1()
        .border_color(p.line)
        .px(px(22.))
        .pt(px(8.))
        .pb(px(10.))
        // Each option is a row the scroll can follow the controller's focus to.
        .children(
            children
                .into_iter()
                .enumerate()
                .map(|(i, row)| pad::reveal(format!("{id}-row-{i}"), row, cx)),
        )
        .child(
            canvas(
                move |bounds, _, _| measured.set(f32::from(bounds.size.height)),
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        );
    let body = (open || moving).then(|| {
        let clip = div().flex().flex_col().overflow_hidden().child(options);
        if !moving {
            return any(clip);
        }
        let height = state.height.clone();
        any(clip.with_animation(
            SharedString::from(format!("{id}-fold-{}", state.turn)),
            Animation::new(FOLD).with_easing(ease_in_out),
            move |clip, delta| {
                let shown = if open { delta } else { 1. - delta };
                clip.h(px(height.get() * shown)).opacity(shown)
            },
        ))
    });
    let header = pad::reveal(format!("{id}-header"), header, cx);
    any(div()
        .flex()
        .flex_col()
        .bg(p.panel)
        .rounded(px(14.))
        .overflow_hidden()
        .child(header)
        .children(body))
}

/// Changes a copy of the settings and writes it; an error becomes the red banner.
fn change(this: &mut Launcher, cx: &mut Context<Launcher>, edit: impl FnOnce(&mut Settings)) {
    let mut next = this.backend.settings.clone();
    edit(&mut next);
    let result = this.backend.save_settings(next);
    this.attempt(result, cx);
}

/// One option: its name with an (i) whose tooltip adds what the hint leaves out, the hint under
/// them, and the control on the right. No line between rows: the spacing groups them.
pub(crate) fn option_row(
    p: &Palette,
    id: &'static str,
    label: &'static str,
    hint: impl Into<SharedString>,
    info: &'static str,
    control: AnyElement,
) -> AnyElement {
    any(div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(24.))
        .py(px(10.))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(3.))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(7.))
                        .child(div().text_size(px(14.)).child(label))
                        .child(info_icon(p, id, info)),
                )
                .child(small(p, hint)),
        )
        .child(div().flex_none().child(control)))
}

/// An (i) whose tooltip holds what a short line leaves out.
pub(crate) fn info_icon(
    p: &Palette,
    id: &'static str,
    info: &'static str,
) -> gpui::Stateful<gpui::Div> {
    let text = p.text;
    div()
        .id(SharedString::from(format!("info-{id}")))
        .flex_none()
        .opacity(0.8)
        .hover(|style| style.opacity(1.))
        .tooltip(move |window, cx| {
            Tooltip::element(move |_, _| {
                div()
                    .max_w(px(300.))
                    .py(px(2.))
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(text)
                    .child(info)
            })
            .build(window, cx)
        })
        .child(img(crate::art::icon(Icon::Info, Shade::Muted)).size(px(14.)))
}

/// An [`option_row`] with a switch; a disabled one shows its value and cannot change.
#[allow(
    clippy::too_many_arguments,
    reason = "a row is drawn from all of its parts at once"
)]
fn toggle(
    p: &Palette,
    id: &'static str,
    label: &'static str,
    hint: &'static str,
    info: &'static str,
    value: bool,
    enabled: bool,
    set: fn(&mut Settings, bool),
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let launcher = cx.weak_entity();
    let switch = Switch::new(id)
        .checked(value)
        .color(p.ink)
        .disabled(!enabled)
        .accessibility_label(label)
        .on_click(move |on, _, cx| {
            let on = *on;
            let _ = launcher.update(cx, |this, cx| change(this, cx, |s| set(s, on)));
        });
    option_row(p, id, label, hint, info, any(switch))
}
