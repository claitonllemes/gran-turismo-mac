//! Launcher do Gran Turismo 4: escolhe o ISO, prepara com o crate `prep`,
//! ajusta e abre o `gt4-run`.

mod memcard;
mod settings;
mod tools;

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::Instant;

use prep::cnf::{Region, SystemCnf};
use prep::iso::Image;
use prep::kit::Engine;
use prep::pipeline::{self, Config, Layout};
use prep::stamp;
use serde::Serialize;
use serde_json::{Value, json};
use settings::Settings;
use tauri::{AppHandle, Emitter, Manager, State};

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Busy {
    Idle,
    Preparing,
    Playing,
}

struct App {
    /// `~/Library/Application Support/GT4`.
    root: PathBuf,
    /// O kit dentro do app ou, no `tauri dev`, o repositório.
    engine: Engine,
    busy: Mutex<Busy>,
    settings: Mutex<Settings>,
}

impl App {
    fn layout(&self) -> Layout {
        Layout {
            root: self.root.clone(),
        }
    }

    fn tools(&self) -> tools::Tools {
        tools::check(matches!(self.engine, Engine::Source(_)))
    }

    fn busy(&self) -> Busy {
        *self.busy.lock().unwrap()
    }

    /// Passa de livre para `next`; erro se já estiver ocupado.
    fn claim(&self, next: Busy) -> Result<(), String> {
        let mut busy = self.busy.lock().unwrap();
        match *busy {
            Busy::Idle => {
                *busy = next;
                Ok(())
            }
            Busy::Preparing => Err("a preparação ainda está rodando".into()),
            Busy::Playing => Err("o jogo está aberto".into()),
        }
    }

    fn release(&self) {
        *self.busy.lock().unwrap() = Busy::Idle;
    }
}

#[derive(Serialize)]
struct Disc {
    path: PathBuf,
    serial: String,
    region: String,
    /// Só a versão americana foi testada.
    tested: bool,
}

#[derive(Serialize)]
struct CardState {
    path: PathBuf,
    exists: bool,
    card: Option<memcard::Card>,
    error: Option<String>,
}

#[derive(Serialize)]
struct EngineInfo {
    /// `app` ou `source`.
    kind: &'static str,
    path: PathBuf,
}

