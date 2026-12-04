//! `prep fonts`: the sharp fonts of #242, generated from the player's disc.
//!
//! Each font the US program draws (`font/menu.fnt` and `font/system.fnt`,
//! mapped in #242) becomes one 4x RGBA atlas per CLUT variant, plus the
//! replacement manifest (#240) that finds them by content. Method A rebuilds
//! every glyph from its bitmap; the fonts in [`OUTLINES`] are drawn from an
//! outline font on the player's Mac (method B) when it is there, method A
//! otherwise, and the icons of [`ICONS`] are drawn as our own vectors
//! (`gaiji`, #263). Everything written stays in the player's GT4 folder.

use std::path::{Path, PathBuf};

use crate::font::Font;
use crate::manifest::{self, Entry};
use crate::outline::Face;
use crate::sharp::{self, Filter, Levels, SCALE};
use crate::vol::Volume;
use crate::{Result, invalid};

/// The generator's revision, written to `stamp.txt` in the output folder: a folder
/// made by an older one is made again. Raise it when the files or the manifest change
/// (new fonts, another fit).
pub const REVISION: u32 = 11;

/// Whether `dir` holds fonts made by this revision of the generator.
pub fn is_current(dir: &Path) -> bool {
    std::fs::read_to_string(dir.join("stamp.txt"))
        .is_ok_and(|text| text.trim() == REVISION.to_string())
        && dir.join(manifest::FILE).is_file()
}

/// The font files the US program draws from.
pub const FILES: &[&str] = &["font/menu.fnt", "font/system.fnt"];

/// Fonts drawn from an outline font (`<file>.<font>`, then font files, each
/// with its PostScript name in a collection or `""` for the first face),
/// chosen by scoring every font on a Mac against the original (#242,
/// `prep font-score`). The first file draws the font; the others are only
/// searched for glyphs it does not fit (GT4's `%`, `‰` and `µ` in `tr_30` are
/// italic). The `system.h*` fonts are Helvetica Neue, which every score put at
/// the top or within 0.01 of it: `hn_14` is its Medium (score 0.83, weight
/// 0.95), `hc_20` its Condensed Bold (0.81), `hb_24` its Bold (0.80, drawn
/// 1.15 wide), `hm_16` and `hn_20R` its Medium (0.79, 1.18 wide).
pub const OUTLINES: &[(&str, &[(&str, &str)])] = &[
    (
        "menu.tr_30",
        &[
            ("Times New Roman.ttf", ""),
            ("Times New Roman Italic.ttf", ""),
        ],
    ),
    (
        "system.hn_14",
        &[("HelveticaNeue.ttc", "HelveticaNeue-Medium")],
    ),
    (
        "system.hc_20",
        &[("HelveticaNeue.ttc", "HelveticaNeue-CondensedBold")],
    ),
    (
        "system.hb_24",
        &[("HelveticaNeue.ttc", "HelveticaNeue-Bold")],
    ),
    (
        "system.hm_16",
        &[("HelveticaNeue.ttc", "HelveticaNeue-Medium")],
    ),
    (
        "system.hn_20R",
        &[("HelveticaNeue.ttc", "HelveticaNeue-Medium")],
    ),
    (
        "system.GT4meter",
        &[("Avenir Next.ttc", "AvenirNext-DemiBold")],
    ),
    (
        "system.GT4oddmeter",
        &[("Avenir Next.ttc", "AvenirNext-DemiBold")],
    ),
    // The HUD's italic digits (FC) are GT4's own drawing; Avenir Next Condensed's italics are
    // the nearest on a Mac (scores 0.6-0.74 over the digits; `prep font-score`).
    (
        "system.FC_26",
        &[(
            "Avenir Next Condensed.ttc",
            "AvenirNextCondensed-DemiBoldItalic",
        )],
    ),
    (
        "race.FC_26",
        &[(
            "Avenir Next Condensed.ttc",
            "AvenirNextCondensed-DemiBoldItalic",
        )],
    ),
    (
        "system.FC_48",
        &[(
            "Avenir Next Condensed.ttc",
            "AvenirNextCondensed-BoldItalic",
        )],
    ),
    (
        "race.FC_48",
        &[(
            "Avenir Next Condensed.ttc",
            "AvenirNextCondensed-BoldItalic",
        )],
    ),
    (
        "race.FC_20",
        &[(
            "Avenir Next Condensed.ttc",
            "AvenirNextCondensed-BoldItalic",
        )],
    ),
    (
        "race.FC_16",
        &[(
            "Avenir Next Condensed.ttc",
            "AvenirNextCondensed-BoldItalic",
        )],
    ),
];

