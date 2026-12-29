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
//!
//! Method B ([`rebuild_font_outline`]) takes the fill from an outline font
//! instead (see `outline`); the rim and the two variants are made the same
//! way. [`atlas_rgba`] puts every rebuilt glyph back in its box of the
//! font's atlas at 4x.

use crate::font::{Font, Glyph};
use crate::gsmem::Atlas4;
use crate::parallel;
use crate::{Result, invalid};

/// Output pixels per atlas texel.
pub const SCALE: usize = 4;
/// Samples per output pixel, per axis.
const SS: usize = 4;
/// Samples per atlas texel, per axis.
pub(crate) const GRID: usize = SCALE * SS;
/// Texels of empty margin around a glyph box while rebuilding.
pub(crate) const PAD: usize = 2;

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
    /// The outlined variant's fill: shrunk where needed so the whole rim fits in the box.
    pub fill: Vec<f32>,
    pub rim: Vec<f32>,
    /// The plain variant's fill, which has no rim to make room for: the glyph at its own size
    /// (#267). The menus draw only this variant.
    pub plain: Vec<f32>,
}

/// The fill shape of one glyph on the sample grid, with the squared distance
/// (in samples) from each sample outside it to the nearest inside sample.
pub(crate) struct Shape {
    pub(crate) columns: usize,
    pub(crate) inside: Vec<bool>,
    pub(crate) distance: Vec<f32>,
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

pub(crate) fn shape(atlas: &Atlas4, levels: &Levels, glyph: &Glyph, filter: Filter) -> Shape {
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
    shape_of(inside, columns, rows)
}

pub(crate) fn shape_of(inside: Vec<bool>, columns: usize, rows: usize) -> Shape {
    let distance = distance_squared(&inside, columns, rows);
    Shape {
        columns,
        inside,
        distance,
    }
}

/// Squared Euclidean distance from each cell to the nearest `true` cell
/// (Felzenszwalb and Huttenlocher's two-pass transform).
pub(crate) fn distance_squared(inside: &[bool], columns: usize, rows: usize) -> Vec<f32> {
    const FAR: f64 = 1e10;
    let mut d: Vec<f64> = inside.iter().map(|&i| if i { 0.0 } else { FAR }).collect();
    let (mut line, mut envelope) = (Vec::new(), Envelope::default());
    for x in 0..columns {
        line.clear();
        line.extend((0..rows).map(|y| d[y * columns + x]));
        let out = envelope.transform(&line);
        for y in 0..rows {
            d[y * columns + x] = out[y];
        }
    }
    for row in d.chunks_exact_mut(columns) {
        let out = envelope.transform(row);
        row.copy_from_slice(out);
    }
    d.into_iter().map(|v| v as f32).collect()
}

/// The lower envelope of the parabolas (q - p)^2 + f[p], its buffers kept from line to line.
#[derive(Default)]
struct Envelope {
    /// The parabolas of the envelope and where each one starts.
    v: Vec<usize>,
    z: Vec<f64>,
    out: Vec<f64>,
}

impl Envelope {
    fn transform(&mut self, f: &[f64]) -> &[f64] {
        let n = f.len();
        self.v.resize(n, 0);
        self.z.resize(n + 1, 0.0);
        self.out.resize(n, 0.0);
        let (v, z, out) = (&mut self.v[..], &mut self.z[..], &mut self.out[..]);
        v[0] = 0;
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
}

/// Texels between the end of the rim and the box edge: the filter at the box edge reads
/// the neighbouring glyph, whose own rim would show as a thin line.
const GUARD: f32 = 0.0;

/// The scale (0.75 to 1) common to a font, about the baseline, at which every letter and
/// digit keeps the whole rim inside its box; one scale for all, so they stay one size.
fn common_scale(shapes: &[(&Glyph, Shape)], rim: f32) -> f32 {
    let need = (rim + GUARD) * GRID as f32;
    let offset = (PAD * GRID) as f32;
    let mut scale = 1.0f32;
    for (g, s) in shapes {
        if g.code >= 0x80 || !(g.code as u8).is_ascii_alphanumeric() {
            continue;
        }
        let rows = s.inside.len() / s.columns;
        let Some((x0, y0, x1, y1)) = bounds_of(&s.inside, s.columns, rows) else {
            continue;
        };
        let (box_w, box_h) = (
            (g.width as usize * GRID) as f32,
            (g.height as usize * GRID) as f32,
        );
        let base = offset - g.top as f32 * GRID as f32;
        let (y0, y1) = (y0 as f32, y1 as f32);
        if y0 < base {
            scale = scale.min((base - offset - need) / (base - y0));
        }
        if y1 > base {
            scale = scale.min((offset + box_h - need - base) / (y1 - base));
        }
        scale = scale.min((box_w - 2.0 * need) / (x1 - x0) as f32);
    }
    scale.clamp(0.75, 1.0)
}

fn bounds_of(inside: &[bool], columns: usize, rows: usize) -> Option<(usize, usize, usize, usize)> {
    let _ = rows;
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0usize, 0usize);
    for i in (0..inside.len()).filter(|&i| inside[i]) {
        let (x, y) = (i % columns, i / columns);
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x + 1);
        y1 = y1.max(y + 1);
    }
    (x0 < x1).then_some((x0, y0, x1, y1))
}

/// `inside` scaled by `scale` about the row `base` and the fill's own centre column.
fn scale_about(inside: &[bool], columns: usize, rows: usize, base: f32, scale: f32) -> Vec<bool> {
    let Some((x0, _, x1, _)) = bounds_of(inside, columns, rows) else {
        return inside.to_vec();
    };
    if scale >= 1.0 {
        return inside.to_vec();
    }
    let cx = (x0 + x1) as f32 / 2.0;
    let mut out = vec![false; inside.len()];
    for y in 0..rows {
        let sy = base + (y as f32 + 0.5 - base) / scale;
        if sy < 0.0 || sy >= rows as f32 {
            continue;
        }
        for x in 0..columns {
            let sx = cx + (x as f32 + 0.5 - cx) / scale;
            if sx >= 0.0 && sx < columns as f32 {
                out[y * columns + x] = inside[sy as usize * columns + sx as usize];
            }
        }
    }
    out
}

