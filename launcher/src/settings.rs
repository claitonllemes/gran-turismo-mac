//! Launcher settings in `launcher.json`, in the GT4 folder.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const FILE: &str = "launcher.json";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// ISO chosen by the player.
    pub iso: Option<PathBuf>,
    /// Output resolution; the GS draws at the internal scale it maps to (`PS2_SCALE`, #62).
    pub resolution: Resolution,
    /// Upscales the image to the window with MetalFX (`gt4-run --upscale metalfx`) when the window
    /// is larger than the picture.
    pub metalfx: bool,
    pub widescreen: bool,
    /// Races in the game's own 480p mode, full 448-line frames (`gt4-run --progressive`, #65).
    pub progressive: bool,
    /// Races with 8 bits per colour channel instead of the 16-bit display buffers' 5 (`PS2_HW_COLOR32=1`, #145).
    /// Beyond the PS2, but on by default (#159): at 1080p and above the PS2's dither grain and 5-bit banding show
    /// as defects, as widescreen and 480p are on by default too. Off gives the console's picture back.
    pub color32: bool,
    pub fullscreen: bool,
    pub controls: Controls,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            iso: None,
            // #62: the hardware renderer draws 1080p natively at 60 fps on an M3 Pro (epic #63), which replaces
            // #52's 2x + MetalFX.
            resolution: Resolution::P1080,
            metalfx: false,
            widescreen: true,
            progressive: true,
            color32: true,
            fullscreen: false,
            controls: Controls::default(),
        }
    }
}

/// The output resolutions the launcher offers (epic #63): each one is the internal scale whose 448 lines
/// first reach the output's lines, so the picture is drawn at least as tall as the screen it is for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Resolution {
    #[default]
    #[serde(rename = "1080p")]
    P1080,
    #[serde(rename = "1440p")]
    P1440,
    #[serde(rename = "4k")]
    P2160,
}

impl Resolution {
    pub const ALL: [Resolution; 3] = [Resolution::P1080, Resolution::P1440, Resolution::P2160];

    pub fn label(self) -> &'static str {
        match self {
            Resolution::P1080 => "1080p",
            Resolution::P1440 => "1440p",
            Resolution::P2160 => "4K",
        }
    }

    /// Internal scale, the same on both axes: 2.5x is 1120 lines, 3.25x 1456. 4K is drawn at 3.25x too and
    /// taken to the window by MetalFX ([`Resolution::metalfx`]): native 5x measured 24-32 ms of GPU per frame on
    /// an M3 Pro in #62, about 30-40 fps, against 11-15 ms at 3.25x. In widescreen the 640 columns are stretched
    /// to 16:9; a larger horizontal scale (the output's width over 640) costs 12-20% more GPU time with no
    /// headroom for it, so it is left to `PS2_SCALE` ("6x5") for development.
    pub fn scale(self, _widescreen: bool) -> (f32, f32) {
        let s = match self {
            Resolution::P1080 => 2.5,
            Resolution::P1440 | Resolution::P2160 => 3.25,
        };
        (s, s)
    }

    /// True when the resolution needs MetalFX to reach its size (4K), whatever the MetalFX setting says.
    pub fn metalfx(self) -> bool {
        self == Resolution::P2160
    }

    /// `PS2_SCALE` for `gt4-run`: "2.5", or "6x5" when the axes differ.
    pub fn ps2_scale(self, widescreen: bool) -> String {
        let (x, y) = self.scale(widescreen);
        if x == y { format!("{x}") } else { format!("{x}x{y}") }
    }

    /// The internal picture size, the PS2's 640×448 times the scale, rounded up as `gt4-run` does, and
    /// "+ MetalFX" when the resolution needs it.
    pub fn internal_size(self, widescreen: bool) -> String {
        let (x, y) = self.scale(widescreen);
        let size = format!("{}×{}", (640. * x).ceil() as u32, (448. * y).ceil() as u32);
        if self.metalfx() { format!("{size} + MetalFX") } else { size }
    }
}

/// PS2 button → key (SDL name) and controller input (SDL name).
/// A button without a key or without an input is left unmapped.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Controls {
    pub keys: BTreeMap<String, String>,
    pub pad: BTreeMap<String, String>,
}

/// The PS2 buttons, in the screen's order, with `gt4-run`'s default key and
/// input.
pub const BUTTONS: [(&str, &str, &str); 16] = [
    ("up", "Up", "dpup"),
    ("down", "Down", "dpdown"),
    ("left", "Left", "dpleft"),
    ("right", "Right", "dpright"),
    ("cross", "Z", "a"),
    ("circle", "X", "b"),
    ("square", "A", "x"),
    ("triangle", "S", "y"),
    ("l1", "Q", "leftshoulder"),
    ("r1", "W", "rightshoulder"),
    ("l2", "1", "lefttrigger"),
    ("r2", "2", "righttrigger"),
    ("l3", "", "leftstick"),
    ("r3", "", "rightstick"),
    ("start", "Return", "start"),
    ("select", "Backspace", "back"),
];

impl Default for Controls {
    fn default() -> Self {
        let pick = |column: usize| {
            BUTTONS
                .iter()
                .map(|&(button, key, pad)| (button, [key, pad][column]))
                .filter(|(_, name)| !name.is_empty())
                .map(|(button, name)| (button.to_string(), name.to_string()))
                .collect()
        };
        Controls {
            keys: pick(0),
            pad: pick(1),
        }
    }
}

