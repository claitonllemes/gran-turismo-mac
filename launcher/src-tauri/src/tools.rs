//! O que a preparação precisa no Mac: as Xcode Command Line Tools (clang).
//! Sem o kit do app, no modo repositório, também o CMake e o Ninja do
//! Homebrew para compilar o kit.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::Serialize;

/// Onde o Homebrew instala, em Apple Silicon e em Intel.
const BREW: [&str; 2] = ["/opt/homebrew", "/usr/local"];

#[derive(Clone, Debug, Serialize)]
pub struct Tools {
    pub clt: bool,
    /// `None` quando não é preciso (com o kit do app).
    pub cmake: Option<bool>,
    pub ninja: Option<bool>,
    /// Comando do Homebrew para o que falta, ou vazio.
    pub brew_command: String,
}

impl Tools {
    pub fn ready(&self) -> bool {
        self.clt && self.cmake != Some(false) && self.ninja != Some(false)
    }
}

/// Um app aberto pelo Finder herda só `/usr/bin:/bin:/usr/sbin:/sbin`; no
/// modo repositório o `prep` chama `cmake` e `ninja` pelo nome.
pub fn fix_path() {
    let current = std::env::var("PATH").unwrap_or_default();
    let mut parts: Vec<String> = current.split(':').map(String::from).collect();
    for prefix in BREW.iter().rev() {
        let bin = format!("{prefix}/bin");
        if !parts.contains(&bin) {
            parts.insert(0, bin);
        }
    }
    // SAFETY: chamado no início do `main`, antes de qualquer outra thread.
    unsafe { std::env::set_var("PATH", parts.join(":")) };
}

/// `source`: modo repositório, que compila o kit com CMake e Ninja.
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

/// Abre o instalador das Command Line Tools do macOS.
pub fn install_clt() -> std::io::Result<()> {
    Command::new("xcode-select").arg("--install").spawn()?;
    Ok(())
}

/// Sem chamar `xcrun` nem `clang` de `/usr/bin`: sem as ferramentas, eles
/// abrem o instalador sozinhos.
fn has_clang() -> bool {
    let Ok(output) = Command::new("xcode-select")
        .arg("-p")
        .stderr(Stdio::null())
        .output()
    else {
        return false;
    };
    let developer = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
    output.status.success()
        && [
            "usr/bin/clang",
            "Toolchains/XcodeDefault.xctoolchain/usr/bin/clang",
        ]
        .iter()
        .any(|clang| developer.join(clang).is_file())
}

fn which(name: &str) -> Option<PathBuf> {
    std::env::var("PATH")
        .ok()?
        .split(':')
        .map(|dir| Path::new(dir).join(name))
        .find(|path| path.is_file())
}