/// `inside` moved, and shrunk by at most a quarter, so that its bounds lie `need` samples
/// (the whole rim; none for the plain variant) inside the box (`offset`, width and height in
/// samples) when they do not already.
fn make_room(
    inside: &[bool],
    columns: usize,
    rows: usize,
    (offset, box_w, box_h): (f32, f32, f32),
    need: f32,
) -> Vec<bool> {
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0usize, 0usize);
    for i in (0..inside.len()).filter(|&i| inside[i]) {
        let (x, y) = (i % columns, i / columns);
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x + 1);
        y1 = y1.max(y + 1);
    }
    if x0 >= x1 {
        return inside.to_vec();
    }
    let (fw, fh) = ((x1 - x0) as f32, (y1 - y0) as f32);
    let (lo_x, hi_x) = (offset + need, offset + box_w - need);
    let (lo_y, hi_y) = (offset + need, offset + box_h - need);
    let scale = ((hi_x - lo_x) / fw)
        .min((hi_y - lo_y) / fh)
        .clamp(0.75, 1.0);
    // The new bounds: the old centre, kept inside the room.
    let place = |from: usize, size: f32, lo: f32, hi: f32| -> f32 {
        let centre = from as f32 + size / 2.0;
        let width = size * scale;
        (centre - width / 2.0).clamp(lo, (hi - width).max(lo))
    };
    let (nx, ny) = (place(x0, fw, lo_x, hi_x), place(y0, fh, lo_y, hi_y));
    if scale == 1.0 && (nx - x0 as f32).abs() < 0.5 && (ny - y0 as f32).abs() < 0.5 {
        return inside.to_vec();
    }
    let mut out = vec![false; inside.len()];
    for y in 0..rows {
        for x in 0..columns {
            let sx = x0 as f32 + (x as f32 + 0.5 - nx) / scale;
            let sy = y0 as f32 + (y as f32 + 0.5 - ny) / scale;
            if sx >= x0 as f32 && sx < x1 as f32 && sy >= y0 as f32 && sy < y1 as f32 {
                out[y * columns + x] = inside[sy as usize * columns + sx as usize];
            }
        }
    }
    out
}

/// The rebuilt glyph, cropped to its box at [`SCALE`]; `rim` is the rim's
/// growth in texels.
fn finish(shape: &Shape, glyph: &Glyph, rim: f32, common: f32) -> Rebuilt {
    let offset = PAD * GRID;
    let rows = shape.inside.len() / shape.columns;
    let (box_w, box_h) = (
        (glyph.width as usize * GRID) as f32,
        (glyph.height as usize * GRID) as f32,
    );
    // Room for the rim on every side of the box: the fill moves or shrinks a little where
    // it lies closer to an edge than the rim is wide, so the whole rim is drawn (the original's rim
    // is cut by the box).
    // First the font's common scale, about the baseline, so the letters and digits stay the same
    // size and on the same line; then, only for what still lies too close, the glyph's own move.
    let base = offset as f32 - glyph.top as f32 * GRID as f32;
    let scaled = scale_about(&shape.inside, shape.columns, rows, base, common);
    let room = (offset as f32, box_w, box_h);
    let inside = make_room(
        &scaled,
        shape.columns,
        rows,
        room,
        (rim + GUARD) * GRID as f32,
    );
    let mut rebuilt = draw(&inside, None, shape.columns, glyph, rim);
    // The plain variant draws no rim, so its fill keeps the glyph's own size and weight: neither
    // the common scale nor room for the rim, only kept inside the box (#267).
    let plain = make_room(&shape.inside, shape.columns, rows, room, 0.0);
    rebuilt.plain = box_fill(&plain, None, shape.columns, glyph);
    rebuilt
}

/// Fill coverage of `inside` (on the padded sample grid, `columns` wide) over the glyph's box at
/// [`SCALE`], `level` as in [`draw`].
fn box_fill(inside: &[bool], level: Option<&[f32]>, columns: usize, glyph: &Glyph) -> Vec<f32> {
    let (width, height) = (glyph.width as usize * SCALE, glyph.height as usize * SCALE);
    let offset = PAD * GRID;
    let per = 1.0 / (SS * SS) as f32;
    let mut fill = vec![0f32; width * height];
    for py in 0..height {
        for px in 0..width {
            let row = (offset + py * SS) * columns + offset + px * SS;
            fill[py * width + px] = (0..SS)
                .flat_map(|sy| (0..SS).map(move |sx| row + sy * columns + sx))
                .filter(|&cell| inside[cell])
                .map(|cell| per * level.map_or(1.0, |l| l[cell]))
                .sum();
        }
    }
    fill
}

/// A fill on the padded sample grid (`columns` wide) drawn over the glyph's box at [`SCALE`],
/// its rim grown by `rim` texels: `level` is the fill's coverage per sample where it is not 1
/// (the Gaiji arrows' dimmed halves), the rim is grown from all of `inside`.
pub(crate) fn draw(
    inside: &[bool],
    level: Option<&[f32]>,
    columns: usize,
    glyph: &Glyph,
    rim: f32,
) -> Rebuilt {
    let (width, height) = (glyph.width as usize * SCALE, glyph.height as usize * SCALE);
    let fill = box_fill(inside, level, columns, glyph);
    let mut ring = vec![0f32; width * height];
    let offset = PAD * GRID;
    let per = 1.0 / (SS * SS) as f32;
    let rows = inside.len() / columns;
    let (box_w, box_h) = (
        (glyph.width as usize * GRID) as f32,
        (glyph.height as usize * GRID) as f32,
    );
    // The rim is the union of discs centred on the fill, each no larger than
    // the distance from its centre to the glyph's box: the rim tapers where
    // the fill lies close to the box edge instead of being cut flat there
    // (the game cannot draw outside the box). Quantised in steps of radius.
    let reach = rim * GRID as f32;
    let room = |cell: usize| -> f32 {
        let (x, y) = (
            (cell % columns) as f32 + 0.5 - offset as f32,
            (cell / columns) as f32 + 0.5 - offset as f32,
        );
        (x.min(box_w - x).min(y).min(box_h - y) - GUARD * GRID as f32).max(0.0)
    };
    let mut near: Vec<bool> = inside.to_vec();
    let steps = 12usize;
    if reach > 0.0 {
        let rooms: Vec<f32> = (0..rows * columns).map(room).collect();
        for k in 1..=steps {
            let radius = reach * k as f32 / steps as f32;
            let seeds: Vec<bool> = inside
                .iter()
                .zip(&rooms)
                .map(|(&i, &r)| i && r >= radius)
                .collect();
            if !seeds.contains(&true) {
                continue;
            }
            let d = distance_squared(&seeds, columns, rows);
            for (n, &dist) in near.iter_mut().zip(&d) {
                if dist <= radius * radius {
                    *n = true;
                }
            }
        }
    }
    for py in 0..height {
        for px in 0..width {
            let mut r = 0.0;
            for sy in 0..SS {
                let row = (offset + py * SS + sy) * columns + offset + px * SS;
                r += per * near[row..row + SS].iter().filter(|&&n| n).count() as f32;
            }
            ring[py * width + px] = r;
        }
    }
    Rebuilt {
        width,
        height,
        plain: fill.clone(),
        fill,
        rim: ring,
    }
}

/// How many cells of the shapes lie within each squared distance, 0 to `most`: the distances are
/// whole numbers (cells of the grid), so one pass answers for every limit, rounded down.
fn cells_within<'a>(shapes: impl Iterator<Item = &'a Shape>, most: usize) -> Vec<f64> {
    let mut count = vec![0u64; most + 1];
    for shape in shapes {
        for &d in &shape.distance {
            if let Some(cells) = count.get_mut(d as usize) {
                *cells += 1;
            }
        }
    }
    let mut sum = 0;
    count
        .into_iter()
        .map(|cells| {
            sum += cells;
            sum as f64
        })
        .collect()
}

