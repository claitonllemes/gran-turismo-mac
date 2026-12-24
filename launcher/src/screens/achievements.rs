//! The Achievements page (#378), reached from the trophy on Home: the total earned in the header, then the groups, each
//! a white panel with one achievement below the other and its Legendary ones last, on black. A row is led by the name,
//! beside the badge, with how to earn it under it and the date or the progress at the right end. The level is not
//! written: the badge's finish tells it, and its tooltip names it.
//!
//! It only shows the catalogue ([`crate::achievements`]) and the file the game writes ([`crate::earned`]), read when the
//! page opens and when the window comes back to the front.

use gpui::{
    AnyElement, Context, FontWeight, Hsla, InteractiveElement, ParentElement, ScrollHandle,
    SharedString, StatefulInteractiveElement, Styled, div, hsla, img, point,
    prelude::FluentBuilder, px,
};
use gpui_component::tooltip::Tooltip;
use prep::i18n::t;
use prep::tr;

use crate::achievements::{Achievement, CATALOGUE, GROUPS, Level};
use crate::app::{Launcher, Screen};
use crate::art::{Icon, Shade};
use crate::earned::{Date, List};
use crate::theme::Palette;
use crate::ui::{self, any, muted, small};

/// The header's height: taller than Settings', for the total.
pub const HEADER_H: f32 = 204.;
/// A panel's corners. GPUI does not clip a child to them, so its first and last rows have them too.
const RADIUS: f32 = 14.;
/// Where a row's text starts, whatever the size of its badge.
const TEXT_X: f32 = 86.;
/// The right end of a row, the date's or the progress's.
const END_W: f32 = 132.;

#[derive(Default)]
pub struct State {
    list: List,
    /// The page's scroll, apart from Settings'.
    pub scroll: ScrollHandle,
}

/// Called when the page opens.
pub fn on_enter(this: &mut Launcher) {
    read(this);
    this.achievements.scroll.set_offset(point(px(0.), px(0.)));
}

/// Reads the game's file again; the page keeps its place.
pub fn read(this: &mut Launcher) {
    this.achievements.list = List::read(&this.backend.root);
}

