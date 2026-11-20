//! Whether an image is the disc this port is made for: Gran Turismo 4, US, v2.00 (SCUS-97328), whole and
//! unmodified. The launcher checks it before it offers to prepare, and the pipeline before it starts (#148):
//! another disc would cost a 3-4 minute preparation and then run without the hooks, which are listed by disc
//! code and addresses.

use std::fmt;

use crate::cnf::{Region, SystemCnf};
use crate::iso::{Image, SECTOR};
use crate::tr;

/// The tested disc's code, `VER` in `SYSTEM.CNF`, and its image size (both DVD layers).
pub const SERIAL: &str = "SCUS-97328";
pub const VERSION: &str = "2.00";
pub const IMAGE_BYTES: u64 = 5_314_478_080;
/// `CORE.GT4` of that disc: the compressed game the recompiler reads.
pub const CORE_BYTES: u64 = 2_020_861;
pub const CORE_SHA256: &str = "85d26aa8430154967b2633eede929286694ac39e99762527edcec365fd642ff9";

/// The disc, once it passed every check.
#[derive(Clone, Debug)]
pub struct Disc {
    pub serial: String,
    pub region: Region,
}

/// Why an image is refused, each with its own message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    /// Shorter than its volume says (or than the tested disc): an interrupted copy.
    Truncated { bytes: u64, expected: u64 },
    /// Not Gran Turismo 4: no `CORE.GT4`.
    OtherGame { serial: String, region: String },
    /// Gran Turismo 4 from another region (or another US edition).
    OtherRegion { serial: String, region: String },
    /// The US disc, another revision.
    OtherRevision { version: String },
    /// The tested disc's code and revision, but `CORE.GT4` is not the tested one.
    Modified,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let gb = |bytes: u64| bytes as f64 / 1e9;
        let text = match self {
            Problem::Truncated { bytes, expected } => tr!(
                "a imagem está incompleta ({:.2} de {:.2} GB): copie o disco de novo",
                "the image is incomplete ({:.2} of {:.2} GB): copy the disc again",
                gb(*bytes),
                gb(*expected)
            ),
            Problem::OtherGame { serial, region } => tr!(
                "{} ({}) não é o Gran Turismo 4",
                "{} ({}) is not Gran Turismo 4",
                serial,
                region
            ),
            Problem::OtherRegion { serial, region } => tr!(
                "este é o Gran Turismo 4 {} ({}); só a versão americana {} funciona",
                "this is Gran Turismo 4 {} ({}); only the US version {} works",
                region,
                serial,
                SERIAL
            ),
            Problem::OtherRevision { version } => tr!(
                "este disco é a versão {} do {}; só a {} funciona",
                "this disc is {} revision {}; only revision {} works",
                version,
                SERIAL,
                VERSION
            ),
            Problem::Modified => tr!(
                "o CORE.GT4 desta imagem não é o do disco original {} v{}: a imagem foi modificada ou está corrompida",
                "this image's CORE.GT4 is not the original {} v{} one: the image is modified or damaged",
                SERIAL,
                VERSION
            ),
        };
        f.write_str(&text)
    }
}

impl std::error::Error for Problem {}

/// Checks the image, cheapest first: its size against its volume, `SYSTEM.CNF`, `CORE.GT4`, then the
/// SHA-256 of `CORE.GT4` (2 MB). `bytes` is the image file's size. The outer error is a disc that could not
/// be read (not an ISO, no `SYSTEM.CNF`).
pub fn identify(image: &Image, bytes: u64) -> crate::Result<Result<Disc, Problem>> {
    // Each layer of a DVD9 has its own volume; the image ends where the last one does.
    let volume = image
        .layers()
        .iter()
        .map(|layer| (layer.base + layer.sectors) * SECTOR)
        .max()
        .unwrap_or(0);
    if bytes < volume {
        return Ok(Err(Problem::Truncated {
            bytes,
            expected: volume,
        }));
    }
    let cnf = SystemCnf::read(image)?;
    let serial = cnf.serial();
    let region = cnf.region();
    let Some(core) = image.find("CORE.GT4")? else {
        return Ok(Err(Problem::OtherGame {
            serial,
            region: region.name().into(),
        }));
    };
    if !serial.eq_ignore_ascii_case(SERIAL) {
        return Ok(Err(Problem::OtherRegion {
            serial,
            region: region.name().into(),
        }));
    }
    let version = cnf.version.clone().unwrap_or_default();
    if version != VERSION {
        return Ok(Err(Problem::OtherRevision { version }));
    }
    // A copy cut where the second layer starts still has a whole first volume.
    if bytes < IMAGE_BYTES {
        return Ok(Err(Problem::Truncated {
            bytes,
            expected: IMAGE_BYTES,
        }));
    }
    if core.size != CORE_BYTES || sha256(&image.read_file(&core)?) != CORE_SHA256 {
        return Ok(Err(Problem::Modified));
    }
    Ok(Ok(Disc { serial, region }))
}

