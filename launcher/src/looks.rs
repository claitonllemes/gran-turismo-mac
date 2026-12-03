//! The launcher's own colour looks (#251): 3D LUTs computed here from simple colour operations
//! (a contrast curve, white balance, saturation, tints split between shadows and highlights) and
//! written as `.cube` files into `luts/` (#246), where the game's menu and Video's Colour panel
//! list them with the player's own. They are the project's own work, under its licence; no
//! third-party LUT went into them. A look is written when its file is missing or holds an older
//! version of it; a file of the same name that the launcher did not write is never touched.

use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::path::Path;

/// Lattice points per axis: the usual size, fine enough for these smooth operations.
const SIZE: usize = 33;

/// Raised when any look's formula changes, so installed files are written again.
const VERSION: u32 = 1;

/// How the second line of every look starts; the version follows.
const MARK: &str = "# Gran Turismo 4 for Mac, built-in look v";

/// The second line of every look: says who wrote it and which version.
fn marker() -> String {
    format!(
        "{MARK}{VERSION}. The launcher writes this file again; copy it under another name to change it."
    )
}

type Rgb = [f32; 3];

pub struct Look {
    /// The file name in `luts/`; the name shown is this without `.cube`.
    pub file: &'static str,
    grade: fn(Rgb) -> Rgb,
}

/// The looks, from the most neutral to the strongest.
pub const LOOKS: [Look; 7] = [
    Look {
        file: "Clean.cube",
        grade: clean,
    },
    Look {
        file: "Vivid.cube",
        grade: vivid,
    },
    Look {
        file: "Warm.cube",
        grade: warm,
    },
    Look {
        file: "Sunset.cube",
        grade: sunset,
    },
    Look {
        file: "Cinema.cube",
        grade: cinema,
    },
    Look {
        file: "Blue Hour.cube",
        grade: blue_hour,
    },
    Look {
        file: "Mono.cube",
        grade: mono,
    },
];

// The operations, on display-referred Rec.709 colour in 0-1.

fn luma(c: Rgb) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

fn map(c: Rgb, f: impl Fn(f32) -> f32) -> Rgb {
    [f(c[0]), f(c[1]), f(c[2])]
}

fn clamp(c: Rgb) -> Rgb {
    map(c, |x| x.clamp(0.0, 1.0))
}

/// An S curve through 0, 0.5 and 1: `k` 0 leaves the value, 1 is a full smoothstep.
fn curve(x: f32, k: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x + (x * x * (3.0 - 2.0 * x) - x) * k
}

fn contrast(c: Rgb, k: f32) -> Rgb {
    map(c, |x| curve(x, k))
}

/// A power curve through 0 and 1: below 1 lifts the shadows and mids. GT4's picture sits mostly
/// below the middle grey, where an S curve alone would darken it.
fn lift(c: Rgb, power: f32) -> Rgb {
    map(c, |x| x.clamp(0.0, 1.0).powf(power))
}

/// Saturation around the colour's own luma: 0 grey, 1 unchanged.
fn saturation(c: Rgb, s: f32) -> Rgb {
    let l = luma(c);
    map(c, |x| l + (x - l) * s)
}

/// More saturation where there is little, less where there is a lot already.
fn vibrance(c: Rgb, v: f32) -> Rgb {
    let spread =
        c.iter().cloned().fold(f32::MIN, f32::max) - c.iter().cloned().fold(f32::MAX, f32::min);
    saturation(c, 1.0 + v * (1.0 - spread))
}

/// A gain per channel, as a white balance, full in the shadows and mids and fading out towards
/// white, so that white (the HUD's text) stays white.
fn balance(c: Rgb, gain: Rgb) -> Rgb {
    let w = luma(c).clamp(0.0, 1.0).powi(4);
    let g = |k: usize| gain[k] + (1.0 - gain[k]) * w;
    [c[0] * g(0), c[1] * g(1), c[2] * g(2)]
}

/// A tint added to the shadows and another to the highlights, each fading towards the other end.
fn split(c: Rgb, shadows: Rgb, highlights: Rgb) -> Rgb {
    let l = luma(c).clamp(0.0, 1.0);
    // The shadow tint fades out over the darkest tenth, so that black stays black.
    let (s, h) = ((1.0 - l) * (1.0 - l) * (l * 10.0).min(1.0), l * l);
    [
        c[0] + shadows[0] * s + highlights[0] * h,
        c[1] + shadows[1] * s + highlights[1] * h,
        c[2] + shadows[2] * s + highlights[2] * h,
    ]
}

// The looks.

/// Neutral: a little more contrast and saturation, nothing else.
fn clean(c: Rgb) -> Rgb {
    clamp(saturation(lift(contrast(c, 0.16), 0.92), 1.08))
}

/// Livelier colour, the dull colours most, with a touch of contrast.
fn vivid(c: Rgb) -> Rgb {
    clamp(lift(contrast(vibrance(c, 0.45), 0.1), 0.94))
}

/// A warmer white balance, gentle.
fn warm(c: Rgb) -> Rgb {
    let c = balance(c, [1.05, 1.0, 0.9]);
    clamp(lift(
        contrast(split(c, [0.0, 0.0, 0.0], [0.02, 0.01, -0.02]), 0.1),
        0.97,
    ))
}

