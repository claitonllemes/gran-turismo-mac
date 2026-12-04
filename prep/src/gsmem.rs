//! A model of the GS's 4 MB of local memory, enough to decode `Tex1` sets:
//! image transfers written as PSMCT32 and textures read back as PSMCT32 or
//! PSMT4, with the GS's page, block and column swizzle.
//!
//! The tables and the page addressing are the runtime's (`runtime/src/gs/gs.cpp`,
//! `build_tables`, `page_address`, `read_pixel`), so a texture decoded here has
//! the indices the renderer reads from the same uploads.

use crate::tex1::{PSMCT32, PSMT4, Tex1, Texture};
use crate::{Result, invalid};

pub const SIZE: usize = 4 << 20;
const BLOCK: u32 = 256;
const PAGE: u32 = 8192;

const BLOCK32: [[u32; 8]; 4] = [
    [0, 1, 4, 5, 16, 17, 20, 21],
    [2, 3, 6, 7, 18, 19, 22, 23],
    [8, 9, 12, 13, 24, 25, 28, 29],
    [10, 11, 14, 15, 26, 27, 30, 31],
];
const COLUMN32: [[u32; 8]; 2] = [[0, 1, 4, 5, 8, 9, 12, 13], [2, 3, 6, 7, 10, 11, 14, 15]];
const BLOCK16: [[u32; 4]; 8] = [
    [0, 2, 8, 10],
    [1, 3, 9, 11],
    [4, 6, 12, 14],
    [5, 7, 13, 15],
    [16, 18, 24, 26],
    [17, 19, 25, 27],
    [20, 22, 28, 30],
    [21, 23, 29, 31],
];
const COLUMN_WORD: [[[u32; 8]; 2]; 2] = [
    [[0, 1, 4, 5, 8, 9, 12, 13], [2, 3, 6, 7, 10, 11, 14, 15]],
    [[8, 9, 12, 13, 0, 1, 4, 5], [10, 11, 14, 15, 2, 3, 6, 7]],
];

/// Byte offset of a PSMCT32 pixel inside its 64x32 page.
fn offset32(x: u32, y: u32) -> u32 {
    let (x, y) = (x & 63, y & 31);
    let column = (y & 7) / 2;
    BLOCK32[(y / 8) as usize][(x / 8) as usize] * BLOCK
        + column * 64
        + COLUMN32[(y & 1) as usize][(x & 7) as usize] * 4
}

/// Nibble offset of a PSMT4 pixel inside its 128x128 page.
fn nibble4(x: u32, y: u32) -> u32 {
    let (x, y) = (x & 127, y & 127);
    let block = BLOCK16[((y / 16) & 7) as usize][((x / 32) & 3) as usize];
    let (wx, wy) = (x % 32, y % 16);
    let column = wy / 4;
    let wy = wy % 4;
    let nibble = ((wx & 0x18) + ((wy & 2) << 1)) / 4;
    let table = ((wy & 2) >> 1) ^ (column & 1);
    (column * 64
        + block * BLOCK
        + COLUMN_WORD[table as usize][(wy & 1) as usize][(wx & 7) as usize] * 4)
        * 2
        + nibble
}

/// Byte address of the page holding (x, y) for pages of `pw` x `ph` pixels.
fn page_address(bp: u32, bw: u32, x: u32, y: u32, pw: u32, ph: u32) -> u32 {
    let per_row = (bw * 64 / pw).max(1);
    bp * BLOCK + ((x / pw) + (y / ph) * per_row) * PAGE
}

fn wrap(address: u32) -> usize {
    address as usize & (SIZE - 1)
}

pub struct GsMemory {
    bytes: Vec<u8>,
}

impl Default for GsMemory {
    fn default() -> Self {
        GsMemory {
            bytes: vec![0; SIZE],
        }
    }
}

