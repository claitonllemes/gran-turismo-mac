use std::path::Path;
use std::process::ExitCode;

use prep::cnf::SystemCnf;
use prep::core_gt4::Core;
use prep::iso::Image;
use prep::{Error, pattern};

const USAGE: &str = "\
uso: prep <comando> ...

  info <iso>                          camadas do disco, programa BOOT2 e região
  list <iso>                          arquivos: camada, setor, tamanho, caminho
  extract <iso> <pasta> [arquivos...] [--limit MiB]
                                      copia arquivos do disco (aceita * e ?); sem
                                      nomes, copia tudo até --limit (padrão 64)
  core <CORE.GT4 | iso> <core.elf>    descompacta o CORE.GT4 e gera o ELF";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["info", iso] => info(iso),
        ["list", iso] => list(iso),
        ["extract", iso, destination, rest @ ..] => extract(iso, destination, rest),
        ["core", source, output] => core(source, output),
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
