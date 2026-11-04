//! Peças repetidas das telas: cartão, faixa de aviso e textos.

use gpui::{
    AnyElement, Div, ElementId, FontWeight, IntoElement, ParentElement, SharedString, Styled, div,
    px,
};
use gpui_component::button::{Button, ButtonVariants};

use crate::theme::{Palette, Tone};

/// Um cartão com título em caixa alta, como o `.card` do launcher Tauri.
pub fn card(p: &Palette, title: &str, children: Vec<AnyElement>) -> Div {
    div()
        .flex()
        .flex_col()
        .bg(p.panel)
        .border_1()
        .border_color(p.line)
        .rounded(px(12.))
        .px(px(18.))
        .py(px(16.))
        .child(
            div()
                .mb(px(10.))
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.muted)
                .child(title.to_uppercase()),
        )
        .children(children)
}

/// Faixa colorida de aviso.
pub fn note(p: &Palette, tone: Tone, text: impl Into<SharedString>) -> Div {
    let (bg, border) = p.note(tone);
    div()
        .my(px(8.))
        .px(px(12.))
        .py(px(9.))
        .rounded(px(8.))
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_color(p.text)
        .child(text.into())
}

pub fn muted(p: &Palette, text: impl Into<SharedString>) -> Div {
    div().text_color(p.muted).child(text.into())
}

pub fn small(p: &Palette, text: impl Into<SharedString>) -> Div {
    muted(p, text).text_size(px(12.))
}

/// Uma linha de botões.
pub fn row() -> Div {
    div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(10.))
        .mt(px(12.))
}

pub const MONO: &str = "Menlo";

pub fn any(element: impl IntoElement) -> AnyElement {
    element.into_any_element()
}

/// Botão do tamanho do launcher Tauri (7x14 px de respiro, 14 px de texto).
/// O texto vai como filho: o `label` do gpui-component fixa o tamanho em
/// `text_sm`.
pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    sized_button(id, label.into(), px(14.), FontWeight::NORMAL)
        .h(px(34.))
        .px(px(14.))
}

/// O botão vermelho grande do Jogar.
pub fn big_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    sized_button(id, label.into(), px(16.), FontWeight::SEMIBOLD)
        .primary()
        .h(px(44.))
        .px(px(34.))
}

fn sized_button(
    id: impl Into<ElementId>,
    label: SharedString,
    size: gpui::Pixels,
    weight: FontWeight,
) -> Button {
    Button::new(id)
        .accessibility_label(label.clone())
        .rounded(px(8.))
        .child(div().text_size(size).font_weight(weight).child(label))
}
