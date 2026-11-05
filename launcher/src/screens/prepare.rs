//! A tela Preparar (#38): o estado de cada etapa do `prep`, a barra de
//! andamento, o tempo decorrido e o log.
//!
//! O estado da tela fica em [`State`], guardado em `Launcher::prepare_screen`.
//! O modelo das etapas e do log vem de `crate::prepare`.

use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, Context, FontWeight, InteractiveElement, ParentElement,
    ScrollHandle, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder,
    pulsating_between, px, relative,
};
use gpui_component::Disableable;
use gpui_component::button::ButtonVariants;

use crate::app::{Launcher, Screen};
use prep::i18n::t;
use prep::tr;

use crate::prepare::{LogKind, StepState, steps};
use crate::state::{Busy, duration};
use crate::theme::{Palette, Tone};
use crate::ui::{self, any, card, muted, note, row, small};

/// O estado próprio da tela.
#[derive(Default)]
pub struct State {
    /// A rolagem do log, que acompanha o fim enquanto ninguém sobe.
    log: ScrollHandle,
}

/// Chamado quando a aba abre.
pub fn on_enter(this: &mut Launcher, _cx: &mut Context<Launcher>) {
    this.prepare_screen.log.scroll_to_bottom();
}

/// Chamado quando a preparação começa: redesenha a cada segundo para o tempo
/// decorrido andar, até a preparação acabar.
pub fn on_start(this: &mut Launcher, cx: &mut Context<Launcher>) {
    this.prepare_screen.log = ScrollHandle::new();
    cx.spawn(async move |this, cx| {
        loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let running = this.update(cx, |this, cx| {
                if this.screen == Screen::Prepare {
                    cx.notify();
                }
                this.backend.busy == Busy::Preparing
            });
            if !matches!(running, Ok(true)) {
                break;
            }
        }
    })
    .detach();
}

/// Chamado antes de cada mensagem do `prep` entrar no log: se o log estava
/// no fim, continua no fim.
pub fn before_message(this: &mut Launcher) {
    let log = &this.prepare_screen.log;
    if log.offset().y <= -log.max_offset().y + px(8.) {
        log.scroll_to_bottom();
    }
}

