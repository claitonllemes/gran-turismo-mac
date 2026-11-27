//! The Home screen: the car, the game's state and the one action that matters now (Play,
//! or what stands before it: the disc, the tools, the preparation). A gear leads to Settings.

use gpui::{
    Animation, AnimationExt, AnyElement, ClipboardItem, Context, FontWeight, InteractiveElement,
    IntoElement, ObjectFit, ParentElement, StatefulInteractiveElement, Styled, StyledImage, div,
    ease_in_out, img, prelude::FluentBuilder, px, relative,
};
use gpui_component::Disableable;
use gpui_component::button::ButtonVariants;
use gpui_component::hover_card::HoverCard;
use gpui_component::tooltip::Tooltip;
use std::time::Duration;

use gpui::Anchor;
use prep::i18n::t;
use prep::kit::Engine;
use prep::tr;

use crate::app::{Launcher, Screen};
use crate::art::Photo;
use crate::prepare::StepState;
use crate::state::{Busy, GameExit, duration};
use crate::theme::{Palette, Tone};
use crate::ui::{self, any, card, muted, note, row, small};

/// Home's photos, in the order they take turns.
const SLIDES: [Photo; 2] = [Photo::Front, Photo::Rear];
/// How long each photo stays before the next one fades in over it.
const HOLD: Duration = Duration::from_secs(8);
const FADE: Duration = Duration::from_millis(1600);
/// The top of the logo: a clear gap of about 36 points under the traffic lights'
/// bottom edge, so the logo does not crowd them.
const TOP_ROW_Y: f32 = crate::screens::settings::LIGHTS.1 + 14. + 36.;

/// Which of Home's photos shows: the slide count since the launcher opened.
#[derive(Default)]
pub struct Slideshow {
    turn: usize,
}

/// Advances Home's photo every hold and fade. Between fades nothing redraws: a timer moves the
/// turn, and only the fade itself animates, once (#176).
pub fn start_slideshow(cx: &mut Context<Launcher>) {
    cx.spawn(async move |this, cx| {
        loop {
            cx.background_executor().timer(HOLD + FADE).await;
            let alive = this.update(cx, |this, cx| {
                this.slideshow.turn += 1;
                if this.screen == Screen::Home {
                    cx.notify();
                }
            });
            if alive.is_err() {
                break;
            }
        }
    })
    .detach();
}

/// The photo behind Home: the current slide fading in over the previous one. Before the first
/// turn the next slide already sits under the first, hidden by it, so it is decoded by the time
/// it fades in.
fn photo(this: &Launcher) -> AnyElement {
    let layer = |photo: Photo| {
        img(crate::art::image(photo))
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .object_fit(ObjectFit::Cover)
    };
    let turn = this.slideshow.turn;
    let current = SLIDES[turn % SLIDES.len()];
    let under = SLIDES[(turn + SLIDES.len() - 1) % SLIDES.len()];
    let stack = div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .child(layer(under));
    if turn == 0 {
        return any(stack.child(layer(current)));
    }
    any(stack.child(layer(current).with_animation(
        ("home-photo", turn),
        Animation::new(FADE).with_easing(ease_in_out),
        |photo, delta| photo.opacity(delta),
    )))
}

/// What Home says about the game, from the most to the least urgent.
struct Stage {
    title: &'static str,
    detail: String,
    tone: Tone,
}

