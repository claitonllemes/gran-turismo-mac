//! `Tex1` texture sets: the GS registers of each texture and the image
//! transfers that fill GS memory for them. Decoding the texels (replaying the
//! transfers into a model of GS memory) is a separate step.
//!
//! Layout after GT3 Revisited's `docs/FORMATS.md` ("Tex1 texture sets", MIT,
//! https://github.com/matt-pulsipher/GT3-revisited):
//!
//! ```text
//! 0x00 "Tex1"
//! 0x0C u32 set size
//! 0x10 u16 base block, u16 GS blocks the set takes
//! 0x14 u16 texture count, u16 buffer count
//! 0x18 u32 texture table (0x28-byte records: TEX0, TEX1, 2 x u64, CLAMP)
//! 0x1C u32 buffer table  (12-byte records: u32 data, u16 DBP, u8 DBW, u8 DPSM, u16 w, u16 h)
//! ```
//!
//! Offsets are from the start of the set. Buffer data is a linear image
//! transfer, as sent with GIF IMAGE.

use std::ops::Range;

use crate::{Result, invalid};

const MAGIC: &[u8; 4] = b"Tex1";
const TEXTURE: usize = 0x28;
const BUFFER: usize = 12;

/// GS pixel storage modes used by the sets.
pub const PSMCT32: u8 = 0x00;
pub const PSMCT24: u8 = 0x01;
pub const PSMCT16: u8 = 0x02;
pub const PSMCT16S: u8 = 0x0A;
pub const PSMT8: u8 = 0x13;
pub const PSMT4: u8 = 0x14;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Texture {
    pub tex0: u64,
    pub tex1: u64,
    pub clamp: u64,
}

impl Texture {
    pub fn tbp(&self) -> u32 {
        (self.tex0 & 0x3FFF) as u32
    }
    pub fn tbw(&self) -> u32 {
        ((self.tex0 >> 14) & 0x3F) as u32
    }
    pub fn psm(&self) -> u8 {
        ((self.tex0 >> 20) & 0x3F) as u8
    }
    /// Width in texels (2^TW).
    pub fn width(&self) -> u32 {
        1 << ((self.tex0 >> 26) & 0xF)
    }
    /// Height in texels (2^TH).
    pub fn height(&self) -> u32 {
        1 << ((self.tex0 >> 30) & 0xF)
    }
    pub fn cbp(&self) -> u32 {
        ((self.tex0 >> 37) & 0x3FFF) as u32
    }
    pub fn cpsm(&self) -> u8 {
        ((self.tex0 >> 51) & 0xF) as u8
    }
    pub fn csm(&self) -> u8 {
        ((self.tex0 >> 55) & 1) as u8
    }
    pub fn csa(&self) -> u8 {
        ((self.tex0 >> 56) & 0x1F) as u8
    }
    /// The texels the game uses: `REGION_CLAMP`'s rectangle (`x0..x1`,
    /// `y0..y1`) when both axes clamp to a region, else the whole texture.
    pub fn region(&self) -> (Range<u32>, Range<u32>) {
        let field = |shift: u32| ((self.clamp >> shift) & 0x3FF) as u32;
        let (wms, wmt) = (self.clamp & 3, (self.clamp >> 2) & 3);
        let u = if wms == 2 {
            field(4)..field(14) + 1
        } else {
            0..self.width()
        };
        let v = if wmt == 2 {
            field(24)..field(34) + 1
        } else {
            0..self.height()
        };
        (u, v)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Buffer {
    pub dbp: u32,
    pub dbw: u32,
    pub dpsm: u8,
    pub width: u32,
    pub height: u32,
    /// The transfer's bytes, as a range of the set.
    pub data: Range<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tex1 {
    /// The set's bytes.
    pub bytes: Vec<u8>,
    pub base_block: u32,
    pub blocks: u32,
    pub textures: Vec<Texture>,
    pub buffers: Vec<Buffer>,
}

impl Tex1 {
    /// Parses the set at the start of `data` (which may run on past it).
    pub fn parse(data: &[u8]) -> Result<Tex1> {
        if data.len() < 0x28 || &data[..4] != MAGIC {
            return Err(bad("no Tex1 header".into()));
        }
        let size = u32_at(data, 0x0C) as usize;
        let bytes = data
            .get(..size)
            .filter(|bytes| bytes.len() >= 0x28)
            .ok_or_else(|| bad(format!("size {size} past the data ({})", data.len())))?;
        let (texture_count, buffer_count) =
            (u16_at(bytes, 0x14) as usize, u16_at(bytes, 0x16) as usize);
        let (texture_table, buffer_table) =
            (u32_at(bytes, 0x18) as usize, u32_at(bytes, 0x1C) as usize);
        let table = |at: usize, count: usize, record: usize| {
            bytes
                .get(at..at + count * record)
                .ok_or_else(|| bad(format!("table at {at:#x} past the set")))
        };
        let textures = table(texture_table, texture_count, TEXTURE)?
            .as_chunks::<TEXTURE>()
            .0
            .iter()
            .map(|r| Texture {
                tex0: u64_at(r, 0x00),
                tex1: u64_at(r, 0x08),
                clamp: u64_at(r, 0x20),
            })
            .collect();
        let mut buffers = Vec::with_capacity(buffer_count);
        for r in table(buffer_table, buffer_count, BUFFER)?
            .as_chunks::<BUFFER>()
            .0
            .iter()
        {
            let (start, dpsm) = (u32_at(r, 0) as usize, r[7]);
            let (width, height) = (u16_at(r, 8) as u32, u16_at(r, 10) as u32);
            let bits =
                bits_per_pixel(dpsm).ok_or_else(|| bad(format!("buffer format {dpsm:#x}")))?;
            let end = start + (width * height * bits).div_ceil(8) as usize;
            if end > size {
                return Err(bad(format!(
                    "buffer data {start:#x}..{end:#x} past the set"
                )));
            }
            buffers.push(Buffer {
                dbp: u16_at(r, 4) as u32,
                dbw: r[6] as u32,
                dpsm,
                width,
                height,
                data: start..end,
            });
        }
        Ok(Tex1 {
            bytes: bytes.to_vec(),
            base_block: u16_at(bytes, 0x10) as u32,
            blocks: u16_at(bytes, 0x12) as u32,
            textures,
            buffers,
        })
    }

    pub fn buffer_data(&self, buffer: &Buffer) -> &[u8] {
        &self.bytes[buffer.data.clone()]
    }
}

pub fn bits_per_pixel(psm: u8) -> Option<u32> {
    match psm {
        PSMCT32 => Some(32),
        PSMCT24 => Some(24),
        PSMCT16 | PSMCT16S => Some(16),
        PSMT8 => Some(8),
        PSMT4 => Some(4),
        _ => None,
    }
}

fn bad(detail: String) -> crate::Error {
    invalid(crate::tr!(
        "conjunto Tex1 inválido: {detail}",
        "invalid Tex1 set: {detail}"
    ))
}

fn u16_at(data: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(data[at..at + 2].try_into().unwrap())
}

fn u32_at(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(data[at..at + 4].try_into().unwrap())
}

fn u64_at(data: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(data[at..at + 8].try_into().unwrap())
}
