//! Preparation progress as structured events: the launcher reads one
//! JSON line per event (`prep gt4 --json`) and the terminal shows text.

use std::fmt::Write as _;
use std::path::PathBuf;

use crate::i18n::t;

/// The steps, in the order they run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Reads SYSTEM.CNF and checks that the disc is GT4.
    Disc,
    /// Decompresses CORE.GT4 into `core.elf`.
    Core,
    /// Builds the engine kit (repository) or checks the app's.
    Tools,
    /// Translates the EE code to C++.
    Translate,
    /// Runs the game without a window to find missing code and microprograms.
    Explore,
    /// Translates the recorded VU1 microprograms.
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

    /// Position starting from 1.
    pub fn number(self) -> usize {
        Step::ALL.iter().position(|&s| s == self).unwrap() + 1
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// A step started.
    Step { step: Step },
    /// Informational line for the current step.
    Info { message: String },
    /// Something that does not stop the preparation but worsens the result.
    Warning { message: String },
    /// Progress of a Ninja build.
    Compile {
        target: String,
        done: u32,
        total: u32,
    },
    /// An exploration round started.
    RoundStart {
        round: u32,
        rounds: u32,
        frames: u32,
    },
    /// An exploration round finished.
    RoundEnd {
        round: u32,
        /// Why the game stopped: "frame limit reached", "missing code at ...".
        reason: String,
        /// Frames the game managed to run.
        frames: Option<u64>,
        /// New functions added to `entries.txt`.
        added: usize,
        /// VU1 microprograms recorded so far.
        vu_programs: usize,
    },
    /// Done: how to run the game.
    Done {
        runner: PathBuf,
        elf: PathBuf,
        disc: PathBuf,
        memcard: PathBuf,
    },
    /// The preparation failed.
    Error { message: String },
}

impl Event {
    /// A JSON line, with no line breaks inside.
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
