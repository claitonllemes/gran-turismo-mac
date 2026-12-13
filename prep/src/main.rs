use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use prep::cnf::SystemCnf;
use prep::core_gt4::Core;
use prep::events::{Event, Step};
use prep::iso::Image;
use prep::kit::Engine;
use prep::pipeline::{self, Config};
use prep::vol::Volume;
use prep::{Error, pattern};

const USAGE: &str = "\
uso: prep <comando> ...

  gt4 <iso> [opções]                  prepara o jogo: traduz, explora e compila o
                                      gt4-run em ~/Library/Application Support/GT4
      --out <pasta>                   outra pasta de saída
      --memcard <card.ps2>            memory card com save do GT4 para a exploração
                                      (padrão: memcard.ps2 ou save.ps2 na pasta de
                                      saída); sem nenhum com save, a primeira rodada
                                      cria um num card vazio e o guarda em save.ps2
      --frames <n>                    quadros por rodada de exploração (padrão 7200)
      --rounds <n>                    rodadas de exploração, no máximo (padrão 8)
      --press <quadro:botão>          roteiro de botões, repetível; o padrão aperta
                                      start no quadro 300 e X a cada 300 quadros
      --quick                         preparação rápida: sem exploração, só soma o
                                      que o jogo gravou ao jogar (misses.txt e vu1/),
                                      traduz de novo e recompila o que mudou
      --no-explore                    o mesmo que --quick
      --source <pasta>                repositório (padrão: o deste prep); o prep
                                      compila o kit do motor em <out>/kit
      --kit <pasta>                   usa um kit do motor pronto, como o do app,
                                      sem CMake nem repositório
      --json                          progresso em JSON, um evento por linha
  kit <pasta> [--source <pasta>]      compila o kit do motor em <pasta>/kit (a
                                      árvore do CMake fica em <pasta>/engine)
  info <iso>                          camadas do disco, programa BOOT2 e região
  list <iso>                          arquivos: camada, setor, tamanho, caminho
  extract <iso> <pasta> [arquivos...] [--limit MiB]
                                      copia arquivos do disco (aceita * e ?); sem
                                      nomes, copia tudo até --limit (padrão 64)
  core <CORE.GT4 | iso> <core.elf>    descompacta o CORE.GT4 e gera o ELF
  vol <iso>                           GT4.VOL files: page, size, packed size, path
  vol-extract <iso> <folder> <files...>
                                      unpacks GT4.VOL files (accepts * and ?)
  font-info <iso>                     the FT01 fonts in GT4.VOL: metrics, glyphs,
                                      atlas and its textures
  font-atlas <iso> <folder>           decodes each font's atlas as the GS reads it:
                                      <file>-<font>.pgm (index x 17 over the region)
                                      and .clut (each texture's 16 colours)
  font-keys <iso>                     the replacement manifest of every font atlas
                                      (content keys, region, one line per CLUT
                                      variant), as the renderer would read it
  font-match <iso> <dump>...          which font atlases a game run drew, from
                                      PS2_HW_DUMP_TEXTURES folders, and the other
                                      PSMT4 textures by area
  font-sheet <iso> <file.font> <text> <out.png>
                                      method A side by side (#242): per glyph, the
                                      original at 4x (nearest, bilinear) and the
                                      rebuild (Catmull-Rom, bilinear); plain variant
                                      on top, outlined below
  tex1-find <iso> <dump> <glob>...    which Tex1 textures in GT4.VOL files a game run
                                      drew (a texture dump of PS2_HW_DUMP_TEXTURES,
                                      #241), by comparing texels; finds the sources
                                      of word pictures (#258)
  map-source <iso> <out.png>          the GT Mode map picture as the disc holds it
                                      (1440 x 1080), to be enlarged
  map <iso> <picture.png> <folder>    cuts the enlarged map (a whole multiple of
                                      1440 x 1080) into the 16 replacement tiles and
                                      writes manifest.map.tsv, into the fonts folder
  pack-export <dump> <folder> [--from <frame>] [--min-area <percent>] [--covered <dir>]
                                      texture pack candidates (#255) from a texture
                                      dump: each indexed texture and CLUT drawn from
                                      frame <from> on, as opaque PNG ranked by area
                                      (t0001.png the largest), and export.tsv with
                                      their keys; --min-area drops what covered less
                                      than that share of the textured area;
                                      --covered leaves out what the manifests in
                                      <dir> already replace (the fonts folder)
  pack-build <export> <enlarged> <pack>
                                      the pack from the files picked and enlarged
                                      (any name holding the exported one, t0043):
                                      a whole scale checked, textures larger than
                                      64x64 past 95% of the area (list.tsv) reduced
                                      to 2x, the original alpha applied,
                                      manifest.tsv written
  font-score <iso> <file.font> [text]  scores every outline font on this Mac against
                                      a GT4 font (method B fit), best first; `text`
                                      keeps only faces whose name contains it
  fonts <iso> <folder> [outfit]       the sharp fonts (#242): each font's atlas at
                                      4x per CLUT variant and manifest.tsv; method
                                      A, or B from a font on this Mac where listed,
                                      the Gaiji icons as our own vectors (#263);
                                      `outfit`: the Outfit set (#262), outfit.* files
                                      and manifest.outfit.tsv";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["gt4", rest @ ..] => return gt4(rest),
        ["kit", dir] => kit(dir, &repository()),
        ["kit", dir, "--source", source] => kit(dir, Path::new(source)),
        ["info", iso] => info(iso),
        ["list", iso] => list(iso),
        ["extract", iso, destination, rest @ ..] => extract(iso, destination, rest),
        ["core", source, output] => core(source, output),
        ["vol", iso] => vol(iso),
        ["font-info", iso] => font_info(iso),
        ["font-atlas", iso, folder] => font_atlas(iso, folder),
        ["font-keys", iso] => font_keys(iso),
        ["font-match", iso, dumps @ ..] if !dumps.is_empty() => font_match(iso, dumps),
        ["font-sheet", iso, font, text, out] => font_sheet(iso, font, text, out),
        ["tex1-find", iso, dump, patterns @ ..] => tex1_find(iso, dump, patterns),
        ["font-score", iso, font, filter @ ..] => font_score(iso, font, filter),
        ["fonts", iso, folder] => fonts(iso, folder, prep::fonts::Set::Original),
        ["fonts", iso, folder, "outfit"] => fonts(iso, folder, prep::fonts::Set::Outfit),
        ["map-source", iso, out] => map_source(iso, out),
        ["map", iso, picture, folder] => map_tiles(iso, picture, folder),
        ["pack-export", dump, folder, rest @ ..] => pack_export(dump, folder, rest),
        ["pack-build", export, enlarged, pack] => pack_build(export, enlarged, pack),
        ["vol-extract", iso, destination, patterns @ ..] if !patterns.is_empty() => {
            vol_extract(iso, destination, patterns)
        }
        ["-h" | "--help" | "help"] => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("prep: {error}");
            ExitCode::FAILURE
        }
    }
}

fn info(iso: &str) -> Result<(), Error> {
    let image = Image::open(iso)?;
    for layer in image.layers() {
        println!(
            "camada {}: volume {}, setor base {}, {} setores",
            layer.index, layer.volume, layer.base, layer.sectors
        );
    }
    let cnf = SystemCnf::read(&image)?;
    println!("programa: {}", cnf.boot);
    println!("código:   {}", cnf.serial());
    println!("região:   {}", cnf.region().name());
    if let Some(vmode) = &cnf.vmode {
        println!("vídeo:    {vmode}");
    }
    if let Some(version) = &cnf.version {
        println!("versão:   {version}");
    }
    Ok(())
}

fn list(iso: &str) -> Result<(), Error> {
    for entry in Image::open(iso)?.files()? {
        println!(
            "{} {:10} {:12}  {}",
            entry.layer, entry.sector, entry.size, entry.path
        );
    }
    Ok(())
}

fn extract(iso: &str, destination: &str, rest: &[&str]) -> Result<(), Error> {
    let mut patterns = Vec::new();
    let mut limit = 64u64 << 20;
    let mut args = rest.iter();
    while let Some(&arg) = args.next() {
        if arg == "--limit" {
            limit = args
                .next()
                .and_then(|value| value.parse::<u64>().ok())
                .ok_or_else(|| Error::Invalid("--limit precisa de um número de MiB".into()))?
                << 20;
        } else {
            patterns.push(arg);
        }
    }
    let image = Image::open(iso)?;
    let mut count = 0;
    for entry in image.files()? {
        if !patterns.is_empty() && !patterns.iter().any(|p| pattern::matches(p, &entry.path)) {
            continue;
        }
        if patterns.is_empty() && limit > 0 && entry.size > limit {
            println!("ficou no disco: {} ({} MiB)", entry.path, entry.size >> 20);
            continue;
        }
        image.extract(&entry, Path::new(destination))?;
        count += 1;
    }
    println!("{count} arquivos extraídos para {destination}");
    Ok(())
}

fn core(source: &str, output: &str) -> Result<(), Error> {
    let file = match Image::open(source) {
        Ok(image) => {
            let entry = image.find("CORE.GT4")?.ok_or_else(|| {
                Error::Invalid("o disco não tem CORE.GT4: não é o Gran Turismo 4".into())
            })?;
            image.read_file(&entry)?
        }
        Err(Error::NotIso) => std::fs::read(source)?,
        Err(error) => return Err(error),
    };
    let core = Core::parse(&file)?;
    std::fs::write(output, core.elf())?;
    for segment in &core.segments {
        let end = segment.address as u64 + segment.data.len() as u64;
        println!("0x{:08x}-0x{end:08x}", segment.address);
    }
    println!("entrada 0x{:08x} -> {output}", core.entry);
    Ok(())
}

fn vol(iso: &str) -> Result<(), Error> {
    let image = Image::open(iso)?;
    let volume = Volume::open(&image)?;
    for file in volume.files() {
        let packed = if file.packed {
            file.stored.to_string()
        } else {
            "-".into()
        };
        println!(
            "{:8} {:10} {:>10}  {}",
            file.page, file.size, packed, file.path
        );
    }
    Ok(())
}

fn vol_extract(iso: &str, destination: &str, patterns: &[&str]) -> Result<(), Error> {
    let image = Image::open(iso)?;
    let volume = Volume::open(&image)?;
    let mut count = 0;
    for file in volume.files() {
        if !patterns.iter().any(|p| pattern::matches(p, &file.path)) {
            continue;
        }
        let out = Path::new(destination).join(&file.path);
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&out, volume.read(file)?)?;
        count += 1;
    }
    println!("{count} files unpacked to {destination}");
    Ok(())
}

fn font_info(iso: &str) -> Result<(), Error> {
    let image = Image::open(iso)?;
    let volume = Volume::open(&image)?;
    for file in volume.files() {
        if !pattern::matches("font/*.fnt", &file.path) {
            continue;
        }
        println!("{}", file.path);
        for font in prep::font::parse(&volume.read(file)?)? {
            let pictures: Vec<_> = font.pictures().collect();
            let right = pictures.iter().map(|g| g.x as u32 + g.width as u32).max();
            let bottom = pictures.iter().map(|g| g.y as u32 + g.height as u32).max();
            println!(
                "  {:12} codes {:#x}-{:#x}, {} glyphs ({} drawn), size {}, line {}, ascent {}, \
                 pair spacing {}, glyphs within {}x{}",
                font.name,
                font.first,
                font.last,
                font.glyphs.iter().flatten().count(),
                pictures.len(),
                font.size,
                font.line_height,
                font.ascent,
                font.pair_spacing,
                right.unwrap_or(0),
                bottom.unwrap_or(0),
            );
            if std::env::var_os("FONT_BOXES").is_some() {
                for g in &pictures {
                    println!(
                        "    box {:#x} {} {} {} {}",
                        g.code, g.x, g.y, g.width, g.height
                    );
                }
            }
            for texture in &font.texture.textures {
                let (u, v) = texture.region();
                println!(
                    "    texture psm {:#04x} {}x{} tbp {} tbw {}, clut {} psm {:#x}, region {}x{} at {},{}",
                    texture.psm(),
                    texture.width(),
                    texture.height(),
                    texture.tbp(),
                    texture.tbw(),
                    texture.cbp(),
                    texture.cpsm(),
                    u.len(),
                    v.len(),
                    u.start,
                    v.start
                );
            }
            let uploads: Vec<String> = font
                .texture
                .buffers
                .iter()
                .map(|b| format!("{}x{}@{} psm {:#x}", b.width, b.height, b.dbp, b.dpsm))
                .collect();
            println!("    uploads {}", uploads.join(", "));
        }
    }
    Ok(())
}

fn font_atlas(iso: &str, folder: &str) -> Result<(), Error> {
    let image = Image::open(iso)?;
    let volume = Volume::open(&image)?;
    std::fs::create_dir_all(folder)?;
    let mut count = 0;
    for file in volume.files() {
        if !pattern::matches("font/*.fnt", &file.path) {
            continue;
        }
        let stem = Path::new(&file.path)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        for font in prep::font::parse(&volume.read(file)?)? {
            let atlas = prep::gsmem::decode_atlas4(&font.texture)?;
            let name = Path::new(folder).join(format!("{stem}-{}", font.name));
            let mut pgm = format!("P5\n{} {}\n255\n", atlas.width, atlas.rows).into_bytes();
            pgm.extend(atlas.indices.iter().map(|i| i * 17));
            std::fs::write(name.with_extension("pgm"), pgm)?;
            let cluts: Vec<String> = atlas
                .cluts
                .iter()
                .map(|clut| {
                    let colours: Vec<String> = clut.iter().map(|c| format!("{c:08X}")).collect();
                    colours.join(",")
                })
                .collect();
            std::fs::write(name.with_extension("clut"), cluts.join("\n") + "\n")?;
            count += 1;
        }
    }
    println!("{count} atlases in {folder}");
    Ok(())
}

/// The manifest of every font atlas on the disc and how many entries repeated
/// another file's (left out).
fn disc_entries(volume: &Volume) -> Result<(Vec<prep::manifest::Entry>, usize), Error> {
    let mut entries: Vec<prep::manifest::Entry> = Vec::new();
    let mut repeated = 0;
    // The US program's files first, so a font the Korean and Taiwanese files repeat is named
    // after them.
    let mut files: Vec<_> = volume
        .files()
        .iter()
        .filter(|f| pattern::matches("font/*.fnt", &f.path))
        .collect();
    files.sort_by_key(|f| {
        (
            f.path.starts_with("font/kr_") || f.path.starts_with("font/tw_"),
            &f.path,
        )
    });
    for file in files {
        let stem = Path::new(&file.path)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        for font in prep::font::parse(&volume.read(file)?)? {
            let atlas = prep::gsmem::decode_atlas4(&font.texture)?;
            let name = |variant: usize| format!("{stem}.{}.{variant}.png", font.name);
            for entry in prep::manifest::atlas_entries(&font.texture.textures, &atlas, 4, name) {
                let same = |e: &prep::manifest::Entry| {
                    (e.region_key, e.clut_key) == (entry.region_key, entry.clut_key)
                };
                if entries.iter().any(same) {
                    repeated += 1;
                } else {
                    entries.push(entry);
                }
            }
        }
    }
    Ok((entries, repeated))
}

fn font_keys(iso: &str) -> Result<(), Error> {
    let image = Image::open(iso)?;
    let (entries, repeated) = disc_entries(&Volume::open(&image)?)?;
    print!("{}", prep::manifest::write(&entries));
    eprintln!(
        "{} entries, {repeated} repeated in another file left out",
        entries.len()
    );
    Ok(())
}

fn font_match(iso: &str, dumps: &[&str]) -> Result<(), Error> {
    use prep::manifest::{clut_key, region_key};
    let image = Image::open(iso)?;
    let (entries, _) = disc_entries(&Volume::open(&image)?)?;
    let mut textures = Vec::new();
    for dir in dumps {
        textures.extend(prep::texdump::read(Path::new(dir))?);
    }
    // Per atlas (the entry of its first variant): dump textures, frames, area, variants drawn.
    let atlases: Vec<&prep::manifest::Entry> = entries
        .iter()
        .filter(|e| e.file.ends_with(".0.png"))
        .collect();
    let mut seen = vec![
        (
            0usize,
            std::collections::HashSet::<u64>::new(),
            0f64,
            [false; 2],
            None::<(i32, i32, i32, i32)>,
        );
        atlases.len()
    ];
    let mut others = Vec::new();
    for texture in textures.iter().filter(|t| t.psm == prep::tex1::PSMT4) {
        let hit = atlases.iter().position(|a| {
            let size = (a.width * a.rows) as usize;
            texture.width == 1 << a.tw
                && texture.height == 1 << a.th
                && texture.indices.len() >= size
                && region_key(&texture.indices[..size]) == a.region_key
        });
        let Some(i) = hit else {
            others.push(texture);
            continue;
        };
        let s = &mut seen[i];
        s.0 += 1;
        s.1.extend(&texture.frames);
        s.2 += texture.area;
        if let Some((x0, y0, x1, y1)) = texture.screen {
            s.4 = Some(match s.4 {
                None => (x0, y0, x1, y1),
                Some((a, b, c, d)) => (a.min(x0), b.min(y0), c.max(x1), d.max(y1)),
            });
        }
        for clut in &texture.cluts {
            let key = clut_key(&clut.entries);
            for (variant, e) in entries
                .iter()
                .filter(|e| e.region_key == atlases[i].region_key)
                .enumerate()
            {
                if e.clut_key == key {
                    s.3[variant.min(1)] = true;
                }
            }
        }
    }
    println!(
        "font atlas\tregion\tdump textures\tframes drawn\tarea (GS px)\tscreen box\tvariants drawn"
    );
    for (a, s) in atlases.iter().zip(&seen) {
        let name = a.file.trim_end_matches(".0.png");
        let variants: Vec<&str> = [(s.3[0], "0 outlined"), (s.3[1], "1 plain")]
            .iter()
            .filter(|v| v.0)
            .map(|v| v.1)
            .collect();
        println!(
            "{name}\t{}x{}\t{}\t{}\t{:.0}\t{}\t{}",
            a.width,
            a.rows,
            s.0,
            s.1.len(),
            s.2,
            s.4.map(|(a, b, c, d)| format!("{a},{b}-{c},{d}"))
                .unwrap_or_default(),
            if s.0 == 0 {
                "not drawn".to_string()
            } else {
                variants.join(", ")
            }
        );
    }
    others.sort_by(|a, b| b.area.total_cmp(&a.area));
    println!("\nother PSMT4 textures, by area\tsize\tTBP\tfirst frame\tframes\tarea (GS px)");
    for t in others.iter().take(30) {
        println!(
            "{}\t{}x{}\t{:X}\t{}\t{}\t{:.0}",
            t.id,
            t.width,
            t.height,
            t.tbp,
            t.first_frame,
            t.frames.len(),
            t.area
        );
    }
    Ok(())
}

fn map_source(iso: &str, out: &str) -> Result<(), Error> {
    let image = Image::open(iso)?;
    let tiles = prep::map::tiles(&Volume::open(&image)?)?;
    let (w, h, pixels) = prep::map::assemble(&tiles);
    std::fs::write(out, prep::png::rgba(w, h, &pixels))?;
    println!("{out}: {w} x {h}");
    Ok(())
}

fn map_tiles(iso: &str, picture: &str, folder: &str) -> Result<(), Error> {
    let image = Image::open(iso)?;
    let tiles = prep::map::tiles(&Volume::open(&image)?)?;
    let (w, h, pixels) = prep::map::decode_png(&std::fs::read(picture)?)?;
    let scale = prep::map::write_tiles(&tiles, &pixels, w, h, Path::new(folder))?;
    println!(
        "{} tiles at {scale}x ({w} x {h}) and {} in {folder}",
        tiles.len(),
        prep::map::MANIFEST
    );
    Ok(())
}

fn pack_export(dump: &str, folder: &str, rest: &[&str]) -> Result<(), Error> {
    let (mut from, mut min_area) = (0u64, 0f64);
    let mut covered = Vec::new();
    let mut args = rest.iter();
    while let Some(flag) = args.next() {
        let value = args
            .next()
            .ok_or_else(|| Error::Invalid(format!("{flag} without a value")))?;
        match *flag {
            "--from" => {
                from = value
                    .parse()
                    .map_err(|_| Error::Invalid(format!("--from {value}")))?
            }
            "--covered" => {
                for entry in std::fs::read_dir(value)? {
                    let path = entry?.path();
                    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                    if name.starts_with("manifest") && name.ends_with(".tsv") {
                        covered.extend(prep::manifest::parse(&std::fs::read_to_string(&path)?)?);
                    }
                }
            }
            "--min-area" => {
                min_area = value
                    .parse()
                    .map_err(|_| Error::Invalid(format!("--min-area {value}")))?
            }
            _ => return Err(Error::Invalid(format!("unknown option {flag}"))),
        }
    }
    let textures = prep::texdump::read_from(Path::new(dump), from)?;
    let (mut candidates, skipped) = prep::pack::candidates(&textures, &covered);
    let total: f64 = candidates.iter().map(|c| c.area).sum();
    let all = candidates.len();
    candidates.retain(|c| c.area * 100.0 >= min_area * total);
    prep::pack::export(&candidates, total, Path::new(folder))?;
    print!("{}", prep::pack::list(&candidates, total));
    println!(
        "{} of {all} candidates in {folder} ({}, {}); left out: {} already replaced (--covered), {} mipmapped, {} without a PSMCT32 CLUT, {} without a picture",
        candidates.len(),
        prep::pack::EXPORT,
        prep::pack::LIST,
        skipped.covered,
        skipped.mipmapped,
        skipped.not_ct32,
        skipped.no_picture
    );
    Ok(())
}

fn pack_build(export: &str, enlarged: &str, pack: &str) -> Result<(), Error> {
    let built = prep::pack::build(Path::new(export), Path::new(enlarged), Path::new(pack))?;
    for (file, scale, from, restored) in &built.files {
        println!(
            "{file}\t{scale}x{}{}",
            if from != scale {
                format!(" (enlarged {from}x)")
            } else {
                String::new()
            },
            if *restored {
                "\talpha from the original"
            } else {
                ""
            }
        );
    }
    println!(
        "{} files and {} in {pack}; {} exported files not enlarged",
        built.files.len(),
        prep::manifest::FILE,
        built.left
    );
    Ok(())
}

fn fonts(iso: &str, folder: &str, set: prep::fonts::Set) -> Result<(), Error> {
    let image = Image::open(iso)?;
    let started = std::time::Instant::now();
    let reports = prep::fonts::generate(&Volume::open(&image)?, Path::new(folder), set)?;
    for r in &reports {
        let fit = r
            .fit
            .as_ref()
            .map(|f| {
                format!(
                    ", score {:.3}, grown {:.3}, {} at their own scale {:x?}, {} glyphs left to A {:x?}",
                    f.score,
                    f.bold,
                    f.free.len(),
                    f.free,
                    f.fallback.len(),
                    f.fallback
                )
            })
            .unwrap_or_default();
        println!(
            "{:20} {:24} rim {:.2}  ink {:.3}{fit}",
            r.name, r.method, r.rim, r.ink
        );
    }
    println!(
        "{} fonts in {folder}, {:.1} s",
        reports.len(),
        started.elapsed().as_secs_f32()
    );
    Ok(())
}

/// Scratch (#258): which Tex1 textures in GT4.VOL files (and `core.elf` when it is a pattern) a game run drew,
/// by comparing the texels the GS reads with a texture dump's.
fn tex1_find(iso: &str, dump: &str, patterns: &[&str]) -> Result<(), Error> {
    use prep::gsmem::GsMemory;
    use prep::tex1::{PSMT4, Tex1};
    let image = Image::open(iso)?;
    let volume = Volume::open(&image)?;
    let drawn: Vec<prep::texdump::Texture> = prep::texdump::read(Path::new(dump))?
        .into_iter()
        .filter(|t| t.psm == PSMT4 && !t.indices.is_empty() && t.screen.is_some())
        .collect();
    let mut scanned = 0usize;
    for file in volume.files() {
        if !patterns.iter().any(|p| pattern::matches(p, &file.path)) {
            continue;
        }
        let Ok(data) = volume.read(file) else {
            continue;
        };
        scanned += 1;
        let mut at = 0;
        while let Some(found) = data[at..].windows(4).position(|w| w == b"Tex1") {
            let start = at + found;
            at = start + 4;
            let Ok(set) = Tex1::parse(&data[start..]) else {
                continue;
            };
            let mut memory = GsMemory::default();
            let in_memory = memory.load(&set, set.base_block).is_ok();
            for (n, texture) in set.textures.iter().enumerate() {
                if texture.psm() != PSMT4 {
                    continue;
                }
                let (u, v) = texture.region();
                let (w, rows) = (u.end, v.end);
                // A PSMT4 buffer at the texture's own block is a true-size T4 upload: linear nibbles.
                let direct = set.buffers.iter().find(|b| {
                    b.dpsm == PSMT4 && b.dbp == texture.tbp() && b.width >= w && b.height >= rows
                });
                let ours: Vec<u8> = if let Some(b) = direct {
                    let data = set.buffer_data(b);
                    (0..rows as usize)
                        .flat_map(|y| (0..w as usize).map(move |x| (y, x)))
                        .map(|(y, x)| {
                            let i = y * b.width as usize + x;
                            if i.is_multiple_of(2) {
                                data[i / 2] & 15
                            } else {
                                data[i / 2] >> 4
                            }
                        })
                        .collect()
                } else if in_memory {
                    memory.indices4(texture, set.base_block, w, rows)
                } else {
                    continue;
                };
                if ours.iter().all(|&i| i == 0) {
                    continue;
                }
                for d in drawn
                    .iter()
                    .filter(|d| d.width == texture.width() && d.height == texture.height())
                {
                    let same = (0..rows as usize).all(|y| {
                        ours[y * w as usize..(y + 1) * w as usize]
                            == d.indices[y * d.width as usize..y * d.width as usize + w as usize]
                    });
                    if same {
                        println!(
                            "{}@{start:#x} texture {n} {}x{} region {w}x{rows} = dump {} drawn at {:?}",
                            file.path,
                            texture.width(),
                            texture.height(),
                            d.id,
                            d.screen
                        );
                    }
                }
            }
        }
    }
    eprintln!("{scanned} files scanned");
    Ok(())
}

fn font_score(iso: &str, name: &str, filter: &[&str]) -> Result<(), Error> {
    use prep::outline::Face;
    let (stem, font_name) = name
        .split_once('.')
        .ok_or_else(|| Error::Invalid("font as <file>.<font>, e.g. system.hn_14".into()))?;
    let image = Image::open(iso)?;
    let volume = Volume::open(&image)?;
    let file = volume
        .find(&format!("font/{stem}.fnt"))
        .ok_or_else(|| Error::Invalid(format!("no font/{stem}.fnt")))?;
    let font = prep::font::parse(&volume.read(file)?)?
        .into_iter()
        .find(|f| f.name == font_name)
        .ok_or_else(|| Error::Invalid(format!("no font {font_name} in {stem}.fnt")))?;
    let atlas = prep::gsmem::decode_atlas4(&font.texture)?;
    let mut work: Vec<(PathBuf, u32)> = Vec::new();
    let mut dirs = vec![
        Path::new("/System/Library/Fonts").to_path_buf(),
        Path::new("/Library/Fonts").to_path_buf(),
    ];
    while let Some(dir) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                dirs.push(path);
            } else if matches!(
                path.extension().and_then(|e| e.to_str()),
                Some("ttf" | "otf" | "ttc")
            ) {
                for index in 0..Face::count(&path) {
                    work.push((path.clone(), index));
                }
            }
        }
    }
    let queue = std::sync::Mutex::new(work);
    let results = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get()) {
            scope.spawn(|| {
                while let Some((path, index)) = queue.lock().unwrap().pop() {
                    let Ok(face) = Face::open_index(&path, index) else {
                        continue;
                    };
                    let label = format!("{} [{}]", face.name(), face.post_script_name());
                    let lower = format!("{} {}", path.display(), label).to_lowercase();
                    if !filter.iter().all(|f| lower.contains(&f.to_lowercase())) {
                        continue;
                    }
                    let fit = prep::sharp::score_outline(&font, &atlas, &face);
                    if let Err(e) = &fit
                        && std::env::var_os("SCORE_ERRORS").is_some()
                    {
                        eprintln!("{label}: {e}");
                    }
                    if let Ok(fit) = fit {
                        results.lock().unwrap().push((
                            fit.score,
                            format!(
                                "{:.3}  scale {:.4}  stretch {:.2}  {}#{index} {label}",
                                fit.score,
                                fit.scale,
                                fit.stretch,
                                path.display()
                            ),
                        ));
                    }
                }
            });
        }
    });
    let mut results = results.into_inner().unwrap();
    results.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (_, line) in results.iter().take(if filter.is_empty() { 25 } else { 60 }) {
        println!("{line}");
    }
    Ok(())
}