fn stage(this: &Launcher) -> Stage {
    let s = &this.status;
    match this.backend.busy {
        Busy::Playing => Stage {
            title: t("Em jogo", "Playing"),
            detail: t(
                "O launcher volta quando você fechar a janela do jogo.",
                "The launcher comes back when you close the game window.",
            )
            .into(),
            tone: Tone::Info,
        },
        Busy::Preparing if this.prep.cancelling => Stage {
            title: t("Cancelando…", "Cancelling…"),
            detail: String::new(),
            tone: Tone::Info,
        },
        Busy::Preparing => Stage {
            title: t("Instalando…", "Installing…"),
            detail: running_step(this).unwrap_or_else(|| {
                t(
                    "Traduzindo e compilando o jogo.",
                    "Translating and building the game.",
                )
                .into()
            }),
            tone: Tone::Info,
        },
        // No disc yet is the same as never installed: Install starts by asking for the ISO.
        Busy::Idle if s.disc.is_none() => Stage {
            title: t("Não instalado", "Not installed"),
            detail: String::new(),
            tone: Tone::Warn,
        },
        // Ready needs no explanation: the picture settings it will use show on hover.
        Busy::Idle if s.ready => Stage {
            title: t("Pronto para correr", "Ready to race"),
            detail: String::new(),
            tone: Tone::Ok,
        },
        Busy::Idle if !s.tools.ready() => Stage {
            title: t("Faltam ferramentas", "Tools missing"),
            detail: t(
                "A instalação compila o jogo no seu Mac.",
                "Installing builds the game on your Mac.",
            )
            .into(),
            tone: Tone::Warn,
        },
        // Never installed: the title says it all, the stamp's reason would only repeat it.
        Busy::Idle if s.never_prepared => Stage {
            title: t("Não instalado", "Not installed"),
            detail: String::new(),
            tone: Tone::Warn,
        },
        Busy::Idle => Stage {
            title: t("Precisa reinstalar", "Reinstall needed"),
            detail: s
                .reason
                .clone()
                .unwrap_or_else(|| t("motivo desconhecido", "unknown reason").into()),
            tone: Tone::Warn,
        },
    }
}

/// The settings the game will open with, as label and value, for the hover card of Ready.
fn summary(this: &Launcher) -> Vec<(&'static str, String)> {
    let settings = &this.backend.settings;
    vec![
        (
            t("Resolução", "Resolution"),
            format!(
                "{}{}",
                settings.resolution.label(),
                if settings.upscale() { " + MetalFX" } else { "" }
            ),
        ),
        (
            t("Formato", "Aspect"),
            if settings.widescreen { "16:9" } else { "4:3" }.to_string(),
        ),
        (
            t("Janela", "Window"),
            if settings.fullscreen {
                t("Tela cheia", "Fullscreen")
            } else {
                t("Janela", "Window")
            }
            .to_string(),
        ),
        (
            t("Cor", "Colour"),
            if settings.color32 {
                t("32 bits", "32-bit")
            } else {
                t("Como no PS2", "As on the PS2")
            }
            .to_string(),
        ),
    ]
}

