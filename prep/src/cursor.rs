//! The menus' cursor (#406), redrawn as vectors of our own: the arrow of the GT Mode map, the showrooms
//! and the License Center is a 32 x 32 4-bit picture that covers about three pixels a texel at 3.25x.
//! `projects/cursor/US/CursorRoot.gpb` holds its three states, each a `Tex1` set with a true-size PSMT4
//! upload: yellow, grey (a button was pressed; the yellow picture with another CLUT) and waiting (the
//! yellow arrow under a clock).
//!
//! The drawing is two flat facets over a blurred shadow, plus the clock's ring, hands and dark glass. The
//! measures below were fitted to the texels of the US disc by drawing the shapes at the original's size
//! and lowering the difference; the arrow's colours are read from the player's own disc. Each picture is
//! reduced to the original's size too and compared with it ([`difference`]), so a disc with another cursor
//! keeps the game's.

use std::path::Path;

use crate::Result;
use crate::labels::Picture;
use crate::manifest::{self, Entry};
use crate::sharp::SCALE;
use crate::tex1::PSMT4;
use crate::vol::Volume;

/// Where the US build keeps the cursor.
pub const FILE: &str = "projects/cursor/US/CursorRoot.gpb";

/// The states and the offset of each one's `Tex1` set in [`FILE`].
pub const STATES: &[(&str, usize)] = &[("arrow", 0x1b00), ("pressed", 0x1db0), ("waiting", 0x2060)];

/// Over this [`difference`] the drawing is not the disc's cursor, and the picture stays as the game has it. The US
/// disc's three are at 0.02 to 0.05.
pub const MAX_DIFFERENCE: f32 = 0.08;

/// Texels a side.
const SIZE: usize = 32;
/// Output pixels a side.
const SIDE: usize = SIZE * SCALE;
/// Samples a side of an output pixel.
const SAMPLES: usize = 4;
/// Texels around the picture that the shadow is blurred over, so the blur does not see the picture's edge.
const MARGIN: usize = 8;

type Point = (f32, f32);
/// Red, green, blue multiplied by the alpha, and the alpha, 0 to 1.
type Colour = [f32; 4];

// The arrow, in texels (x right, y down): its tip, its two barbs and the notch between them. The fold from the tip to
// the notch splits it in a dark and a bright facet.
const TIP: Point = (16.52, 0.29);
const LEFT: Point = (6.76, 28.29);
const NOTCH: Point = (16.56, 21.53);
const RIGHT: Point = (26.44, 28.58);
/// The arrow's shadow: how far it falls, its blur (a Gaussian's sigma) and its darkest alpha.
const SHADOW: (Point, f32, f32) = ((-3.84, 2.97), 1.46, 0.685);
/// A texel well inside each facet, where its colour is read.
const DARK_TEXEL: (usize, usize) = (13, 19);
const BRIGHT_TEXEL: (usize, usize) = (19, 19);

// The clock over the waiting arrow.
const CLOCK: Point = (21.0, 19.99);
const RING: (f32, f32) = (7.96, 10.04);
/// The alpha of the black glass inside the ring.
const GLASS: f32 = 0.435;
/// The hands, from one end to the other through the clock's middle, and half their width.
const HANDS: [Point; 3] = [(22.59, 14.95), (20.65, 20.67), (25.35, 22.37)];
const HAND: f32 = 1.01;
/// The ring's shadow, which also darkens the glass: how far it falls, the width of its soft edge and its alpha.
const CLOCK_SHADOW: (Point, f32, f32) = ((0.11, 1.17), 0.395, 0.392);
/// A texel of the ring.
const RING_TEXEL: (usize, usize) = (13, 15);

#[derive(Debug, Clone)]
pub struct Report {
    pub state: &'static str,
    /// Against the original ([`difference`]); infinite when the disc has no such picture.
    pub difference: f32,
    pub file: Option<String>,
}

