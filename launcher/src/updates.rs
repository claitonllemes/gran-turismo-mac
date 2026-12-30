//! The launcher's own updates (#383), without the interface: finds the releases on GitHub newer than
//! the running version, with what each one says is new, and puts the newest in the installed app's
//! place.
//!
//! The package is the DMG every release already has. It is downloaded into a folder beside the
//! installed app, compared with the SHA-256 GitHub publishes for it, and the app inside is copied
//! out and checked; then the two apps trade places in one step. Until that step the installed app is
//! untouched, so a failure leaves it as it was.
//!
//! `curl`, `hdiutil`, `ditto`, `codesign` and `plutil` come with macOS: no HTTP or disk image crate.
//! All of it blocks, so it runs on the background executor.

use std::ffi::CString;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use prep::i18n::t;
use prep::tr;
use serde::Deserialize;
use sha2::{Digest, Sha256};

/// The project's page.
pub const REPOSITORY: &str = "https://github.com/claitonllemes/gran-turismo-mac";
/// The name the project is to take. GitHub redirects the old one, but the files of a release then carry the new one: a
/// launcher that takes only its own name's files is offered no update. The rename waits for a release that has this.
const RENAMED: &str = "https://github.com/claitonllemes/gran-turismo-4-recomp-mac";
/// The published releases, the newest first.
const RELEASES: &str =
    "https://api.github.com/repos/claitonllemes/gran-turismo-mac/releases?per_page=30";
/// The app inside the DMG and its identifier, as `package/` writes them.
const APP: &str = "Gran Turismo 4.app";
const IDENTIFIER: &str = "com.github.claitonllemes.gt4";
/// The picture of a release's highlights, and the most it may weigh (they are about 0.5 MB).
const PICTURE: &str = "whats-new.png";
const PICTURE_MAX: u64 = 8 << 20;
/// The folder an update is prepared in, beside the installed app: only folders of the same disk
/// can trade places. The name is fixed, so an update cut short is cleaned by the next one.
const STAGING: &str = ".gt4-launcher-update";

/// `1.2.3`, as in `Cargo.toml` and, after a `v`, in the release tags.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(u32, u32, u32);

impl Version {
    fn parse(text: &str) -> Option<Version> {
        let mut parts = text.split('.').map(|part| part.parse().ok());
        let version = Version(parts.next()??, parts.next()??, parts.next()??);
        parts.next().is_none().then_some(version)
    }

    /// The running launcher's.
    pub fn current() -> Version {
        Version::parse(env!("CARGO_PKG_VERSION")).expect("the version in Cargo.toml is x.y.z")
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// What GitHub's releases say to this launcher.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    /// The newest release, when it is newer than the running version.
    pub update: Option<Update>,
    /// The running version's own news (#389); a version not published yet has none.
    pub current: Option<News>,
}

/// A release newer than the running launcher.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Update {
    /// What is new since the running version: the newest release first, each under its version
    /// when there is more than one.
    pub news: News,
    /// The DMG.
    pub package: File,
}

/// What a release brought.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct News {
    pub version: Version,
    /// In Markdown; empty when the release does not say.
    pub notes: String,
    /// The picture of its highlights, when it has one.
    pub picture: Option<File>,
}

/// A release's file, as GitHub describes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    pub size: u64,
    url: String,
    sha256: String,
}

/// A PNG whose bytes were checked.
pub struct Picture {
    pub png: Vec<u8>,
    /// Width over height.
    pub aspect: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Progress {
    /// From 0 to 1.
    Downloading(f32),
    Installing,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    body: Option<String>,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    digest: Option<String>,
    browser_download_url: String,
}

/// Where the releases are read from, and whether it is a test's: a debug build takes another
/// address from `GT4_UPDATE_FEED`, to try an update without publishing one (`docs/testing.md`).
fn feed() -> (String, bool) {
    #[cfg(debug_assertions)]
    if let Ok(feed) = std::env::var("GT4_UPDATE_FEED") {
        return (feed, true);
    }
    (RELEASES.into(), false)
}

/// Whether to look for an update when the launcher opens: only an installed app has something to
/// replace (or a debug build pointed at a test's releases).
pub fn checks_at_start() -> bool {
    installed_app().is_some() || feed().1
}

/// Reads the releases: the newest above the running version, and the running version's own news.
pub fn check() -> Result<Found, String> {
    let (feed, test) = feed();
    let output = curl(test)
        .args(["--max-time", "60", "--header"])
        .arg("Accept: application/vnd.github+json")
        .arg(&feed)
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        log::warn!("update check: {}", text(&output.stderr));
        return Err(offline());
    }
    read(&output.stdout, Version::current(), test)
}

