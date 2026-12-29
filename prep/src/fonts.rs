//! `prep fonts`: the sharp fonts of #242, generated from the player's disc.
//!
//! Each font the US program draws (`font/menu.fnt` and `font/system.fnt`,
//! mapped in #242) becomes one 4x RGBA atlas per CLUT variant, plus the
//! replacement manifest (#240) that finds them by content. Method A rebuilds
//! every glyph from its bitmap; the fonts in [`OUTLINES`] are drawn from an
//! outline font on the player's Mac (method B) when it is there, method A
//! otherwise, and the icons of [`ICONS`] are drawn as our own vectors
//! (`gaiji`, #263). Everything written stays in the player's GT4 folder.
//!
//! Two sets share the folder (#262): [`Set::Original`], GT4's own type redrawn
//! sharp, and [`Set::Outfit`], every font drawn from Outfit (the launcher's
//! font, built into the program) in the original boxes and spacing. Each set has
//! its own manifest and stamp; the launcher points the game at one of them.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::font::Font;
use crate::manifest::{self, Entry};
use crate::outline::Face;
use crate::sharp::{self, Filter, Levels, SCALE};
use crate::vol::Volume;
use crate::{Result, invalid};

/// The generator's revision, written to `stamp.txt` in the output folder (with [`disc_key`]): a folder
/// made by an older one is made again. Raise it when the files or the manifest change
/// (new fonts, another fit). 12: the original set writes `characters.tsv` (#262). 13: the plain
/// variant keeps the glyphs' own size, no room for a rim it does not draw (#267).
/// 14: the menus' cursor (#406).
pub const REVISION: u32 = 14;

/// Which typeface the sharp fonts are drawn in (#262).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Set {
    /// GT4's own type, sharp (#242).
    Original,
    /// Outfit, the launcher's font, in GT4's boxes and spacing.
    Outfit,
}

impl Set {
    /// The set's manifest in the fonts folder; `PS2_HW_REPLACE_SET=outfit` has the renderer
    /// read `manifest.outfit.tsv` in place of `manifest.tsv`.
    pub fn manifest(self) -> String {
        match self {
            Set::Original => manifest::FILE.to_string(),
            Set::Outfit => "manifest.outfit.tsv".to_string(),
        }
    }

    /// What `PS2_HW_REPLACE_SET` is set to for this set (`None`: not set).
    pub fn env(self) -> Option<&'static str> {
        match self {
            Set::Original => None,
            Set::Outfit => Some("outfit"),
        }
    }

    fn stamp(self) -> &'static str {
        match self {
            Set::Original => "stamp.txt",
            Set::Outfit => "stamp.outfit.txt",
        }
    }

    /// Put before the set's file names, so both sets share the folder.
    fn prefix(self) -> &'static str {
        match self {
            Set::Original => "",
            Set::Outfit => "outfit.",
        }
    }
}

/// What character the original set drew each glyph as (`<file>.<font>`, code, character), which
/// the Outfit set follows (#262).
const CHARACTERS: &str = "characters.tsv";

/// Whether `dir` holds the fonts of `set` made by this revision of the generator, with every file
/// the manifest names. The launcher asks before Play, without opening the disc.
pub fn is_current(dir: &Path, set: Set) -> bool {
    read_stamp(dir, set).is_some_and(|(revision, _)| revision == REVISION.to_string())
        && is_complete(dir, set)
}

/// [`is_current`], and made from the same files of the disc (`key` is [`disc_key`]). A stamp from
/// before the key was written does not match.
pub fn is_current_for(dir: &Path, set: Set, key: &str) -> bool {
    is_current(dir, set) && read_stamp(dir, set).is_some_and(|(_, disc)| disc == key)
}

