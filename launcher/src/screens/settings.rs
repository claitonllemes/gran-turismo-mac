//! The Settings screen: internal resolution, MetalFX, widescreen, full screen and logs.
//!
//! Each change writes `launcher.json` right away; the game reads the settings when
//! it opens. The screen has no state of its own: the settings live in `Backend`.

use gpui::{
    AnyElement, Context, ParentElement, SharedString, Styled, Window, div, prelude::FluentBuilder,
    px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::checkbox::Checkbox;

use prep::i18n::t;

use crate::app::Launcher;
use crate::settings::Settings;
use crate::theme::Palette;
use crate::ui::{self, any, card, small};

/// Called when the tab opens.
pub fn on_enter(_this: &mut Launcher, _cx: &mut Context<Launcher>) {}

pub fn render(
    this: &mut Launcher,
    p: &Palette,
    _window: &mut Window,
    cx: &mut Context<Launcher>,
) -> Vec<AnyElement> {
    let settings = this.backend.settings.clone();
    vec![
        any(card(
            p,
            t("Resolução interna", "Internal resolution"),
            vec![
                any(div()
                    .flex()
                    .flex_row()
                    .child(segmented(p, settings.scale, cx))),
                any(small(
                    p,
                    t(
                        "1x é a resolução do PS2. 2x é o padrão: roda a 60 fps nas corridas num \
                     M3 Pro. 2.5x e 3x deixam a imagem mais nítida, mas pesam mais na GPU e \
                     ficam abaixo de 60 fps (cerca de 48 e 39 numa corrida).",
                        "1x is the PS2 resolution. 2x is the default: it runs races at 60 fps on an \
                     M3 Pro. 2.5x and 3x make the image sharper, but weigh more on the GPU and \
                     run below 60 fps (about 48 and 39 in a race).",
                    ),
                )
                .mt(px(12.))),
                any(div().mt(px(8.)).child(toggle(
                    p,
                    "metalfx",
                    "MetalFX",
                    t(
                        "Amplia a imagem para o tamanho da janela com o MetalFX da Apple: \
                     bordas e texto mais definidos. Não acrescenta detalhe como 2x e 3x.",
                        "Scales the image to the window size with Apple's MetalFX: \
                     crisper edges and text. It does not add detail like 2x and 3x.",
                    ),
                    settings.metalfx,
                    |s, on| s.metalfx = on,
                    cx,
                ))),
            ],
        )),
        any(card(
            p,
            t("Tela", "Display"),
            vec![
                toggle(
                    p,
                    "widescreen",
                    "Widescreen",
                    t(
                        "Janela e imagem em 16:9. O jogo desenha em 16:9 mesmo com o save \
                     em 4:3, e o save não muda.",
                        "16:9 window and image. The game draws in 16:9 even with a 4:3 save, \
                     and the save does not change.",
                    ),
                    settings.widescreen,
                    |s, on| s.widescreen = on,
                    cx,
                ),
                toggle(
                    p,
                    "progressive",
                    t("Progressivo (480p)", "Progressive (480p)"),
                    t(
                        "As corridas usam o modo 480p do próprio jogo: quadros inteiros, sem \
                     linhas dobradas. Os menus do jogo seguem em 480i. O save não muda.",
                        "Races use the game's own 480p mode: full frames, no doubled lines. \
                     The game's menus stay 480i. The save does not change.",
                    ),
                    settings.progressive,
                    |s, on| s.progressive = on,
                    cx,
                ),
                toggle(
                    p,
                    "fullscreen",
                    t("Tela cheia", "Fullscreen"),
                    t(
                        "Abre o jogo em tela cheia. F11 alterna durante o jogo, e o menu \
                     (Esc) também.",
                        "Opens the game in fullscreen. F11 toggles it while playing, and so \
                     does the menu (Esc).",
                    ),
                    settings.fullscreen,
                    |s, on| s.fullscreen = on,
                    cx,
                ),
            ],
        )),
        any(small(
            p,
            t(
                "Os ajustes valem na próxima vez que você abrir o jogo.",
                "Settings apply the next time you open the game.",
            ),
        )),
        any(card(
            p,
            "Logs",
            vec![
                any(small(
                    p,
                    t(
                        "Se algo der errado, exporte os logs e mande o .zip junto com o relato do \
                     problema. Vão os logs do launcher, da preparação e do jogo (o da sessão \
                     atual e o da anterior), os ajustes, um resumo do Mac e os relatórios de \
                     crash do macOS da última semana.",
                        "If something goes wrong, export the logs and attach the .zip to your problem \
                     report. It holds the launcher, preparation and game logs (this session \
                     and the previous one), the settings, a summary of the Mac and the macOS \
                     crash reports from the last week.",
                    ),
                )),
                any(ui::row()
                    .child(crate::app::export_logs_button("settings-export-logs", cx).primary())
                    .child(
                        ui::button(
                            "settings-open-logs",
                            t("Abrir a pasta de logs", "Open Logs Folder"),
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.open_logs(cx))),
                    )),
            ],
        )),
    ]
}

