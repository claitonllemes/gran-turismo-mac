//! The launcher's log and the log bundle for reporting a problem.
//!
//! `logs/launcher.log` receives everything the launcher records (and panics);
//! the last five runs are kept as `launcher.log`, `launcher.1.log` ... `launcher.4.log`,
//! newest first, and `gt4-run.log` works the same way (#343). The bundle is a `.zip` with
//! the logs, the settings, the `prep` stamp, a summary of the Mac and the recent
//! macOS crash reports, with the home folder and the user name taken out of every
//! file (#148).

use std::fs;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

/// Writes each line to the file and also to stderr (`cargo run` sees it).
struct Tee(fs::File);

impl Write for Tee {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write_all(buf)?;
        let _ = io::stderr().write_all(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

pub fn dir(root: &Path) -> PathBuf {
    root.join("logs")
}

/// Hooks the log up to `logs/launcher.log`. `RUST_LOG` still controls the filter.
/// Without the folder, the log goes only to stderr.
pub fn init(root: &Path) {
    let mut builder = env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("warn,gt4_launcher=info"),
    );
    builder.write_style(env_logger::WriteStyle::Never);
    let file = fs::create_dir_all(dir(root)).and_then(|()| {
        let path = dir(root).join("launcher.log");
        rotate(&path);
        fs::File::create(path)
    });
    match file {
        Ok(file) => {
            builder.target(env_logger::Target::Pipe(Box::new(Tee(file))));
        }
        Err(error) => eprintln!("no launcher.log: {error}"),
    }
    if builder.try_init().is_err() {
        return;
    }

    // A panic goes to the log with the backtrace before the default message.
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log::error!(
            "panic: {info}\n{}",
            std::backtrace::Backtrace::force_capture()
        );
        default(info);
    }));
}

/// How many sessions of a log are kept: the running one and `KEEP - 1` before it (#343).
pub const KEEP: usize = 5;

/// A session log over this size is cut when it is rotated, so one long session cannot fill the folder.
pub const MAX_BYTES: u64 = 5 * 1024 * 1024;

/// The part of a cut log that is kept from its start: the session header (#342) fits in it.
const HEAD_BYTES: u64 = 2048;

/// The rotated copy `n` of `x.log`: `x.1.log` is the session before the running one.
fn slot(path: &Path, n: usize) -> PathBuf {
    path.with_extension(format!("{n}.log"))
}

/// `x.log` becomes `x.1.log`, `x.1.log` becomes `x.2.log` and so on; with `KEEP` sessions the oldest goes.
pub fn rotate(path: &Path) {
    rotate_with(path, KEEP, MAX_BYTES);
}

fn rotate_with(path: &Path, keep: usize, max_bytes: u64) {
    // The single `x.prev.log` of older launchers is the session before this one.
    let legacy = path.with_extension("prev.log");
    if legacy.is_file() {
        if slot(path, 1).exists() {
            let _ = fs::remove_file(&legacy);
        } else {
            let _ = fs::rename(&legacy, slot(path, 1));
        }
    }
    if !path.is_file() || keep < 2 {
        return;
    }
    let _ = cut(path, max_bytes);
    let _ = fs::remove_file(slot(path, keep - 1));
    for n in (1..keep - 1).rev() {
        if slot(path, n).is_file() {
            let _ = fs::rename(slot(path, n), slot(path, n + 1));
        }
    }
    let _ = fs::rename(path, slot(path, 1));
}

/// Cuts a log over `max_bytes` to its first `HEAD_BYTES` (the header) and its end, where a problem shows.
fn cut(path: &Path, max_bytes: u64) -> io::Result<()> {
    use std::io::{Read, Seek, SeekFrom};
    let len = fs::metadata(path)?.len();
    if len <= max_bytes || max_bytes <= HEAD_BYTES {
        return Ok(());
    }
    let tail = max_bytes - HEAD_BYTES;
    let mut file = fs::File::open(path)?;
    let mut head = vec![0; HEAD_BYTES as usize];
    file.read_exact(&mut head)?;
    file.seek(SeekFrom::Start(len - tail))?;
    let mut end = Vec::with_capacity(tail as usize);
    file.read_to_end(&mut end)?;
    let mut out = head;
    out.extend_from_slice(format!("\n[... {} bytes cut ...]\n", len - max_bytes).as_bytes());
    out.extend_from_slice(&end);
    fs::write(path, out)
}

