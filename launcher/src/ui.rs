//! Repeated screen pieces: panel, notice banner, texts and buttons.

use gpui::{
    AnyElement, Div, ElementId, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement,
    SharedString, Stateful, StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px,
    relative,
};
use gpui_component::button::{Button, ButtonVariants};

use crate::theme::{Palette, Tone};

/// A white panel with a small upper-case title.
pub fn card(p: &Palette, title: &str, children: Vec<AnyElement>) -> Div {
    div()
        .flex()
        .flex_col()
        .bg(p.panel)
        .rounded(px(14.))
        .px(px(22.))
        .py(px(18.))
        .child(
            div()
                .mb(px(10.))
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.muted)
                .child(title.to_uppercase()),
        )
        .children(children)
}

/// Colored notice banner.
pub fn note(p: &Palette, tone: Tone, text: impl Into<SharedString>) -> Div {
    note_box(p, tone).child(text.into())
}

/// The banner's box, without the text.
pub fn note_box(p: &Palette, tone: Tone) -> Div {
    let (bg, border) = p.note(tone);
    div()
        .my(px(8.))
        .px(px(14.))
        .py(px(10.))
        .rounded(px(10.))
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_color(p.text)
}

pub fn muted(p: &Palette, text: impl Into<SharedString>) -> Div {
    div().text_color(p.muted).child(text.into())
}

pub fn small(p: &Palette, text: impl Into<SharedString>) -> Div {
    muted(p, text).text_size(px(12.))
}

/// A row of buttons.
pub fn row() -> Div {
    div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(10.))
        .mt(px(12.))
}

/// A thin progress bar across its parent, `progress` from 0 to 1.
pub fn bar(track: Hsla, fill: Hsla, progress: f32) -> Div {
    div()
        .h(px(4.))
        .w_full()
        .rounded(px(2.))
        .overflow_hidden()
        .bg(track)
        .child(
            div()
                .h_full()
                .w(relative(progress.clamp(0., 1.)))
                .rounded(px(2.))
                .bg(fill),
        )
}

/// `71.845` / `71,845`.
pub fn thousands(value: u64) -> String {
    let digits = value.to_string();
    let mark = if prep::i18n::en() { ',' } else { '.' };
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(mark);
        }
        out.push(c);
    }
    out
}

pub const MONO: &str = "Menlo";

/// Makes a clickable element that is not a button a tab stop, so the controller reaches it and
/// A clicks it (#273); it takes `tint` while the controller has it, never for the mouse.
pub fn pad_focus(element: Stateful<Div>, tint: Hsla) -> Stateful<Div> {
    element
        .focusable()
        .tab_stop(true)
        .when(crate::pad::visible(), |element| {
            element.focus(move |style| style.bg(tint))
        })
}

pub fn any(element: impl IntoElement) -> AnyElement {
    element.into_any_element()
}

/// A button with 7x14 px padding and 14 px text.
/// The text goes in as a child: gpui-component's `label` fixes the size at
/// `text_sm`.
pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    sized_button(id, label.into(), px(14.), FontWeight::NORMAL)
        .h(px(34.))
        .px(px(16.))
}

/// A [`button`] for an action that deletes something: the same white button, red text.
pub fn destructive_button(
    p: &Palette,
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
) -> Button {
    let label = label.into();
    Button::new(id)
        .accessibility_label(label.clone())
        .rounded(px(999.))
        .h(px(34.))
        .px(px(16.))
        .child(div().text_size(px(14.)).text_color(p.error).child(label))
}

/// The big black Play button.
pub fn big_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    sized_button(id, label.into(), px(16.), FontWeight::SEMIBOLD)
        .primary()
        .h(px(48.))
        .px(px(44.))
}

/// A secondary action beside [`big_button`]: same height, padding and text, white.
pub fn big_secondary_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    sized_button(id, label.into(), px(16.), FontWeight::SEMIBOLD)
        .h(px(48.))
        .px(px(44.))
}

fn sized_button(
    id: impl Into<ElementId>,
    label: SharedString,
    size: gpui::Pixels,
    weight: FontWeight,
) -> Button {
    Button::new(id)
        .accessibility_label(label.clone())
        .rounded(px(999.))
        .child(div().text_size(size).font_weight(weight).child(label))
}

/// The Gran Turismo logo at `height` points.
pub fn logo(height: f32) -> gpui::Img {
    gpui::img(crate::art::logo())
        .flex_none()
        .h(px(height))
        .w(px(height * crate::art::LOGO_ASPECT))
}

/// The Gran Turismo logo all in white at `height` points, for dark backgrounds.
pub fn logo_white(height: f32) -> gpui::Img {
    gpui::img(crate::art::logo_white())
        .flex_none()
        .h(px(height))
        .w(px(height * crate::art::LOGO_ASPECT))
}
