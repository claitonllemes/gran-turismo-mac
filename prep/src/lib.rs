//! Preparação do Gran Turismo 4: lê o disco do jogador e gera o que o
//! recompilador consome.

pub mod cnf;
pub mod core_gt4;
pub mod events;
pub mod explore;
pub mod i18n;
pub mod iso;
pub mod kit;
pub mod pattern;
pub mod pipeline;
pub mod stamp;

use std::fmt;

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    /// O arquivo não começa como uma imagem ISO 9660.
    NotIso,
    /// O arquivo está no formato esperado, mas com conteúdo inválido.
    Invalid(String),
    /// Uma ferramenta externa (CMake, Ninja, clang++, recompiladores) falhou.
    Tool {
        tool: String,
        message: String,
    },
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
