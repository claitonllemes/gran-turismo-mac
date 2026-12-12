//! Reading a texture dump of a game run (`PS2_HW_DUMP_TEXTURES=<dir>`, the
//! hardware renderer's survey tool of #241): the indexed textures the game
//! drew, the CLUTs it drew them with and the area they covered.
//!
//! Files: `textures.tsv` (id, kind, first frame, TBP, TBW, PSM, width,
//! height, ...), `cluts.tsv` (id, CLUT id, first frame, CPSM, CSA, CBP,
//! entries), `areas.tsv` (frame, FBP, id, CLUT id, MMAG, the TEX1 mip state
//! since #311, primitives, area, box) and `<id>.png`: an indexed texture as
//! 8-bit grey, index x 17 for 4-bit formats, over the whole 2^TW x 2^TH
//! texture. Columns are found by their header names, so dumps from before
//! and after #311 both read.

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
    /// The CLUTs it was drawn with.
    pub cluts: Vec<Clut>,
    /// GS pixels covered over the run, and the frames it was drawn in.
    pub area: f64,
    pub frames: HashSet<u64>,
    /// The screen box it was drawn in over the run (GS pixels, x0, y0, x1, y1).
    pub screen: Option<(i32, i32, i32, i32)>,
    /// Drawn at least once with mipmaps (TEX1 MXL above 0); always false in a dump from before #311.
    pub mipmapped: bool,
}

/// One CLUT a texture was drawn with.
#[derive(Debug, Clone, Default)]
pub struct Clut {
    /// The dump's CLUT id (the `clut` column of `areas.tsv`).
    pub id: String,
    /// CPSM (0 is PSMCT32).
    pub cpsm: u8,
    /// The entries the texture reads, as the GS holds them: 16 for PSMT4 (from CSA), 256 for PSMT8.
    pub entries: Vec<u32>,
    /// GS pixels covered with this CLUT over the run.
    pub area: f64,
}

/// The dump's indexed PSMT4 and PSMT8 textures.
pub fn read(dir: &Path) -> Result<Vec<Texture>> {
    read_from(dir, 0)
}

/// Like [`read`], with the areas, frames and screen boxes counted from frame `from` on (a race, not the menus before
/// it).
pub fn read_from(dir: &Path, from: u64) -> Result<Vec<Texture>> {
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
    let textures = text("textures.tsv")?;
    let col = Columns::new(&textures, "textures.tsv")?;
    let (id, kind, first, tbp, psm_at, w, h) = (
        col.at("id")?,
        col.at("kind")?,
        col.at("first_frame")?,
        col.at("tbp")?,
        col.at("psm")?,
        col.at("w")?,
        col.at("h")?,
    );
    for line in textures.lines().skip(1) {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() < col.len() || f[kind] != "indexed" {
            continue;
        }
        let psm = u8::from_str_radix(f[psm_at], 16).unwrap_or(0);
        let png = std::fs::read(dir.join(format!("{}.png", f[id]))).ok();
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
        at.insert(f[id].to_string(), out.len());
        out.push(Texture {
            id: f[id].to_string(),
            first_frame: f[first].parse().unwrap_or(0),
            tbp: u32::from_str_radix(f[tbp], 16).unwrap_or(0),
            psm,
            width: f[w].parse().unwrap_or(0),
            height: f[h].parse().unwrap_or(0),
            indices,
            ..Texture::default()
        });
    }
    let cluts = text("cluts.tsv")?;
    let col = Columns::new(&cluts, "cluts.tsv")?;
    let (id, clut, cpsm, entries) = (
        col.at("id")?,
        col.at("clut")?,
        col.at("cpsm")?,
        col.at("entries")?,
    );
    for line in cluts.lines().skip(1) {
        let f: Vec<&str> = line.split('\t').collect();
        let Some(&i) = f.get(id).and_then(|id| at.get(*id)) else {
            continue;
        };
        if f.len() < col.len() {
            continue;
        }
        out[i].cluts.push(Clut {
            id: f[clut].to_string(),
            cpsm: u8::from_str_radix(f[cpsm], 16).unwrap_or(0xFF),
            entries: f[entries]
                .split(',')
                .filter_map(|v| u32::from_str_radix(v, 16).ok())
                .collect(),
            area: 0.0,
        });
    }
    let areas = text("areas.tsv")?;
    let col = Columns::new(&areas, "areas.tsv")?;
    let (frame, id, clut, area, x0) = (
        col.at("frame")?,
        col.at("id")?,
        col.at("clut")?,
        col.at("area")?,
        col.at("x0")?,
    );
    let mxl = col.find("mxl");
    for line in areas.lines().skip(1) {
        let f: Vec<&str> = line.split('\t').collect();
        let Some(&i) = f.get(id).and_then(|id| at.get(*id)) else {
            continue;
        };
        let n: u64 = f[frame].parse().unwrap_or(0);
        if n < from {
            continue;
        }
        let t = &mut out[i];
        let a = f
            .get(area)
            .and_then(|a| a.parse::<f64>().ok())
            .unwrap_or(0.0);
        t.area += a;
        t.frames.insert(n);
        if let Some(c) = t
            .cluts
            .iter_mut()
            .find(|c| Some(c.id.as_str()) == f.get(clut).copied())
        {
            c.area += a;
        }
        if mxl.and_then(|m| f.get(m)).is_some_and(|m| *m != "0") {
            t.mipmapped = true;
        }
        let corner = |n: usize| f.get(x0 + n).and_then(|v| v.parse::<i32>().ok());
        if let (Some(x0), Some(y0), Some(x1), Some(y1)) =
            (corner(0), corner(1), corner(2), corner(3))
        {
            t.screen = Some(match t.screen {
                None => (x0, y0, x1, y1),
                Some((a, b, c, d)) => (a.min(x0), b.min(y0), c.max(x1), d.max(y1)),
            });
        }
    }
    Ok(out)
}

/// A TSV file's header: column names to their places.
struct Columns<'a> {
    names: Vec<&'a str>,
    file: &'a str,
}

impl<'a> Columns<'a> {
    fn new(text: &'a str, file: &'a str) -> Result<Self> {
        let header = text
            .lines()
            .next()
            .ok_or_else(|| invalid(format!("{file}: empty")))?;
        Ok(Self {
            names: header.split('\t').collect(),
            file,
        })
    }
    fn find(&self, name: &str) -> Option<usize> {
        self.names.iter().position(|n| *n == name)
    }
    fn at(&self, name: &str) -> Result<usize> {
        self.find(name)
            .ok_or_else(|| invalid(format!("{}: no column {name}", self.file)))
    }
    fn len(&self) -> usize {
        self.names.len()
    }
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