/// The first log line: version, Mac and where the data is.
pub fn startup(root: &Path, engine: &str, build: Option<&prep::version::Build>) {
    log::info!(
        "gt4-launcher {} {} | {} | {} | language {:?} | data in {} | {engine}",
        env!("CARGO_PKG_VERSION"),
        build.map_or("unknown build".to_string(), |b| format!(
            "build {}",
            b.to_text()
        )),
        macos(),
        model(),
        prep::i18n::lang(),
        root.display()
    );
}

/// The first lines of `gt4-run.log`, written by the launcher before it starts the runner (#342):
/// which engine build ran, which build prepared the game, when the session started and with
/// which settings. A log rotated to `gt4-run.1.log` keeps saying where it came from.
pub fn session_header(
    started: &str,
    engine: Option<&prep::version::Build>,
    prepared: Option<&prep::version::Build>,
    settings: &str,
) -> String {
    let build = |b: Option<&prep::version::Build>| b.map_or("unknown".to_string(), |b| b.to_text());
    format!(
        "== gt4-run session ==\n\
         started: {started}\n\
         engine: build {}\n\
         prepared with: build {}\n\
         settings: {settings}\n\
         ==\n",
        build(engine),
        build(prepared),
    )
}

/// The local date and time, with the offset: `2026-12-20 15:14:21 -0300`.
pub fn now() -> String {
    command("date", &["+%Y-%m-%d %H:%M:%S %z"])
}

/// Opens the logs folder in Finder.
pub fn open_folder(root: &Path) -> Result<(), String> {
    let dir = dir(root);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Command::new("open")
        .arg(&dir)
        .status()
        .map_err(|e| prep::tr!("não abriu o Finder: {e}", "could not open Finder: {e}"))
        .map(|_| ())
}

/// The name the export dialog suggests.
pub fn file_name() -> String {
    format!("GT4-logs-{}.zip", crate::memcard::timestamp())
}

/// Builds the bundle in a temporary folder and compresses it with `ditto` into `dest`.
/// `summary`: what the launcher knows now (disc, settings, tools).
pub fn export(root: &Path, summary: &str, dest: &Path) -> Result<(), String> {
    let name = dest
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "GT4-logs".into());
    let staging = std::env::temp_dir().join(format!("gt4-export-{}", std::process::id()));
    let _ = fs::remove_dir_all(&staging);
    let bundle = staging.join(&name);
    let result = fill(root, summary, &bundle).and_then(|()| zip(&bundle, dest));
    let _ = fs::remove_dir_all(&staging);
    match &result {
        Ok(()) => log::info!("logs exported to {}", dest.display()),
        Err(error) => log::error!("exporting the logs: {error}"),
    }
    result
}

/// The bundle's name for a report, in a folder of its own that macOS clears: Downloads and Desktop
/// would ask for permission, and the player only drags the file from Finder to the form.
pub fn report_file() -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join("gt4-report");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join(file_name()))
}

/// `system.txt` with the player taken out, for the report's form.
pub fn details(summary: &str) -> String {
    redact(&system(summary, recent_crashes().len()))
}

/// `text` with the home folder and the user name taken out.
pub fn redact(text: &str) -> String {
    String::from_utf8_lossy(&Redact::current().apply(text.as_bytes())).into_owned()
}

fn fill(root: &Path, summary: &str, bundle: &Path) -> Result<(), String> {
    let redact = Redact::current();
    let copy = |file: &Path, dir: &Path| copy(&redact, file, dir);
    let logs = bundle.join("logs");
    fs::create_dir_all(&logs).map_err(|e| e.to_string())?;
    for file in files(&dir(root), "log") {
        copy(&file, &logs)?;
    }
    let prep = dir(root).join("prep");
    let tools = files(&prep, "log");
    if !tools.is_empty() {
        fs::create_dir_all(logs.join("prep")).map_err(|e| e.to_string())?;
        for file in &tools {
            copy(file, &logs.join("prep"))?;
        }
    }
    // The last exploration of the full preparation.
    let explore = root.join("explore/run.log");
    if explore.is_file() {
        let data = fs::read(&explore).map_err(|e| e.to_string())?;
        fs::write(logs.join("explore.log"), redact.apply(&data)).map_err(|e| e.to_string())?;
    }
    for name in ["launcher.json", "prep.stamp", "controls.txt"] {
        let file = root.join(name);
        if file.is_file() {
            copy(&file, bundle)?;
        }
    }
    let crashes = recent_crashes();
    if !crashes.is_empty() {
        let dir = bundle.join("crashes");
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        for file in &crashes {
            copy(file, &dir)?;
        }
    }
    let system = system(summary, crashes.len());
    fs::write(bundle.join("system.txt"), redact.apply(system.as_bytes())).map_err(|e| e.to_string())
}

