//! The installation's details (#38, #171, #175): the state of each `prep` step and its progress,
//! in a modal over Home or Settings, with the log one click away. Home itself shows the install's
//! line and bar; this is only where to look when something needs a closer look.
//!
//! The modal's state is in [`State`], kept in `Launcher::prepare_screen`.
//! The model of the steps and the log comes from `crate::prepare`.

use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, ClipboardItem, Context, FocusHandle, FontWeight,
    InteractiveElement, KeyDownEvent, MouseButton, ParentElement, PathBuilder, Rgba, ScrollHandle,
    StatefulInteractiveElement, Styled, Window, canvas, div, hsla, point, prelude::FluentBuilder,
    pulsating_between, px, relative, rgb,
};
use gpui_component::Disableable;
use gpui_component::button::{Button, ButtonVariants};

use crate::app::Launcher;
use prep::i18n::t;
use prep::tr;

use crate::prepare::{LogKind, StepState, steps};
use crate::state::{Busy, duration};
use crate::theme::{Palette, Tone};
use crate::ui::{self, any, small};

/// The widest and tallest the modal gets; on a smaller window it keeps a margin around it.
const MODAL_W: f32 = 760.;
const MODAL_H: f32 = 720.;
const MODAL_MARGIN: f32 = 40.;

/// The log's own colours: a dark panel, like a terminal, so the monospaced lines stand apart
/// from the white modal and read at a glance. Warnings and errors are lighter than the
/// palette's, which are made for white.
const LOG_BG: u32 = 0x1c1c1e;
const LOG_TEXT: u32 = 0xe6e6e6;
const LOG_STEP: u32 = 0xffffff;
const LOG_MUTED: u32 = 0x8e8e93;
const LOG_WARN: u32 = 0xffb547;
const LOG_ERROR: u32 = 0xff7a7a;

/// The modal's own state.
#[derive(Default)]
pub struct State {
    /// Whether the details are open.
    pub open: bool,
    /// The log's scroll, which follows the end while nobody scrolls up.
    log: ScrollHandle,
    /// Whether the log replaces the steps, as the player chose; `None` until they choose, and
    /// then the log shows only after a failure, where its end holds the reason.
    log_shown: Option<bool>,
    /// Takes the keyboard while the modal is open, for Escape.
    focus: Option<FocusHandle>,
}

impl State {
    /// What takes the keyboard while the modal is open, once it has opened.
    pub fn focus(&self) -> Option<FocusHandle> {
        self.focus.clone()
    }
}

/// Opens the details over the current screen, with the log at its end, in the overlay window
/// that blurs the screen behind it ([`crate::overlay`]).
pub fn open(this: &mut Launcher, window: &mut Window, cx: &mut Context<Launcher>) {
    let state = &mut this.prepare_screen;
    state.open = true;
    state.log.scroll_to_bottom();
    let focus = state.focus.get_or_insert_with(|| cx.focus_handle()).clone();
    window.focus(&focus, cx);
    crate::overlay::show(this, window, cx);
    cx.notify();
}

pub fn close(this: &mut Launcher, cx: &mut Context<Launcher>) {
    this.prepare_screen.open = false;
    crate::overlay::hide(this, cx);
    cx.notify();
}

/// Called when the installation starts: redraws every second so the elapsed time advances,
/// until the installation ends.
pub fn on_start(this: &mut Launcher, cx: &mut Context<Launcher>) {
    this.prepare_screen.log = ScrollHandle::new();
    this.prepare_screen.log_shown = None;
    cx.spawn(async move |this, cx| {
        loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let running = this.update(cx, |this, cx| {
                cx.notify();
                this.backend.busy == Busy::Preparing
            });
            if !matches!(running, Ok(true)) {
                break;
            }
        }
    })
    .detach();
}

/// Shows or hides the log in place of the steps; shown, it opens at its end.
fn show_log(this: &mut Launcher, shown: bool, cx: &mut Context<Launcher>) {
    let state = &mut this.prepare_screen;
    state.log_shown = Some(shown);
    if shown {
        state.log.scroll_to_bottom();
    }
    cx.notify();
}

/// Called before each `prep` message enters the log: if the log was
/// at the end, it stays at the end.
pub fn before_message(this: &mut Launcher) {
    let log = &this.prepare_screen.log;
    if log.offset().y <= -log.max_offset().y + px(8.) {
        log.scroll_to_bottom();
    }
}

