//! What was earned (#376): reads `achievements.txt`, in the GT4 folder. The game is its only writer and the only one
//! that decides anything; the launcher shows what the file says (#378). Its format is in
//! `gt4/achievements/README.md`.
//!
//! The reader takes every line that reads and passes over the rest, as the game does with a damaged file, so one bad
//! line never hides the others. What it does not know (ids, words, kinds of line) may come from a newer build.

use std::collections::HashMap;
use std::path::Path;

use crate::achievements::{Achievement, Level};

/// The file's name.
pub const FILE: &str = "achievements.txt";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Date {
    pub year: u32,
    pub month: u32,
    pub day: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Earned {
    pub date: Date,
    /// It came from the launcher's save editor and was not done in the game yet.
    pub editor: bool,
}

/// The file's content; empty without a file, which is how every player starts.
#[derive(Debug, Default)]
pub struct List {
    earned: HashMap<String, Earned>,
    progress: HashMap<String, u32>,
}

impl List {
    pub fn read(root: &Path) -> List {
        match std::fs::read(root.join(FILE)) {
            Ok(bytes) => List::parse(&String::from_utf8_lossy(&bytes)),
            Err(error) => {
                if error.kind() != std::io::ErrorKind::NotFound {
                    log::warn!("cannot read {FILE}: {error}");
                }
                List::default()
            }
        }
    }

    fn parse(text: &str) -> List {
        let mut list = List::default();
        for line in text.lines() {
            let mut words = line.split_whitespace();
            match (words.next(), words.next(), words.next()) {
                (Some("earned"), Some(id), Some(day)) => {
                    let Some(date) = date(day) else { continue };
                    let earned = Earned {
                        date,
                        editor: words.any(|word| word == "editor"),
                    };
                    // The game keeps the first of two lines too.
                    list.earned.entry(id.into()).or_insert(earned);
                }
                (Some("progress"), Some(id), Some(count)) => {
                    if let Ok(count) = count.parse() {
                        list.progress.insert(id.into(), count);
                    }
                }
                _ => {}
            }
        }
        list
    }

    pub fn earned(&self, achievement: &Achievement) -> Option<Earned> {
        self.earned.get(achievement.id).copied()
    }

    /// How far an achievement not earned yet is and how far it goes; `None` when it has no progress to show.
    pub fn progress(&self, achievement: &Achievement) -> Option<(u32, u32)> {
        let target = achievement.target.filter(|&target| target > 1)?;
        if self.earned.contains_key(achievement.id) {
            return None;
        }
        let count = self.progress.get(achievement.id).copied().unwrap_or(0);
        Some((count.min(target), target))
    }

    /// How many of `achievements` are earned.
    pub fn count<'a>(&self, achievements: impl IntoIterator<Item = &'a Achievement>) -> usize {
        achievements
            .into_iter()
            .filter(|a| self.earned.contains_key(a.id))
            .count()
    }

    /// How many of `achievements` are earned at each level that has any, from bronze up.
    pub fn levels<'a>(
        &self,
        achievements: impl IntoIterator<Item = &'a Achievement> + Clone,
    ) -> Vec<(Level, usize)> {
        Level::ALL
            .into_iter()
            .map(|level| {
                let of = achievements
                    .clone()
                    .into_iter()
                    .filter(|a| a.level == level);
                (level, self.count(of))
            })
            .filter(|(_, count)| *count > 0)
            .collect()
    }
}

/// `2026-12-23`.
fn date(text: &str) -> Option<Date> {
    let mut parts = text.split('-').map(|part| part.parse().ok());
    let date = Date {
        year: parts.next()??,
        month: parts.next()??,
        day: parts.next()??,
    };
    let good =
        parts.next().is_none() && (1..=12).contains(&date.month) && (1..=31).contains(&date.day);
    good.then_some(date)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::achievements::CATALOGUE;

    fn get(id: &str) -> &'static Achievement {
        CATALOGUE.achievements.iter().find(|a| a.id == id).unwrap()
    }

    const PART: &str = "gt4-achievements 1
# Written by the game
earned first-keys 2026-12-23 shown
earned gold-license 2026-12-24 new editor
earned mission-accomplished 2027-01-02 shown later-word editor
earned from-a-newer-build 2027-01-02 shown
progress timeline 3
progress the-long-road 1234
progress french-style 99
streak timeline 4
end
";

    #[test]
    fn reads_what_the_game_wrote() {
        let list = List::parse(PART);
        let keys = list.earned(get("first-keys")).unwrap();
        let date = Date {
            year: 2026,
            month: 12,
            day: 23,
        };
        assert_eq!(
            keys,
            Earned {
                date,
                editor: false
            }
        );
        assert!(list.earned(get("gold-license")).unwrap().editor);
        assert!(list.earned(get("mission-accomplished")).unwrap().editor);
        assert_eq!(list.earned(get("timeline")), None);
        assert_eq!(list.progress(get("timeline")), Some((3, 5)));
        assert_eq!(list.progress(get("the-long-road")), Some((1234, 5000)));
        // Never past the end, 0 without a line, and none for a fact, a target of 1 or one already earned.
        assert_eq!(list.progress(get("french-style")), Some((5, 5)));
        assert_eq!(list.progress(get("legendary")), Some((0, 100)));
        for id in ["raw-power", "world-champion", "gold-license"] {
            assert_eq!(list.progress(get(id)), None, "{id}");
        }
    }

    /// An id of a newer build and the second phase never count.
    #[test]
    fn counts_only_the_list_the_player_sees() {
        let list = List::parse(&format!("{PART}earned last-to-first 2027-01-02 shown\n"));
        assert_eq!(list.count(CATALOGUE.released()), 3);
        let levels = [(Level::Bronze, 1), (Level::Gold, 1), (Level::Legendary, 1)];
        assert_eq!(
            list.levels(CATALOGUE.released().collect::<Vec<_>>()),
            levels
        );
    }

    #[test]
    fn a_bad_line_does_not_hide_the_others() {
        let list = List::parse(
            "earned\nearned first-keys yesterday shown\nearned first-keys 2026-13-01 shown\n\
             progress timeline many\nprogress timeline\nearned raw-power 2026-12-23",
        );
        assert_eq!(list.earned(get("first-keys")), None);
        assert_eq!(list.progress(get("timeline")), Some((0, 5)));
        assert!(list.earned(get("raw-power")).is_some());
    }

    /// The page reads the file each time it opens: what a session of the game wrote is there.
    #[test]
    fn reading_again_brings_what_a_session_added() {
        let root = std::env::temp_dir().join(format!("gt4-earned-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let _ = std::fs::remove_file(root.join(FILE));
        assert_eq!(List::read(&root).count(CATALOGUE.released()), 0);
        let write = |text: &str| std::fs::write(root.join(FILE), text).unwrap();
        write("gt4-achievements 1\nearned gold-license 2026-12-23 new editor\nend\n");
        assert!(
            List::read(&root)
                .earned(get("gold-license"))
                .unwrap()
                .editor
        );
        write("gt4-achievements 1\nearned gold-license 2026-12-23 shown\nend\n");
        let after = List::read(&root);
        assert!(!after.earned(get("gold-license")).unwrap().editor);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