/// The rim growth (texels) whose rebuilt rim area over the glyphs matches the
/// original rim texels.
pub(crate) fn rim_growth(shapes: &[(&Glyph, Shape)], atlas: &Atlas4, levels: &Levels) -> f32 {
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
    let (mut low, mut high) = (0.0f32, 3.0f32);
    let within = cells_within(
        shapes.iter().map(|(_, s)| s),
        (high * GRID as f32).powi(2) as usize,
    );
    let area = |growth: f32| within[(growth * GRID as f32).powi(2) as usize];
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
    let common = common_scale(&shapes, growth);
    let glyphs = parallel::map(&shapes, |(g, s)| (g.code, finish(s, g, growth, common)));
    Ok((glyphs, growth))
}

/// How method B's outline font fits a GT4 font.
#[derive(Debug, Clone)]
pub struct OutlineFit {
    /// Atlas texels per font unit.
    pub scale: f32,
    /// Widths of the outline font's glyphs over their natural ones: a face
    /// drawn wider or narrower than the original's (the `system.h*` fonts are
    /// wider than Helvetica Neue).
    pub stretch: f32,
    /// Texels the outline font's glyphs were grown by to the original's weight.
    pub bold: f32,
    /// The outline font's glyphs' area before growing, over the original's
    /// coverage of the same glyphs: above 1 the face is heavier than the original.
    pub weight: f32,
    /// Mean score of the glyphs drawn from the outline font: soft overlap
    /// (sum of min over sum of max) of their coverage at 1x with the original.
    pub score: f32,
    /// Glyphs left to method A: no outline for the code, or a score below
    /// [`MIN_OUTLINE_SCORE`] at the font's scale and [`MIN_FREE_SCORE`] at their
    /// own (a different shape, not the same character).
    pub fallback: Vec<u16>,
    /// Every glyph with an outline: code and score at the font's scale and baseline.
    pub scores: Vec<(u16, f32)>,
    /// Glyphs drawn from the outline that fits their own ink box best (the
    /// code's character, another one, or a fraction made of digits), as the
    /// font's scale and baseline did not fit: code and what it was drawn from.
    pub free: Vec<(u16, String)>,
    /// Every glyph drawn from an outline: code and the character it was drawn as (the code's
    /// own, another one, `%` or a fraction such as `1/4`). The Outfit set (#262) follows it.
    pub characters: Vec<(u16, String)>,
}

/// What a set drawn in another face takes from the original set (#262).
pub struct Follow<'a> {
    /// The character each glyph was drawn as there ([`OutlineFit::characters`]).
    pub characters: &'a std::collections::HashMap<u16, String>,
    /// Faces searched for a character the outline font cannot fit, before method A.
    pub reserve: &'a [crate::outline::Face],
}

/// The fractions drawn as digits around a slash.
const FRACTIONS: [&str; 3] = ["1/4", "1/2", "3/4"];

/// Below this a glyph from the outline font is not taken for the original's.
pub const MIN_OUTLINE_SCORE: f32 = 0.5;
/// The code's own character fitted to the glyph's own ink box.
pub const MIN_OWN_SCORE: f32 = 0.35;
/// How much better another character must fit than the code's own to be taken.
pub const OWN_MARGIN: f32 = 0.15;
/// Any character fitted to a glyph's own ink box, which fits any shape better.
pub const MIN_FREE_SCORE: f32 = 0.6;

/// The coverage-weighted centre of the original glyph (texels, from its box
/// corner) and its coverage.
pub(crate) fn original_coverage(
    atlas: &Atlas4,
    levels: &Levels,
    glyph: &Glyph,
) -> (Vec<f32>, Option<(f32, f32)>) {
    let (w, h) = (glyph.width as usize, glyph.height as usize);
    let mut cov = Vec::with_capacity(w * h);
    let (mut sum, mut sx, mut sy) = (0.0, 0.0, 0.0);
    for y in 0..h {
        for x in 0..w {
            let c = coverage(atlas, levels, glyph, x as isize, y as isize);
            sum += c;
            sx += c * (x as f32 + 0.5);
            sy += c * (y as f32 + 0.5);
            cov.push(c);
        }
    }
    (cov, (sum > 0.0).then(|| (sx / sum, sy / sum)))
}

/// Where an outline goes over a glyph box: the point `anchor` (font units)
/// lands on `at` (box texels), at `scale` texels per font unit, widths
/// times `stretch`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Place {
    anchor: (f32, f32),
    at: (f32, f32),
    scale: f32,
    stretch: f32,
}

/// The outline filled over the glyph's padded box at `grid` samples per
/// texel, and its score against the original coverage.
pub(crate) fn outline_shape(
    outline: &crate::outline::Outline,
    glyph: &Glyph,
    original: &[f32],
    place: Place,
    grid: usize,
) -> (Vec<bool>, usize, usize, f32) {
    let (w, h) = (glyph.width as usize, glyph.height as usize);
    let (columns, rows) = ((w + 2 * PAD) * grid, (h + 2 * PAD) * grid);
    let g = grid as f32;
    let inside = outline.fill(columns, rows, |x, y| {
        (
            ((x - place.anchor.0) * place.scale * place.stretch + place.at.0 + PAD as f32) * g,
            (place.at.1 - (y - place.anchor.1) * place.scale + PAD as f32) * g,
        )
    });
    let (mut low, mut high) = (0.0, 0.0);
    let per = 1.0 / (grid * grid) as f32;
    for ty in 0..h {
        for tx in 0..w {
            let mut c = 0usize;
            for sy in 0..grid {
                let row = ((PAD + ty) * grid + sy) * columns + (PAD + tx) * grid;
                c += inside[row..row + grid].iter().filter(|&&i| i).count();
            }
            let (a, b) = (c as f32 * per, original[ty * w + tx]);
            low += a.min(b);
            high += a.max(b);
        }
    }
    (
        inside,
        columns,
        rows,
        if high > 0.0 { low / high } else { 0.0 },
    )
}

/// How far (texels) an outline may run past the original's ink before it is not used.
const SLACK: f32 = 1.5;

/// Whether an outline placed over a glyph stays within [`SLACK`] texels of the original's ink
/// on every side: the rim is drawn around the fill inside the glyph's box, so a letter
/// that is longer or wider than the original would leave no room for it (a slash that
/// runs on past the original's ends is drawn without its rim there).
fn stays_in_ink(inside: &[bool], columns: usize, original: &[f32], glyph: &Glyph) -> bool {
    let Some((x0, y0, x1, y1)) = ink_bounds(glyph, original) else {
        return true;
    };
    let offset = (PAD * GRID) as f32;
    let (mut a, mut b, mut c, mut d) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for i in (0..inside.len()).filter(|&i| inside[i]) {
        let (x, y) = ((i % columns) as f32, (i / columns) as f32);
        a = a.min(x);
        b = b.min(y);
        c = c.max(x + 1.0);
        d = d.max(y + 1.0);
    }
    if a > c {
        return true;
    }
    let texel = |v: f32| (v - offset) / GRID as f32;
    texel(a) >= x0 - SLACK
        && texel(b) >= y0 - SLACK
        && texel(c) <= x1 + SLACK
        && texel(d) <= y1 + SLACK
}

