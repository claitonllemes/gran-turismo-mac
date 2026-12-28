//! What the preparation needs on the Mac: the Xcode Command Line Tools (clang).
//! Without the app's kit, in repository mode, also Homebrew's CMake and Ninja
//! to build the kit.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Where Homebrew installs, on Apple Silicon and on Intel.
const BREW: [&str; 2] = ["/opt/homebrew", "/usr/local"];

#[derive(Clone, Debug)]
pub struct Tools {
    pub clt: bool,
    /// `None` when not needed (with the app's kit).
    pub cmake: Option<bool>,
    pub ninja: Option<bool>,
    /// Homebrew command for what is missing, or empty.
    pub brew_command: String,
}

impl Tools {
    pub fn ready(&self) -> bool {
        self.clt && self.cmake != Some(false) && self.ninja != Some(false)
    }
}

/// An app opened from Finder inherits only `/usr/bin:/bin:/usr/sbin:/sbin`; in
/// repository mode `prep` calls `cmake` and `ninja` by name.
pub fn fix_path() {
    let current = std::env::var("PATH").unwrap_or_default();
    let mut parts: Vec<String> = current.split(':').map(String::from).collect();
    for prefix in BREW.iter().rev() {
        let bin = format!("{prefix}/bin");
        if !parts.contains(&bin) {
            parts.insert(0, bin);
        }
    }
    // SAFETY: called at the start of `main`, before any other thread.
    unsafe { std::env::set_var("PATH", parts.join(":")) };
}

/// `source`: repository mode, which builds the kit with CMake and Ninja.
pub fn check(source: bool) -> Tools {
    let clt = has_clang();
    let cmake = source.then(|| which("cmake").is_some());
    let ninja = source.then(|| which("ninja").is_some());
    let missing: Vec<&str> = [("cmake", cmake), ("ninja", ninja)]
        .iter()
        .filter(|(_, ok)| *ok == Some(false))
        .map(|(name, _)| *name)
        .collect();
    Tools {
        clt,
        cmake,
        ninja,
        brew_command: if missing.is_empty() {
            String::new()
        } else {
            format!("brew install {}", missing.join(" "))
        },
    }
}

/// Opens the macOS Command Line Tools installer.
pub fn install_clt() -> std::io::Result<()> {
    Command::new("xcode-select").arg("--install").spawn()?;
    Ok(())
}

/// Without calling `xcrun` or `clang` from `/usr/bin`: without the tools, they
/// open the installer by themselves.
fn has_clang() -> bool {
    clang().is_some()
}

/// The selected developer folder and its clang.
fn clang() -> Option<(PathBuf, PathBuf)> {
    let developer = PathBuf::from(output(Command::new("xcode-select").arg("-p"))?);
    let clang = [
        "usr/bin/clang",
        "Toolchains/XcodeDefault.xctoolchain/usr/bin/clang",
    ]
    .iter()
    .map(|clang| developer.join(clang))
    .find(|clang| clang.is_file())?;
    Some((developer, clang))
}

/// What builds the game, for a problem report: clang's version, the macOS SDK's, which can be older than the
/// system (#399), and the folder, which tells Xcode from the Command Line Tools.
pub fn compiler() -> String {
    let Some((developer, clang)) = clang() else {
        return "missing".into();
    };
    let version = output(Command::new(clang).arg("--version"));
    // With the tools installed `xcrun` does not open the installer.
    let sdk = output(Command::new("xcrun").args(["--sdk", "macosx", "--show-sdk-version"]));
    format!(
        "{}, macOS SDK {}, {}",
        version
            .as_deref()
            .and_then(|text| text.lines().next())
            .unwrap_or("clang ?"),
        sdk.as_deref().unwrap_or("?"),
        developer.display()
    )
}

/// A command's output, when it worked and said something.
fn output(command: &mut Command) -> Option<String> {
    let output = command.stderr(Stdio::null()).output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (output.status.success() && !text.is_empty()).then_some(text)
}

fn which(name: &str) -> Option<PathBuf> {
    std::env::var("PATH")
        .ok()?
        .split(':')
        .map(|dir| Path::new(dir).join(name))
        .find(|path| path.is_file())
}
