//! The Achievements page (#378), reached from the trophy on Home: the total earned in the header, then the groups, each
//! with its cards two by two and its Legendary ones last, on a black card across the page. A card is led by the name,
//! beside the badge; how to earn it and the level with the date or the progress come after, smaller.
//!
//! It only shows the catalogue ([`crate::achievements`]) and the file the game writes ([`crate::earned`]), read when the
//! page opens and when the window comes back to the front.

use gpui::{
    AnyElement, Context, FontWeight, Hsla, InteractiveElement, ParentElement, ScrollHandle,
    SharedString, StatefulInteractiveElement, Styled, div, hsla, img, point,
    prelude::FluentBuilder, px,
};
use prep::i18n::t;
use prep::tr;

use crate::achievements::{Achievement, CATALOGUE, GROUPS, Level};
use crate::app::{Launcher, Screen};
use crate::art::{Icon, Shade};
use crate::earned::{Date, List};
use crate::theme::Palette;
use crate::ui::{self, any, muted, small};

/// The header's height: taller than Settings', for the total.
pub const HEADER_H: f32 = 226.;
/// The space between cards, across and down.
const GAP: f32 = 12.;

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

/// The header's text: the total, the largest thing on the page, its bar and how many of each level.
pub fn summary(this: &Launcher, p: &Palette) -> gpui::Div {
    let list = &this.achievements.list;
    let all: Vec<&Achievement> = CATALOGUE.achievements.iter().collect();
    let (earned, total) = (list.count(all.iter().copied()), all.len());
    let levels: Vec<String> = list
        .levels(all.iter().copied())
        .into_iter()
        .map(|(level, count)| format!("{count} {}", in_a_sentence(level)))
        .collect();
    let detail = if levels.is_empty() {
        t(
            "Ganhe a primeira jogando no GT Mode. O Arcade não conta.",
            "Earn the first one by playing GT Mode. Arcade does not count.",
        )
        .to_string()
    } else {
        levels.join(" · ")
    };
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
        .child(div().mt(px(8.)).w(px(300.)).child(ui::bar(
            p.line,
            p.ink,
            earned as f32 / total as f32,
        )))
        .child(small(p, detail).mt(px(10.)))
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
        .mb(px(2.))
        .child(
            div()
                .text_size(px(20.))
                .font_weight(FontWeight::LIGHT)
                .child(group_name(id)),
        )
        .child(small(p, tr!("{earned} de {total}", "{earned} of {total}")));
    let rows: Vec<_> = others
        .chunks(2)
        .map(|pair| {
            div()
                .flex()
                .flex_row()
                .gap(px(GAP))
                .children(pair.iter().map(|a| cell(a, list, p, cx)))
                // An odd one out keeps the width of the others.
                .when(pair.len() == 1, |row| row.child(div().flex_1()))
        })
        .collect();
    let last: Vec<_> = legendary.iter().map(|a| cell(a, list, p, cx)).collect();
    any(div()
        .flex()
        .flex_col()
        .gap(px(GAP))
        .pb(px(18.))
        .child(title)
        .children(rows)
        .children(last))
}

/// A card in its place, where the scroll can follow the controller's focus to it.
fn cell(
    a: &'static Achievement,
    list: &List,
    p: &Palette,
    cx: &mut Context<Launcher>,
) -> gpui::Div {
    crate::pad::reveal(format!("achievement-{}", a.id), card(a, list, p), cx)
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
}

fn card(a: &'static Achievement, list: &List, p: &Palette) -> AnyElement {
    let earned = list.earned(a);
    let legendary = a.level == Level::Legendary;
    // Legendary is on black, earned or not.
    let white = |alpha| hsla(0., 0., 1., alpha);
    let (bg, strong, weak, track, tint): (Hsla, Hsla, Hsla, Hsla, Hsla) = if legendary {
        (gpui::black(), white(1.), white(0.62), white(0.2), p.ink)
    } else {
        (p.panel, p.text, p.muted, p.line, p.panel_2)
    };
    let (badge, name, pad) = if legendary {
        (88., 22., 22.)
    } else {
        (64., 16., 16.)
    };
    let mut state = a.level.name().to_string();
    if let Some(earned) = earned {
        state = format!("{state} · {}", date(earned.date));
    }
    let level = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.))
        .text_size(px(12.))
        .text_color(weak)
        .child(div().flex_none().child(state))
        .when(earned.is_some_and(|e| e.editor), |row| {
            row.child(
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
        })
        .when_some(list.progress(a), |row, (count, target)| {
            row.child(div().flex_1().max_w(px(180.)).child(ui::bar(
                track,
                strong,
                count as f32 / target as f32,
            )))
            .child(div().flex_none().child(progress(a, count, target)))
        });
    let text = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .child(
            div()
                .text_size(px(name))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if earned.is_some() { strong } else { weak })
                .child(a.name()),
        )
        .child(
            div()
                .mt(px(2.))
                .text_size(px(13.))
                .line_height(px(18.))
                .text_color(weak)
                .child(a.how()),
        )
        // At the foot of the card, so the two of a row line up.
        .child(div().flex_1().min_h(px(10.)))
        .child(level)
        .when(earned.is_some_and(|e| e.editor), |text| {
            text.child(
                div()
                    .mt(px(4.))
                    .text_size(px(12.))
                    .text_color(weak)
                    .child(t(
                        "Faça no jogo para tirar a etiqueta.",
                        "Do it in the game to remove the tag.",
                    )),
            )
        });
    any(ui::pad_focus(
        div()
            .id(SharedString::from(a.id))
            .flex()
            .flex_row()
            .flex_1()
            .gap(px(pad))
            .p(px(pad))
            .rounded(px(14.))
            .bg(bg)
            .child(
                img(crate::art::badge(a.id, earned.is_some()))
                    .flex_none()
                    .size(px(badge))
                    // The gray badge is light: on black it would outshine the name.
                    .when(legendary && earned.is_none(), |badge| badge.opacity(0.5)),
            )
            .child(text),
        tint,
    ))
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

/// A level in the middle of a sentence; Legendary is a name in both languages.
fn in_a_sentence(level: Level) -> String {
    match level {
        Level::Legendary => level.name().into(),
        _ => level.name().to_lowercase(),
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