/// Writes each state at 4x as `<prefix>cursor.<n>.png` into `out` and returns their manifest entries.
pub fn generate(volume: &Volume, prefix: &str, out: &Path) -> Result<(Vec<Entry>, Vec<Report>)> {
    let Some(file) = volume.find(FILE) else {
        return Ok((Vec::new(), Vec::new()));
    };
    let data = volume.read(file)?;
    let pictures: Vec<Option<Picture>> = STATES
        .iter()
        .map(|&(_, offset)| {
            data.get(offset..)
                .and_then(Picture::read)
                .filter(|p| (p.width, p.height) == (SIZE, SIZE))
        })
        .collect();
    let (mut entries, mut reports) = (Vec::new(), Vec::new());
    for (n, (&(state, _), picture)) in STATES.iter().zip(&pictures).enumerate() {
        let mut report = Report {
            state,
            difference: f32::INFINITY,
            file: None,
        };
        // The waiting picture's own CLUT is short of arrow colours: it takes the yellow arrow's.
        let clock = state == "waiting";
        let arrow = if clock { &pictures[0] } else { picture };
        if let (Some(picture), Some(arrow)) = (picture, arrow) {
            let paint = Paint {
                dark: rgb(arrow, DARK_TEXEL),
                bright: rgb(arrow, BRIGHT_TEXEL),
                ring: clock.then(|| rgb(picture, RING_TEXEL)),
            };
            let drawn = draw(&paint);
            report.difference = difference(&drawn, picture);
            if report.difference <= MAX_DIFFERENCE {
                let name = format!("{prefix}cursor.{n}.png");
                std::fs::write(
                    out.join(&name),
                    crate::png::rgba(SIDE, SIDE, &straight(&drawn)),
                )?;
                entries.push(Entry {
                    psm: PSMT4,
                    tw: picture.tw,
                    th: picture.th,
                    width: SIZE as u32,
                    rows: SIZE as u32,
                    region_key: manifest::region_key(&picture.indices),
                    clut_key: manifest::clut_key(&picture.clut),
                    scale: SCALE as u32,
                    file: name.clone(),
                });
                report.file = Some(name);
            }
        }
        reports.push(report);
    }
    Ok((entries, reports))
}

/// What a state is painted with.
struct Paint {
    dark: [f32; 3],
    bright: [f32; 3],
    /// The clock's ring and hands, when there is a clock.
    ring: Option<[f32; 3]>,
}

fn texel(picture: &Picture, (x, y): (usize, usize)) -> [u8; 4] {
    picture.clut[picture.indices[y * picture.width + x] as usize].to_le_bytes()
}

fn rgb(picture: &Picture, at: (usize, usize)) -> [f32; 3] {
    let c = texel(picture, at);
    std::array::from_fn(|k| c[k] as f32 / 255.0)
}

fn in_triangle(a: Point, b: Point, c: Point, (x, y): Point) -> bool {
    let side = |p: Point, q: Point| (q.0 - p.0) * (y - p.1) - (q.1 - p.1) * (x - p.0);
    let (u, v, w) = (side(a, b), side(b, c), side(c, a));
    (u >= 0.0 && v >= 0.0 && w >= 0.0) || (u <= 0.0 && v <= 0.0 && w <= 0.0)
}

fn on_dark(p: Point) -> bool {
    in_triangle(TIP, LEFT, NOTCH, p)
}

fn on_bright(p: Point) -> bool {
    in_triangle(TIP, NOTCH, RIGHT, p)
}

fn distance(a: Point, b: Point) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

fn to_segment(a: Point, b: Point, p: Point) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    distance((a.0 + t * dx, a.1 + t * dy), p)
}

/// `over` on top of `under`, both premultiplied.
fn cover(under: &mut Colour, over: Colour) {
    for k in 0..4 {
        under[k] = over[k] + under[k] * (1.0 - over[3]);
    }
}

fn opaque([r, g, b]: [f32; 3]) -> Colour {
    [r, g, b, 1.0]
}

/// The arrow's shadow, one alpha per output pixel.
fn shadow() -> Vec<f32> {
    let ((dx, dy), sigma, alpha) = SHADOW;
    let side = (SIZE + 2 * MARGIN) * SCALE;
    let mut mask: Vec<f32> = (0..side * side)
        .map(|i| {
            let hits = samples(i, side)
                .map(|(x, y)| (x - MARGIN as f32 - dx, y - MARGIN as f32 - dy))
                .filter(|&p| on_dark(p) || on_bright(p))
                .count();
            hits as f32 / (SAMPLES * SAMPLES) as f32
        })
        .collect();
    let sigma = sigma * SCALE as f32;
    let reach = (3.0 * sigma).ceil() as usize;
    let mut kernel: Vec<f32> = (0..=2 * reach)
        .map(|i| (-(i as f32 - reach as f32).powi(2) / (2.0 * sigma * sigma)).exp())
        .collect();
    let sum: f32 = kernel.iter().sum();
    kernel.iter_mut().for_each(|k| *k /= sum);
    // Rows, then columns: each pass blurs the rows and turns the picture on its side.
    for _ in 0..2 {
        let mut turned = vec![0.0f32; side * side];
        for y in 0..side {
            let row = &mask[y * side..(y + 1) * side];
            for x in 0..side {
                turned[x * side + y] = kernel
                    .iter()
                    .enumerate()
                    .filter_map(|(k, w)| Some(w * row.get((x + k).checked_sub(reach)?)?))
                    .sum();
            }
        }
        mask = turned;
    }
    let margin = MARGIN * SCALE;
    (0..SIDE * SIDE)
        .map(|i| alpha * mask[(i / SIDE + margin) * side + i % SIDE + margin])
        .collect()
}

/// The places, in texels, where output pixel `i` of a picture `side` pixels wide is sampled.
fn samples(i: usize, side: usize) -> impl Iterator<Item = Point> {
    let at = |i: usize, s: usize| (i as f32 + (s as f32 + 0.5) / SAMPLES as f32) / SCALE as f32;
    (0..SAMPLES * SAMPLES).map(move |s| (at(i % side, s % SAMPLES), at(i / side, s / SAMPLES)))
}

