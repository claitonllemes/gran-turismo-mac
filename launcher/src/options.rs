//! The game's own options file, `options.txt` in the GT4 folder: one `name value` per line, written by `gt4-run`'s
//! in-game menu (`--options`). The launcher sets the lines that must be chosen before the game starts, such as
//! `arcadecourses 1` (#231), `skipintro 1` (#277), `cardata 1` (#419) and `vibration 0` (#415), and keeps every other line as it is. While the game runs the file is the game's: it
//! writes the whole file on each change in its menu, so the launcher does not write it then.

use std::fs;
use std::io;
use std::path::Path;

pub const FILE: &str = "options.txt";

/// Every course in Arcade (#231): `arcadecourses 1`, off when the line is missing.
const ARCADE_COURSES: &str = "arcadecourses";

/// Skip the intro (#277): `skipintro 1`, off when the line is missing.
const SKIP_INTRO: &str = "skipintro";

/// Real car data (#419): `cardata 1`, off when the line is missing.
const CAR_DATA: &str = "cardata";

/// The controllers' vibration (#415): `vibration 0` when off, on when the line is missing.
const VIBRATION: &str = "vibration";

/// Whether the file in `root` has Every course in Arcade on; a missing file has it off.
pub fn arcade_courses(root: &Path) -> bool {
    read_flag(root, ARCADE_COURSES, false)
}

/// Turns Every course in Arcade on or off in the file in `root`.
pub fn set_arcade_courses(root: &Path, on: bool) -> io::Result<()> {
    write_flag(root, ARCADE_COURSES, on, false)
}

/// Whether the file in `root` has Skip the intro on; a missing file has it off.
pub fn skip_intro(root: &Path) -> bool {
    read_flag(root, SKIP_INTRO, false)
}

/// Turns Skip the intro on or off in the file in `root`.
pub fn set_skip_intro(root: &Path, on: bool) -> io::Result<()> {
    write_flag(root, SKIP_INTRO, on, false)
}

/// Whether the file in `root` has Real car data on; a missing file has it off.
pub fn car_data(root: &Path) -> bool {
    read_flag(root, CAR_DATA, false)
}

/// Turns Real car data on or off in the file in `root`.
pub fn set_car_data(root: &Path, on: bool) -> io::Result<()> {
    write_flag(root, CAR_DATA, on, false)
}

/// Whether the file in `root` lets the controllers vibrate; a missing file does.
pub fn vibration(root: &Path) -> bool {
    read_flag(root, VIBRATION, true)
}

/// Turns the controllers' vibration on or off in the file in `root`.
pub fn set_vibration(root: &Path, on: bool) -> io::Result<()> {
    write_flag(root, VIBRATION, on, true)
}

/// The flag `name` in the file in `root`; `default` when the file or the line is missing.
fn read_flag(root: &Path, name: &str, default: bool) -> bool {
    flag(
        &fs::read_to_string(root.join(FILE)).unwrap_or_default(),
        name,
        default,
    )
}

/// Sets the flag `name` in the file in `root`, written beside it and renamed.
fn write_flag(root: &Path, name: &str, on: bool, default: bool) -> io::Result<()> {
    let path = root.join(FILE);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error),
    };
    fs::create_dir_all(root)?;
    let partial = root.join(format!("{FILE}.partial"));
    fs::write(&partial, with_flag(&text, name, on, default))?;
    fs::rename(partial, path)
}

/// The value of `name` read as the game reads it: the text before a `#`, a name and a value, and a number other than 0
/// is on. The last line with the name wins; without one it is `default`.
fn flag(text: &str, name: &str, default: bool) -> bool {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split('#').next().unwrap_or("").split_whitespace();
            (fields.next() == Some(name))
                .then(|| fields.next())
                .flatten()
        })
        .next_back()
        .map_or(default, |value| value.parse::<i64>().is_ok_and(|n| n != 0))
}

