//! Progresso da preparação em eventos estruturados: o launcher lê uma linha
//! JSON por evento (`prep gt4 --json`) e o terminal mostra texto.

use std::fmt::Write as _;
use std::path::PathBuf;

use crate::i18n::t;

/// As etapas, na ordem em que rodam.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Lê o SYSTEM.CNF e confere que o disco é o GT4.
    Disc,
    /// Descompacta o CORE.GT4 no `core.elf`.
    Core,
    /// Compila o kit do motor (repositório) ou confere o do app.
    Tools,
    /// Traduz o código do EE para C++.
    Translate,
    /// Roda o jogo sem janela para achar código e microprogramas que faltam.
    Explore,
    /// Traduz os microprogramas da VU1 gravados.
    Vu,
    /// Compila o `gt4-run` final.
    Build,
}

impl Step {
    pub const ALL: [Step; 7] = [
        Step::Disc,
        Step::Core,
        Step::Tools,
        Step::Translate,
        Step::Explore,
        Step::Vu,
        Step::Build,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Step::Disc => "disc",
            Step::Core => "core",
            Step::Tools => "tools",
            Step::Translate => "translate",
            Step::Explore => "explore",
            Step::Vu => "vu",
            Step::Build => "build",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Step::Disc => t("disco", "disc"),
            Step::Core => "CORE.GT4",
            Step::Tools => t("kit do motor", "engine kit"),
            Step::Translate => t("código do EE para C++", "EE code to C++"),
            Step::Explore => t("exploração", "exploration"),
            Step::Vu => t("microprogramas da VU1", "VU1 microprograms"),
            Step::Build => "gt4-run",
        }
    }

    /// Posição a partir de 1.
    pub fn number(self) -> usize {
        Step::ALL.iter().position(|&s| s == self).unwrap() + 1
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Uma etapa começou.
    Step { step: Step },
    /// Linha informativa da etapa atual.
    Info { message: String },
    /// Algo que não impede a preparação mas piora o resultado.
    Warning { message: String },
    /// Andamento de uma compilação do Ninja.
    Compile {
        target: String,
        done: u32,
        total: u32,
    },
    /// Uma rodada de exploração começou.
    RoundStart {
        round: u32,
        rounds: u32,
        frames: u32,
    },
    /// Uma rodada de exploração terminou.
    RoundEnd {
        round: u32,
        /// Por que o jogo parou: "frame limit reached", "missing code at ...".
        reason: String,
        /// Quadros que o jogo chegou a rodar.
        frames: Option<u64>,
        /// Funções novas somadas ao `entries.txt`.
        added: usize,
        /// Microprogramas da VU1 gravados até agora.
        vu_programs: usize,
    },
    /// Pronto: como rodar o jogo.
    Done {
        runner: PathBuf,
        elf: PathBuf,
        disc: PathBuf,
        memcard: PathBuf,
    },
    /// A preparação falhou.
    Error { message: String },
}

impl Event {
    /// Uma linha JSON, sem quebras de linha dentro.
    pub fn to_json(&self) -> String {
        let mut o = Json::new(self.name());
        match self {
            Event::Step { step } => {
                o.str("step", step.id());
                o.str("label", step.label());
                o.num("index", step.number() as u64);
                o.num("total", Step::ALL.len() as u64);
            }
            Event::Info { message } | Event::Warning { message } | Event::Error { message } => {
                o.str("message", message);
            }
            Event::Compile {
                target,
                done,
                total,
            } => {
                o.str("target", target);
                o.num("done", *done as u64);
                o.num("total", *total as u64);
            }
            Event::RoundStart {
                round,
                rounds,
                frames,
            } => {
                o.num("round", *round as u64);
                o.num("rounds", *rounds as u64);
                o.num("frames", *frames as u64);
            }
            Event::RoundEnd {
                round,
                reason,
                frames,
                added,
                vu_programs,
            } => {
                o.num("round", *round as u64);
                o.str("reason", reason);
                match frames {
                    Some(frames) => o.num("frames", *frames),
                    None => o.raw("frames", "null"),
                }
                o.num("added", *added as u64);
                o.num("vu_programs", *vu_programs as u64);
            }
            Event::Done {
                runner,
                elf,
                disc,
                memcard,
            } => {
                o.str("runner", &runner.to_string_lossy());
                o.str("elf", &elf.to_string_lossy());
                o.str("disc", &disc.to_string_lossy());
                o.str("memcard", &memcard.to_string_lossy());
            }
        }
        o.finish()
    }

    pub fn name(&self) -> &'static str {
        match self {
            Event::Step { .. } => "step",
            Event::Info { .. } => "info",
            Event::Warning { .. } => "warning",
            Event::Compile { .. } => "compile",
            Event::RoundStart { .. } => "round_start",
            Event::RoundEnd { .. } => "round_end",
            Event::Done { .. } => "done",
            Event::Error { .. } => "error",
        }
    }
}

struct Json(String);

impl Json {
    fn new(event: &str) -> Json {
        let mut json = Json(String::from("{"));
        json.str("event", event);
        json
    }

    fn key(&mut self, key: &str) {
        if self.0.len() > 1 {
            self.0.push(',');
        }
        quote(&mut self.0, key);
        self.0.push(':');
    }

    fn str(&mut self, key: &str, value: &str) {
        self.key(key);
        quote(&mut self.0, value);
    }

    fn num(&mut self, key: &str, value: u64) {
        self.key(key);
        write!(self.0, "{value}").unwrap();
    }

    fn raw(&mut self, key: &str, value: &str) {
        self.key(key);
        self.0.push_str(value);
    }

    fn finish(mut self) -> String {
        self.0.push('}');
        self.0
    }
}

fn quote(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => write!(out, "\\u{:04x}", c as u32).unwrap(),
            c => out.push(c),
        }
    }
    out.push('"');
}