pub fn render(
    this: &mut Launcher,
    p: &Palette,
    _window: &mut Window,
    cx: &mut Context<Launcher>,
) -> Vec<AnyElement> {
    let s = this.status.clone();
    let busy = this.backend.busy;
    let running = busy == Busy::Preparing;
    let prep = &this.prep;

    let header = if running {
        let elapsed = prep
            .started
            .map(|started| duration(started.elapsed().as_secs()))
            .unwrap_or_default();
        note(
            p,
            Tone::Info,
            tr!(
                "Preparando há {elapsed}. Do zero leva uns 3 minutos num M3 Pro; a exploração \
                 roda o jogo sem janela.",
                "Preparing for {elapsed}. From scratch it takes about 3 minutes on an M3 Pro; exploration \
                 runs the game without a window."
            ),
        )
    } else if let Some(finished) = prep.finished {
        if finished.ok {
            note(
                p,
                Tone::Ok,
                tr!(
                    "Pronto em {}. Volte ao Início para jogar.",
                    "Done in {}. Go back to Home to play.",
                    duration(finished.seconds)
                ),
            )
        } else {
            let failed = steps()
                .into_iter()
                .find(|&(step, _)| prep.step(step).state == StepState::Error)
                .map(|(_, label)| tr!(" em \"{label}\"", " in \"{label}\""))
                .unwrap_or_default();
            note(
                p,
                Tone::Error,
                tr!(
                    "A preparação falhou{failed}. O motivo está no log abaixo; a saída de cada \
                     ferramenta fica em {}.",
                    "The preparation failed{failed}. The reason is in the log below; each \
                     tool's output is in {}.",
                    this.backend.layout().prep_logs().display()
                ),
            )
            .child(
                row()
                    .mt(px(8.))
                    .child(crate::app::export_logs_button("prep-export-logs", cx))
                    .child(small(
                        p,
                        t(
                            "Mande o .zip junto com o relato do problema.",
                            "Attach the .zip to your problem report.",
                        ),
                    )),
            )
        }
    } else if s.ready {
        note(
            p,
            Tone::Ok,
            t("O jogo já está preparado.", "The game is already prepared."),
        )
    } else if let Some(reason) = &s.reason {
        note(
            p,
            Tone::Warn,
            tr!("Precisa preparar: {reason}.", "Needs preparing: {reason}."),
        )
    } else {
        note(
            p,
            Tone::Warn,
            t("Escolha o ISO no Início.", "Choose the ISO on Home."),
        )
    };

    let steps = div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .mt(px(14.))
        .children(steps().into_iter().map(|(step, label)| {
            let view = prep.step(step);
            let color = match view.state {
                StepState::Pending => p.muted,
                StepState::Running | StepState::Done => p.text,
                StepState::Error => p.error,
            };
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap(px(10.))
                .text_color(color)
                .child(mark(p, step.id(), view.state))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(label)
                        .when(!view.detail.is_empty(), |this| {
                            this.child(small(p, view.detail.clone()))
                        })
                        .when_some(
                            view.progress.filter(|_| view.state == StepState::Running),
                            |this, progress| this.child(bar(p, progress)),
                        ),
                )
        }));

    let log = div()
        .id("prep-log")
        .h(px(220.))
        .overflow_y_scroll()
        .track_scroll(&this.prepare_screen.log)
        .bg(p.nav)
        .rounded(px(8.))
        .px(px(10.))
        .py(px(8.))
        .font_family(ui::MONO)
        .text_size(px(12.))
        .line_height(relative(1.55))
        .when(prep.log.is_empty(), |log| {
            log.child(muted(p, t("Nada ainda.", "Nothing yet.")))
        })
        .children(prep.log.iter().map(|line| {
            let line_div = div().child(line.text.clone());
            match line.kind {
                LogKind::Info => line_div,
                LogKind::Step => line_div.mt(px(4.)).text_color(p.info),
                LogKind::Warning => line_div.text_color(p.warn),
                LogKind::Error => line_div.text_color(p.error),
            }
        }));

    let can_prepare = !running && s.disc.is_some() && s.tools.ready() && busy == Busy::Idle;
    vec![
        any(card(
            p,
            t("Preparação", "Preparation"),
            vec![
                any(header),
                any(row()
                    .child(
                        ui::button(
                            "prepare-again",
                            if s.ready {
                                t("Preparar de novo", "Prepare Again")
                            } else {
                                t("Preparar", "Prepare")
                            },
                        )
                        .primary()
                        .disabled(!can_prepare)
                        .on_click(cx.listener(|this, _, _, cx| this.start_prepare(false, cx))),
                    )
                    .child(small(p, this.backend.root.display().to_string()))),
                any(steps),
            ],
        )),
        any(card(p, "Log", vec![any(log)])),
    ]
}

/// O círculo de cada etapa: vazio, pulsando, ✓ ou ✗.
fn mark(p: &Palette, id: &'static str, state: StepState) -> AnyElement {
    let (border, symbol, color) = match state {
        StepState::Pending => (p.line, "", p.muted),
        StepState::Running => (p.accent, "", p.accent),
        StepState::Done => (p.ok, "✓", p.ok),
        StepState::Error => (p.error, "✗", p.error),
    };
    let circle = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(20.))
        .mt(px(1.))
        .rounded_full()
        .border_2()
        .border_color(border)
        .text_size(px(11.))
        .font_weight(FontWeight::BOLD)
        .text_color(color)
        .child(symbol);
    if state == StepState::Running {
        any(circle.with_animation(
            id,
            Animation::new(Duration::from_millis(1200))
                .repeat()
                .with_easing(pulsating_between(0.3, 1.0)),
            |circle, delta| circle.opacity(delta),
        ))
    } else {
        any(circle)
    }
}

/// A barra de andamento de uma compilação, de 0 a 1.
fn bar(p: &Palette, progress: f32) -> AnyElement {
    any(div()
        .h(px(4.))
        .mt(px(5.))
        .rounded(px(2.))
        .overflow_hidden()
        .bg(p.panel_2)
        .child(
            div()
                .h_full()
                .w(relative(progress.clamp(0., 1.)))
                .bg(p.accent),
        ))
}