/// The content of the files the fonts are made from: a change in any of them makes the fonts again.
pub fn disc_key(volume: &Volume) -> Result<String> {
    let mut hash = xxhash_rust::xxh3::Xxh3::new();
    for path in FILES
        .iter()
        .chain([&crate::labels::FILE, &crate::cursor::FILE])
    {
        // A missing file counts as empty: `generate` is what reports it.
        let data = match volume.find(path) {
            Some(file) => volume.read(file)?,
            None => Vec::new(),
        };
        hash.update(&(data.len() as u64).to_le_bytes());
        hash.update(&data);
    }
    Ok(format!("{:016x}", hash.digest()))
}

/// The stamp's two lines: the generator's revision and the [`disc_key`] (empty in older stamps).
fn read_stamp(dir: &Path, set: Set) -> Option<(String, String)> {
    let text = std::fs::read_to_string(dir.join(set.stamp())).ok()?;
    let mut lines = text.lines().map(|line| line.trim().to_string());
    Some((lines.next()?, lines.next().unwrap_or_default()))
}

/// Whether the manifest is there with every file it names (their contents are not checked).
fn is_complete(dir: &Path, set: Set) -> bool {
    let entries = std::fs::read_to_string(dir.join(set.manifest()))
        .ok()
        .and_then(|text| manifest::parse(&text).ok());
    entries.is_some_and(|entries| entries.iter().all(|e| dir.join(&e.file).is_file()))
        && (set != Set::Original || dir.join(CHARACTERS).is_file())
}

/// Outfit's faces (SIL Open Font License 1.1, `launcher/assets/fonts/OFL.txt`), built into
/// the program as the launcher builds them in.
const OUTFIT_FACES: &[(&str, &[u8])] = &[
    (
        "Regular",
        include_bytes!("../../launcher/assets/fonts/Outfit-Regular.ttf"),
    ),
    (
        "Medium",
        include_bytes!("../../launcher/assets/fonts/Outfit-Medium.ttf"),
    ),
    (
        "SemiBold",
        include_bytes!("../../launcher/assets/fonts/Outfit-SemiBold.ttf"),
    ),
    (
        "Bold",
        include_bytes!("../../launcher/assets/fonts/Outfit-Bold.ttf"),
    ),
];

/// The Outfit weight each font of [`OUTLINES`] is drawn in, the best method B score per font
/// (`OUTLINE=launcher/assets/fonts/Outfit-<weight>.ttf#0 prep font-sheet`, 2026-12-04; #262).
/// Outfit has no italic: the HUD's digits (FC) come out upright.
pub const OUTFIT: &[(&str, &str)] = &[
    ("menu.tr_30", "Regular"),        // 0.60
    ("system.hn_14", "Medium"),       // 0.68
    ("system.hc_20", "SemiBold"),     // 0.65
    ("system.hb_24", "Bold"),         // 0.69
    ("system.hm_16", "Medium"),       // 0.66
    ("system.hn_20R", "Medium"),      // 0.66
    ("system.GT4meter", "Medium"),    // 0.67
    ("system.GT4oddmeter", "Medium"), // 0.66
    ("system.FC_26", "SemiBold"),     // 0.58
    ("race.FC_26", "SemiBold"),       // 0.59
    ("system.FC_48", "Bold"),         // 0.53
    ("race.FC_48", "Bold"),           // 0.53
    ("race.FC_20", "Bold"),           // 0.72
    ("race.FC_16", "Bold"),           // 0.75
];

/// The Outfit weights the Gaiji icons' lettering and the race HUD's words are tried in.
const OUTFIT_LETTERING: &[&str] = &["Bold", "SemiBold", "Medium", "Regular"];

