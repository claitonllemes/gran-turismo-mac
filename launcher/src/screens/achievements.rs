//! The Achievements page (#378), reached from the trophy on Home: the total and the car, each over its column, then
//! the stage and the list. The list has every achievement, one below the other in its groups, only with its
//! badge, its name and its date or progress. The stage shows the one the mouse or the controller is on: its badge, the
//! largest thing on the page, its name, how to earn it, and the date or the progress. The level is not written: the
//! badge's finish tells it, and its tooltip names it.
//!
//! It only shows the catalogue ([`crate::achievements`]) and the file the game writes ([`crate::earned`]), read when the
//! page opens and when the window comes back to the front.

use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, Context, FontWeight, InteractiveElement, ObjectFit,
    ParentElement, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, StyledImage,
    Window, canvas, div, ease_out_quint, img, linear_color_stop, linear_gradient, point,
    prelude::FluentBuilder, px, relative,
};
use gpui_component::tooltip::Tooltip;
use prep::i18n::t;
use prep::tr;

use crate::achievements::{Achievement, CATALOGUE, GROUPS};
use crate::app::{Launcher, Screen};
use crate::art::{Icon, Photo, Shade};
use crate::earned::{Date, List};
use crate::theme::Palette;
use crate::ui::{self, any, muted, small};

/// The strip with the way back.
const BAR_H: f32 = 52.;
/// The stage's share of the page's width; the list has the rest.
const STAGE_W: f32 = 0.4;
/// Under the ground line that the total and the car stand on: the bar, the caption and the gap to what is below.
const UNDER_GROUND: f32 = 76.;
/// In Outfit's digits, of their size: the height, the space under the baseline in a line as tall as the size, and the
/// space before a digit.
const DIGIT: (f32, f32, f32) = (0.71, 0.122, 0.022);
/// The photo's movement when the page opens: how long it takes to settle and how much closer it starts.
const SETTLE: Duration = Duration::from_secs(6);
const CLOSER: f32 = 0.08;
/// A new badge coming onto the stage.
const ENTER: Duration = Duration::from_millis(380);
/// The stage badge's largest and smallest, and what the text under it takes.
const BADGE: (f32, f32) = (96., 288.);
const STAGE_TEXT_H: f32 = 236.;
/// The clear margin a badge keeps inside its file, of its size.
const BADGE_MARGIN: f32 = 0.025;

#[derive(Default)]
pub struct State {
    list: List,
    /// The list's scroll, apart from Settings'.
    scroll: ScrollHandle,
    /// The achievement on the stage.
    chosen: Option<&'static str>,
    /// How many times the page opened: each one plays the photo's movement.
    visits: usize,
}

/// Called when the page opens.
pub fn on_enter(this: &mut Launcher) {
    read(this);
    this.achievements.visits += 1;
    this.achievements.chosen = None;
    this.achievements.scroll.set_offset(point(px(0.), px(0.)));
}

/// Reads the game's file again; the page keeps its place.
pub fn read(this: &mut Launcher) {
    this.achievements.list = List::read(&this.backend.root);
}

/// The way back to Home, on the traffic lights' line, which macOS hides in `fullscreen`.
pub fn toolbar(p: &Palette, fullscreen: bool, cx: &mut Context<Launcher>) -> Vec<AnyElement> {
    let line = super::settings::LIGHTS.1 + 7. - 14.;
    let hover = p.line;
    let back = div()
        .id("achievements-back")
        .absolute()
        .top(px(line))
        .left(px(if fullscreen { 22. } else { 96. }))
        .h(px(28.))
        .pl(px(6.))
        .pr(px(12.))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.))
        .rounded(px(6.))
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .child(img(crate::art::icon(Icon::Back, Shade::Muted)).size(px(16.)))
        .child(muted(p, t("Início", "Home")).text_size(px(13.)))
        .on_click(cx.listener(|this, _, _, cx| this.go(Screen::Home, cx)));
    vec![any(back)]
}

