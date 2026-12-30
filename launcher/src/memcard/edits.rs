//! What the save editor changed, for the achievements' Editor tag (#376): `save-edits.txt` in the GT4 folder. The
//! launcher is its only writer; the game reads it (`gt4/achievements/edits.cpp`) and tells from the save's diary what
//! the player did in the game since. The format is in `gt4/achievements/README.md`.
//!
//! A line is about one save, known by its key (a new game draws one and keeps it), and holds what the save had before
//! the editor and what the editor put there. A result that the game changed after an edit is the player's own, so the
//! next edit starts from it.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::Path;

pub const FILE: &str = "save-edits.txt";

const INTRO: &str = "# What the launcher's save editor changed, for the achievements' Editor tag. The format is in gt4/achievements/README.md\n";

/// What one Save to Card changes, of what an achievement can depend on.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Changes {
    /// The save's key.
    pub career: u32,
    /// Race units whose best result changes: the unit, the old and the new. Lower is better, 15 is none.
    pub results: Vec<(usize, u32, u32)>,
    /// Days gone by, the old and the new.
    pub days: Option<(u32, u32)>,
    /// Cars the editor put in the garage: the id and the paint.
    pub cars: Vec<(u32, u32)>,
}

/// Adds `changes` to the file in `root`, written beside it and renamed.
pub fn record(root: &Path, changes: &Changes) -> io::Result<()> {
    if changes.results.is_empty() && changes.days.is_none() && changes.cars.is_empty() {
        return Ok(());
    }
    let path = root.join(FILE);
    let text = match fs::read(&path) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => INTRO.to_string(),
        Err(error) => return Err(error),
    };
    let partial = root.join(format!("{FILE}.partial"));
    fs::write(&partial, with(&text, changes))?;
    fs::rename(partial, path)
}

/// The race units whose first place in the save of `career` the save editor wrote.
pub fn first_places(root: &Path, career: u32) -> HashSet<usize> {
    let text = fs::read(root.join(FILE)).unwrap_or_default();
    places(&String::from_utf8_lossy(&text), career)
}

fn places(text: &str, career: u32) -> HashSet<usize> {
    let name = format!("result {career:08x} ");
    let unit = |line: &str| {
        let mut numbers = line.strip_prefix(&name)?.split_whitespace();
        let unit = numbers.next()?.parse().ok()?;
        (numbers.nth(1)? == "0").then_some(unit)
    };
    text.lines().filter_map(unit).collect()
}

/// `text` with `changes`; every other line stays as it is.
fn with(text: &str, changes: &Changes) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    for &(unit, old, new) in &changes.results {
        let name = format!("result {:08x} {unit}", changes.career);
        let was = first(&mut lines, &name, old);
        // Only a better result can earn something.
        if new < was {
            lines.push(format!("{name} {was} {new}"));
        }
    }
    if let Some((old, new)) = changes.days {
        let name = format!("days {:08x}", changes.career);
        let was = first(&mut lines, &name, old);
        if new != was {
            lines.push(format!("{name} {was} {new}"));
        }
    }
    for (id, paint) in &changes.cars {
        let line = format!("car {:08x} {id} {paint}", changes.career);
        if !lines.contains(&line) {
            lines.push(line);
        }
    }
    lines.join("\n") + "\n"
}

/// Takes out the line of `name` and says what the save had before the editor: the line's first number when the save
/// still has what the editor put there, else `old`, which came from the game.
fn first(lines: &mut Vec<String>, name: &str, old: u32) -> u32 {
    let mut was = old;
    lines.retain(|line| {
        let Some(rest) = line.strip_prefix(name).filter(|r| r.starts_with(' ')) else {
            return true;
        };
        let numbers: Vec<u32> = rest
            .split_whitespace()
            .filter_map(|n| n.parse().ok())
            .collect();
        if let [before, put] = numbers[..]
            && put == old
        {
            was = before;
        }
        false
    });
    was
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(unit: usize, old: u32, new: u32) -> Changes {
        Changes {
            career: 0xE004_51B0,
            results: vec![(unit, old, new)],
            ..Changes::default()
        }
    }

    #[test]
    fn keeps_what_the_save_had_before_the_editor() {
        // No medal, bronze from the editor, then gold from the editor.
        let text = with("", &result(590, 15, 11));
        assert_eq!(text, "result e00451b0 590 15 11\n");
        let text = with(&text, &result(590, 11, 9));
        assert_eq!(text, "result e00451b0 590 15 9\n");
        // Put back as it was: nothing comes from the editor.
        assert_eq!(with(&text, &result(590, 9, 15)), "\n");
        // Bronze from the editor, silver in the game, gold from the editor: the silver is the player's.
        let text = with("result e00451b0 590 15 11\n", &result(590, 10, 9));
        assert_eq!(text, "result e00451b0 590 10 9\n");
        // A worse medal gives nothing.
        assert_eq!(with("", &result(590, 9, 11)), "\n");
    }

    #[test]
    fn reads_the_first_places_the_editor_wrote() {
        let text =
            "# note\nresult e00451b0 20 15 0\nresult e00451b0 21 15 2\nresult 00000001 22 15 0\n";
        assert_eq!(places(text, 0xE004_51B0), [20].into());
    }

    #[test]
    fn touches_only_the_lines_of_the_same_save_and_unit() {
        let text =
            "# note\nresult 00000001 590 15 9\nresult e00451b0 5901 15 9\nlater e00451b0 1\n";
        let out = with(
            text,
            &Changes {
                days: Some((10, 400)),
                ..result(590, 15, 9)
            },
        );
        assert_eq!(
            out,
            format!("{text}result e00451b0 590 15 9\ndays e00451b0 10 400\n")
        );
    }

    #[test]
    fn a_car_has_one_line() {
        let changes = Changes {
            career: 0xE004_51B0,
            cars: vec![(296, 1), (954, 1)],
            ..Changes::default()
        };
        let text = with("", &changes);
        assert_eq!(text, "car e00451b0 296 1\ncar e00451b0 954 1\n");
        assert_eq!(with(&text, &changes), text);
    }

    #[test]
    fn a_file_is_made_only_when_something_changes() {
        let dir = std::env::temp_dir().join(format!("gt4-save-edits-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        record(&dir, &Changes::default()).unwrap();
        assert!(!dir.join(FILE).exists());
        record(&dir, &result(590, 15, 9)).unwrap();
        assert_eq!(
            fs::read_to_string(dir.join(FILE)).unwrap(),
            format!("{INTRO}result e00451b0 590 15 9\n")
        );
        assert!(!dir.join(format!("{FILE}.partial")).exists());
        fs::remove_dir_all(&dir).unwrap();
    }
}
