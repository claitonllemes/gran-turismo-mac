//! Method B of the sharp fonts (#242): glyph shapes from an outline font
//! (TrueType or OpenType) instead of the game's bitmap, for fonts where
//! rebuilding the bitmap's contour (method A) still shows bumps.
//!
//! The font is read from the player's Mac at generation time; nothing of it
//! is bundled, except Outfit (SIL OFL, the launcher's own font), which the
//! Outfit set (#262) draws from. Outlines are flattened into polygons in font
//! units (y up) and filled with the non-zero rule on a sample grid.

use std::path::Path;

use crate::{Result, invalid};

/// Segments per quadratic or cubic curve: at 4x a GT4 glyph is under 150 px,
/// so a curve's chord error is far below a sample.
const CURVE_STEPS: usize = 16;

pub struct Face {
    data: Vec<u8>,
    index: u32,
}

impl Face {
    /// The first face of the file.
    pub fn open(path: &Path) -> Result<Face> {
        Face::open_index(path, 0)
    }

    /// Face `index` of a font file (a collection, `.ttc`, holds several).
    pub fn open_index(path: &Path, index: u32) -> Result<Face> {
        let face = Face {
            data: std::fs::read(path)?,
            index,
        };
        face.parsed()?;
        Ok(face)
    }

    /// The first face of a font held in memory (the Outfit faces built into the program, #262).
    pub fn from_bytes(data: &[u8]) -> Result<Face> {
        let face = Face {
            data: data.to_vec(),
            index: 0,
        };
        face.parsed()?;
        Ok(face)
    }

    /// How many faces the font file holds (1 unless it is a collection).
    pub fn count(path: &Path) -> u32 {
        std::fs::read(path)
            .ok()
            .and_then(|data| ttf_parser::fonts_in_collection(&data))
            .unwrap_or(1)
    }

    /// The face of a font file whose PostScript name is `name` (a collection's
    /// order is not something to rely on across macOS versions).
    pub fn open_named(path: &Path, name: &str) -> Result<Option<Face>> {
        let data = std::fs::read(path)?;
        for index in 0..ttf_parser::fonts_in_collection(&data).unwrap_or(1) {
            let Ok(face) = ttf_parser::Face::parse(&data, index) else {
                continue;
            };
            if post_script_name(&face) == name {
                return Ok(Some(Face { data, index }));
            }
        }
        Ok(None)
    }

    /// The face's PostScript name, for reports and for [`Face::open_named`].
    pub fn post_script_name(&self) -> String {
        self.parsed()
            .map(|face| post_script_name(&face))
            .unwrap_or_default()
    }

    /// The face's family and style names, for reports.
    pub fn name(&self) -> String {
        let Ok(face) = self.parsed() else {
            return String::new();
        };
        let get = |id| {
            face.names()
                .into_iter()
                .find(|n| n.name_id == id && n.is_unicode())
                .and_then(|n| n.to_string())
        };
        format!(
            "{} {}",
            get(ttf_parser::name_id::FAMILY).unwrap_or_default(),
            get(ttf_parser::name_id::SUBFAMILY).unwrap_or_default()
        )
    }

    pub fn parsed(&self) -> Result<ttf_parser::Face<'_>> {
        ttf_parser::Face::parse(&self.data, self.index).map_err(|error| {
            invalid(crate::tr!(
                "fonte de contorno ilegível: {error}",
                "unreadable outline font: {error}"
            ))
        })
    }
}

/// The PostScript name: Unicode and Windows names decode as UTF-16, the
/// Macintosh ones are plain ASCII for these.
fn post_script_name(face: &ttf_parser::Face) -> String {
    face.names()
        .into_iter()
        .filter(|n| n.name_id == ttf_parser::name_id::POST_SCRIPT_NAME)
        .find_map(|n| {
            n.to_string().or_else(|| {
                n.name
                    .is_ascii()
                    .then(|| String::from_utf8_lossy(n.name).into_owned())
            })
        })
        .unwrap_or_default()
}

/// A glyph's outline as closed polygons, font units, y up.
#[derive(Debug, Clone, Default)]
pub struct Outline {
    pub contours: Vec<Vec<(f32, f32)>>,
}

