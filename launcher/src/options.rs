//! The game's own options file, `options.txt` in the GT4 folder: one `name value` per line, written by `gt4-run`'s
//! in-game menu (`--options`). The launcher sets the lines that must be chosen before the game starts, such as
//! `arcadecourses 1` (#231), `skipintro 1` (#277), `cardata 1` (#419), `racelaps 3` (#420), `classics1979 1` (#423) and `vibration 0` (#415), and
//! keeps every other line as it is. While the game runs the file is the game's: it writes the whole file on each change
//! in its menu, so the launcher does not write it then.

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

/// The lap multiplier of GT Mode's races (#420): `racelaps 2` to `racelaps 10`, 1 when the line is missing.
const RACE_LAPS: &str = "racelaps";
pub const MAX_RACE_LAPS: u32 = 10;

/// Shorter 1,000 Miles! and Formula GT (#420): `shortseries 1`, off when the line is missing.
const SHORT_SERIES: &str = "shortseries";

/// Up to 99 laps in Arcade (#420): `arcadelaps 1`, off when the line is missing.
const ARCADE_LAPS: &str = "arcadelaps";

/// Classic events up to 1979 (#423): `classics1979 1`, off when the line is missing.
const CLASSICS_1979: &str = "classics1979";

/// Any car in a single race already won (#423): `wonanycar 1`, off when the line is missing.
const WON_ANY_CAR: &str = "wonanycar";

/// The Garage button on an event's page (#426): `eventgarage 1`, off when the line is missing.
const EVENT_GARAGE: &str = "eventgarage";

/// The mark on the cars already owned in the used car lots and the dealers (#436): `ownedcars 1`, off when the line is missing.
const OWNED_CARS: &str = "ownedcars";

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

/// The lap multiplier in the file in `root`, 1 to 10 as the game reads it; a missing file has 1.
pub fn race_laps(root: &Path) -> u32 {
    value(&read(root), RACE_LAPS)
        .and_then(|laps| laps.parse().ok())
        .unwrap_or(1)
        .clamp(1, MAX_RACE_LAPS)
}

/// Sets the lap multiplier in the file in `root`.
pub fn set_race_laps(root: &Path, laps: u32) -> io::Result<()> {
    let laps = (laps != 1).then(|| laps.to_string());
    write_line(root, RACE_LAPS, laps.as_deref())
}

/// Whether the file in `root` has the shorter championships on; a missing file has them off.
pub fn short_series(root: &Path) -> bool {
    read_flag(root, SHORT_SERIES, false)
}

/// Turns the shorter championships on or off in the file in `root`.
pub fn set_short_series(root: &Path, on: bool) -> io::Result<()> {
    write_flag(root, SHORT_SERIES, on, false)
}

/// Whether the file in `root` has Arcade's 99 laps on; a missing file has them off.
pub fn arcade_laps(root: &Path) -> bool {
    read_flag(root, ARCADE_LAPS, false)
}

/// Turns Arcade's 99 laps on or off in the file in `root`.
pub fn set_arcade_laps(root: &Path, on: bool) -> io::Result<()> {
    write_flag(root, ARCADE_LAPS, on, false)
}

/// Whether the file in `root` has the classic events up to 1979 on; a missing file has them off.
pub fn classics_1979(root: &Path) -> bool {
    read_flag(root, CLASSICS_1979, false)
}

/// Turns the classic events up to 1979 on or off in the file in `root`.
pub fn set_classics_1979(root: &Path, on: bool) -> io::Result<()> {
    write_flag(root, CLASSICS_1979, on, false)
}

/// Whether the file in `root` lets any car in a race already won; a missing file does not.
pub fn won_any_car(root: &Path) -> bool {
    read_flag(root, WON_ANY_CAR, false)
}

/// Turns any car in a race already won on or off in the file in `root`.
pub fn set_won_any_car(root: &Path, on: bool) -> io::Result<()> {
    write_flag(root, WON_ANY_CAR, on, false)
}

/// Whether the file in `root` has the Garage button on an event's page; a missing file does not.
pub fn event_garage(root: &Path) -> bool {
    read_flag(root, EVENT_GARAGE, false)
}

/// Turns the Garage button on an event's page on or off in the file in `root`.
pub fn set_event_garage(root: &Path, on: bool) -> io::Result<()> {
    write_flag(root, EVENT_GARAGE, on, false)
}

