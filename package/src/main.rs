//! Builds Gran Turismo 4.app and the DMG in build/package/: compiles the GPUI
//! launcher and assembles the bundle (Info.plist, icon, kit) itself.
//!
//! The app carries the engine kit in Contents/Resources/kit: recompilers,
//! Ninja, runtime, runner and SDL2. On the player's Mac, preparing
//! the game only needs the Xcode Command Line Tools. The version comes from the
//! launcher's `Cargo.toml` and the build number from the commit count.
//!
//! Usage: `cargo run --release --manifest-path package/Cargo.toml`

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

const APP_NAME: &str = "Gran Turismo 4";
const EXECUTABLE: &str = "gt4-launcher";
const IDENTIFIER: &str = "com.github.claitonllemes.gt4";
const MINIMUM_SYSTEM: &str = "14.0";
/// The launcher speaks these two; macOS picks one for the system dialogs
/// (save, open) from the user's language list, as the launcher does.
const LOCALIZATIONS: [&str; 2] = ["en", "pt"];
const COPYRIGHT: &str =
    "MIT. Gran Turismo e PlayStation são marcas da Sony Interactive Entertainment.";

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("package: {message}");
            ExitCode::FAILURE
        }
    }
}

type Result<T> = std::result::Result<T, String>;

fn run() -> Result<()> {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let repo = fs::canonicalize(&repo).map_err(|e| format!("{}: {e}", repo.display()))?;
    let out = repo.join("build/package");

    println!("== engine kit");
    exec(
        Command::new("cargo")
            .args(["run", "--release", "--quiet", "--manifest-path"])
            .arg(repo.join("prep/Cargo.toml"))
            .args(["--", "kit"])
            .arg(&out)
            .current_dir(&repo),
    )?;
    // ld only gives the binaries a "linker-signed" signature; the app needs
    // real ad hoc signatures, which the bundle seal checks.
    let mut binaries: Vec<PathBuf> = fs::read_dir(out.join("kit/bin"))
        .map_err(|e| format!("kit/bin: {e}"))?
        .map(|entry| entry.map(|e| e.path()))
        .collect::<std::io::Result<_>>()
        .map_err(|e| format!("kit/bin: {e}"))?;
    binaries.sort();
    exec(
        Command::new("codesign")
            .args(["--force", "--sign", "-"])
            .args(&binaries),
    )?;

    println!("== launcher");
    let launcher = repo.join("launcher");
    exec(
        Command::new("cargo")
            .args(["build", "--release", "--manifest-path"])
            .arg(launcher.join("Cargo.toml"))
            // The same minimum as LSMinimumSystemVersion.
            .env("MACOSX_DEPLOYMENT_TARGET", MINIMUM_SYSTEM)
            .current_dir(&repo),
    )?;

    println!("== app");
    let version = cargo_version(&launcher.join("Cargo.toml"))?;
    let build = output(
        Command::new("git")
            .args(["rev-list", "--count", "HEAD"])
            .current_dir(&repo),
    )?;
    let app = out.join(format!("{APP_NAME}.app"));
    remove(&app)?;
    let contents = app.join("Contents");
    let macos = contents.join("MacOS");
    let resources = contents.join("Resources");
    for dir in [&macos, &resources] {
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let binary = launcher.join(format!("target/release/{EXECUTABLE}"));
    fs::copy(&binary, macos.join(EXECUTABLE)).map_err(|e| format!("{}: {e}", binary.display()))?;
    let plist = contents.join("Info.plist");
    fs::write(&plist, info_plist(&version, &build))
        .map_err(|e| format!("{}: {e}", plist.display()))?;
    icns(
        &launcher.join("icon.png"),
        &resources.join("icon.icns"),
        &out,
    )?;
    // macOS finds the app's languages by its .lproj folders; an empty folder
    // does not survive every copy, so each carries the app name.
    for lang in LOCALIZATIONS {
        let lproj = resources.join(format!("{lang}.lproj"));
        fs::create_dir_all(&lproj).map_err(|e| format!("{}: {e}", lproj.display()))?;
        let strings = lproj.join("InfoPlist.strings");
        fs::write(&strings, format!("CFBundleDisplayName = \"{APP_NAME}\";\n"))
            .map_err(|e| format!("{}: {e}", strings.display()))?;
    }
    exec(
        Command::new("ditto")
            .arg(out.join("kit"))
            .arg(resources.join("kit")),
    )?;
    // Finder drops these into a folder it has opened; they do not belong in the app.
    exec(
        Command::new("find")
            .arg(resources.join("kit"))
            .args(["-name", ".DS_Store", "-delete"]),
    )?;
    // The kit binaries are already signed; this signs the launcher and seals
    // the bundle (Info.plist and Resources).
    exec(
        Command::new("codesign")
            .args([
                "--force",
                "--options",
                "runtime",
                "--identifier",
                IDENTIFIER,
                "--sign",
                "-",
            ])
            .arg(&app),
    )?;
    exec(
        Command::new("codesign")
            .args(["--verify", "--deep", "--strict"])
            .arg(&app),
    )?;

    println!("== DMG");
    let stage = out.join("dmg");
    remove(&stage)?;
    fs::create_dir_all(&stage).map_err(|e| format!("{}: {e}", stage.display()))?;
    exec(
        Command::new("ditto")
            .arg(&app)
            .arg(stage.join(format!("{APP_NAME}.app"))),
    )?;
    symlink("/Applications", stage.join("Applications"))
        .map_err(|e| format!("Applications: {e}"))?;
    let dmg = out.join(format!("{APP_NAME} {version}.dmg"));
    if dmg.exists() {
        fs::remove_file(&dmg).map_err(|e| format!("{}: {e}", dmg.display()))?;
    }
    exec(
        Command::new("hdiutil")
            .args(["create", "-quiet", "-volname", APP_NAME, "-srcfolder"])
            .arg(&stage)
            .args(["-format", "UDZO"])
            .arg(&dmg),
    )?;
    remove(&stage)?;

    let size = fs::metadata(&dmg)
        .map_err(|e| format!("{}: {e}", dmg.display()))?
        .len();
    println!();
    println!("Done: {}", app.display());
    println!("      {} ({})", dmg.display(), human(size));
    Ok(())
}

/// The app version: `version` in the `[package]` section of the launcher's
/// `Cargo.toml`.
fn cargo_version(path: &Path) -> Result<String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut section = "";
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            section = line;
            continue;
        }
        if section != "[package]" {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() == "version" {
            let value = value.trim();
            if let Some(version) = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
                return Ok(version.to_owned());
            }
        }
    }
    Err(format!("{}: no version in [package]", path.display()))
}

