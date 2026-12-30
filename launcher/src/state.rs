//! The launcher's state without the interface: the ISO, the `prep` stamp, the
//! tools and `gt4-run`. What reads or copies files ([`status`], [`CardFiles`]) and the
//! wait for the game to end run on the background executor; the rest is quick and
//! runs on the interface thread.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Instant;

use prep::kit::Engine;
use prep::pipeline::{self, Config, Layout, Pending};
use prep::stamp;
use prep::version::Build;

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
    /// Making the sharp fonts (#242) before the game opens.
    Fonts,
    Playing,
    /// Installing a new version of the launcher (#383), which then opens again.
    Updating,
}

#[derive(Clone, Debug)]
pub struct Disc {
    pub path: PathBuf,
    pub serial: String,
    pub region: String,
}

/// What the Home screen shows.
#[derive(Clone, Debug)]
pub struct Status {
    pub tools: Tools,
    pub disc: Option<Disc>,
    pub disc_error: Option<String>,
    /// Ready to play.
    pub ready: bool,
    /// Why to prepare (again).
    pub reason: Option<String>,
    /// Never prepared this disc: the button says Prepare, not Prepare again.
    pub never_prepared: bool,
    /// Functions and microprograms the game recorded since the preparation.
    pub pending: Pending,
    /// The stamp of the last preparation exists (`game_build` may still be
    /// unknown in stamps from before the build was recorded).
    pub prepared: bool,
    /// The engine build the game was prepared with.
    pub game_build: Option<Build>,
    /// Something an install wrote is on disk, even from one that did not finish: what
    /// Uninstall would remove (#172).
    pub installed: bool,
}

/// The memory card in slot 1.
#[derive(Clone, Debug)]
pub struct CardState {
    pub path: PathBuf,
    pub exists: bool,
    pub card: Option<memcard::Card>,
    pub error: Option<String>,
}

/// How the game ended.
#[derive(Clone, Debug)]
pub struct GameExit {
    pub code: Option<i32>,
    /// The reason on the last `[ee] stopped after ...: <reason>` line.
    pub reason: Option<String>,
    pub seconds: u64,
    pub log: PathBuf,
    pub tail: String,
}

impl GameExit {
    /// Closed the game window, without error.
    pub fn normal(&self) -> bool {
        self.reason.as_deref() == Some("window closed") && self.code == Some(0)
    }
}

pub struct Backend {
    /// `~/Library/Application Support/GT4`.
    pub root: PathBuf,
    /// The kit inside the app or, without it, the repository.
    pub engine: Engine,
    /// The engine's build, read once at start: the app's kit or the
    /// repository as it was when the launcher opened.
    pub build: Option<Build>,
    pub settings: Settings,
    /// Why the settings were reset at start, shown on Home.
    pub settings_note: Option<String>,
    pub busy: Busy,
    /// Stops the installation running now (#171); `None` when none runs.
    cancel: Option<prep::cancel::Cancel>,
}

/// Closing the window drops the launcher: an installation still running stops with it.
impl Drop for Backend {
    fn drop(&mut self) {
        self.cancel_prepare();
    }
}