/// Fonts of icons drawn as our own vectors (#263), and the faces their lettering is set in:
/// Helvetica Neue, as the HUD's words (#258), the best fit by score per icon.
pub const ICONS: &[&str] = &["system.Gaiji"];
pub const ICON_FACES: &[(&str, &str)] = &[
    ("HelveticaNeue.ttc", "HelveticaNeue-Bold"),
    ("HelveticaNeue.ttc", "HelveticaNeue-Medium"),
    ("HelveticaNeue.ttc", "HelveticaNeue"),
    ("HelveticaNeue.ttc", "HelveticaNeue-CondensedBold"),
];

const FONT_DIRS: &[&str] = &[
    "/System/Library/Fonts/Supplemental",
    "/System/Library/Fonts",
    "/Library/Fonts",
];

#[derive(Debug, Clone)]
pub struct Report {
    /// `<file>.<font>`.
    pub name: String,
    /// "A", "B <font file> <face>" or "B own vectors" (the icons, #263).
    pub method: String,
    /// Rim growth in texels.
    pub rim: f32,
    /// Rebuilt fill over the original coverage.
    pub ink: f32,
    /// Method B: mean score and the codes left to method A.
    pub fit: Option<sharp::OutlineFit>,
    pub files: Vec<String>,
}

/// The outline fonts a GT4 font is drawn from, found on this Mac: the main
/// one and the extra ones that are there; `None` for method A.
pub fn outline_faces(name: &str) -> Result<Option<(PathBuf, Face, Vec<Face>)>> {
    let Some((_, files)) = OUTLINES.iter().find(|(font, _)| *font == name) else {
        return Ok(None);
    };
    let open = |(file, post_script): &(&str, &str)| open_face(file, post_script);
    let Some((main, face)) = open(&files[0])? else {
        return Ok(None);
    };
    let mut extra = Vec::new();
    for file in &files[1..] {
        extra.extend(open(file)?.map(|(_, face)| face));
    }
    Ok(Some((main, face, extra)))
}

/// [`generate`] from a disc image: what the preparation and the launcher call.
pub fn generate_from_disc(iso: &Path, out: &Path) -> Result<Vec<Report>> {
    let image = crate::iso::Image::open(iso)?;
    generate(&Volume::open(&image)?, out)
}

/// The outline fonts the race HUD's word pictures are set in (#258): Helvetica Neue's Bold and
/// Medium, the better fit wins per picture.
pub const LABEL_FACES: &[(&str, &str)] = &[
    ("HelveticaNeue.ttc", "HelveticaNeue-Bold"),
    ("HelveticaNeue.ttc", "HelveticaNeue-Medium"),
];

/// Opens a face of a font file by PostScript name (`""`: the first one) in the system's font folders.
pub fn open_face(file: &str, post_script: &str) -> Result<Option<(PathBuf, Face)>> {
    let Some(path) = FONT_DIRS
        .iter()
        .map(|dir| Path::new(dir).join(file))
        .find(|path| path.is_file())
    else {
        return Ok(None);
    };
    let face = if post_script.is_empty() {
        Some(Face::open(&path)?)
    } else {
        Face::open_named(&path, post_script)?
    };
    Ok(face.map(|face| (path, face)))
}

