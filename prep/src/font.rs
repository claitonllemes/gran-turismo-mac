//! `FT01` bitmap fonts (`font/*.fnt` in GT4.VOL): each font's metrics, its
//! glyphs (box, advance, place in the atlas), its kerning profiles and the
//! `Tex1` set that holds the atlas.
//!
//! The layout follows GT3 Revisited's `docs/formats/text.md` ("FT01 bitmap
//! fonts", MIT, https://github.com/matt-pulsipher/GT3-revisited) and
//! GT4-revisited's `docs/formats/menu.md` (the record's two extra bytes, MIT,
//! https://github.com/matt-pulsipher/GT4-revisited). Gran Turismo 4's files
//! (header +0x12 = 1) differ from GT3's in two ways, checked on the US disc:
//! a glyph record is 20 bytes, with the atlas x and y as u16 at +0x08 and
//! +0x0A, and the font record's +0x18 points at the kerning profiles (the end
//! of the glyph table).
//!
//! ```text
//! file   0x00 "FT01", 0x10 u16 font count, 0x12 u16 layout (1),
//!        0x14 u32 font table, 0x18 u32 Tex1 table (u32 per font)
//! font   0x00 u32 name, 0x04 u32 glyphs, 0x08 u16 first code, 0x0A u16 last code,
//!        0x0C u8 size, 0x0D u8 line height, 0x0E s8 ascent, 0x0F u8 profile rows,
//!        0x10 u8 kanji width, 0x11 u8 kanji height, 0x12 s8 kanji x, 0x13 s8 kanji y,
//!        0x14 u8 wide step, 0x15 u8 pair spacing, 0x18 u32 kerning profiles
//! glyph  0x00 s8 left, 0x01 s8 top (from the baseline), 0x02 u8 width, 0x03 u8 height,
//!        0x04 u8 advance, 0x08 u16 atlas x, 0x0A u16 atlas y,
//!        0x0C u32 left profile, 0x10 u32 right profile (0 = none)
//! ```
//!
//! A kerning profile is one signed byte per row of the line (`profile rows`),
//! padded with 0x55 to 16 bytes.

use crate::tex1::Tex1;
use crate::{Result, invalid};

const MAGIC: &[u8; 4] = b"FT01";
const LAYOUT_GT4: u16 = 1;
const FONT: usize = 0x20;
const GLYPH: usize = 20;
/// Width and height of a glyph without a picture (the space).
const NO_PICTURE: u8 = 0xFF;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Glyph {
    pub code: u16,
    pub left: i8,
    /// Top of the box, from the baseline (negative is above).
    pub top: i8,
    pub width: u8,
    pub height: u8,
    pub advance: u8,
    /// The box's corner in the atlas, in texels.
    pub x: u16,
    pub y: u16,
    pub left_profile: Option<Vec<i8>>,
    pub right_profile: Option<Vec<i8>>,
}