/// `text` without its `name` lines, and with `name 1` or `name 0` at the end when `on` is not the `default`.
fn with_flag(text: &str, name: &str, on: bool, default: bool) -> String {
    let mut out: String = text
        .lines()
        .filter(|line| {
            line.split('#')
                .next()
                .unwrap_or("")
                .split_whitespace()
                .next()
                != Some(name)
        })
        .flat_map(|line| [line, "\n"])
        .collect();
    if on != default {
        out.push_str(name);
        out.push_str(if on { " 1\n" } else { " 0\n" });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const GAME: &str = "# Written by gt4-run's in-game menu\nvolume 80\nwind 50\n";

    #[test]
    fn reads_the_flag_as_the_game_does() {
        assert!(!flag("", ARCADE_COURSES, false));
        assert!(!flag(GAME, ARCADE_COURSES, false));
        assert!(flag("volume 80\narcadecourses 1\n", ARCADE_COURSES, false));
        assert!(!flag("arcadecourses 0\n", ARCADE_COURSES, false));
        assert!(!flag("# arcadecourses 1\n", ARCADE_COURSES, false));
        assert!(!flag("arcadecourses\n", ARCADE_COURSES, false));
        assert!(flag(
            "arcadecourses 0\narcadecourses 1\n",
            ARCADE_COURSES,
            false
        ));
    }

    #[test]
    fn setting_keeps_the_other_lines() {
        let on = with_flag(GAME, ARCADE_COURSES, true, false);
        assert_eq!(on, format!("{GAME}arcadecourses 1\n"));
        assert!(flag(&on, ARCADE_COURSES, false));
        assert_eq!(with_flag(&on, ARCADE_COURSES, true, false), on);
        assert_eq!(with_flag(&on, ARCADE_COURSES, false, false), GAME);
        assert_eq!(
            with_flag("", ARCADE_COURSES, true, false),
            "arcadecourses 1\n"
        );
        assert_eq!(with_flag("", ARCADE_COURSES, false, false), "");
    }

    #[test]
    fn a_flag_that_is_on_by_default_is_only_written_off() {
        assert!(flag("", VIBRATION, true));
        assert!(flag(GAME, VIBRATION, true));
        assert!(!flag("vibration 0\n", VIBRATION, true));
        assert!(flag("vibration 1\n", VIBRATION, true));
        assert!(flag("# vibration 0\n", VIBRATION, true));
        let off = with_flag(GAME, VIBRATION, false, true);
        assert_eq!(off, format!("{GAME}vibration 0\n"));
        assert_eq!(with_flag(&off, VIBRATION, false, true), off);
        assert_eq!(with_flag(&off, VIBRATION, true, true), GAME);
    }

    #[test]
    fn writes_the_file() {
        let root = std::env::temp_dir().join(format!("gt4-options-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        assert!(!arcade_courses(&root));
        set_arcade_courses(&root, true).unwrap();
        assert!(arcade_courses(&root));
        fs::write(root.join(FILE), format!("{GAME}arcadecourses 1\n")).unwrap();
        set_arcade_courses(&root, false).unwrap();
        assert_eq!(fs::read_to_string(root.join(FILE)).unwrap(), GAME);
        // The two flags are separate lines: one does not change the other.
        set_skip_intro(&root, true).unwrap();
        set_arcade_courses(&root, true).unwrap();
        assert!(skip_intro(&root) && arcade_courses(&root));
        set_arcade_courses(&root, false).unwrap();
        assert!(skip_intro(&root) && !arcade_courses(&root));
        assert_eq!(
            fs::read_to_string(root.join(FILE)).unwrap(),
            format!("{GAME}skipintro 1\n")
        );
        set_car_data(&root, true).unwrap();
        assert!(car_data(&root) && skip_intro(&root));
        set_car_data(&root, false).unwrap();
        assert!(!car_data(&root) && skip_intro(&root));
        set_vibration(&root, false).unwrap();
        assert!(!vibration(&root) && skip_intro(&root));
        set_vibration(&root, true).unwrap();
        assert!(vibration(&root) && skip_intro(&root));
        fs::remove_dir_all(&root).unwrap();
    }
}
