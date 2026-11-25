//! The Home screen: tools, disc and game.

use gpui::{
    AnyElement, ClipboardItem, Context, FontWeight, InteractiveElement, ParentElement,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px,
};
use gpui_component::Disableable;
use gpui_component::button::ButtonVariants;
use prep::i18n::t;
use prep::kit::Engine;
use prep::tr;

use crate::app::Launcher;
use crate::state::{Busy, GameExit, duration};
use crate::theme::{Palette, Tone};
use crate::ui::{self, any, card, muted, note, row, small};

pub fn render(
    this: &mut Launcher,
    p: &Palette,
    _window: &mut gpui::Window,
    cx: &mut Context<Launcher>,
) -> Vec<AnyElement> {
    let s = this.status.clone();
    let busy = this.backend.busy;
    let settings = this.backend.settings.clone();
    let mut out = Vec::new();
    if let Some(reset) = &this.backend.settings_note {
        out.push(any(note(p, Tone::Warn, reset.clone())));
    }
    if !s.tools.ready() {
        out.push(any(tools(this, p, cx)));
    }

    let disc = s.disc.clone();
    let mut items: Vec<AnyElement> = Vec::new();
    match &disc {
        Some(disc) => items.push(any(div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(14.))
            .child(
                div()
                    .flex_none()
                    .font_family(ui::MONO)
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .bg(p.panel_2)
                    .border_1()
                    .border_color(p.line)
                    .rounded(px(8.))
                    .px(px(12.))
                    .py(px(10.))
                    .child(disc.serial.clone()),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(disc.region.clone())
                    .child(muted(p, disc.path.display().to_string())),
            ))),
        None => items.push(any(muted(
            p,
            t(
                "Escolha a imagem ISO do seu disco de Gran Turismo 4.",
                "Choose the ISO image of your Gran Turismo 4 disc.",
            ),
        ))),
    }
    if let Some(error) = &s.disc_error {
        items.push(any(note(p, Tone::Error, error.clone())));
    }
    items.push(any(row().child(
        ui::button(
            "choose-iso",
            if disc.is_some() {
                t("Trocar ISO…", "Change ISO…")
            } else {
                t("Escolher ISO…", "Choose ISO…")
            },
        )
        .disabled(busy != Busy::Idle)
        .on_click(cx.listener(|this, _, _, cx| this.choose_iso(cx))),
    )));
    out.push(any(card(p, t("Disco", "Disc"), items)));

    if disc.is_some() {
        let mut items: Vec<AnyElement> = Vec::new();
        items.push(any(match busy {
            Busy::Preparing => note(
                p,
                Tone::Info,
                t(
                    "Preparando… acompanhe na tela Preparar.",
                    "Preparing… follow it on the Prepare screen.",
                ),
            ),
            Busy::Playing => note(
                p,
                Tone::Info,
                t(
                    "O jogo está aberto. O launcher volta quando você fechar a janela do jogo.",
                    "The game is open. The launcher comes back when you close the game window.",
                ),
            ),
            Busy::Idle if s.ready => note(p, Tone::Ok, t("Pronto para jogar.", "Ready to play.")),
            Busy::Idle => note(
                p,
                Tone::Warn,
                tr!(
                    "Precisa preparar: {}.",
                    "Needs preparing: {}.",
                    s.reason
                        .as_deref()
                        .unwrap_or(t("motivo desconhecido", "unknown reason"))
                ),
            ),
        }));
        if let Some(exit) = this.last_exit.clone().filter(|_| busy == Busy::Idle) {
            items.push(any(exit_note(this, &exit, p, cx)));
        }
        let quick = s.ready && busy == Busy::Idle && s.pending.any();
        if quick {
            items.push(any(note(
                p,
                Tone::Info,
                tr!("{} desde a preparação. A preparação rápida os traduz sem explorar o jogo de novo.", "{} since the preparation. A quick preparation translates them without exploring the game again.",
                    recorded(s.pending.functions, s.pending.programs)
                ),
            )));
        }
        let again = s.reason.is_some() && !s.never_prepared;
        items.push(any(row()
            .child(
                ui::big_button("play", t("Jogar", "Play"))
                    .disabled(!s.ready || busy != Busy::Idle)
                    .on_click(cx.listener(|this, _, _, cx| this.play(cx))),
            )
            .when(quick, |row| {
                row.child(
                    ui::button("prepare-quick", t("Preparar rápido", "Quick Prepare"))
                        .disabled(!s.tools.ready())
                        .on_click(cx.listener(|this, _, _, cx| this.start_prepare(true, cx))),
                )
            })
            .when(!s.ready || busy == Busy::Preparing, |row| {
                row.child(
                    ui::button(
                        "prepare",
                        if again {
                            t("Preparar de novo", "Prepare Again")
                        } else {
                            t("Preparar", "Prepare")
                        },
                    )
                    .disabled(busy != Busy::Idle || !s.tools.ready())
                    .on_click(cx.listener(|this, _, _, cx| this.start_prepare(false, cx))),
                )
            })));
        items.push(any(small(
            p,
            tr!(
                "{}{} · {} · {} · Esc abre o menu no jogo, F11 alterna a tela cheia",
                "{}{} · {} · {} · Esc opens the in-game menu, F11 toggles fullscreen",
                settings.resolution.label(),
                if settings.upscale() { " + MetalFX" } else { "" },
                if settings.widescreen {
                    "widescreen"
                } else {
                    "4:3"
                },
                if settings.fullscreen {
                    t("tela cheia", "fullscreen")
                } else {
                    t("janela", "window")
                },
            ),
        )
        .mt(px(8.))));
        out.push(any(card(p, t("Jogo", "Game"), items)));
    }

    out.push(any(versions(this, p)));
    out
}

/// Which build is running and which build the game was prepared with.
fn versions(this: &Launcher, p: &Palette) -> gpui::Div {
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
            "Jogo preparado com o {}",
            "Game prepared with {}",
            game.label()
        )),
        (None, true) => Some(
            t(
                "Jogo preparado com um build anterior ao registro de build",
                "Game prepared with a build from before builds were recorded",
            )
            .to_string(),
        ),
        (None, false) => None,
    };
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(small(p, engine))
        .children(game.map(|game| small(p, game)))
}

/// "3 funções novas e 1 microprograma novo da VU1".
fn recorded(functions: usize, programs: usize) -> String {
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

fn tools(this: &Launcher, p: &Palette, cx: &mut Context<Launcher>) -> gpui::Div {
    let tools = &this.status.tools;
    let item = |ok: bool, name: &str| {
        div()
            .text_color(if ok { p.ok } else { p.error })
            .child(format!("{} {name}", if ok { "✓" } else { "✗" }))
    };
    let mut items: Vec<AnyElement> = vec![
        any(div().child(t(
            "A preparação compila o jogo no seu Mac e precisa destas ferramentas:",
            "Preparing builds the game on your Mac and needs these tools:",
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