fn offline() -> String {
    t(
        "não foi possível falar com o GitHub; confira a internet e tente de novo",
        "GitHub could not be reached; check your connection and try again",
    )
    .into()
}

/// `curl` over HTTPS alone, redirects included; a test's releases may be local.
fn curl(test: bool) -> Command {
    let mut curl = Command::new("/usr/bin/curl");
    // `--disable` first: the user's ~/.curlrc does not change what is downloaded.
    curl.args(["--disable", "--fail", "--silent", "--show-error"])
        .args(["--location", "--connect-timeout", "20", "--proto"])
        .arg(if test { "=https,http,file" } else { "=https" });
    curl
}

/// Reads GitHub's list of releases. Only published ones with a DMG that can be checked count.
fn read(json: &[u8], current: Version, test: bool) -> Result<Found, String> {
    let releases: Vec<Release> = serde_json::from_slice(json).map_err(|e| {
        log::warn!("update check: {e}");
        t(
            "o GitHub respondeu algo que o launcher não entende",
            "GitHub answered something the launcher does not understand",
        )
    })?;
    let mut releases: Vec<Update> = releases
        .into_iter()
        .filter(|release| !release.draft && !release.prerelease)
        .filter_map(|release| {
            let version = Version::parse(release.tag_name.strip_prefix('v')?)?;
            let package = file(&release.assets, |name| name.ends_with(".dmg"), test)?;
            let picture = file(&release.assets, |name| name == PICTURE, test)
                .filter(|picture| picture.size <= PICTURE_MAX);
            let notes = what_is_new(release.body.as_deref().unwrap_or_default());
            let news = News {
                version,
                notes,
                picture,
            };
            Some(Update { news, package })
        })
        .collect();
    releases.sort_by_key(|release| std::cmp::Reverse(release.news.version));
    let running = releases.iter().find(|r| r.news.version == current);
    let running = running.map(|release| release.news.clone());
    releases.retain(|release| release.news.version > current);
    if releases.len() > 1 {
        let all = releases.iter().map(|r| &r.news);
        releases[0].news.notes = all
            .map(|news| format!("# {}\n\n{}", news.version, news.notes))
            .collect::<Vec<_>>()
            .join("\n\n");
    }
    Ok(Found {
        update: releases.into_iter().next(),
        current: running,
    })
}

/// The first file with such a name, if it is the project's own and has a SHA-256.
fn file(assets: &[Asset], named: impl Fn(&str) -> bool, test: bool) -> Option<File> {
    let asset = assets.iter().find(|asset| named(&asset.name))?;
    let ours = [REPOSITORY, RENAMED].iter().any(|repository| {
        asset
            .browser_download_url
            .strip_prefix(repository)
            .is_some_and(|path| path.starts_with("/releases/download/"))
    });
    let sha256 = asset.digest.as_deref()?.strip_prefix("sha256:")?;
    let whole = sha256.len() == 64 && sha256.bytes().all(|b| b.is_ascii_hexdigit());
    ((ours || test) && whole).then(|| File {
        size: asset.size,
        url: asset.browser_download_url.clone(),
        sha256: sha256.to_ascii_lowercase(),
    })
}

/// A release's picture: the copy kept on the Mac or, without one, GitHub's, which is then kept.
/// The notes say the same in words, so an error is only logged.
pub fn picture(file: &File) -> Option<Picture> {
    // One at a time, so What's new opened while its picture is being kept waits for that copy.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    let kept = pictures().map(|dir| dir.join(format!("{}.png", file.sha256)));
    let checked = |png: Vec<u8>| {
        let aspect = (hex(&Sha256::digest(&png)) == file.sha256)
            .then(|| png_aspect(&png))
            .flatten()?;
        Some(Picture { png, aspect })
    };
    let copy = kept.as_ref().and_then(|path| fs::read(path).ok());
    if let Some(picture) = copy.and_then(checked) {
        return Some(picture);
    }
    let output = curl(feed().1)
        .args(["--max-time", "30", "--max-filesize"])
        .arg(PICTURE_MAX.to_string())
        .arg(&file.url)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        log::warn!("release picture: {}", text(&output.stderr));
        return None;
    }
    let picture = checked(output.stdout);
    match (&picture, kept) {
        (Some(picture), Some(path)) => {
            if let Err(e) = keep(&path, &picture.png) {
                log::warn!("release picture not kept: {e}");
            }
        }
        (None, _) => log::warn!("release picture: not the PNG GitHub published"),
        _ => {}
    }
    picture
}