fn zip(bundle: &Path, dest: &Path) -> Result<(), String> {
    let _ = fs::remove_file(dest);
    let output = Command::new("/usr/bin/ditto")
        .args(["-c", "-k", "--sequesterRsrc", "--keepParent"])
        .arg(bundle)
        .arg(dest)
        .output()
        .map_err(|e| prep::tr!("não rodou o ditto: {e}", "could not run ditto: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(prep::tr!(
            "o ditto falhou: {}",
            "ditto failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

fn copy(redact: &Redact, file: &Path, dir: &Path) -> Result<(), String> {
    let name = file
        .file_name()
        .ok_or(prep::i18n::t("arquivo sem nome", "file without a name"))?;
    fs::read(file)
        .and_then(|data| fs::write(dir.join(name), redact.apply(&data)))
        .map_err(|e| format!("{}: {e}", file.display()))
}

/// Takes the player out of the bundle: the home folder becomes `~` (in the logs' paths and the crash
/// reports' `/Users/<name>/...`), then the user name left anywhere else, as a whole word, becomes `user`.
struct Redact {
    home: Vec<u8>,
    /// Lowercase; names shorter than 3 letters are left alone, they would hit ordinary words.
    names: Vec<Vec<u8>>,
}

impl Redact {
    fn current() -> Redact {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        let user = std::env::var_os("USER");
        let names = home.file_name().into_iter().chain(user.as_deref());
        Redact::new(
            home.as_os_str().as_bytes(),
            names.map(|name| name.as_bytes()),
        )
    }

    fn new<'a>(home: &[u8], names: impl IntoIterator<Item = &'a [u8]>) -> Redact {
        let mut home = home.to_vec();
        while home.len() > 1 && home.ends_with(b"/") {
            home.pop();
        }
        if home.len() <= 1 {
            home.clear();
        }
        let mut names: Vec<Vec<u8>> = names
            .into_iter()
            .filter(|name| name.len() >= 3)
            .map(|name| name.to_ascii_lowercase())
            .collect();
        names.sort();
        names.dedup();
        Redact { home, names }
    }

    fn apply(&self, data: &[u8]) -> Vec<u8> {
        let mut out = replace(data, &self.home, b"~");
        for name in &self.names {
            out = replace_word(&out, name, b"user");
        }
        out
    }
}

fn replace(data: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    if from.is_empty() {
        return data.to_vec();
    }
    let mut out = Vec::with_capacity(data.len());
    let mut i = 0;
    while i < data.len() {
        if data[i..].starts_with(from) {
            out.extend_from_slice(to);
            i += from.len();
        } else {
            out.push(data[i]);
            i += 1;
        }
    }
    out
}

/// Replaces `word` (lowercase) in any case, only where it is not part of a longer word.
fn replace_word(data: &[u8], word: &[u8], to: &[u8]) -> Vec<u8> {
    let inner = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let mut out = Vec::with_capacity(data.len());
    let mut i = 0;
    while i < data.len() {
        let end = i + word.len();
        if end <= data.len()
            && data[i..end].eq_ignore_ascii_case(word)
            && (i == 0 || !inner(data[i - 1]))
            && data.get(end).is_none_or(|&next| !inner(next))
        {
            out.extend_from_slice(to);
            i = end;
        } else {
            out.push(data[i]);
            i += 1;
        }
    }
    out
}

/// The `*.ext` files of a folder, without descending.
fn files(dir: &Path, ext: &str) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.is_file() && path.extension().is_some_and(|e| e == ext))
        .collect();
    files.sort();
    files
}

/// The game's and the launcher's crash reports from the last 7 days.
fn recent_crashes() -> Vec<PathBuf> {
    const WEEK: Duration = Duration::from_secs(7 * 24 * 3600);
    let Some(home) = std::env::var_os("HOME") else {
        return Vec::new();
    };
    let dir = Path::new(&home).join("Library/Logs/DiagnosticReports");
    let now = SystemTime::now();
    files(&dir, "ips")
        .into_iter()
        .filter(|path| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            name.starts_with("gt4-run") || name.starts_with("gt4-launcher")
        })
        .filter(|path| {
            fs::metadata(path)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|modified| now.duration_since(modified).ok())
                .is_some_and(|age| age <= WEEK)
        })
        .collect()
}

fn system(summary: &str, crashes: usize) -> String {
    format!(
        "Gran Turismo 4 for macOS: logs bundle\n\
         date: {}\n\
         launcher: {}\n\
         language: {:?}\n\
         macOS: {}\n\
         Mac: {}\n\
         chip: {}\n\
         memory: {}\n\
         compiler: {}\n\
         crash reports (7 days): {crashes}\n\
         \n{summary}\n",
        now(),
        env!("CARGO_PKG_VERSION"),
        prep::i18n::lang(),
        macos(),
        model(),
        command("sysctl", &["-n", "machdep.cpu.brand_string"]),
        memory(),
        crate::tools::compiler(),
    )
}