/// The hover card of Ready: the settings, and where to change them.
fn summary_card(p: Palette, rows: Vec<(&'static str, String)>) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .p(px(4.))
        .min_w(px(220.))
        .text_size(px(13.))
        .children(rows.into_iter().map(move |(label, value)| {
            div()
                .flex()
                .flex_row()
                .justify_between()
                .gap(px(24.))
                .child(div().text_color(p.muted).child(label))
                .child(div().text_color(p.text).child(value))
        }))
        .child(
            // The line runs edge to edge: out through the card's 4 px and the popover's 12 px
            // padding, with the text kept in line with the rows above.
            div()
                .mt(px(4.))
                .mx(px(-16.))
                .px(px(16.))
                .pt(px(8.))
                .border_t_1()
                .border_color(p.line)
                .text_size(px(12.))
                .text_color(p.muted)
                .child(t("Muda em Ajustes.", "Change them in Settings.")),
        )
}

/// The step the preparation is on, with its progress when it has one.
fn running_step(this: &Launcher) -> Option<String> {
    crate::prepare::steps()
        .into_iter()
        .find_map(|(step, label)| {
            let view = this.prep.step(step);
            (view.state == StepState::Running).then(|| match view.progress {
                Some(progress) => format!("{label} · {:.0}%", progress * 100.),
                None => label.to_string(),
            })
        })
}

/// The running step (1 to 7) and the whole install's share done, from 0 to 1: each step
/// counts the same, and the running one adds its own progress when it reports one.
pub(crate) fn install_progress(this: &Launcher) -> (usize, f32) {
    let steps = crate::prepare::steps();
    let mut done = 0.;
    let mut current = 1;
    for (i, (step, _)) in steps.iter().enumerate() {
        let view = this.prep.step(*step);
        match view.state {
            StepState::Done => done += 1.,
            StepState::Running => {
                current = i + 1;
                done += view.progress.unwrap_or(0.);
            }
            _ => {}
        }
    }
    (current, done / steps.len() as f32)
}

/// The install's progress across the bottom of Home, and at the top of its details.
pub(crate) fn install_bar(p: &Palette, progress: f32) -> impl IntoElement {
    div()
        .h(px(4.))
        .w_full()
        .rounded(px(2.))
        .overflow_hidden()
        .bg(p.line)
        .child(
            div()
                .h_full()
                .w(relative(progress.clamp(0., 1.)))
                .rounded(px(2.))
                .bg(p.ink),
        )
}

/// The gear in the window's top-right corner, the one way to Settings (and from there to the
/// controls, the memory card, the disc and the logs). It mirrors the traffic lights: centred on
/// their line, the glyph as far from the right edge as they are from the left. It sits over the
/// window's drag strip, so the window draws it after the strip.
pub fn gear(p: &Palette, cx: &mut Context<Launcher>) -> gpui::Stateful<gpui::Div> {
    let (lights_x, lights_y) = crate::screens::settings::LIGHTS;
    let hover = p.panel;
    div()
        .id("go-settings")
        .absolute()
        .top(px(lights_y + 7. - GEAR / 2.))
        .right(px(lights_x - (GEAR - GEAR_GLYPH) / 2.))
        .flex()
        .items_center()
        .justify_center()
        .size(px(GEAR))
        .rounded_full()
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .tooltip(|window, cx| Tooltip::new(t("Ajustes", "Settings")).build(window, cx))
        .on_click(cx.listener(|this, _, _, cx| this.go(Screen::Settings, cx)))
        .child(img(crate::art::gear()).size(px(GEAR_GLYPH)))
}

/// The gear's round hover and its glyph.
const GEAR: f32 = 32.;
const GEAR_GLYPH: f32 = 20.;

/// Home: the car fills the window; the name and the links to the secondary screens sit in
/// the empty studio above it, the game's state and Play on the floor below it.
pub fn render(
    this: &mut Launcher,
    p: &Palette,
    banners: Vec<gpui::Div>,
    cx: &mut Context<Launcher>,
) -> gpui::Div {
    let s = this.status.clone();
    let busy = this.backend.busy;
    let stage = stage(this);

    // Notes that need the player, above the state line.
    let mut notes: Vec<AnyElement> = banners.into_iter().map(any).collect();
    if let Some(reset) = &this.backend.settings_note {
        notes.push(any(note(p, Tone::Warn, reset.clone())));
    }
    if s.disc.is_some() && !s.tools.ready() && busy == Busy::Idle {
        notes.push(any(tools(this, p, cx)));
    }
    if let Some(error) = &s.disc_error {
        notes.push(any(note(p, Tone::Error, error.clone())));
    }
    if let Some(exit) = this.last_exit.clone().filter(|_| busy == Busy::Idle)
        && !exit.normal()
    {
        notes.push(exit_note(this, &exit, p, cx));
    }
    let quick = s.ready && busy == Busy::Idle && s.pending.any();
    if quick {
        notes.push(any(note(
            p,
            Tone::Info,
            tr!("{} desde a instalação. A instalação rápida os traduz sem explorar o jogo de novo.", "{} since the installation. A quick install translates them without exploring the game again.",
                recorded(s.pending.functions, s.pending.programs)
            ),
        )));
    }

    // The install runs on Home, so its failure shows here too; Details has the log.
    if let Some(finished) = this
        .prep
        .finished
        .filter(|f| !f.ok && !f.cancelled && busy == Busy::Idle)
    {
        notes.push(any(note(
            p,
            Tone::Error,
            tr!(
                "A instalação falhou depois de {}.",
                "The installation failed after {}.",
                duration(finished.seconds)
            ),
        )
        .child(row().mt(px(8.)).child(
            ui::button("failed-details", t("Ver o log", "View Log")).on_click(
                cx.listener(|this, _, window, cx| super::prepare::open(this, window, cx)),
            ),
        ))));
    }

    let dot = match stage.tone {
        Tone::Ok => p.ok,
        Tone::Warn => p.warn,
        Tone::Error => p.error,
        Tone::Info => p.info,
    };
    let session = this
        .last_exit
        .as_ref()
        .filter(|exit| exit.normal() && busy == Busy::Idle)
        .map(|exit| {
            tr!(
                "Sessão anterior: {}",
                "Last session: {}",
                duration(exit.seconds)
            )
        });
    let headline = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.))
        .child(div().flex_none().size(px(8.)).rounded_full().bg(dot))
        .child(
            div()
                .flex_none()
                .text_size(px(20.))
                .font_weight(FontWeight::LIGHT)
                .child(stage.title),
        )
        .when(!stage.detail.is_empty(), |row| {
            row.child(
                muted(p, stage.detail)
                    .min_w_0()
                    .pl(px(4.))
                    .pt(px(3.))
                    .text_size(px(13.))
                    .truncate(),
            )
        });
    let headline = if s.ready && busy == Busy::Idle {
        let (palette, rows) = (*p, summary(this));
        ui::any(
            HoverCard::new("ready-summary")
                .anchor(Anchor::BottomLeft)
                .open_delay(Duration::from_millis(250))
                .trigger(headline)
                .content(move |_, _, _| summary_card(palette, rows.clone())),
        )
    } else {
        ui::any(headline)
    };
    let state = div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .min_w_0()
        .child(headline)
        .children(session.map(|session| small(p, session).pl(px(18.))))
        .when(busy == Busy::Preparing, |state| {
            let (step, _) = install_progress(this);
            let elapsed = this
                .prep
                .started
                .map_or(0, |started| started.elapsed().as_secs());
            state.child(
                small(
                    p,
                    tr!(
                        "Etapa {step} de 7 · {}",
                        "Step {step} of 7 · {}",
                        duration(elapsed)
                    ),
                )
                .pl(px(18.)),
            )
        });

    let primary = match busy {
        Busy::Preparing => ui::big_secondary_button("show-prepare", t("Detalhes", "Details"))
            .on_click(cx.listener(|this, _, window, cx| super::prepare::open(this, window, cx))),
        _ if s.disc.is_none() => ui::big_button("choose-iso", t("Instalar", "Install"))
            .disabled(busy != Busy::Idle)
            .on_click(cx.listener(|this, _, _, cx| this.choose_iso(true, cx))),
        _ if !s.ready => ui::big_button(
            "prepare",
            if s.never_prepared {
                t("Instalar", "Install")
            } else {
                t("Reinstalar", "Reinstall")
            },
        )
        .disabled(busy != Busy::Idle || !s.tools.ready())
        .on_click(cx.listener(|this, _, _, cx| this.start_prepare(false, cx))),
        _ => ui::big_button("play", t("Jogar", "Play"))
            .disabled(busy != Busy::Idle)
            .on_click(cx.listener(|this, _, _, cx| this.play(cx))),
    };
    // Before the install, the chosen ISO can still be swapped for another one.
    let change_iso = busy == Busy::Idle && s.disc.is_some() && !s.ready;
    let actions = div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(px(12.))
        .when(busy == Busy::Preparing, |row| {
            row.child(
                ui::big_secondary_button(
                    "cancel-prepare",
                    if this.prep.cancelling {
                        t("Cancelando…", "Cancelling…")
                    } else {
                        t("Cancelar", "Cancel")
                    },
                )
                .disabled(this.prep.cancelling)
                .on_click(cx.listener(|this, _, _, cx| this.cancel_prepare(cx))),
            )
        })
        .when(change_iso, |row| {
            row.child(
                ui::big_secondary_button("change-iso", t("Trocar", "Change"))
                    .on_click(cx.listener(|this, _, _, cx| this.choose_iso(false, cx))),
            )
        })
        .when(quick, |row| {
            row.child(
                ui::big_secondary_button("prepare-quick", t("Instalação rápida", "Quick Install"))
                    .disabled(!s.tools.ready())
                    .on_click(cx.listener(|this, _, _, cx| this.start_prepare(true, cx))),
            )
        })
        .child(primary);

    let top = div()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .flex()
        .flex_row()
        .items_start()
        .justify_between()
        .px(px(40.))
        .pt(px(TOP_ROW_Y))
        .child(ui::logo(60.));

    let bottom = div()
        .absolute()
        .bottom_0()
        .left_0()
        .right_0()
        .flex()
        .flex_col()
        .gap(px(14.))
        .px(px(40.))
        .pb(px(36.))
        .when(!notes.is_empty(), |bottom| {
            bottom.child(
                div()
                    .id("home-notes")
                    .flex()
                    .flex_col()
                    .max_w(px(600.))
                    .max_h(px(300.))
                    .overflow_y_scroll()
                    .gap(px(8.))
                    .children(notes),
            )
        })
        .child(
            div()
                .flex()
                .flex_row()
                .items_end()
                .justify_between()
                .gap(px(24.))
                .child(state)
                .child(actions),
        )
        .when(busy == Busy::Preparing, |bottom| {
            bottom.child(install_bar(p, install_progress(this).1))
        });

    div()
        .relative()
        .size_full()
        .overflow_hidden()
        .bg(p.bg)
        .child(photo(this))
        .child(top)
        .child(bottom)
}

