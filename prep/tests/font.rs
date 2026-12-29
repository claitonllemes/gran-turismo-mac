use prep::font;
use prep::tex1::{PSMCT32, PSMT4, Tex1, Texture};

fn put(data: &mut Vec<u8>, at: usize, bytes: &[u8]) {
    if data.len() < at + bytes.len() {
        data.resize(at + bytes.len(), 0);
    }
    data[at..at + bytes.len()].copy_from_slice(bytes);
}

/// TEX0 for a T4 texture of 2^tw x 2^th texels with its CLUT at `cbp`.
fn tex0(tw: u64, th: u64, cbp: u64) -> u64 {
    2 << 14 | (PSMT4 as u64) << 20 | tw << 26 | th << 30 | cbp << 37 | 1 << 61
}

/// A Tex1 set: two T4 textures over one CT32 upload of 16x2 pixels and a CT32 CLUT of 8x2.
fn tex1() -> Vec<u8> {
    let mut set = vec![0u8; 0x30];
    put(&mut set, 0, b"Tex1");
    put(&mut set, 0x10, &[0, 0, 4, 0]); // base block 0, 4 blocks
    put(&mut set, 0x14, &[2, 0, 2, 0]); // 2 textures, 2 buffers
    put(&mut set, 0x18, &0x30u32.to_le_bytes());
    put(&mut set, 0x1C, &0x80u32.to_le_bytes());
    // Region clamp 0..127 x 0..40 on both axes.
    let clamp: u64 = 2 | 2 << 2 | 127 << 14 | 40 << 34;
    for (i, cbp) in [2u64, 3].into_iter().enumerate() {
        let at = 0x30 + i * 0x28;
        put(&mut set, at, &tex0(7, 6, cbp).to_le_bytes());
        put(&mut set, at + 8, &0x60u64.to_le_bytes());
        put(&mut set, at + 0x20, &clamp.to_le_bytes());
    }
    let pixels: Vec<u8> = (0..16 * 2 * 4).map(|i| i as u8).collect();
    let clut = vec![0x80u8; 8 * 2 * 4];
    let first = 0x98;
    let second = first + pixels.len();
    for (i, (offset, dbp, w, h)) in [(first, 0u16, 16u16, 2u16), (second, 2, 8, 2)]
        .into_iter()
        .enumerate()
    {
        let at = 0x80 + i * 12;
        put(&mut set, at, &(offset as u32).to_le_bytes());
        put(&mut set, at + 4, &dbp.to_le_bytes());
        put(&mut set, at + 6, &[1, PSMCT32]);
        put(&mut set, at + 8, &w.to_le_bytes());
        put(&mut set, at + 10, &h.to_le_bytes());
    }
    put(&mut set, first, &pixels);
    put(&mut set, second, &clut);
    let size = set.len() as u32;
    put(&mut set, 0x0C, &size.to_le_bytes());
    set
}

/// An FT01 file with one font `xx_10` of codes 0x20..=0x22: a space, a missing
/// code and a glyph with kerning profiles; the Tex1 set after it.
fn ft01() -> Vec<u8> {
    let mut file = vec![0u8; 0x30];
    put(&mut file, 0, b"FT01");
    put(&mut file, 0x10, &[1, 0, 1, 0]);
    put(&mut file, 0x14, &0x30u32.to_le_bytes());
    put(&mut file, 0x18, &0x34u32.to_le_bytes());
    let (font, glyphs, name, profiles, set) = (0x40, 0x60, 0x100, 0xC0, 0x120);
    put(&mut file, 0x30, &(font as u32).to_le_bytes());
    put(&mut file, 0x34, &(set as u32).to_le_bytes());
    put(&mut file, font, &(name as u32).to_le_bytes());
    put(&mut file, font + 4, &(glyphs as u32).to_le_bytes());
    put(&mut file, font + 8, &[0x20, 0, 0x22, 0]);
    put(
        &mut file,
        font + 0x0C,
        &[10, 12, 9, 12, 10, 10, 1, (-8i8) as u8, 10, 2],
    );
    put(
        &mut file,
        font + 0x18,
        &((glyphs + 3 * 20) as u32).to_le_bytes(),
    );
    // The space: no picture, advance 4, the same empty profile on both sides.
    let space = glyphs;
    put(&mut file, space, &[1, 1, 0xFF, 0xFF, 4]);
    put(&mut file, space + 0x0C, &(profiles as u32).to_le_bytes());
    put(&mut file, space + 0x10, &(profiles as u32).to_le_bytes());
    // 0x21 stays all zero. 0x22: left -1, top -9, 6x9, advance 5 at (100, 33).
    let quote = glyphs + 2 * 20;
    put(&mut file, quote, &[0xFF, (-9i8) as u8, 6, 9, 5]);
    put(&mut file, quote + 8, &100u16.to_le_bytes());
    put(&mut file, quote + 10, &33u16.to_le_bytes());
    put(
        &mut file,
        quote + 0x0C,
        &((profiles + 0x10) as u32).to_le_bytes(),
    );
    put(&mut file, quote + 0x10, &0u32.to_le_bytes());
    let mut rows = [0x55u8; 16];
    rows[..12].copy_from_slice(&[3, 3, 2, 2, 1, 1, 0, 0, 0xFF, 0xFF, 0x7F, 0x7F]);
    put(&mut file, profiles, &[0x55; 16]);
    put(&mut file, profiles + 0x10, &rows);
    put(&mut file, name, b"xx_10\0");
    put(&mut file, set, &tex1());
    file
}