/// Where the pictures are kept: macOS may empty it, and then they are downloaded again.
fn pictures() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(
        Path::new(&home)
            .join("Library/Caches")
            .join(IDENTIFIER)
            .join("whats-new"),
    )
}

/// Writes a picture whole or not at all.
fn keep(path: &Path, png: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let part = path.with_extension("part");
    fs::write(&part, png)?;
    fs::rename(&part, path)
}

/// Keeps the pictures of these releases, so What's new opens with them (#396), and drops the
/// other releases'.
pub fn keep_pictures(files: &[File]) {
    for file in files {
        picture(file);
    }
    let Some(entries) = pictures().and_then(|dir| fs::read_dir(dir).ok()) else {
        return;
    };
    for path in entries.filter_map(|entry| Some(entry.ok()?.path())) {
        let name = path.file_stem().and_then(|name| name.to_str());
        if !files.iter().any(|file| Some(file.sha256.as_str()) == name) {
            let _ = fs::remove_file(path);
        }
    }
}

/// Width over height, from the PNG's header; nothing for another format or an absurd size.
fn png_aspect(png: &[u8]) -> Option<f32> {
    let header = png.strip_prefix(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")?;
    let side = |at: usize| Some(u32::from_be_bytes(header.get(at..at + 4)?.try_into().ok()?));
    let (width, height) = (side(0)?, side(4)?);
    let sane = 1..=8192;
    (sane.contains(&width) && sane.contains(&height)).then(|| width as f32 / height as f32)
}

/// The "What is new" section of a release's text, without its title, the pictures and the issue
/// numbers after a heading, which say nothing to a player. A text without the section (0.1.0 has
/// another) gives nothing.
fn what_is_new(body: &str) -> String {
    let lines = body
        .lines()
        .skip_while(|line| !line.trim_end().eq_ignore_ascii_case("## What is new"))
        .skip(1)
        .take_while(|line| !line.starts_with("## "))
        .filter(|line| !line.trim_start().starts_with("!["))
        .map(|line| match line.rsplit_once(" (#") {
            Some((heading, issues))
                if line.starts_with('#')
                    && issues.ends_with(')')
                    && issues.chars().all(|c| "0123456789#, )".contains(c)) =>
            {
                heading
            }
            _ => line,
        });
    lines.collect::<Vec<_>>().join("\n").trim().to_string()
}

/// The `.app` this launcher runs from; `None` for one run from the repository.
pub fn installed_app() -> Option<PathBuf> {
    app_of(&std::env::current_exe().ok()?)
}

fn app_of(executable: &Path) -> Option<PathBuf> {
    let app = executable.ancestors().nth(3)?;
    let is_app = app.extension()? == "app" && executable.parent()? == app.join("Contents/MacOS");
    is_app.then(|| app.to_owned())
}

/// Downloads `update`, checks it and puts it in the place of `app`.
pub fn install(update: &Update, app: &Path, progress: impl Fn(Progress)) -> Result<(), String> {
    install_from(update, app, |dmg| {
        download(update, dmg, &progress)?;
        progress(Progress::Installing);
        Ok(())
    })
}

/// [`install`], with `fetch` putting the DMG where it is told.
fn install_from(
    update: &Update,
    app: &Path,
    fetch: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
    let staging = Staging::new(app)?;
    let dmg = staging.0.join("update.dmg");
    fetch(&dmg)?;
    if sha256(&dmg)? != update.package.sha256 {
        log::error!(
            "update {}: the SHA-256 differs from GitHub's",
            update.news.version
        );
        return Err(t(
            "o arquivo baixado não é o que o GitHub publicou; tente de novo",
            "the downloaded file is not the one GitHub published; try again",
        )
        .into());
    }
    let new = staging.unpack(&dmg)?;
    verify(&new, update.news.version)?;
    swap(&new, app, &staging.0.join("previous.app")).map_err(|e| not_replaced(&e))?;
    log::info!("updated to {}: {}", update.news.version, app.display());
    Ok(())
}

/// Where an update is prepared; removed, with what is left in it, when dropped.
struct Staging(PathBuf);

impl Staging {
    /// Creating it before the download tells at once whether the app can be replaced.
    fn new(app: &Path) -> Result<Staging, String> {
        let staging = Staging(app.with_file_name(STAGING));
        staging.clean();
        fs::create_dir(&staging.0).map_err(|e| not_replaced(&e))?;
        Ok(staging)
    }

    fn mount(&self) -> PathBuf {
        self.0.join("dmg")
    }

    /// Copies the app out of the DMG.
    fn unpack(&self, dmg: &Path) -> Result<PathBuf, String> {
        let new = self.0.join(APP);
        run(Command::new("/usr/bin/hdiutil")
            .args(["attach", "-quiet", "-nobrowse", "-readonly", "-noautoopen"])
            .arg("-mountpoint")
            .arg(self.mount())
            .arg(dmg))?;
        run(Command::new("/usr/bin/ditto")
            .arg(self.mount().join(APP))
            .arg(&new))?;
        self.detach();
        // A new date makes macOS read the icon and the version again.
        fs::File::open(&new)
            .and_then(|app| app.set_modified(SystemTime::now()))
            .map_err(|e| e.to_string())?;
        Ok(new)
    }

    fn detach(&self) {
        if self.mount().exists() {
            let detached = run(Command::new("/usr/bin/hdiutil")
                .args(["detach", "-quiet", "-force"])
                .arg(self.mount()));
            if let Err(error) = detached {
                log::warn!("update image not detached: {error}");
            }
        }
    }

    fn clean(&self) {
        self.detach();
        if let Err(error) = fs::remove_dir_all(&self.0)
            && error.kind() != io::ErrorKind::NotFound
        {
            log::warn!("{} not removed: {error}", self.0.display());
        }
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        self.clean();
    }
}

fn download(update: &Update, to: &Path, progress: &impl Fn(Progress)) -> Result<(), String> {
    // No limit for the whole download, only for one that stops: 30 s without a byte.
    let mut child = curl(feed().1)
        .args(["--speed-limit", "1", "--speed-time", "30", "--output"])
        .arg(to)
        .arg(&update.package.url)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        let done = fs::metadata(to).map_or(0, |file| file.len());
        progress(Progress::Downloading(
            (done as f32 / update.package.size.max(1) as f32).min(1.),
        ));
        std::thread::sleep(Duration::from_millis(100));
    };
    if !status.success() {
        log::warn!("update {}: curl ended with {status}", update.news.version);
        return Err(offline());
    }
    Ok(())
}

