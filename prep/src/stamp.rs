//! Carimbo da preparação (`prep.stamp`): o que foi usado para gerar o
//! `gt4-run`. O launcher compara com o estado atual para saber se precisa
//! preparar de novo, por exemplo quando o recompilador ou o runtime mudaram.
//!
//! O arquivo tem uma chave por linha:
//!
//! ```text
//! format=2
//! prep=0.1.0
//! sources=9f2c4e1a7b3d5f60
//! iso=/Users/eu/Jogos/Gran Turismo 4.iso
//! serial=SCUS-97328
//! vu_programs=82
//! ```

use std::fs;
use std::path::{Path, PathBuf};

use crate::Result;
use crate::i18n::t;
use crate::kit::Engine;

/// Sobe quando o que o pipeline gera muda sem mudar as fontes do motor.
/// 2: o jogo passou a ser compilado com o kit, não pelo CMake.
pub const FORMAT: u32 = 2;

/// O que entra no `gt4-run`, relativo à raiz do repositório.
pub const SOURCES: [&str; 6] = [
    "CMakeLists.txt",
    "cmake",
    "recomp",
    "runtime",
    "runner",
    "gt4",
];

pub const FILE: &str = "prep.stamp";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub format: u32,
    pub prep: String,
    /// O motor: hash das fontes do repositório ou `id` do kit, que é o hash
    /// das fontes de onde ele saiu.
    pub sources: String,
    /// Caminho canônico do ISO preparado.
    pub iso: PathBuf,
    pub serial: String,
    /// Microprogramas da VU1 gravados em `vu1/` que entraram no build. Os
    /// que o jogo gravar depois são os que a preparação rápida traduz.
    /// `None` nos carimbos de antes deste campo.
    pub vu_programs: Option<usize>,
}

impl Stamp {
    /// O carimbo que uma preparação feita agora gravaria.
    pub fn current(engine: &Engine, iso: &Path, serial: &str) -> Result<Stamp> {
        Ok(Stamp {
            format: FORMAT,
            prep: env!("CARGO_PKG_VERSION").to_string(),
            sources: engine.id()?,
            iso: fs::canonicalize(iso)?,
            serial: serial.to_string(),
            vu_programs: None,
        })
    }

    pub fn parse(text: &str) -> Option<Stamp> {
        let mut format = None;
        let mut prep = None;
        let mut sources = None;
        let mut iso = None;
        let mut serial = None;
        let mut vu_programs = None;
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
        text
    }

    /// `None` se a pasta não tem carimbo ou ele não se lê.
    pub fn read(root: &Path) -> Option<Stamp> {
        Stamp::parse(&fs::read_to_string(root.join(FILE)).ok()?)
    }

    pub fn write(&self, root: &Path) -> Result<()> {
        let partial = root.join(format!("{FILE}.partial"));
        fs::write(&partial, self.to_text())?;
        fs::rename(&partial, root.join(FILE))?;
        Ok(())
    }

    /// Apaga o carimbo: uma preparação pela metade não conta como pronta.
    pub fn remove(root: &Path) -> Result<()> {
        match fs::remove_file(root.join(FILE)) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }
}

/// Se a pasta de saída está pronta para jogar com este ISO.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Freshness {
    Ready,
    /// Nada preparado ainda.
    NotPrepared,
    /// A preparação não terminou ou o `gt4-run` sumiu.
    Incomplete,
    /// Preparado por uma versão do `prep` sem carimbo.
    NoStamp,
    /// O recompilador, o runtime ou o runner mudaram.
    SourcesChanged,
    /// O `prep` mudou o que gera.
    PrepChanged,
    /// Preparado com outro ISO.
    OtherDisc {
        prepared: PathBuf,
    },
}

impl Freshness {
    /// Por que preparar de novo; `None` quando está pronto.
    pub fn reason(&self) -> Option<String> {
        Some(match self {
            Freshness::Ready => return None,
            Freshness::NotPrepared => t(
                "o jogo ainda não foi preparado",
                "the game is not prepared yet",
            )
            .into(),
            Freshness::Incomplete => t(
                "a última preparação não terminou",
                "the last preparation did not finish",
            )
            .into(),
            Freshness::NoStamp => t(
                "a preparação é de uma versão anterior do prep",
                "the preparation is from an older prep",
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
                    "a preparação é de outro ISO: {}",
                    "the preparation is from another ISO: {}",
                    prepared.display()
                )
            }
        })
    }
}

/// Compara a pasta de saída `root` com o motor e o ISO.
pub fn check(root: &Path, engine: &Engine, iso: &Path) -> Result<Freshness> {
    let runner = root.join("build/gt4-run");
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

/// FNV-1a de 64 bits sobre caminho e conteúdo de cada arquivo de [`SOURCES`],
/// em ordem. Estável entre versões do Rust, ao contrário do `DefaultHasher`.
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
