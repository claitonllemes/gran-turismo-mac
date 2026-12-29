//! The race HUD's word pictures (#258), redrawn as text from an outline font (method B for
//! pictures): "Position", "Lap", "Best Lap" and "Last Lap" are not font glyphs in GT4 but small
//! 4-bit pictures in `race_display/gt4/US/display.gpb`, each a `Tex1` set whose PSMT4 buffer is
//! uploaded at its true size. They are found by the offset of their set (the disc is checked by
//! the SHA-256 of `CORE.GT4`, and the file is the US build's) and keyed like the font atlases, so
//! the renderer finds them by content.

use std::path::Path;

use crate::Result;
use crate::manifest::{self, Entry};
use crate::outline::Face;
use crate::sharp::{self, SCALE};
use crate::tex1::{PSMCT32, PSMT4, Tex1};
use crate::vol::Volume;

/// Where the US build keeps them.
pub const FILE: &str = "race_display/gt4/US/display.gpb";

/// The pictures: the text each one says and the offset of its `Tex1` set in [`FILE`], found by
/// matching the texels a New York race drew (`prep tex1-find`).
pub const LABELS: &[(&str, usize)] = &[
    ("Best Lap", 0x14b0),
    ("Lap", 0x2bf0),
    ("Last Lap", 0x2e80),
    ("Position", 0x3250),
];

/// Below this a face does not draw the picture's word: the picture stays as the game has it.
pub const MIN_SCORE: f32 = 0.6;

#[derive(Debug, Clone)]
pub struct Report {
    pub text: &'static str,
    pub score: f32,
    pub file: Option<String>,
}

/// Writes each picture at 4x as `<prefix>race_display.<n>.png` into `out` and returns their manifest
/// entries. A picture no face of `faces` fits is set in the `reserve` faces (the Outfit set's words
/// in Helvetica Neue rather than left soft).
pub fn generate(
    volume: &Volume,
    faces: &[&Face],
    reserve: &[&Face],
    prefix: &str,
    out: &Path,
) -> Result<(Vec<Entry>, Vec<Report>)> {
    let Some(file) = volume.find(FILE) else {
        return Ok((Vec::new(), Vec::new()));
    };
    let data = volume.read(file)?;
    let (mut entries, mut reports) = (Vec::new(), Vec::new());
    for (n, &(text, offset)) in LABELS.iter().enumerate() {
        let Some(picture) = data.get(offset..).and_then(Picture::read) else {
            reports.push(Report {
                text,
                score: 0.0,
                file: None,
            });
            continue;
        };
        let set = |faces: &[&Face]| {
            sharp::rebuild_label(
                &picture.indices,
                picture.width,
                picture.height,
                &picture.clut,
                text,
                faces,
            )
            .map(|redrawn| redrawn.filter(|(_, score)| *score >= MIN_SCORE))
        };
        let mut redrawn = set(faces)?;
        if redrawn.is_none() && !reserve.is_empty() {
            redrawn = set(reserve)?;
        }
        let Some((rgba, score)) = redrawn else {
            reports.push(Report {
                text,
                score: 0.0,
                file: None,
            });
            continue;
        };
        let name = format!("{prefix}race_display.{n}.png");
        std::fs::write(
            out.join(&name),
            crate::png::rgba(picture.width * SCALE, picture.height * SCALE, &rgba),
        )?;
        entries.push(Entry {
            psm: PSMT4,
            tw: picture.tw,
            th: picture.th,
            width: picture.width as u32,
            rows: picture.height as u32,
            region_key: manifest::region_key(&picture.indices),
            clut_key: manifest::clut_key(&picture.clut),
            scale: SCALE as u32,
            file: name.clone(),
        });
        reports.push(Report {
            text,
            score,
            file: Some(name),
        });
    }
    Ok((entries, reports))
}

/// A picture uploaded at its true size (a word here, the cursor in `cursor`) decoded: the texels the renderer reads over the texture's region and its CLUT.
pub(crate) struct Picture {
    pub(crate) indices: Vec<u8>,
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) tw: u8,
    pub(crate) th: u8,
    pub(crate) clut: [u32; 16],
}

impl Picture {
    pub(crate) fn read(data: &[u8]) -> Option<Picture> {
        let set = Tex1::parse(data).ok()?;
        let texture = set.textures.first().filter(|t| t.psm() == PSMT4)?;
        let (u, v) = texture.region();
        let (width, height) = (u.end as usize, v.end as usize);
        // The PSMT4 buffer at the texture's own block: a true-size T4 upload, linear nibbles,
        // low one first.
        let image = set
            .buffers
            .iter()
            .find(|b| b.dpsm == PSMT4 && b.dbp == texture.tbp())
            .filter(|b| b.width as usize >= width && b.height as usize >= height)?;
        let bytes = set.buffer_data(image);
        let indices = (0..height)
            .flat_map(|y| (0..width).map(move |x| y * image.width as usize + x))
            .map(|i| {
                if i % 2 == 0 {
                    bytes[i / 2] & 15
                } else {
                    bytes[i / 2] >> 4
                }
            })
            .collect();
        // The CLUT: the 8 x 2 PSMCT32 buffer at CBP, entry i at pixel i.
        let palette = set
            .buffers
            .iter()
            .find(|b| b.dpsm == PSMCT32 && b.dbp == texture.cbp() && b.width * b.height >= 16)?;
        let bytes = set.buffer_data(palette);
        let clut = std::array::from_fn(|i| {
            u32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap())
        });
        Some(Picture {
            indices,
            width,
            height,
            tw: texture.width().trailing_zeros() as u8,
            th: texture.height().trailing_zeros() as u8,
            clut,
        })
    }
}
