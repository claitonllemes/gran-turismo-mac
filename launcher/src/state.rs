//! O estado do launcher sem a interface: o ISO, o carimbo do `prep`, as
//! ferramentas e o `gt4-run`. Tudo roda na thread da interface, menos a
//! espera pelo fim do jogo.

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Instant;

use prep::cnf::{Region, SystemCnf};
use prep::iso::Image;
use prep::kit::Engine;
use prep::pipeline::{self, Config, Layout, Pending};
use prep::stamp;

use prep::i18n::t;
use prep::tr;

use crate::memcard;
use crate::prepare::{Finished, Message};
use crate::settings::{Controls, Settings};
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
    /// Nunca preparou este disco: o botão diz Preparar, não Preparar de novo.
    pub never_prepared: bool,
    /// Funções e microprogramas que o jogo gravou desde a preparação.
    pub pending: Pending,
}

/// O memory card do slot 1.
#[derive(Clone, Debug)]
pub struct CardState {
    pub path: PathBuf,
    pub exists: bool,
    pub card: Option<memcard::Card>,
    pub error: Option<String>,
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
        crate::logs::startup(&root, &format!("{engine:?}"));
        let settings = Settings::load(&root).sanitize();
        log::info!("settings: {}", settings.describe());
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
        let never_prepared = matches!(freshness, Some(Ok(stamp::Freshness::NotPrepared)));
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
            never_prepared,
            pending: pipeline::pending(&self.root),
        }
    }

    /// Confere o disco antes de guardar o caminho.
    pub fn choose_iso(&mut self, path: PathBuf) -> Result<(), String> {
        let disc = inspect(&path).inspect_err(|error| {
            log::warn!("ISO rejected {}: {error}", path.display());
        })?;
        log::info!(
            "ISO chosen: {} ({}, {})",
            path.display(),
            disc.serial,
            disc.region
        );
        let mut settings = self.settings.clone();
        settings.iso = Some(path);
        self.store(settings)
    }

    /// Erro se a preparação ou o jogo estiverem rodando.
    fn idle(&self) -> Result<(), String> {
        match self.busy {
            Busy::Idle => Ok(()),
            Busy::Preparing => Err(t(
                "a preparação ainda está rodando",
                "the preparation is still running",
            )
            .into()),
            Busy::Playing => Err(t("o jogo está aberto", "the game is open").into()),
        }
    }

    /// Passa de livre para `next`.
    fn claim(&mut self, next: Busy) -> Result<(), String> {
        self.idle()?;
        self.busy = next;
        Ok(())
    }

    pub fn release(&mut self) {
        self.busy = Busy::Idle;
    }

    /// Roda o pipeline do `prep` numa thread. Cada evento chega pelo canal
    /// como [`Message::Event`] e, no fim, um [`Message::Finished`]; o canal
    /// fecha depois dele. `quick` pula a exploração.
    pub fn prepare(&mut self, quick: bool) -> Result<smol::channel::Receiver<Message>, String> {
        let iso = self
            .settings
            .iso
            .clone()
            .ok_or(t("escolha o ISO primeiro", "choose the ISO first"))?;
        if !self.tools().ready() {
            return Err(t(
                "faltam ferramentas para preparar; veja a tela Início",
                "tools are missing to prepare; see the Home screen",
            )
            .into());
        }
        self.claim(Busy::Preparing)?;
        log::info!(
            "{} preparation started: {}",
            if quick { "quick" } else { "full" },
            iso.display()
        );
        let mut config = Config::new(iso, self.root.clone(), self.engine.clone());
        config.explore = !quick;
        let (sender, receiver) = smol::channel::unbounded();
        let spawned = std::thread::Builder::new()
            .name("prep".into())
            .spawn(move || {
                let started = Instant::now();
                let mut emit = |event| {
                    let _ = sender.send_blocking(Message::Event(event));
                };
                let result = pipeline::run(&config, &mut emit);
                match &result {
                    Ok(()) => log::info!(
                        "preparation finished in {}",
                        duration(started.elapsed().as_secs())
                    ),
                    Err(error) => log::error!(
                        "preparation failed after {}: {error:#}",
                        duration(started.elapsed().as_secs())
                    ),
                }
                if let Err(error) = &result {
                    emit(prep::events::Event::Error {
                        message: error.to_string(),
                    });
                }
                let _ = sender.send_blocking(Message::Finished(Finished {
                    ok: result.is_ok(),
                    seconds: started.elapsed().as_secs(),
                }));
            });
        if let Err(error) = spawned {
            self.release();
            return Err(tr!(
                "não abriu a thread do prep: {error}",
                "could not start the prep thread: {error}"
            ));
        }
        Ok(receiver)
    }

    pub fn store(&mut self, settings: Settings) -> Result<(), String> {
        settings.save(&self.root).map_err(|e| e.to_string())?;
        self.settings = settings;
        Ok(())
    }

    /// Abre o `gt4-run` com os ajustes e o log em `logs/gt4-run.log`.
    pub fn play(&mut self) -> Result<(Child, PathBuf), String> {
        // Antes de tudo: o jogo aberto ainda escreve no log.
        self.idle()?;
        let settings = self.settings.clone();
        let iso = settings
            .iso
            .clone()
            .ok_or(t("escolha o ISO primeiro", "choose the ISO first"))?;
        let freshness = stamp::check(&self.root, &self.engine, &iso).map_err(|e| e.to_string())?;
        if let Some(reason) = freshness.reason() {
            return Err(tr!(
                "prepare o jogo antes: {reason}",
                "prepare the game first: {reason}"
            ));
        }
        let layout = self.layout();
        let controls = self.root.join("controls.txt");
        fs::write(&controls, settings.controls.to_text()).map_err(|e| e.to_string())?;
        fs::create_dir_all(layout.logs()).map_err(|e| e.to_string())?;
        let log_path = layout.logs().join("gt4-run.log");
        // O log do jogo anterior fica em `gt4-run.prev.log`: quem abre de novo
        // depois de um crash não perde o que aconteceu.
        crate::logs::rotate(&log_path);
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
            // O que faltar ao jogar fica gravado para a preparação rápida.
            .arg("--misses")
            .arg(layout.misses())
            .env("PS2_VU_RECORD", layout.vu1())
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
        if settings.progressive {
            command.arg("--progressive");
        }
        if settings.metalfx {
            command.args(["--upscale", "metalfx"]);
        }
        if settings.hardware_renderer {
            command.args(["--renderer", "hw"]);
        }
        self.claim(Busy::Playing)?;
        log::info!("opening the game: {command:?}");
        match command.spawn() {
            Ok(child) => Ok((child, log_path)),
            Err(error) => {
                self.release();
                log::error!("could not open gt4-run: {error}");
                Err(tr!(
                    "não abriu o gt4-run: {error}",
                    "could not open gt4-run: {error}"
                ))
            }
        }
    }
}