impl Outline {
    /// The outline of `ch`, `None` when the font has no glyph for it or the
    /// glyph is empty.
    pub fn of(face: &ttf_parser::Face, ch: char) -> Option<Outline> {
        let id = face.glyph_index(ch)?;
        let mut builder = Builder::default();
        face.outline_glyph(id, &mut builder)?;
        builder.close();
        let outline = Outline {
            contours: builder.contours,
        };
        (outline.area().abs() > 0.0).then_some(outline)
    }

    /// Several characters side by side at `spacing` times the font's
    /// advances (no kerning), as one outline; `None` if any is missing.
    pub fn of_text(face: &ttf_parser::Face, text: &str, spacing: f32) -> Option<Outline> {
        let mut out = Outline::default();
        let mut pen = 0.0;
        for ch in text.chars() {
            let id = face.glyph_index(ch)?;
            // A space has no outline, only its advance.
            if !ch.is_whitespace() {
                let glyph = Outline::of(face, ch)?;
                out.contours.extend(
                    glyph
                        .contours
                        .into_iter()
                        .map(|c| c.into_iter().map(|(x, y)| (x + pen, y)).collect()),
                );
            }
            pen += face.glyph_hor_advance(id)? as f32 * spacing;
        }
        Some(out)
    }

    /// The outline without its rightmost `n` contours (by their centre),
    /// e.g. `%` from `‰` without the last ring (outline and counter).
    pub fn without_right(&self, n: usize) -> Outline {
        let mut contours = self.contours.clone();
        let centre = |c: &Vec<(f32, f32)>| c.iter().map(|p| p.0).sum::<f32>() / c.len() as f32;
        contours.sort_by(|a, b| centre(a).total_cmp(&centre(b)));
        contours.truncate(contours.len().saturating_sub(n));
        Outline { contours }
    }

    /// Signed area (non-zero rule, holes wound the other way) in font units².
    pub fn area(&self) -> f32 {
        self.edges()
            .map(|((x0, y0), (x1, y1))| x0 * y1 - x1 * y0)
            .sum::<f32>()
            / 2.0
    }

    /// The centre of the filled area.
    pub fn centroid(&self) -> (f32, f32) {
        let (mut a, mut cx, mut cy) = (0.0f64, 0.0f64, 0.0f64);
        for ((x0, y0), (x1, y1)) in self.edges() {
            let (x0, y0, x1, y1) = (x0 as f64, y0 as f64, x1 as f64, y1 as f64);
            let cross = x0 * y1 - x1 * y0;
            a += cross;
            cx += (x0 + x1) * cross;
            cy += (y0 + y1) * cross;
        }
        ((cx / (3.0 * a)) as f32, (cy / (3.0 * a)) as f32)
    }

    /// Bounds (x0, y0, x1, y1) in font units.
    pub fn bounds(&self) -> (f32, f32, f32, f32) {
        let points = self.contours.iter().flatten();
        points.fold(
            (f32::MAX, f32::MAX, f32::MIN, f32::MIN),
            |(a, b, c, d), &(x, y)| (a.min(x), b.min(y), c.max(x), d.max(y)),
        )
    }

    fn edges(&self) -> impl Iterator<Item = ((f32, f32), (f32, f32))> + '_ {
        self.contours.iter().flat_map(|contour| {
            (0..contour.len()).map(move |i| (contour[i], contour[(i + 1) % contour.len()]))
        })
    }

    /// Fills the outline on a `columns` x `rows` grid of unit samples, a
    /// sample inside when its centre is (non-zero rule). `map` takes a point
    /// in font units to grid coordinates (x right, y down).
    pub fn fill(
        &self,
        columns: usize,
        rows: usize,
        map: impl Fn(f32, f32) -> (f32, f32),
    ) -> Vec<bool> {
        let edges: Vec<((f32, f32), (f32, f32))> = self
            .edges()
            .map(|(a, b)| (map(a.0, a.1), map(b.0, b.1)))
            .filter(|(a, b)| a.1 != b.1)
            .collect();
        let mut inside = vec![false; columns * rows];
        let mut crossings: Vec<(f32, i32)> = Vec::new();
        for row in 0..rows {
            let y = row as f32 + 0.5;
            crossings.clear();
            for &((x0, y0), (x1, y1)) in &edges {
                if (y0 <= y && y < y1) || (y1 <= y && y < y0) {
                    let x = x0 + (y - y0) * (x1 - x0) / (y1 - y0);
                    crossings.push((x, if y1 > y0 { 1 } else { -1 }));
                }
            }
            crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut winding = 0;
            for pair in crossings.windows(2) {
                winding += pair[0].1;
                if winding == 0 {
                    continue;
                }
                // Samples whose centre x + 0.5 lies in [start, end).
                let start = (pair[0].0 - 0.5).ceil().max(0.0) as usize;
                let end = ((pair[1].0 - 0.5).ceil().max(0.0) as usize).min(columns);
                for cell in &mut inside[row * columns + start.min(end)..row * columns + end] {
                    *cell = true;
                }
            }
        }
        inside
    }
}

