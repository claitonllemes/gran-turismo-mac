//! The Settings screen, in five sections picked in a sidebar that collapses to its icons: Video, Controls, Memory card, Game and
//! Support, each in its own file in `screens/`. This file holds the sidebar, the toolbar, About, and what the sections share: the
//! foldable panels (`Fold`, `fold`) and the option rows (`option_row`, `toggle`, `info_icon`, `change`).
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
use gpui_component::popover::Popover;
use gpui_component::switch::Switch;
use gpui_component::tooltip::Tooltip;

use gpui::Anchor;
use prep::i18n::t;
use prep::kit::Engine;

use crate::app::{Launcher, Screen};
use crate::art::{Icon, Shade};
use crate::pad;
use crate::screens::updates::Shown;
use crate::settings::{NEW_PROGRESS_EDITOR, Settings};
use crate::theme::Palette;
use crate::ui::{self, any, muted, small};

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
/// the full versions (the commit, the build the game was installed with), a button that
/// copies them for a problem report and one that opens what is new in this version (#389).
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
            let (news_launcher, news_popover) = (launcher.clone(), popover.clone());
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
                    // A row, so each button is only as wide as its label.
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(8.))
                        .mt(px(8.))
                        .child(
                            ui::button("settings-about-copy", t("Copiar", "Copy")).on_click(
                                move |_, window, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        copied.clone(),
                                    ));
                                    let _ = launcher.update(cx, |this, cx| {
                                        this.show_notice(
                                            t("Versões copiadas.", "Versions copied."),
                                            cx,
                                        );
                                    });
                                    let _ =
                                        popover.update(cx, |state, cx| state.dismiss(window, cx));
                                },
                            ),
                        )
                        .child(
                            ui::button("settings-about-news", t("Novidades", "What's New"))
                                .on_click(move |_, window, cx| {
                                    // First: closing gives the focus back to the sidebar.
                                    let _ = news_popover
                                        .update(cx, |state, cx| state.dismiss(window, cx));
                                    let _ = news_launcher.update(cx, |this, cx| {
                                        super::updates::open(this, Shown::Current, window, cx);
                                    });
                                }),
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
pub(super) fn badge(p: &Palette, label: &'static str) -> gpui::Div {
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
        Tab::Video => super::video::render(this, p, cx),
        Tab::Controls => super::controls::render(this, p, _window, cx),
        Tab::Card => super::card::render(this, p, _window, cx),
        Tab::Game => super::game::render(this, p, cx),
        Tab::Support => super::support::render(this, p, cx),
    }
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
pub(super) fn change(
    this: &mut Launcher,
    cx: &mut Context<Launcher>,
    edit: impl FnOnce(&mut Settings),
) {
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
pub(super) fn toggle(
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