/// An Outfit weight by name.
pub fn outfit_face(weight: &str) -> Result<Face> {
    let (_, data) = OUTFIT_FACES
        .iter()
        .find(|(name, _)| *name == weight)
        .ok_or_else(|| invalid(format!("no Outfit {weight}")))?;
    Face::from_bytes(data)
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
    /// "A", "B <font file> <face>", "B own vectors" (the icons, #263) or "vector" (the cursor, #406).
    pub method: String,
    /// Rim growth in texels.
    pub rim: f32,
    /// The plain variant's rebuilt fill over the original coverage; the cursor's difference from the original.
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
pub fn generate_from_disc(iso: &Path, out: &Path, set: Set) -> Result<Vec<Report>> {
    let image = crate::iso::Image::open(iso)?;
    generate(&Volume::open(&image)?, out, set)
}

/// [`generate_from_disc`], unless `out` already has these fonts (`None`).
pub fn refresh_from_disc(iso: &Path, out: &Path, set: Set) -> Result<Option<Vec<Report>>> {
    let image = crate::iso::Image::open(iso)?;
    let volume = Volume::open(&image)?;
    if is_current_for(out, set, &disc_key(&volume)?) {
        return Ok(None);
    }
    generate(&volume, out, set).map(Some)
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

/// Generates every font's atlases of `set` into `out` and writes its manifest there.
pub fn generate(volume: &Volume, out: &Path, set: Set) -> Result<Vec<Report>> {
    std::fs::create_dir_all(out)?;
    // The Outfit set draws each glyph as the character the original set drew it as.
    let follow = match set {
        Set::Original => None,
        Set::Outfit => {
            if !is_current(out, Set::Original) {
                generate(volume, out, Set::Original)?;
            }
            Some(read_characters(&out.join(CHARACTERS))?)
        }
    };
    let _ = std::fs::remove_file(out.join(set.stamp()));
    let mut entries: Vec<Entry> = Vec::new();
    let mut reports = Vec::new();
    let mut characters = String::new();
    for path in FILES {
        let file = volume.find(path).ok_or_else(|| {
            invalid(crate::tr!(
                "{path} não está no GT4.VOL",
                "{path} is not in GT4.VOL"
            ))
        })?;
        let stem = Path::new(path).file_stem().unwrap().to_string_lossy();
        for font in crate::font::parse(&volume.read(file)?)? {
            let name = format!("{stem}.{}", font.name);
            let empty = HashMap::new();
            let follow = follow.as_ref().map(|f| f.get(&name).unwrap_or(&empty));
            let (report, font_entries) = generate_font(&name, &font, out, set, follow)?;
            for (code, c) in report.fit.iter().flat_map(|f| &f.characters) {
                characters.push_str(&format!("{name}\t{code:x}\t{c}\n"));
            }
            entries.extend(font_entries);
            reports.push(report);
        }
    }
    // The race HUD's word pictures, set in Helvetica Neue (#258); left as they are without it.
    // The Outfit set sets them in Outfit, and in Helvetica Neue those Outfit does not fit.
    let mut helvetica = Vec::new();
    for (file, post_script) in LABEL_FACES {
        helvetica.extend(open_face(file, post_script)?.map(|(_, face)| face));
    }
    let (faces, reserve) = match set {
        Set::Original => (helvetica, Vec::new()),
        Set::Outfit => (outfit_lettering()?, helvetica),
    };
    if !faces.is_empty() {
        let (label_entries, label_reports) = crate::labels::generate(
            volume,
            &faces.iter().collect::<Vec<_>>(),
            &reserve.iter().collect::<Vec<_>>(),
            set.prefix(),
            out,
        )?;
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
    // The menus' cursor (#406), the same drawing in both sets.
    let (cursor_entries, cursor_reports) = crate::cursor::generate(volume, set.prefix(), out)?;
    entries.extend(cursor_entries);
    for r in cursor_reports {
        reports.push(Report {
            name: format!("cursor.{}", r.state),
            method: if r.file.is_some() {
                "vector".into()
            } else {
                "left as is".into()
            },
            rim: 0.0,
            ink: r.difference,
            fit: None,
            files: r.file.into_iter().collect(),
        });
    }
    std::fs::write(out.join(set.manifest()), manifest::write(&entries))?;
    if set == Set::Original {
        std::fs::write(out.join(CHARACTERS), characters)?;
    }
    // Last, so an interrupted run is not taken for a finished one.
    std::fs::write(
        out.join(set.stamp()),
        format!("{REVISION}\n{}\n", disc_key(volume)?),
    )?;
    Ok(reports)
}

/// [`CHARACTERS`] per font.
fn read_characters(path: &Path) -> Result<HashMap<String, HashMap<u16, String>>> {
    let mut fonts: HashMap<String, HashMap<u16, String>> = HashMap::new();
    for line in std::fs::read_to_string(path)?.lines() {
        let mut fields = line.splitn(3, '\t');
        let (Some(font), Some(code), Some(c)) = (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let code = u16::from_str_radix(code, 16)
            .map_err(|_| invalid(format!("{}: bad code {code}", path.display())))?;
        fonts
            .entry(font.to_string())
            .or_default()
            .insert(code, c.to_string());
    }
    Ok(fonts)
}

/// The Outfit faces lettering is tried in, best fit first by the callers' scores.
fn outfit_lettering() -> Result<Vec<Face>> {
    OUTFIT_LETTERING.iter().map(|w| outfit_face(w)).collect()
}

fn generate_font(
    name: &str,
    font: &Font,
    out: &Path,
    set: Set,
    follow: Option<&HashMap<u16, String>>,
) -> Result<(Report, Vec<Entry>)> {
    let name = name.to_string();
    let atlas = crate::gsmem::decode_atlas4(&font.texture)?;
    let levels = Levels::from_cluts(&atlas.cluts)?;
    let outfit = OUTFIT
        .iter()
        .find(|(font, _)| *font == name)
        .filter(|_| set == Set::Outfit);
    let (rebuilt, rim, fit, method) = match outline_faces(&name)? {
        _ if ICONS.contains(&name.as_str()) => {
            let faces = match set {
                Set::Original => {
                    let mut faces = Vec::new();
                    for (file, post_script) in ICON_FACES {
                        faces.extend(open_face(file, post_script)?.map(|(_, face)| face));
                    }
                    faces
                }
                Set::Outfit => outfit_lettering()?,
            };
            let (rebuilt, rim, fit) = crate::gaiji::rebuild_icons(font, &atlas, &faces)?;
            (rebuilt, rim, Some(fit), "B own vectors".to_string())
        }
        // The Outfit set: Outfit first, the original set's faces for the glyphs it lacks.
        original if outfit.is_some() => {
            let (_, weight) = outfit.unwrap();
            let face = outfit_face(weight)?;
            let reserve: Vec<Face> = original
                .map(|(_, face, extra)| std::iter::once(face).chain(extra).collect())
                .unwrap_or_default();
            let empty = HashMap::new();
            let follow = sharp::Follow {
                characters: follow.unwrap_or(&empty),
                reserve: &reserve,
            };
            let (rebuilt, rim, fit) =
                sharp::rebuild_font_outline(font, &atlas, &face, &[], Some(&follow))?;
            (rebuilt, rim, Some(fit), format!("B Outfit {weight}"))
        }
        Some((path, face, extra)) => {
            let (rebuilt, rim, fit) =
                sharp::rebuild_font_outline(font, &atlas, &face, &extra, None)?;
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
        ink += glyph.plain.iter().map(|&f| f as f64).sum::<f64>() / (SCALE * SCALE) as f64;
    }
    let file_name = |variant: usize| format!("{}{name}.{variant}.png", set.prefix());
    let variants: Vec<usize> = (0..atlas.cluts.len()).collect();
    let files = crate::parallel::map(&variants, |&variant| -> Result<String> {
        let rgba = sharp::atlas_rgba(font, &atlas, &rebuilt, &levels, variant);
        let (width, height) = (atlas.width as usize * SCALE, atlas.rows as usize * SCALE);
        std::fs::write(
            out.join(file_name(variant)),
            crate::png::rgba(width, height, &rgba),
        )?;
        Ok(file_name(variant))
    })
    .into_iter()
    .collect::<Result<Vec<_>>>()?;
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
