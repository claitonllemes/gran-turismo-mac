//! Method A of the sharp fonts (#242): each glyph's outline is rebuilt from
//! its anti-aliased bitmap and drawn again at 4x with anti-aliasing, in the
//! two CLUT variants the game draws fonts with.
//!
//! What a font texel says, the same in all eleven fonts of the US build: its
//! index has a fill coverage (the plain variant's alpha: white, 0x80 = full)
//! and whether it lies inside the rim (the outlined variant's opaque texels:
//! index 1 is rim only, black; the others are the fill over the rim, grey
//! 0x7F + alpha). So the rebuild is two shapes:
//!
//! - **Fill**: the 0.5 level line of the coverage, interpolated between texel
//!   centres (Catmull-Rom, or bilinear), sampled 4 x 4 per output pixel.
//!   For a straight edge the interpolated coverage crosses 0.5 where the
//!   edge is, so the line keeps the glyph's weight and shape.
//! - **Rim**: the fill grown by a distance per font, the one whose area
//!   matches the original rim texels over all glyphs.
//!
//! The plain variant is white with alpha = fill coverage; the outlined one is
//! opaque inside the rim, its grey taken from the font's own table of fill
//! coverage to grey (black where the fill does not reach).

use crate::font::{Font, Glyph};
use crate::gsmem::Atlas4;
use crate::{Result, invalid};

/// Output pixels per atlas texel.
pub const SCALE: usize = 4;
/// Samples per output pixel, per axis.
const SS: usize = 4;
/// Samples per atlas texel, per axis.
const GRID: usize = SCALE * SS;
/// Texels of empty margin around a glyph box while rebuilding.
const PAD: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    Bilinear,
    CatmullRom,
}

/// What each of the 16 indices means.
#[derive(Debug, Clone, PartialEq)]
pub struct Levels {
    /// Fill coverage, 0..1.
    pub fill: [f32; 16],
    /// Inside the rim (opaque in the outlined variant).
    pub rim: [bool; 16],
    /// The outlined variant's grey (0..1) as a function of fill coverage:
    /// points (coverage, grey) sorted by coverage, from (0, 0).
    pub grey: Vec<(f32, f32)>,
    /// Which of the CLUTs given is the plain variant (the other is outlined).
    pub plain: usize,
}

impl Levels {
    /// From the two CLUTs of a font (either order): the plain one is white
    /// with an alpha ramp, the outlined one opaque greys.
    pub fn from_cluts(cluts: &[[u32; 16]]) -> Result<Levels> {
        let alpha = |c: u32| c >> 24;
        let white = |clut: &[u32; 16]| {
            clut.iter()
                .all(|&c| alpha(c) == 0 || c & 0xFF_FFFF == 0xFF_FFFF)
        };
        let opaque = |clut: &[u32; 16]| clut.iter().all(|&c| matches!(alpha(c), 0 | 0x80));
        let plain_at = cluts.iter().position(white);
        let outlined = cluts.iter().find(|c| !white(c) && opaque(c));
        let (Some(plain_at), Some(outlined)) = (plain_at, outlined) else {
            return Err(invalid(crate::i18n::t(
                "a fonte não tem as duas variantes de CLUT (branca com alfa, cinzas opacos)",
                "the font lacks the two CLUT variants (white with alpha, opaque greys)",
            )));
        };
        let plain = &cluts[plain_at];
        let fill: [f32; 16] = std::array::from_fn(|i| (alpha(plain[i]) as f32 / 128.0).min(1.0));
        let rim: [bool; 16] = std::array::from_fn(|i| alpha(outlined[i]) == 0x80);
        let mut grey = vec![(0.0, 0.0)];
        for i in 0..16 {
            if rim[i] && fill[i] > 0.0 {
                grey.push((fill[i], (outlined[i] & 0xFF) as f32 / 255.0));
            }
        }
        grey.sort_by(|a, b| a.0.total_cmp(&b.0));
        grey.dedup_by(|a, b| a.0 == b.0);
        Ok(Levels {
            fill,
            rim,
            grey,
            plain: plain_at,
        })
    }

    pub fn grey_at(&self, coverage: f32) -> f32 {
        let points = &self.grey;
        let at = points.partition_point(|p| p.0 < coverage);
        if at == 0 {
            return points[0].1;
        }
        if at == points.len() {
            return points[at - 1].1;
        }
        let ((c0, g0), (c1, g1)) = (points[at - 1], points[at]);
        g0 + (g1 - g0) * (coverage - c0) / (c1 - c0)
    }
}

/// A glyph rebuilt at [`SCALE`] over its box: fill and rim coverage, 0..1.
#[derive(Debug, Clone)]
pub struct Rebuilt {
    pub width: usize,
    pub height: usize,
    pub fill: Vec<f32>,
    pub rim: Vec<f32>,
}

