//! The Settings screen, in five sections picked in a sidebar that collapses to its icons: Video (the window, resolution, MetalFX, 32-bit colour,
//! 480p), Controls and Memory card (their own files in `screens/`), Game (the disc, the
//! preparation, the builds) and Support (logs, tools).
//!
//! Each change writes `launcher.json` right away; the game reads the settings when
//! it opens. The screen has no state of its own: the settings live in `Backend`.

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, img, prelude::FluentBuilder, px,
};
use gpui_component::Disableable;
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::switch::Switch;
use gpui_component::tooltip::Tooltip;

use prep::i18n::t;
use prep::tr;

use crate::app::{Launcher, Removal, Screen};
use crate::art::{Icon, Shade};
use crate::settings::{Resolution, Settings};
use crate::state::Busy;
use crate::theme::{Palette, Tone};
use crate::ui::{self, any, card, muted, note, small};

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
        Tab::Controls => super::controls::on_enter(this, cx),
        Tab::Card => super::card::on_enter(this, cx),
        _ => {}
    }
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

/// The sidebar's width open, and collapsed to its icons. Collapsed it still holds the traffic
/// lights (16 to about 70 points from the left edge).
const SIDEBAR_W: f32 = 212.;
const SIDEBAR_COLLAPSED_W: f32 = 80.;

/// The sections down the left: back to Home on top, the sections, and the button that collapses
/// the sidebar to its icons at the bottom. Collapsed, each icon names itself in a tooltip.
pub fn sidebar(this: &Launcher, p: &Palette, cx: &mut Context<Launcher>) -> gpui::Div {
    let collapsed = this.backend.settings.sidebar_collapsed;
    let current = this.settings_tab;
    let back = item(
        p,
        "settings-back",
        Icon::Back,
        t("Início", "Home"),
        false,
        collapsed,
    )
    .on_click(cx.listener(|this, _, _, cx| this.go(Screen::Home, cx)));
    let sections = Tab::ALL.into_iter().map(|tab| {
        item(
            p,
            SharedString::from(format!("settings-tab-{tab:?}")),
            tab.icon(),
            tab.label(),
            tab == current,
            collapsed,
        )
        .on_click(cx.listener(move |this, _, _, cx| open(this, tab, cx)))
    });
    let (toggle_icon, toggle_label) = if collapsed {
        (Icon::Expand, t("Expandir a barra", "Expand Sidebar"))
    } else {
        (Icon::Collapse, t("Recolher a barra", "Collapse Sidebar"))
    };
    let toggle = item(
        p,
        "settings-sidebar-toggle",
        toggle_icon,
        toggle_label,
        false,
        collapsed,
    )
    .on_click(cx.listener(|this, _, _, cx| {
        change(this, cx, |s| s.sidebar_collapsed = !s.sidebar_collapsed)
    }));
    div()
        .flex_none()
        .flex()
        .flex_col()
        .h_full()
        .w(px(if collapsed {
            SIDEBAR_COLLAPSED_W
        } else {
            SIDEBAR_W
        }))
        .border_r_1()
        .border_color(p.line)
        .pt(px(crate::app::DRAG_H + 14.))
        .pb(px(16.))
        .px(px(12.))
        .gap(px(4.))
        .child(back)
        .child(div().h(px(14.)))
        .children(sections)
        .child(div().flex_1())
        .child(toggle)
}

