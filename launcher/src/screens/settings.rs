//! The Settings screen: resolution, MetalFX, 32-bit colour, widescreen, filling the screen in races, full screen and logs.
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
use crate::settings::{Resolution, Settings};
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
            t("Resolução", "Resolution"),
            vec![
                any(div()
                    .flex()
                    .flex_row()
                    .child(segmented(p, &settings, cx))),
                any(small(
                    p,
                    t(
                        "O jogo é desenhado na GPU com pelo menos as linhas da resolução escolhida \
                     (o tamanho embaixo de cada uma). 1080p é o padrão; 1440p deixa a imagem mais \
                     nítida e pesa mais na GPU. 4K desenha como 1440p e amplia com o MetalFX, para \
                     manter 60 fps.",
                        "The game is drawn on the GPU with at least the lines of the chosen \
                     resolution (the size under each one). 1080p is the default; 1440p makes the \
                     image sharper and weighs more on the GPU. 4K draws as 1440p and scales up \
                     with MetalFX, to keep 60 fps.",
                    ),
                )
                .mt(px(12.))),
                any(div().mt(px(8.)).child(toggle(
                    p,
                    "metalfx",
                    "MetalFX",
                    t(
                        "Quando a janela é maior que a imagem, amplia com o MetalFX da Apple: \
                     bordas e texto mais definidos. Não acrescenta detalhe como uma \
                     resolução maior.",
                        "When the window is larger than the image, scales it up with Apple's \
                     MetalFX: crisper edges and text. It does not add detail like a higher \
                     resolution.",
                    ),
                    settings.metalfx,
                    |s, on| s.metalfx = on,
                    cx,
                ))),
                toggle(
                    p,
                    "color32",
                    t("Cor de 32 bits", "32-bit colour"),
                    t(
                        "As corridas saem com 8 bits por cor, em vez dos 5 bits da tela do PS2: \
                     céu e pintura sem faixas nem pontilhado. Os menus não mudam. Vai além do \
                     PS2; desligado, a imagem fica como no console.",
                        "Races show 8 bits per colour instead of the PS2 screen's 5 bits: skies \
                     and paint without banding or dither dots. The menus do not change. It goes \
                     beyond the PS2; off, the image stays as on the console.",
                    ),
                    settings.color32,
                    |s, on| s.color32 = on,
                    cx,
                ),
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
                    "fill-screen",
                    t("Preencher a tela nas corridas", "Fill the screen in races"),
                    t(
                        "Numa tela que não é 16:9, como a do MacBook em tela cheia (16:10), a \
                     corrida ocupa a tela toda: o 3D mostra mais em cima e embaixo, e o HUD, o \
                     texto e o retrovisor ficam como em 16:9. Menus, vídeos e o modo foto \
                     continuam em 16:9 com faixas. Segue o formato da janela (uma mudança \
                     vale na corrida seguinte) e precisa do widescreen.",
                        "On a screen that is not 16:9, such as a MacBook's in fullscreen (16:10), \
                     races fill the whole screen: the 3D shows more above and below, and the \
                     HUD, text and mirror stay as in 16:9. Menus, movies and photo mode stay \
                     16:9 with bars. It follows the window's shape (a change \
                     applies from the next race) and needs widescreen.",
                    ),
                    settings.fill_screen,
                    |s, on| s.fill_screen = on,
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

/// The resolutions side by side: a border around them, a line between them and the
/// chosen one in red.
fn segmented(p: &Palette, settings: &Settings, cx: &mut Context<Launcher>) -> gpui::Div {
    const ALL: [Resolution; 3] = Resolution::ALL;
    // The inner radius: 9 px of the border minus 1 px of the line.
    let inner = px(8.);
    div()
        .flex()
        .flex_row()
        .border_1()
        .border_color(p.line)
        .rounded(px(9.))
        .children(ALL.into_iter().enumerate().map(|(i, resolution)| {
            let active = resolution == settings.resolution;
            let size = resolution.internal_size(settings.widescreen);
            let label = SharedString::from(resolution.label());
            Button::new(SharedString::from(format!("resolution-{}", resolution.label())))
                .accessibility_label(format!("{label}, {size}"))
                .toggled(active)
                .map(|b| if active { b.primary() } else { b.ghost() })
                .rounded(px(0.))
                .h_auto()
                .px(px(22.))
                .py(px(8.))
                .when(i == 0, |b| b.rounded_l(inner))
                .when(i == ALL.len() - 1, |b| b.rounded_r(inner))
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
                    change(this, cx, |s| s.resolution = resolution);
                }))
        }))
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