fn totals(list: &List) -> (usize, usize) {
    (
        list.count(&CATALOGUE.achievements),
        CATALOGUE.achievements.len(),
    )
}

/// What is on the stage: the one chosen, or the last one earned, or the first of the list while there is none.
fn on_stage(state: &State) -> &'static Achievement {
    let all = &CATALOGUE.achievements;
    let chosen = state.chosen.and_then(|id| all.iter().find(|a| a.id == id));
    let last = || {
        all.iter()
            .filter_map(|a| Some((state.list.earned(a)?.date, a)))
            .max_by_key(|(date, _)| *date)
            .map(|(_, a)| a)
    };
    chosen.or_else(last).unwrap_or(&all[0])
}

/// The whole page.
pub fn page(
    this: &mut Launcher,
    p: &Palette,
    banners: Vec<gpui::Stateful<gpui::Div>>,
    window: &mut Window,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let state = &mut this.achievements;
    if let Some(a) = CATALOGUE
        .achievements
        .iter()
        .find(|a| crate::pad::is_on(&row_id(a), window, cx))
    {
        state.chosen = Some(a.id);
    }
    let state = &this.achievements;
    let chosen = on_stage(state);
    let view = window.viewport_size();
    let (view_w, view_h) = (f32::from(view.width), f32::from(view.height));
    let at = Sizes::of(view_w, view_h);
    let scroll = state.scroll.clone();
    let follow = canvas(
        move |_, window, _| crate::pad::follow(&scroll, window),
        |_, _, _, _| {},
    )
    .absolute()
    .size_0();
    let list = div()
        .id("achievements")
        .size_full()
        .overflow_y_scroll()
        .track_scroll(&state.scroll)
        .child(
            div()
                .flex()
                .flex_col()
                .w_full()
                .pt(px(14.))
                .pb(px(32.))
                .children(groups(&state.list, chosen, p, cx))
                // Drawn after every row, so it sees where the focused one is.
                .child(follow),
        );
    // The rows dissolve under the car instead of being cut.
    let list = div()
        .relative()
        .flex_1()
        .min_w_0()
        .h_full()
        .child(list)
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(26.))
                .bg(linear_gradient(
                    180.,
                    linear_color_stop(p.bg, 0.),
                    linear_color_stop(p.bg.opacity(0.), 1.),
                )),
        );
    any(div()
        .relative()
        .size_full()
        .child(photo(state, p, &at))
        .child(
            column(at.page_w)
                .h_full()
                .child(total(&state.list, p, &at))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_1()
                        .min_h_0()
                        .child(stage(chosen, &state.list, at.badge, p))
                        .child(list),
                ),
        )
        .children((!banners.is_empty()).then(|| {
            div()
                .absolute()
                .top(px(BAR_H))
                .left_0()
                .right_0()
                .child(column(at.page_w).gap(px(8.)).children(banners))
        })))
}

/// Where things are in a window. The top follows the two columns below it: the total over the stage, as wide as its
/// badge, and the car over the list, from edge to edge of its rows' content.
struct Sizes {
    /// The page's width, which grows with a large window.
    page_w: f32,
    top_h: f32,
    badge: f32,
    /// The car's left end, width and height.
    car: (f32, f32, f32),
    /// The line the total and the car stand on.
    ground: f32,
}

impl Sizes {
    fn of(view_w: f32, view_h: f32) -> Sizes {
        let page_w = (view_w * 0.82).clamp(1060., 1400.).min(view_w);
        let inner = page_w - 56.;
        let top_h = (view_h * 0.4).clamp(226., 460.);
        let ground = top_h - UNDER_GROUND;
        let badge = (view_h - top_h - STAGE_TEXT_H)
            .min(inner * STAGE_W - 40.)
            .clamp(BADGE.0, BADGE.1);
        let car_w = (inner * (1. - STAGE_W) - 2. * ROW_X).min((ground - BAR_H - 4.) / CAR_SHAPE);
        let car_x = (view_w - page_w) / 2. + 28. + inner * STAGE_W + ROW_X;
        Sizes {
            page_w,
            top_h,
            badge,
            car: (car_x, car_w, car_w * CAR_SHAPE),
            ground,
        }
    }
}

