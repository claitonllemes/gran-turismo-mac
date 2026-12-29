//! Preparation stamp (`prep.stamp`): what was used to generate
//! `gt4-run`. The launcher compares it with the current state to know whether it needs to
//! prepare again, for example when the recompiler or the runtime changed.
//!
//! The file has one key per line:
//!
//! ```text
//! format=2
//! prep=0.1.0
//! sources=9f2c4e1a7b3d5f60
//! iso=/Users/me/Games/Gran Turismo 4.iso
//! serial=SCUS-97328
//! vu_programs=82
//! build=161 a26871a
//! explored=5d0c7be21f94a386
//! ```

use std::fs;
use std::path::{Path, PathBuf};

use crate::Result;
use crate::i18n::t;
use crate::kit::Engine;
use crate::version::Build;

/// Goes up when what the pipeline generates changes without the engine sources changing.
/// 2: the game started being built with the kit, not by CMake.
pub const FORMAT: u32 = 2;

/// What goes into `gt4-run`, relative to the repository root.
pub const SOURCES: [&str; 6] = [
    "CMakeLists.txt",
    "recomp",
    "runtime",
    "runner",
    "gt4",
    "badges/earned",
];

pub const FILE: &str = "prep.stamp";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub format: u32,
    pub prep: String,
    /// The engine: hash of the repository sources or the kit's `id`, which is the hash
    /// of the sources it came from.
    pub sources: String,
    /// Canonical path of the prepared ISO.
    pub iso: PathBuf,
    pub serial: String,
    /// VU1 microprograms recorded in `vu1/` that went into the build. The
    /// ones the game records later are the ones the quick preparation translates.
    /// `None` in stamps from before this field.
    pub vu_programs: Option<usize>,
    /// The engine's build (`version::Build`), to show which build the game was
    /// prepared with. `None` when unknown or in stamps from before this field.
    pub build: Option<Build>,
    /// What the last finished exploration explored (`pipeline`'s `exploration_key`), when it found
    /// no new function: the next preparation skips the exploration while it is the same (#401).
    pub explored: Option<String>,
}

impl Stamp {
    /// The stamp a preparation done now would write.
    pub fn current(engine: &Engine, iso: &Path, serial: &str) -> Result<Stamp> {
        Ok(Stamp {
            format: FORMAT,
            prep: env!("CARGO_PKG_VERSION").to_string(),
            sources: engine.id()?,
            iso: fs::canonicalize(iso)?,
            serial: serial.to_string(),
            vu_programs: None,
            build: engine.build(),
            explored: None,
        })
    }

    pub fn parse(text: &str) -> Option<Stamp> {
        let mut format = None;
        let mut prep = None;
        let mut sources = None;
        let mut iso = None;
        let mut serial = None;
        let mut vu_programs = None;
        let mut build = None;
        let mut explored = None;
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            match key {
                "format" => format = value.parse().ok(),
                "prep" => prep = Some(value.to_string()),
                "sources" => sources = Some(value.to_string()),
                "iso" => iso = Some(PathBuf::from(value)),
                "serial" => serial = Some(value.to_string()),
                "vu_programs" => vu_programs = value.parse().ok(),
                "build" => build = Build::parse(value),
                "explored" => explored = Some(value.to_string()),
                _ => {}
            }
        }
        Some(Stamp {
            format: format?,
            prep: prep?,
            sources: sources?,
            iso: iso?,
            serial: serial?,
            vu_programs,
            build,
            explored,
        })
    }

    pub fn to_text(&self) -> String {
        let mut text = format!(
            "format={}\nprep={}\nsources={}\niso={}\nserial={}\n",
            self.format,
            self.prep,
            self.sources,
            self.iso.display(),
            self.serial
        );
        if let Some(count) = self.vu_programs {
            text.push_str(&format!("vu_programs={count}\n"));
        }
        if let Some(build) = &self.build {
            text.push_str(&format!("build={}\n", build.to_text()));
        }
        if let Some(explored) = &self.explored {
            text.push_str(&format!("explored={explored}\n"));
        }
        text
    }

    /// `None` if the folder has no stamp or it cannot be read.
    pub fn read(root: &Path) -> Option<Stamp> {
        Stamp::parse(&fs::read_to_string(root.join(FILE)).ok()?)
    }

    pub fn write(&self, root: &Path) -> Result<()> {
        let partial = root.join(format!("{FILE}.partial"));
        fs::write(&partial, self.to_text())?;
        fs::rename(&partial, root.join(FILE))?;
        Ok(())
    }

    /// Deletes the stamp: a half-done preparation does not count as ready.
    pub fn remove(root: &Path) -> Result<()> {
        match fs::remove_file(root.join(FILE)) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }
}

