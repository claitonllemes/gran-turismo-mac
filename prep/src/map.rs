//! The GT Mode map picture, as replacement tiles for the hardware renderer.
//!
//! The map behind Home, the World Circuits and the other places of GT Mode is one 1440 x 1080 picture, kept in
//! `projects/gtmode/US/TopRoot.gpb` as 16 `Tex1` sets. Each set holds one tile: a 360 x 270 PSMT8 buffer (linear
//! indices, DBW 6) and a 16 x 16 PSMCT32 buffer, its 256 CLUT entries. The game keeps three or six of them in GS memory
//! and scrolls. `prep map` takes a picture of the whole map, enlarged by a whole number (4x is 5760 x 4320), cuts it
//! into the 16 tiles, and writes each as a replacement the renderer finds by content (#240), with
//! `manifest.map.tsv` next to the font manifest.
//!
//! The picture is not part of the disc: it is made from the player's own copy (the tiles `prep map-source` writes, put
//! through an enlarger), and stays on their machine.

use std::path::Path;

use crate::manifest::{self, Entry};
use crate::tex1::{PSMCT32, PSMT8, Tex1};
use crate::vol::Volume;
use crate::{Result, invalid, png};

/// The map's file on the disc.
pub const FILE: &str = "projects/gtmode/US/TopRoot.gpb";
/// The manifest this module writes, beside `manifest.tsv` in the fonts folder.
pub const MANIFEST: &str = "manifest.map.tsv";

pub const TILE_W: usize = 360;
pub const TILE_H: usize = 270;
/// Tiles across and down.
pub const COLUMNS: usize = 4;
pub const ROWS: usize = 4;

/// The set (its order in the file) at each place of the grid, row by row. The file's order is not the picture's: this
/// was found by matching the seams between tiles (the paper's grain makes a true seam differ by about 12 levels, a
/// false one by 30 or more).
pub const LAYOUT: [[usize; COLUMNS]; ROWS] =
    [[0, 8, 9, 10], [11, 12, 13, 14], [15, 1, 2, 3], [4, 5, 6, 7]];

/// One tile of the map as the disc holds it.
pub struct Tile {
    /// Its place in the file.
    pub set: usize,
    /// 360 x 270 palette indices.
    pub indices: Vec<u8>,
    /// The 256 CLUT entries as the GS reads them (CSM1: entries 8..15 and 16..23 of each 32 swapped).
    pub clut: Vec<u32>,
}

pub fn tiles(volume: &Volume) -> Result<Vec<Tile>> {
    let file = volume
        .find(FILE)
        .ok_or_else(|| invalid(format!("{FILE} is not on the disc")))?;
    let data = volume.read(file)?;
    let mut tiles = Vec::new();
    let mut at = 0;
    while let Some(found) = data[at..].windows(4).position(|w| w == b"Tex1") {
        let start = at + found;
        at = start + 4;
        let Ok(set) = Tex1::parse(&data[start..]) else {
            continue;
        };
        let [texture] = set.textures.as_slice() else {
            continue;
        };
        let [picture, palette] = set.buffers.as_slice() else {
            continue;
        };
        if texture.psm() != PSMT8
            || picture.dpsm != PSMT8
            || picture.width as usize != TILE_W
            || picture.height as usize != TILE_H
            || palette.dpsm != PSMCT32
            || (palette.width, palette.height) != (16, 16)
        {
            continue;
        }
        let indices = set.buffer_data(picture);
        let colours = set.buffer_data(palette);
        if indices.len() < TILE_W * TILE_H || colours.len() < 256 * 4 {
            return Err(invalid(format!("tile {} is cut short", tiles.len())));
        }
        let entry = |i: usize| u32::from_le_bytes(colours[i * 4..i * 4 + 4].try_into().unwrap());
        let clut = (0..256usize)
            .map(|i| entry((i & !0x18) | ((i & 8) << 1) | ((i & 16) >> 1)))
            .collect();
        tiles.push(Tile {
            set: tiles.len(),
            indices: indices[..TILE_W * TILE_H].to_vec(),
            clut,
        });
    }
    if tiles.len() != COLUMNS * ROWS {
        return Err(invalid(format!(
            "{FILE} holds {} map tiles, expected {}",
            tiles.len(),
            COLUMNS * ROWS
        )));
    }
    Ok(tiles)
}

