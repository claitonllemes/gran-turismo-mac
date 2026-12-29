//! Gran Turismo 4 preparation: reads the player's disc and generates what the
//! recompiler consumes.

pub mod cancel;
pub mod cnf;
pub mod core_gt4;
pub mod cursor;
pub mod disc;
pub mod events;
pub mod explore;
pub mod font;
pub mod fonts;
pub mod gaiji;
pub mod gsmem;
pub mod i18n;
pub mod iso;
pub mod kit;
pub mod labels;
pub mod manifest;
pub mod map;
pub mod microcode;
pub mod outline;
pub mod parallel;
pub mod pattern;
pub mod pipeline;
pub mod png;
pub mod sharp;
pub mod stamp;
pub mod tex1;
pub mod texdump;
pub mod version;
pub mod vol;

use std::fmt;

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    /// The file does not start like an ISO 9660 image.
    NotIso,
    /// The file is in the expected format but has invalid content.
    Invalid(String),
    /// An external tool (CMake, Ninja, clang++, recompilers) failed.
    Tool {
        tool: String,
        message: String,
    },
    /// The player cancelled the preparation (`cancel::Cancel`).
    Cancelled,
}

pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(error) => error.fmt(f),
            Error::NotIso => f.write_str(i18n::t(
                "não é uma imagem ISO 9660: falta o descritor de volume primário no setor 16",
                "not an ISO 9660 image: no primary volume descriptor at sector 16",
            )),
            Error::Invalid(message) => f.write_str(message),
            Error::Tool { tool, message } => write!(f, "{tool}: {message}"),
            Error::Cancelled => {
                f.write_str(i18n::t("instalação cancelada", "installation cancelled"))
            }
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Error::Io(error)
    }
}

pub(crate) fn invalid(message: impl Into<String>) -> Error {
    Error::Invalid(message.into())
}