fn font_sheet(iso: &str, name: &str, text: &str, out: &str) -> Result<(), Error> {
    use prep::sharp::{self, Filter, Levels, SCALE};
    let (stem, font_name) = name
        .split_once('.')
        .ok_or_else(|| Error::Invalid("font as <file>.<font>, e.g. system.hn_14".into()))?;
    let image = Image::open(iso)?;
    let volume = Volume::open(&image)?;
    let file = volume
        .find(&format!("font/{stem}.fnt"))
        .ok_or_else(|| Error::Invalid(format!("no font/{stem}.fnt")))?;
    let font = prep::font::parse(&volume.read(file)?)?
        .into_iter()
        .find(|f| f.name == font_name)
        .ok_or_else(|| Error::Invalid(format!("no font {font_name} in {stem}.fnt")))?;
    let atlas = prep::gsmem::decode_atlas4(&font.texture)?;
    let levels = Levels::from_cluts(&atlas.cluts)?;
    let plain = levels.plain;
    let outlined = 1 - plain.min(1);
    let mut rebuilt = Vec::new();
    for filter in [Filter::CatmullRom, Filter::Bilinear] {
        let (glyphs, growth) = sharp::rebuild_font(&font, &atlas, filter)?;
        eprintln!("{filter:?}: rim grown {growth:.2} texels");
        rebuilt.push(glyphs);
    }
    // OUTLINE=<font file>#<face index>: the last column is method B from that face.
    if let Ok(spec) = std::env::var("OUTLINE") {
        let (path, index) = spec.split_once('#').unwrap_or((&spec, "0"));
        let face = prep::outline::Face::open_index(Path::new(path), index.parse().unwrap_or(0))?;
        let (glyphs, growth, fit) = sharp::rebuild_font_outline(&font, &atlas, &face, &[], None)?;
        eprintln!(
            "method B: rim {growth:.2}, stretch {:.2}, score {:.3}, weight {:.2}, grown {:.3}, {} free, {} left to A {:x?}",
            fit.stretch,
            fit.score,
            fit.weight,
            fit.bold,
            fit.free.len(),
            fit.fallback.len(),
            fit.fallback
        );
        rebuilt.pop();
        rebuilt.push(glyphs);
    }
    let glyphs: Vec<&prep::font::Glyph> = text
        .chars()
        .filter_map(|c| font.glyph(c as u16))
        .filter(|g| g.has_picture())
        .collect();
    if glyphs.is_empty() {
        return Err(Error::Invalid(format!(
            "{font_name} draws none of {text:?}"
        )));
    }
    // Cells: 4 columns per glyph, 2 rows (plain, outlined), 8 px gaps.
    let gap = 8;
    let cell_w = glyphs.iter().map(|g| g.width as usize).max().unwrap() * SCALE;
    let cell_h = glyphs.iter().map(|g| g.height as usize).max().unwrap() * SCALE;
    let columns = glyphs.len() * 4;
    let (width, height) = (columns * (cell_w + gap) + gap, 2 * (cell_h + gap) + gap);
    let mut sheet = vec![0u8; width * height * 4];
    let backdrop = [[0x1C, 0x24, 0x30], [0x4A, 0x6A, 0x8C]];
    for (row, colour) in backdrop.iter().enumerate() {
        for y in row * (cell_h + gap)..(row + 1) * (cell_h + gap) + gap {
            for x in 0..width {
                sheet[(y * width + x) * 4..(y * width + x) * 4 + 4]
                    .copy_from_slice(&[colour[0], colour[1], colour[2], 255]);
            }
        }
    }
    let mut put = |cell_x: usize, row: usize, w: usize, h: usize, rgba: &[u8]| {
        let (x0, y0) = (gap + cell_x * (cell_w + gap), gap + row * (cell_h + gap));
        for y in 0..h {
            for x in 0..w {
                let s = &rgba[(y * w + x) * 4..(y * w + x) * 4 + 4];
                let at = ((y0 + y) * width + x0 + x) * 4;
                let a = s[3] as u32;
                for c in 0..3 {
                    sheet[at + c] =
                        ((s[c] as u32 * a + sheet[at + c] as u32 * (255 - a)) / 255) as u8;
                }
            }
        }
    };
    for (i, glyph) in glyphs.iter().enumerate() {
        let (w, h) = (glyph.width as usize, glyph.height as usize);
        for (row, variant) in [plain, outlined].into_iter().enumerate() {
            let original = sharp::original_rgba(&atlas, glyph, &atlas.cluts[variant]);
            put(
                i * 4,
                row,
                w * SCALE,
                h * SCALE,
                &sharp::upscale(&original, w, h, SCALE, false),
            );
            put(
                i * 4 + 1,
                row,
                w * SCALE,
                h * SCALE,
                &sharp::upscale(&original, w, h, SCALE, true),
            );
            for (k, set) in rebuilt.iter().enumerate() {
                let r = &set.iter().find(|(code, _)| *code == glyph.code).unwrap().1;
                put(
                    i * 4 + 2 + k,
                    row,
                    r.width,
                    r.height,
                    &sharp::rgba(r, &levels, row == 1),
                );
            }
        }
    }
    std::fs::write(out, prep::png::rgba(width, height, &sheet))?;
    println!(
        "{out}: {} glyphs; columns per glyph: original nearest, original bilinear, rebuild Catmull-Rom, rebuild bilinear",
        glyphs.len()
    );
    Ok(())
}

