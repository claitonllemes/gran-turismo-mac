//! A tela Início: ferramentas, disco e jogo.

use gpui::{
    AnyElement, ClipboardItem, Context, FontWeight, InteractiveElement, ParentElement,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px,
};
use gpui_component::Disableable;
use gpui_component::button::ButtonVariants;
use prep::kit::Engine;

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
            "Escolha a imagem ISO do seu disco de Gran Turismo 4.",
        ))),
    }
    if let Some(error) = &s.disc_error {
        items.push(any(note(p, Tone::Error, error.clone())));
    }
    if disc.as_ref().is_some_and(|disc| !disc.tested) {
        items.push(any(note(
            p,
            Tone::Warn,
            "Só a versão americana (SCUS-97328) foi testada.",
        )));
    }
    items.push(any(row().child(
        ui::button(
            "choose-iso",
            if disc.is_some() {
                "Trocar ISO…"
            } else {
                "Escolher ISO…"
            },
        )
        .disabled(busy != Busy::Idle)
        .on_click(cx.listener(|this, _, _, cx| this.choose_iso(cx))),
    )));
    out.push(any(card(p, "Disco", items)));

    if disc.is_some() {
        let mut items: Vec<AnyElement> = Vec::new();
        items.push(any(match busy {
            Busy::Preparing => note(p, Tone::Info, "Preparando… acompanhe na tela Preparar."),
            Busy::Playing => note(
                p,
                Tone::Info,
                "O jogo está aberto. O launcher volta quando você fechar a janela do jogo.",
            ),
            Busy::Idle if s.ready => note(p, Tone::Ok, "Pronto para jogar."),
            Busy::Idle => note(
                p,
                Tone::Warn,
                format!(
                    "Precisa preparar: {}.",
                    s.reason.as_deref().unwrap_or("motivo desconhecido")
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
                format!(
                    "{} desde a preparação. A preparação rápida os traduz sem explorar o jogo de novo.",
                    recorded(s.pending.functions, s.pending.programs)
                ),
            )));
        }
        let again = s
            .reason
            .as_deref()
            .is_some_and(|reason| reason != "o jogo ainda não foi preparado");
        items.push(any(row()
            .child(
                ui::big_button("play", "Jogar")
                    .disabled(!s.ready || busy != Busy::Idle)
                    .on_click(cx.listener(|this, _, _, cx| this.play(cx))),
            )
            .when(quick, |row| {
                row.child(
                    ui::button("prepare-quick", "Preparar rápido")
                        .disabled(!s.tools.ready())
                        .on_click(cx.listener(|this, _, _, cx| this.start_prepare(true, cx))),
                )
            })
            .when(!s.ready || busy == Busy::Preparing, |row| {
                row.child(
                    ui::button(
                        "prepare",
                        if again {
                            "Preparar de novo"
                        } else {
                            "Preparar"
                        },
                    )
                    .disabled(busy != Busy::Idle || !s.tools.ready())
                    .on_click(cx.listener(|this, _, _, cx| this.start_prepare(false, cx))),
                )
            })));
        items.push(any(small(
            p,
            format!(
                "{}x{} · {} · {} · Esc abre o menu no jogo, F11 alterna a tela cheia",
                settings.scale,
                if settings.metalfx { " + MetalFX" } else { "" },
                if settings.widescreen {
                    "widescreen"
                } else {
                    "4:3"
                },
                if settings.fullscreen {
                    "tela cheia"
                } else {
                    "janela"
                },
            ),
        )
        .mt(px(8.))));
        out.push(any(card(p, "Jogo", items)));
    }

    out.push(any(small(
        p,
        match &this.backend.engine {
            Engine::Kit(_) => "Motor do app".to_string(),
            Engine::Source(path) => format!("Motor do repositório: {}", path.display()),
        },
    )));
    out
}

/// "3 funções novas e 1 microprograma novo da VU1".
fn recorded(functions: usize, programs: usize) -> String {
    let functions = match functions {
        0 => None,
        1 => Some("1 função nova".to_string()),
        n => Some(format!("{n} funções novas")),
    };
    let programs = match programs {
        0 => None,
        1 => Some("1 microprograma novo da VU1".to_string()),
        n => Some(format!("{n} microprogramas novos da VU1")),
    };
    match (functions, programs) {
        (Some(f), Some(p)) => format!("O jogo gravou {f} e {p}"),
        (Some(one), None) | (None, Some(one)) => format!("O jogo gravou {one}"),
        (None, None) => "Nada gravado".into(),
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
            format!("Sessão anterior: {played} de jogo."),
        ));
    }
    let why = exit.reason.clone().unwrap_or_else(|| {
        format!(
            "código {}",
            exit.code.map_or("?".to_string(), |code| code.to_string())
        )
    });
    let open = this.show_tail;
    any(note(
        p,
        Tone::Warn,
        format!("O jogo parou depois de {played}: {why}."),
    )
    .child(
        row()
            .mt(px(8.))
            .child(crate::app::export_logs_button("exit-export-logs", cx))
            .child(small(p, "Mande o .zip junto com o relato do problema.")),
    )
    .child(
        div()
            .id("tail")
            .mt(px(6.))
            .cursor_pointer()
            .text_color(p.muted)
            .child(if open {
                "▾ Últimas linhas do log"
            } else {
                "▸ Últimas linhas do log"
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
    let t = &this.status.tools;
    let item = |ok: bool, name: &str| {
        div()
            .text_color(if ok { p.ok } else { p.error })
            .child(format!("{} {name}", if ok { "✓" } else { "✗" }))
    };
    let mut items: Vec<AnyElement> = vec![
        any(div().child("A preparação compila o jogo no seu Mac e precisa destas ferramentas:")),
        any(div()
            .flex()
            .flex_col()
            .my(px(8.))
            .child(item(t.clt, "Xcode Command Line Tools (clang)"))
            .children(t.cmake.map(|ok| item(ok, "CMake")))
            .children(t.ninja.map(|ok| item(ok, "Ninja")))),
    ];
    if !t.clt {
        items.push(any(row()
            .child(
                ui::button("install-clt", "Instalar as Command Line Tools")
                    .primary()
                    .on_click(cx.listener(|this, _, _, cx| {
                        let result = crate::tools::install_clt().map_err(|e| e.to_string());
                        this.attempt(result, cx);
                    })),
            )
            .child(small(
                p,
                "Abre o instalador do macOS. Depois clique em Verificar de novo.",
            ))));
    }
    if !t.brew_command.is_empty() {
        let command = t.brew_command.clone();
        items.push(any(div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .my(px(8.))
            .child("Com o Homebrew (brew.sh), rode no Terminal:")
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
            .child(small(p, "(clique para copiar)"))));
    }
    items.push(any(row().child(
        ui::button("check-tools", "Verificar de novo")
            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
    )));
    card(p, "Ferramentas", items)
}
