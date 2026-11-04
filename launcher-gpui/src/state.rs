//! O estado do launcher sem a interface: o ISO, o carimbo do `prep`, as
//! ferramentas e o `gt4-run`. Tudo roda na thread da interface, menos a
//! espera pelo fim do jogo.

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use prep::cnf::{Region, SystemCnf};
use prep::iso::Image;
use prep::kit::Engine;
use prep::pipeline::{self, Layout};
use prep::stamp;

use crate::settings::Settings;
use crate::tools::{self, Tools};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Busy {
    Idle,
    Preparing,
    Playing,
}

#[derive(Clone, Debug)]
pub struct Disc {
    pub path: PathBuf,
    pub serial: String,
    pub region: String,
    /// Só a versão americana foi testada.
    pub tested: bool,
}

/// O que a tela Início mostra.
#[derive(Clone, Debug)]
pub struct Status {
    pub tools: Tools,
    pub disc: Option<Disc>,
    pub disc_error: Option<String>,
    /// Pronto para jogar.
    pub ready: bool,
    /// Por que preparar (de novo).
    pub reason: Option<String>,
}

/// Como o jogo terminou.
#[derive(Clone, Debug)]
pub struct GameExit {
    pub code: Option<i32>,
    /// O motivo da última linha `[ee] stopped after ...: <motivo>`.
    pub reason: Option<String>,
    pub seconds: u64,
    pub log: PathBuf,
    pub tail: String,
}

impl GameExit {
    /// Fechou a janela do jogo, sem erro.
    pub fn normal(&self) -> bool {
        self.reason.as_deref() == Some("window closed") && self.code == Some(0)
    }
}

pub struct Backend {
    /// `~/Library/Application Support/GT4`.
    pub root: PathBuf,
    /// O kit dentro do app ou, sem ele, o repositório.
    pub engine: Engine,
    pub settings: Settings,
    pub busy: Busy,
}

impl Backend {
    pub fn new() -> Backend {
        let engine = engine();
        if matches!(engine, Engine::Source(_)) {
            tools::fix_path();
        }
        let root = pipeline::default_root().expect("sem $HOME");
        let settings = Settings::load(&root).sanitize();
        Backend {
            root,
            engine,
            settings,
            busy: Busy::Idle,
        }
    }

    pub fn layout(&self) -> Layout {
        Layout {
            root: self.root.clone(),
        }
    }

    pub fn tools(&self) -> Tools {
        tools::check(matches!(self.engine, Engine::Source(_)))
    }

    pub fn status(&self) -> Status {
        let tools = self.tools();
        let (disc, disc_error) = match &self.settings.iso {
            None => (None, None),
            Some(path) => match inspect(path) {
                Ok(disc) => (Some(disc), None),
                Err(error) => (None, Some(error)),
            },
        };
        let freshness = disc
            .as_ref()
            .map(|disc| stamp::check(&self.root, &self.engine, &disc.path));
        let (ready, reason) = match freshness {
            None => (false, None),
            Some(Ok(freshness)) => (freshness.reason().is_none(), freshness.reason()),
            Some(Err(error)) => (false, Some(error.to_string())),
        };
        Status {
            tools,
            disc,
            disc_error,
            ready,
            reason,
        }
    }

    /// Confere o disco antes de guardar o caminho.
    pub fn choose_iso(&mut self, path: PathBuf) -> Result<(), String> {
        inspect(&path)?;
        let mut settings = self.settings.clone();
        settings.iso = Some(path);
        self.store(settings)
    }

    pub fn store(&mut self, settings: Settings) -> Result<(), String> {
        settings.save(&self.root).map_err(|e| e.to_string())?;
        self.settings = settings;
        Ok(())
    }