#[test]
fn reads_metrics_glyphs_and_profiles() {
    let fonts = font::parse(&ft01()).unwrap();
    assert_eq!(fonts.len(), 1);
    let f = &fonts[0];
    assert_eq!(f.name, "xx_10");
    assert_eq!((f.first, f.last), (0x20, 0x22));
    assert_eq!(
        (f.size, f.line_height, f.ascent, f.profile_rows),
        (10, 12, 9, 12)
    );
    assert_eq!(
        (f.kanji_width, f.kanji_height, f.kanji_x, f.kanji_y),
        (10, 10, 1, -8)
    );
    assert_eq!((f.wide_step, f.pair_spacing), (10, 2));

    let space = f.glyph(0x20).unwrap();
    assert!(!space.has_picture());
    assert_eq!(space.advance, 4);
    assert!(f.glyph(0x21).is_none());
    assert!(f.glyph(0x23).is_none());
    assert!(f.glyph(0x1F).is_none());

    let quote = f.glyph(0x22).unwrap();
    assert!(quote.has_picture());
    assert_eq!((quote.left, quote.top), (-1, -9));
    assert_eq!((quote.width, quote.height, quote.advance), (6, 9, 5));
    assert_eq!((quote.x, quote.y), (100, 33));
    assert_eq!(
        quote.left_profile.as_deref(),
        Some(&[3, 3, 2, 2, 1, 1, 0, 0, -1, -1, 127, 127][..])
    );
    assert_eq!(quote.right_profile, None);
    assert_eq!(f.pictures().count(), 1);
}

#[test]
fn reads_the_tex1_set() {
    let fonts = font::parse(&ft01()).unwrap();
    let set = &fonts[0].texture;
    assert_eq!((set.base_block, set.blocks), (0, 4));
    assert_eq!(set.textures.len(), 2);
    for (texture, cbp) in set.textures.iter().zip([2, 3]) {
        assert_eq!(texture.psm(), PSMT4);
        assert_eq!((texture.width(), texture.height()), (128, 64));
        assert_eq!((texture.tbp(), texture.tbw(), texture.cbp()), (0, 2, cbp));
        assert_eq!(texture.region(), (0..128, 0..41));
    }
    assert_eq!(set.buffers.len(), 2);
    let pixels = &set.buffers[0];
    assert_eq!((pixels.dbp, pixels.dbw, pixels.dpsm), (0, 1, PSMCT32));
    assert_eq!((pixels.width, pixels.height), (16, 2));
    assert_eq!(set.buffer_data(pixels)[..4], [0, 1, 2, 3]);
    assert_eq!(set.buffer_data(&set.buffers[1]).len(), 8 * 2 * 4);
}

#[test]
fn region_without_clamp_is_the_whole_texture() {
    let texture = Texture {
        tex0: tex0(7, 9, 0),
        tex1: 0,
        clamp: 0,
    };
    assert_eq!(texture.region(), (0..128, 0..512));
}