/// A bar over the ink box of the original, its ends rounded (the timer's dash).
fn bar_shape(glyph: &Glyph, original: &[f32]) -> Option<Shape> {
    let (x0, y0, x1, y1) = ink_bounds(glyph, original)?;
    let (columns, rows) = (
        (glyph.width as usize + 2 * PAD) * GRID,
        (glyph.height as usize + 2 * PAD) * GRID,
    );
    let offset = (PAD * GRID) as f32;
    let g = GRID as f32;
    let (left, right) = (offset + x0 * g, offset + x1 * g);
    let (top, bottom) = (offset + y0 * g, offset + y1 * g);
    let radius = ((bottom - top) / 2.0).min((right - left) / 2.0);
    let mut inside = vec![false; columns * rows];
    for y in 0..rows {
        for x in 0..columns {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            if px < left || px > right || py < top || py > bottom {
                continue;
            }
            // Distance past the straight part, at the two ends.
            let dx = (left + radius - px).max(px - (right - radius)).max(0.0);
            let dy = (top + radius - py).max(py - (bottom - radius)).max(0.0);
            inside[y * columns + x] = dx * dx + dy * dy <= radius * radius;
        }
    }
    Some(shape_of(inside, columns, rows))
}

/// Ink bounds of the original (texels from the box corner, coverage of at
/// least a quarter): x0, y0, x1, y1.
fn ink_bounds(glyph: &Glyph, original: &[f32]) -> Option<(f32, f32, f32, f32)> {
    let w = glyph.width as usize;
    let mut bounds: Option<(f32, f32, f32, f32)> = None;
    for (i, &c) in original.iter().enumerate() {
        if c >= 0.25 {
            let (x, y) = ((i % w) as f32, (i / w) as f32);
            bounds = Some(match bounds {
                None => (x, y, x + 1.0, y + 1.0),
                Some((a, b, c, d)) => (a.min(x), b.min(y), c.max(x + 1.0), d.max(y + 1.0)),
            });
        }
    }
    bounds
}

/// The outline (of any character of the outline font, or a few side by
/// side) that draws a glyph best, fitted to the glyph's own ink box, its
/// width and height adjusted by score; with its place and score.
pub(crate) fn search(
    candidates: &[crate::outline::Outline],
    glyph: &Glyph,
    original: &[f32],
) -> Option<(usize, Place, f32)> {
    const COARSE: usize = 4;
    let (x0, y0, x1, y1) = ink_bounds(glyph, original)?;
    let box_fit = |o: &crate::outline::Outline| -> Option<Place> {
        let (a, b, c, d) = o.bounds();
        if c - a <= 0.0 || d - b <= 0.0 {
            return None;
        }
        let scale = (y1 - y0) / (d - b);
        Some(Place {
            anchor: ((a + c) / 2.0, (b + d) / 2.0),
            at: ((x0 + x1) / 2.0, (y0 + y1) / 2.0),
            scale,
            stretch: ((x1 - x0) / (c - a) / scale).clamp(0.4, 2.5),
        })
    };
    let mut ranked: Vec<(usize, Place, f32)> = candidates
        .iter()
        .enumerate()
        .filter_map(|(i, o)| {
            let place = box_fit(o)?;
            Some((i, place, outline_shape(o, glyph, original, place, COARSE).3))
        })
        .collect();
    ranked.sort_by(|a, b| b.2.total_cmp(&a.2));
    ranked.truncate(8);
    // Refine the best few: size and width each within 10%, at the full grid.
    ranked
        .into_iter()
        .flat_map(|(i, place, _)| {
            (-2..=2).flat_map(move |k| {
                (-2..=2).map(move |j| {
                    let place = Place {
                        scale: place.scale * (1.0 + k as f32 * 0.05),
                        stretch: place.stretch * (1.0 + j as f32 * 0.05),
                        ..place
                    };
                    (i, place)
                })
            })
        })
        .map(|(i, place)| {
            (
                i,
                place,
                outline_shape(&candidates[i], glyph, original, place, GRID).3,
            )
        })
        .max_by(|a, b| a.2.total_cmp(&b.2))
}

/// Every drawn glyph of a font rebuilt: code and glyph.
pub type RebuiltFont = Vec<(u16, Rebuilt)>;

/// A glyph, its outline from the outline font, its original coverage and centre.
type Source<'a> = (
    &'a Glyph,
    Option<crate::outline::Outline>,
    Vec<f32>,
    Option<(f32, f32)>,
);

/// What fitting one glyph gives.
struct Fitted {
    shape: Shape,
    /// The score of the code's own character at the font's scale, when it was tried.
    own_score: Option<f32>,
    /// Drawn from an outline: its score and the character it was drawn as.
    drawn: Option<(f32, String)>,
    /// What it was drawn from, when fitted to its own ink box ([`OutlineFit::free`]).
    source: Option<String>,
    /// Left to method A.
    fallback: bool,
}

/// Method B: every drawn glyph of the font from an outline font, sized to the
/// original's `H` and fitted by score, each centred across on the original
/// glyph and set on the font's shared baseline, then grown to the original's
/// weight; glyphs it cannot draw fall back to method A (Catmull-Rom). With
/// `follow`, each glyph is drawn as the character another set drew it as.
pub fn rebuild_font_outline(
    font: &Font,
    atlas: &Atlas4,
    face: &crate::outline::Face,
    extra: &[crate::outline::Face],
    follow: Option<&Follow>,
) -> Result<(RebuiltFont, f32, OutlineFit)> {
    outline_fit(font, atlas, face, extra, follow, false)
}

/// How well an outline font's letters and digits fit the font at their best
/// scale: `OutlineFit::score` is the mean over the ASCII glyphs, and nothing
/// is rebuilt. Fast enough to try every face on a Mac (`prep font-score`).
pub fn score_outline(
    font: &Font,
    atlas: &Atlas4,
    face: &crate::outline::Face,
) -> Result<OutlineFit> {
    outline_fit(font, atlas, face, &[], None, true).map(|(.., fit)| fit)
}