    /// Abre o `gt4-run` com os ajustes e o log em `logs/gt4-run.log`.
    pub fn play(&mut self) -> Result<(Child, PathBuf), String> {
        if self.busy != Busy::Idle {
            return Err(match self.busy {
                Busy::Preparing => "a preparação ainda está rodando".into(),
                _ => "o jogo está aberto".into(),
            });
        }
        let settings = self.settings.clone();
        let iso = settings.iso.clone().ok_or("escolha o ISO primeiro")?;
        let freshness =
            stamp::check(&self.root, &self.engine, &iso).map_err(|e| e.to_string())?;
        if let Some(reason) = freshness.reason() {
            return Err(format!("prepare o jogo antes: {reason}"));
        }
        let layout = self.layout();
        let controls = self.root.join("controls.txt");
        fs::write(&controls, settings.controls.to_text()).map_err(|e| e.to_string())?;
        fs::create_dir_all(layout.logs()).map_err(|e| e.to_string())?;
        let log_path = layout.logs().join("gt4-run.log");
        let log = fs::File::create(&log_path).map_err(|e| e.to_string())?;

        let mut command = Command::new(layout.runner());
        command
            .arg(layout.elf())
            .arg("--disc")
            .arg(layout.disc())
            .arg("--memcard")
            .arg(layout.memcard())
            .arg("--controls")
            .arg(&controls)
            .arg("--states")
            .arg(self.root.join("states"))
            .arg("--stamp")
            .arg(self.root.join(stamp::FILE))
            .arg(if settings.fullscreen {
                "--fullscreen"
            } else {
                "--window"
            })
            .env("PS2_SCALE", settings.scale.to_string())
            .stdin(Stdio::null())
            .stdout(log.try_clone().map_err(|e| e.to_string())?)
            .stderr(log);
        if settings.widescreen {
            command.arg("--widescreen");
        }
        let child = command
            .spawn()
            .map_err(|error| format!("não abriu o gt4-run: {error}"))?;
        self.busy = Busy::Playing;
        Ok((child, log_path))
    }
}

fn inspect(path: &Path) -> Result<Disc, String> {
    let image = Image::open(path).map_err(|e| e.to_string())?;
    let cnf = SystemCnf::read(&image).map_err(|e| e.to_string())?;
    if image.find("CORE.GT4").map_err(|e| e.to_string())?.is_none() {
        return Err(format!(
            "{} ({}) não é o Gran Turismo 4: falta o CORE.GT4",
            cnf.serial(),
            cnf.region().name()
        ));
    }
    Ok(Disc {
        path: path.to_path_buf(),
        serial: cnf.serial(),
        region: cnf.region().name().into(),
        tested: cnf.region() == Region::NorthAmerica,
    })
}

/// Espera o jogo fechar; roda fora da thread da interface.
pub fn wait(mut child: Child, log: PathBuf, started: std::time::Instant) -> GameExit {
    let status = child.wait();
    let (reason, tail) = game_log(&log);
    GameExit {
        code: status.as_ref().ok().and_then(|s| s.code()),
        reason,
        seconds: started.elapsed().as_secs(),
        log,
        tail,
    }
}

/// O motivo da última linha `[ee] stopped after ...: <motivo>` e o fim do log.
fn game_log(path: &Path) -> (Option<String>, String) {
    let Ok(file) = fs::File::open(path) else {
        return (None, String::new());
    };
    let lines: Vec<String> = BufReader::new(file).lines().map_while(Result::ok).collect();
    let reason = lines.iter().rev().find_map(|line| {
        line.strip_prefix("[ee] stopped after ")
            .and_then(|rest| rest.split_once(": "))
            .map(|(_, reason)| reason.to_string())
    });
    let tail = lines[lines.len().saturating_sub(20)..].join("\n");
    (reason, tail)
}

/// O kit em `Contents/Resources/kit`, dentro do app; sem ele (`cargo run`),
/// o repositório: `GT4_SOURCE` ou a pasta acima de `launcher-gpui/`.
fn engine() -> Engine {
    let bundled = std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.parent()?.join("Resources/kit")));
    if let Some(kit) = bundled.filter(|kit| kit.join("id").is_file()) {
        return Engine::Kit(kit);
    }
    let path = std::env::var_os("GT4_SOURCE")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join(".."));
    Engine::Source(fs::canonicalize(&path).unwrap_or(path))
}

/// `1 min 5 s` ou `42 s`.
pub fn duration(seconds: u64) -> String {
    if seconds >= 60 {
        format!("{} min {} s", seconds / 60, seconds % 60)
    } else {
        format!("{seconds} s")
    }
}