/// The picture at 4x.
fn draw(paint: &Paint) -> Vec<Colour> {
    let shadow = shadow();
    (0..SIDE * SIDE)
        .map(|i| {
            let mut sum = [0.0f32; 4];
            for p in samples(i, SIDE) {
                let mut c = [0.0, 0.0, 0.0, shadow[i]];
                if on_dark(p) {
                    c = opaque(paint.dark);
                } else if on_bright(p) {
                    c = opaque(paint.bright);
                }
                if let Some(ring) = paint.ring {
                    draw_clock(&mut c, ring, p);
                }
                for k in 0..4 {
                    sum[k] += c[k];
                }
            }
            sum.map(|v| v / (SAMPLES * SAMPLES) as f32)
        })
        .collect()
}

fn draw_clock(c: &mut Colour, ring: [f32; 3], p: Point) {
    let ((dx, dy), soft, alpha) = CLOCK_SHADOW;
    let from_shadow = distance((CLOCK.0 + dx, CLOCK.1 + dy), p) - RING.1;
    cover(
        c,
        [0.0, 0.0, 0.0, alpha / (1.0 + (from_shadow / soft).exp())],
    );
    let from_middle = distance(CLOCK, p);
    if from_middle >= RING.1 {
        return;
    }
    cover(c, [0.0, 0.0, 0.0, GLASS]);
    if from_middle > RING.0 || HANDS.windows(2).any(|h| to_segment(h[0], h[1], p) < HAND) {
        cover(c, opaque(ring));
    }
}

/// Straight-alpha RGBA bytes.
fn straight(pixels: &[Colour]) -> Vec<u8> {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    pixels
        .iter()
        .flat_map(|&[r, g, b, a]| {
            let k = if a > 0.0 { 1.0 / a } else { 0.0 };
            [byte(r * k), byte(g * k), byte(b * k), byte(a)]
        })
        .collect()
}

/// The root mean square difference between a drawing reduced to the original's size and the original, colours
/// multiplied by their alpha, 0 to 1.
fn difference(drawn: &[Colour], picture: &Picture) -> f32 {
    let mut sum = 0.0;
    for y in 0..SIZE {
        for x in 0..SIZE {
            let c = texel(picture, (x, y));
            let a = c[3] as f32 / 128.0;
            for k in 0..4 {
                let original = if k < 3 { c[k] as f32 / 255.0 * a } else { a };
                let reduced = (0..SCALE * SCALE)
                    .map(|s| drawn[(y * SCALE + s / SCALE) * SIDE + x * SCALE + s % SCALE][k])
                    .sum::<f32>()
                    / (SCALE * SCALE) as f32;
                sum += (reduced - original).powi(2);
            }
        }
    }
    (sum / (4 * SIZE * SIZE) as f32).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAINT: Paint = Paint {
        dark: [0.5, 0.25, 0.0],
        bright: [1.0, 0.5, 0.0],
        ring: None,
    };

    fn at(pixels: &[Colour], x: f32, y: f32) -> Colour {
        pixels[(y * SCALE as f32) as usize * SIDE + (x * SCALE as f32) as usize]
    }

    #[test]
    fn facets_shadow_and_clear() {
        let drawn = draw(&PAINT);
        assert_eq!(at(&drawn, 13.5, 19.5), opaque(PAINT.dark));
        assert_eq!(at(&drawn, 19.5, 19.5), opaque(PAINT.bright));
        assert_eq!(at(&drawn, 31.5, 0.5), [0.0; 4]);
        // The shadow falls to the left, black and not opaque.
        let [r, g, b, a] = at(&drawn, 8.5, 18.5);
        assert_eq!([r, g, b], [0.0; 3]);
        assert!((0.2..0.7).contains(&a), "{a}");
    }

    #[test]
    fn the_clock_covers_the_arrow() {
        let drawn = draw(&Paint {
            ring: Some([0.75; 3]),
            ..PAINT
        });
        let ring = CLOCK.0 - (RING.0 + RING.1) / 2.0;
        assert_eq!(at(&drawn, ring, CLOCK.1), [0.75, 0.75, 0.75, 1.0]);
        // Through the glass the facet shows, darker.
        let [r, .., a] = at(&drawn, 18.0, 18.0);
        assert!(r > 0.2 && r < 0.5 && a > 0.99, "{r} {a}");
    }

    #[test]
    fn another_picture_is_not_taken_for_the_cursor() {
        let blank = Picture {
            indices: vec![0; SIZE * SIZE],
            width: SIZE,
            height: SIZE,
            tw: 5,
            th: 5,
            clut: [0; 16],
        };
        assert!(difference(&draw(&PAINT), &blank) > MAX_DIFFERENCE);
    }
}