/// Changes a copy of the settings and writes it; an error becomes the red banner.
fn change(this: &mut Launcher, cx: &mut Context<Launcher>, edit: impl FnOnce(&mut Settings)) {
    let mut next = this.backend.settings.clone();
    edit(&mut next);
    let result = this.backend.save_settings(next);
    this.attempt(result, cx);
}

/// The scales side by side: a border around them, a line between them and the
/// chosen one in red.
fn segmented(p: &Palette, current: f32, cx: &mut Context<Launcher>) -> gpui::Div {
    const SCALES: [f32; 4] = [1.0, 2.0, 2.5, 3.0];
    // The inner radius: 9 px of the border minus 1 px of the line.
    let inner = px(8.);
    div()
        .flex()
        .flex_row()
        .border_1()
        .border_color(p.line)
        .rounded(px(9.))
        .children(SCALES.into_iter().enumerate().map(|(i, scale)| {
            let active = (scale - current).abs() < 0.01;
            let size = resolution(scale);
            let label = SharedString::from(format!("{scale}x"));
            Button::new(SharedString::from(format!("scale-{scale}")))
                .accessibility_label(format!("{label}, {size}"))
                .toggled(active)
                .map(|b| if active { b.primary() } else { b.ghost() })
                .rounded(px(0.))
                .h_auto()
                .px(px(22.))
                .py(px(8.))
                .when(i == 0, |b| b.rounded_l(inner))
                .when(i == SCALES.len() - 1, |b| b.rounded_r(inner))
                .when(i > 0, |b| b.border_l_1().border_color(p.line))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .child(div().text_size(px(14.)).child(label))
                        .child(div().text_size(px(11.)).opacity(0.75).child(size)),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    change(this, cx, |s| s.scale = scale);
                }))
        }))
}

/// The image size at a scale: the PS2's 640×448 times the scale, rounded
/// up the way `gt4-run` does it.
fn resolution(scale: f32) -> String {
    let side = |pixels: f32| (pixels * scale).ceil() as u32;
    format!("{}×{}", side(640.), side(448.))
}

/// A checkbox with its name and the hint below it.
fn toggle(
    p: &Palette,
    id: &'static str,
    label: &'static str,
    hint: &'static str,
    value: bool,
    set: fn(&mut Settings, bool),
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let launcher = cx.weak_entity();
    any(Checkbox::new(id)
        .checked(value)
        .accessibility_label(label)
        .cursor_pointer()
        .py(px(8.))
        .gap(px(12.))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(div().text_size(px(14.)).child(label))
                .child(small(p, hint)),
        )
        .on_click(move |on, _, cx| {
            let on = *on;
            let _ = launcher.update(cx, |this, cx| change(this, cx, |s| set(s, on)));
        }))
}

#[cfg(test)]
mod tests {
    use super::resolution;

    #[test]
    fn scales_show_the_ps2_resolution_times_the_scale() {
        let sizes: Vec<String> = [1.0, 2.0, 2.5, 3.0].into_iter().map(resolution).collect();
        assert_eq!(sizes, ["640×448", "1280×896", "1600×1120", "1920×1344"]);
    }
}