impl Controls {
    /// The `gt4-run --controls` file, in the order of [`BUTTONS`].
    pub fn to_text(&self) -> String {
        let mut text = String::from("# Written by the launcher: key|pad <PS2 button> <SDL name>\n");
        for (kind, map) in [("key", &self.keys), ("pad", &self.pad)] {
            for (button, ..) in BUTTONS {
                if let Some(name) = map.get(button).filter(|name| !name.is_empty()) {
                    text.push_str(&format!("{kind} {button} {name}\n"));
                }
            }
        }
        text
    }
}

impl Settings {
    /// The saved settings, or the defaults. A file that cannot be read or parsed is kept as `launcher.json.bad`
    /// before the next save replaces it, and comes back as a note for the player (#148).
    pub fn load(root: &Path) -> (Settings, Option<String>) {
        let path = root.join(FILE);
        let error = match fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str(&text) {
                Ok(settings) => return (settings, None),
                Err(error) => error.to_string(),
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return (Settings::default(), None);
            }
            Err(error) => error.to_string(),
        };
        let bad = root.join(format!("{FILE}.bad"));
        match fs::rename(&path, &bad) {
            Ok(()) => log::warn!(
                "{FILE} unreadable ({error}): kept as {}, settings reset",
                bad.display()
            ),
            Err(rename) => {
                log::warn!("{FILE} unreadable ({error}), not kept ({rename}): settings reset")
            }
        }
        let note = prep::tr!(
            "As configurações foram redefinidas: o {} não pôde ser lido (guardado como {}.bad).",
            "Settings were reset: {} could not be read (kept as {}.bad).",
            FILE,
            FILE
        );
        (Settings::default(), Some(note))
    }

    pub fn save(&self, root: &Path) -> std::io::Result<()> {
        fs::create_dir_all(root)?;
        let partial = root.join(format!("{FILE}.partial"));
        fs::write(&partial, serde_json::to_string_pretty(self)?)?;
        fs::rename(partial, root.join(FILE))
    }

    /// Whether `gt4-run` gets `--upscale metalfx`: the setting, or a resolution that needs it (4K).
    pub fn upscale(&self) -> bool {
        self.metalfx || self.resolution.metalfx()
    }

    /// The settings in one line, for the log: "1080p (2.5x), MetalFX, widescreen, window".
    pub fn describe(&self) -> String {
        let scale = self.resolution.ps2_scale(self.widescreen);
        let scale = if scale.contains('x') { scale } else { format!("{scale}x") };
        let mut parts = vec![format!("{} ({scale})", self.resolution.label())];
        if self.upscale() {
            parts.push("MetalFX".into());
        }
        if self.widescreen {
            parts.push("widescreen".into());
        }
        if self.progressive {
            parts.push("progressive".into());
        }
        if self.color32 {
            parts.push("32-bit colour".into());
        }
        parts.push(
            if self.fullscreen {
                "fullscreen"
            } else {
                "window"
            }
            .into(),
        );
        parts.join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_controls_match_the_runner() {
        let text = Controls::default().to_text();
        assert!(text.contains("key cross Z\n"));
        assert!(text.contains("pad l2 lefttrigger\n"));
        assert!(!text.contains("key l3"));
        assert_eq!(text.lines().filter(|l| l.starts_with("key ")).count(), 14);
        assert_eq!(text.lines().filter(|l| l.starts_with("pad ")).count(), 16);
    }

    #[test]
    fn missing_fields_take_defaults() {
        // A settings file from before #62: `scale` and `hardware_renderer` are gone, the saved MetalFX stays.
        let settings: Settings =
            serde_json::from_str(r#"{"scale": 2.0, "metalfx": true, "hardware_renderer": true}"#)
                .unwrap();
        assert_eq!(settings.resolution, Resolution::P1080);
        assert!(settings.metalfx);
        assert!(settings.widescreen);
        assert!(settings.progressive);
        assert!(settings.color32);
        assert!(!settings.fullscreen);
        assert!(!Settings::default().metalfx);
        assert_eq!(settings.controls.keys["start"], "Return");
    }

    #[test]
    fn an_unreadable_file_is_kept_and_noted() {
        let root = std::env::temp_dir().join(format!("gt4-settings-test-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        assert!(Settings::load(&root).1.is_none(), "no file is not a reset");
        fs::write(root.join(FILE), r#"{"iso": "/x.iso", "widescreen": tru"#).unwrap();
        let (settings, note) = Settings::load(&root);
        assert!(settings.iso.is_none() && note.is_some());
        assert!(!root.join(FILE).exists());
        assert!(
            fs::read_to_string(root.join(format!("{FILE}.bad")))
                .unwrap()
                .contains("/x.iso")
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn resolutions_map_to_scales() {
        let scales: Vec<String> = Resolution::ALL
            .into_iter()
            .map(|r| r.ps2_scale(false))
            .collect();
        assert_eq!(scales, ["2.5", "3.25", "3.25"]);
        let sizes: Vec<String> = Resolution::ALL
            .into_iter()
            .map(|r| r.internal_size(false))
            .collect();
        assert_eq!(sizes, ["1600×1120", "2080×1456", "2080×1456 + MetalFX"]);
        let wide: Vec<String> = Resolution::ALL
            .into_iter()
            .map(|r| r.ps2_scale(true))
            .collect();
        assert_eq!(wide, ["2.5", "3.25", "3.25"]);
    }

    #[test]
    fn resolution_survives_a_save() {
        let settings: Settings = serde_json::from_str(r#"{"resolution": "4k"}"#).unwrap();
        assert_eq!(settings.resolution, Resolution::P2160);
        let text = serde_json::to_string(&settings).unwrap();
        assert!(text.contains(r#""resolution":"4k""#));
        assert!(!settings.metalfx && settings.upscale());
        assert_eq!(settings.describe().split(", ").nth(1), Some("MetalFX"));
        assert_eq!(settings.describe().split(',').next(), Some("4K (3.25x)"));
    }
}