fn info_plist(version: &str, build: &str) -> String {
    let entries = [
        ("CFBundleDevelopmentRegion", "en"),
        ("CFBundleDisplayName", APP_NAME),
        ("CFBundleExecutable", EXECUTABLE),
        ("CFBundleIconFile", "icon"),
        ("CFBundleIdentifier", IDENTIFIER),
        ("CFBundleInfoDictionaryVersion", "6.0"),
        ("CFBundleName", APP_NAME),
        ("CFBundlePackageType", "APPL"),
        ("CFBundleShortVersionString", version),
        ("CFBundleVersion", build),
        (
            "LSApplicationCategoryType",
            "public.app-category.racing-games",
        ),
        ("LSMinimumSystemVersion", MINIMUM_SYSTEM),
        ("NSHumanReadableCopyright", COPYRIGHT),
    ];
    let mut plist = String::from(concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
        "<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" ",
        "\"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n",
        "<plist version=\"1.0\">\n<dict>\n",
    ));
    for (key, value) in entries {
        plist += &format!(
            "\t<key>{key}</key>\n\t<string>{}</string>\n",
            xml_escape(value)
        );
    }
    plist += "\t<key>CFBundleLocalizations</key>\n\t<array>\n";
    for lang in LOCALIZATIONS {
        plist += &format!("\t\t<string>{lang}</string>\n");
    }
    plist += "\t</array>\n";
    plist += "\t<key>NSHighResolutionCapable</key>\n\t<true/>\n</dict>\n</plist>\n";
    plist
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The `.icns` from the PNG, with `sips` and `iconutil`. Sizes larger than the
/// PNG are left out: macOS scales down the largest one present.
fn icns(png: &Path, icns: &Path, work: &Path) -> Result<()> {
    let side = output(Command::new("sips").args(["-g", "pixelWidth"]).arg(png))?;
    let side: u32 = side
        .lines()
        .find_map(|line| line.trim().strip_prefix("pixelWidth: "))
        .and_then(|width| width.parse().ok())
        .ok_or_else(|| format!("{}: no pixelWidth", png.display()))?;
    let iconset = work.join("icon.iconset");
    remove(&iconset)?;
    fs::create_dir_all(&iconset).map_err(|e| format!("{}: {e}", iconset.display()))?;
    for size in [16, 32, 128, 256, 512] {
        for (scale, suffix) in [(1, ""), (2, "@2x")] {
            let pixels = size * scale;
            if pixels > side {
                continue;
            }
            exec(
                Command::new("sips")
                    .args([
                        "--resampleHeightWidth",
                        &pixels.to_string(),
                        &pixels.to_string(),
                    ])
                    .arg(png)
                    .arg("--out")
                    .arg(iconset.join(format!("icon_{size}x{size}{suffix}.png")))
                    .stdout(Stdio::null()),
            )?;
        }
    }
    exec(
        Command::new("iconutil")
            .args(["--convert", "icns", "--output"])
            .arg(icns)
            .arg(&iconset),
    )?;
    remove(&iconset)
}

fn remove(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(_) => return Ok(()),
    }
    .map_err(|e| format!("{}: {e}", path.display()))
}

/// Size in the style of `du -h`: 123M, 4.5K.
fn human(bytes: u64) -> String {
    let mut value = bytes as f64;
    for unit in ["B", "K", "M", "G"] {
        if value < 1024.0 || unit == "G" {
            return if value >= 10.0 || unit == "B" {
                format!("{value:.0}{unit}")
            } else {
                format!("{value:.1}{unit}")
            };
        }
        value /= 1024.0;
    }
    unreachable!()
}

fn name(command: &Command) -> String {
    command.get_program().to_string_lossy().into_owned()
}

fn exec(command: &mut Command) -> Result<()> {
    let status = command
        .status()
        .map_err(|e| format!("{}: {e}", name(command)))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{} exited with {status}", name(command)))
    }
}

fn output(command: &mut Command) -> Result<String> {
    let result = command
        .output()
        .map_err(|e| format!("{}: {e}", name(command)))?;
    if !result.status.success() {
        return Err(format!("{} exited with {}", name(command), result.status));
    }
    Ok(String::from_utf8_lossy(&result.stdout).trim().to_owned())
}
