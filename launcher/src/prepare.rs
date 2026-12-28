//! The preparation as the interface sees it: each step's state and the log,
//! built from the `prep::events::Event`s that arrive through the channel.

use std::collections::VecDeque;
use std::time::Instant;

use prep::events::{Event, Step};
use prep::i18n::t;
use prep::tr;

/// The `prep` steps, in the order of [`Step::ALL`], with the screen's name.
pub fn steps() -> [(Step, &'static str); 7] {
    [
        (Step::Disc, t("Ler o disco", "Read the disc")),
        (Step::Core, t("Descompactar o CORE.GT4", "Unpack CORE.GT4")),
        (
            Step::Tools,
            t(
                "Kit do motor (recompiladores e runtime)",
                "Engine kit (recompilers and runtime)",
            ),
        ),
        (
            Step::Translate,
            t(
                "Traduzir o código do EE para C++",
                "Translate the EE code to C++",
            ),
        ),
        (
            Step::Explore,
            t(
                "Explorar o jogo sem janela",
                "Explore the game without a window",
            ),
        ),
        (
            Step::Vu,
            t(
                "Traduzir os microprogramas da VU1",
                "Translate the VU1 microprograms",
            ),
        ),
        (Step::Build, t("Compilar o gt4-run", "Build gt4-run")),
    ]
}

/// Quantas linhas o log guarda.
const LOG_LINES: usize = 800;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StepState {
    #[default]
    Pending,
    Running,
    Done,
    Error,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StepView {
    pub state: StepState,
    /// "gt4-run: 120 de 900", "rodada 2 de até 8, 7200 quadros".
    pub detail: String,
    /// From 0 to 1, when the step knows how much is left.
    pub progress: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogKind {
    Info,
    Warning,
    Error,
    Step,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LogLine {
    pub kind: LogKind,
    pub text: String,
}

/// How the preparation ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Finished {
    pub ok: bool,
    /// The player cancelled it (#171): not a failure.
    pub cancelled: bool,
    pub seconds: u64,
}

/// What arrives from the `prep` thread.
#[derive(Clone, Debug)]
pub enum Message {
    Event(Event),
    Finished(Finished),
}

#[derive(Clone, Debug, Default)]
pub struct Prep {
    pub steps: [StepView; 7],
    pub log: VecDeque<LogLine>,
    pub started: Option<Instant>,
    pub finished: Option<Finished>,
    /// Cancel was pressed and the installation is stopping.
    pub cancelling: bool,
}

impl Prep {
    /// A new preparation, starting now.
    pub fn start() -> Prep {
        Prep {
            started: Some(Instant::now()),
            ..Prep::default()
        }
    }

    pub fn step(&self, step: Step) -> &StepView {
        &self.steps[step.number() - 1]
    }

    /// The step that failed.
    pub fn failed_step(&self) -> Option<Step> {
        Step::ALL
            .into_iter()
            .find(|&step| self.step(step).state == StepState::Error)
    }

    /// What the preparation said when it failed, with the end of the tool's output.
    pub fn failure(&self) -> Option<&str> {
        self.log
            .iter()
            .rev()
            .find(|line| line.kind == LogKind::Error)
            .map(|line| line.text.as_str())
    }

    fn running(&mut self) -> Option<&mut StepView> {
        self.steps
            .iter_mut()
            .find(|step| step.state == StepState::Running)
    }

    fn push(&mut self, kind: LogKind, text: String) {
        let level = match kind {
            LogKind::Error => log::Level::Error,
            LogKind::Warning => log::Level::Warn,
            LogKind::Info | LogKind::Step => log::Level::Info,
        };
        log::log!(target: "gt4_launcher::prep", level, "{text}");
        self.log.push_back(LogLine { kind, text });
        while self.log.len() > LOG_LINES {
            self.log.pop_front();
        }
    }

    pub fn apply(&mut self, message: Message) {
        match message {
            Message::Event(event) => self.on_event(event),
            Message::Finished(finished) => {
                if finished.cancelled {
                    // The step that was running did not end: back to pending.
                    if let Some(current) = self.running() {
                        *current = StepView::default();
                    }
                    self.push(
                        LogKind::Warning,
                        t("Instalação cancelada.", "Installation cancelled.").into(),
                    );
                }
                self.cancelling = false;
                self.finished = Some(finished);
            }
        }
    }

    pub fn on_event(&mut self, event: Event) {
        if self.started.is_none() {
            self.started = Some(Instant::now());
        }
        match event {
            Event::Step { step } => {
                if let Some(current) = self.running() {
                    current.state = StepState::Done;
                }
                self.steps[step.number() - 1] = StepView {
                    state: StepState::Running,
                    ..StepView::default()
                };
                self.push(
                    LogKind::Step,
                    format!("[{}/{}] {}", step.number(), Step::ALL.len(), step.label()),
                );
            }
            Event::Compile {
                target,
                done,
                total,
            } => {
                if let Some(current) = self.running() {
                    current.detail =
                        tr!("{target}: {done} de {total}", "{target}: {done} of {total}");
                    current.progress = (total > 0).then(|| done as f32 / total as f32);
                }
            }
            Event::RoundStart {
                round,
                rounds,
                frames,
            } => {
                if let Some(current) = self.running() {
                    current.detail = tr!(
                        "rodada {round} de até {rounds}, {frames} quadros",
                        "round {round} of up to {rounds}, {frames} frames"
                    );
                    current.progress = None;
                }
                self.push(
                    LogKind::Info,
                    tr!(
                        "rodada {round}/{rounds}: {frames} quadros",
                        "round {round}/{rounds}: {frames} frames"
                    ),
                );
            }
            Event::RoundEnd {
                round,
                reason,
                frames,
                added,
                vu_programs,
            } => {
                let after = frames
                    .map(|frames| tr!(" após {frames} quadros", " after {frames} frames"))
                    .unwrap_or_default();
                self.push(
                    LogKind::Info,
                    tr!(
                        "rodada {round}: {reason}{after}; {added} funções novas, \
                         {vu_programs} microprogramas da VU1",
                        "round {round}: {reason}{after}; {added} new functions, \
                         {vu_programs} VU1 microprograms"
                    ),
                );
            }
            Event::Info { message } => self.push(LogKind::Info, message),
            Event::Warning { message } => self.push(
                LogKind::Warning,
                tr!("aviso: {message}", "warning: {message}"),
            ),
            Event::Error { message } => {
                if let Some(current) = self.running() {
                    current.state = StepState::Error;
                }
                self.push(LogKind::Error, message);
            }
            Event::Done { .. } => {
                for step in &mut self.steps {
                    step.state = StepState::Done;
                    step.progress = None;
                }
                self.push(LogKind::Info, t("Pronto.", "Done.").into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_follow_the_prep_order() {
        let order: Vec<Step> = steps().iter().map(|&(step, _)| step).collect();
        assert_eq!(order, Step::ALL);
    }

    #[test]
    fn a_new_step_closes_the_running_one() {
        let mut prep = Prep::start();
        prep.on_event(Event::Step { step: Step::Disc });
        prep.on_event(Event::Compile {
            target: "kit".into(),
            done: 1,
            total: 4,
        });
        assert_eq!(prep.step(Step::Disc).progress, Some(0.25));
        prep.on_event(Event::Step { step: Step::Core });
        assert_eq!(prep.step(Step::Disc).state, StepState::Done);
        assert_eq!(prep.step(Step::Core).state, StepState::Running);
        assert_eq!(prep.log.back().unwrap().text, "[2/7] CORE.GT4");
    }

    #[test]
    fn an_error_marks_the_running_step() {
        let mut prep = Prep::start();
        prep.on_event(Event::Step { step: Step::Build });
        prep.on_event(Event::Error {
            message: "ninja falhou".into(),
        });
        assert_eq!(prep.step(Step::Build).state, StepState::Error);
        assert_eq!(prep.failed_step(), Some(Step::Build));
        assert_eq!(prep.failure(), Some("ninja falhou"));
        assert_eq!(prep.log.back().unwrap().kind, LogKind::Error);
    }

    #[test]
    fn the_log_keeps_the_last_lines() {
        let mut prep = Prep::start();
        for i in 0..LOG_LINES + 10 {
            prep.on_event(Event::Info {
                message: i.to_string(),
            });
        }
        assert_eq!(prep.log.len(), LOG_LINES);
        assert_eq!(prep.log.front().unwrap().text, "10");
    }
}