fn column(width: f32) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .w_full()
        .max_w(px(width))
        .mx_auto()
        .px(px(28.))
}

/// Where the car is in the rear photo, of its width and height: the rest is empty studio floor.
const CAR_LEFT: f32 = 0.16;
const CAR_RIGHT: f32 = 0.79;
const CAR_BOTTOM: f32 = 0.665;
/// The car's height over its width.
const CAR_SHAPE: f32 = 0.287;

/// The car, whole, over the list. The photo's grey is the window's, so it has no edges. It comes in closer and settles,
/// once each time the page opens, so nothing redraws after that.
fn photo(state: &State, p: &Palette, at: &Sizes) -> AnyElement {
    let (car_x, car_w, _) = at.car;
    let w = car_w / (CAR_RIGHT - CAR_LEFT);
    let h = w / crate::art::REAR_ASPECT;
    let (left, top) = (car_x - w * CAR_LEFT, at.ground - h * CAR_BOTTOM);
    let photo = img(crate::art::image(Photo::Rear))
        .absolute()
        .object_fit(ObjectFit::Fill)
        .with_animation(
            ("achievements-photo", state.visits),
            Animation::new(SETTLE).with_easing(ease_out_quint()),
            move |photo, at| {
                let extra = CLOSER * (1. - at);
                photo
                    // On its wheels, from the middle.
                    .left(px(left - w * extra * (CAR_LEFT + CAR_RIGHT) / 2.))
                    .top(px(top - h * extra * CAR_BOTTOM))
                    .w(px(w * (1. + extra)))
                    .h(px(h * (1. + extra)))
                    .opacity((at * 1.6).min(1.))
            },
        );
    any(div()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .h(px(at.top_h))
        .overflow_hidden()
        .child(photo)
        .child(
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .h(px(48.))
                .bg(linear_gradient(
                    180.,
                    linear_color_stop(p.bg.opacity(0.), 0.),
                    linear_color_stop(p.bg, 1.),
                )),
        ))
}

/// The total, almost as tall as the car and on the same ground, its bar as wide as the badge below, and what it counts,
/// or how to start while there is nothing in it.
fn total(list: &List, p: &Palette, at: &Sizes) -> gpui::Div {
    let (earned, total) = totals(list);
    let (tall, under, before) = DIGIT;
    let size = at.car.2 * 0.88 / tall;
    let caption = if earned == 0 {
        t(
            "Ganhe a primeira jogando no GT Mode. O Arcade não conta.",
            "Earn the first one by playing GT Mode. Arcade does not count.",
        )
        .to_string()
    } else {
        tr!("de {total} conquistas", "of {total} achievements")
    };
    div()
        .relative()
        .flex_none()
        .h(px(at.top_h))
        .w_full()
        .child(
            div()
                .absolute()
                .left(px(-size * before))
                .top(px(at.ground - size * (1. - under)))
                .text_size(px(size))
                .line_height(px(size))
                .font_weight(FontWeight::SEMIBOLD)
                .child(earned.to_string()),
        )
        .child(
            div()
                .absolute()
                .left_0()
                .top(px(at.ground + 16.))
                .flex()
                .flex_col()
                .gap(px(9.))
                .child(
                    div()
                        .w(px(at.badge * (1. - 2. * BADGE_MARGIN)))
                        .child(ui::bar(p.line, p.ink, earned as f32 / total as f32)),
                )
                .child(
                    div()
                        .text_size(px(15.))
                        .line_height(px(20.))
                        .text_color(p.muted)
                        .child(caption),
                ),
        )
}