fn outline_fit(
    font: &Font,
    atlas: &Atlas4,
    face: &crate::outline::Face,
    extra: &[crate::outline::Face],
    follow: Option<&Follow>,
    quick: bool,
) -> Result<(RebuiltFont, f32, OutlineFit)> {
    use crate::outline::{Outline, code_char};
    let levels = Levels::from_cluts(&atlas.cluts)?;
    let parsed = face.parsed()?;
    // What a glyph may be drawn from when its code's character does not fit: every character
    // a GT4 code can stand for, in the outline font and the extra ones, and the fractions as
    // digits around a slash. `labels` is the text, `sources` says which font for the report.
    let (mut labels, mut sources, mut candidates) = (Vec::new(), Vec::new(), Vec::new());
    let extra = if quick { &[] } else { extra };
    for (n, f) in std::iter::once(face)
        .chain(extra)
        .enumerate()
        .filter(|_| !quick)
    {
        let f = f.parsed()?;
        for code in 0x21..0x180u16 {
            if let Some(outline) = code_char(code).and_then(|c| Outline::of(&f, c)) {
                labels.push(code_char(code).unwrap().to_string());
                sources.push(if n == 0 {
                    labels.last().unwrap().clone()
                } else {
                    format!("{} (extra font {n})", labels.last().unwrap())
                });
                candidates.push(outline);
            }
        }
    }
    // GT4's `%` is drawn like its `‰` with one ring less.
    for f in std::iter::once(face).chain(extra).filter(|_| !quick) {
        if let Some(per_mille) = Outline::of(&f.parsed()?, '‰') {
            labels.push("%".to_string());
            sources.push("% (from ‰)".to_string());
            candidates.push(per_mille.without_right(2));
        }
    }
    for text in FRACTIONS.into_iter().filter(|_| !quick) {
        // GT4 sets the digits close, over the slash: advances from 50% to 90%.
        for tight in [0.5, 0.6, 0.7, 0.8, 0.9] {
            if let Some(outline) = Outline::of_text(&parsed, text, tight) {
                labels.push(text.to_string());
                sources.push(text.to_string());
                candidates.push(outline);
            }
        }
    }
    // The reserve faces' characters, after everything else: tried only for glyphs nothing above fits.
    let reserve_from = candidates.len();
    let reserve = follow.map_or(&[][..], |f| f.reserve);
    for (n, f) in reserve.iter().enumerate().filter(|_| !quick) {
        let f = f.parsed()?;
        for code in 0x21..0x180u16 {
            if let Some(outline) = code_char(code).and_then(|c| Outline::of(&f, c)) {
                labels.push(code_char(code).unwrap().to_string());
                sources.push(format!(
                    "{} (reserve font {})",
                    labels.last().unwrap(),
                    n + 1
                ));
                candidates.push(outline);
            }
        }
        if let Some(per_mille) = Outline::of(&f, '‰') {
            labels.push("%".to_string());
            sources.push(format!("% (from ‰, reserve font {})", n + 1));
            candidates.push(per_mille.without_right(2));
        }
        for text in FRACTIONS {
            for tight in [0.5, 0.6, 0.7, 0.8, 0.9] {
                if let Some(outline) = Outline::of_text(&f, text, tight) {
                    labels.push(text.to_string());
                    sources.push(format!("{text} (reserve font {})", n + 1));
                    candidates.push(outline);
                }
            }
        }
    }
    let glyphs: Vec<Source> = font
        .pictures()
        .map(|g| {
            let (cov, centre) = original_coverage(atlas, &levels, g);
            let outline = code_char(g.code).and_then(|c| Outline::of(&parsed, c));
            (g, outline, cov, centre)
        })
        .collect();
    // First guess: the original H's rows with coverage of at least half, over the outline's H.
    // A digits-only font (the HUD's) has no H: a digit, as tall as the capitals, does as well.
    let reference = b"H0812"
        .iter()
        .copied()
        .find_map(|c| {
            glyphs
                .iter()
                .find(|(g, o, ..)| g.code == u16::from(c) && o.is_some())
        })
        .ok_or_else(|| {
            invalid(crate::i18n::t(
                "a fonte não tem um H nem um dígito para medir a fonte de contorno",
                "the font has no H or digit to size the outline font by",
            ))
        })?;
    let (glyph, outline, cov, _) = reference;
    let w = glyph.width as usize;
    let ink_rows: Vec<usize> = (0..glyph.height as usize)
        .filter(|y| cov[y * w..(y + 1) * w].iter().any(|&c| c >= 0.5))
        .collect();
    let (_, y0, _, y1) = outline.as_ref().unwrap().bounds();
    let guess = (ink_rows.last().unwrap() - ink_rows.first().unwrap() + 1) as f32 / (y1 - y0);
    // Then the scale with the best mean score over the ASCII glyphs, within 10%.
    let ascii: Vec<_> = glyphs
        .iter()
        .filter(|(g, o, _, c)| g.code < 0x7F && o.is_some() && c.is_some())
        .collect();
    // All glyphs share the baseline: `-top` texels below the box top, plus one offset per font,
    // the median over letters and digits of the offset that would put each outline's centre on
    // the original's (accents that sit differently in the two fonts do not move the letters).
    let offset = |scale: f32| -> f32 {
        let mut offsets: Vec<f32> = ascii
            .iter()
            .filter(|(g, ..)| (g.code as u8).is_ascii_alphanumeric())
            .map(|(g, o, _, c)| {
                c.unwrap().1 + o.as_ref().unwrap().centroid().1 * scale + g.top as f32
            })
            .collect();
        offsets.sort_by(f32::total_cmp);
        offsets.get(offsets.len() / 2).copied().unwrap_or(0.0)
    };
    let mean_score = |scale: f32, stretch: f32| -> f32 {
        let dy = offset(scale);
        ascii
            .iter()
            .map(|(g, o, cov, c)| {
                let baseline = dy - g.top as f32;
                let place = Place {
                    anchor: (o.as_ref().unwrap().centroid().0, 0.0),
                    at: (c.unwrap().0, baseline),
                    scale,
                    stretch,
                };
                outline_shape(o.as_ref().unwrap(), g, cov, place, GRID).3
            })
            .sum::<f32>()
            / ascii.len().max(1) as f32
    };
    let best = |values: Vec<f32>, score: &(dyn Fn(f32) -> f32 + Sync)| -> f32 {
        parallel::map(&values, |&v| (v, score(v)))
            .into_iter()
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap()
            .0
    };
    let sizes = |centre: f32, steps: i32, step: f32| -> Vec<f32> {
        (-steps..=steps)
            .map(|k| centre * (1.0 + k as f32 * step))
            .collect()
    };
    // Size first, then width at that size, then size again at that width.
    let scale = best(sizes(guess, 10, 0.01), &|v| mean_score(v, 1.0));
    let stretch = best(sizes(1.0, 8, 0.03), &|v| mean_score(scale, v));
    let scale = best(sizes(scale, 5, 0.01), &|v| mean_score(v, stretch));
    let dy = offset(scale);
    if quick {
        let fit = OutlineFit {
            scale,
            stretch,
            bold: 0.0,
            weight: 0.0,
            score: mean_score(scale, stretch),
            fallback: Vec::new(),
            scores: Vec::new(),
            free: Vec::new(),
            characters: Vec::new(),
        };
        return Ok((Vec::new(), 0.0, fit));
    }
    // Each glyph on its own, on every core; what the font adds up comes after, in the glyphs' order.
    let fitted: Vec<Fitted> = parallel::map(&glyphs, |(g, outline, cov, centre)| {
        let mut own_score = None;
        let own_char = code_char(g.code).map(String::from);
        // The character the followed set drew this glyph as, if it drew it from an outline.
        let followed = follow.and_then(|f| f.characters.get(&g.code));
        let at_scale = followed.is_none_or(|c| Some(c) == own_char.as_ref());
        if let (Some(outline), Some(centre), true) = (outline, centre, at_scale) {
            let place = Place {
                anchor: (outline.centroid().0, 0.0),
                at: (centre.0, dy - g.top as f32),
                scale,
                stretch,
            };
            let (inside, columns, rows, score) = outline_shape(outline, g, cov, place, GRID);
            own_score = Some(score);
            if score >= MIN_OUTLINE_SCORE && stays_in_ink(&inside, columns, cov, g) {
                return Fitted {
                    shape: shape_of(inside, columns, rows),
                    own_score,
                    drawn: Some((score, own_char.unwrap_or_default())),
                    source: None,
                    fallback: false,
                };
            }
        }
        // 0x7F is no character: GT4 draws the lap timer's dash with it (`-'--.---`), and the nearest
        // outline, the `~` of the code before it, would draw a wave. A bar needs no outline: ours,
        // drawn over the original's ink box with rounded ends.
        let method_a = || Fitted {
            shape: shape(atlas, &levels, g, Filter::CatmullRom),
            own_score,
            drawn: None,
            source: None,
            fallback: true,
        };
        if g.code == 0x7f {
            return match bar_shape(g, cov) {
                Some(bar) => Fitted {
                    shape: bar,
                    own_score,
                    drawn: None,
                    source: None,
                    fallback: false,
                },
                None => method_a(),
            };
        }
        // Following another set: that set's character fitted to the glyph's ink box, from the
        // outline font whatever its score (the character is known, the shapes are meant to
        // differ), from the reserve faces only when the outline font lacks it. Picked by score
        // instead, a face whose shapes differ more from GT4's (Outfit, upright against the
        // HUD's italics) takes a neighbouring code's letter that overlaps better (an H as an I).
        if let Some(c) = followed {
            let pick = |range: std::ops::Range<usize>| {
                range
                    .filter(|&i| labels[i] == *c)
                    .filter_map(|i| {
                        search(&candidates[i..i + 1], g, cov).map(|(_, p, s)| (i, p, s))
                    })
                    .max_by(|a, b| a.2.total_cmp(&b.2))
            };
            if let Some((i, place, score)) =
                pick(0..reserve_from).or_else(|| pick(reserve_from..candidates.len()))
            {
                let (inside, columns, rows, _) = outline_shape(&candidates[i], g, cov, place, GRID);
                return Fitted {
                    shape: shape_of(inside, columns, rows),
                    own_score,
                    drawn: Some((score, c.clone())),
                    source: Some(sources[i].clone()),
                    fallback: false,
                };
            }
            return method_a();
        }
        // Not the character the code suggests, or drawn at another size or height (signs,
        // fractions): whichever outline fits the glyph's own ink box best.
        // The code's own character first, with a lower bar: a different drawing of the
        // same character beats the bitmap rebuild. GT4's table is not Windows-1252 /
        // Latin-1 throughout: it leaves some signs out (no `¦`, so its 0xA6 is `§`) and
        // moves others (its 0x88 is `‡`, 0x87 in Windows-1252), so the neighbouring codes'
        // characters are tried too.
        // Never a letter drawn as another letter: it would read wrong. (A sign in place of
        // a letter is a code whose character is not the one the guess says.)
        let letter = |text: &str| text.chars().all(char::is_alphabetic);
        let code_letter = code_char(g.code).is_some_and(char::is_alphabetic);
        // Nor a digit as a sign (the meters' 1 once came out as a bracket), nor as another
        // digit (FC_48's italic 1 came out as a 7): GT4 keeps the digits at their codes.
        let code_digit = g.code < 0x80 && (g.code as u8).is_ascii_digit();
        // Nor an ASCII letter as a sign (FC_48's L came out as `‘`): GT4's tables move signs
        // and accented letters, not A to Z (a meter font that moves its letters moves them
        // to a neighbouring code, which `own` takes).
        let code_ascii_letter = g.code < 0x80 && (g.code as u8).is_ascii_alphabetic();
        // The outline font and the extra ones first; the reserve faces only when none of
        // theirs fits (the Outfit set keeps its own letters over a closer Helvetica Neue).
        let pick = |range: std::ops::Range<usize>| -> Option<(usize, Place, f32)> {
            // A digit is its own code's, never a neighbour's.
            let codes = if code_digit {
                vec![g.code]
            } else {
                vec![g.code - 1, g.code, g.code + 1]
            };
            let own = codes
                .into_iter()
                .filter_map(code_char)
                .flat_map(|c| {
                    let (c, labels) = (c.to_string(), &labels);
                    range.clone().filter(move |&i| labels[i] == c)
                })
                .filter_map(|i| search(&candidates[i..i + 1], g, cov).map(|(_, p, s)| (i, p, s)))
                .max_by(|a, b| a.2.total_cmp(&b.2))
                .filter(|(.., score)| *score >= MIN_OWN_SCORE);
            let any = search(&candidates[range.clone()], g, cov)
                .map(|(i, p, s)| (i + range.start, p, s))
                .filter(|(i, _, score)| {
                    !(code_letter && letter(&labels[*i]))
                        && !(code_digit && Some(&labels[*i]) != own_char.as_ref())
                        && !(code_ascii_letter && !letter(&labels[*i]))
                        && *score >= MIN_FREE_SCORE
                });
            // The code's character unless another one fits clearly better (a dot is not `„`).
            match (own, any) {
                (Some(own), Some(any)) if any.2 > own.2 + OWN_MARGIN => Some(any),
                (Some(own), _) => Some(own),
                (None, any) => any,
            }
        };
        let best = pick(0..reserve_from).or_else(|| pick(reserve_from..candidates.len()));
        if let Some((i, place, score)) = best {
            let (inside, columns, rows, _) = outline_shape(&candidates[i], g, cov, place, GRID);
            return Fitted {
                shape: shape_of(inside, columns, rows),
                own_score,
                drawn: Some((score, labels[i].clone())),
                source: Some(sources[i].clone()),
                fallback: false,
            };
        }
        method_a()
    });
    let (mut fallback, mut total, mut drawn, mut scores) = (Vec::new(), 0.0, 0, Vec::new());
    let (mut free, mut characters) = (Vec::new(), Vec::new());
    let mut shapes: Vec<(&Glyph, Shape, bool)> = Vec::with_capacity(fitted.len());
    for ((g, ..), fit) in glyphs.iter().zip(fitted) {
        scores.extend(fit.own_score.map(|score| (g.code, score)));
        free.extend(fit.source.map(|source| (g.code, source)));
        if fit.fallback {
            fallback.push(g.code);
        }
        let outlined = fit.drawn.is_some();
        if let Some((score, character)) = fit.drawn {
            total += score;
            drawn += 1;
            characters.push((g.code, character));
        }
        shapes.push((*g, fit.shape, outlined));
    }
    // The outline font's weight to the original's: its glyphs grown (or kept) so their area
    // matches the original coverage of the same glyphs.
    let target: f64 = shapes
        .iter()
        .zip(&glyphs)
        .filter(|((.., outlined), _)| *outlined)
        .map(|(_, (.., cov, _))| cov.iter().map(|&c| c as f64).sum::<f64>())
        .sum::<f64>()
        * (GRID * GRID) as f64;
    // Growth is in whole steps of the sample grid (squared distances are integers), so take the
    // step whose area is nearest; up to half a texel.
    let within = cells_within(
        shapes
            .iter()
            .filter(|(.., outlined)| *outlined)
            .map(|(_, s, _)| s),
        GRID * GRID / 4,
    );
    let area = |limit: f32| within[limit as usize];
    let limit = (0..=(GRID * GRID / 4) as u32)
        .map(|d| d as f32)
        .min_by(|a, b| {
            (area(*a) - target)
                .abs()
                .total_cmp(&(area(*b) - target).abs())
        })
        .unwrap_or(0.0);
    let bold = limit.sqrt() / GRID as f32;
    let weight = (area(0.0) / target.max(1e-9)) as f32;
    if limit > 0.0 {
        let grown = parallel::map(&shapes, |(_, s, outlined)| {
            outlined.then(|| {
                let rows = s.inside.len() / s.columns;
                let inside = s.distance.iter().map(|&d| d <= limit).collect();
                shape_of(inside, s.columns, rows)
            })
        });
        for ((_, s, _), grown) in shapes.iter_mut().zip(grown) {
            if let Some(grown) = grown {
                *s = grown;
            }
        }
    }
    let shapes: Vec<(&Glyph, Shape)> = shapes.into_iter().map(|(g, s, _)| (g, s)).collect();
    let growth = rim_growth(&shapes, atlas, &levels);
    let common = common_scale(&shapes, growth);
    let rebuilt = parallel::map(&shapes, |(g, s)| (g.code, finish(s, g, growth, common)));
    let fit = OutlineFit {
        scale,
        stretch,
        bold,
        weight,
        score: total / drawn.max(1) as f32,
        fallback,
        scores,
        free,
        characters,
    };
    Ok((rebuilt, growth, fit))
}