#[test]
fn broken_files_are_errors() {
    let good = ft01();
    assert!(font::parse(b"FT02").is_err());

    let mut layout = good.clone();
    layout[0x12] = 0; // GT3 / Prologue layout
    assert!(font::parse(&layout).is_err());

    let mut glyphs = good.clone();
    glyphs[0x40 + 0x18] += 4; // profiles not where the glyph table ends
    assert!(font::parse(&glyphs).is_err());

    let mut short = good.clone();
    short.truncate(0x140); // the Tex1 set cut short
    assert!(font::parse(&short).is_err());

    let mut set = tex1();
    set[0x80..0x84].copy_from_slice(&0x1000u32.to_le_bytes()); // buffer past the set
    assert!(Tex1::parse(&set).is_err());
}

/// Reads the fonts of the player's disc (GT4 US, SCUS-97328) when `GT4_ISO`
/// names it (`cargo test -- --ignored`).
#[test]
#[ignore]
fn players_disc() {
    use prep::iso::Image;
    use prep::vol::Volume;

    let iso = std::env::var("GT4_ISO").expect("GT4_ISO");
    let image = Image::open(iso).unwrap();
    let volume = Volume::open(&image).unwrap();
    let mut names = Vec::new();
    for file in volume.files().iter().filter(|f| f.path.ends_with(".fnt")) {
        for f in font::parse(&volume.read(file).unwrap()).unwrap() {
            // Two T4 textures over one atlas, differing only in the CLUT.
            let textures = &f.texture.textures;
            assert_eq!(textures.len(), 2, "{}", f.name);
            assert!(textures.iter().all(|t| t.psm() == PSMT4), "{}", f.name);
            assert_eq!(textures[0].tbp(), textures[1].tbp(), "{}", f.name);
            assert_ne!(textures[0].cbp(), textures[1].cbp(), "{}", f.name);
            assert!(f.texture.buffers.iter().all(|b| b.dpsm == PSMCT32));
            // Every glyph inside the region the game clamps to.
            let (u, v) = textures[0].region();
            for g in f.pictures() {
                let (x, y) = (g.x as u32, g.y as u32);
                assert!(
                    u.contains(&x) && x + g.width as u32 <= u.end,
                    "{} {:#x}",
                    f.name,
                    g.code
                );
                assert!(
                    v.contains(&y) && y + g.height as u32 <= v.end,
                    "{} {:#x}",
                    f.name,
                    g.code
                );
            }
            let rows = f.profile_rows as usize;
            for g in f.glyphs.iter().flatten() {
                for profile in [&g.left_profile, &g.right_profile].into_iter().flatten() {
                    assert_eq!(profile.len(), rows);
                }
            }
            names.push(format!("{}:{}", file.path, f.name));
        }
    }
    assert_eq!(names.len(), 39);
    for name in [
        "font/menu.fnt:tr_30",
        "font/race.fnt:hn_20R",
        "font/system.fnt:hn_14",
        "font/system.fnt:hc_20",
        "font/system.fnt:GT4oddmeter",
    ] {
        assert!(names.iter().any(|n| n == name), "{name}");
    }
}