impl GsMemory {
    pub fn write32(&mut self, bp: u32, bw: u32, x: u32, y: u32, value: u32) {
        let at = wrap(page_address(bp, bw, x, y, 64, 32) + offset32(x, y));
        self.bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    pub fn read32(&self, bp: u32, bw: u32, x: u32, y: u32) -> u32 {
        let at = wrap(page_address(bp, bw, x, y, 64, 32) + offset32(x, y));
        u32::from_le_bytes(self.bytes[at..at + 4].try_into().unwrap())
    }

    pub fn read4(&self, bp: u32, bw: u32, x: u32, y: u32) -> u8 {
        let n = nibble4(x, y);
        let byte = self.bytes[wrap(page_address(bp, bw, x, y, 128, 128) + n / 2)];
        if n & 1 != 0 { byte >> 4 } else { byte & 15 }
    }

    /// Replays a linear PSMCT32 image transfer of `width` x `height` pixels at
    /// (0, 0) of the buffer `bp` / `bw`.
    pub fn upload32(&mut self, bp: u32, bw: u32, width: u32, height: u32, data: &[u8]) {
        for (i, pixel) in data
            .as_chunks::<4>()
            .0
            .iter()
            .take((width * height) as usize)
            .enumerate()
        {
            let (x, y) = (i as u32 % width, i as u32 / width);
            self.write32(bp, bw, x, y, u32::from_le_bytes(*pixel));
        }
    }

    /// Replays every upload of the set, its blocks counted from `base`.
    pub fn load(&mut self, set: &Tex1, base: u32) -> Result<()> {
        for buffer in &set.buffers {
            if buffer.dpsm != PSMCT32 {
                return Err(invalid(crate::tr!(
                    "upload Tex1 em formato {:#x}: só PSMCT32 é lido",
                    "Tex1 upload in format {:#x}: only PSMCT32 is read",
                    buffer.dpsm
                )));
            }
            self.upload32(
                base + buffer.dbp,
                buffer.dbw,
                buffer.width,
                buffer.height,
                set.buffer_data(buffer),
            );
        }
        Ok(())
    }

    /// The PSMT4 texture's indices, row by row, over `width` x `rows` texels
    /// from its corner, its blocks counted from `base`.
    pub fn indices4(&self, texture: &Texture, base: u32, width: u32, rows: u32) -> Vec<u8> {
        let mut out = Vec::with_capacity((width * rows) as usize);
        for y in 0..rows {
            for x in 0..width {
                out.push(self.read4(base + texture.tbp(), texture.tbw(), x, y));
            }
        }
        out
    }

    /// The 16 colours of a PSMT4 texture's PSMCT32 CLUT (CSM1: 8 x 2 pixels
    /// at CBP, as the runtime loads them), as stored: GS alpha, 0x80 opaque.
    pub fn clut4(&self, texture: &Texture, base: u32) -> [u32; 16] {
        std::array::from_fn(|i| self.read32(base + texture.cbp(), 1, i as u32 & 7, i as u32 >> 3))
    }
}

/// A decoded PSMT4 font atlas: the indices over the texture's region and the
/// CLUT of each texture of the set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Atlas4 {
    pub width: u32,
    pub rows: u32,
    pub indices: Vec<u8>,
    pub cluts: Vec<[u32; 16]>,
}

/// Decodes a set whose textures are PSMT4 over the same texels (a font's).
pub fn decode_atlas4(set: &Tex1) -> Result<Atlas4> {
    let first = set
        .textures
        .first()
        .ok_or_else(|| invalid(crate::i18n::t("Tex1 sem texturas", "Tex1 without textures")))?;
    if set
        .textures
        .iter()
        .any(|t| t.psm() != PSMT4 || t.tbp() != first.tbp() || t.tbw() != first.tbw())
    {
        return Err(invalid(crate::i18n::t(
            "as texturas do Tex1 não são PSMT4 sobre os mesmos texels",
            "the Tex1's textures are not PSMT4 over the same texels",
        )));
    }
    let (u, v) = first.region();
    let mut memory = GsMemory::default();
    let base = set.base_block;
    memory.load(set, base)?;
    Ok(Atlas4 {
        width: u.end,
        rows: v.end,
        indices: memory.indices4(first, base, u.end, v.end),
        cluts: set.textures.iter().map(|t| memory.clut4(t, base)).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ct32_offsets_cover_a_page_once() {
        let mut seen = vec![false; PAGE as usize / 4];
        for y in 0..32 {
            for x in 0..64 {
                let word = (offset32(x, y) / 4) as usize;
                assert!(!seen[word], "{x},{y}");
                seen[word] = true;
            }
        }
    }

    #[test]
    fn t4_offsets_cover_a_page_once() {
        let mut seen = vec![false; PAGE as usize * 2];
        for y in 0..128 {
            for x in 0..128 {
                let n = nibble4(x, y) as usize;
                assert!(!seen[n], "{x},{y}");
                seen[n] = true;
            }
        }
    }

    #[test]
    fn known_addresses() {
        // The first block of a CT32 page is the top-left 8x8; the second is to its right.
        assert_eq!(offset32(0, 0), 0);
        assert_eq!(offset32(1, 0), 4);
        assert_eq!(offset32(8, 0), BLOCK);
        assert_eq!(offset32(0, 8), 2 * BLOCK);
        // A T4 page's first column: x 0..31 of rows 0..3 share block 0.
        assert!(nibble4(31, 3) < 2 * BLOCK);
        assert_eq!(nibble4(0, 0), 0);
        // Page rows: a 128-wide T4 texture with TBW 2 has one page per 128 rows.
        assert_eq!(page_address(0, 2, 0, 128, 128, 128), PAGE);
        assert_eq!(page_address(0, 1, 0, 32, 64, 32), PAGE);
    }

    #[test]
    fn ct32_round_trip() {
        let mut memory = GsMemory::default();
        let data: Vec<u8> = (0..64u32 * 40).flat_map(|i| i.to_le_bytes()).collect();
        memory.upload32(10, 1, 64, 40, &data);
        assert_eq!(memory.read32(10, 1, 5, 0), 5);
        assert_eq!(memory.read32(10, 1, 63, 39), 64 * 39 + 63);
    }
}
