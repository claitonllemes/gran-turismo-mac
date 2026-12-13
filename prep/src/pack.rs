//! Texture packs (#255): the game's own textures, taken from a texture dump of a run, enlarged outside the game and
//! loaded by the hardware renderer by content (#240), like the fonts and the GT Mode map.
//!
//! Two steps around the enlarger (folder in, folder out):
//!
//! - **Export** (`prep pack-export`): every indexed texture the run drew (PSMT4 or PSMT8 with a PSMCT32 CLUT, no
//!   mipmaps: what `replacement_for` takes), one PNG per CLUT it was drawn with, the CLUT applied, named by rank of
//!   screen area (`t0001.png` is the largest). The pictures are opaque, the colour only: the GS alpha is often a blend
//!   factor, and an enlarger given it spoils the colour where it is low (#310). The alpha of the pictures that have one
//!   goes to `alpha/` as grey PNGs. `export.tsv` is a replacement manifest at scale 1: the keys of each file. The
//!   region is the whole 2^TW x 2^TH texture, as the dump holds it.
//!   `list.tsv` holds each file's share of the screen area, in rank order.
//! - **Build** (`prep pack-build`): the files put through the enlarger (the pick is which ones were enlarged; the name
//!   only has to hold `t0001` before the end or a character that is not a letter or a digit) are checked against the
//!   export (a whole scale, the same in both directions, at most 16), textures larger than 64 x 64 in the tail of the
//!   export's `list.tsv` (past 95% of the screen area: seen small) reduced to 2x for GPU memory, get the original's
//!   alpha enlarged bilinear (or none), and are written with the pack's `manifest.tsv`.
//!
//! The pictures are derived from the player's disc: they stay on their machine (the repository holds only this tool).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::manifest::{self, Entry};
use crate::tex1::{PSMCT32, PSMT4, PSMT8};
use crate::texdump::Texture;
use crate::{Result, invalid, png};

/// The export's manifest, beside its pictures.
pub const EXPORT: &str = "export.tsv";
/// The largest enlargement a pack takes (the map's limit).
pub const MAX_SCALE: usize = 16;
/// The export's list: each file's format, size, share of the textured screen area and screen box, in rank order.
pub const LIST: &str = "list.tsv";
/// The share of the screen area (percent) the largest textures keep the enlarger's scale for. The rest, the tail,
/// is seen small: there a large texture goes into the pack at most [`LARGE_SCALE`].
pub const KEEP_SHARE: f64 = 95.0;
/// Textures with more texels than this (larger than 64 x 64) in the tail go into the pack at most [`LARGE_SCALE`]:
/// they hold most of a pack's GPU memory (New York, #310: ~500 MB with all of them at 4x, ~215 MB with these at 2x),
/// while the small tiles keep the enlarger's scale.
pub const LARGE_TEXELS: usize = 64 * 64;
/// The scale a large texture of the tail is reduced to, when its enlargement is a whole multiple of it.
pub const LARGE_SCALE: usize = 2;

/// One texture and CLUT the run drew, a pack candidate.
pub struct Candidate {
    pub entry: Entry,
    pub width: usize,
    pub height: usize,
    /// The CLUT applied, straight alpha.
    pub rgba: Vec<u8>,
    /// GS pixels covered over the run (all dump textures with these keys).
    pub area: f64,
    /// The screen box over the run (GS pixels).
    pub screen: Option<(i32, i32, i32, i32)>,
}

/// What [`candidates`] left out, by reason (a count of texture and CLUT pairs).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Skipped {
    /// Already replaced by a manifest given to [`candidates`] (the sharp fonts: their region, not the whole texture).
    pub covered: usize,
    pub mipmapped: usize,
    pub not_ct32: usize,
    pub no_picture: usize,
}

