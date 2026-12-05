//! The Gaiji icons drawn as vectors of our own (#263): `system.Gaiji` holds 38 button and
//! symbol icons (SELECT, START, the shoulder buttons and triggers, the four face buttons,
//! `Cr.`, the arrows, the note) that no text font has, so method B has nothing to draw them
//! from. Each icon is made here of plain shapes (discs, rounded rectangles, triangles,
//! strokes) placed where the original's are, measured on the US atlas in box texels, and
//! its lettering is set in Helvetica Neue, fitted by score to the original's letters like
//! method B's glyphs.
//!
//! An icon is a fill on the sample grid, its level per sample (1, or the dimmed arrow
//! halves' 0.65), with holes cut where the original draws black inside it (the face
//! symbols, the badges' letters): the rim grown around the fill covers a thin hole, as it
//! does in the original. The rim is grown and drawn as for the text fonts
//! ([`sharp::draw`]). An icon that has no drawing here, or whose drawing does not match the
//! original's (another disc), is left to method A and the report names it.

use crate::Result;
use crate::font::{Font, Glyph};
use crate::gsmem::Atlas4;
use crate::outline::{Face, Outline};
use crate::sharp::{self, Filter, GRID, Levels, OutlineFit, PAD, RebuiltFont, Shape};

/// The dimmed half of an arrow pair: the plain CLUT's entry 9 (alpha 0x53) on the US disc.
const DIM: f32 = 83.0 / 128.0;
/// Below this soft overlap with the original's coverage an icon is not taken for it.
pub const MIN_ICON_SCORE: f32 = 0.6;

type Point = (f32, f32);

/// The sample grid over a glyph's padded box, as `sharp` lays it out.
struct Canvas {
    columns: usize,
    rows: usize,
    /// The fill's coverage per sample.
    level: Vec<f32>,
    /// What the rim grows from: the fill and the parts drawn black on purpose.
    solid: Vec<bool>,
}

impl Canvas {
    fn new(glyph: &Glyph) -> Canvas {
        let (columns, rows) = (
            (glyph.width as usize + 2 * PAD) * GRID,
            (glyph.height as usize + 2 * PAD) * GRID,
        );
        Canvas {
            columns,
            rows,
            level: vec![0.0; columns * rows],
            solid: vec![false; columns * rows],
        }
    }

    /// The cells whose centre (box texels, x right, y down) passes `test`.
    fn mask(&self, test: impl Fn(f32, f32) -> bool) -> Vec<bool> {
        let g = GRID as f32;
        let pad = PAD as f32;
        (0..self.rows * self.columns)
            .map(|cell| {
                let x = ((cell % self.columns) as f32 + 0.5) / g - pad;
                let y = ((cell / self.columns) as f32 + 0.5) / g - pad;
                test(x, y)
            })
            .collect()
    }

    fn set(&mut self, mask: &[bool], level: f32, solid: bool) {
        for (cell, _) in mask.iter().enumerate().filter(|(_, m)| **m) {
            self.level[cell] = level;
            self.solid[cell] = solid;
        }
    }

    fn paint(&mut self, mask: &[bool], level: f32) {
        self.set(mask, level, true);
    }

    /// A hole: black where the rim grown around the fill covers it.
    fn cut(&mut self, mask: &[bool]) {
        self.set(mask, 0.0, false);
    }

    /// Black whatever its width (rim only).
    fn black(&mut self, mask: &[bool]) {
        self.set(mask, 0.0, true);
    }

    /// `mask` without the cells within `r` texels of its outside (erosion by a disc).
    fn erode(&self, mask: &[bool], r: f32) -> Vec<bool> {
        let outside: Vec<bool> = mask.iter().map(|m| !m).collect();
        let d = sharp::distance_squared(&outside, self.columns, self.rows);
        let limit = (r * GRID as f32).powi(2);
        d.iter().map(|&d| d > limit).collect()
    }

    /// `mask` grown by `r` texels (dilation by a disc).
    fn dilate(&self, mask: &[bool], r: f32) -> Vec<bool> {
        let d = sharp::distance_squared(mask, self.columns, self.rows);
        let limit = (r * GRID as f32).powi(2);
        d.iter().map(|&d| d <= limit).collect()
    }