fn macos() -> String {
    format!(
        "macOS {} ({})",
        command("sw_vers", &["-productVersion"]),
        command("sw_vers", &["-buildVersion"])
    )
}

fn model() -> String {
    command("sysctl", &["-n", "hw.model"])
}

fn memory() -> String {
    command("sysctl", &["-n", "hw.memsize"])
        .parse::<u64>()
        .map(|bytes| format!("{} GB", bytes >> 30))
        .unwrap_or_else(|_| "?".into())
}

/// A command's output on one line, or `?`.
fn command(program: &str, args: &[&str]) -> String {
    Command::new(program)
        .args(args)
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| "?".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("gt4-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Six game starts: each writes its header into a fresh `gt4-run.log` after the launcher rotates.
    #[test]
    fn six_starts_leave_five_sessions_newest_first() {
        let dir = temp("rotate");
        let log = dir.join("gt4-run.log");
        for start in 1..=6 {
            rotate(&log);
            fs::write(
                &log,
                session_header(&format!("start {start}"), None, None, "w"),
            )
            .unwrap();
        }
        let started = |name: &str| {
            fs::read_to_string(dir.join(name))
                .unwrap()
                .lines()
                .nth(1)
                .unwrap()
                .to_string()
        };
        assert_eq!(started("gt4-run.log"), "started: start 6");
        for n in 1..KEEP {
            assert_eq!(
                started(&format!("gt4-run.{n}.log")),
                format!("started: start {}", 6 - n)
            );
        }
        assert_eq!(files(&dir, "log").len(), KEEP, "start 1 is gone");
        assert!(!dir.join("gt4-run.5.log").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rotate_takes_in_the_prev_log_of_older_launchers() {
        let dir = temp("legacy");
        let log = dir.join("launcher.log");
        fs::write(&log, "now").unwrap();
        fs::write(dir.join("launcher.prev.log"), "before").unwrap();
        rotate(&log);
        assert_eq!(
            fs::read_to_string(dir.join("launcher.1.log")).unwrap(),
            "now"
        );
        assert_eq!(
            fs::read_to_string(dir.join("launcher.2.log")).unwrap(),
            "before"
        );
        assert!(!dir.join("launcher.prev.log").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_session_over_the_cap_keeps_its_header_and_its_end() {
        let dir = temp("cap");
        let log = dir.join("gt4-run.log");
        let header = session_header("now", None, None, "w");
        let mut text = header.clone().into_bytes();
        text.resize(HEAD_BYTES as usize, b'.');
        text.extend(std::iter::repeat_n(b'x', 20_000));
        text.extend_from_slice(b"the crash");
        fs::write(&log, &text).unwrap();
        rotate_with(&log, KEEP, 10_000);
        let kept = fs::read(dir.join("gt4-run.1.log")).unwrap();
        assert!(kept.len() < 10_100, "{}", kept.len());
        assert!(kept.starts_with(header.as_bytes()));
        assert!(kept.ends_with(b"the crash"));
        assert!(String::from_utf8_lossy(&kept).contains("bytes cut"));
        // A session under the cap is not touched.
        fs::write(&log, "small").unwrap();
        rotate_with(&log, KEEP, 10_000);
        assert_eq!(
            fs::read_to_string(dir.join("gt4-run.1.log")).unwrap(),
            "small"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn session_header_names_builds_time_and_settings() {
        let engine = prep::version::Build::parse("400 2fb2d8b").unwrap();
        let prepared = prep::version::Build::parse("395 c82d5ec dirty").unwrap();
        let header = session_header(
            "2026-12-20 15:14:21 -0300",
            Some(&engine),
            Some(&prepared),
            "high quality (3.25x), MetalFX, fullscreen",
        );
        assert_eq!(
            header,
            "== gt4-run session ==\n\
             started: 2026-12-20 15:14:21 -0300\n\
             engine: build 400 2fb2d8b\n\
             prepared with: build 395 c82d5ec dirty\n\
             settings: high quality (3.25x), MetalFX, fullscreen\n\
             ==\n"
        );
        let unknown = session_header("now", None, None, "window");
        assert!(unknown.contains("engine: build unknown\n"), "{unknown}");
        assert!(
            unknown.contains("prepared with: build unknown\n"),
            "{unknown}"
        );
    }

    #[test]
    fn the_player_is_taken_out() {
        let redact = Redact::new(
            b"/Users/ana.souza/",
            [&b"ana.souza"[..], b"ana.souza", b"x"],
        );
        let text = "data in /Users/ana.souza/Library/Application Support/GT4\n\
                    \"procPath\":\"/Users/ana.souza/Applications/GT4.app\", user ANA.SOUZA, \
                    host ana.souzas-mac, Mexico";
        let out = String::from_utf8(redact.apply(text.as_bytes())).unwrap();
        assert_eq!(
            out,
            "data in ~/Library/Application Support/GT4\n\
             \"procPath\":\"~/Applications/GT4.app\", user user, host ana.souzas-mac, Mexico"
        );
        assert_eq!(Redact::new(b"/", []).apply(b"/Users"), b"/Users");
    }

    /// The bundle of this Mac's real logs and crash reports has no trace of the player:
    /// `cargo test -- --ignored real_bundle`.
    #[test]
    #[ignore]
    fn real_bundle_has_no_user_name() {
        let root = prep::pipeline::default_root().unwrap();
        let bundle = std::env::temp_dir().join(format!("gt4-real-bundle-{}", std::process::id()));
        fill(&root, "", &bundle).unwrap();
        let user = std::env::var("USER").unwrap().to_ascii_lowercase();
        let mut checked = 0;
        let mut stack = vec![bundle.clone()];
        while let Some(dir) = stack.pop() {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                let text = String::from_utf8_lossy(&fs::read(&path).unwrap()).to_ascii_lowercase();
                assert!(
                    !text.contains(&user),
                    "{} has the user name",
                    path.display()
                );
                checked += 1;
            }
        }
        eprintln!("{checked} files checked");
        fs::remove_dir_all(&bundle).unwrap();
    }

    /// What the report's form gets on this Mac, printed: `cargo test -- --ignored --nocapture real_details`.
    #[test]
    #[ignore]
    fn real_details_have_no_user_name() {
        let home = std::env::var("HOME").unwrap();
        let details = details(&format!("data in {home}/GT4"));
        eprintln!("{details}");
        let user = std::env::var("USER").unwrap().to_ascii_lowercase();
        assert!(!details.to_ascii_lowercase().contains(&user));
        assert!(details.contains("macOS SDK "), "{details}");
    }

    #[test]
    fn the_bundle_has_the_logs_and_the_summary() {
        let root = std::env::temp_dir().join(format!("gt4-export-test-{}", std::process::id()));
        fs::create_dir_all(dir(&root)).unwrap();
        let home = std::env::var("HOME").unwrap();
        let header = session_header(
            "now",
            None,
            None,
            &format!("LUT {home}/GT4/luts/a.cube at 50%"),
        );
        fs::write(
            dir(&root).join("gt4-run.log"),
            format!("{header}[ee] stopped in {home}/GT4"),
        )
        .unwrap();
        for n in 1..KEEP {
            fs::write(dir(&root).join(format!("gt4-run.{n}.log")), &header).unwrap();
        }
        fs::create_dir_all(dir(&root).join("prep")).unwrap();
        fs::write(dir(&root).join("prep/cmake.log"), "-- Configuring done").unwrap();
        fs::write(root.join("launcher.json"), "{}").unwrap();
        let bundle = root.join("out");
        fill(&root, "disco: SCUS-97328", &bundle).unwrap();
        let redacted = session_header("now", None, None, "LUT ~/GT4/luts/a.cube at 50%");
        assert_eq!(
            fs::read_to_string(bundle.join("logs/gt4-run.log")).unwrap(),
            format!("{redacted}[ee] stopped in ~/GT4")
        );
        for n in 1..KEEP {
            assert_eq!(
                fs::read_to_string(bundle.join(format!("logs/gt4-run.{n}.log"))).unwrap(),
                redacted,
                "session {n} is in the bundle, redacted"
            );
        }
        assert!(bundle.join("logs/prep/cmake.log").is_file());
        assert!(bundle.join("launcher.json").is_file());
        let system = fs::read_to_string(bundle.join("system.txt")).unwrap();
        assert!(system.contains("disco: SCUS-97328"));

        let zip = root.join("GT4-logs-teste.zip");
        export(&root, "disco: SCUS-97328", &zip).unwrap();
        let listing = Command::new("unzip").arg("-l").arg(&zip).output().unwrap();
        let listing = String::from_utf8_lossy(&listing.stdout);
        assert!(
            listing.contains("GT4-logs-teste/logs/gt4-run.log"),
            "{listing}"
        );
        assert!(listing.contains("GT4-logs-teste/system.txt"), "{listing}");
        fs::remove_dir_all(&root).unwrap();
    }
}