/// Generates every font's atlases into `out` and writes `out/manifest.tsv`.
pub fn generate(volume: &Volume, out: &Path) -> Result<Vec<Report>> {
    std::fs::create_dir_all(out)?;
    let _ = std::fs::remove_file(out.join("stamp.txt"));
    let mut entries: Vec<Entry> = Vec::new();
    let mut reports = Vec::new();
    for path in FILES {
        let file = volume.find(path).ok_or_else(|| {
            invalid(crate::tr!(
                "{path} não está no GT4.VOL",
                "{path} is not in GT4.VOL"
            ))
        })?;
        let stem = Path::new(path).file_stem().unwrap().to_string_lossy();
        for font in crate::font::parse(&volume.read(file)?)? {
            let (report, font_entries) = generate_font(&stem, &font, out)?;
            entries.extend(font_entries);
            reports.push(report);
        }
    }
    // The race HUD's word pictures, set in Helvetica Neue (#258); left as they are without it.
    let mut faces = Vec::new();
    for (file, post_script) in LABEL_FACES {
        faces.extend(open_face(file, post_script)?.map(|(_, face)| face));
    }
    if !faces.is_empty() {
        let (label_entries, label_reports) =
            crate::labels::generate(volume, &faces.iter().collect::<Vec<_>>(), out)?;
        entries.extend(label_entries);
        for r in label_reports {
            reports.push(Report {
                name: format!("race_display.{}", r.text),
                method: if r.file.is_some() {
                    "B text".into()
                } else {
                    "left as is".into()
                },
                rim: 0.0,
                ink: r.score,
                fit: None,
                files: r.file.into_iter().collect(),
            });
        }
    }
    std::fs::write(out.join(manifest::FILE), manifest::write(&entries))?;
    // Last, so an interrupted run is not taken for a finished one.
    std::fs::write(out.join("stamp.txt"), format!("{REVISION}\n"))?;
    Ok(reports)
}

fn generate_font(stem: &str, font: &Font, out: &Path) -> Result<(Report, Vec<Entry>)> {
    let name = format!("{stem}.{}", font.name);
    let atlas = crate::gsmem::decode_atlas4(&font.texture)?;
    let levels = Levels::from_cluts(&atlas.cluts)?;
    let (rebuilt, rim, fit, method) = match outline_faces(&name)? {
        _ if ICONS.contains(&name.as_str()) => {
            let mut faces = Vec::new();
            for (file, post_script) in ICON_FACES {
                faces.extend(open_face(file, post_script)?.map(|(_, face)| face));
            }
            let (rebuilt, rim, fit) = crate::gaiji::rebuild_icons(font, &atlas, &faces)?;
            (rebuilt, rim, Some(fit), "B own vectors".to_string())
        }
        Some((path, face, extra)) => {
            let (rebuilt, rim, fit) = sharp::rebuild_font_outline(font, &atlas, &face, &extra)?;
            let file = path.file_name().unwrap().to_string_lossy();
            let style = face.post_script_name();
            (rebuilt, rim, Some(fit), format!("B {file} {style}"))
        }
        None => {
            let (rebuilt, rim) = sharp::rebuild_font(font, &atlas, Filter::CatmullRom)?;
            (rebuilt, rim, None, "A".to_string())
        }
    };
    let (mut original, mut ink) = (0.0f64, 0.0f64);
    for glyph in font.pictures() {
        for y in 0..glyph.height as usize {
            for x in 0..glyph.width as usize {
                let at = (glyph.y as usize + y) * atlas.width as usize + glyph.x as usize + x;
                original += levels.fill[atlas.indices[at] as usize] as f64;
            }
        }
    }
    for (_, glyph) in &rebuilt {
        ink += glyph.fill.iter().map(|&f| f as f64).sum::<f64>() / (SCALE * SCALE) as f64;
    }
    let file_name = |variant: usize| format!("{name}.{variant}.png");
    let mut files = Vec::new();
    for variant in 0..atlas.cluts.len() {
        let rgba = sharp::atlas_rgba(font, &atlas, &rebuilt, &levels, variant);
        let (width, height) = (atlas.width as usize * SCALE, atlas.rows as usize * SCALE);
        std::fs::write(
            out.join(file_name(variant)),
            crate::png::rgba(width, height, &rgba),
        )?;
        files.push(file_name(variant));
    }
    let entries = manifest::atlas_entries(&font.texture.textures, &atlas, SCALE as u32, file_name);
    let report = Report {
        name,
        method,
        rim,
        ink: (ink / original.max(1e-9)) as f32,
        fit,
        files,
    };
    Ok((report, entries))
}