    /// `mask` with its convex corners rounded to radius `r` (opening).
    fn round(&self, mask: &[bool], r: f32) -> Vec<bool> {
        self.dilate(&self.erode(mask, r), r)
    }

    /// The band of `mask` within `width` texels of its outside.
    fn band(&self, mask: &[bool], width: f32) -> Vec<bool> {
        let inner = self.erode(mask, width);
        mask.iter().zip(&inner).map(|(&m, &i)| m && !i).collect()
    }
}

fn union(a: &[bool], b: &[bool]) -> Vec<bool> {
    a.iter().zip(b).map(|(&a, &b)| a || b).collect()
}

/// Inside a polygon (even-odd rule).
fn in_polygon(points: &[Point], x: f32, y: f32) -> bool {
    let mut inside = false;
    for i in 0..points.len() {
        let (a, b) = (points[i], points[(i + 1) % points.len()]);
        if (a.1 > y) != (b.1 > y) && x < a.0 + (y - a.1) * (b.0 - a.0) / (b.1 - a.1) {
            inside = !inside;
        }
    }
    inside
}

fn in_round_rect((x0, y0, x1, y1): (f32, f32, f32, f32), r: f32, x: f32, y: f32) -> bool {
    let dx = (x0 + r - x).max(x - (x1 - r)).max(0.0);
    let dy = (y0 + r - y).max(y - (y1 - r)).max(0.0);
    x >= x0 && x <= x1 && y >= y0 && y <= y1 && dx * dx + dy * dy <= r * r
}

fn in_disc((cx, cy): Point, r: f32, x: f32, y: f32) -> bool {
    (x - cx).powi(2) + (y - cy).powi(2) <= r * r
}