/// Decodes every font atlas of the player's disc (`GT4_ISO`) through the GS
/// memory model. With `GT4_TEXTURE_DUMP` naming a `PS2_HW_DUMP_TEXTURES`
/// folder of a game run, also checks that the atlases found there have the
/// same indices over the region, texel for texel (`cargo test -- --ignored`).
#[test]
#[ignore]
fn players_disc_atlases() {
    use prep::gsmem::decode_atlas4;
    use prep::iso::Image;
    use prep::manifest;
    use prep::vol::Volume;

    let iso = std::env::var("GT4_ISO").expect("GT4_ISO");
    let dump = std::env::var("GT4_TEXTURE_DUMP")
        .ok()
        .map(|dir| prep::texdump::read(std::path::Path::new(&dir)).unwrap());
    let image = Image::open(iso).unwrap();
    let volume = Volume::open(&image).unwrap();
    let (mut found, mut cluts) = (Vec::new(), 0);
    for file in volume
        .files()
        .iter()
        .filter(|f| f.path.starts_with("font/") && f.path.ends_with(".fnt"))
    {
        for f in font::parse(&volume.read(file).unwrap()).unwrap() {
            let atlas = decode_atlas4(&f.texture).unwrap();
            // Ink in every glyph box. Ink outside them is not an error: some atlases also hold
            // pictures no glyph points at (hn_14: a box, symbols, small words).
            for g in f.pictures() {
                let ink = (g.y as u32..g.y as u32 + g.height as u32).any(|y| {
                    (g.x as u32..g.x as u32 + g.width as u32)
                        .any(|x| atlas.indices[(y * atlas.width + x) as usize] != 0)
                });
                assert!(ink, "{} {:#x}: an empty glyph", f.name, g.code);
            }
            assert!(atlas.cluts.iter().all(|c| c[0] >> 24 == 0), "{}", f.name);
            if let Some(dump) = &dump {
                // The keys over what the runtime decoded: the dump's indices over the
                // region, and the CLUTs it drew the texture with.
                let width = atlas.width as usize;
                let size = width * atlas.rows as usize;
                let entries =
                    manifest::atlas_entries(&f.texture.textures, &atlas, 4, |v| v.to_string());
                for texture in dump
                    .iter()
                    .filter(|t| t.width as usize == width && t.indices.len() >= size)
                {
                    if manifest::region_key(&texture.indices[..size]) != entries[0].region_key {
                        continue;
                    }
                    for clut in &texture.cluts {
                        let key = manifest::clut_key(&clut.entries);
                        assert!(
                            entries.iter().any(|e| e.clut_key == key),
                            "{}: drawn with a CLUT not in the font",
                            f.name
                        );
                        cluts += 1;
                    }
                    found.push(format!("{}:{}", file.path, f.name));
                }
            }
        }
    }
    if dump.is_some() {
        found.dedup();
        eprintln!("keys found in the dump: {found:?}, {cluts} CLUTs drawn");
        assert!(!found.is_empty(), "no atlas of the disc in the dump");
    }
}

/// Method A on the eleven fonts the US build draws (`GT4_ISO`, `cargo test --
/// --ignored`): the rebuilt fill keeps each font's ink (its area at 4x against
/// the original coverage) within 8%, and every drawn glyph keeps some ink.
#[test]
#[ignore]
fn players_disc_method_a() {
    use prep::gsmem::decode_atlas4;
    use prep::iso::Image;
    use prep::sharp::{self, Filter, Levels, SCALE};
    use prep::vol::Volume;

    let iso = std::env::var("GT4_ISO").expect("GT4_ISO");
    let image = Image::open(iso).unwrap();
    let volume = Volume::open(&image).unwrap();
    let used = [
        "menu.tr_30",
        "system.FC_26",
        "system.FC_48",
        "system.Gaiji",
        "system.GT4meter",
        "system.GT4oddmeter",
        "system.hb_24",
        "system.hc_20",
        "system.hm_16",
        "system.hn_14",
        "system.hn_20R",
    ];
    let mut seen = 0;
    for stem in ["menu", "system"] {
        let file = volume.find(&format!("font/{stem}.fnt")).unwrap();
        for f in font::parse(&volume.read(file).unwrap()).unwrap() {
            if !used.contains(&format!("{stem}.{}", f.name).as_str()) {
                continue;
            }
            seen += 1;
            let atlas = decode_atlas4(&f.texture).unwrap();
            let levels = Levels::from_cluts(&atlas.cluts).unwrap();
            let (glyphs, growth) = sharp::rebuild_font(&f, &atlas, Filter::CatmullRom).unwrap();
            let mut original = 0.0f64;
            for g in f.pictures() {
                for y in 0..g.height as usize {
                    for x in 0..g.width as usize {
                        let at = (g.y as usize + y) * atlas.width as usize + g.x as usize + x;
                        original += levels.fill[atlas.indices[at] as usize] as f64;
                    }
                }
            }
            let rebuilt: f64 = glyphs
                .iter()
                .map(|(_, r)| r.fill.iter().map(|&v| v as f64).sum::<f64>())
                .sum::<f64>()
                / (SCALE * SCALE) as f64;
            let ratio = rebuilt / original;
            eprintln!(
                "{stem}.{}: ink {ratio:.3} of the original, rim grown {growth:.2} texels",
                f.name
            );
            assert!((0.92..=1.08).contains(&ratio), "{stem}.{}: {ratio}", f.name);
            for (code, r) in &glyphs {
                assert!(
                    r.fill.iter().any(|&v| v > 0.5),
                    "{}: {code:#x} lost",
                    f.name
                );
            }
        }
    }
    assert_eq!(seen, used.len());
}