/// Whether an entry of another manifest (the fonts) already replaces this texture with this CLUT: same format and
/// size, same CLUT, and its region (the top left `width` x `rows`) holds the same indices. The fonts key only the part
/// they draw, so a texture whose rest of memory changes is still theirs.
fn covered(t: &Texture, clut_key: u64, by: &[Entry]) -> bool {
    by.iter().any(|e| {
        e.psm == t.psm
            && e.clut_key == clut_key
            && (1u32 << e.tw) == t.width
            && (1u32 << e.th) == t.height
            && e.width <= t.width
            && e.rows <= t.height
            && {
                let w = t.width as usize;
                let region: Vec<u8> = (0..e.rows as usize)
                    .flat_map(|y| &t.indices[y * w..y * w + e.width as usize])
                    .copied()
                    .collect();
                manifest::region_key(&region) == e.region_key
            }
    })
}

/// The textures of a dump a pack can replace, largest screen area first; one per content key (the same texture at two
/// places in GS memory is one candidate). Those an entry of `covered` already replaces are left out.
pub fn candidates(textures: &[Texture], covered_by: &[Entry]) -> (Vec<Candidate>, Skipped) {
    let mut skipped = Skipped::default();
    let mut out: Vec<Candidate> = Vec::new();
    let mut at: HashMap<(u8, u8, u8, u64, u64), usize> = HashMap::new();
    for t in textures {
        let drawn: Vec<_> = t.cluts.iter().filter(|c| c.area > 0.0).collect();
        if drawn.is_empty() || (t.psm != PSMT4 && t.psm != PSMT8) {
            continue;
        }
        let size = (t.width * t.height) as usize;
        if !t.width.is_power_of_two() || !t.height.is_power_of_two() || t.indices.len() != size {
            skipped.no_picture += drawn.len();
            continue;
        }
        if t.mipmapped {
            skipped.mipmapped += drawn.len();
            continue;
        }
        let n = if t.psm == PSMT8 { 256 } else { 16 };
        let region = manifest::region_key(&t.indices);
        for clut in drawn {
            if clut.cpsm != PSMCT32 || clut.entries.len() != n {
                skipped.not_ct32 += 1;
                continue;
            }
            let (tw, th) = (
                t.width.trailing_zeros() as u8,
                t.height.trailing_zeros() as u8,
            );
            let key = manifest::clut_key(&clut.entries);
            if covered(t, key, covered_by) {
                skipped.covered += 1;
                continue;
            }
            if let Some(&i) = at.get(&(t.psm, tw, th, region, key)) {
                let c = &mut out[i];
                c.area += clut.area;
                c.screen = union(c.screen, t.screen);
                continue;
            }
            at.insert((t.psm, tw, th, region, key), out.len());
            out.push(Candidate {
                entry: Entry {
                    psm: t.psm,
                    tw,
                    th,
                    width: t.width,
                    rows: t.height,
                    region_key: region,
                    clut_key: key,
                    scale: 1,
                    file: String::new(),
                },
                width: t.width as usize,
                height: t.height as usize,
                rgba: rgba(&t.indices, &clut.entries),
                area: clut.area,
                screen: t.screen,
            });
        }
    }
    out.sort_by(|a, b| b.area.total_cmp(&a.area));
    let digits = out.len().to_string().len().max(4);
    for (rank, c) in out.iter_mut().enumerate() {
        c.entry.file = format!("t{:0digits$}.png", rank + 1);
    }
    (out, skipped)
}

fn union(
    a: Option<(i32, i32, i32, i32)>,
    b: Option<(i32, i32, i32, i32)>,
) -> Option<(i32, i32, i32, i32)> {
    match (a, b) {
        (Some(a), Some(b)) => Some((a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3))),
        (a, b) => a.or(b),
    }
}