/// The way back to Home, on the traffic lights' line, which macOS hides in `fullscreen`.
pub fn toolbar(p: &Palette, fullscreen: bool, cx: &mut Context<Launcher>) -> Vec<AnyElement> {
    let hover = p.line;
    let back = div()
        .id("achievements-back")
        .absolute()
        .top(px(super::settings::LIGHTS.1 + 7. - 14.))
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

/// The header's text: the total, the largest thing on the page, and its bar, or how to start while there is nothing in it.
pub fn summary(this: &Launcher, p: &Palette) -> gpui::Div {
    let list = &this.achievements.list;
    let all: Vec<&Achievement> = CATALOGUE.achievements.iter().collect();
    let (earned, total) = (list.count(all.iter().copied()), all.len());
    div()
        .flex()
        .flex_col()
        .child(
            div()
                .text_size(px(18.))
                .font_weight(FontWeight::LIGHT)
                .child(t("Conquistas", "Achievements")),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_baseline()
                .gap(px(10.))
                .child(
                    div()
                        .text_size(px(64.))
                        .line_height(px(72.))
                        .font_weight(FontWeight::LIGHT)
                        .child(earned.to_string()),
                )
                .child(muted(p, tr!("de {total}", "of {total}")).text_size(px(20.))),
        )
        .child(if earned == 0 {
            small(
                p,
                t(
                    "Ganhe a primeira jogando no GT Mode. O Arcade não conta.",
                    "Earn the first one by playing GT Mode. Arcade does not count.",
                ),
            )
        } else {
            div()
                .mt(px(8.))
                .w(px(300.))
                .child(ui::bar(p.line, p.ink, earned as f32 / total as f32))
        })
}

/// The groups, each a section of the scrolling page.
pub fn render(this: &Launcher, p: &Palette, cx: &mut Context<Launcher>) -> Vec<AnyElement> {
    let list = &this.achievements.list;
    GROUPS
        .into_iter()
        .filter_map(|id| {
            let of: Vec<_> = CATALOGUE
                .achievements
                .iter()
                .filter(|a| a.group == id)
                .collect();
            (!of.is_empty()).then(|| group(id, &of, list, p, cx))
        })
        .collect()
}

fn group(
    id: &'static str,
    achievements: &[&'static Achievement],
    list: &List,
    p: &Palette,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let earned = list.count(achievements.iter().copied());
    let total = achievements.len();
    let (legendary, others): (Vec<_>, Vec<_>) = achievements
        .iter()
        .copied()
        .partition(|a| a.level == Level::Legendary);
    let title = div()
        .flex()
        .flex_row()
        .items_baseline()
        .justify_between()
        .mb(px(10.))
        .child(
            div()
                .text_size(px(20.))
                .font_weight(FontWeight::LIGHT)
                .child(group_name(id)),
        )
        .child(small(p, tr!("{earned} de {total}", "{earned} of {total}")));
    let plain = others.len();
    let rows = others
        .into_iter()
        .chain(legendary)
        .enumerate()
        .map(|(i, a)| {
            // Where white meets black needs no line.
            let divider = i > 0 && i != plain;
            let row = row(a, list, divider, p)
                .when(i == 0, |row| row.rounded_t(px(RADIUS)))
                .when(i + 1 == total, |row| row.rounded_b(px(RADIUS)));
            // Where the scroll can follow the controller's focus to it.
            crate::pad::reveal(format!("achievement-{}", a.id), row, cx)
        })
        .collect::<Vec<_>>();
    any(div().flex().flex_col().pb(px(18.)).child(title).child(
        div()
            .flex()
            .flex_col()
            .rounded(px(RADIUS))
            .bg(p.panel)
            .children(rows),
    ))
}

fn row(
    a: &'static Achievement,
    list: &List,
    divider: bool,
    p: &Palette,
) -> gpui::Stateful<gpui::Div> {
    let earned = list.earned(a);
    let editor = earned.is_some_and(|e| e.editor);
    let legendary = a.level == Level::Legendary;
    // Legendary is on black, earned or not.
    let white = |alpha| hsla(0., 0., 1., alpha);
    let (bg, strong, weak, track, tint): (Hsla, Hsla, Hsla, Hsla, Hsla) = if legendary {
        (gpui::black(), white(1.), white(0.62), white(0.2), p.ink)
    } else {
        (p.panel, p.text, p.muted, p.line, p.panel_2)
    };
    // The larger badge starts further left, so all of them share a centre line.
    let (size, name_size, left, pad_y) = if legendary {
        (64., 20., 12., 18.)
    } else {
        (52., 16., 18., 12.)
    };
    let level = a.level.name();
    let badge = div()
        .id(SharedString::from(format!("badge-{}", a.id)))
        .flex_none()
        .tooltip(move |window, cx| Tooltip::new(level).build(window, cx))
        .child(
            img(crate::art::badge(a.id, earned.is_some()))
                .size(px(size))
                // The gray badge is light: on black it would outshine the name.
                .when(legendary && earned.is_none(), |badge| badge.opacity(0.5)),
        );
    let name = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .child(
            div()
                .text_size(px(name_size))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if earned.is_some() { strong } else { weak })
                .child(a.name()),
        )
        .when(editor, |name| {
            name.child(
                div()
                    .flex_none()
                    .px(px(7.))
                    .py(px(1.))
                    .rounded(px(5.))
                    .bg(track)
                    .text_color(strong)
                    .text_size(px(11.))
                    .child("Editor"),
            )
        });
    let under = |text: &'static str| {
        div()
            .mt(px(2.))
            .text_size(px(13.))
            .line_height(px(18.))
            .text_color(weak)
            .child(text)
    };
    let text = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .child(name)
        .child(under(a.how()))
        .when(editor, |text| {
            text.child(under(t(
                "Faça no jogo para tirar a etiqueta.",
                "Do it in the game to remove the tag.",
            )))
        });
    let end = div()
        .flex()
        .flex_col()
        .flex_none()
        .items_end()
        .gap(px(7.))
        .w(px(END_W))
        .text_size(px(12.))
        .text_color(weak)
        .when_some(earned, |end, earned| end.child(date(earned.date)))
        .when_some(list.progress(a), |end, (count, target)| {
            end.child(progress(a, count, target))
                // Not started has no bar: an empty one on most rows is only noise.
                .when(count > 0, |end| {
                    end.child(ui::bar(track, strong, count as f32 / target as f32))
                })
        });
    let row = div()
        .id(SharedString::from(a.id))
        .relative()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(TEXT_X - left - size))
        .pl(px(left))
        .pr(px(22.))
        .py(px(pad_y))
        .bg(bg)
        // Across the whole panel.
        .when(divider, |row| {
            row.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(1.))
                    .bg(track),
            )
        })
        .child(badge)
        .child(text)
        .child(end.ml(px(12.)));
    ui::pad_focus(row, tint)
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
