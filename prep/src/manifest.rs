//! The texture replacement manifest the hardware renderer reads (#240), and
//! the content keys it matches textures by.
//!
//! A replacement is found by content, not by where the game puts the texture
//! in GS memory:
//!
//! - **Region key**: XXH3-64 (seed 0) of the texture's indices over the
//!   region, one byte per texel (0..15 for PSMT4, 0..255 for PSMT8), row by row from the
//!   texture's corner: `width` texels of row 0, then row 1, up to `rows`.
//! - **CLUT key**: XXH3-64 (seed 0) of the CLUT entries the texture reads, as
//!   the GS holds them (PSMCT32, GS alpha with 0x80 opaque), each a u32 little
//!   endian: 16 entries, 64 bytes, for PSMT4; 256 entries, 1 KiB, for PSMT8 (the GT Mode map, `map.rs`).
//!
//! The renderer hashes a new texture whose PSM, TW and TH match an entry,
//! over that entry's region, and takes the file of the entry whose CLUT key
//! equals the CLUT it is drawn with. [`TEST_VECTOR`] pins both sides to the
//! same function.
//!
//! The file is text, one entry per line, tab separated:
//!
//! ```text
//! # gt4 replacement manifest 1
//! # psm  tw  th  width  rows  region_key  clut_key  scale  file
//! 20  7  10  128  605  0123456789abcdef  fedcba9876543210  4  system.hc_20.1.png
//! ```
//!
//! `psm` is decimal (20 = PSMT4); `tw` and `th` are TEX0's exponents; keys are 16 hex digits; `scale` is the
//! replacement's size over the region's; `file` is relative to the manifest.

/// The manifest's file name in the fonts folder.
pub const FILE: &str = "manifest.tsv";

use std::fmt::Write as _;

use xxhash_rust::xxh3::xxh3_64;

use crate::gsmem::Atlas4;
use crate::tex1::{PSMT4, Texture};
use crate::{Result, invalid};

pub const HEADER: &str = "# gt4 replacement manifest 1";
const COLUMNS: &str = "# psm\ttw\tth\twidth\trows\tregion_key\tclut_key\tscale\tfile";

/// Bytes 0, 1, 2, ... 255, 0, 1, ... (1000 of them) and their XXH3-64 with
/// seed 0, as xxHash's own `xxhsum -H3` (0.8.4) gives it. The renderer's hash
/// must give the same value (#240).
pub const TEST_VECTOR: (usize, u64) = (1000, 0xd33d_d80b_46f6_0e50);

pub fn test_bytes(len: usize) -> Vec<u8> {
    (0..len).map(|i| i as u8).collect()
}

pub fn region_key(indices: &[u8]) -> u64 {
    xxh3_64(indices)
}

pub fn clut_key(clut: &[u32]) -> u64 {
    let bytes: Vec<u8> = clut.iter().flat_map(|c| c.to_le_bytes()).collect();
    xxh3_64(&bytes)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub psm: u8,
    /// TEX0's TW and TH: the texture is 2^tw x 2^th.
    pub tw: u8,
    pub th: u8,
    pub width: u32,
    pub rows: u32,
    pub region_key: u64,
    pub clut_key: u64,
    pub scale: u32,
    pub file: String,
}

/// One entry per texture (CLUT variant) of a decoded PSMT4 atlas; `file`
/// names each variant's replacement from its position in the set.
pub fn atlas_entries(
    textures: &[Texture],
    atlas: &Atlas4,
    scale: u32,
    file: impl Fn(usize) -> String,
) -> Vec<Entry> {
    let region = region_key(&atlas.indices);
    textures
        .iter()
        .zip(&atlas.cluts)
        .enumerate()
        .map(|(variant, (texture, clut))| Entry {
            psm: PSMT4,
            tw: texture.width().trailing_zeros() as u8,
            th: texture.height().trailing_zeros() as u8,
            width: atlas.width,
            rows: atlas.rows,
            region_key: region,
            clut_key: clut_key(clut),
            scale,
            file: file(variant),
        })
        .collect()
}

pub fn write(entries: &[Entry]) -> String {
    let mut out = format!("{HEADER}\n{COLUMNS}\n");
    for e in entries {
        writeln!(
            out,
            "{}\t{}\t{}\t{}\t{}\t{:016x}\t{:016x}\t{}\t{}",
            e.psm, e.tw, e.th, e.width, e.rows, e.region_key, e.clut_key, e.scale, e.file
        )
        .unwrap();
    }
    out
}