/// Indices with a CLUT applied: 8-bit RGBA, straight alpha, the GS's 0x80 (and above) as 255.
pub fn rgba(indices: &[u8], clut: &[u32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(indices.len() * 4);
    for &i in indices {
        let c = clut[i as usize];
        let a = ((c >> 24) & 0xFF).min(0x80) * 255 / 0x80;
        out.extend([c as u8, (c >> 8) as u8, (c >> 16) as u8, a as u8]);
    }
    out
}

/// Where the export keeps the alpha of the pictures that are not opaque, as grey PNGs of the same names.
pub const ALPHA: &str = "alpha";

/// The [`LIST`] text: a header, then one line per candidate with its share of `total` (all candidates' area).
pub fn list(candidates: &[Candidate], total: f64) -> String {
    let mut text = String::from("file\tpsm\tsize\tarea %\tscreen box\n");
    for c in candidates {
        let (x0, y0, x1, y1) = c.screen.unwrap_or_default();
        text += &format!(
            "{}\t{}\t{}x{}\t{:.2}\t{x0},{y0} {x1},{y1}\n",
            c.entry.file,
            if c.entry.psm == PSMT8 { "T8" } else { "T4" },
            c.width,
            c.height,
            c.area * 100.0 / total.max(1.0)
        );
    }
    text
}

/// The files of a [`LIST`] in the tail: those ranked after the files before them already cover [`KEEP_SHARE`]
/// percent of the screen area.
pub fn tail(list: &str) -> std::collections::HashSet<String> {
    let mut covered = 0.0;
    let mut out = std::collections::HashSet::new();
    for line in list.lines().skip(1) {
        let mut cols = line.split('\t');
        let (Some(file), Some(share)) = (cols.next(), cols.nth(2)) else {
            continue;
        };
        if covered >= KEEP_SHARE {
            out.insert(file.to_string());
        }
        covered += share.parse::<f64>().unwrap_or(0.0);
    }
    out
}

/// Writes the candidates' pictures, `export.tsv` and [`LIST`] into `out`; `total` is the area of all candidates,
/// those left out included. The pictures are opaque (the colour only): the GS alpha is often a blend factor, not
/// coverage, and an enlarger given it spoils the colour where it is low (#310). The alpha of each picture that is
/// not opaque goes to `alpha/` for [`build`].
pub fn export(candidates: &[Candidate], total: f64, out: &Path) -> Result<()> {
    std::fs::create_dir_all(out.join(ALPHA))?;
    std::fs::write(out.join(LIST), list(candidates, total))?;
    for c in candidates {
        let mut colour = c.rgba.clone();
        colour.chunks_exact_mut(4).for_each(|px| px[3] = 255);
        std::fs::write(
            out.join(&c.entry.file),
            png::rgba(c.width, c.height, &colour),
        )?;
        if c.rgba.chunks_exact(4).any(|px| px[3] != 255) {
            let alpha: Vec<u8> = c.rgba.chunks_exact(4).map(|px| px[3]).collect();
            std::fs::write(
                out.join(ALPHA).join(&c.entry.file),
                png::grey(c.width, c.height, &alpha),
            )?;
        }
    }
    let entries: Vec<Entry> = candidates.iter().map(|c| c.entry.clone()).collect();
    std::fs::write(out.join(EXPORT), manifest::write(&entries))?;
    Ok(())
}

/// The enlarged file for an exported one: a file whose name holds the stem (`t0043`) followed by the end or by a
/// character that is not a letter or a digit (enlargers add prefixes and suffixes such as `-gigapixel-4x`). `None` when
/// there is none; an error when there are several.
pub fn enlarged_for(stem: &str, files: &[PathBuf]) -> Result<Option<PathBuf>> {
    let hits: Vec<&PathBuf> = files
        .iter()
        .filter(|f| {
            let name = f.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            name.match_indices(stem).any(|(at, _)| {
                name[at + stem.len()..]
                    .chars()
                    .next()
                    .is_none_or(|c| !c.is_alphanumeric())
            })
        })
        .collect();
    match hits.as_slice() {
        [] => Ok(None),
        [one] => Ok(Some((*one).clone())),
        many => Err(invalid(format!(
            "{stem}: {} enlarged files ({})",
            many.len(),
            many.iter()
                .map(|f| f.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ))),
    }
}

/// One enlarged picture checked against its original's size. Returns the scale and the picture with its alpha set:
/// the original's alpha enlarged bilinear when there is one (`alpha`, one byte per texel), opaque otherwise. The
/// enlarger's own alpha is never used.
pub fn check(
    original: (usize, usize, Option<&[u8]>),
    enlarged: (usize, usize, Vec<u8>),
) -> Result<(usize, Vec<u8>)> {
    let (ow, oh, alpha) = original;
    let (w, h, mut pixels) = enlarged;
    let scale = w / ow;
    if scale == 0 || w != scale * ow || h != scale * oh || scale > MAX_SCALE {
        return Err(invalid(format!(
            "{w} x {h} is not {ow} x {oh} times a whole number (at most {MAX_SCALE})"
        )));
    }
    let Some(alpha) = alpha else {
        pixels.chunks_exact_mut(4).for_each(|px| px[3] = 255);
        return Ok((scale, pixels));
    };
    let at = |x: usize, y: usize| alpha[y * ow + x] as f32;
    for y in 0..h {
        let fy = ((y as f32 + 0.5) / scale as f32 - 0.5).clamp(0.0, (oh - 1) as f32);
        let (y0, ty) = (fy.floor() as usize, fy.fract());
        let y1 = (y0 + 1).min(oh - 1);
        for x in 0..w {
            let fx = ((x as f32 + 0.5) / scale as f32 - 0.5).clamp(0.0, (ow - 1) as f32);
            let (x0, tx) = (fx.floor() as usize, fx.fract());
            let x1 = (x0 + 1).min(ow - 1);
            let top = at(x0, y0) * (1.0 - tx) + at(x1, y0) * tx;
            let bottom = at(x0, y1) * (1.0 - tx) + at(x1, y1) * tx;
            pixels[(y * w + x) * 4 + 3] = (top * (1.0 - ty) + bottom * ty).round() as u8;
        }
    }
    Ok((scale, pixels))
}

/// An enlarged picture of a large texture (more than [`LARGE_TEXELS`]) reduced to [`LARGE_SCALE`] by averaging
/// each block of texels, when its scale is a whole multiple of it; any other picture is returned as it is. [`build`]
/// calls it for the tail only. The alpha is not looked at: [`check`] sets it afterwards from the original.
pub fn fit(original: (usize, usize), enlarged: (usize, usize, Vec<u8>)) -> (usize, usize, Vec<u8>) {
    let (ow, oh) = original;
    let (w, h, pixels) = enlarged;
    let scale = if ow > 0 { w / ow } else { 0 };
    if ow * oh <= LARGE_TEXELS
        || scale <= LARGE_SCALE
        || w != scale * ow
        || h != scale * oh
        || scale % LARGE_SCALE != 0
        || pixels.len() != w * h * 4
    {
        return (w, h, pixels);
    }
    let f = scale / LARGE_SCALE;
    let (nw, nh) = (ow * LARGE_SCALE, oh * LARGE_SCALE);
    let mut out = vec![0u8; nw * nh * 4];
    for y in 0..nh {
        for x in 0..nw {
            let mut sum = [0u32; 4];
            for sy in y * f..(y + 1) * f {
                for sx in x * f..(x + 1) * f {
                    let i = (sy * w + sx) * 4;
                    sum.iter_mut()
                        .zip(&pixels[i..i + 4])
                        .for_each(|(s, &p)| *s += p as u32);
                }
            }
            let n = (f * f) as u32;
            let o = (y * nw + x) * 4;
            for c in 0..4 {
                out[o + c] = ((sum[c] + n / 2) / n) as u8;
            }
        }
    }
    (nw, nh, out)
}

/// What [`build`] did.
#[derive(Debug, Default)]
pub struct Built {
    /// Exported file, scale in the pack, scale of the enlarged picture, alpha taken from the original.
    pub files: Vec<(String, usize, usize, bool)>,
    /// Exported files with no enlarged picture (not picked).
    pub left: usize,
}

/// Builds a pack into `out` from an export folder and the enlarger's output folder. Large textures in the tail of
/// the export's [`LIST`] go in at most [`LARGE_SCALE`]; an export without a list keeps every scale.
pub fn build(export_dir: &Path, enlarged_dir: &Path, out: &Path) -> Result<Built> {
    let tail = std::fs::read_to_string(export_dir.join(LIST))
        .map(|l| tail(&l))
        .unwrap_or_default();
    let text = std::fs::read_to_string(export_dir.join(EXPORT))
        .map_err(|e| invalid(format!("{}: {e}", export_dir.join(EXPORT).display())))?;
    let exported = manifest::parse(&text)?;
    let files: Vec<PathBuf> = std::fs::read_dir(enlarged_dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("png")))
        .collect();
    std::fs::create_dir_all(out)?;
    let mut built = Built::default();
    let mut entries = Vec::new();
    for e in exported {
        let stem = e.file.trim_end_matches(".png");
        let Some(path) = enlarged_for(stem, &files)? else {
            built.left += 1;
            continue;
        };
        let (ow, oh) = (e.width as usize, e.rows as usize);
        let alpha = match std::fs::read(export_dir.join(ALPHA).join(&e.file)) {
            Ok(png) => {
                let (w, grey) = crate::texdump::grey_png(&png)
                    .ok_or_else(|| invalid(format!("{}/{}: not a grey PNG", ALPHA, e.file)))?;
                if w != ow || grey.len() != ow * oh {
                    return Err(invalid(format!(
                        "{}/{}: not {ow} x {oh} as the export says",
                        ALPHA, e.file
                    )));
                }
                Some(grey)
            }
            Err(_) => None,
        };
        let enlarged = crate::map::decode_png(&std::fs::read(&path)?)?;
        let from = if ow > 0 { enlarged.0 / ow } else { 0 };
        let enlarged = if tail.contains(&e.file) {
            fit((ow, oh), enlarged)
        } else {
            enlarged
        };
        let (scale, pixels) = check((ow, oh, alpha.as_deref()), enlarged)
            .map_err(|err| invalid(format!("{}: {err}", path.display())))?;
        std::fs::write(
            out.join(&e.file),
            png::rgba_small(ow * scale, oh * scale, &pixels),
        )?;
        built
            .files
            .push((e.file.clone(), scale, from, alpha.is_some()));
        entries.push(Entry {
            scale: scale as u32,
            ..e
        });
    }
    if entries.is_empty() {
        return Err(invalid(format!(
            "no file in {} matches the export's names",
            enlarged_dir.display()
        )));
    }
    std::fs::write(out.join(manifest::FILE), manifest::write(&entries))?;
    Ok(built)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::texdump::Clut;

    fn texture(id: &str, psm: u8, w: u32, h: u32, area: f64, mipmapped: bool) -> Texture {
        let n = if psm == PSMT8 { 256 } else { 16 };
        Texture {
            id: id.into(),
            psm,
            width: w,
            height: h,
            indices: (0..w * h).map(|i| (i % n) as u8).collect(),
            cluts: vec![Clut {
                id: "c".into(),
                cpsm: PSMCT32,
                entries: (0..n).map(|i| (0x40 + (i & 0x40)) << 24 | i).collect(),
                area,
            }],
            area,
            mipmapped,
            ..Texture::default()
        }
    }

    #[test]
    fn textures_the_fonts_replace_are_left_out() {
        // A 16 x 16 texture whose top left 8 x 4 is a font's region; the rest of its memory differs between copies.
        let font = texture("f", PSMT4, 16, 16, 30.0, false);
        let region: Vec<u8> = (0..4)
            .flat_map(|y| font.indices[y * 16..y * 16 + 8].to_vec())
            .collect();
        let entry = Entry {
            psm: PSMT4,
            tw: 4,
            th: 4,
            width: 8,
            rows: 4,
            region_key: manifest::region_key(&region),
            clut_key: manifest::clut_key(&font.cluts[0].entries),
            scale: 4,
            file: "font.png".into(),
        };
        let mut other = texture("g", PSMT4, 16, 16, 20.0, false);
        other.indices[255] = 3;
        let mut moved = texture("h", PSMT4, 16, 16, 10.0, false);
        moved.indices[0] = 9;
        let (c, skipped) = candidates(&[font, other, moved], &[entry]);
        assert_eq!(skipped.covered, 2);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].area, 10.0);
    }

    #[test]
    fn candidates_rank_by_area_and_merge_copies() {
        let small = texture("a", PSMT4, 16, 16, 10.0, false);
        let big = texture("b", PSMT8, 64, 32, 100.0, false);
        let copy = texture("c", PSMT4, 16, 16, 95.0, false);
        let mip = texture("d", PSMT4, 32, 32, 500.0, true);
        let (c, skipped) = candidates(&[small, big, copy, mip], &[]);
        assert_eq!(c.len(), 2);
        assert_eq!((c[0].entry.psm, c[0].area), (PSMT4, 105.0));
        assert_eq!((c[1].entry.tw, c[1].entry.th), (6, 5));
        assert_eq!(c[0].entry.file, "t0001.png");
        assert_eq!(skipped.mipmapped, 1);
    }

    #[test]
    fn alpha_is_scaled_from_the_gs() {
        let px = rgba(&[0, 1, 2], &[0x8011_2233, 0x4000_0000, 0xFF00_0000]);
        assert_eq!(&px[..4], &[0x33, 0x22, 0x11, 255]);
        assert_eq!(px[7], 127);
        assert_eq!(px[11], 255);
    }

    #[test]
    fn enlarged_names_match_by_stem() {
        let files: Vec<PathBuf> = [
            "000002223t0001-topaz-upscale-4x.png",
            "t00012.png",
            "t0002.png",
        ]
        .iter()
        .map(PathBuf::from)
        .collect();
        assert_eq!(
            enlarged_for("t0001", &files).unwrap(),
            Some(PathBuf::from("000002223t0001-topaz-upscale-4x.png"))
        );
        assert_eq!(
            enlarged_for("t0002", &files).unwrap(),
            Some(PathBuf::from("t0002.png"))
        );
        assert_eq!(enlarged_for("t0003", &files).unwrap(), None);
        let twice = vec![PathBuf::from("t0002.png"), PathBuf::from("t0002 copy.png")];
        assert!(enlarged_for("t0002", &twice).is_err());
    }

    #[test]
    fn check_takes_whole_scales_and_the_original_alpha() {
        let alpha = [255u8, 0];
        assert!(check((2, 1, Some(&alpha)), (5, 2, vec![255; 40])).is_err());
        assert!(check((2, 1, Some(&alpha)), (4, 3, vec![255; 48])).is_err());
        let (scale, px) = check((2, 1, Some(&alpha)), (8, 4, vec![9; 128])).unwrap();
        assert_eq!(scale, 4);
        assert_eq!((px[0], px[3], px[7 * 4 + 3]), (9, 255, 0));
        let (_, px) = check((2, 1, None), (4, 2, vec![7; 32])).unwrap();
        assert!(px.chunks_exact(4).all(|p| p[3] == 255 && p[0] == 7));
    }

    #[test]
    fn the_tail_starts_once_the_files_before_cover_the_keep_share() {
        let list = "file\tpsm\tsize\tarea %\tscreen box\n\
                    t0001.png\tT4\t128x128\t60.00\t0,0 1,1\n\
                    t0002.png\tT8\t64x64\t34.99\t0,0 1,1\n\
                    t0003.png\tT4\t256x128\t0.05\t0,0 1,1\n\
                    t0004.png\tT4\t256x128\t0.04\t0,0 1,1\n\
                    t0005.png\tT4\t16x16\t0.01\t0,0 1,1\n";
        let tail = tail(list);
        assert_eq!(tail.len(), 2);
        assert!(tail.contains("t0004.png") && tail.contains("t0005.png"));
    }

    #[test]
    fn large_textures_fit_at_most_large_scale() {
        // 128 x 64 at 4x (512 x 256), texels alternating 0 and 200 along x: reduced to 2x, each pair averaged.
        let (ow, oh) = (128, 64);
        let px: Vec<u8> = (0..ow * 4 * oh * 4)
            .flat_map(|i| [if i % 2 == 0 { 0 } else { 200 }; 4])
            .collect();
        let (w, h, out) = fit((ow, oh), (ow * 4, oh * 4, px.clone()));
        assert_eq!((w, h), (ow * 2, oh * 2));
        assert!(out.iter().all(|&v| v == 100));
        // 6x reduces too (by 3); 3x, 2x and small textures stay as they are.
        assert_eq!(
            fit((ow, oh), (ow * 6, oh * 6, vec![1; ow * 6 * oh * 6 * 4])).0,
            ow * 2
        );
        assert_eq!(
            fit((ow, oh), (ow * 3, oh * 3, vec![1; ow * 3 * oh * 3 * 4])).0,
            ow * 3
        );
        assert_eq!(fit((64, 64), (256, 256, vec![1; 256 * 256 * 4])).0, 256);
        assert_eq!(
            fit((ow, oh), (ow * 2, oh * 2, vec![1; ow * 2 * oh * 2 * 4])).0,
            ow * 2
        );
    }

    #[test]
    fn export_then_build() {
        let dir = std::env::temp_dir().join(format!("gt4-pack-{}", std::process::id()));
        let (export_dir, enlarged, out) = (dir.join("e"), dir.join("t"), dir.join("p"));
        let (c, _) = candidates(
            &[
                texture("a", PSMT4, 16, 8, 50.0, false),
                texture("b", PSMT4, 8, 8, 10.0, false),
            ],
            &[],
        );
        export(&c, 60.0, &export_dir).unwrap();
        let (_, _, exported) =
            crate::map::decode_png(&std::fs::read(export_dir.join("t0001.png")).unwrap()).unwrap();
        assert!(exported.chunks_exact(4).all(|p| p[3] == 255));
        assert!(export_dir.join(ALPHA).join("t0001.png").exists());
        std::fs::create_dir_all(&enlarged).unwrap();
        // Each texel doubled both ways: 32 x 16, opaque as an enlarger would write it.
        let mut big = Vec::new();
        for row in exported.chunks_exact(16 * 4) {
            let wide: Vec<u8> = row.chunks_exact(4).flat_map(|p| [p, p].concat()).collect();
            big.extend_from_slice(&wide);
            big.extend_from_slice(&wide);
        }
        std::fs::write(enlarged.join("x-t0001-up.png"), png::rgba(32, 16, &big)).unwrap();
        let built = build(&export_dir, &enlarged, &out).unwrap();
        assert_eq!(built.files, vec![("t0001.png".to_string(), 2, 2, true)]);
        assert_eq!(built.left, 1);
        let (_, _, packed) =
            crate::map::decode_png(&std::fs::read(out.join("t0001.png")).unwrap()).unwrap();
        assert_eq!(packed[3], c[0].rgba[3]);
        let m =
            manifest::parse(&std::fs::read_to_string(out.join(manifest::FILE)).unwrap()).unwrap();
        assert_eq!((m[0].scale, m[0].region_key), (2, c[0].entry.region_key));
        std::fs::remove_dir_all(&dir).ok();
    }
}
