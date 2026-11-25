//! Which build of the engine something came from: the commit count of the
//! repository (the same number the app's `CFBundleVersion` carries), the short
//! commit hash and whether the working tree had uncommitted changes.
//!
//! The kit keeps it in its `build` file and the preparation stamp records it, so
//! the launcher can say which build it is and which build the game was
//! prepared with. A repository engine reads it from git when asked.

use std::path::Path;
use std::process::Command;

use crate::i18n::t;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Build {
    /// `git rev-list --count HEAD`.
    pub number: u32,
    /// Short commit hash.
    pub commit: String,
    /// The working tree had changes not in `commit`.
    pub dirty: bool,
}

impl Build {
    /// The build of the git repository at `source`; `None` without git, or when
    /// `source` is not the top of a repository.
    pub fn of_repo(source: &Path) -> Option<Build> {
        let top = git(source, &["rev-parse", "--show-toplevel"])?;
        if std::fs::canonicalize(&top).ok()? != std::fs::canonicalize(source).ok()? {
            return None;
        }
        Some(Build {
            number: git(source, &["rev-list", "--count", "HEAD"])?
                .parse()
                .ok()?,
            commit: git(source, &["rev-parse", "--short", "HEAD"])?,
            dirty: !git(source, &["status", "--porcelain"])?.is_empty(),
        })
    }

    /// `161 a26871a` or `161 a26871a dirty`.
    pub fn parse(text: &str) -> Option<Build> {
        let mut words = text.split_whitespace();
        let number = words.next()?.parse().ok()?;
        let commit = words.next()?.to_string();
        let dirty = match words.next() {
            None => false,
            Some("dirty") => true,
            Some(_) => return None,
        };
        Some(Build {
            number,
            commit,
            dirty,
        })
    }

    pub fn to_text(&self) -> String {
        format!(
            "{} {}{}",
            self.number,
            self.commit,
            if self.dirty { " dirty" } else { "" }
        )
    }

    /// `build 161 (a26871a)`, with the local changes when there were any.
    pub fn label(&self) -> String {
        if self.dirty {
            crate::tr!(
                "build {} ({} + alterações locais)",
                "build {} ({} + local changes)",
                self.number,
                self.commit
            )
        } else {
            format!("build {} ({})", self.number, self.commit)
        }
    }

    /// `161`, `161+` with local changes: short enough for the sidebar.
    pub fn short(&self) -> String {
        format!("{}{}", self.number, if self.dirty { "+" } else { "" })
    }
}

/// `build 161 (a26871a)` or "unknown build".
pub fn label(build: Option<&Build>) -> String {
    build.map_or_else(
        || t("build desconhecido", "unknown build").into(),
        Build::label,
    )
}

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
}