/// Which build is running and which build the game was prepared with.
pub fn versions(this: &Launcher, p: &Palette) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .children(version_lines(this).into_iter().map(|line| small(p, line)))
}

/// The lines of [`versions`]: the running build and, once installed, the game's.
pub fn version_lines(this: &Launcher) -> Vec<String> {
    let build = prep::version::label(this.backend.build.as_ref());
    let version = env!("CARGO_PKG_VERSION");
    let engine = match &this.backend.engine {
        Engine::Kit(_) => tr!("App {version}, {build}", "App {version}, {build}"),
        Engine::Source(path) => tr!(
            "Dev {version}, {build} · repositório {}",
            "Dev {version}, {build} · repository {}",
            path.display()
        ),
    };
    let s = &this.status;
    let game = match (&s.game_build, s.prepared) {
        (Some(game), _) => Some(tr!(
            "Jogo instalado com o {}",
            "Game installed with {}",
            game.label()
        )),
        (None, true) => Some(
            t(
                "Jogo instalado com um build anterior ao registro de build",
                "Game installed with a build from before builds were recorded",
            )
            .to_string(),
        ),
        (None, false) => None,
    };
    std::iter::once(engine).chain(game).collect()
}

/// "3 funções novas e 1 microprograma novo da VU1".
pub fn recorded(functions: usize, programs: usize) -> String {
    let functions = match functions {
        0 => None,
        1 => Some(t("1 função nova", "1 new function").to_string()),
        n => Some(tr!("{n} funções novas", "{n} new functions")),
    };
    let programs = match programs {
        0 => None,
        1 => Some(t("1 microprograma novo da VU1", "1 new VU1 microprogram").to_string()),
        n => Some(tr!(
            "{n} microprogramas novos da VU1",
            "{n} new VU1 microprograms"
        )),
    };
    match (functions, programs) {
        (Some(f), Some(p)) => tr!("O jogo gravou {f} e {p}", "The game recorded {f} and {p}"),
        (Some(one), None) | (None, Some(one)) => {
            tr!("O jogo gravou {one}", "The game recorded {one}")
        }
        (None, None) => t("Nada gravado", "Nothing recorded").into(),
    }
}