/// The fill shape of one glyph on the sample grid, with the squared distance
/// (in samples) from each sample outside it to the nearest inside sample.
struct Shape {
    columns: usize,
    inside: Vec<bool>,
    distance: Vec<f32>,
}

fn coverage(atlas: &Atlas4, levels: &Levels, glyph: &Glyph, x: isize, y: isize) -> f32 {
    let (w, h) = (glyph.width as isize, glyph.height as isize);
    if x < 0 || y < 0 || x >= w || y >= h {
        return 0.0;
    }
    let (ax, ay) = (glyph.x as usize + x as usize, glyph.y as usize + y as usize);
    levels.fill[atlas.indices[ay * atlas.width as usize + ax] as usize]
}

fn catmull_rom(t: f32) -> [f32; 4] {
    let (t2, t3) = (t * t, t * t * t);
    [
        0.5 * (-t3 + 2.0 * t2 - t),
        0.5 * (3.0 * t3 - 5.0 * t2 + 2.0),
        0.5 * (-3.0 * t3 + 4.0 * t2 + t),
        0.5 * (t3 - t2),
    ]
}

fn shape(atlas: &Atlas4, levels: &Levels, glyph: &Glyph, filter: Filter) -> Shape {
    let (w, h) = (glyph.width as usize, glyph.height as usize);
    let (columns, rows) = ((w + 2 * PAD) * GRID, (h + 2 * PAD) * GRID);
    // Coverage over the padded box, so the filter needs no bounds checks.
    let (cw, ch) = (w + 2 * PAD, h + 2 * PAD);
    let mut cov = vec![0f32; cw * ch];
    for y in 0..ch {
        for x in 0..cw {
            cov[y * cw + x] = coverage(
                atlas,
                levels,
                glyph,
                x as isize - PAD as isize,
                y as isize - PAD as isize,
            );
        }
    }
    let at = |x: isize, y: isize| {
        if x < 0 || y < 0 || x >= cw as isize || y >= ch as isize {
            0.0
        } else {
            cov[y as usize * cw + x as usize]
        }
    };
    let mut field = vec![0f32; columns * rows];
    for sy in 0..rows {
        // Texel-centre coordinates: texel i's centre is at i.
        let v = (sy as f32 + 0.5) / GRID as f32 - 0.5;
        let (y0, fy) = (v.floor() as isize, v - v.floor());
        for sx in 0..columns {
            let u = (sx as f32 + 0.5) / GRID as f32 - 0.5;
            let (x0, fx) = (u.floor() as isize, u - u.floor());
            let value = match filter {
                Filter::Bilinear => {
                    let top = at(x0, y0) * (1.0 - fx) + at(x0 + 1, y0) * fx;
                    let bottom = at(x0, y0 + 1) * (1.0 - fx) + at(x0 + 1, y0 + 1) * fx;
                    top * (1.0 - fy) + bottom * fy
                }
                Filter::CatmullRom => {
                    let (wx, wy) = (catmull_rom(fx), catmull_rom(fy));
                    let mut sum = 0.0;
                    for (j, wyj) in wy.iter().enumerate() {
                        let mut row = 0.0;
                        for (i, wxi) in wx.iter().enumerate() {
                            row += wxi * at(x0 - 1 + i as isize, y0 - 1 + j as isize);
                        }
                        sum += wyj * row;
                    }
                    sum
                }
            };
            field[sy * columns + sx] = value;
        }
    }
    let inside: Vec<bool> = field.iter().map(|&v| v >= 0.5).collect();
    let distance = distance_squared(&inside, columns, rows);
    Shape {
        columns,
        inside,
        distance,
    }
}

/// Squared Euclidean distance from each cell to the nearest `true` cell
/// (Felzenszwalb and Huttenlocher's two-pass transform).
fn distance_squared(inside: &[bool], columns: usize, rows: usize) -> Vec<f32> {
    const FAR: f64 = 1e10;
    let mut d: Vec<f64> = inside.iter().map(|&i| if i { 0.0 } else { FAR }).collect();
    let mut line = Vec::new();
    for x in 0..columns {
        line.clear();
        line.extend((0..rows).map(|y| d[y * columns + x]));
        let out = transform_1d(&line);
        for y in 0..rows {
            d[y * columns + x] = out[y];
        }
    }
    for y in 0..rows {
        let out = transform_1d(&d[y * columns..(y + 1) * columns]);
        d[y * columns..(y + 1) * columns].copy_from_slice(&out);
    }
    d.into_iter().map(|v| v as f32).collect()
}