/// This `prep`'s repository.
fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn kit(dir: &str, source: &Path) -> Result<(), Error> {
    let mut decile = None;
    let mut emit = |event: Event| print_event(&event, &mut decile);
    let kit = pipeline::build_kit(source, Path::new(dir), &mut emit)?;
    println!("kit do motor: {} ({})", kit.root.display(), kit.id()?);
    Ok(())
}

fn gt4(args: &[&str]) -> ExitCode {
    let mut json = false;
    let config = parse_gt4(args, &mut json);
    let mut decile = None;
    let mut emit = |event: Event| {
        if json {
            println!("{}", event.to_json());
        } else {
            print_event(&event, &mut decile);
        }
        let _ = std::io::stdout().flush();
    };
    let result = config.and_then(|config| pipeline::run(&config, &mut emit));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(Error::Invalid(message)) if message.starts_with("uso") => {
            eprintln!("prep: {message}\n\n{USAGE}");
            ExitCode::from(2)
        }
        Err(error) => {
            if json {
                emit(Event::Error {
                    message: error.to_string(),
                });
            } else {
                eprintln!("prep: {error}");
            }
            ExitCode::FAILURE
        }
    }
}

fn parse_gt4(args: &[&str], json: &mut bool) -> Result<Config, Error> {
    let usage = |message: &str| Error::Invalid(format!("uso: {message}"));
    let mut iso = None;
    let mut root = pipeline::default_root();
    let mut engine = Engine::Source(repository());
    let mut memcard = None;
    let mut frames = None;
    let mut rounds = None;
    let mut presses = Vec::new();
    let mut explore = true;
    let mut args = args.iter();
    while let Some(&arg) = args.next() {
        let mut value = |name: &str| {
            args.next()
                .map(|value| value.to_string())
                .ok_or_else(|| usage(&format!("{name} precisa de um valor")))
        };
        let number = |name: &str, text: String| {
            text.parse::<u32>()
                .ok()
                .filter(|&n| n > 0)
                .ok_or_else(|| usage(&format!("{name} precisa de um número positivo")))
        };
        match arg {
            "--out" => root = Some(PathBuf::from(value(arg)?)),
            "--memcard" => memcard = Some(PathBuf::from(value(arg)?)),
            "--frames" => frames = Some(number(arg, value(arg)?)?),
            "--rounds" => rounds = Some(number(arg, value(arg)?)?),
            "--press" => presses.push(value(arg)?),
            "--source" => engine = Engine::Source(PathBuf::from(value(arg)?)),
            "--kit" => engine = Engine::Kit(PathBuf::from(value(arg)?)),
            "--quick" | "--no-explore" => explore = false,
            "--json" => *json = true,
            _ if arg.starts_with("--") => return Err(usage(&format!("opção desconhecida {arg}"))),
            _ if iso.is_none() => iso = Some(PathBuf::from(arg)),
            _ => return Err(usage(&format!("argumento a mais: {arg}"))),
        }
    }
    let iso = iso.ok_or_else(|| usage("prep gt4 <iso>"))?;
    let root = root.ok_or_else(|| usage("sem $HOME, passe --out"))?;
    let mut config = Config::new(iso, root, engine);
    config.memcard = memcard;
    config.frames = frames.unwrap_or(config.frames);
    config.rounds = rounds.unwrap_or(config.rounds);
    config.presses = presses;
    config.explore = explore;
    Ok(config)
}