/// Late afternoon: orange highlights and warm mids, the blue of the sky kept.
fn sunset(c: Rgb) -> Rgb {
    let c = balance(c, [1.09, 1.0, 0.92]);
    let c = split(c, [0.012, 0.0, -0.006], [0.045, 0.012, -0.02]);
    clamp(lift(contrast(saturation(c, 1.0), 0.12), 0.95))
}

/// Film-like: shadows towards teal, highlights towards orange, more contrast.
fn cinema(c: Rgb) -> Rgb {
    let c = split(c, [-0.035, 0.01, 0.04], [0.035, 0.01, -0.035]);
    clamp(lift(contrast(saturation(c, 0.92), 0.22), 0.94))
}

/// Cooler white balance with blue in the shadows, for night and dusk.
fn blue_hour(c: Rgb) -> Rgb {
    let c = balance(c, [0.93, 0.99, 1.08]);
    let c = split(c, [-0.01, 0.0, 0.03], [0.0, 0.0, 0.0]);
    clamp(lift(contrast(saturation(c, 0.9), 0.12), 0.96))
}

/// Black and white with full blacks and whites.
fn mono(c: Rgb) -> Rgb {
    let l = curve(luma(c), 0.3);
    [l, l, l]
}

/// The file of one look.
fn cube(look: &Look) -> String {
    let title = look.file.trim_end_matches(".cube");
    let mut out = format!("TITLE \"{title}\"\n{}\nLUT_3D_SIZE {SIZE}\n", marker());
    out.reserve(SIZE * SIZE * SIZE * 30);
    let n = (SIZE - 1) as f32;
    for b in 0..SIZE {
        for g in 0..SIZE {
            for r in 0..SIZE {
                let o = (look.grade)([r as f32 / n, g as f32 / n, b as f32 / n]);
                out.push_str(&format!("{:.6} {:.6} {:.6}\n", o[0], o[1], o[2]));
            }
        }
    }
    out
}

/// Writes into `dir` every look that is missing there or older; returns how many it wrote.
pub fn install(dir: &Path) -> io::Result<usize> {
    fs::create_dir_all(dir)?;
    let mut wrote = 0;
    for look in &LOOKS {
        let path = dir.join(look.file);
        let write = match fs::File::open(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => true,
            Err(e) => return Err(e),
            Ok(file) => {
                let mut lines = BufReader::new(file).lines();
                let _title = lines.next().transpose()?;
                let second = lines.next().transpose()?.unwrap_or_default();
                // Ours from another version: write it again. The player's own file: leave it.
                second != marker() && second.starts_with(MARK)
            }
        };
        if write {
            let partial = dir.join(format!("{}.partial", look.file));
            fs::File::create(&partial)?.write_all(cube(look).as_bytes())?;
            fs::rename(&partial, &path)?;
            wrote += 1;
        }
    }
    Ok(wrote)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("gt4-looks-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn looks_keep_black_and_white_and_stay_in_range() {
        for look in &LOOKS {
            let black = (look.grade)([0.0; 3]);
            let white = (look.grade)([1.0; 3]);
            assert!(
                black.iter().all(|&x| x <= 0.03),
                "{}: black {black:?}",
                look.file
            );
            assert!(
                white.iter().all(|&x| x >= 0.95),
                "{}: white {white:?}",
                look.file
            );
            for v in [0.1, 0.3, 0.5, 0.7, 0.9] {
                for c in [[v, 0.2, 0.8], [0.9, v, 0.1], [v, v, v]] {
                    assert!(
                        (look.grade)(c).iter().all(|x| (0.0..=1.0).contains(x)),
                        "{}",
                        look.file
                    );
                }
            }
        }
    }

    #[test]
    fn a_cube_has_the_header_and_every_point() {
        let text = cube(&LOOKS[0]);
        let mut lines = text.lines();
        assert_eq!(lines.next(), Some("TITLE \"Clean\""));
        assert_eq!(lines.next().map(str::to_string), Some(marker()));
        assert_eq!(lines.next(), Some("LUT_3D_SIZE 33"));
        assert_eq!(lines.count(), SIZE * SIZE * SIZE);
    }

    #[test]
    fn install_writes_ours_and_leaves_the_players() {
        let dir = temp("install");
        assert_eq!(install(&dir).unwrap(), LOOKS.len());
        assert_eq!(install(&dir).unwrap(), 0);
        // An older version of ours is written again; a player's file of the same name is kept.
        fs::write(
            dir.join("Warm.cube"),
            format!("TITLE \"Warm\"\n{MARK}0.\nLUT_3D_SIZE 2\n"),
        )
        .unwrap();
        fs::write(dir.join("Mono.cube"), "TITLE \"Mine\"\nLUT_3D_SIZE 2\n").unwrap();
        assert_eq!(install(&dir).unwrap(), 1);
        assert!(
            fs::read_to_string(dir.join("Warm.cube"))
                .unwrap()
                .contains(&marker())
        );
        assert_eq!(
            fs::read_to_string(dir.join("Mono.cube")).unwrap(),
            "TITLE \"Mine\"\nLUT_3D_SIZE 2\n"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Writes the looks into $GT4_LOOKS_OUT, to look at them with `build/lut-check`.
    #[test]
    #[ignore]
    fn write_for_preview() {
        let dir = std::env::var("GT4_LOOKS_OUT").expect("GT4_LOOKS_OUT");
        install(Path::new(&dir)).unwrap();
    }
}