/// A baked word picture redrawn from an outline font (#258): `text` set in the best-fitting
/// face, fitted to the picture's ink by score (size, width, spacing), as 4x RGBA over the
/// picture's box, and the fit's score. The picture's own palette gives the two colours (the
/// dark ink and the lighter halo around it) and the halo's falloff with the distance from
/// the ink, measured on the original, so the redraw keeps the game's look with a crisp edge.
/// `None` when the picture has no ink or no face has all the characters.
pub fn rebuild_label(
    indices: &[u8],
    width: usize,
    height: usize,
    clut: &[u32; 16],
    text: &str,
    faces: &[&crate::outline::Face],
) -> Result<Option<(Vec<u8>, f32)>> {
    use crate::outline::Outline;
    let colour = |c: u32| {
        let (r, g, b) = (
            (c & 255) as f32,
            ((c >> 8) & 255) as f32,
            ((c >> 16) & 255) as f32,
        );
        let alpha = (((c >> 24) & 255) as f32 / 128.0).min(1.0);
        (
            [r, g, b],
            alpha,
            (0.299 * r + 0.587 * g + 0.114 * b) / 255.0,
        )
    };
    let mut used = [0usize; 16];
    for &i in indices {
        used[i as usize & 15] += 1;
    }
    let entries: Vec<usize> = (0..16).filter(|&i| used[i] > 0).collect();
    // Ink: the darkest of the nearly opaque entries; halo: the most used light entry.
    let ink = entries
        .iter()
        .copied()
        .filter(|&i| colour(clut[i]).1 >= 0.9)
        .min_by(|&a, &b| colour(clut[a]).2.total_cmp(&colour(clut[b]).2));
    let halo = entries
        .iter()
        .copied()
        .filter(|&i| colour(clut[i]).2 > 0.6 && colour(clut[i]).1 > 0.2)
        .max_by_key(|&i| used[i]);
    let (Some(ink), Some(halo)) = (ink, halo) else {
        return Ok(None);
    };
    let (ink_rgb, _, ink_lum) = colour(clut[ink]);
    let (halo_rgb, _, halo_lum) = colour(clut[halo]);
    if halo_lum - ink_lum < 0.3 {
        return Ok(None);
    }
    // Ink coverage of each texel: how much of its opacity is ink rather than halo.
    let cov: Vec<f32> = indices
        .iter()
        .map(|&i| {
            let (_, alpha, lum) = colour(clut[i as usize & 15]);
            alpha * ((halo_lum - lum) / (halo_lum - ink_lum)).clamp(0.0, 1.0)
        })
        .collect();
    if cov.iter().sum::<f32>() < 1.0 {
        return Ok(None);
    }
    let glyph = Glyph {
        code: 0,
        left: 0,
        top: 0,
        width: width as u8,
        height: height as u8,
        advance: width as u8,
        x: 0,
        y: 0,
        left_profile: None,
        right_profile: None,
    };
    let mut candidates = Vec::new();
    for face in faces {
        let parsed = face.parsed()?;
        for spacing in [0.92, 1.0, 1.08] {
            candidates.extend(Outline::of_text(&parsed, text, spacing));
        }
    }
    let Some((i, place, score)) = search(&candidates, &glyph, &cov) else {
        return Ok(None);
    };
    let (inside, columns, rows, _) = outline_shape(&candidates[i], &glyph, &cov, place, GRID);
    let shape = shape_of(inside, columns, rows);
    // The halo's alpha by distance from the ink (texels, quarter-texel bins), from the texels
    // that are not ink.
    const BIN: f32 = 0.25;
    const BINS: usize = 24;
    let (mut sum, mut count) = ([0f32; BINS], [0u32; BINS]);
    let offset = PAD * GRID;
    for y in 0..height {
        for x in 0..width {
            if cov[y * width + x] >= 0.02 {
                continue;
            }
            let cell =
                (offset + y * GRID + GRID / 2) * shape.columns + offset + x * GRID + GRID / 2;
            let d = shape.distance[cell].sqrt() / GRID as f32;
            let bin = ((d / BIN) as usize).min(BINS - 1);
            sum[bin] += colour(clut[indices[y * width + x] as usize & 15]).1;
            count[bin] += 1;
        }
    }
    let mut profile = [0f32; BINS];
    let mut previous = 1.0f32;
    for k in 0..BINS {
        // Never rising with the distance, and empty bins carry the last value on.
        let value = if count[k] > 0 {
            sum[k] / count[k] as f32
        } else {
            previous
        };
        profile[k] = value.min(previous);
        previous = profile[k];
    }
    let halo_alpha = |d: f32| -> f32 {
        let at = (d / BIN - 0.5).max(0.0);
        let (k, t) = (at as usize, at.fract());
        if k + 1 >= BINS {
            profile[BINS - 1]
        } else {
            profile[k] * (1.0 - t) + profile[k + 1] * t
        }
    };
    let (ow, oh) = (width * SCALE, height * SCALE);
    let per = 1.0 / (SS * SS) as f32;
    let mut out = Vec::with_capacity(ow * oh * 4);
    for py in 0..oh {
        for px in 0..ow {
            let (mut f, mut a) = (0.0f32, 0.0f32);
            for sy in 0..SS {
                let row = (offset + py * SS + sy) * shape.columns + offset + px * SS;
                for sx in 0..SS {
                    let cell = row + sx;
                    if shape.inside[cell] {
                        f += per;
                        a += per;
                    } else {
                        a += per * halo_alpha(shape.distance[cell].sqrt() / GRID as f32);
                    }
                }
            }
            let rgb: Vec<u8> = (0..3)
                .map(|c| {
                    let premultiplied = ink_rgb[c] * f + halo_rgb[c] * (a - f).max(0.0);
                    if a > 0.0 {
                        (premultiplied / a).round().clamp(0.0, 255.0) as u8
                    } else {
                        0
                    }
                })
                .collect();
            out.extend([
                rgb[0],
                rgb[1],
                rgb[2],
                (a * 255.0).round().clamp(0.0, 255.0) as u8,
            ]);
        }
    }
    Ok(Some((out, score)))
}