/// Squared distance from a point to the segment a-b, and where along it (0..1).
fn to_segment(a: Point, b: Point, x: f32, y: f32) -> (f32, f32) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let t = (((x - a.0) * dx + (y - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    let (px, py) = (a.0 + t * dx, a.1 + t * dy);
    ((x - px).powi(2) + (y - py).powi(2), t)
}

/// Text set in the faces given, fitted by score to `cov` (the original's letters only):
/// the mask on the glyph's sample grid and the fit's score.
fn text(
    faces: &[ttf_parser::Face],
    texts: &[&str],
    glyph: &Glyph,
    cov: &[f32],
) -> Option<(Vec<bool>, f32)> {
    let mut candidates = Vec::new();
    for face in faces {
        for text in texts {
            for spacing in [0.9, 1.0, 1.1, 1.2] {
                candidates.extend(Outline::of_text(face, text, spacing));
            }
        }
    }
    let (i, place, score) = sharp::search(&candidates, glyph, cov)?;
    let (inside, ..) = sharp::outline_shape(&candidates[i], glyph, cov, place, GRID);
    Some((inside, score))
}

/// The original's coverage kept where `keep` (box texel x, y) says, as white letters or
/// `black` ones (holes in the icon). Black shows only in the outlined variant, whose grey
/// for a partly covered texel is far lighter than its coverage (0.32 is 0xA8): a black
/// letter is fitted to how dark the original shows there, or it comes out bolder.
fn letters(
    original: &[f32],
    levels: &Levels,
    glyph: &Glyph,
    black: bool,
    keep: impl Fn(usize, usize) -> bool,
) -> Vec<f32> {
    let w = glyph.width as usize;
    original
        .iter()
        .enumerate()
        .map(|(i, &c)| match (keep(i % w, i / w), black) {
            (false, _) => 0.0,
            (true, true) => 1.0 - levels.grey_at(c),
            (true, false) => c,
        })
        .collect()
}

/// The two arrows of a pair (horizontal or vertical), each at its level.
fn arrows(canvas: &mut Canvas, vertical: bool, levels: (f32, f32)) {
    // The left (top) arrow of an 18 x 14 box: a right-angled triangle pointing out, cut
    // flat 1.4 texels short of the box's middle (where the original shows black from, its
    // coverage says 1.73: see `letters`); the other one mirrored.
    let first = [
        (1.0, 7.0),
        (7.27, 0.73),
        (7.6, 0.73),
        (7.6, 13.27),
        (7.27, 13.27),
    ];
    let swap = |(x, y): Point| if vertical { (y, x) } else { (x, y) };
    let mirror = |(x, y): Point| (18.0 - x, y);
    for (n, level) in [levels.0, levels.1].into_iter().enumerate() {
        let points: Vec<Point> = first
            .iter()
            .map(|&p| swap(if n == 0 { p } else { mirror(p) }))
            .collect();
        let mask = canvas.mask(|x, y| in_polygon(&points, x, y));
        let mask = canvas.round(&mask, 0.3);
        canvas.paint(&mask, level);
    }
    // Between them the original is black all along, wider than two rims.
    let (a, b) = (swap((7.6, 0.73)), swap((10.4, 13.27)));
    let bar = canvas.mask(|x, y| x >= a.0 && x <= b.0 && y >= a.1 && y <= b.1);
    canvas.black(&bar);
}

/// The PS2's face buttons: a disc with its symbol cut out.
enum Symbol {
    Cross,
    Square,
    Circle,
    Triangle,
}

fn face_button(canvas: &mut Canvas, symbol: Symbol) {
    let disc = canvas.mask(|x, y| in_disc((9.85, 9.95), 8.5, x, y));
    canvas.paint(&disc, 1.0);
    // The symbols' strokes as wide as they show black in the outlined variant (see
    // `letters`), between that and their coverage.
    let hole = match symbol {
        Symbol::Cross => {
            let (c, d, half, r) = ((10.0, 10.0), (0.64, 0.77), 5.4, 0.95);
            let ends = |sx: f32| {
                (
                    (c.0 - sx * d.0 * half, c.1 - d.1 * half),
                    (c.0 + sx * d.0 * half, c.1 + d.1 * half),
                )
            };
            let ((a0, b0), (a1, b1)) = (ends(1.0), ends(-1.0));
            canvas.mask(|x, y| {
                to_segment(a0, b0, x, y).0 <= r * r || to_segment(a1, b1, x, y).0 <= r * r
            })
        }
        Symbol::Square => {
            let outer = canvas.mask(|x, y| (5.0..=15.0).contains(&x) && (5.0..=15.0).contains(&y));
            canvas.band(&outer, 1.6)
        }
        Symbol::Circle => canvas.mask(|x, y| {
            let d = ((x - 10.0).powi(2) + (y - 10.0).powi(2)).sqrt();
            (4.35..=6.15).contains(&d)
        }),
        Symbol::Triangle => {
            let points = [(9.85, 2.9), (3.6, 14.0), (16.1, 14.0)];
            let outer = canvas.mask(|x, y| in_polygon(&points, x, y));
            canvas.band(&outer, 1.5)
        }
    };
    canvas.cut(&hole);
}

/// The trigger (L2 / R2) seen from the front: a dome over a narrower foot, the dome's
/// middle at `cx`.
fn trigger(canvas: &mut Canvas, cx: f32) {
    let (x0, x1, top, ledge) = (cx - 9.4, cx + 9.4, 10.95, 16.27);
    let (rx, ry) = (6.5, 4.5);
    let dome = canvas.mask(|x, y| {
        if x < x0 || x > x1 || y < top || y > ledge {
            return false;
        }
        // Elliptical upper corners.
        let ex = (x0 + rx - x).max(x - (x1 - rx)).max(0.0) / rx;
        let ey = (top + ry - y).max(0.0) / ry;
        ex * ex + ey * ey <= 1.0
    });
    let dome = canvas.round(&dome, 0.5);
    let foot = canvas.mask(|x, y| in_round_rect((4.94, 15.5, 17.0, 19.06), 0.3, x, y));
    canvas.paint(&union(&dome, &foot), 1.0);
}

/// START's arrow-like button, moved by `shift`.
fn start_button(canvas: &mut Canvas, (dx, dy): Point) {
    let points = [
        (4.2 + dx, 1.4 + dy),
        (4.2 + dx, 11.7 + dy),
        (24.0 + dx, 6.63 + dy),
    ];
    let mask = canvas.mask(|x, y| in_polygon(&points, x, y));
    let mask = canvas.round(&mask, 1.3);
    canvas.paint(&mask, 1.0);
}

fn note(canvas: &mut Canvas) {
    // The head: an ellipse tilted up to the right.
    let (c, a, b, angle) = ((3.45, 12.35), 3.0f32, 1.95f32, -28f32.to_radians());
    let (sin, cos) = angle.sin_cos();
    let head = canvas.mask(|x, y| {
        let (px, py) = (x - c.0, y - c.1);
        let (u, v) = (px * cos + py * sin, -px * sin + py * cos);
        (u / a).powi(2) + (v / b).powi(2) <= 1.0
    });
    let stem = canvas.mask(|x, y| (5.0..=6.6).contains(&x) && (1.0..=12.3).contains(&y));
    // The flag: a stroke along a curve from the stem's top, out to the right and back
    // towards the stem, thinning as it goes.
    let curve: Vec<Point> = (0..=16)
        .map(|k| {
            let t = k as f32 / 16.0;
            let (p0, p1, p2) = ((6.2, 2.6), (12.5, 6.0), (7.4, 10.3));
            let u = 1.0 - t;
            (
                u * u * p0.0 + 2.0 * u * t * p1.0 + t * t * p2.0,
                u * u * p0.1 + 2.0 * u * t * p1.1 + t * t * p2.1,
            )
        })
        .collect();
    let flag = canvas.mask(|x, y| {
        (0..curve.len() - 1).any(|k| {
            let (d, t) = to_segment(curve[k], curve[k + 1], x, y);
            let along = (k as f32 + t) / (curve.len() - 1) as f32;
            let half = (2.2 + (1.0 - 2.2) * along) / 2.0;
            d <= half * half
        })
    });
    canvas.paint(&union(&union(&head, &stem), &flag), 1.0);
}

/// What an icon is made of, by code (the same on the US disc's `font/system.fnt`; the
/// codes 0x61-0x6d repeat 0x31-0x3d, START and SELECT with other lettering).
enum Icon {
    /// The d-pad: a plus sign.
    Plus,
    /// Two arrows pointing apart, left / right or up / down, and their levels.
    Arrows {
        vertical: bool,
        levels: (f32, f32),
    },
    /// A big triangle pointing right.
    Play,
    Start {
        shift: Point,
    },
    /// SELECT's rectangle and its corner radius, and the rows of its lettering.
    Select {
        rect: (f32, f32, f32, f32),
        r: f32,
        text: (usize, usize),
    },
    Face(Symbol),
    /// The credits sign.
    Credits,
    /// A shoulder button with its name in black.
    Badge(&'static str),
    /// A trigger with its letter above, the dome's middle at `cx`.
    Trigger {
        letter: &'static str,
        cx: f32,
    },
    Note,
}

fn icon(code: u16) -> Option<((u8, u8), Icon)> {
    use Icon::*;
    let full = (1.0, 1.0);
    Some(match code {
        0x2a | 0x45 => ((14, 14), Plus),
        0x2b | 0x46 => (
            (18, 14),
            Arrows {
                vertical: false,
                levels: full,
            },
        ),
        0x41 => (
            (18, 14),
            Arrows {
                vertical: false,
                levels: (1.0, DIM),
            },
        ),
        0x42 => (
            (18, 14),
            Arrows {
                vertical: false,
                levels: (DIM, 1.0),
            },
        ),
        0x2c | 0x47 => (
            (14, 18),
            Arrows {
                vertical: true,
                levels: full,
            },
        ),
        0x43 => (
            (14, 18),
            Arrows {
                vertical: true,
                levels: (1.0, DIM),
            },
        ),
        0x44 => (
            (14, 18),
            Arrows {
                vertical: true,
                levels: (DIM, 1.0),
            },
        ),
        0x48 => ((20, 15), Play),
        0x31 => ((24, 20), Start { shift: (0.0, 0.0) }),
        0x61 => (
            (26, 20),
            Start {
                shift: (1.0, -0.75),
            },
        ),
        0x32 => (
            (28, 19),
            Select {
                rect: (7.0, 1.0, 21.0, 9.0),
                r: 0.8,
                text: (10, 19),
            },
        ),
        0x62 => (
            (30, 20),
            Select {
                rect: (8.0, 1.0, 22.0, 9.27),
                r: 1.0,
                text: (11, 20),
            },
        ),
        0x33 | 0x63 => ((20, 20), Face(Symbol::Triangle)),
        0x34 | 0x64 => ((20, 20), Face(Symbol::Circle)),
        0x35 | 0x65 => ((20, 20), Face(Symbol::Cross)),
        0x36 | 0x66 => ((20, 20), Face(Symbol::Square)),
        0x3d | 0x6d => ((20, 20), Credits),
        0x37 | 0x67 => ((24, 14), Badge("L1")),
        0x38 | 0x68 => ((24, 14), Badge("R1")),
        0x39 | 0x69 => ((24, 14), Badge("L2")),
        0x3a | 0x6a => ((24, 14), Badge("R2")),
        0x3b | 0x6b => (
            (22, 20),
            Trigger {
                letter: "L",
                cx: 10.98,
            },
        ),
        0x3c | 0x6c => (
            (21, 20),
            Trigger {
                letter: "R",
                cx: 10.9,
            },
        ),
        0x6e => ((12, 16), Note),
        _ => return None,
    })
}

/// The icon's fill on its sample grid, `None` when it has no drawing here, its box is not
/// the one measured, or its lettering has no face.
fn draw_icon(
    glyph: &Glyph,
    original: &[f32],
    levels: &Levels,
    faces: &[ttf_parser::Face],
) -> Option<Canvas> {
    let (size, icon) = icon(glyph.code)?;
    if (glyph.width, glyph.height) != size {
        return None;
    }
    let mut canvas = Canvas::new(glyph);
    let lettering =
        |canvas: &mut Canvas, texts: &[&str], black: bool, keep: &dyn Fn(usize, usize) -> bool| {
            let cov = letters(original, levels, glyph, black, keep);
            let (mask, _) = text(faces, texts, glyph, &cov)?;
            if black {
                canvas.cut(&mask);
            } else {
                canvas.paint(&mask, 1.0);
            }
            Some(())
        };
    match icon {
        Icon::Plus => {
            let mask = canvas.mask(|x, y| {
                ((6.0..=8.0).contains(&x) && (1.0..=13.0).contains(&y))
                    || ((1.0..=13.0).contains(&x) && (6.0..=8.0).contains(&y))
            });
            canvas.paint(&mask, 1.0);
        }
        Icon::Arrows { vertical, levels } => arrows(&mut canvas, vertical, levels),
        Icon::Play => {
            let points = [(1.35, 0.52), (1.35, 14.48), (19.5, 7.5)];
            let mask = canvas.mask(|x, y| in_polygon(&points, x, y));
            let mask = canvas.round(&mask, 0.6);
            canvas.paint(&mask, 1.0);
        }
        Icon::Start { shift } => {
            start_button(&mut canvas, shift);
            lettering(&mut canvas, &["START"], false, &|_, y| y >= 12)?;
        }
        Icon::Select { rect, r, text } => {
            let mask = canvas.mask(|x, y| in_round_rect(rect, r, x, y));
            canvas.paint(&mask, 1.0);
            lettering(&mut canvas, &["SELECT"], false, &|_, y| {
                (text.0..text.1).contains(&y)
            })?;
        }
        Icon::Face(symbol) => face_button(&mut canvas, symbol),
        Icon::Credits => {
            let (c, r) = ((9.97, 9.97), 9.03);
            let disc = canvas.mask(|x, y| in_disc(c, r, x, y));
            canvas.paint(&disc, 1.0);
            lettering(&mut canvas, &["Cr."], true, &|x, y| {
                in_disc(c, 8.0, x as f32 + 0.5, y as f32 + 0.5)
            })?;
        }
        Icon::Badge(name) => {
            let mask = canvas.mask(|x, y| in_round_rect((1.73, 1.0, 22.21, 13.0), 1.6, x, y));
            canvas.paint(&mask, 1.0);
            lettering(&mut canvas, &[name], true, &|x, y| {
                (2..22).contains(&x) && (2..12).contains(&y)
            })?;
        }
        Icon::Trigger { letter, cx } => {
            trigger(&mut canvas, cx);
            lettering(&mut canvas, &[letter], false, &|_, y| y < 10)?;
        }
        Icon::Note => note(&mut canvas),
    }
    Some(canvas)
}

/// Soft overlap (sum of min over sum of max) of the drawn fill at 1x with the original's.
fn score(canvas: &Canvas, glyph: &Glyph, original: &[f32]) -> f32 {
    let (w, h) = (glyph.width as usize, glyph.height as usize);
    let per = 1.0 / (GRID * GRID) as f32;
    let (mut low, mut high) = (0.0, 0.0);
    for ty in 0..h {
        for tx in 0..w {
            let mut c = 0.0;
            for sy in 0..GRID {
                let row = ((PAD + ty) * GRID + sy) * canvas.columns + (PAD + tx) * GRID;
                c += canvas.level[row..row + GRID].iter().sum::<f32>();
            }
            let (a, b) = (c * per, original[ty * w + tx]);
            low += a.min(b);
            high += a.max(b);
        }
    }
    if high > 0.0 { low / high } else { 0.0 }
}

/// Every drawn glyph of the Gaiji font as our own vectors, its lettering in `faces` (the
/// first that has the letters fits best by score); a glyph with no drawing, or one below
/// [`MIN_ICON_SCORE`], falls back to method A. The fit reports the mean score, the codes
/// left to A and every code's score.
pub fn rebuild_icons(
    font: &Font,
    atlas: &Atlas4,
    faces: &[Face],
) -> Result<(RebuiltFont, f32, OutlineFit)> {
    let levels = Levels::from_cluts(&atlas.cluts)?;
    let parsed: Vec<ttf_parser::Face> = faces.iter().map(Face::parsed).collect::<Result<_>>()?;
    let (mut fallback, mut scores) = (Vec::new(), Vec::new());
    // Each glyph's shape (what the rim grows from) and its fill levels (`None`: method A).
    let mut shapes: Vec<(&Glyph, Shape)> = Vec::new();
    let mut fills: Vec<Option<Vec<f32>>> = Vec::new();
    for glyph in font.pictures() {
        let (original, _) = sharp::original_coverage(atlas, &levels, glyph);
        let canvas = draw_icon(glyph, &original, &levels, &parsed)
            .map(|c| (score(&c, glyph, &original), c))
            .filter(|(s, _)| *s >= MIN_ICON_SCORE);
        match canvas {
            Some((s, canvas)) => {
                scores.push((glyph.code, s));
                let shape = sharp::shape_of(canvas.solid, canvas.columns, canvas.rows);
                shapes.push((glyph, shape));
                fills.push(Some(canvas.level));
            }
            None => {
                fallback.push(glyph.code);
                shapes.push((
                    glyph,
                    sharp::shape(atlas, &levels, glyph, Filter::CatmullRom),
                ));
                fills.push(None);
            }
        }
    }
    let growth = sharp::rim_growth(&shapes, atlas, &levels);
    let rebuilt = shapes
        .iter()
        .zip(&fills)
        .map(|((g, s), level)| {
            (
                g.code,
                sharp::draw(&s.inside, level.as_deref(), s.columns, g, growth),
            )
        })
        .collect();
    let fit = OutlineFit {
        scale: 1.0,
        stretch: 1.0,
        bold: 0.0,
        weight: 1.0,
        score: scores.iter().map(|s| s.1).sum::<f32>() / scores.len().max(1) as f32,
        fallback,
        scores,
        free: Vec::new(),
        characters: Vec::new(),
    };
    Ok((rebuilt, growth, fit))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polygon_and_round_rect() {
        let tri = [(0.0, 0.0), (4.0, 0.0), (0.0, 4.0)];
        assert!(in_polygon(&tri, 1.0, 1.0));
        assert!(!in_polygon(&tri, 3.0, 3.0));
        let rect = (0.0, 0.0, 10.0, 6.0);
        assert!(in_round_rect(rect, 2.0, 5.0, 3.0));
        assert!(in_round_rect(rect, 2.0, 0.5, 3.0));
        assert!(!in_round_rect(rect, 2.0, 0.1, 0.1));
    }

    #[test]
    fn a_band_is_as_wide_as_asked() {
        let glyph = Glyph {
            code: 0x36,
            left: 0,
            top: 0,
            width: 20,
            height: 20,
            advance: 20,
            x: 0,
            y: 0,
            left_profile: None,
            right_profile: None,
        };
        let canvas = Canvas::new(&glyph);
        let square = canvas.mask(|x, y| (5.0..=15.0).contains(&x) && (5.0..=15.0).contains(&y));
        let band = canvas.band(&square, 2.0);
        // Along the middle row: 2 texels of band each side of a 6-texel middle.
        let row = (PAD * GRID + 10 * GRID) * canvas.columns;
        let cells = band[row..row + canvas.columns]
            .iter()
            .filter(|&&b| b)
            .count();
        assert!((cells as f32 / GRID as f32 - 4.0).abs() < 0.2, "{cells}");
    }
}
