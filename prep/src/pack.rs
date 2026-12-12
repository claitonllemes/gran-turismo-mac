//! Texture packs (#255): the game's own textures, taken from a texture dump of a run, enlarged outside the game and
//! loaded by the hardware renderer by content (#240), like the fonts and the GT Mode map.
//!
//! Two steps around the enlarger (folder in, folder out):
//!
//! - **Export** (`prep pack-export`): every indexed texture the run drew (PSMT4 or PSMT8 with a PSMCT32 CLUT, no
//!   mipmaps: what `replacement_for` takes), one PNG per CLUT it was drawn with, the CLUT applied, named by rank of
//!   screen area (`0001.png` is the largest). `export.tsv` beside them is a replacement manifest at scale 1: the keys
//!   of each file. The region is the whole 2^TW x 2^TH texture, as the dump holds it.
//! - **Build** (`prep pack-build`): the files put through the enlarger (the pick is which ones were enlarged) are
//!   checked against the export (a whole scale, the same in both directions, at most 16), get the original's alpha
//!   back when the enlarger dropped it, and are written with the pack's `manifest.tsv`.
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
    pub mipmapped: usize,
    pub not_ct32: usize,
    pub no_picture: usize,
}

/// The textures of a dump a pack can replace, largest screen area first; one per content key (the same texture at two
/// places in GS memory is one candidate).
pub fn candidates(textures: &[Texture]) -> (Vec<Candidate>, Skipped) {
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
        c.entry.file = format!("{:0digits$}.png", rank + 1);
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

/// Writes the candidates' pictures and `export.tsv` into `out`.
pub fn export(candidates: &[Candidate], out: &Path) -> Result<()> {
    std::fs::create_dir_all(out)?;
    for c in candidates {
        std::fs::write(
            out.join(&c.entry.file),
            png::rgba(c.width, c.height, &c.rgba),
        )?;
    }
    let entries: Vec<Entry> = candidates.iter().map(|c| c.entry.clone()).collect();
    std::fs::write(out.join(EXPORT), manifest::write(&entries))?;
    Ok(())
}

/// The enlarged file for an exported one: the same stem, alone or followed by a character that is not a letter or a
/// digit (enlargers add suffixes such as `-gigapixel-4x`). `None` when there is none; an error when there are several.
pub fn enlarged_for(stem: &str, files: &[PathBuf]) -> Result<Option<PathBuf>> {
    let hits: Vec<&PathBuf> = files
        .iter()
        .filter(|f| {
            let name = f.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            name.strip_prefix(stem)
                .is_some_and(|rest| rest.chars().next().is_none_or(|c| !c.is_alphanumeric()))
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

/// One enlarged picture checked against its original. Returns the scale and the picture, with the original's alpha
/// (enlarged bilinear) when the enlarger wrote it opaque and the original is not.
pub fn check(
    original: (usize, usize, &[u8]),
    enlarged: (usize, usize, Vec<u8>),
) -> Result<(usize, Vec<u8>, bool)> {
    let (ow, oh, orig) = original;
    let (w, h, mut pixels) = enlarged;
    let scale = w / ow;
    if scale == 0 || w != scale * ow || h != scale * oh || scale > MAX_SCALE {
        return Err(invalid(format!(
            "{w} x {h} is not {ow} x {oh} times a whole number (at most {MAX_SCALE})"
        )));
    }
    let opaque = |p: &[u8]| p.chunks_exact(4).all(|px| px[3] == 255);
    let restored = opaque(&pixels) && !opaque(orig);
    if restored {
        let alpha = |x: usize, y: usize| orig[(y * ow + x) * 4 + 3] as f32;
        for y in 0..h {
            let fy = ((y as f32 + 0.5) / scale as f32 - 0.5).clamp(0.0, (oh - 1) as f32);
            let (y0, ty) = (fy.floor() as usize, fy.fract());
            let y1 = (y0 + 1).min(oh - 1);
            for x in 0..w {
                let fx = ((x as f32 + 0.5) / scale as f32 - 0.5).clamp(0.0, (ow - 1) as f32);
                let (x0, tx) = (fx.floor() as usize, fx.fract());
                let x1 = (x0 + 1).min(ow - 1);
                let top = alpha(x0, y0) * (1.0 - tx) + alpha(x1, y0) * tx;
                let bottom = alpha(x0, y1) * (1.0 - tx) + alpha(x1, y1) * tx;
                pixels[(y * w + x) * 4 + 3] = (top * (1.0 - ty) + bottom * ty).round() as u8;
            }
        }
    }
    Ok((scale, pixels, restored))
}

/// What [`build`] did.
#[derive(Debug, Default)]
pub struct Built {
    /// Exported file, scale, alpha restored.
    pub files: Vec<(String, usize, bool)>,
    /// Exported files with no enlarged picture (not picked).
    pub left: usize,
}

/// Builds a pack into `out` from an export folder and the enlarger's output folder.
pub fn build(export_dir: &Path, enlarged_dir: &Path, out: &Path) -> Result<Built> {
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
        let (ow, oh, orig) = crate::map::decode_png(&std::fs::read(export_dir.join(&e.file))?)?;
        if (ow, oh) != (e.width as usize, e.rows as usize) {
            return Err(invalid(format!(
                "{}: {ow} x {oh}, the export says {} x {}",
                e.file, e.width, e.rows
            )));
        }
        let enlarged = crate::map::decode_png(&std::fs::read(&path)?)?;
        let (scale, pixels, restored) = check((ow, oh, &orig), enlarged)
            .map_err(|err| invalid(format!("{}: {err}", path.display())))?;
        std::fs::write(
            out.join(&e.file),
            png::rgba_small(ow * scale, oh * scale, &pixels),
        )?;
        built.files.push((e.file.clone(), scale, restored));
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
                entries: (0..n).map(|i| 0x8000_0000 | i).collect(),
                area,
            }],
            area,
            mipmapped,
            ..Texture::default()
        }
    }

    #[test]
    fn candidates_rank_by_area_and_merge_copies() {
        let small = texture("a", PSMT4, 16, 16, 10.0, false);
        let big = texture("b", PSMT8, 64, 32, 100.0, false);
        let copy = texture("c", PSMT4, 16, 16, 95.0, false);
        let mip = texture("d", PSMT4, 32, 32, 500.0, true);
        let (c, skipped) = candidates(&[small, big, copy, mip]);
        assert_eq!(c.len(), 2);
        assert_eq!((c[0].entry.psm, c[0].area), (PSMT4, 105.0));
        assert_eq!((c[1].entry.tw, c[1].entry.th), (6, 5));
        assert_eq!(c[0].entry.file, "0001.png");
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
        let files: Vec<PathBuf> = ["0001-gigapixel-4x.png", "00012.png", "0002.png"]
            .iter()
            .map(PathBuf::from)
            .collect();
        assert_eq!(
            enlarged_for("0001", &files).unwrap(),
            Some(PathBuf::from("0001-gigapixel-4x.png"))
        );
        assert_eq!(enlarged_for("0003", &files).unwrap(), None);
        let twice = vec![PathBuf::from("0002.png"), PathBuf::from("0002 copy.png")];
        assert!(enlarged_for("0002", &twice).is_err());
    }

    #[test]
    fn check_takes_whole_scales_and_restores_alpha() {
        let orig = [0, 0, 0, 255, 0, 0, 0, 0];
        assert!(check((2, 1, &orig), (5, 2, vec![255; 40])).is_err());
        assert!(check((2, 1, &orig), (4, 3, vec![255; 48])).is_err());
        let (scale, px, restored) = check((2, 1, &orig), (8, 4, vec![255; 128])).unwrap();
        assert_eq!((scale, restored), (4, true));
        assert_eq!(px[3], 255);
        assert_eq!(px[7 * 4 + 3], 0);
        let (_, _, restored) = check((2, 1, &[0; 8].map(|_| 255)), (4, 2, vec![255; 32])).unwrap();
        assert!(!restored);
    }

    #[test]
    fn export_then_build() {
        let dir = std::env::temp_dir().join(format!("gt4-pack-{}", std::process::id()));
        let (export_dir, enlarged, out) = (dir.join("e"), dir.join("t"), dir.join("p"));
        let (c, _) = candidates(&[
            texture("a", PSMT4, 16, 8, 50.0, false),
            texture("b", PSMT4, 8, 8, 10.0, false),
        ]);
        export(&c, &export_dir).unwrap();
        std::fs::create_dir_all(&enlarged).unwrap();
        let px: Vec<u8> = c[0]
            .rgba
            .chunks_exact(4)
            .flat_map(|p| [p, p].concat())
            .collect();
        // Rows doubled too: 32 x 16.
        let mut big = Vec::new();
        for row in px.chunks_exact(32 * 4) {
            big.extend_from_slice(row);
            big.extend_from_slice(row);
        }
        std::fs::write(enlarged.join("0001-up.png"), png::rgba(32, 16, &big)).unwrap();
        let built = build(&export_dir, &enlarged, &out).unwrap();
        assert_eq!(built.files, vec![("0001.png".to_string(), 2, false)]);
        assert_eq!(built.left, 1);
        let m =
            manifest::parse(&std::fs::read_to_string(out.join(manifest::FILE)).unwrap()).unwrap();
        assert_eq!(m.len(), 1);
        assert_eq!((m[0].scale, m[0].region_key), (2, c[0].entry.region_key));
        std::fs::remove_dir_all(&dir).ok();
    }
}
