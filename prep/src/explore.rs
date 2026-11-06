//! Parts of the exploration loop that run nothing: the button script, the
//! adding of the missing functions to `entries.txt` and reading the game's log.

use std::collections::BTreeSet;

/// Default script: start at frame 300 and X every 300 frames after that.
/// With a memory card that already has a GT4 save, this takes the game from Arcade to a
/// race at the Nürburgring in about 6,000 frames.
pub fn default_presses(frames: u32) -> Vec<String> {
    let mut presses = vec!["300:start".to_string()];
    presses.extend((600..frames).step_by(300).map(|f| format!("{f}:cross")));
    presses
}

/// Frames of the round that writes the save: it ends around frame 2,250 and
/// the runtime writes the card about 50 frames later.
pub const SAVE_FRAMES: u32 = 3000;

/// Script that creates the GT4 save on an empty memory card (a file that does not
/// exist yet). The buttons come 100 to 150 frames after each screen
/// appears, and the order matters: an extra X on the keyboard types a letter, and on
/// the format screen the cursor starts on Cancel.
pub fn save_presses() -> Vec<String> {
    [
        // Sony logo; with an empty card it skips nothing, but it is the same start as the
        // default script.
        "300:start",
        // "No GT4 game data found ... create game data?": OK.
        "600:cross",
        // Name keyboard, with the cursor on Enter: left goes to the L,
        // X types "L", right goes back to Enter, X confirms.
        "900:left",
        "1000:cross",
        "1100:right",
        "1200:cross",
        // "Do you want to proceed with this name?": OK.
        "1350:cross",
        // "Game data will now be created.": OK.
        "1500:cross",
        // "... will now be created on the memory card in slot 1 ...": OK.
        "1650:cross",
        // "The memory card is currently unformatted. Format?": from Cancel
        // to OK and confirms. Formats, writes and shows "Save successful".
        "1800:right",
        "1900:cross",
    ]
    .map(String::from)
    .to_vec()
}

/// What the exploration loop does after a round.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// Translates the new functions and runs again.
    Translate,
    /// The round wrote the save: the next one explores with it.
    Explore,
    /// Nothing new: the exploration is over.
    Stop,
    /// The save round neither wrote the save nor found new functions.
    NoSave,
}

/// `saving`: the round used the save script; `saved`: the card came out with a save.
pub fn after_round(saving: bool, saved: bool, added: usize) -> Next {
    match (saving, saved, added) {
        (_, _, 1..) => Next::Translate,
        (true, true, 0) => Next::Explore,
        (true, false, 0) => Next::NoSave,
        (false, _, 0) => Next::Stop,
    }
}

/// Addresses from an entries or misses file: one hexadecimal per
/// word, `#` comments to the end of the line. Invalid words are ignored.
pub fn parse_addresses(text: &str) -> BTreeSet<u32> {
    text.lines()
        .map(|line| line.split('#').next().unwrap_or(""))
        .flat_map(str::split_whitespace)
        .filter_map(|word| {
            let word = word.trim_start_matches("0x").trim_start_matches("0X");
            u32::from_str_radix(word, 16).ok()
        })
        .collect()
}

/// Addresses in `misses` that are not yet in `entries`, in order.
pub fn new_entries(entries: &str, misses: &str) -> Vec<u32> {
    let known = parse_addresses(entries);
    parse_addresses(misses)
        .into_iter()
        .filter(|address| !known.contains(address))
        .collect()
}

/// Text to append to `entries.txt` to add `added`. Starts on a new
/// line if the file does not end with one.
pub fn append_text(entries: &str, added: &[u32]) -> String {
    let mut text = String::new();
    if !entries.is_empty() && !entries.ends_with('\n') {
        text.push('\n');
    }
    for address in added {
        text.push_str(&format!("{address:x}\n"));
    }
    text
}

/// How a round ended, read from the `gt4-run` log.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    /// First reason for stopping: "frame limit reached", "missing code at ...".
    pub reason: Option<String>,
    /// Frames the game ran, from the `[ee] stopped after N frames` line.
    pub frames: Option<u64>,
}

pub fn outcome(log: &str) -> Outcome {
    let mut result = Outcome::default();
    for line in log.lines() {
        if let Some(reason) = line.strip_prefix("[ee] halted: ") {
            result
                .reason
                .get_or_insert_with(|| reason.trim().to_string());
        } else if let Some(rest) = line.strip_prefix("[ee] stopped after ") {
            result.frames = rest.split_whitespace().next().and_then(|n| n.parse().ok());
            if let Some((_, reason)) = rest.split_once(": ") {
                result
                    .reason
                    .get_or_insert_with(|| reason.trim().to_string());
            }
        }
    }
    result
}

/// Progress of a Ninja status line: `[12/345] Building CXX ...`.
pub fn ninja_progress(line: &str) -> Option<(u32, u32)> {
    let inner = line.strip_prefix('[')?;
    let (status, _) = inner.split_once(']')?;
    let (done, total) = status.split_once('/')?;
    Some((done.trim().parse().ok()?, total.trim().parse().ok()?))
}

/// Whether the memory card has a game save: PS2 save folders carry the
/// disc code in their name (`BASCUS-97328GAMEDATA`).
pub fn card_has_save(card: &[u8], serial: &str) -> bool {
    let serial = serial.as_bytes();
    !serial.is_empty() && card.windows(serial.len()).any(|window| window == serial)
}