/// The modal over the whole window, or nothing while it is closed. A click on the dimmed
/// backdrop, the × or Escape closes it.
///
/// Laid out like the rest of the launcher: a light title with the state under it, Home's
/// progress bar and the steps as a quiet list with room between them; the modal fits them. The
/// log stays behind a button: shown, it takes the steps' place at their height, so the modal
/// does not move, as a dark panel with room for its lines.
pub fn render(
    this: &mut Launcher,
    p: &Palette,
    window: &mut Window,
    cx: &mut Context<Launcher>,
) -> Option<AnyElement> {
    if !this.prepare_screen.open {
        return None;
    }
    let busy = this.backend.busy;
    let running = busy == Busy::Preparing;
    let prep = &this.prep;
    let s = &this.status;
    let (step_number, progress) = super::home::install_progress(this);

    // The state, in one line under the title.
    let elapsed = duration;
    let failed_step = steps()
        .into_iter()
        .find(|&(step, _)| prep.step(step).state == StepState::Error)
        .map(|(_, label)| label);
    let state = if running && prep.cancelling {
        t("Cancelando", "Cancelling").to_string()
    } else if running {
        let seconds = prep
            .started
            .map_or(0, |started| started.elapsed().as_secs());
        tr!(
            "Etapa {step_number} de 7 · {}",
            "Step {step_number} of 7 · {}",
            elapsed(seconds)
        )
    } else if let Some(finished) = prep.finished {
        let took = elapsed(finished.seconds);
        if finished.cancelled {
            tr!("Cancelada depois de {took}", "Cancelled after {took}")
        } else if finished.ok {
            tr!("Pronta em {took}", "Done in {took}")
        } else {
            match failed_step {
                Some(label) => tr!(
                    "Falhou em \"{label}\" depois de {took}",
                    "Failed in \"{label}\" after {took}"
                ),
                None => tr!("Falhou depois de {took}", "Failed after {took}"),
            }
        }
    } else if s.ready {
        t("O jogo está instalado.", "The game is installed.").to_string()
    } else {
        t(
            "Nenhuma instalação desde que o launcher abriu.",
            "No installation since the launcher opened.",
        )
        .to_string()
    };
    let failed = !running && prep.finished.is_some_and(|f| !f.ok && !f.cancelled);
    // Finished well: the title, the bar and a Play button say so, not only the state line.
    let succeeded = !running && prep.finished.is_some_and(|f| f.ok);
    let can_play = succeeded && s.ready && busy == Busy::Idle;
    let shown_progress = match prep.finished {
        Some(finished) if !running && finished.ok => 1.,
        _ => progress,
    };

    let close_button = Button::new("close-install")
        .ghost()
        .accessibility_label(t("Fechar", "Close"))
        .tooltip(t("Fechar", "Close"))
        .size(px(32.))
        .rounded(px(999.))
        .child(div().text_size(px(18.)).text_color(p.muted).child("×"))
        .on_click(cx.listener(|this, _, _, cx| close(this, cx)));

    let header = div()
        .flex()
        .flex_row()
        .flex_none()
        .items_start()
        .justify_between()
        .gap(px(16.))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(12.))
                        .when(succeeded, |title| {
                            title.child(
                                div()
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .justify_center()
                                    .size(px(26.))
                                    .rounded_full()
                                    .bg(p.ok)
                                    .text_color(gpui::white())
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::BOLD)
                                    .child("✓"),
                            )
                        })
                        .child(
                            div()
                                .text_size(px(28.))
                                .font_weight(FontWeight::LIGHT)
                                .line_height(relative(1.1))
                                .child(if succeeded {
                                    t("Pronto para jogar", "Ready to Play")
                                } else {
                                    t("Instalação", "Installation")
                                }),
                        ),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(if failed { p.error } else { p.muted })
                        .child(state),
                ),
        )
        .child(close_button.mr(px(-8.)).mt(px(-4.)));

    // A failure says where the tools' output is and how to send it.
    let failure = failed.then(|| {
        ui::note_box(p, Tone::Error)
            .my(px(0.))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(10.))
            .text_size(px(13.))
            .child(tr!(
                "O motivo está no fim do log. A saída de cada ferramenta fica em {}.",
                "The reason is at the end of the log. Each tool's output is in {}.",
                this.backend.layout().prep_logs().display()
            ))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(12.))
                    .child(crate::app::export_logs_button("prep-export-logs", cx))
                    .child(small(
                        p,
                        t(
                            "Mande o .zip junto com o relato do problema.",
                            "Attach the .zip to your problem report.",
                        ),
                    )),
            )
    });

    let step_rows =
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(4.))
            .children(steps().into_iter().map(|(step, label)| {
                let view = prep.step(step);
                let active = view.state == StepState::Running;
                let color = match view.state {
                    StepState::Pending => p.muted,
                    StepState::Running | StepState::Done => p.text,
                    StepState::Error => p.error,
                };
                // The detail ("gt4-run: 57 of 330") only says something while the step runs.
                let detail = (active && !view.detail.is_empty()).then(|| view.detail.clone());
                div().flex().flex_col().py(px(6.)).child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(14.))
                        .child(mark(
                            p,
                            step.id(),
                            view.state,
                            view.progress.filter(|_| active),
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(14.))
                                .text_color(color)
                                .when(active, |label| label.font_weight(FontWeight::MEDIUM))
                                .child(label),
                        )
                        .children(detail.map(|detail| {
                            div()
                                .flex_none()
                                .text_size(px(12.))
                                .text_color(p.muted)
                                .child(detail)
                        })),
                )
            }));

    let section = |title: &'static str| {
        div()
            .flex_none()
            .text_size(px(11.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(p.muted)
            .child(title.to_uppercase())
    };

    let show = this.prepare_screen.log_shown.unwrap_or(failed);
    let lines = prep.log.len();

    // Steps: the list, then the button that swaps it for the log.
    let steps_view = div()
        .id("install-steps")
        .flex()
        .flex_col()
        .min_h_0()
        .overflow_y_scroll()
        .child(step_rows)
        .child(
            div()
                .flex()
                .flex_row()
                .flex_none()
                .items_center()
                .gap(px(12.))
                .mt(px(22.))
                .child(
                    ui::button("show-log", t("Mostrar log", "Show Log"))
                        .on_click(cx.listener(|this, _, _, cx| show_log(this, true, cx))),
                )
                .when(lines > 0, |row| {
                    row.child(small(
                        p,
                        if lines == 1 {
                            t("1 linha", "1 line").to_string()
                        } else {
                            tr!("{lines} linhas", "{lines} lines")
                        },
                    ))
                })
                // Done: the next step is right here, without closing the details first.
                .when(can_play, |row| {
                    row.child(div().flex_1()).child(
                        ui::button("install-play", t("Jogar", "Play"))
                            .primary()
                            .on_click(cx.listener(|this, _, _, cx| {
                                close(this, cx);
                                this.play(cx);
                            })),
                    )
                }),
        );

    // Log: a toolbar over the dark panel, which takes the height left.
    let text = prep
        .log
        .iter()
        .map(|line| line.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let log_toolbar = div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(px(10.))
        .mb(px(12.))
        .child(div().flex_1().child(section("Log")))
        .child(
            ui::button("copy-log", t("Copiar", "Copy"))
                .disabled(lines == 0)
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()))
                }),
        )
        .child(
            ui::button("hide-log", t("Ver etapas", "Show Steps"))
                .on_click(cx.listener(|this, _, _, cx| show_log(this, false, cx))),
        );
    let log_color = |hex: u32| -> Rgba { rgb(hex) };
    let log_panel = div()
        .id("prep-log")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .track_scroll(&this.prepare_screen.log)
        .bg(log_color(LOG_BG))
        .rounded(px(12.))
        .px(px(20.))
        .py(px(16.))
        .font_family(ui::MONO)
        .text_size(px(12.5))
        .line_height(relative(1.6))
        .text_color(log_color(LOG_TEXT))
        .when(prep.log.is_empty(), |log| {
            log.child(
                div()
                    .text_color(log_color(LOG_MUTED))
                    .child(t("Nada ainda.", "Nothing yet.")),
            )
        })
        .children(prep.log.iter().enumerate().map(|(i, line)| {
            let line_div = div().child(line.text.clone());
            match line.kind {
                LogKind::Info => line_div,
                LogKind::Step => line_div
                    .when(i > 0, |line| line.mt(px(14.)))
                    .font_weight(FontWeight::BOLD)
                    .text_color(log_color(LOG_STEP)),
                LogKind::Warning => line_div.text_color(log_color(LOG_WARN)),
                LogKind::Error => line_div.text_color(log_color(LOG_ERROR)),
            }
        }));
    let log_view = div()
        .id("log-view")
        .flex()
        .flex_col()
        .occlude()
        .child(log_toolbar)
        .child(log_panel);

    let viewport = window.viewport_size();
    let width = (viewport.width - px(2. * MODAL_MARGIN)).min(px(MODAL_W));
    let height = (viewport.height - px(2. * MODAL_MARGIN)).min(px(MODAL_H));
    let mut modal = div()
        .id("install-details")
        .flex()
        .flex_col()
        .w(width)
        .max_h(height)
        .bg(p.panel)
        .rounded(px(20.))
        .shadow_2xl()
        .px(px(36.))
        .pt(px(30.))
        .pb(px(32.))
        // A click inside the modal does not reach the backdrop.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
            if event.keystroke.key == "escape" {
                close(this, cx);
            }
        }))
        .child(header)
        .child(
            div()
                .flex_none()
                .mt(px(22.))
                .child(super::home::install_bar(
                    p,
                    shown_progress,
                    if succeeded { p.ok } else { p.ink },
                )),
        )
        .children(failure.map(|failure| failure.mt(px(20.))))
        .child(
            // The steps stay in the layout under the log, only hidden, so the modal keeps
            // their height whichever of the two shows.
            div()
                .relative()
                .flex()
                .flex_col()
                .min_h_0()
                .mt(px(26.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_h_0()
                        .when(show, |steps| steps.invisible())
                        .child(section(t("Etapas", "Steps")).mb(px(6.)))
                        .child(steps_view),
                )
                .when(show, |body| {
                    body.child(log_view.absolute().top_0().left_0().size_full())
                }),
        );
    if let Some(focus) = &this.prepare_screen.focus {
        modal = modal.track_focus(focus);
    }

    // Over the overlay's blur nothing is added, the blur alone; drawn in the launcher's own
    // window, where nothing blurs, a dim sets the modal apart.
    let backdrop = if this.overlay.shows_dialog() {
        hsla(0., 0., 0., 0.)
    } else {
        hsla(0., 0., 0.08, 0.28)
    };
    Some(any(div()
        .id("install-backdrop")
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(backdrop)
        .occlude()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| close(this, cx)),
        )
        .child(modal)))
}

