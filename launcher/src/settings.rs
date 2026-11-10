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
    /// Internal GS resolution, 1x to 3x: 1, 2, 2.5 or 3 from the screen (`PS2_SCALE`).
    pub scale: f32,
    /// Upscales the image to the window with MetalFX (`gt4-run --upscale metalfx`).
    pub metalfx: bool,
    pub widescreen: bool,
    /// Races in the game's own 480p mode, full 448-line frames (`gt4-run --progressive`, #65).
    pub progressive: bool,
    /// The Metal hardware renderer (`gt4-run --renderer hw`, epic #63). On by default and not on the
    /// settings screen: the compute renderer it replaces runs the race at ~36 fps on an M3 Pro, against
    /// 60 fps for this one. The field stays in the settings file so a developer can switch back to the
    /// compute renderer (the reference) until #62 removes it.
    pub hardware_renderer: bool,
    pub fullscreen: bool,
    pub controls: Controls,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            iso: None,
            // #52: on an M3 Pro, 2x is the highest scale that holds 60 fps in races, and MetalFX takes it to
            // the screen at no measurable cost.
            scale: 2.0,
            metalfx: true,
            widescreen: true,
            progressive: true,
            hardware_renderer: true,
            fullscreen: false,
            controls: Controls::default(),
        }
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
    pub fn load(root: &Path) -> Settings {
        fs::read_to_string(root.join(FILE))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, root: &Path) -> std::io::Result<()> {
        fs::create_dir_all(root)?;
        let partial = root.join(format!("{FILE}.partial"));
        fs::write(&partial, serde_json::to_string_pretty(self)?)?;
        fs::rename(partial, root.join(FILE))
    }

    /// Limits the values to what `gt4-run` accepts.
    /// The settings in one line, for the log: "2x, MetalFX, widescreen, window".
    pub fn describe(&self) -> String {
        let mut parts = vec![format!("{}x", self.scale)];
        if self.metalfx {
            parts.push("MetalFX".into());
        }
        if self.widescreen {
            parts.push("widescreen".into());
        }
        if self.progressive {
            parts.push("progressive".into());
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

    pub fn sanitize(mut self) -> Settings {
        self.scale = if self.scale.is_finite() {
            self.scale.clamp(1.0, 3.0)
        } else {
            1.0
        };
        self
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
        let settings: Settings = serde_json::from_str(r#"{"scale": 9}"#).unwrap();
        let settings = settings.sanitize();
        assert_eq!(settings.scale, 3.0);
        assert!(settings.metalfx);
        assert!(settings.widescreen);
        assert!(settings.progressive);
        assert!(settings.hardware_renderer);
        assert!(!settings.fullscreen);
        assert_eq!(Settings::default().scale, 2.0);
        assert_eq!(settings.controls.keys["start"], "Return");
    }

    #[test]
    fn fractional_scale_survives_a_save() {
        let settings: Settings = serde_json::from_str(r#"{"scale": 2.5}"#).unwrap();
        assert_eq!(settings.clone().sanitize().scale, 2.5);
        assert_eq!(settings.scale.to_string(), "2.5");
        assert_eq!(settings.describe().split(',').next(), Some("2.5x"));
    }
}