/// A font's whole atlas region at [`SCALE`] in one CLUT variant (RGBA,
/// straight alpha): the original magnified bilinear, as the GS samples it,
/// with every rebuilt glyph written over its box (atlas x / y times
/// [`SCALE`]). Texels outside the glyph boxes (pictures no glyph points at)
/// stay as the original.
pub fn atlas_rgba(
    font: &Font,
    atlas: &Atlas4,
    rebuilt: &[(u16, Rebuilt)],
    levels: &Levels,
    variant: usize,
) -> Vec<u8> {
    let (w, h) = (atlas.width as usize, atlas.rows as usize);
    let clut = &atlas.cluts[variant];
    let original: Vec<u8> = atlas
        .indices
        .iter()
        .flat_map(|&i| texel_rgba(clut[i as usize]))
        .collect();
    let mut out = upscale(&original, w, h, SCALE, true);
    let outlined = variant != levels.plain;
    let width = w * SCALE;
    // Nothing outside the glyphs' boxes: the original's texels between them (the edge of a
    // neighbour's rim) are read by the filter at a box edge and show as thin lines.
    let mut kept = vec![false; w * h * SCALE * SCALE];
    for (code, glyph) in rebuilt {
        let Some(record) = font.glyph(*code) else {
            continue;
        };
        let (x0, y0) = (record.x as usize * SCALE, record.y as usize * SCALE);
        for y in y0..(y0 + glyph.height).min(h * SCALE) {
            for x in x0..(x0 + glyph.width).min(width) {
                kept[y * width + x] = true;
            }
        }
    }
    for (pixel, keep) in out.as_chunks_mut::<4>().0.iter_mut().zip(&kept) {
        if !keep {
            pixel.fill(0);
        }
    }
    for (code, glyph) in rebuilt {
        let Some(record) = font.glyph(*code) else {
            continue;
        };
        let pixels = rgba(glyph, levels, outlined);
        let (x0, y0) = (record.x as usize * SCALE, record.y as usize * SCALE);
        let columns = glyph.width.min(width.saturating_sub(x0));
        for y in 0..glyph.height.min((h * SCALE).saturating_sub(y0)) {
            let to = ((y0 + y) * width + x0) * 4;
            let from = y * glyph.width * 4;
            out[to..to + columns * 4].copy_from_slice(&pixels[from..from + columns * 4]);
        }
    }
    out
}