/// Each step's mark: an empty ring to come; while it runs, the ring fills clockwise in ink with
/// the step's progress, or pulses when the step reports none; a green disc with ✓ when done, red
/// with ✕ when it failed.
fn mark(p: &Palette, id: &'static str, state: StepState, progress: Option<f32>) -> AnyElement {
    let base = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(18.))
        .rounded_full()
        .text_size(px(10.))
        .font_weight(FontWeight::BOLD)
        .text_color(gpui::white());
    match state {
        StepState::Pending => any(base.border_2().border_color(p.line)),
        StepState::Done => any(base.bg(p.ok).child("✓")),
        StepState::Error => any(base.bg(p.error).child("✕")),
        StepState::Running if progress.is_some() => any(progress_ring(p, progress.unwrap_or(0.))),
        StepState::Running => any(base.border_2().border_color(p.ink).with_animation(
            id,
            Animation::new(Duration::from_millis(1200))
                .repeat()
                .with_easing(pulsating_between(0.3, 1.0)),
            |ring, delta| ring.opacity(delta),
        )),
    }
}

/// The running step's ring: the [`mark`]'s 18 pt ring in the line colour, with an ink arc from
/// the top, clockwise, as long as the step's progress. Drawn as polylines along the middle of
/// the 2 pt stroke, fine enough at this size that the segments do not show.
fn progress_ring(p: &Palette, progress: f32) -> gpui::Div {
    let (track, ink) = (p.line, p.ink);
    let progress = progress.clamp(0., 1.);
    div().flex_none().size(px(18.)).child(
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let centre = bounds.center();
                let radius = f32::from(bounds.size.width) / 2. - 1.;
                let arc = |share: f32, closed: bool| {
                    let steps = ((64. * share).ceil() as usize).max(2);
                    let mut path = PathBuilder::stroke(px(2.));
                    for i in 0..=steps {
                        let angle = std::f32::consts::TAU * share * i as f32 / steps as f32;
                        let at = point(
                            centre.x + px(radius * angle.sin()),
                            centre.y - px(radius * angle.cos()),
                        );
                        if i == 0 {
                            path.move_to(at);
                        } else {
                            path.line_to(at);
                        }
                    }
                    if closed {
                        path.close();
                    }
                    path.build().ok()
                };
                if let Some(path) = arc(1., true) {
                    window.paint_path(path, track);
                }
                if progress > 0.
                    && let Some(path) = arc(progress, false)
                {
                    window.paint_path(path, ink);
                }
            },
        )
        .size_full(),
    )
}