fn exit_note(
    this: &Launcher,
    exit: &GameExit,
    p: &Palette,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let played = duration(exit.seconds);
    if exit.normal() {
        return any(note(
            p,
            Tone::Info,
            tr!(
                "Sessão anterior: {played} de jogo.",
                "Last session: {played} of play."
            ),
        ));
    }
    let why = exit.reason.clone().unwrap_or_else(|| {
        tr!(
            "código {}",
            "code {}",
            exit.code.map_or("?".to_string(), |code| code.to_string())
        )
    });
    let open = this.show_tail;
    any(note(
        p,
        Tone::Warn,
        tr!(
            "O jogo parou depois de {played}: {why}.",
            "The game stopped after {played}: {why}."
        ),
    )
    .child(
        row()
            .mt(px(8.))
            .child(crate::app::export_logs_button("exit-export-logs", cx))
            .child(small(
                p,
                t(
                    "Mande o .zip junto com o relato do problema.",
                    "Attach the .zip to your problem report.",
                ),
            )),
    )
    .child(
        div()
            .id("tail")
            .mt(px(6.))
            .cursor_pointer()
            .text_color(p.muted)
            .child(if open {
                t("▾ Últimas linhas do log", "▾ Last lines of the log")
            } else {
                t("▸ Últimas linhas do log", "▸ Last lines of the log")
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.show_tail = !this.show_tail;
                cx.notify();
            })),
    )
    .when(open, |note| {
        note.child(
            div()
                .mt(px(6.))
                .font_family(ui::MONO)
                .text_size(px(12.))
                .child(exit.tail.clone()),
        )
        .child(small(p, exit.log.display().to_string()))
    }))
}