#[derive(Serialize)]
struct Status {
    root: PathBuf,
    engine: EngineInfo,
    tools: tools::Tools,
    tools_ready: bool,
    settings: Settings,
    disc: Option<Disc>,
    disc_error: Option<String>,
    /// Pronto para jogar.
    ready: bool,
    /// Por que preparar (de novo).
    reason: Option<String>,
    busy: Busy,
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

#[tauri::command]
fn status(app: State<App>) -> Status {
    let tools = app.tools();
    let settings = app.settings.lock().unwrap().clone();
    let (disc, disc_error) = match &settings.iso {
        None => (None, None),
        Some(path) => match inspect(path) {
            Ok(disc) => (Some(disc), None),
            Err(error) => (None, Some(error)),
        },
    };
    let freshness = disc
        .as_ref()
        .map(|disc| stamp::check(&app.root, &app.engine, &disc.path));
    let (ready, reason) = match freshness {
        None => (false, None),
        Some(Ok(freshness)) => (freshness.reason().is_none(), freshness.reason()),
        Some(Err(error)) => (false, Some(error.to_string())),
    };
    Status {
        root: app.root.clone(),
        engine: match &app.engine {
            Engine::Kit(path) => EngineInfo {
                kind: "app",
                path: path.clone(),
            },
            Engine::Source(path) => EngineInfo {
                kind: "source",
                path: path.clone(),
            },
        },
        tools_ready: tools.ready(),
        tools,
        settings,
        disc,
        disc_error,
        ready,
        reason,
        busy: app.busy(),
    }
}

#[tauri::command]
fn choose_iso(app: State<App>, path: PathBuf) -> Result<Status, String> {
    inspect(&path)?;
    let mut settings = app.settings.lock().unwrap().clone();
    settings.iso = Some(path);
    store(&app, settings)?;
    Ok(status(app))
}

#[tauri::command]
fn save_settings(app: State<App>, settings: Settings) -> Result<Settings, String> {
    let mut settings = settings.sanitize();
    // O ISO muda só por `choose_iso`, que confere o disco.
    settings.iso = app.settings.lock().unwrap().iso.clone();
    store(&app, settings)
}

#[tauri::command]
fn default_controls() -> settings::Controls {
    settings::Controls::default()
}

fn store(app: &App, settings: Settings) -> Result<Settings, String> {
    settings.save(&app.root).map_err(|e| e.to_string())?;
    *app.settings.lock().unwrap() = settings.clone();
    Ok(settings)
}

#[tauri::command]
fn install_clt() -> Result<(), String> {
    tools::install_clt().map_err(|e| e.to_string())
}

/// Roda o pipeline numa thread. Cada evento do `prep` vai para o frontend
/// como `prep` (o mesmo JSON de `prep gt4 --json`); no fim, `prep-finished`.
#[tauri::command]
fn prepare(handle: AppHandle, app: State<App>) -> Result<(), String> {
    let iso = app
        .settings
        .lock()
        .unwrap()
        .iso
        .clone()
        .ok_or("escolha o ISO primeiro")?;
    let tools = app.tools();
    if !tools.ready() {
        return Err("faltam ferramentas para preparar; veja a tela Início".into());
    }
    app.claim(Busy::Preparing)?;
    let config = Config::new(iso, app.root.clone(), app.engine.clone());
    std::thread::spawn(move || {
        let started = Instant::now();
        let mut emit = |event: prep::events::Event| {
            let value: Value = serde_json::from_str(&event.to_json()).unwrap_or(Value::Null);
            let _ = handle.emit("prep", value);
        };
        let result = pipeline::run(&config, &mut emit);
        if let Err(error) = &result {
            emit(prep::events::Event::Error {
                message: error.to_string(),
            });
        }
        handle.state::<App>().release();
        let _ = handle.emit(
            "prep-finished",
            json!({ "ok": result.is_ok(), "seconds": started.elapsed().as_secs() }),
        );
    });
    Ok(())
}

/// Abre o `gt4-run` e esconde o launcher até o jogo fechar. Ao fechar,
/// `game-exited` diz por que o jogo parou.
#[tauri::command]
fn play(handle: AppHandle, app: State<App>) -> Result<(), String> {
    let settings = app.settings.lock().unwrap().clone();
    let iso = settings.iso.clone().ok_or("escolha o ISO primeiro")?;
    let freshness = stamp::check(&app.root, &app.engine, &iso).map_err(|e| e.to_string())?;
    if let Some(reason) = freshness.reason() {
        return Err(format!("prepare o jogo antes: {reason}"));
    }
    let layout = app.layout();
    let controls = app.root.join("controls.txt");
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
        .arg(app.root.join("states"))
        .arg("--stamp")
        .arg(app.root.join(stamp::FILE))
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

    app.claim(Busy::Playing)?;
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            app.release();
            return Err(format!("não abriu o gt4-run: {error}"));
        }
    };
    let window = handle.get_webview_window("main");
    if let Some(window) = &window {
        let _ = window.hide();
    }
    std::thread::spawn(move || {
        let started = Instant::now();
        let status = child.wait();
        let (reason, tail) = game_log(&log_path);
        handle.state::<App>().release();
        if let Some(window) = handle.get_webview_window("main") {
            let _ = window.show();
            let _ = window.set_focus();
        }
        let code = status.as_ref().ok().and_then(|s| s.code());
        let _ = handle.emit(
            "game-exited",
            json!({
                "code": code,
                "reason": reason,
                "seconds": started.elapsed().as_secs(),
                "log": log_path,
                "tail": tail,
            }),
        );
    });
    Ok(())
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

#[tauri::command]
fn card_status(app: State<App>) -> CardState {
    let path = app.layout().memcard();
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

#[tauri::command]
fn card_backups(app: State<App>) -> Vec<memcard::Backup> {
    memcard::backups(&app.root)
}

#[tauri::command]
fn card_backup(app: State<App>) -> Result<PathBuf, String> {
    memcard::backup(&app.layout().memcard(), &app.root)
}

/// Troca o card do jogo por outro (um `.ps2` do PCSX2 ou um backup); o
/// atual vira backup antes.
#[tauri::command]
fn card_import(app: State<App>, path: PathBuf) -> Result<Option<PathBuf>, String> {
    if app.busy() == Busy::Playing {
        return Err("feche o jogo antes de trocar o memory card".into());
    }
    memcard::import(&path, &app.layout().memcard(), &app.root)
}

#[tauri::command]
fn card_export(app: State<App>, path: PathBuf) -> Result<(), String> {
    memcard::export(&app.layout().memcard(), &path)
}

/// O kit em `Contents/Resources/kit`, dentro do app; sem ele (`tauri dev`),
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
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."));
    Engine::Source(fs::canonicalize(&path).unwrap_or(path))
}

fn main() {
    let engine = engine();
    if matches!(engine, Engine::Source(_)) {
        tools::fix_path();
    }
    let root = pipeline::default_root().expect("sem $HOME");
    let settings = Settings::load(&root).sanitize();
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(App {
            root,
            engine,
            busy: Mutex::new(Busy::Idle),
            settings: Mutex::new(settings),
        })
        .invoke_handler(tauri::generate_handler![
            status,
            choose_iso,
            save_settings,
            default_controls,
            install_clt,
            prepare,
            play,
            card_status,
            card_backups,
            card_backup,
            card_import,
            card_export,
        ])
        .run(tauri::generate_context!())
        .expect("erro ao abrir o launcher");
}