/// The lower envelope of the parabolas (q - p)^2 + f[p].
fn transform_1d(f: &[f64]) -> Vec<f64> {
    let n = f.len();
    let (mut v, mut z) = (vec![0usize; n], vec![0f64; n + 1]);
    let mut k = 0;
    z[0] = f64::NEG_INFINITY;
    z[1] = f64::INFINITY;
    let cross = |q: usize, p: usize| {
        ((f[q] + (q * q) as f64) - (f[p] + (p * p) as f64)) / (2.0 * (q as f64 - p as f64))
    };
    for q in 1..n {
        let mut s = cross(q, v[k]);
        while s <= z[k] {
            k -= 1;
            s = cross(q, v[k]);
        }
        k += 1;
        v[k] = q;
        z[k] = s;
        z[k + 1] = f64::INFINITY;
    }
    let mut out = vec![0f64; n];
    k = 0;
    for (q, value) in out.iter_mut().enumerate() {
        while z[k + 1] < q as f64 {
            k += 1;
        }
        let p = v[k];
        *value = (q as f64 - p as f64).powi(2) + f[p];
    }
    out
}

/// The rebuilt glyph, cropped to its box at [`SCALE`]; `rim` is the rim's
/// growth in texels.
fn finish(shape: &Shape, glyph: &Glyph, rim: f32) -> Rebuilt {
    let (width, height) = (glyph.width as usize * SCALE, glyph.height as usize * SCALE);
    let limit = (rim * GRID as f32).powi(2);
    let mut fill = vec![0f32; width * height];
    let mut ring = vec![0f32; width * height];
    let offset = PAD * GRID;
    let per = 1.0 / (SS * SS) as f32;
    for py in 0..height {
        for px in 0..width {
            let (mut f, mut r) = (0.0, 0.0);
            for sy in 0..SS {
                let row = (offset + py * SS + sy) * shape.columns + offset + px * SS;
                for sx in 0..SS {
                    let cell = row + sx;
                    if shape.inside[cell] {
                        f += per;
                    }
                    if shape.distance[cell] <= limit {
                        r += per;
                    }
                }
            }
            fill[py * width + px] = f;
            ring[py * width + px] = r;
        }
    }
    Rebuilt {
        width,
        height,
        fill,
        rim: ring,
    }
}

/// The rim growth (texels) whose rebuilt rim area over the glyphs matches the
/// original rim texels.
fn rim_growth(shapes: &[(&Glyph, Shape)], atlas: &Atlas4, levels: &Levels) -> f32 {
    let mut target = 0usize;
    for (glyph, _) in shapes {
        for y in 0..glyph.height as usize {
            for x in 0..glyph.width as usize {
                let at = (glyph.y as usize + y) * atlas.width as usize + glyph.x as usize + x;
                target += levels.rim[atlas.indices[at] as usize] as usize;
            }
        }
    }
    let target = target as f64 * (GRID * GRID) as f64;
    let area = |growth: f32| -> f64 {
        let limit = (growth * GRID as f32).powi(2);
        shapes
            .iter()
            .map(|(_, s)| s.distance.iter().filter(|&&d| d <= limit).count() as f64)
            .sum()
    };
    let (mut low, mut high) = (0.0f32, 3.0f32);
    for _ in 0..24 {
        let mid = (low + high) / 2.0;
        if area(mid) < target {
            low = mid;
        } else {
            high = mid;
        }
    }
    (low + high) / 2.0
}

/// Every drawn glyph of the font rebuilt, with the rim growth used.
pub fn rebuild_font(
    font: &Font,
    atlas: &Atlas4,
    filter: Filter,
) -> Result<(Vec<(u16, Rebuilt)>, f32)> {
    let levels = Levels::from_cluts(&atlas.cluts)?;
    let shapes: Vec<(&Glyph, Shape)> = font
        .pictures()
        .map(|g| (g, shape(atlas, &levels, g, filter)))
        .collect();
    let growth = rim_growth(&shapes, atlas, &levels);
    let glyphs = shapes
        .iter()
        .map(|(g, s)| (g.code, finish(s, g, growth)))
        .collect();
    Ok((glyphs, growth))
}

/// RGBA (straight alpha, 0..255) of a rebuilt glyph in one variant.
pub fn rgba(glyph: &Rebuilt, levels: &Levels, outlined: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(glyph.fill.len() * 4);
    for (&f, &r) in glyph.fill.iter().zip(&glyph.rim) {
        if outlined {
            // The fill's own edge darkens towards the rim as the game's table says.
            let grey = (levels.grey_at(f) * 255.0).round() as u8;
            out.extend([grey, grey, grey, (r.max(f) * 255.0).round() as u8]);
        } else {
            out.extend([255, 255, 255, (f * 255.0).round() as u8]);
        }
    }
    out
}