/// `decile`: last tenth of the build shown, so as not to print every file.
fn print_event(event: &Event, decile: &mut Option<(String, u32)>) {
    match event {
        Event::Step { step } => {
            println!(
                "== [{}/{}] {}",
                step.number(),
                Step::ALL.len(),
                step.label()
            )
        }
        Event::Info { message } => println!("{message}"),
        Event::Warning { message } => println!("aviso: {message}"),
        Event::Compile {
            target,
            done,
            total,
        } => {
            let current = Some((target.clone(), done * 10 / total.max(&1)));
            if *done > 0 && *decile != current {
                *decile = current;
                println!("{target}: {done}/{total}");
            }
        }
        Event::RoundStart {
            round,
            rounds,
            frames,
        } => {
            println!("rodada {round}/{rounds}: {frames} quadros...")
        }
        Event::RoundEnd {
            round,
            reason,
            frames,
            added,
            vu_programs,
        } => {
            let frames = frames.map_or(String::new(), |n| format!(" após {n} quadros"));
            println!(
                "rodada {round}: {reason}{frames}; {added} funções novas, {vu_programs} microprogramas da VU1"
            );
        }
        Event::Done {
            runner,
            elf,
            disc,
            memcard,
        } => {
            println!("\nPronto. Para jogar:");
            println!(
                "  {} {} --disc {} --memcard {} --window",
                shell(runner),
                shell(elf),
                shell(disc),
                shell(memcard)
            );
        }
        Event::Error { message } => eprintln!("prep: {message}"),
    }
}

/// Single quotes for pasting into the terminal.
fn shell(path: &Path) -> String {
    let text = path.to_string_lossy();
    if text
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._-+".contains(c))
    {
        text.into_owned()
    } else {
        format!("'{}'", text.replace('\'', "'\\''"))
    }
}