/// O que as telas Ajustes, Controles e Memory card usam.
impl Backend {
    /// Grava os ajustes; o ISO muda só por [`Backend::choose_iso`], que
    /// confere o disco.
    pub fn save_settings(&mut self, settings: Settings) -> Result<(), String> {
        let mut settings = settings.sanitize();
        settings.iso = self.settings.iso.clone();
        if settings.describe() != self.settings.describe() {
            log::info!("settings: {}", settings.describe());
        }
        self.store(settings)
    }

    pub fn default_controls() -> Controls {
        Controls::default()
    }

    pub fn card_status(&self) -> CardState {
        let path = self.layout().memcard();
        let exists = path.is_file();
        let (card, error) = if exists {
            match memcard::read_file(&path) {
                Ok(card) => (Some(card), None),
                Err(error) => (None, Some(error)),
            }
        } else {
            (None, None)
        };
        CardState {
            path,
            exists,
            card,
            error,
        }
    }

    pub fn card_backups(&self) -> Vec<memcard::Backup> {
        memcard::backups(&self.root)
    }

    pub fn card_backup(&self) -> Result<PathBuf, String> {
        memcard::backup(&self.layout().memcard(), &self.root)
    }

    /// Troca o card do jogo por outro (um `.ps2` do PCSX2 ou um backup); o
    /// atual vira backup antes.
    pub fn card_import(&self, path: &Path) -> Result<Option<PathBuf>, String> {
        if self.busy == Busy::Playing {
            return Err(t(
                "feche o jogo antes de trocar o memory card",
                "close the game before changing the memory card",
            )
            .into());
        }
        memcard::import(path, &self.layout().memcard(), &self.root)
    }

    pub fn card_export(&self, path: &Path) -> Result<(), String> {
        memcard::export(&self.layout().memcard(), path)
    }
}

fn inspect(path: &Path) -> Result<Disc, String> {
    let image = Image::open(path).map_err(|e| e.to_string())?;
    let cnf = SystemCnf::read(&image).map_err(|e| e.to_string())?;
    if image.find("CORE.GT4").map_err(|e| e.to_string())?.is_none() {
        return Err(tr!(
            "{} ({}) não é o Gran Turismo 4: falta o CORE.GT4",
            "{} ({}) is not Gran Turismo 4: no CORE.GT4",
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
pub fn wait(mut child: Child, log: PathBuf, started: Instant) -> GameExit {
    let status = child.wait();
    let (reason, tail) = game_log(&log);
    let exit = GameExit {
        code: status.as_ref().ok().and_then(|s| s.code()),
        reason,
        seconds: started.elapsed().as_secs(),
        log,
        tail,
    };
    let how = format!(
        "the game closed after {}: {}, {}",
        duration(exit.seconds),
        exit.reason.as_deref().unwrap_or("no reason in the log"),
        match &status {
            Ok(status) => status.to_string(),
            Err(error) => format!("no status: {error}"),
        }
    );
    if exit.normal() {
        log::info!("{how}");
    } else {
        log::warn!("{how}\n--- end of gt4-run.log ---\n{}", exit.tail);
    }
    exit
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
/// o repositório: `GT4_SOURCE` ou a pasta acima de `launcher/`.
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
