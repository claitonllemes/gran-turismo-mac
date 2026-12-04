//! Reading a texture dump of a game run (`PS2_HW_DUMP_TEXTURES=<dir>`, the
//! hardware renderer's survey tool of #241): the indexed textures the game
//! drew, the CLUTs it drew them with and the area they covered.
//!
//! Files: `textures.tsv` (id, kind, first frame, TBP, TBW, PSM, width,
//! height, ...), `cluts.tsv` (id, CLUT id, first frame, CPSM, CSA, CBP,
//! entries), `areas.tsv` (frame, FBP, id, CLUT id, MMAG, primitives, area,
//! box) and `<id>.png`: an indexed texture as 8-bit grey, index x 17 for
//! 4-bit formats, over the whole 2^TW x 2^TH texture.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::{Result, invalid};

#[derive(Debug, Clone, Default)]
pub struct Texture {
    pub id: String,
    pub first_frame: u64,
    pub tbp: u32,
    pub psm: u8,
    pub width: u32,
    pub height: u32,
    /// Indices row by row over the whole texture; empty when the PNG is missing.
    pub indices: Vec<u8>,
    /// The CLUTs it was drawn with, entries as the GS holds them.
    pub cluts: Vec<Vec<u32>>,
    /// GS pixels covered over the run, and the frames it was drawn in.
    pub area: f64,
    pub frames: HashSet<u64>,
    /// The screen box it was drawn in over the run (GS pixels, x0, y0, x1, y1).
    pub screen: Option<(i32, i32, i32, i32)>,
}

/// The dump's indexed PSMT4 and PSMT8 textures.
pub fn read(dir: &Path) -> Result<Vec<Texture>> {
    let text = |name: &str| -> Result<String> {
        std::fs::read_to_string(dir.join(name)).map_err(|error| {
            invalid(crate::tr!(
                "{}: {error}",
                "{}: {error}",
                dir.join(name).display()
            ))
        })
    };
    let mut out = Vec::new();
    let mut at = HashMap::new();
    for line in text("textures.tsv")?.lines().skip(1) {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() < 8 || f[1] != "indexed" {
            continue;
        }
        let psm = u8::from_str_radix(f[5], 16).unwrap_or(0);
        let png = std::fs::read(dir.join(format!("{}.png", f[0]))).ok();
        let indices = png
            .and_then(|png| grey_png(&png))
            .map(|(_, grey)| {
                if psm == crate::tex1::PSMT4 {
                    grey.iter().map(|g| g / 17).collect()
                } else {
                    grey
                }
            })
            .unwrap_or_default();
        at.insert(f[0].to_string(), out.len());
        out.push(Texture {
            id: f[0].to_string(),
            first_frame: f[2].parse().unwrap_or(0),
            tbp: u32::from_str_radix(f[3], 16).unwrap_or(0),
            psm,
            width: f[6].parse().unwrap_or(0),
            height: f[7].parse().unwrap_or(0),
            indices,
            ..Texture::default()
        });
    }
    for line in text("cluts.tsv")?.lines().skip(1) {
        let f: Vec<&str> = line.split('\t').collect();
        let Some(&i) = f.first().and_then(|id| at.get(*id)) else {
            continue;
        };
        if let Some(entries) = f.get(6) {
            let clut: Vec<u32> = entries
                .split(',')
                .filter_map(|v| u32::from_str_radix(v, 16).ok())
                .collect();
            out[i].cluts.push(clut);
        }
    }
    for line in text("areas.tsv")?.lines().skip(1) {
        let f: Vec<&str> = line.split('\t').collect();
        let Some(&i) = f.get(2).and_then(|id| at.get(*id)) else {
            continue;
        };
        out[i].area += f.get(6).and_then(|a| a.parse::<f64>().ok()).unwrap_or(0.0);
        out[i].frames.insert(f[0].parse().unwrap_or(0));
        let corner = |n: usize| f.get(n).and_then(|v| v.parse::<i32>().ok());
        if let (Some(x0), Some(y0), Some(x1), Some(y1)) =
            (corner(7), corner(8), corner(9), corner(10))
        {
            out[i].screen = Some(match out[i].screen {
                None => (x0, y0, x1, y1),
                Some((a, b, c, d)) => (a.min(x0), b.min(y0), c.max(x1), d.max(y1)),
            });
        }
    }
    Ok(out)
}

/// The renderer's diagnostic PNGs: 8-bit grey, filter 0 on every row.
/// Returns the width and the pixels; `None` for anything else.
pub fn grey_png(png: &[u8]) -> Option<(usize, Vec<u8>)> {
    if png.get(..8)? != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let (mut at, mut width, mut grey, mut idat) = (8, 0, false, Vec::new());
    while at + 12 <= png.len() {
        let size = u32::from_be_bytes(png[at..at + 4].try_into().unwrap()) as usize;
        let body = png.get(at + 8..at + 8 + size)?;
        match &png[at + 4..at + 8] {
            b"IHDR" => {
                width = u32::from_be_bytes(body.get(..4)?.try_into().unwrap()) as usize;
                grey = body.get(8..10)? == [8, 0];
            }
            b"IDAT" => idat.extend_from_slice(body),
            _ => {}
        }
        at += 12 + size;
    }
    if !grey || width == 0 {
        return None;
    }
    let raw = miniz_oxide::inflate::decompress_to_vec_zlib(&idat).ok()?;
    let rows = raw.chunks_exact(width + 1);
    if rows.clone().any(|row| row[0] != 0) {
        return None;
    }
    Some((
        width,
        rows.flat_map(|row| row[1..].iter().copied()).collect(),
    ))
}