/// The achievement chosen in the list.
fn stage(a: &'static Achievement, list: &List, size: f32, p: &Palette) -> gpui::Div {
    let earned = list.earned(a);
    let level = a.level.name();
    let badge = div()
        .id("stage-badge")
        .size(px(size))
        // Its edge in line with the text.
        .ml(px(-size * BADGE_MARGIN))
        .flex_none()
        .tooltip(move |window, cx| Tooltip::new(level).build(window, cx))
        .child(
            img(crate::art::badge(a.id, earned.is_some(), true))
                .size_full()
                .with_animation(
                    SharedString::from(format!("stage-{}", a.id)),
                    Animation::new(ENTER).with_easing(ease_out_quint()),
                    |badge, at| badge.opacity(at).mt(px(14. * (1. - at))),
                ),
        );
    div()
        .flex()
        .flex_col()
        .flex_none()
        .w(relative(STAGE_W))
        .pt(px(14.))
        .pr(px(40.))
        .child(badge)
        .child(
            div()
                .mt(px(20.))
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(10.))
                .child(
                    div()
                        .text_size(px(28.))
                        .line_height(px(34.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(a.name()),
                )
                .when(earned.is_some_and(|e| e.editor), |name| name.child(tag(p))),
        )
        .child(
            div()
                .mt(px(4.))
                .text_size(px(15.))
                .line_height(px(21.))
                .text_color(p.muted)
                .child(a.how()),
        )
        .when(earned.is_some_and(|e| e.editor), |stage| {
            stage.child(small(
                p,
                t(
                    "Faça no jogo para tirar a etiqueta.",
                    "Do it in the game to remove the tag.",
                ),
            ))
        })
        .when_some(earned, |stage, earned| {
            stage.child(
                div()
                    .mt(px(12.))
                    .text_size(px(15.))
                    .child(date(earned.date)),
            )
        })
        .when_some(list.progress(a), |stage, (count, target)| {
            stage.child(
                div()
                    .mt(px(12.))
                    .w(px(240.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .text_size(px(15.))
                    .child(progress(a, count, target))
                    .child(ui::bar(p.line, p.ink, count as f32 / target as f32)),
            )
        })
}

/// What marks one that came from the save editor.
fn tag(p: &Palette) -> gpui::Div {
    div()
        .flex_none()
        .px(px(7.))
        .py(px(1.))
        .rounded(px(5.))
        .bg(p.line)
        .text_size(px(11.))
        .child("Editor")
}

fn groups(
    list: &List,
    chosen: &Achievement,
    p: &Palette,
    cx: &mut Context<Launcher>,
) -> Vec<AnyElement> {
    GROUPS
        .into_iter()
        .filter_map(|id| {
            let of: Vec<&'static Achievement> = CATALOGUE
                .achievements
                .iter()
                .filter(|a| a.group == id)
                .collect();
            (!of.is_empty()).then(|| group(id, &of, list, chosen, p, cx))
        })
        .collect()
}

fn group(
    id: &'static str,
    achievements: &[&'static Achievement],
    list: &List,
    chosen: &Achievement,
    p: &Palette,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let earned = list.count(achievements.iter().copied());
    let total = achievements.len();
    let title = div()
        .flex()
        .flex_row()
        .items_baseline()
        .justify_between()
        .px(px(ROW_X))
        .mb(px(6.))
        .child(
            div()
                .text_size(px(20.))
                .font_weight(FontWeight::LIGHT)
                .child(group_name(id)),
        )
        .child(small(p, tr!("{earned} de {total}", "{earned} of {total}")));
    let rows = achievements
        .iter()
        .map(|a| {
            let row = row(a, list, a.id == chosen.id, p, cx);
            // Where the scroll can follow the controller's focus to it.
            crate::pad::reveal(row_id(a), row, cx)
        })
        .collect::<Vec<_>>();
    any(div()
        .flex()
        .flex_col()
        .pb(px(28.))
        .child(title)
        .children(rows))
}

/// A row's sides, inside its white when it is the chosen one.
const ROW_X: f32 = 14.;

fn row_id(a: &Achievement) -> String {
    format!("achievement-{}", a.id)
}

/// A line of the list; the chosen one is white, and what else there is to say about it is on the stage.
fn row(
    a: &'static Achievement,
    list: &List,
    chosen: bool,
    p: &Palette,
    cx: &mut Context<Launcher>,
) -> gpui::Stateful<gpui::Div> {
    let earned = list.earned(a);
    let choose = cx.listener(move |this: &mut Launcher, _: &(), _, cx| {
        if this.achievements.chosen != Some(a.id) {
            this.achievements.chosen = Some(a.id);
            cx.notify();
        }
    });
    let choose = std::rc::Rc::new(choose);
    let click = choose.clone();
    let row = div()
        .id(SharedString::from(a.id))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(14.))
        .h(px(52.))
        .px(px(ROW_X))
        .rounded(px(12.))
        .when(chosen, |row| row.bg(p.panel))
        .on_hover(move |hovered, window, cx| {
            if *hovered {
                choose(&(), window, cx);
            }
        })
        .on_click(move |_, window, cx| click(&(), window, cx))
        .child(
            img(crate::art::badge(a.id, earned.is_some(), false))
                .flex_none()
                .size(px(36.)),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .truncate()
                        .text_size(px(15.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if earned.is_some() { p.text } else { p.muted })
                        .child(a.name()),
                )
                .when(earned.is_some_and(|e| e.editor), |name| name.child(tag(p))),
        )
        .children(earned.map(|earned| small(p, date(earned.date)).flex_none()))
        .children(
            list.progress(a)
                .filter(|(count, _)| *count > 0)
                .map(|(count, target)| small(p, progress(a, count, target)).flex_none()),
        );
    ui::pad_focus(row, p.panel)
}

/// `52 de 80`, with the unit where the count alone would not say it.
fn progress(a: &Achievement, count: u32, target: u32) -> String {
    let (count, target) = (ui::thousands(count.into()), ui::thousands(target.into()));
    match a.when.kind.name {
        "game-percent" => format!("{count}%"),
        "a-spec-km" => tr!("{count} de {target} km", "{count} of {target} km"),
        _ => tr!("{count} de {target}", "{count} of {target}"),
    }
}

/// `23 dez 2026` / `Dec 23, 2026`.
fn date(date: Date) -> String {
    const PT: [&str; 12] = [
        "jan", "fev", "mar", "abr", "mai", "jun", "jul", "ago", "set", "out", "nov", "dez",
    ];
    const EN: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let Date { year, month, day } = date;
    let at = month as usize - 1;
    tr!("{day} {} {year}", "{} {day}, {year}", t(PT[at], EN[at]))
}

/// A group of the catalogue as the page titles it.
fn group_name(id: &'static str) -> &'static str {
    match id {
        "career" => t("Carreira", "Career"),
        "events" => t("Eventos", "Events"),
        "special-condition" => "Special Condition",
        "makers" => t("Montadoras", "Makers"),
        "endurance" => t("Resistência", "Endurance"),
        "way-of-racing" => t("Jeito de correr", "Way of racing"),
        "speed" => t("Velocidade", "Speed"),
        "garage" => t("Garagem", "Garage"),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_group_on_the_page_has_a_name() {
        for a in &CATALOGUE.achievements {
            assert_ne!(group_name(a.group), a.group);
        }
    }

    #[test]
    fn a_date_reads_as_in_its_language() {
        let text = date(Date {
            year: 2026,
            month: 12,
            day: 3,
        });
        assert!(text == "3 dez 2026" || text == "Dec 3, 2026", "{text}");
    }
}