/// One sidebar row: the icon and, open, the name; the open section is the ink pill.
fn item(
    p: &Palette,
    id: impl Into<gpui::ElementId>,
    icon: Icon,
    label: &'static str,
    active: bool,
    collapsed: bool,
) -> gpui::Stateful<gpui::Div> {
    let mut hover_bg = p.panel;
    hover_bg.a = 0.7;
    let hover_text = p.text;
    let shade = if active { Shade::White } else { Shade::Muted };
    div()
        .id(id)
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(px(12.))
        .h(px(36.))
        .rounded(px(9.))
        .cursor_pointer()
        .text_size(px(14.))
        .map(|row| {
            if collapsed {
                row.justify_center()
                    .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
            } else {
                row.px(px(11.))
            }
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
        .when(!collapsed, |row| {
            row.child(div().min_w_0().truncate().child(label))
        })
}

pub fn render(
    this: &mut Launcher,
    p: &Palette,
    _window: &mut Window,
    cx: &mut Context<Launcher>,
) -> Vec<AnyElement> {
    let mut out = match this.settings_tab {
        Tab::Video => video(this, p, cx),
        Tab::Controls => super::controls::render(this, p, _window, cx),
        Tab::Card => super::card::render(this, p, _window, cx),
        Tab::Game => game(this, p, cx),
        Tab::Support => support(this, p, cx),
    };
    if this.settings_tab == Tab::Video {
        out.push(any(small(
            p,
            t(
                "Os ajustes valem na próxima vez que você abrir o jogo.",
                "Settings apply the next time you open the game.",
            ),
        )
        .px(px(4.))));
    }
    out
}

/// The window first (it sets the shape), then how the image is drawn, then the video signal.
fn video(this: &Launcher, p: &Palette, cx: &mut Context<Launcher>) -> Vec<AnyElement> {
    let settings = this.backend.settings.clone();
    vec![
        any(card(
            p,
            t("Janela", "Window"),
            vec![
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
                    false,
                    |s, on| s.fullscreen = on,
                    cx,
                ),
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
                    true,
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
                    true,
                    |s, on| s.fill_screen = on,
                    cx,
                ),
            ],
        )),
        any(card(
            p,
            t("Resolução", "Resolution"),
            vec![
                any(div().flex().flex_row().child(segmented(p, &settings, cx))),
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
            ],
        )),
        any(card(
            p,
            t("Qualidade", "Quality"),
            vec![
                toggle(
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
                    false,
                    |s, on| s.metalfx = on,
                    cx,
                ),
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
                    true,
                    |s, on| s.color32 = on,
                    cx,
                ),
            ],
        )),
        any(card(
            p,
            t("Sinal de vídeo", "Video signal"),
            vec![toggle(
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
                false,
                |s, on| s.progressive = on,
                cx,
            )],
        )),
    ]
}

/// The disc, the preparation and the builds: what Home only needs once.
fn game(this: &Launcher, p: &Palette, cx: &mut Context<Launcher>) -> Vec<AnyElement> {
    let s = this.status.clone();
    let busy = this.backend.busy;

    let mut disc_items: Vec<AnyElement> = Vec::new();
    match &s.disc {
        Some(disc) => disc_items.push(any(div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(14.))
            .child(
                div()
                    .flex_none()
                    .font_family(ui::MONO)
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .bg(p.panel_2)
                    .rounded(px(8.))
                    .px(px(12.))
                    .py(px(9.))
                    .child(disc.serial.clone()),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(disc.region.clone())
                    .child(small(p, disc.path.display().to_string()).truncate()),
            ))),
        None => disc_items.push(any(muted(
            p,
            t(
                "Escolha a imagem ISO do seu disco de Gran Turismo 4.",
                "Choose the ISO image of your Gran Turismo 4 disc.",
            ),
        ))),
    }
    if let Some(error) = &s.disc_error {
        disc_items.push(any(note(p, Tone::Error, error.clone())));
    }
    disc_items.push(any(ui::row().child(
        ui::button(
            "settings-choose-iso",
            if s.disc.is_some() {
                t("Trocar ISO…", "Change ISO…")
            } else {
                t("Escolher ISO…", "Choose ISO…")
            },
        )
        .disabled(busy != Busy::Idle)
        .on_click(cx.listener(|this, _, _, cx| this.choose_iso(false, cx))),
    )));

    let state = match busy {
        Busy::Preparing => note(p, Tone::Info, t("Instalando agora.", "Installing now.")),
        Busy::Playing => note(p, Tone::Info, t("O jogo está aberto.", "The game is open.")),
        Busy::Idle if s.ready => note(
            p,
            Tone::Ok,
            t("O jogo está instalado.", "The game is installed."),
        ),
        // The same words as Home: never installed, or installed but out of date.
        Busy::Idle => match s.reason.as_deref().filter(|_| s.prepared) {
            Some(reason) => note(
                p,
                Tone::Warn,
                tr!(
                    "Precisa reinstalar: {reason}.",
                    "Reinstall needed: {reason}."
                ),
            ),
            None => note(p, Tone::Warn, t("Não instalado.", "Not installed.")),
        },
    };
    let quick = s.ready && busy == Busy::Idle && s.pending.any();
    // Without a disc, Install asks for the ISO first, as on Home.
    let can_install = busy == Busy::Idle && (s.disc.is_none() || s.tools.ready());
    // The details only say something about an install this session ran.
    let ran = this.prep.started.is_some();
    let mut prep_items: Vec<AnyElement> = vec![
        any(small(
            p,
            t(
                "A instalação traduz o código do disco para C++ e o compila no seu Mac. Do zero \
             leva uns 3 minutos num M3 Pro. Reinstale depois de atualizar o app.",
                "Installing translates the disc's code to C++ and builds it on your Mac. From \
             scratch it takes about 3 minutes on an M3 Pro. Reinstall after updating the app.",
            ),
        )),
        any(state),
    ];
    if quick {
        prep_items.push(any(small(
            p,
            tr!(
                "{} desde a instalação.",
                "{} since the installation.",
                super::home::recorded(s.pending.functions, s.pending.programs)
            ),
        )));
    }
    prep_items.push(any(ui::row()
        .child(
            ui::button(
                "settings-prepare",
                if s.prepared {
                    t("Reinstalar", "Reinstall")
                } else {
                    t("Instalar", "Install")
                },
            )
            .disabled(!can_install)
            .on_click(cx.listener(|this, _, _, cx| {
                if this.status.disc.is_some() {
                    this.start_prepare(false, cx)
                } else {
                    this.choose_iso(true, cx)
                }
            })),
        )
        .when(quick, |row| {
            row.child(
                ui::button(
                    "settings-prepare-quick",
                    t("Instalação rápida", "Quick Install"),
                )
                .on_click(cx.listener(|this, _, _, cx| this.start_prepare(true, cx))),
            )
        })
        .when(ran, |row| {
            row.child(
                ui::button(
                    "settings-show-prepare",
                    t("Ver progresso e log", "Progress and Log"),
                )
                .on_click(
                    cx.listener(|this, _, window, cx| super::prepare::open(this, window, cx)),
                ),
            )
        })
        .when(s.installed, |row| {
            row.child(
                ui::destructive_button(p, "settings-uninstall", t("Desinstalar…", "Uninstall…"))
                    .disabled(busy != Busy::Idle)
                    .on_click(cx.listener(|this, _, _, cx| this.remove_data(Removal::Game, cx))),
            )
        })));

    vec![
        any(card(p, t("Disco", "Disc"), disc_items)),
        any(card(p, t("Instalação", "Installation"), prep_items)),
        any(card(
            p,
            t("Versão", "Version"),
            vec![
                any(this.version(p).mb(px(6.))),
                any(super::home::versions(this, p)),
            ],
        )),
    ]
}