#[derive(Default)]
struct Builder {
    contours: Vec<Vec<(f32, f32)>>,
    current: Vec<(f32, f32)>,
}

impl Builder {
    fn last(&self) -> (f32, f32) {
        *self.current.last().unwrap_or(&(0.0, 0.0))
    }

    fn close(&mut self) {
        if self.current.len() > 2 {
            self.contours.push(std::mem::take(&mut self.current));
        }
        self.current.clear();
    }
}

impl ttf_parser::OutlineBuilder for Builder {
    fn move_to(&mut self, x: f32, y: f32) {
        self.close();
        self.current.push((x, y));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.current.push((x, y));
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (x0, y0) = self.last();
        for i in 1..=CURVE_STEPS {
            let t = i as f32 / CURVE_STEPS as f32;
            let u = 1.0 - t;
            self.current.push((
                u * u * x0 + 2.0 * u * t * x1 + t * t * x,
                u * u * y0 + 2.0 * u * t * y1 + t * t * y,
            ));
        }
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (x0, y0) = self.last();
        for i in 1..=CURVE_STEPS {
            let t = i as f32 / CURVE_STEPS as f32;
            let u = 1.0 - t;
            let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            self.current.push((
                a * x0 + b * x1 + c * x2 + d * x,
                a * y0 + b * y1 + c * y2 + d * y,
            ));
        }
    }

    fn close(&mut self) {
        Builder::close(self);
    }
}

/// The character a GT4 font code stands for: Latin-1, with 0x80..0x9F as
/// Windows-1252 and 0x100..0x17F as Unicode's Latin Extended-A.
pub fn code_char(code: u16) -> Option<char> {
    const CP1252: [u16; 32] = [
        0x20AC, 0, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039,
        0x0152, 0, 0x017D, 0, 0, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC,
        0x2122, 0x0161, 0x203A, 0x0153, 0, 0x017E, 0x0178,
    ];
    let unicode = match code {
        0x80..=0x9F => CP1252[code as usize - 0x80],
        0x21..=0x7E | 0xA1..=0x17F => code,
        _ => 0,
    };
    char::from_u32(unicode as u32).filter(|_| unicode != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(x0: f32, y0: f32, size: f32, clockwise: bool) -> Vec<(f32, f32)> {
        let mut c = vec![
            (x0, y0),
            (x0 + size, y0),
            (x0 + size, y0 + size),
            (x0, y0 + size),
        ];
        if clockwise {
            c.reverse();
        }
        c
    }

    #[test]
    fn area_centroid_and_hole() {
        let solid = Outline {
            contours: vec![square(0.0, 0.0, 10.0, false)],
        };
        assert_eq!(solid.area(), 100.0);
        assert_eq!(solid.centroid(), (5.0, 5.0));
        let ring = Outline {
            contours: vec![square(0.0, 0.0, 10.0, false), square(2.0, 2.0, 4.0, true)],
        };
        assert_eq!(ring.area(), 84.0);
    }

    #[test]
    fn fill_counts_samples_and_keeps_holes() {
        let ring = Outline {
            contours: vec![square(0.0, 0.0, 10.0, false), square(2.0, 2.0, 4.0, true)],
        };
        // One sample per font unit, y flipped.
        let inside = ring.fill(12, 12, |x, y| (x, 12.0 - y));
        assert_eq!(inside.iter().filter(|&&i| i).count(), 84);
        assert!(!inside[(12 - 3) * 12 + 3]); // in the hole
        assert!(inside[(12 - 1) * 12 + 1]);
        assert!(!inside[11]); // above the square
    }

    #[test]
    fn codes_to_characters() {
        assert_eq!(code_char(0x41), Some('A'));
        assert_eq!(code_char(0xE9), Some('é'));
        assert_eq!(code_char(0x80), Some('€'));
        assert_eq!(code_char(0x152), Some('Œ'));
        assert_eq!(code_char(0x81), None);
        assert_eq!(code_char(0x20), None);
    }
}
