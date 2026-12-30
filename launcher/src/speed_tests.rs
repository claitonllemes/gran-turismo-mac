//! The speed over the Power & Speed tests: reads `speed-tests.txt`, in the GT4 folder. The game is its only writer; its
//! format is in `gt4/speed_tests.hpp`. A line that does not read is passed over.

use std::collections::HashMap;
use std::path::Path;

/// The file's name.
pub const FILE: &str = "speed-tests.txt";

/// A run as the save's ranking knows it: the test, the car's id and the result's own 32 bits.
pub type Key = (usize, u32, u32);

/// The km/h of each run, one each tenth of a second from the green light.
pub type Runs = HashMap<Key, Vec<f32>>;

/// The recorded runs; none without a file, which is how every player starts.
pub fn read(root: &Path) -> Runs {
    match std::fs::read(root.join(FILE)) {
        Ok(bytes) => parse(&String::from_utf8_lossy(&bytes)),
        Err(error) => {
            if error.kind() != std::io::ErrorKind::NotFound {
                log::warn!("cannot read {FILE}: {error}");
            }
            Runs::new()
        }
    }
}

fn parse(text: &str) -> Runs {
    let run = |line: &str| {
        let mut words = line.strip_prefix("run ")?.split_whitespace();
        let test = words.next()?.parse().ok()?;
        let mut hex = || u32::from_str_radix(words.next()?, 16).ok();
        let key = (test, hex()?, hex()?);
        let speeds = words.map(|speed| speed.parse::<u16>().map(|speed| speed as f32 / 10.));
        Some((key, speeds.collect::<Result<_, _>>().ok()?))
    };
    text.lines().filter_map(run).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_games_lines_are_read_and_the_others_passed_over() {
        let text =
            "gt4-speed-tests 1\n# a word\nrun 2 128 42f66ffb 0 105 4435\nrun 0 9\nrun 0 9 2 x\n";
        let runs = parse(text);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[&(2, 0x128, 0x42f6_6ffb)], [0., 10.5, 443.5]);
    }
}