/// Whether the output folder is ready to play with this ISO.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Freshness {
    Ready,
    /// Nothing prepared yet.
    NotPrepared,
    /// The preparation did not finish or `gt4-run` disappeared.
    Incomplete,
    /// Prepared by a `prep` version without a stamp.
    NoStamp,
    /// The recompiler, the runtime or the runner changed.
    SourcesChanged,
    /// `prep` changed what it generates.
    PrepChanged,
    /// Prepared with another ISO.
    OtherDisc {
        prepared: PathBuf,
    },
}

impl Freshness {
    /// Why to prepare again; `None` when ready.
    pub fn reason(&self) -> Option<String> {
        Some(match self {
            Freshness::Ready => return None,
            Freshness::NotPrepared => t(
                "o jogo ainda não foi instalado",
                "the game is not installed yet",
            )
            .into(),
            Freshness::Incomplete => t(
                "a última instalação não terminou",
                "the last installation did not finish",
            )
            .into(),
            Freshness::NoStamp => t(
                "a instalação é de uma versão anterior do prep",
                "the installation is from an older prep",
            )
            .into(),
            Freshness::SourcesChanged => t(
                "o recompilador ou o runtime mudaram",
                "the recompiler or the runtime changed",
            )
            .into(),
            Freshness::PrepChanged => t("o prep mudou", "prep changed").into(),
            Freshness::OtherDisc { prepared } => {
                crate::tr!(
                    "a instalação é de outro ISO: {}",
                    "the installation is from another ISO: {}",
                    prepared.display()
                )
            }
        })
    }
}

/// Compares the output folder `root` with the engine and the ISO.
pub fn check(root: &Path, engine: &Engine, iso: &Path) -> Result<Freshness> {
    let runner = root.join("build").join(crate::kit::RUNNER);
    let Some(stamp) = Stamp::read(root) else {
        return Ok(if runner.is_file() {
            Freshness::NoStamp
        } else if root.join("core.elf").is_file() {
            Freshness::Incomplete
        } else {
            Freshness::NotPrepared
        });
    };
    if !runner.is_file() {
        return Ok(Freshness::Incomplete);
    }
    if stamp.iso != fs::canonicalize(iso)? {
        return Ok(Freshness::OtherDisc {
            prepared: stamp.iso,
        });
    }
    if stamp.format != FORMAT || stamp.prep != env!("CARGO_PKG_VERSION") {
        return Ok(Freshness::PrepChanged);
    }
    if stamp.sources != engine.id()? {
        return Ok(Freshness::SourcesChanged);
    }
    Ok(Freshness::Ready)
}

/// 64-bit FNV-1a over the path and contents of each file in [`SOURCES`],
/// in order. Stable across Rust versions, unlike `DefaultHasher`.
pub fn sources_hash(source: &Path) -> Result<String> {
    let mut files = Vec::new();
    for entry in SOURCES {
        collect(source, Path::new(entry), &mut files)?;
    }
    files.sort();
    let mut hash = Fnv::new();
    for file in &files {
        let data = fs::read(source.join(file))?;
        hash.write(file.to_string_lossy().as_bytes());
        hash.write(&[0]);
        hash.write(&(data.len() as u64).to_le_bytes());
        hash.write(&data);
    }
    Ok(format!("{:016x}", hash.0))
}

fn collect(source: &Path, relative: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
    let path = source.join(relative);
    if path.is_file() {
        files.push(relative.to_path_buf());
        return Ok(());
    }
    for entry in fs::read_dir(&path)? {
        let entry = entry?;
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        collect(source, &relative.join(entry.file_name()), files)?;
    }
    Ok(())
}

struct Fnv(u64);

impl Fnv {
    fn new() -> Fnv {
        Fnv(0xcbf2_9ce4_8422_2325)
    }

    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 ^= byte as u64;
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
}