impl Glyph {
    /// Whether the glyph draws texels (the space and its kin do not).
    pub fn has_picture(&self) -> bool {
        self.width != NO_PICTURE && self.height != NO_PICTURE && self.width > 0 && self.height > 0
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Font {
    pub name: String,
    pub first: u16,
    pub last: u16,
    pub size: u8,
    pub line_height: u8,
    pub ascent: i8,
    pub profile_rows: u8,
    pub kanji_width: u8,
    pub kanji_height: u8,
    pub kanji_x: i8,
    pub kanji_y: i8,
    pub wide_step: u8,
    pub pair_spacing: u8,
    /// One per code from `first` to `last`; `None` where the record is all zero.
    pub glyphs: Vec<Option<Glyph>>,
    pub texture: Tex1,
}

impl Font {
    pub fn glyph(&self, code: u16) -> Option<&Glyph> {
        let index = code.checked_sub(self.first)? as usize;
        self.glyphs.get(index)?.as_ref()
    }

    /// The glyphs that draw texels.
    pub fn pictures(&self) -> impl Iterator<Item = &Glyph> {
        self.glyphs.iter().flatten().filter(|g| g.has_picture())
    }
}

/// Every font of an `FT01` file.
pub fn parse(data: &[u8]) -> Result<Vec<Font>> {
    if data.len() < 0x20 || &data[..4] != MAGIC {
        return Err(bad("", "no FT01 header".into()));
    }
    let layout = u16_at(data, 0x12)?;
    if layout != LAYOUT_GT4 {
        return Err(bad("", format!("layout {layout}, only GT4's (1) is read")));
    }
    let count = u16_at(data, 0x10)? as usize;
    let (fonts, sets) = (u32_at(data, 0x14)? as usize, u32_at(data, 0x18)? as usize);
    (0..count)
        .map(|i| {
            let font = u32_at(data, fonts + i * 4)? as usize;
            let set = u32_at(data, sets + i * 4)? as usize;
            parse_font(data, font, set)
        })
        .collect()
}

fn parse_font(data: &[u8], at: usize, set: usize) -> Result<Font> {
    let record = slice(data, at, FONT, "")?;
    let name_at = u32_at(record, 0)? as usize;
    let name = data
        .get(name_at..)
        .and_then(|rest| rest.split(|&b| b == 0).next())
        .map(|name| String::from_utf8_lossy(name).into_owned())
        .filter(|name| !name.is_empty())
        .ok_or_else(|| bad("", format!("font at {at:#x}: no name")))?;
    let glyphs_at = u32_at(record, 4)? as usize;
    let (first, last) = (u16_at(record, 8)?, u16_at(record, 10)?);
    if last < first {
        return Err(bad(&name, format!("codes {first:#x}..{last:#x}")));
    }
    let profile_rows = record[0x0F];
    let profiles_at = u32_at(record, 0x18)? as usize;
    let count = (last - first) as usize + 1;
    if profiles_at != glyphs_at + count * GLYPH {
        return Err(bad(
            &name,
            format!(
                "{count} glyphs at {glyphs_at:#x} do not end at the profiles ({profiles_at:#x})"
            ),
        ));
    }
    let table = slice(data, glyphs_at, count * GLYPH, &name)?;
    let profile = |offset: u32| -> Result<Option<Vec<i8>>> {
        if offset == 0 {
            return Ok(None);
        }
        let rows = slice(data, offset as usize, profile_rows as usize, &name)?;
        Ok(Some(rows.iter().map(|&b| b as i8).collect()))
    };
    let mut glyphs = Vec::with_capacity(count);
    for (i, r) in table.as_chunks::<GLYPH>().0.iter().enumerate() {
        if r.iter().all(|&b| b == 0) {
            glyphs.push(None);
            continue;
        }
        glyphs.push(Some(Glyph {
            code: first + i as u16,
            left: r[0] as i8,
            top: r[1] as i8,
            width: r[2],
            height: r[3],
            advance: r[4],
            x: u16_at(r, 0x08)?,
            y: u16_at(r, 0x0A)?,
            left_profile: profile(u32_at(r, 0x0C)?)?,
            right_profile: profile(u32_at(r, 0x10)?)?,
        }));
    }
    let texture = Tex1::parse(data.get(set..).unwrap_or_default())
        .map_err(|error| bad(&name, error.to_string()))?;
    Ok(Font {
        first,
        last,
        size: record[0x0C],
        line_height: record[0x0D],
        ascent: record[0x0E] as i8,
        profile_rows,
        kanji_width: record[0x10],
        kanji_height: record[0x11],
        kanji_x: record[0x12] as i8,
        kanji_y: record[0x13] as i8,
        wide_step: record[0x14],
        pair_spacing: record[0x15],
        glyphs,
        texture,
        name,
    })
}

fn slice<'a>(data: &'a [u8], at: usize, len: usize, font: &str) -> Result<&'a [u8]> {
    data.get(at..at + len)
        .ok_or_else(|| bad(font, format!("{len} bytes at {at:#x} past the file")))
}

fn bad(font: &str, detail: String) -> crate::Error {
    let font = if font.is_empty() {
        String::new()
    } else {
        format!(" {font}")
    };
    invalid(crate::tr!(
        "fonte FT01{font} inválida: {detail}",
        "invalid FT01 font{font}: {detail}"
    ))
}

fn u16_at(data: &[u8], at: usize) -> Result<u16> {
    Ok(u16::from_le_bytes(
        slice(data, at, 2, "")?.try_into().unwrap(),
    ))
}

fn u32_at(data: &[u8], at: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        slice(data, at, 4, "")?.try_into().unwrap(),
    ))
}