pub fn parse(text: &str) -> Result<Vec<Entry>> {
    let mut lines = text.lines();
    if lines.next() != Some(HEADER) {
        return Err(bad(0, "no header".into()));
    }
    let mut out = Vec::new();
    for (n, line) in lines.enumerate() {
        let n = n + 2;
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.len() != 9 {
            return Err(bad(n, format!("{} fields", fields.len())));
        }
        let number = |i: usize| {
            fields[i]
                .parse::<u32>()
                .map_err(|_| bad(n, format!("field {} is {:?}", i + 1, fields[i])))
        };
        let key = |i: usize| {
            (fields[i].len() == 16)
                .then(|| u64::from_str_radix(fields[i], 16).ok())
                .flatten()
                .ok_or_else(|| bad(n, format!("key {:?}", fields[i])))
        };
        let file = fields[8];
        if file.is_empty() || file.starts_with('/') || file.split('/').any(|p| p == "..") {
            return Err(bad(n, format!("file {file:?}")));
        }
        let (tw, th) = (number(1)?, number(2)?);
        let (width, rows) = (number(3)?, number(4)?);
        if tw > 10 || th > 10 || width == 0 || rows == 0 || width > 1 << tw || rows > 1 << th {
            return Err(bad(n, format!("region {width}x{rows} in 2^{tw} x 2^{th}")));
        }
        out.push(Entry {
            psm: number(0)? as u8,
            tw: tw as u8,
            th: th as u8,
            width,
            rows,
            region_key: key(5)?,
            clut_key: key(6)?,
            scale: number(7)?,
            file: file.to_string(),
        });
    }
    Ok(out)
}

fn bad(line: usize, detail: String) -> crate::Error {
    invalid(crate::tr!(
        "manifesto de substituição inválido, linha {line}: {detail}",
        "invalid replacement manifest, line {line}: {detail}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_vector() {
        let (len, key) = TEST_VECTOR;
        assert_eq!(region_key(&test_bytes(len)), key);
    }

    #[test]
    fn known_xxh3_values() {
        // From xxHash's own sanity checks (XXH3_64bits, seed 0).
        assert_eq!(xxh3_64(b""), 0x2D06_8005_38D3_94C2);
        assert_eq!(clut_key(&[]), 0x2D06_8005_38D3_94C2);
    }

    #[test]
    fn clut_key_is_over_little_endian_words() {
        let clut = [0x8012_3456u32, 0x0000_00FF];
        let bytes = [0x56, 0x34, 0x12, 0x80, 0xFF, 0, 0, 0];
        assert_eq!(clut_key(&clut), xxh3_64(&bytes));
    }

    #[test]
    fn round_trip() {
        let entries = vec![
            Entry {
                psm: PSMT4,
                tw: 7,
                th: 10,
                width: 128,
                rows: 605,
                region_key: 0x0123_4567_89AB_CDEF,
                clut_key: 0xFEDC_BA98_7654_3210,
                scale: 4,
                file: "system.hc_20.0.png".into(),
            },
            Entry {
                psm: PSMT4,
                tw: 8,
                th: 10,
                width: 256,
                rows: 622,
                region_key: 1,
                clut_key: 2,
                scale: 4,
                file: "menu.tr_30.1.png".into(),
            },
        ];
        let text = write(&entries);
        assert!(text.starts_with(HEADER));
        assert_eq!(parse(&text).unwrap(), entries);
    }

    #[test]
    fn rejects_bad_lines() {
        let line = |l: &str| format!("{HEADER}\n{l}\n");
        let good = "20\t7\t10\t128\t605\t0123456789abcdef\tfedcba9876543210\t4\ta.png";
        assert!(parse(&line(good)).is_ok());
        assert!(parse("14\t7").is_err()); // no header
        for broken in [
            "20\t7\t10\t128\t605\t0123456789abcdef\tfedcba9876543210\t4",
            "20\t7\t10\t129\t605\t0123456789abcdef\tfedcba9876543210\t4\ta.png",
            "20\t7\t10\t128\t1025\t0123456789abcdef\tfedcba9876543210\t4\ta.png",
            "20\t7\t10\t128\t605\t0123\tfedcba9876543210\t4\ta.png",
            "20\t7\t10\t128\t605\t0123456789abcdef\tfedcba9876543210\t4\t../a.png",
            "20\t7\t10\t128\t605\t0123456789abcdef\tfedcba9876543210\t4\t/a.png",
        ] {
            assert!(parse(&line(broken)).is_err(), "{broken}");
        }
    }
}