/// RGBA of the original glyph texels in one variant, as the CLUT gives them
/// (GS alpha 0x80 = 255).
pub fn original_rgba(atlas: &Atlas4, glyph: &Glyph, clut: &[u32; 16]) -> Vec<u8> {
    let mut out = Vec::new();
    for y in 0..glyph.height as usize {
        for x in 0..glyph.width as usize {
            let at = (glyph.y as usize + y) * atlas.width as usize + glyph.x as usize + x;
            let c = clut[atlas.indices[at] as usize];
            let alpha = ((c >> 24) * 2).min(255) as u8;
            out.extend([c as u8, (c >> 8) as u8, (c >> 16) as u8, alpha]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distance_transform_of_a_point() {
        let (columns, rows) = (7, 5);
        let mut inside = vec![false; columns * rows];
        inside[2 * columns + 3] = true;
        let d = distance_squared(&inside, columns, rows);
        assert_eq!(d[2 * columns + 3], 0.0);
        assert_eq!(d[2 * columns + 5], 4.0);
        assert_eq!(d[columns + 2], 2.0);
        assert_eq!(d[6], 9.0 + 4.0);
    }

    #[test]
    fn distance_transform_matches_brute_force() {
        let (columns, rows) = (23, 17);
        let inside: Vec<bool> = (0..columns * rows)
            .map(|i| (i * 7919) % 31 == 0 || (i % columns == 11 && i / columns > 9))
            .collect();
        let d = distance_squared(&inside, columns, rows);
        for y in 0..rows {
            for x in 0..columns {
                let mut best = f32::MAX;
                for (j, &yes) in inside.iter().enumerate() {
                    if yes {
                        let (dx, dy) = (
                            x as f32 - (j % columns) as f32,
                            y as f32 - (j / columns) as f32,
                        );
                        best = best.min(dx * dx + dy * dy);
                    }
                }
                assert_eq!(d[y * columns + x], best, "{x},{y}");
            }
        }
    }

    fn levels() -> Levels {
        let plain: [u32; 16] = std::array::from_fn(|i| match i {
            0 | 1 => 0x00FF_FFFF,
            2 => 0x40FF_FFFF,
            3 => 0x80FF_FFFF,
            _ => 0,
        });
        let outlined: [u32; 16] = std::array::from_fn(|i| match i {
            1 => 0x8000_0000,
            2 => 0x80BF_BFBF,
            3 => 0x80FF_FFFF,
            _ => 0,
        });
        Levels::from_cluts(&[outlined, plain]).unwrap()
    }

    #[test]
    fn levels_from_the_two_cluts() {
        let l = levels();
        assert_eq!(&l.fill[..4], &[0.0, 0.0, 0.5, 1.0]);
        assert_eq!(&l.rim[..4], &[false, true, true, true]);
        assert_eq!(l.plain, 1);
        assert_eq!(l.grey_at(0.0), 0.0);
        assert!((l.grey_at(0.5) - 0.749).abs() < 0.01);
        assert_eq!(l.grey_at(1.0), 1.0);
        assert!((l.grey_at(0.25) - 0.3745).abs() < 0.01);
    }

    /// A 6x6 glyph: a 2-texel-wide vertical bar with half-covered edges, a rim
    /// texel each side.
    fn bar() -> (Atlas4, Glyph) {
        let row = [0u8, 1, 2, 3, 3, 2, 1, 0];
        let mut indices = Vec::new();
        for _ in 0..6 {
            indices.extend(row);
        }
        let atlas = Atlas4 {
            width: 8,
            rows: 6,
            indices,
            cluts: vec![],
        };
        let glyph = Glyph {
            code: 0x49,
            left: 0,
            top: -6,
            width: 8,
            height: 6,
            advance: 8,
            x: 0,
            y: 0,
            left_profile: None,
            right_profile: None,
        };
        (atlas, glyph)
    }

    #[test]
    fn a_bar_keeps_its_width_and_place() {
        let (atlas, glyph) = bar();
        let l = levels();
        for filter in [Filter::Bilinear, Filter::CatmullRom] {
            let s = shape(&atlas, &l, &glyph, filter);
            let g = finish(&s, &glyph, 0.0);
            // Coverage 0.5 / 1 / 1 / 0.5 across texels 2..5: the edge is at 2.5 and 5.5 texels
            // (the half-covered texels' centres), so the bar is 3 texels wide: 12 output pixels.
            let middle = g.height / 2 * g.width;
            let ink: f32 = g.fill[middle..middle + g.width].iter().sum();
            assert!((ink - 12.0).abs() < 0.6, "{filter:?}: {ink}");
            let left = (0..g.width).find(|&x| g.fill[middle + x] > 0.5).unwrap();
            assert!((9..=11).contains(&left), "{filter:?}: {left}");
        }
    }
}