/// Whether the file in `root` marks the cars already owned in the shops; a missing file does not.
pub fn owned_cars(root: &Path) -> bool {
    read_flag(root, OWNED_CARS, false)
}

/// Turns the mark on the cars already owned on or off in the file in `root`.
pub fn set_owned_cars(root: &Path, on: bool) -> io::Result<()> {
    write_flag(root, OWNED_CARS, on, false)
}

/// Whether the file in `root` lets the controllers vibrate; a missing file does.
pub fn vibration(root: &Path) -> bool {
    read_flag(root, VIBRATION, true)
}

/// Turns the controllers' vibration on or off in the file in `root`.
pub fn set_vibration(root: &Path, on: bool) -> io::Result<()> {
    write_flag(root, VIBRATION, on, true)
}

/// The file in `root`, empty when it is missing.
fn read(root: &Path) -> String {
    fs::read_to_string(root.join(FILE)).unwrap_or_default()
}

/// The flag `name` in the file in `root`; `default` when the file or the line is missing.
fn read_flag(root: &Path, name: &str, default: bool) -> bool {
    flag(&read(root), name, default)
}

/// Sets the flag `name` in the file in `root`.
fn write_flag(root: &Path, name: &str, on: bool, default: bool) -> io::Result<()> {
    write_line(root, name, flag_value(on, default))
}

/// Sets the line `name` in the file in `root`, written beside it and renamed; `None` leaves it out.
fn write_line(root: &Path, name: &str, value: Option<&str>) -> io::Result<()> {
    let path = root.join(FILE);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error),
    };
    fs::create_dir_all(root)?;
    let partial = root.join(format!("{FILE}.partial"));
    fs::write(&partial, with_line(&text, name, value))?;
    fs::rename(partial, path)
}

/// The value of `name` read as the game reads it: the text before a `#`, a name and a value. The last line with the name
/// wins.
fn value<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split('#').next().unwrap_or("").split_whitespace();
            (fields.next() == Some(name))
                .then(|| fields.next())
                .flatten()
        })
        .next_back()
}

/// The value of `name` as a flag: a number other than 0 is on; without a line it is `default`.
fn flag(text: &str, name: &str, default: bool) -> bool {
    value(text, name).map_or(default, |value| value.parse::<i64>().is_ok_and(|n| n != 0))
}

/// What a flag's line says; none when it is the `default`.
fn flag_value(on: bool, default: bool) -> Option<&'static str> {
    (on != default).then_some(if on { "1" } else { "0" })
}

/// `text` without its `name` lines, and with `name value` at the end when there is a value.
fn with_line(text: &str, name: &str, value: Option<&str>) -> String {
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
    if let Some(value) = value {
        out.push_str(&format!("{name} {value}\n"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_flag(text: &str, name: &str, on: bool, default: bool) -> String {
        with_line(text, name, flag_value(on, default))
    }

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
        assert_eq!(race_laps(&root), 1);
        set_race_laps(&root, 3).unwrap();
        set_short_series(&root, true).unwrap();
        set_arcade_laps(&root, true).unwrap();
        set_classics_1979(&root, true).unwrap();
        set_won_any_car(&root, true).unwrap();
        set_event_garage(&root, true).unwrap();
        set_owned_cars(&root, true).unwrap();
        assert!(race_laps(&root) == 3 && short_series(&root) && arcade_laps(&root));
        assert!(classics_1979(&root) && won_any_car(&root));
        assert!(event_garage(&root) && owned_cars(&root));
        set_classics_1979(&root, false).unwrap();
        set_won_any_car(&root, false).unwrap();
        set_event_garage(&root, false).unwrap();
        set_owned_cars(&root, false).unwrap();
        set_race_laps(&root, 1).unwrap();
        set_short_series(&root, false).unwrap();
        set_arcade_laps(&root, false).unwrap();
        assert_eq!(
            fs::read_to_string(root.join(FILE)).unwrap(),
            format!("{GAME}skipintro 1\n")
        );
        // Out of range, as the game reads it.
        fs::write(root.join(FILE), format!("{GAME}skipintro 1\nracelaps 40\n")).unwrap();
        assert_eq!(race_laps(&root), MAX_RACE_LAPS);
        set_race_laps(&root, 1).unwrap();
        set_vibration(&root, false).unwrap();
        assert!(!vibration(&root) && skip_intro(&root));
        set_vibration(&root, true).unwrap();
        assert!(vibration(&root) && skip_intro(&root));
        fs::remove_dir_all(&root).unwrap();
    }
}