/// A tile with its CLUT applied, 8-bit RGBA with straight alpha (the GS's 0x80 is 255).
pub fn rgba(tile: &Tile) -> Vec<u8> {
    let mut out = Vec::with_capacity(TILE_W * TILE_H * 4);
    for &i in &tile.indices {
        let c = tile.clut[i as usize];
        let a = ((c >> 24) & 0xFF).min(0x80) * 255 / 0x80;
        out.extend([c as u8, (c >> 8) as u8, (c >> 16) as u8, a as u8]);
    }
    out
}

/// The whole map at the disc's own size, tiles in their places.
pub fn assemble(tiles: &[Tile]) -> (usize, usize, Vec<u8>) {
    let (w, h) = (TILE_W * COLUMNS, TILE_H * ROWS);
    let mut out = vec![0u8; w * h * 4];
    for (row, line) in LAYOUT.iter().enumerate() {
        for (col, &set) in line.iter().enumerate() {
            let pixels = rgba(&tiles[set]);
            for y in 0..TILE_H {
                let to = ((row * TILE_H + y) * w + col * TILE_W) * 4;
                out[to..to + TILE_W * 4]
                    .copy_from_slice(&pixels[y * TILE_W * 4..(y + 1) * TILE_W * 4]);
            }
        }
    }
    (w, h, out)
}

pub fn tile_file(set: usize) -> String {
    format!("map.{set:02}.png")
}

/// Writes the 16 tiles cut from `picture` (RGBA, `width` x `height`, a whole multiple of 1440 x 1080) and their manifest
/// into `out`. Returns the scale.
pub fn write_tiles(
    tiles: &[Tile],
    picture: &[u8],
    width: usize,
    height: usize,
    out: &Path,
) -> Result<u32> {
    let scale = width / (TILE_W * COLUMNS);
    if scale == 0
        || scale > 16
        || width != scale * TILE_W * COLUMNS
        || height != scale * TILE_H * ROWS
    {
        return Err(invalid(format!(
            "the picture is {width} x {height}: it must be {} x {} times a whole number (at most 16)",
            TILE_W * COLUMNS,
            TILE_H * ROWS
        )));
    }
    std::fs::create_dir_all(out)?;
    let (tw, th) = (TILE_W * scale, TILE_H * scale);
    let mut entries = Vec::new();
    for (row, line) in LAYOUT.iter().enumerate() {
        for (col, &set) in line.iter().enumerate() {
            let mut pixels = Vec::with_capacity(tw * th * 4);
            for y in 0..th {
                let from = ((row * th + y) * width + col * tw) * 4;
                pixels.extend_from_slice(&picture[from..from + tw * 4]);
            }
            let name = tile_file(set);
            std::fs::write(out.join(&name), png::rgba_small(tw, th, &pixels))?;
            let tile = &tiles[set];
            entries.push(Entry {
                psm: PSMT8,
                tw: 9,
                th: 9,
                width: TILE_W as u32,
                rows: TILE_H as u32,
                region_key: manifest::region_key(&tile.indices),
                clut_key: manifest::clut_key(&tile.clut),
                scale: scale as u32,
                file: name,
            });
        }
    }
    entries.sort_by(|a, b| a.file.cmp(&b.file));
    std::fs::write(out.join(MANIFEST), manifest::write(&entries))?;
    Ok(scale as u32)
}