/// Straight-alpha RGBA magnified by `scale`, nearest or bilinear between
/// texel centres (as the GS filters), clamped at the edges.
pub fn upscale(rgba: &[u8], w: usize, h: usize, scale: usize, bilinear: bool) -> Vec<u8> {
    let mut out = vec![0u8; w * scale * h * scale * 4];
    let texel = |x: isize, y: isize, c: usize| {
        let (x, y) = (
            x.clamp(0, w as isize - 1) as usize,
            y.clamp(0, h as isize - 1) as usize,
        );
        rgba[(y * w + x) * 4 + c] as f32
    };
    for py in 0..h * scale {
        for px in 0..w * scale {
            let (u, v) = (
                (px as f32 + 0.5) / scale as f32 - 0.5,
                (py as f32 + 0.5) / scale as f32 - 0.5,
            );
            for c in 0..4 {
                let value = if bilinear {
                    let (x0, y0) = (u.floor() as isize, v.floor() as isize);
                    let (fx, fy) = (u - u.floor(), v - v.floor());
                    let top = texel(x0, y0, c) * (1.0 - fx) + texel(x0 + 1, y0, c) * fx;
                    let bottom = texel(x0, y0 + 1, c) * (1.0 - fx) + texel(x0 + 1, y0 + 1, c) * fx;
                    top * (1.0 - fy) + bottom * fy
                } else {
                    texel((px / scale) as isize, (py / scale) as isize, c)
                };
                out[(py * w * scale + px) * 4 + c] = value.round() as u8;
            }
        }
    }
    out
}

/// A CLUT entry as straight RGBA, GS alpha 0x80 = 255.
fn texel_rgba(c: u32) -> [u8; 4] {
    [
        c as u8,
        (c >> 8) as u8,
        (c >> 16) as u8,
        ((c >> 24) * 2).min(255) as u8,
    ]
}

/// RGBA (straight alpha, 0..255) of a rebuilt glyph in one variant.
pub fn rgba(glyph: &Rebuilt, levels: &Levels, outlined: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(glyph.fill.len() * 4);
    if !outlined {
        for &f in &glyph.plain {
            out.extend([255, 255, 255, (f * 255.0).round() as u8]);
        }
        return out;
    }
    for (&f, &r) in glyph.fill.iter().zip(&glyph.rim) {
        // The fill's own edge darkens towards the rim as the game's table says.
        let grey = (levels.grey_at(f) * 255.0).round() as u8;
        out.extend([grey, grey, grey, (r.max(f) * 255.0).round() as u8]);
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
            out.extend(texel_rgba(clut[atlas.indices[at] as usize]));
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
            let g = finish(&s, &glyph, 0.0, 1.0);
            // Coverage 0.5 / 1 / 1 / 0.5 across texels 2..5: the edge is at 2.5 and 5.5 texels
            // (the half-covered texels' centres), so the bar is 3 texels wide: 12 output pixels.
            let middle = g.height / 2 * g.width;
            let ink: f32 = g.fill[middle..middle + g.width].iter().sum();
            assert!((ink - 12.0).abs() < 0.6, "{filter:?}: {ink}");
            let left = (0..g.width).find(|&x| g.fill[middle + x] > 0.5).unwrap();
            assert!((9..=11).contains(&left), "{filter:?}: {left}");
        }
    }

    #[test]
    fn only_the_outlined_fill_makes_room_for_the_rim() {
        // The bar fills the box's height and a 3-texel rim does not fit beside it in 8 texels: the
        // outlined fill shrinks, the plain one (no rim drawn) keeps the bar's size (#267).
        let (atlas, glyph) = bar();
        let s = shape(&atlas, &levels(), &glyph, Filter::CatmullRom);
        let g = finish(&s, &glyph, 3.0, 1.0);
        let middle = g.height / 2 * g.width;
        let ink = |fill: &[f32]| -> f32 { fill[middle..middle + g.width].iter().sum() };
        assert!((ink(&g.plain) - 12.0).abs() < 0.6, "{}", ink(&g.plain));
        assert!(ink(&g.fill) < 10.0, "{}", ink(&g.fill));
        let all = |fill: &[f32]| -> f32 { fill.iter().sum() };
        assert!(all(&g.plain) > all(&g.fill) * 1.3);
    }
}
