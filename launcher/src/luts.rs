//! The colour LUTs (#246): the `.cube` files in `luts/` of the GT4 folder, which the game's window
//! shows the picture through (`gt4-run --luts`, `--lut`, `--lut-amount`): the launcher's own looks
//! (`looks.rs`, #251) and the player's files, which the launcher lists and never writes. A file is checked by its header only
//! (a 3D LUT with a size the game takes); the game reads the whole table when it opens and leaves a
//! file that does not read off, saying so in its log.

use std::fs;
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};

use prep::i18n::t;
use prep::tr;

/// The folder, in the GT4 folder.
pub const DIR: &str = "luts";

/// The lattice sizes the game takes (`kColorLutMinSize`, `kColorLutMaxSize` in the runtime).
const MIN_SIZE: u32 = 2;
const MAX_SIZE: u32 = 129;

/// One `.cube` file of the folder, by its file name, with what makes it unusable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lut {
    pub file: String,
    pub problem: Option<String>,
}

impl Lut {
    /// The name shown: the file name without `.cube`.
    pub fn name(&self) -> &str {
        name(&self.file)
    }
}

/// `file` without its `.cube` extension.
pub fn name(file: &str) -> &str {
    match file.rsplit_once('.') {
        Some((stem, ext)) if ext.eq_ignore_ascii_case("cube") && !stem.is_empty() => stem,
        _ => file,
    }
}

pub fn dir(root: &Path) -> PathBuf {
    root.join(DIR)
}

/// The `.cube` files in `root`'s folder, sorted by name; none when it does not exist.
pub fn list(root: &Path) -> Vec<Lut> {
    let Ok(entries) = fs::read_dir(dir(root)) else {
        return Vec::new();
    };
    let mut out: Vec<Lut> = entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter_map(|entry| {
            let file = entry.file_name().to_str()?.to_string();
            let is_cube = file
                .rsplit_once('.')
                .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("cube"));
            is_cube.then(|| {
                let problem = fs::File::open(entry.path())
                    .and_then(|f| header_problem(BufReader::new(f)))
                    .unwrap_or_else(|e| Some(e.to_string()));
                Lut { file, problem }
            })
        })
        .collect();
    out.sort_by(|a, b| a.file.cmp(&b.file));
    out
}

/// Creates the folder if needed and opens it in the Finder.
pub fn open_folder(root: &Path) -> Result<(), String> {
    let dir = dir(root);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::process::Command::new("open")
        .arg(&dir)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// What the header says against using the file, read up to the first line of the table: a 1D
/// LUT, no size, or a size the game does not take. `None` when the header is fine.
fn header_problem(reader: impl BufRead) -> io::Result<Option<String>> {
    for line in reader.lines() {
        let line = line?;
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut fields = line.split_whitespace();
        let key = fields.next().unwrap_or("");
        if !key.starts_with(|c: char| c.is_ascii_alphabetic()) {
            // The table starts: no LUT_3D_SIZE came before it.
            break;
        }
        match key {
            "LUT_1D_SIZE" | "LUT_1D_INPUT_RANGE" => {
                return Ok(Some(
                    t(
                        "LUT 1D: só LUTs 3D mudam as cores",
                        "1D LUT: only 3D LUTs grade the colours",
                    )
                    .into(),
                ));
            }
            "LUT_3D_SIZE" => {
                return Ok(match fields.next().and_then(|n| n.parse::<u32>().ok()) {
                    Some(n) if (MIN_SIZE..=MAX_SIZE).contains(&n) => None,
                    Some(n) => Some(tr!(
                        "tamanho {} fora de {} a {}",
                        "size {} outside {} to {}",
                        n,
                        MIN_SIZE,
                        MAX_SIZE
                    )),
                    None => Some(t("LUT_3D_SIZE ilegível", "unreadable LUT_3D_SIZE").into()),
                });
            }
            _ => {}
        }
    }
    Ok(Some(t("sem LUT_3D_SIZE", "no LUT_3D_SIZE").into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn problem(text: &str) -> Option<String> {
        header_problem(text.as_bytes()).unwrap()
    }

    #[test]
    fn reads_the_header() {
        assert_eq!(
            problem("TITLE \"Warm\"\n# a comment\nLUT_3D_SIZE 33\n0 0 0\n"),
            None
        );
        assert_eq!(
            problem("DOMAIN_MIN 0 0 0\nDOMAIN_MAX 1 1 1\nLUT_3D_SIZE 65\n"),
            None
        );
        assert!(problem("LUT_1D_SIZE 1024\n0 0 0\n").is_some());
        assert!(problem("TITLE \"x\"\n0 0 0\nLUT_3D_SIZE 33\n").is_some());
        assert!(problem("LUT_3D_SIZE 256\n").is_some());
        assert!(problem("LUT_3D_SIZE x\n").is_some());
        assert!(problem("").is_some());
    }

    #[test]
    fn names_drop_the_extension() {
        assert_eq!(name("Kodak 2383.cube"), "Kodak 2383");
        assert_eq!(name("warm.CUBE"), "warm");
        assert_eq!(name("notes.txt"), "notes.txt");
        assert_eq!(name(".cube"), ".cube");
    }

    #[test]
    fn lists_the_folder() {
        let root = std::env::temp_dir().join(format!("gt4-luts-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        assert!(list(&root).is_empty());
        fs::create_dir_all(dir(&root)).unwrap();
        fs::write(dir(&root).join("b.cube"), "LUT_3D_SIZE 17\n").unwrap();
        fs::write(dir(&root).join("a.CUBE"), "LUT_1D_SIZE 17\n").unwrap();
        fs::write(dir(&root).join("c.txt"), "LUT_3D_SIZE 17\n").unwrap();
        let luts = list(&root);
        assert_eq!(luts.len(), 2);
        assert_eq!(luts[0].file, "a.CUBE");
        assert!(luts[0].problem.is_some());
        assert_eq!(luts[1].file, "b.cube");
        assert_eq!(luts[1].problem, None);
        fs::remove_dir_all(&root).unwrap();
    }
}