/// Logs, the tools the installation needs and the data the launcher keeps.
fn support(this: &Launcher, p: &Palette, cx: &mut Context<Launcher>) -> Vec<AnyElement> {
    let running = this.backend.busy != Busy::Idle;
    vec![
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
                    )
                    .child(
                        ui::destructive_button(
                            p,
                            "settings-clear-logs",
                            t("Limpar logs…", "Clear Logs…"),
                        )
                        .disabled(running)
                        .on_click(
                            cx.listener(|this, _, _, cx| this.remove_data(Removal::Logs, cx)),
                        ),
                    )),
            ],
        )),
        any(super::home::tools(this, p, cx)),
        any(card(
            p,
            t("Dados", "Data"),
            vec![
                any(small(
                    p,
                    tr!(
                        "Tudo o que o launcher guarda fica em {}, mais o cache de shaders do jogo. \
                         Apagar tudo leva o jogo instalado, o memory card com os seus saves, os save \
                         states, as capturas, os ajustes e os logs; o seu ISO fica.",
                        "Everything the launcher keeps is in {}, plus the game's shader cache. \
                         Deleting it all takes the installed game, the memory card with your saves, \
                         save states, captures, settings and logs; your ISO stays.",
                        this.backend.root.display()
                    ),
                )),
                any(ui::row().child(
                    ui::destructive_button(
                        p,
                        "settings-delete-all",
                        t("Apagar todos os dados…", "Delete All Data…"),
                    )
                    .disabled(running)
                    .on_click(
                        cx.listener(|this, _, _, cx| this.remove_data(Removal::Everything, cx)),
                    ),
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
            Button::new(SharedString::from(format!(
                "resolution-{}",
                resolution.label()
            )))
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

/// One option: the name and the hint on the left, the switch on the right, and a hairline
/// above it when it follows another option in the same panel.
#[allow(clippy::too_many_arguments)]
fn toggle(
    p: &Palette,
    id: &'static str,
    label: &'static str,
    hint: &'static str,
    value: bool,
    rule: bool,
    set: fn(&mut Settings, bool),
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let launcher = cx.weak_entity();
    any(div()
        .flex()
        .flex_row()
        .items_start()
        .gap(px(24.))
        .py(px(12.))
        .when(rule, |row| row.border_t_1().border_color(p.line))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(3.))
                .child(div().text_size(px(14.)).child(label))
                .child(small(p, hint)),
        )
        .child(
            div().flex_none().pt(px(2.)).child(
                Switch::new(id)
                    .checked(value)
                    .color(p.ink)
                    .accessibility_label(label)
                    .on_click(move |on, _, cx| {
                        let on = *on;
                        let _ = launcher.update(cx, |this, cx| change(this, cx, |s| set(s, on)));
                    }),
            ),
        ))
}