/// Opens and checks the image at `path`; both kinds of failure become one message.
pub fn check(path: &std::path::Path) -> Result<Disc, String> {
    let image = Image::open(path).map_err(|e| e.to_string())?;
    let bytes = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    identify(&image, bytes)
        .map_err(|e| e.to_string())?
        .map_err(|problem| problem.to_string())
}

fn sha256(data: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(data)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_of_a_known_text() {
        assert_eq!(
            sha256(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    /// A one-layer ISO of 21 sectors: the root directory at 18, `SYSTEM.CNF` at 19, `CORE.GT4` at 20.
    fn image(name: &str, cnf: &str, core: bool) -> (Image, u64, std::path::PathBuf) {
        const S: usize = SECTOR as usize;
        let mut data = vec![0u8; 21 * S];
        let pvd = 16 * S;
        data[pvd..pvd + 6].copy_from_slice(b"\x01CD001");
        data[pvd + 80..pvd + 84].copy_from_slice(&21u32.to_le_bytes());
        data[pvd + 158..pvd + 162].copy_from_slice(&18u32.to_le_bytes());
        data[pvd + 166..pvd + 170].copy_from_slice(&(S as u32).to_le_bytes());
        let mut offset = 18 * S;
        let mut record = |name: &[u8], sector: u32, size: u32| {
            let length = 33 + name.len() + (name.len() + 1) % 2;
            data[offset] = length as u8;
            data[offset + 2..offset + 6].copy_from_slice(&sector.to_le_bytes());
            data[offset + 10..offset + 14].copy_from_slice(&size.to_le_bytes());
            data[offset + 32] = name.len() as u8;
            data[offset + 33..offset + 33 + name.len()].copy_from_slice(name);
            offset += length;
        };
        record(b"SYSTEM.CNF;1", 19, cnf.len() as u32);
        if core {
            record(b"CORE.GT4;1", 20, 4);
        }
        data[19 * S..19 * S + cnf.len()].copy_from_slice(cnf.as_bytes());
        data[20 * S..20 * S + 4].copy_from_slice(b"GT4!");
        let path =
            std::env::temp_dir().join(format!("gt4-disc-test-{}-{name}.iso", std::process::id()));
        std::fs::write(&path, &data).unwrap();
        let bytes = data.len() as u64;
        (Image::open(&path).unwrap(), bytes, path)
    }

    fn verdict(
        name: &str,
        serial: &str,
        version: &str,
        core: bool,
        bytes: Option<u64>,
    ) -> Result<Disc, Problem> {
        let cnf = format!("BOOT2 = cdrom0:\\{serial};1\r\nVER = {version}\r\nVMODE = NTSC\r\n");
        let (image, size, path) = image(name, &cnf, core);
        let result = identify(&image, bytes.unwrap_or(size)).unwrap();
        std::fs::remove_file(path).unwrap();
        result
    }

    #[test]
    fn each_wrong_disc_gets_its_own_problem() {
        let whole = 21 * SECTOR;
        assert_eq!(
            verdict("cut", "SCUS_973.28", "2.00", true, Some(whole - 1)).unwrap_err(),
            Problem::Truncated {
                bytes: whole - 1,
                expected: whole
            }
        );
        assert!(matches!(
            verdict("game", "SLUS_200.62", "1.00", false, None),
            Err(Problem::OtherGame { .. })
        ));
        assert!(matches!(
            verdict("pal", "SCES_517.19", "1.00", true, None),
            Err(Problem::OtherRegion { .. })
        ));
        assert_eq!(
            verdict("v1", "SCUS_973.28", "1.00", true, None).unwrap_err(),
            Problem::OtherRevision {
                version: "1.00".into()
            }
        );
        // The tested disc's code, but shorter than the tested image: cut at the second layer.
        assert_eq!(
            verdict("layer", "SCUS_973.28", "2.00", true, None).unwrap_err(),
            Problem::Truncated {
                bytes: whole,
                expected: IMAGE_BYTES
            }
        );
        assert_eq!(
            verdict("mod", "SCUS_973.28", "2.00", true, Some(IMAGE_BYTES)).unwrap_err(),
            Problem::Modified
        );
    }

    /// The player's disc, when the repository has it (it is never committed).
    #[test]
    fn the_tested_disc_passes() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../Gran Turismo 4.iso");
        if !path.is_file() {
            return;
        }
        let disc = check(&path).unwrap();
        assert_eq!(disc.serial, SERIAL);
    }
}
