//! Configurações do launcher em `launcher.json`, na pasta do GT4.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const FILE: &str = "launcher.json";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// ISO escolhido pelo jogador.
    pub iso: Option<PathBuf>,
    /// Resolução interna do GS, de 1x a 3x: 1, 2, 2.5 ou 3 pela tela (`PS2_SCALE`).
    pub scale: f32,
    /// Amplia a imagem para a janela com o MetalFX (`gt4-run --upscale metalfx`).
    pub metalfx: bool,
    pub widescreen: bool,
    /// Races in the game's own 480p mode, full 448-line frames (`gt4-run --progressive`, #65).
    pub progressive: bool,
    /// Experimental, not on the settings screen: the Metal backend of the hardware renderer
    /// (`gt4-run --renderer hw`, #57). It presents the picture but does not draw the game on the GPU
    /// yet, so it is only for developers who set it in the settings file.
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
            hardware_renderer: false,
            fullscreen: false,
            controls: Controls::default(),
        }
    }
}

/// Botão do PS2 → tecla (nome do SDL) e entrada do controle (nome do SDL).
/// Um botão sem tecla ou sem entrada fica sem mapeamento.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Controls {
    pub keys: BTreeMap<String, String>,
    pub pad: BTreeMap<String, String>,
}

/// Os botões do PS2, na ordem da tela, com a tecla e a entrada padrão do
/// `gt4-run`.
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
    /// O arquivo de `gt4-run --controls`, na ordem de [`BUTTONS`].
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

    /// Limita os valores ao que o `gt4-run` aceita.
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
        assert!(!settings.hardware_renderer);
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