pub fn tools(this: &Launcher, p: &Palette, cx: &mut Context<Launcher>) -> gpui::Div {
    let tools = &this.status.tools;
    let item = |ok: bool, name: &str| {
        div()
            .text_color(if ok { p.ok } else { p.error })
            .child(format!("{} {name}", if ok { "✓" } else { "✗" }))
    };
    let mut items: Vec<AnyElement> = vec![
        any(div().child(t(
            "A instalação compila o jogo no seu Mac e precisa destas ferramentas:",
            "Installing builds the game on your Mac and needs these tools:",
        ))),
        any(div()
            .flex()
            .flex_col()
            .my(px(8.))
            .child(item(tools.clt, "Xcode Command Line Tools (clang)"))
            .children(tools.cmake.map(|ok| item(ok, "CMake")))
            .children(tools.ninja.map(|ok| item(ok, "Ninja")))),
    ];
    if !tools.clt {
        items.push(any(row()
            .child(
                ui::button(
                    "install-clt",
                    t(
                        "Instalar as Command Line Tools",
                        "Install the Command Line Tools",
                    ),
                )
                .primary()
                .on_click(cx.listener(|this, _, _, cx| {
                    let result = crate::tools::install_clt().map_err(|e| e.to_string());
                    this.attempt(result, cx);
                })),
            )
            .child(small(
                p,
                t(
                    "Abre o instalador do macOS. Depois clique em Verificar de novo.",
                    "Opens the macOS installer. Then click Check Again.",
                ),
            ))));
    }
    if !tools.brew_command.is_empty() {
        let command = tools.brew_command.clone();
        items.push(any(div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .my(px(8.))
            .child(t(
                "Com o Homebrew (brew.sh), rode no Terminal:",
                "With Homebrew (brew.sh), run in Terminal:",
            ))
            .child(
                div()
                    .id("brew")
                    .font_family(ui::MONO)
                    .text_size(px(12.))
                    .bg(p.panel_2)
                    .border_1()
                    .border_color(p.line)
                    .rounded(px(5.))
                    .px(px(6.))
                    .py(px(2.))
                    .cursor_pointer()
                    .child(command.clone())
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(command.clone()))
                    }),
            )
            .child(small(p, t("(clique para copiar)", "(click to copy)")))));
    }
    items.push(any(row().child(
        ui::button("check-tools", t("Verificar de novo", "Check Again"))
            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
    )));
    card(p, t("Ferramentas", "Tools"), items)
}