/// `prep fonts` on the player's disc: eleven fonts, a manifest entry and a 4x
/// PNG per CLUT variant; and every glyph in place: each glyph box of the 4x
/// atlas, averaged back to 1x, overlaps the original coverage (soft overlap
/// of at least 0.85 for method A; for method B and the icons, their fit's
/// score less 0.05, and at least 0.6).
#[test]
#[ignore]
fn players_disc_fonts() {
    use prep::gsmem::decode_atlas4;
    use prep::iso::Image;
    use prep::sharp::{self, Filter, Levels, SCALE};
    use prep::vol::Volume;

    let iso = std::env::var("GT4_ISO").expect("GT4_ISO");
    let image = Image::open(iso).unwrap();
    let volume = Volume::open(&image).unwrap();
    let out = std::env::temp_dir().join(format!("prep-fonts-{}", std::process::id()));
    let reports = prep::fonts::generate(&volume, &out, prep::fonts::Set::Original).unwrap();
    // The fonts, and (with Helvetica Neue on this Mac) the race HUD's word pictures after them.
    let fonts = reports
        .iter()
        .filter(|r| !r.name.starts_with("race_display."))
        .count();
    assert_eq!(fonts, 11);
    let entries =
        prep::manifest::parse(&std::fs::read_to_string(out.join("manifest.tsv")).unwrap()).unwrap();
    assert!(entries.len() >= 22);
    for entry in &entries {
        let png = std::fs::read(out.join(&entry.file)).unwrap();
        let size = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());
        assert_eq!(
            (size(16), size(20)),
            (entry.width * entry.scale, entry.rows * entry.scale),
            "{}",
            entry.file
        );
    }
    std::fs::remove_dir_all(&out).unwrap();

    // Every font is measured before the floors are checked, so one run reports them all.
    let mut low_fonts = Vec::new();
    for stem in ["menu", "system"] {
        let file = volume.find(&format!("font/{stem}.fnt")).unwrap();
        for f in font::parse(&volume.read(file).unwrap()).unwrap() {
            let name = format!("{stem}.{}", f.name);
            let report = reports.iter().find(|r| r.name == name).unwrap();
            let atlas = decode_atlas4(&f.texture).unwrap();
            let levels = Levels::from_cluts(&atlas.cluts).unwrap();
            // The same three ways `prep fonts` draws a font: the icons as our own vectors (#263),
            // method B from an outline font, method A.
            let (rebuilt, fit) = if prep::fonts::ICONS.contains(&name.as_str()) {
                let faces: Vec<_> = prep::fonts::ICON_FACES
                    .iter()
                    .filter_map(|(file, post_script)| {
                        prep::fonts::open_face(file, post_script).unwrap()
                    })
                    .map(|(_, face)| face)
                    .collect();
                let (rebuilt, _, fit) = prep::gaiji::rebuild_icons(&f, &atlas, &faces).unwrap();
                (rebuilt, Some(fit))
            } else if let Some((_, face, extra)) = prep::fonts::outline_faces(&name).unwrap() {
                let (rebuilt, _, fit) =
                    sharp::rebuild_font_outline(&f, &atlas, &face, &extra, None).unwrap();
                (rebuilt, Some(fit))
            } else {
                let (rebuilt, _) = sharp::rebuild_font(&f, &atlas, Filter::CatmullRom).unwrap();
                (rebuilt, None)
            };
            // Method B's faces are other drawings than GT4's, so its overlap is bounded by how
            // well the face fits: the atlas keeps what the fit found (`OutlineFit::score`, the
            // same soft overlap measured on the fitted shapes) within 0.05, and never below 0.6.
            // A glyph drawn smaller or off its place falls well below its fit (#272: 0.26
            // against 0.77 while the plain variant was shrunk for a rim it does not draw, #267).
            let floor = fit.map_or(0.85, |fit| (fit.score as f64 - 0.05).max(0.6));
            let rgba = sharp::atlas_rgba(&f, &atlas, &rebuilt, &levels, levels.plain);
            let width = atlas.width as usize * SCALE;
            let (mut low, mut high) = (0.0f64, 0.0f64);
            for g in f.pictures() {
                for y in 0..g.height as usize {
                    for x in 0..g.width as usize {
                        let (ax, ay) = (g.x as usize + x, g.y as usize + y);
                        let mut alpha = 0.0;
                        for sy in 0..SCALE {
                            for sx in 0..SCALE {
                                let at = ((ay * SCALE + sy) * width + ax * SCALE + sx) * 4 + 3;
                                alpha += rgba[at] as f64 / 255.0;
                            }
                        }
                        let a = alpha / (SCALE * SCALE) as f64;
                        let b = levels.fill[atlas.indices[ay * atlas.width as usize + ax] as usize]
                            as f64;
                        low += a.min(b);
                        high += a.max(b);
                    }
                }
            }
            let overlap = low / high;
            println!(
                "{name}: {} overlap {overlap:.3}, floor {floor:.3}",
                report.method
            );
            if overlap < floor {
                low_fonts.push(format!("{name}: overlap {overlap:.3}, floor {floor:.3}"));
            }
        }
    }
    assert!(low_fonts.is_empty(), "{low_fonts:#?}");
}