fn sha256(file: &Path) -> Result<String, String> {
    let mut hash = Sha256::new();
    let mut file = fs::File::open(file).map_err(|e| e.to_string())?;
    io::copy(&mut file, &mut hash).map_err(|e| e.to_string())?;
    Ok(hex(&hash.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The new app is this one, in the version the release promised, and arrived whole.
fn verify(app: &Path, version: Version) -> Result<(), String> {
    let plist = app.join("Contents/Info.plist");
    let value = |key: &str| {
        run(Command::new("/usr/bin/plutil")
            .args(["-extract", key, "raw", "-o", "-"])
            .arg(&plist))
    };
    let (identifier, short) = (
        value("CFBundleIdentifier")?,
        value("CFBundleShortVersionString")?,
    );
    if identifier != IDENTIFIER || short != version.to_string() {
        log::error!("update {version}: the package has {identifier} {short}");
        return Err(t(
            "o pacote desta versão não traz o app esperado",
            "this version's package does not hold the expected app",
        )
        .into());
    }
    run(Command::new("/usr/bin/codesign")
        .args(["--verify", "--deep", "--strict"])
        .arg(app))
    .map(|_| ())
}

/// `new` and `app` trade places in one step. On a disk that cannot do it, `app` goes to `previous`
/// first and comes back if the second move fails.
fn swap(new: &Path, app: &Path, previous: &Path) -> io::Result<()> {
    let c = |path: &Path| CString::new(path.as_os_str().as_bytes()).map_err(io::Error::other);
    let (from, to) = (c(new)?, c(app)?);
    // SAFETY: both are NUL-terminated paths that outlive the call, which only reads them.
    if unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_SWAP) } == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() != Some(libc::ENOTSUP) {
        return Err(error);
    }
    fs::rename(app, previous)?;
    fs::rename(new, app).inspect_err(|_| {
        if let Err(error) = fs::rename(previous, app) {
            log::error!("the previous app was not put back: {error}");
        }
    })
}

fn not_replaced(error: &io::Error) -> String {
    log::warn!("the app cannot be replaced: {error}");
    match error.kind() {
        io::ErrorKind::ReadOnlyFilesystem => t(
            "mova o Gran Turismo 4 para a pasta Aplicativos, abra-o de lá e tente de novo",
            "move Gran Turismo 4 to the Applications folder, open it from there and try again",
        )
        .into(),
        io::ErrorKind::PermissionDenied => t(
            "o macOS não deixou trocar o app; baixe a versão nova pelo GitHub",
            "macOS did not allow replacing the app; download the new version from GitHub",
        )
        .into(),
        _ => tr!(
            "não foi possível trocar o app: {error}",
            "the app could not be replaced: {error}"
        ),
    }
}

/// Runs a macOS tool: what it printed, or an error with what it complained about.
fn run(command: &mut Command) -> Result<String, String> {
    let tool = Path::new(command.get_program())
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let output = command
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("{tool}: {e}"))?;
    if output.status.success() {
        Ok(text(&output.stdout))
    } else {
        let error = format!("{tool}: {}", text(&output.stderr));
        log::error!("update: {error}");
        Err(error)
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA: &str = "086ce7f8b30d21e27e685456495fb07d23a20a18a014595bdbd9a4d4e77276e0";

    fn release(tag: &str, body: &str, digest: &str) -> serde_json::Value {
        serde_json::json!({
            "tag_name": tag, "draft": false, "prerelease": false, "body": body,
            "assets": [
                {"name": "whats-new.png", "size": 1, "digest": null, "browser_download_url": ""},
                {"name": "GT4.dmg", "size": 7, "digest": digest,
                 "browser_download_url": format!("{REPOSITORY}/releases/download/{tag}/GT4.dmg")},
            ],
        })
    }

    fn found(releases: &[serde_json::Value]) -> Found {
        let json = serde_json::to_vec(releases).unwrap();
        read(&json, Version(0, 5, 0), false).unwrap()
    }

    #[test]
    fn offers_the_newest_with_the_notes_of_all() {
        let digest = format!("sha256:{SHA}");
        let found = found(&[
            release("v0.6.0", "## What is new\nsix", &digest),
            release("v0.10.0", "## What is new\nten", &digest),
            release("v0.5.0", "## What is new\nfive", &digest),
        ]);
        let update = found.update.unwrap();
        assert_eq!(update.news.version, Version(0, 10, 0));
        assert_eq!(update.news.notes, "# 0.10.0\n\nten\n\n# 0.6.0\n\nsix");
        let current = found.current.unwrap();
        assert_eq!(
            (current.version, current.notes.as_str()),
            (Version(0, 5, 0), "five")
        );
        let package = &update.package;
        assert_eq!((package.size, package.sha256.as_str()), (7, SHA));
    }

    #[test]
    fn takes_a_release_from_after_the_rename() {
        let mut release = release("v0.6.0", "", &format!("sha256:{SHA}"));
        let url = format!("{RENAMED}/releases/download/v0.6.0/GT4.dmg");
        release["assets"][1]["browser_download_url"] = url.as_str().into();
        assert_eq!(found(&[release]).update.unwrap().package.url, url);
    }

    #[test]
    fn takes_the_picture_only_when_it_can_be_checked() {
        let digest = format!("sha256:{SHA}");
        let picture = |digest: &str, size: u64| {
            let mut release = release("v0.6.0", "", &format!("sha256:{SHA}"));
            release["assets"][0] = serde_json::json!({
                "name": PICTURE, "size": size, "digest": digest,
                "browser_download_url": format!("{REPOSITORY}/releases/download/v0.6.0/{PICTURE}"),
            });
            found(&[release]).update.unwrap().news.picture
        };
        assert_eq!(picture(&digest, 9).unwrap().size, 9);
        assert_eq!(picture("", 9), None);
        assert_eq!(picture(&digest, PICTURE_MAX + 1), None);
    }

    #[test]
    fn reads_the_shape_of_a_png() {
        let png = |width: u32, height: u32| {
            let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
            png.extend(width.to_be_bytes());
            png.extend(height.to_be_bytes());
            png
        };
        assert_eq!(png_aspect(&png(3200, 1800)), Some(16. / 9.));
        assert_eq!(png_aspect(&png(0, 1800)), None);
        assert_eq!(png_aspect(&png(3200, 1 << 20)), None);
        assert_eq!(png_aspect(&png(3200, 1800)[..20]), None);
        assert_eq!(png_aspect(b"<html>"), None);
    }

    #[test]
    fn ignores_what_cannot_be_installed() {
        let digest = format!("sha256:{SHA}");
        let with = |key: &str, value: serde_json::Value| {
            let mut release = release("v0.6.0", "", &digest);
            release[key] = value;
            release
        };
        let elsewhere = {
            let mut release = release("v0.6.0", "", &digest);
            release["assets"][1]["browser_download_url"] = "https://example.com/GT4.dmg".into();
            release
        };
        for refused in [
            release("v0.5.0", "", &digest),
            release("v0.4.9", "", &digest),
            release("nightly", "", &digest),
            release("v0.6.0", "", "sha256:12"),
            release("v0.6.0", "", "md5:12"),
            with("draft", true.into()),
            with("prerelease", true.into()),
            with("assets", serde_json::json!([])),
            elsewhere,
        ] {
            let update = found(std::slice::from_ref(&refused)).update;
            assert_eq!(update, None, "{refused}");
        }
        assert_eq!(found(&[]), Found::default());
        assert!(read(b"<html>", Version(0, 5, 0), false).is_err());
    }

    #[test]
    fn keeps_only_what_is_new() {
        let body = "![x](y)\n\nThe fifth release.\n\n## What is new\n\n### HDR (#330)\n\nBright (5x).\n\n\
                    ### Fixes (#1, #2)\n\n- One (#315).\n\n## Updating from 0.4.0\n\nReplace the app.";
        assert_eq!(
            what_is_new(&body.replace('\n', "\r\n")),
            "### HDR\n\nBright (5x).\n\n### Fixes\n\n- One (#315)."
        );
        assert_eq!(what_is_new("## What is in it\n\nAll."), "");
    }

    #[test]
    fn finds_the_app_around_the_executable() {
        let app = Path::new("/Applications/Gran Turismo 4.app");
        assert_eq!(
            app_of(&app.join("Contents/MacOS/gt4-launcher")).as_deref(),
            Some(app)
        );
        assert_eq!(app_of(Path::new("/x/target/debug/gt4-launcher")), None);
    }

    /// A signed app with `version`, whose launcher holds `content`.
    fn write_app(app: &Path, version: &str, content: &str) {
        fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        fs::write(app.join("Contents/MacOS/gt4-launcher"), content).unwrap();
        fs::write(
            app.join("Contents/Info.plist"),
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict>\
                 <key>CFBundleIdentifier</key><string>{IDENTIFIER}</string>\
                 <key>CFBundleExecutable</key><string>gt4-launcher</string>\
                 <key>CFBundlePackageType</key><string>APPL</string>\
                 <key>CFBundleShortVersionString</key><string>{version}</string></dict></plist>"
            ),
        )
        .unwrap();
        run(Command::new("/usr/bin/codesign")
            .args(["--force", "--sign", "-"])
            .arg(app))
        .unwrap();
    }

    /// The whole way with a real DMG: the good one takes the app's place, and each bad one leaves
    /// the installed app, with nothing beside it.
    #[test]
    fn replaces_the_app_only_with_a_whole_package() {
        let dir = std::env::temp_dir().join(format!("gt4-update-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let (image, home) = (dir.join("image"), dir.join("home"));
        fs::create_dir_all(&home).unwrap();
        let app = home.join("Renamed by the player.app");
        write_app(&app, "0.5.0", "old");
        write_app(&image.join(APP), "0.6.0", "new");
        let dmg = dir.join("GT4.dmg");
        run(Command::new("/usr/bin/hdiutil")
            .args(["create", "-quiet", "-srcfolder"])
            .arg(&image)
            .args(["-format", "UDZO"])
            .arg(&dmg))
        .unwrap();
        let content = || fs::read_to_string(app.join("Contents/MacOS/gt4-launcher")).unwrap();
        let alone = || fs::read_dir(&home).unwrap().count() == 1;

        let good = sha256(&dmg).unwrap();
        let install = |sha256: &str, version: Version| {
            let update = Update {
                news: News {
                    version,
                    notes: String::new(),
                    picture: None,
                },
                package: File {
                    size: 0,
                    url: String::new(),
                    sha256: sha256.into(),
                },
            };
            install_from(&update, &app, |to| {
                fs::copy(&dmg, to).map(|_| ()).map_err(|e| e.to_string())
            })
        };
        assert!(install(SHA, Version(0, 6, 0)).is_err());
        assert!(install(&good, Version(0, 7, 0)).is_err());
        assert_eq!((content().as_str(), alone()), ("old", true));
        install(&good, Version(0, 6, 0)).unwrap();
        assert_eq!((content().as_str(), alone()), ("new", true));
        fs::remove_dir_all(&dir).unwrap();
    }
}