/// A PNG decoded to 8-bit RGBA: colour types 2 and 6, 8 or 16 bits, not interlaced (what an enlarger writes).
pub fn decode_png(bytes: &[u8]) -> Result<(usize, usize, Vec<u8>)> {
    if bytes.get(..8) != Some(b"\x89PNG\r\n\x1a\n") {
        return Err(invalid("not a PNG"));
    }
    let (mut at, mut header, mut data) = (8, None, Vec::new());
    while at + 12 <= bytes.len() {
        let len = u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        let kind = &bytes[at + 4..at + 8];
        let body = bytes
            .get(at + 8..at + 8 + len)
            .ok_or_else(|| invalid("PNG chunk past the end"))?;
        match kind {
            b"IHDR" if len >= 13 => header = Some(body[..13].to_vec()),
            b"IDAT" => data.extend_from_slice(body),
            _ => {}
        }
        at += 12 + len;
    }
    let h = header.ok_or_else(|| invalid("PNG without IHDR"))?;
    let (w, ht) = (
        u32::from_be_bytes(h[0..4].try_into().unwrap()) as usize,
        u32::from_be_bytes(h[4..8].try_into().unwrap()) as usize,
    );
    let (depth, colour, interlace) = (h[8] as usize, h[9], h[12]);
    let channels = match colour {
        2 => 3,
        6 => 4,
        other => {
            return Err(invalid(format!(
                "PNG colour type {other}: need RGB or RGBA"
            )));
        }
    };
    if (depth != 8 && depth != 16) || interlace != 0 {
        return Err(invalid("PNG: need 8 or 16 bits, not interlaced"));
    }
    let raw = miniz_oxide::inflate::decompress_to_vec_zlib(&data)
        .map_err(|e| invalid(format!("PNG data: {e:?}")))?;
    let bpp = channels * depth / 8;
    let row = w * bpp;
    if raw.len() < (row + 1) * ht {
        return Err(invalid("PNG data is short"));
    }
    let mut image = vec![0u8; row * ht];
    for y in 0..ht {
        let filter = raw[y * (row + 1)];
        let line = &raw[y * (row + 1) + 1..(y + 1) * (row + 1)];
        let (before, now) = image.split_at_mut(y * row);
        let prior = if y > 0 {
            &before[(y - 1) * row..]
        } else {
            &[][..]
        };
        for x in 0..row {
            let a = if x >= bpp { now[x - bpp] as i32 } else { 0 };
            let b = prior.get(x).copied().unwrap_or(0) as i32;
            let c = if x >= bpp {
                prior.get(x - bpp).copied().unwrap_or(0) as i32
            } else {
                0
            };
            let add = match filter {
                0 => 0,
                1 => a,
                2 => b,
                3 => (a + b) / 2,
                4 => {
                    let p = a + b - c;
                    let (pa, pb, pc) = ((p - a).abs(), (p - b).abs(), (p - c).abs());
                    if pa <= pb && pa <= pc {
                        a
                    } else if pb <= pc {
                        b
                    } else {
                        c
                    }
                }
                other => return Err(invalid(format!("PNG filter {other}"))),
            };
            now[x] = line[x].wrapping_add(add as u8);
        }
    }
    let step = depth / 8;
    let mut out = Vec::with_capacity(w * ht * 4);
    for px in image.chunks_exact(bpp) {
        for ch in 0..3 {
            out.push(px[ch * step]); // 16 bits: the high byte
        }
        out.push(if channels == 4 { px[3 * step] } else { 255 });
    }
    Ok((w, ht, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_places_every_set_once() {
        let mut seen = [false; COLUMNS * ROWS];
        for set in LAYOUT.iter().flatten() {
            assert!(!seen[*set]);
            seen[*set] = true;
        }
        assert!(seen.iter().all(|s| *s));
    }

    #[test]
    fn png_round_trip() {
        let pixels: Vec<u8> = (0..7 * 5 * 4).map(|i| (i * 37 % 251) as u8).collect();
        let (w, h, back) = decode_png(&png::rgba(7, 5, &pixels)).unwrap();
        assert_eq!((w, h), (7, 5));
        assert_eq!(back, pixels);
    }

    #[test]
    fn tiles_are_cut_in_their_places() {
        let tile = |set: usize| Tile {
            set,
            indices: vec![set as u8; TILE_W * TILE_H],
            clut: (0..256u32).map(|i| 0x8000_0000 | i).collect(),
        };
        let tiles: Vec<Tile> = (0..16).map(tile).collect();
        let (w, h, picture) = assemble(&tiles);
        assert_eq!((w, h), (1440, 1080));
        // the third tile of the third row is set 2
        let at = ((2 * TILE_H) * w + 2 * TILE_W) * 4;
        assert_eq!(picture[at], 2);
        let dir = std::env::temp_dir().join(format!("gt4-map-test-{}", std::process::id()));
        assert_eq!(write_tiles(&tiles, &picture, w, h, &dir).unwrap(), 1);
        let text = std::fs::read_to_string(dir.join(MANIFEST)).unwrap();
        let entries = manifest::parse(&text).unwrap();
        assert_eq!(entries.len(), 16);
        assert!(
            entries
                .iter()
                .all(|e| e.psm == PSMT8 && (e.tw, e.th) == (9, 9))
        );
        let (tw, _, texels) = decode_png(&std::fs::read(dir.join("map.02.png")).unwrap()).unwrap();
        assert_eq!(tw, TILE_W);
        assert_eq!(texels[0], 2);
        std::fs::remove_dir_all(dir).ok();
        assert!(write_tiles(&tiles, &picture, 1441, 1080, Path::new("/nonexistent")).is_err());
    }
}