/// A face of a collection is found by its PostScript name, not its position
/// (macOS is free to reorder `HelveticaNeue.ttc`); skipped where the file is not there.
#[test]
fn collection_face_by_post_script_name() {
    use prep::outline::Face;
    let path = std::path::Path::new("/System/Library/Fonts/HelveticaNeue.ttc");
    if !path.is_file() {
        return;
    }
    for name in ["HelveticaNeue-Medium", "HelveticaNeue-CondensedBold"] {
        let face = Face::open_named(path, name).unwrap().expect(name);
        assert_eq!(face.post_script_name(), name);
    }
    assert!(Face::open_named(path, "NoSuchFont").unwrap().is_none());
}

/// A fonts folder is current only with this revision's stamp and every file of the manifest, per
/// set: the Outfit set's stamp and manifest are its own (#262). A preparation also asks for the
/// same disc files (#401).
#[test]
fn fonts_folder_is_current_by_stamp() {
    use prep::fonts::Set;
    let dir = std::env::temp_dir().join(format!("gt4-fonts-stamp-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    assert!(!prep::fonts::is_current(&dir, Set::Original));
    let manifest = format!(
        "{}\n20\t7\t10\t128\t605\t0123456789abcdef\tfedcba9876543210\t4\ta.png\n",
        prep::manifest::HEADER
    );
    std::fs::write(dir.join(prep::manifest::FILE), &manifest).unwrap();
    std::fs::write(dir.join("characters.tsv"), "").unwrap();
    std::fs::write(dir.join("a.png"), "").unwrap();
    assert!(!prep::fonts::is_current(&dir, Set::Original));
    std::fs::write(
        dir.join("stamp.txt"),
        format!("{}\n", prep::fonts::REVISION + 1),
    )
    .unwrap();
    assert!(!prep::fonts::is_current(&dir, Set::Original));
    std::fs::write(
        dir.join("stamp.txt"),
        format!("{}\n", prep::fonts::REVISION),
    )
    .unwrap();
    assert!(prep::fonts::is_current(&dir, Set::Original));
    // A stamp from before the disc key: the launcher takes it, a preparation does not.
    assert!(!prep::fonts::is_current_for(&dir, Set::Original, "d15c"));
    std::fs::write(
        dir.join("stamp.txt"),
        format!("{}\nd15c\n", prep::fonts::REVISION),
    )
    .unwrap();
    assert!(prep::fonts::is_current(&dir, Set::Original));
    assert!(prep::fonts::is_current_for(&dir, Set::Original, "d15c"));
    assert!(!prep::fonts::is_current_for(&dir, Set::Original, "07e4"));
    std::fs::remove_file(dir.join("a.png")).unwrap();
    assert!(!prep::fonts::is_current(&dir, Set::Original));
    std::fs::write(dir.join("a.png"), "").unwrap();
    assert!(!prep::fonts::is_current(&dir, Set::Outfit));
    std::fs::write(dir.join(Set::Outfit.manifest()), &manifest).unwrap();
    assert!(!prep::fonts::is_current(&dir, Set::Outfit));
    std::fs::write(
        dir.join("stamp.outfit.txt"),
        format!("{}\n", prep::fonts::REVISION),
    )
    .unwrap();
    assert!(prep::fonts::is_current(&dir, Set::Outfit));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Every Outfit weight the Outfit set names is built into the program and reads (#262).
#[test]
fn outfit_weights_are_built_in() {
    for (font, weight) in prep::fonts::OUTFIT {
        let face = prep::fonts::outfit_face(weight).unwrap_or_else(|_| panic!("{font}"));
        assert_eq!(face.post_script_name(), format!("Outfit-{weight}"));
    }
}

/// The Outfit set (#262) beside the original one: its own manifest with as many entries, every
/// file its own (`outfit.`), every font drawn in Outfit with no glyph left to method A, and
/// every glyph drawn as the character the original set drew it as. Needs the player's disc.
#[test]
#[ignore = "needs GT4_ISO"]
fn players_disc_outfit_set() {
    use prep::fonts::Set;
    let Some(iso) = std::env::var_os("GT4_ISO") else {
        return;
    };
    let dir = std::env::temp_dir().join(format!("gt4-outfit-{}", std::process::id()));
    let iso = std::path::Path::new(&iso);
    let original = prep::fonts::generate_from_disc(iso, &dir, Set::Original).unwrap();
    let outfit = prep::fonts::generate_from_disc(iso, &dir, Set::Outfit).unwrap();
    assert!(prep::fonts::is_current(&dir, Set::Original));
    assert!(prep::fonts::is_current(&dir, Set::Outfit));
    let read = |set: Set| {
        prep::manifest::parse(&std::fs::read_to_string(dir.join(set.manifest())).unwrap()).unwrap()
    };
    let entries = read(Set::Outfit);
    assert_eq!(entries.len(), read(Set::Original).len());
    for e in &entries {
        assert!(e.file.starts_with("outfit."), "{}", e.file);
        assert!(dir.join(&e.file).is_file(), "{}", e.file);
    }
    for r in outfit.iter().filter(|r| r.fit.is_some()) {
        let fit = r.fit.as_ref().unwrap();
        assert!(fit.fallback.is_empty(), "{}: {:x?}", r.name, fit.fallback);
        if r.name == "system.Gaiji" {
            continue;
        }
        assert!(r.method.starts_with("B Outfit"), "{}: {}", r.name, r.method);
        let theirs = original.iter().find(|o| o.name == r.name).unwrap();
        let theirs = &theirs.fit.as_ref().unwrap().characters;
        for (code, c) in &fit.characters {
            if let Some((_, o)) = theirs.iter().find(|(k, _)| k == code) {
                assert_eq!(c, o, "{} {code:x}", r.name);
            }
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The race HUD's word pictures (#258) are redrawn from Helvetica Neue and keyed like the fonts:
/// four files and four manifest entries, each over its picture's region. Needs the player's disc
/// and the face on the Mac.
#[test]
#[ignore = "needs GT4_ISO and Helvetica Neue"]
fn players_disc_labels() {
    let Some(iso) = std::env::var_os("GT4_ISO") else {
        return;
    };
    if prep::fonts::open_face("HelveticaNeue.ttc", "HelveticaNeue-Bold")
        .unwrap()
        .is_none()
    {
        return;
    }
    let dir = std::env::temp_dir().join(format!("gt4-labels-{}", std::process::id()));
    prep::fonts::generate_from_disc(std::path::Path::new(&iso), &dir, prep::fonts::Set::Original)
        .unwrap();
    let entries =
        prep::manifest::parse(&std::fs::read_to_string(dir.join(prep::manifest::FILE)).unwrap())
            .unwrap();
    let labels: Vec<_> = entries
        .iter()
        .filter(|e| e.file.starts_with("race_display."))
        .collect();
    assert_eq!(labels.len(), prep::labels::LABELS.len());
    for e in labels {
        assert!(dir.join(&e.file).is_file());
        assert_eq!((e.width, e.rows, e.scale), (e.width, e.rows, 4));
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