impl Backend {
    pub fn new() -> Backend {
        let engine = engine();
        if matches!(engine, Engine::Source(_)) {
            tools::fix_path();
        }
        let root = pipeline::default_root().expect("sem $HOME");
        let build = engine.build();
        crate::logs::startup(&root, &format!("{engine:?}"), build.as_ref());
        let (settings, settings_note) = Settings::load(&root);
        log::info!("settings: {}", settings.describe());
        // The launcher's own colour looks (#251), written when missing or from an older version.
        match crate::looks::install(&crate::luts::dir(&root)) {
            Ok(0) => {}
            Ok(n) => log::info!(
                "colour looks: wrote {n} into {}",
                crate::luts::dir(&root).display()
            ),
            Err(error) => log::warn!("colour looks not written: {error}"),
        }
        Backend {
            root,
            engine,
            build,
            settings,
            settings_note,
            busy: Busy::Idle,
            cancel: None,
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

    /// What [`status`] needs, cloned so it can run off the interface thread.
    pub fn status_inputs(&self) -> StatusInputs {
        StatusInputs {
            root: self.root.clone(),
            engine: self.engine.clone(),
            iso: self.settings.iso.clone(),
        }
    }

    /// Keeps the ISO if [`inspect`] accepted it; `disc` is its result, read off the interface
    /// thread.
    pub fn choose_iso(&mut self, path: PathBuf, disc: Result<Disc, String>) -> Result<(), String> {
        let disc = disc.inspect_err(|error| {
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

    /// Error if the preparation or the game is running.
    fn idle(&self) -> Result<(), String> {
        match self.busy {
            Busy::Idle => Ok(()),
            Busy::Preparing => Err(t(
                "a instalação ainda está rodando",
                "the installation is still running",
            )
            .into()),
            Busy::Fonts => Err(t(
                "o texto nítido ainda está sendo preparado",
                "the sharp text is still being prepared",
            )
            .into()),
            Busy::Playing => Err(t("o jogo está aberto", "the game is open").into()),
            Busy::Updating => Err(t(
                "o launcher está sendo atualizado",
                "the launcher is being updated",
            )
            .into()),
        }
    }

    /// Goes from free to `next`.
    fn claim(&mut self, next: Busy) -> Result<(), String> {
        self.idle()?;
        self.busy = next;
        Ok(())
    }

    /// Nothing else starts while the launcher is replaced; [`Self::release`] ends it.
    pub fn begin_update(&mut self) -> Result<(), String> {
        self.claim(Busy::Updating)
    }

    pub fn release(&mut self) {
        self.busy = Busy::Idle;
        self.cancel = None;
    }

    /// After all data was deleted (#172): the settings go back to the defaults, as on a Mac
    /// that never ran the launcher.
    pub fn forget(&mut self) {
        self.settings = Settings::default();
        self.settings_note = None;
    }

    /// Asks the running installation to stop: its tool ends now and a
    /// [`Message::Finished`] with `cancelled` follows.
    pub fn cancel_prepare(&self) {
        if let Some(cancel) = &self.cancel {
            log::info!("preparation cancelled by the player");
            cancel.cancel();
        }
    }

    /// Runs the `prep` pipeline on a thread. Each event arrives through the channel
    /// as a [`Message::Event`] and, at the end, a [`Message::Finished`]; the channel
    /// closes after it. `quick` skips the exploration.
    pub fn prepare(&mut self, quick: bool) -> Result<smol::channel::Receiver<Message>, String> {
        let iso = self
            .settings
            .iso
            .clone()
            .ok_or(t("escolha o ISO primeiro", "choose the ISO first"))?;
        if !self.tools().ready() {
            return Err(t(
                "faltam ferramentas para instalar; veja a tela Início",
                "tools are missing to install; see the Home screen",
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
        config.cancel = prep::cancel::Cancel::new();
        self.cancel = Some(config.cancel.clone());
        let (sender, receiver) = smol::channel::unbounded();
        let spawned = std::thread::Builder::new()
            .name("prep".into())
            .spawn(move || {
                let started = Instant::now();
                let mut emit = |event| {
                    let _ = sender.send_blocking(Message::Event(event));
                };
                let result = pipeline::run(&config, &mut emit);
                let cancelled = matches!(result, Err(prep::Error::Cancelled));
                match &result {
                    Ok(()) => log::info!(
                        "preparation finished in {}",
                        duration(started.elapsed().as_secs())
                    ),
                    Err(_) if cancelled => log::info!(
                        "preparation cancelled after {}",
                        duration(started.elapsed().as_secs())
                    ),
                    Err(error) => log::error!(
                        "preparation failed after {}: {error:#}",
                        duration(started.elapsed().as_secs())
                    ),
                }
                if let Err(error) = &result
                    && !cancelled
                {
                    emit(prep::events::Event::Error {
                        message: error.to_string(),
                    });
                }
                let _ = sender.send_blocking(Message::Finished(Finished {
                    ok: result.is_ok(),
                    cancelled,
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

    /// The sharp fonts `prep fonts` writes (#242).
    pub fn fonts_dir(&self) -> PathBuf {
        self.layout().fonts()
    }

    /// When the sharp fonts (#243, always on) of the chosen text font (#262) are missing or from an
    /// older generator (an install from before them, a preparation that could not make them, Outfit
    /// chosen for the first time): takes the lock and gives the disc, the folder and the set to make.
    /// The caller makes them on the background executor and calls [`Backend::release`]. Making the
    /// Outfit set makes the original one first when it is not current, as Outfit follows it.
    pub fn begin_fonts(&mut self) -> Result<Option<(PathBuf, PathBuf, prep::fonts::Set)>, String> {
        let set = self.settings.text_font.set();
        if prep::fonts::is_current(&self.fonts_dir(), set) {
            return Ok(None);
        }
        self.claim(Busy::Fonts)?;
        Ok(Some((self.layout().disc(), self.fonts_dir(), set)))
    }

    /// Opens `gt4-run` with the settings and the log in `logs/gt4-run.log`.
    pub fn play(&mut self) -> Result<(Child, PathBuf), String> {
        // Before anything: the open game still writes to the log.
        self.idle()?;
        let settings = self.settings.clone();
        let iso = settings
            .iso
            .clone()
            .ok_or(t("escolha o ISO primeiro", "choose the ISO first"))?;
        let freshness = stamp::check(&self.root, &self.engine, &iso).map_err(|e| e.to_string())?;
        if let Some(reason) = freshness.reason() {
            return Err(tr!(
                "instale o jogo antes: {reason}",
                "install the game first: {reason}"
            ));
        }
        let layout = self.layout();
        let controls = self.root.join("controls.txt");
        fs::write(&controls, settings.controls.to_text()).map_err(|e| e.to_string())?;
        fs::create_dir_all(layout.logs()).map_err(|e| e.to_string())?;
        let log_path = layout.logs().join("gt4-run.log");
        // The last five games' logs stay (`gt4-run.1.log` ... `gt4-run.4.log`): whoever opens
        // the game again after a crash does not lose what happened.
        crate::logs::rotate(&log_path);
        let mut log = fs::File::create(&log_path).map_err(|e| e.to_string())?;
        // The header says which build and settings this session ran with (#342).
        let header = crate::logs::session_header(
            &crate::logs::now(),
            self.build.as_ref(),
            stamp::Stamp::read(&self.root)
                .and_then(|stamp| stamp.build)
                .as_ref(),
            &settings.describe(),
        );
        log.write_all(header.as_bytes())
            .map_err(|e| e.to_string())?;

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
            // The options the in-game menu changes and keeps: volume and the gameplay options (epic #132).
            .arg("--options")
            .arg(self.root.join(crate::options::FILE))
            // The achievements earned, which the game writes, and what the save editor changed (#376).
            .arg("--achievements")
            .arg(self.root.join(crate::earned::FILE))
            .arg("--save-edits")
            .arg(self.root.join(memcard::edits::FILE))
            // The speed over each Power & Speed test, which the game writes for the Career page.
            .arg("--speed-tests")
            .arg(self.root.join(crate::speed_tests::FILE))
            // What is missing when playing is recorded for the quick preparation.
            .arg("--misses")
            .arg(layout.misses())
            .env("PS2_VU_RECORD", layout.vu1())
            .arg(if settings.fullscreen {
                "--fullscreen"
            } else {
                "--window"
            })
            .env("PS2_SCALE", settings.quality.ps2_scale(settings.widescreen))
            .stdin(Stdio::null())
            .stdout(log.try_clone().map_err(|e| e.to_string())?)
            .stderr(log);
        if settings.widescreen {
            command.arg("--widescreen");
        }
        if settings.progressive {
            command.arg("--progressive");
        }
        if settings.fills_screen() {
            command.args(["--aspect", "auto"]);
        }
        if settings.color32 {
            command.env("PS2_HW_COLOR32", "1");
        }
        // Generated mipmaps and anisotropic taps (#309, #319): the variable is left out while off.
        if let Some(taps) = settings.texture_filter.taps() {
            command.env("PS2_HW_AUTOMIP", taps.to_string());
        }
        if settings.upscale() {
            command.args(["--upscale", "metalfx"]);
        }
        // Sharp text (#243), always on: the folder of `prep fonts`, while it is there, in the chosen
        // text font (#262); the original set when the Outfit one could not be made.
        let fonts = self.fonts_dir();
        let set = [settings.text_font.set(), prep::fonts::Set::Original]
            .into_iter()
            .find(|&set| prep::fonts::is_current(&fonts, set));
        match set {
            Some(set) => {
                if set != settings.text_font.set() {
                    log::warn!("{} has no current Outfit fonts", fonts.display());
                }
                command.env("PS2_HW_REPLACE", fonts);
                if let Some(name) = set.env() {
                    command.env("PS2_HW_REPLACE_SET", name);
                }
            }
            None => log::warn!("{} has no current sharp fonts", fonts.display()),
        }
        // Colour grading (#246): the folder the game's menu lists, and the chosen LUT while its file is there.
        let luts = crate::luts::dir(&self.root);
        command.arg("--luts").arg(&luts);
        if let Some(file) = settings.lut.as_deref() {
            let path = luts.join(file);
            if path.is_file() {
                command
                    .arg("--lut")
                    .arg(path)
                    .args(["--lut-amount", &settings.lut_amount().to_string()]);
            } else {
                log::warn!("the chosen LUT {file} is not in {}", luts.display());
            }
        }
        if settings.saturation() != 100 {
            command.args(["--saturation", &settings.saturation().to_string()]);
        }
        if settings.contrast() != 100 {
            command.args(["--contrast", &settings.contrast().to_string()]);
        }
        for (name, value) in settings.effects() {
            command.args([format!("--{name}"), value.to_string()]);
        }
        if settings.hdr {
            command.arg("--hdr");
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

/// The inputs of [`status`]: the data folder, the engine and the chosen ISO.
pub struct StatusInputs {
    pub root: PathBuf,
    pub engine: Engine,
    pub iso: Option<PathBuf>,
}

/// Checks the tools, the disc (the SHA-256 of `CORE.GT4`), the stamp and what the game recorded.
/// It reads files and runs `xcode-select`, so it runs on the background executor, never in a
/// click handler.
pub fn status(inputs: &StatusInputs) -> Status {
    let StatusInputs { root, engine, iso } = inputs;
    let tools = tools::check(matches!(engine, Engine::Source(_)));
    let (disc, disc_error) = match iso {
        None => (None, None),
        Some(path) => match inspect(path) {
            Ok(disc) => (Some(disc), None),
            Err(error) => (None, Some(error)),
        },
    };
    let freshness = disc
        .as_ref()
        .map(|disc| stamp::check(root, engine, &disc.path));
    let never_prepared = matches!(freshness, Some(Ok(stamp::Freshness::NotPrepared)));
    let (ready, reason) = match freshness {
        None => (false, None),
        Some(Ok(freshness)) => (freshness.reason().is_none(), freshness.reason()),
        Some(Err(error)) => (false, Some(error.to_string())),
    };
    let stamp = stamp::Stamp::read(root);
    Status {
        tools,
        disc,
        disc_error,
        ready,
        reason,
        never_prepared,
        pending: pipeline::pending(root),
        prepared: stamp.is_some(),
        game_build: stamp.and_then(|stamp| stamp.build),
        installed: crate::data::installed(root)
            .iter()
            .any(|path| fs::symlink_metadata(path).is_ok()),
    }
}

/// What the Settings, Controls and Memory card screens use.
impl Backend {
    /// Writes the settings; the ISO changes only through [`Backend::choose_iso`], which
    /// checks the disc.
    pub fn save_settings(&mut self, settings: Settings) -> Result<(), String> {
        let mut settings = settings;
        settings.iso = self.settings.iso.clone();
        if settings.describe() != self.settings.describe() {
            log::info!("settings: {}", settings.describe());
        }
        self.store(settings)
    }

    pub fn default_controls() -> Controls {
        Controls::default()
    }

    /// The card files, for the Memory card screen's background tasks.
    pub fn card_files(&self) -> CardFiles {
        CardFiles {
            root: self.root.clone(),
            card: self.layout().memcard(),
            keep: self.settings.card_backups,
            iso: self.settings.iso.clone(),
        }
    }
}

/// The slot 1 card and the backups folder. The Memory card screen reads and copies them on the
/// background executor: the card is 8 MiB and a backup copies it.
#[derive(Clone)]
pub struct CardFiles {
    pub root: PathBuf,
    pub card: PathBuf,
    /// How many automatic backups to keep (`Settings::card_backups`).
    pub keep: Option<u32>,
    /// The disc, for the license tests the GT4 save editor offers (#227).
    pub iso: Option<PathBuf>,
}

impl CardFiles {
    pub fn status(&self) -> CardState {
        let exists = self.card.is_file();
        let (card, error) = if exists {
            match memcard::read_file(&self.card) {
                Ok(card) => (Some(card), None),
                Err(error) => (None, Some(error)),
            }
        } else {
            (None, None)
        };
        CardState {
            path: self.card.clone(),
            exists,
            card,
            error,
        }
    }

    pub fn backups(&self) -> Vec<memcard::Backup> {
        memcard::backups(&self.root)
    }

    /// The player's own backup: never removed by the limit, and not made when the card is the
    /// same as the newest backup.
    pub fn backup(&self) -> Result<memcard::Made, String> {
        memcard::backup(&self.card, &self.root, None, self.keep)
    }

    /// Swaps the game's card for another (a PCSX2 `.ps2`, or a backup with
    /// [`memcard::Kind::Restore`]); the current one becomes a backup first. The caller checks
    /// that the game is closed.
    pub fn import(&self, path: &Path, kind: memcard::Kind) -> Result<Option<PathBuf>, String> {
        memcard::import(path, &self.card, &self.root, kind, self.keep)
    }

    /// Drops the automatic backups past the limit, after it was lowered.
    pub fn prune(&self) -> Result<usize, String> {
        memcard::prune(&self.root, self.keep)
    }

    /// Writes saves into the card, replacing directories of the same name; the
    /// current card becomes a backup first. The caller checks that the game is closed.
    pub fn import_saves(&self, saves: &[memcard::SaveDir]) -> Result<Option<PathBuf>, String> {
        memcard::import_saves(saves, &self.card, &self.root, self.keep)
    }

    pub fn export(&self, path: &Path) -> Result<(), String> {
        memcard::export(&self.card, path)
    }

    /// The GT4 save on the card, for the save editor; `None` without one.
    pub fn read_gt4(&self) -> Result<Option<(memcard::SaveDir, memcard::gt4::Gt4Save)>, String> {
        memcard::read_gt4(&self.card)
    }

    /// What the save editor needs of the player's disc.
    pub fn disc(&self) -> Result<memcard::gt4::Disc, String> {
        let iso = self.iso.as_deref().ok_or_else(|| -> String {
            t(
                "escolha o disco do jogo primeiro",
                "choose the game's disc first",
            )
            .into()
        })?;
        memcard::gt4::disc::read(iso)
    }

    /// Writes the save editor's changes into the card; the card becomes a backup first. The
    /// caller checks that the game is closed.
    pub fn write_gt4(
        &self,
        read: &memcard::SaveDir,
        save: &memcard::gt4::Gt4Save,
    ) -> Result<Option<PathBuf>, String> {
        memcard::write_gt4(&self.card, &self.root, self.keep, read, save)
    }
}

/// The disc, only if it is the tested one, whole and unmodified (#148): anything else is refused with its own
/// message before a preparation can start.
pub fn inspect(path: &Path) -> Result<Disc, String> {
    let disc = prep::disc::check(path)?;
    Ok(Disc {
        path: path.to_path_buf(),
        serial: disc.serial,
        region: disc.region.name().into(),
    })
}

/// Waits for the game to close; runs off the interface thread.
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

/// The reason on the last `[ee] stopped after ...: <reason>` line and the end of the log.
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

/// The kit in `Contents/Resources/kit`, inside the app; without it (`cargo run`),
/// the repository: `GT4_SOURCE` or the folder above `launcher/`.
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

/// `1 min 5 s` or `42 s`.
pub fn duration(seconds: u64) -> String {
    if seconds >= 60 {
        format!("{} min {} s", seconds / 60, seconds % 60)
    } else {
        format!("{seconds} s")
    }
}
