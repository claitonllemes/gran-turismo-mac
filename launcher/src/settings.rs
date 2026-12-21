//! Launcher settings in `launcher.json`, in the GT4 folder.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use prep::i18n::t;
use serde::{Deserialize, Serialize};

pub const FILE: &str = "launcher.json";

/// The controller Controls draws, in its photo: the launcher's own choice, which the game does not
/// read. `launcher.json` keeps it as `xbox-one` or `ps5` (#219).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Pad {
    #[default]
    XboxOne,
    Ps5,
}

/// The typeface of the game's text (#262): GT4's own, sharp (#242), or Outfit, the launcher's font, in
/// GT4's boxes and spacing. `launcher.json` keeps it as `original` or `outfit`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TextFont {
    #[default]
    Original,
    Outfit,
}

impl TextFont {
    pub const ALL: [TextFont; 2] = [TextFont::Original, TextFont::Outfit];

    pub fn label(self) -> &'static str {
        match self {
            TextFont::Original => "Original",
            TextFont::Outfit => "Outfit",
        }
    }

    /// Still being tuned: the launcher tags it BETA in the text font menu.
    pub fn beta(self) -> bool {
        self == TextFont::Outfit
    }

    /// The set of sharp fonts `prep fonts` makes for it.
    pub fn set(self) -> prep::fonts::Set {
        match self {
            TextFont::Original => prep::fonts::Set::Original,
            TextFont::Outfit => prep::fonts::Set::Outfit,
        }
    }
}

/// Generated mipmaps and anisotropic taps for the textures the game drew without mipmaps (#309, #319):
/// `PS2_HW_AUTOMIP=<taps>`. Off by default: the GS's own picture stays the reference. `launcher.json` keeps
/// it as `off`, `taps4` or `taps8`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextureFilter {
    #[default]
    Off,
    Taps4,
    Taps8,
}

impl TextureFilter {
    pub const ALL: [TextureFilter; 3] = [
        TextureFilter::Off,
        TextureFilter::Taps4,
        TextureFilter::Taps8,
    ];

    pub fn label(self) -> &'static str {
        match self {
            TextureFilter::Off => t("Desligado", "Off"),
            TextureFilter::Taps4 => t("4 amostras", "4 taps"),
            TextureFilter::Taps8 => t("8 amostras", "8 taps"),
        }
    }

    /// The `PS2_HW_AUTOMIP` value, `None` while off (the variable is then not set).
    pub fn taps(self) -> Option<u32> {
        match self {
            TextureFilter::Off => None,
            TextureFilter::Taps4 => Some(4),
            TextureFilter::Taps8 => Some(8),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// ISO chosen by the player.
    pub iso: Option<PathBuf>,
    /// The internal scale the GS draws at (`PS2_SCALE`, #62); the picture is then fitted to the window. Saved
    /// as `resolution` before #297, with 1080p, 1440p and 4K, which the alias still reads.
    #[serde(alias = "resolution")]
    pub quality: Quality,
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
    /// Generated mipmaps and anisotropic taps on minified textures (`PS2_HW_AUTOMIP`, #319): off by default, as
    /// the GS's picture stays the reference and #309 did not judge the shimmer in motion.
    pub texture_filter: TextureFilter,
    /// Races fill a screen that is not 16:9, such as a MacBook's in full screen (16:10), with the HUD kept at 16:9
    /// (`gt4-run --aspect auto`, #136): the race takes the window's shape, from 16:10 to 16:9. Needs widescreen.
    /// Off by default, like the other gameplay options (epic #132).
    pub fill_screen: bool,
    pub fullscreen: bool,
    /// The typeface of the game's text (#262); Original by default.
    pub text_font: TextFont,
    /// Colour grading (#246): the `.cube` file in `luts/` the window shows the picture through, `None` for
    /// none (the default), and how much of it in percent, 10 to 100 (`gt4-run --lut`, `--lut-amount`).
    pub lut: Option<String>,
    pub lut_amount: u32,
    /// Saturation after the LUT, with or without one (#253): percent, 50 to 150, 100 leaves the
    /// colours (`gt4-run --saturation`).
    pub saturation: u32,
    /// Contrast after the saturation (#333): percent, 50 to 150, 100 leaves the colours
    /// (`gt4-run --contrast`).
    pub contrast: u32,
    /// The window pass's effects (#252): percent, 0 (off, the default) to 100 each
    /// (`gt4-run --sharpen`, `--vignette`, `--grain`, `--crt`, `--bloom`). The bloom (#332) costs GPU
    /// every frame, so it stays off until chosen.
    pub sharpen: u32,
    pub vignette: u32,
    pub grain: u32,
    pub crt: u32,
    pub bloom: u32,
    /// HDR window output (#330, `gt4-run --hdr`): highlights above paper white on a display with EDR headroom.
    /// Off by default; on a display without headroom the game does nothing with it.
    pub hdr: bool,
    pub controls: Controls,
    /// Which controller Controls shows.
    pub controller: Pad,
    /// The launcher's Settings sidebar shows only its icons. The game does not read it.
    pub sidebar_collapsed: bool,
    /// How many of the memory card backups the launcher makes by itself (before an import or a
    /// restore) it keeps; `None` keeps them all. The player's own backups never count (#181).
    pub card_backups: Option<u32>,
    /// The new features the player has already looked at: a dot marks the others (`NEW_*`).
    pub seen: Vec<String>,
}

/// The GT4 save editor's panel on the Memory card screen (#227).
pub const NEW_PROGRESS_EDITOR: &str = "progress-editor";

/// The choices for [`Settings::card_backups`]; 10 by default, about 85 MB of 8 MiB cards.
pub const CARD_BACKUPS: [Option<u32>; 4] = [Some(5), Some(10), Some(20), None];

impl Default for Settings {
    fn default() -> Self {
        Settings {
            iso: None,
            // #295: after #298-#303 High (3.25x) fits the 8 ms GPU floor on an M3 Pro (Tokyo 7.30 ms busy), so it is
            // the default; it resolves far signs and fences that 2.5x smears on a Retina screen (#297).
            quality: Quality::High,
            metalfx: false,
            widescreen: true,
            progressive: true,
            color32: true,
            texture_filter: TextureFilter::Off,
            fill_screen: false,
            fullscreen: false,
            text_font: TextFont::Original,
            lut: None,
            lut_amount: 100,
            saturation: 100,
            contrast: 100,
            sharpen: 0,
            vignette: 0,
            grain: 0,
            crt: 0,
            bloom: 0,
            hdr: false,
            controls: Controls::default(),
            controller: Pad::default(),
            sidebar_collapsed: false,
            card_backups: Some(10),
            seen: Vec::new(),
        }
    }
}

/// The picture quality the launcher offers (#297): the internal scale the GS draws at. It is not an output
/// resolution: the picture always ends at the window's size, fitted with a linear filter, or by MetalFX when that is
/// on and the window is larger than the picture. Before #297 the levels were named 1080p, 1440p and 4K, after the
/// screens whose lines they first reach, but on any one screen they only changed the drawn lines (1120 or 1456),
/// and 1440p and 4K drew the same picture. Ultra (5x, 3200×2240) came after epic #295 brought its GPU time
/// within a 60 fps frame (#305); the old "4k" name still reads as High, which is what it drew.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Quality {
    #[serde(alias = "1080p")]
    Standard,
    #[default]
    #[serde(alias = "1440p", alias = "4k")]
    High,
    // "native4k" was its name for a few minutes in 41f6799, before it followed Standard / High.
    #[serde(alias = "native4k")]
    Ultra,
}

impl Quality {
    pub const ALL: [Quality; 3] = [Quality::Standard, Quality::High, Quality::Ultra];

    /// The name the player reads.
    pub fn label(self) -> &'static str {
        match self {
            Quality::Standard => t("Padrão", "Standard"),
            Quality::High => t("Alta", "High"),
            Quality::Ultra => t("Ultra", "Ultra"),
        }
    }

    /// The name in the log, in English whatever the launcher's language.
    pub fn name(self) -> &'static str {
        match self {
            Quality::Standard => "standard",
            Quality::High => "high",
            Quality::Ultra => "ultra",
        }
    }

    /// Internal scale, the same on both axes: 2.5x is 1120 lines, 3.25x 1456, 5x 2240. After epic #295, GPU busy
    /// per frame on an M3 Pro (headless) is 6.8 ms at 2.5x and 7.3 ms at 3.25x on Tokyo, within the 8 ms floor,
    /// and 11.8 / 12.7 ms at native 5x on Tokyo / New York: within a 60 fps frame (16.7 ms), above the floor, so
    /// 5x is offered but is not the default (#305). In widescreen the 640 columns are stretched to 16:9; a larger
    /// horizontal scale (the output's width over 640) costs 12-20% more GPU time with no headroom for it, so it is
    /// left to `PS2_SCALE` ("6x5") for development.
    pub fn scale(self, _widescreen: bool) -> (f32, f32) {
        let s = match self {
            Quality::Standard => 2.5,
            Quality::High => 3.25,
            Quality::Ultra => 5.0,
        };
        (s, s)
    }

    /// `PS2_SCALE` for `gt4-run`: "2.5", or "6x5" when the axes differ.
    pub fn ps2_scale(self, widescreen: bool) -> String {
        let (x, y) = self.scale(widescreen);
        if x == y {
            format!("{x}")
        } else {
            format!("{x}x{y}")
        }
    }

    /// The internal picture size, the PS2's 640×448 times the scale, rounded up as `gt4-run` does.
    pub fn internal_size(self, widescreen: bool) -> String {
        let (x, y) = self.scale(widescreen);
        format!("{}×{}", (640. * x).ceil() as u32, (448. * y).ceil() as u32)
    }
}

/// PS2 button → key (SDL name) and up to two controller inputs (SDL names), one per column of the
/// Controls screen. A button without a key or without an input is left unmapped; `gt4-run --controls`
/// takes every line, so a button with two inputs is held by either (#167).
#[derive(Clone, Debug, Serialize)]
pub struct Controls {
    pub keys: BTreeMap<String, String>,
    pub pad: BTreeMap<String, String>,
    /// The second controller column: by default the triggers, RT on Cross and LT on Square (#167).
    pub pad_alt: BTreeMap<String, String>,
}

/// The PS2 buttons, in the screen's order, with `gt4-run`'s default key, input and second input.
///
/// GT4's own default setup (checked with its Default button, 2026-11-25) drives with Cross (gas) and
/// Square (brake), shifts a manual gearbox with R2 (up) and L2 (down), and puts the rear view on L1 and
/// "Special" on R1. A trigger gives its pressure to the button it is on (#133), so RT on Cross and LT on
/// Square are analog pedals; R2 and L2 keep their keys and have no controller input by default, since
/// every other button of an Xbox controller is taken (#167).
pub const BUTTONS: [(&str, &str, &str, &str); 16] = [
    ("up", "Up", "dpup", ""),
    ("down", "Down", "dpdown", ""),
    ("left", "Left", "dpleft", ""),
    ("right", "Right", "dpright", ""),
    ("cross", "Z", "a", "righttrigger"),
    ("circle", "X", "b", ""),
    ("square", "A", "x", "lefttrigger"),
    ("triangle", "S", "y", ""),
    ("l1", "Q", "leftshoulder", ""),
    ("r1", "W", "rightshoulder", ""),
    ("l2", "1", "", ""),
    ("r2", "2", "", ""),
    ("l3", "", "leftstick", ""),
    ("r3", "", "rightstick", ""),
    ("start", "Return", "start", ""),
    ("select", "Backspace", "back", ""),
];

/// The triggers' place before #167: RT on R2 and LT on L2, GT4's manual shifts.
const OLD_TRIGGERS: [(&str, &str, &str); 2] = [
    ("r2", "righttrigger", "cross"),
    ("l2", "lefttrigger", "square"),
];

fn column(index: usize) -> BTreeMap<String, String> {
    BUTTONS
        .iter()
        .map(|&(button, key, pad, alt)| (button, [key, pad, alt][index]))
        .filter(|(_, name)| !name.is_empty())
        .map(|(button, name)| (button.to_string(), name.to_string()))
        .collect()
}

impl Default for Controls {
    fn default() -> Self {
        Controls {
            keys: column(0),
            pad: column(1),
            pad_alt: column(2),
        }
    }
}

/// `controls` as `launcher.json` keeps it; `pad_alt` is missing in a file from before #167.
#[derive(Deserialize)]
#[serde(default)]
struct ControlsFile {
    keys: BTreeMap<String, String>,
    pad: BTreeMap<String, String>,
    /// `None` when the field is missing, not the container's default.
    #[serde(default)]
    pad_alt: Option<BTreeMap<String, String>>,
}

impl Default for ControlsFile {
    fn default() -> Self {
        let Controls { keys, pad, pad_alt } = Controls::default();
        ControlsFile {
            keys,
            pad,
            pad_alt: Some(pad_alt),
        }
    }
}

impl<'de> Deserialize<'de> for Controls {
    /// A file from before #167 has the triggers on R2 and L2, where they shift gears instead of driving:
    /// a trigger still there moves to Cross or Square in the second column. A trigger the player put
    /// anywhere else stays where it is.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let ControlsFile {
            keys,
            mut pad,
            pad_alt,
        } = ControlsFile::deserialize(deserializer)?;
        let pad_alt = pad_alt.unwrap_or_else(|| {
            let mut alt = BTreeMap::new();
            for (old, trigger, button) in OLD_TRIGGERS {
                if pad.get(old).is_some_and(|input| input == trigger) {
                    pad.remove(old);
                    alt.insert(button.to_string(), trigger.to_string());
                }
            }
            alt
        });
        Ok(Controls { keys, pad, pad_alt })
    }
}

impl Controls {
    /// The `gt4-run --controls` file, in the order of [`BUTTONS`]: keys, then the first controller
    /// column, then the second.
    pub fn to_text(&self) -> String {
        let mut text = String::from("# Written by the launcher: key|pad <PS2 button> <SDL name>\n");
        for (kind, map) in [
            ("key", &self.keys),
            ("pad", &self.pad),
            ("pad", &self.pad_alt),
        ] {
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
    /// Settings from the saved file's text. A file saved at 4K, which always had MetalFX on, keeps it on (#297).
    pub fn from_json(text: &str) -> serde_json::Result<Settings> {
        let mut value: serde_json::Value = serde_json::from_str(text)?;
        if let Some(object) = value.as_object_mut()
            && object.get("resolution").and_then(|r| r.as_str()) == Some("4k")
        {
            object.insert("metalfx".into(), true.into());
        }
        serde_json::from_value(value)
    }

    /// The saved settings, or the defaults. A file that cannot be read or parsed is kept as `launcher.json.bad`
    /// before the next save replaces it, and comes back as a note for the player (#148).
    pub fn load(root: &Path) -> (Settings, Option<String>) {
        let path = root.join(FILE);
        let error = match fs::read_to_string(&path) {
            Ok(text) => match Settings::from_json(&text) {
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

    /// The player has not looked at `feature` yet.
    pub fn is_new(&self, feature: &str) -> bool {
        !self.seen.iter().any(|seen| seen == feature)
    }

    /// Whether `gt4-run` gets `--upscale metalfx`.
    pub fn upscale(&self) -> bool {
        self.metalfx
    }

    /// The LUT's intensity as `gt4-run` takes it: 10 to 100 percent.
    pub fn lut_amount(&self) -> u32 {
        self.lut_amount.clamp(10, 100)
    }

    pub fn saturation(&self) -> u32 {
        self.saturation.clamp(50, 150)
    }

    pub fn contrast(&self) -> u32 {
        self.contrast.clamp(50, 150)
    }

    /// The effects that are on (#252), in the window pass's order: `gt4-run`'s flag without the
    /// dashes and the intensity in percent.
    pub fn effects(&self) -> Vec<(&'static str, u32)> {
        [
            ("sharpen", self.sharpen),
            ("bloom", self.bloom),
            ("vignette", self.vignette),
            ("grain", self.grain),
            ("crt", self.crt),
        ]
        .into_iter()
        .map(|(name, value)| (name, value.min(100)))
        .filter(|&(_, value)| value > 0)
        .collect()
    }

    /// Texture filtering is on at a quality where it lowers the frame rate (#319): the filter adds about 2 ms of GPU
    /// per frame at Standard and High, hidden behind the emulation thread's ~12.5 ms (frame time 12.2-13.3 ms either
    /// way on New York), but +4 to +5 ms at Ultra, where the GPU is the limit: 13.3 ms off, 17.0 (4 taps) and 17.9
    /// (8 taps) on, past the 16.7 ms of 60 fps.
    pub fn texture_filter_costly(&self) -> bool {
        self.texture_filter != TextureFilter::Off && self.quality == Quality::Ultra
    }

    /// Whether `gt4-run` gets `--aspect auto`: the setting, which needs the game's 16:9 picture.
    pub fn fills_screen(&self) -> bool {
        self.fill_screen && self.widescreen
    }

    /// The settings in one line, for the log: "standard quality (2.5x), MetalFX, widescreen, window".
    pub fn describe(&self) -> String {
        let scale = self.quality.ps2_scale(self.widescreen);
        let scale = if scale.contains('x') {
            scale
        } else {
            format!("{scale}x")
        };
        let mut parts = vec![format!("{} quality ({scale})", self.quality.name())];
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
        if let Some(taps) = self.texture_filter.taps() {
            parts.push(format!("texture filtering ({taps} taps)"));
        }
        if self.fills_screen() {
            parts.push("races fill the screen".into());
        }
        if self.text_font != TextFont::Original {
            parts.push(format!("{} text", self.text_font.label()));
        }
        if let Some(lut) = &self.lut {
            parts.push(format!("LUT {lut} at {}%", self.lut_amount()));
        }
        if self.saturation() != 100 {
            parts.push(format!("saturation {}%", self.saturation()));
        }
        if self.contrast() != 100 {
            parts.push(format!("contrast {}%", self.contrast()));
        }
        for (name, value) in self.effects() {
            parts.push(format!("{name} {value}%"));
        }
        if self.hdr {
            parts.push("HDR".into());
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
        assert!(text.contains("pad cross a\n"));
        assert!(text.contains("pad cross righttrigger\n"));
        assert!(text.contains("pad square lefttrigger\n"));
        assert!(!text.contains("pad l2") && !text.contains("pad r2"));
        assert!(!text.contains("key l3"));
        assert_eq!(text.lines().filter(|l| l.starts_with("key ")).count(), 14);
        assert_eq!(text.lines().filter(|l| l.starts_with("pad ")).count(), 16);
    }

    #[test]
    fn old_trigger_bindings_move_to_the_pedals() {
        // launcher.json from before #167 with the old defaults: the triggers on L2 and R2, no second column.
        let mut old = Controls::default();
        old.pad.insert("l2".into(), "lefttrigger".into());
        old.pad.insert("r2".into(), "righttrigger".into());
        let mut json = serde_json::to_value(&old).unwrap();
        json.as_object_mut().unwrap().remove("pad_alt");
        let controls: Controls = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(controls.to_text(), Controls::default().to_text());

        // A trigger the player moved stays where it is.
        json["pad"]["l2"] = "leftshoulder".into();
        json["pad"]["l1"] = "lefttrigger".into();
        let controls: Controls = serde_json::from_value(json).unwrap();
        assert_eq!(controls.pad["l1"], "lefttrigger");
        assert_eq!(controls.pad["l2"], "leftshoulder");
        assert_eq!(controls.pad_alt.get("square"), None);
        assert_eq!(controls.pad_alt["cross"], "righttrigger");
        assert!(!controls.pad.contains_key("r2"));

        // A saved second column is kept as it is, empty included.
        let saved: Controls =
            serde_json::from_str(r#"{"pad": {"r2": "righttrigger"}, "pad_alt": {}}"#).unwrap();
        assert_eq!(saved.pad["r2"], "righttrigger");
        assert!(saved.pad_alt.is_empty());
    }

    #[test]
    fn text_font_is_kept_by_name() {
        let settings: Settings = serde_json::from_str(r#"{"text_font": "outfit"}"#).unwrap();
        assert_eq!(settings.text_font, TextFont::Outfit);
        let json = serde_json::to_value(&settings).unwrap();
        assert_eq!(json["text_font"], "outfit");
    }

    #[test]
    fn texture_filter_is_kept_by_name_and_off_sets_no_taps() {
        let settings: Settings = serde_json::from_str(r#"{"texture_filter": "taps8"}"#).unwrap();
        assert_eq!(settings.texture_filter.taps(), Some(8));
        assert_eq!(
            serde_json::to_value(&settings).unwrap()["texture_filter"],
            "taps8"
        );
        assert_eq!(TextureFilter::Taps4.taps(), Some(4));
        assert_eq!(Settings::default().texture_filter.taps(), None);
        // The cost warning: only with the filter on, and only at Ultra quality.
        let mut costly = Settings::default();
        assert!(!costly.texture_filter_costly(), "off never warns");
        costly.texture_filter = TextureFilter::Taps4;
        costly.quality = Quality::Standard;
        assert!(!costly.texture_filter_costly());
        costly.quality = Quality::High;
        assert!(!costly.texture_filter_costly());
        costly.quality = Quality::Ultra;
        assert!(costly.texture_filter_costly());
    }

    #[test]
    fn missing_fields_take_defaults() {
        // A settings file from before #62: `scale` and `hardware_renderer` are gone, the saved MetalFX stays.
        let settings: Settings =
            serde_json::from_str(r#"{"scale": 2.0, "metalfx": true, "hardware_renderer": true}"#)
                .unwrap();
        assert_eq!(settings.quality, Quality::High);
        assert!(settings.metalfx);
        assert!(settings.widescreen);
        assert!(settings.progressive);
        assert!(settings.color32);
        assert_eq!(settings.texture_filter, TextureFilter::Off);
        assert!(!settings.fill_screen);
        assert!(!settings.fullscreen);
        assert_eq!(settings.controller, Pad::XboxOne);
        assert_eq!(settings.text_font, TextFont::Original);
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
    fn qualities_map_to_scales() {
        let scales: Vec<String> = Quality::ALL
            .into_iter()
            .map(|q| q.ps2_scale(false))
            .collect();
        assert_eq!(scales, ["2.5", "3.25", "5"]);
        let sizes: Vec<String> = Quality::ALL
            .into_iter()
            .map(|q| q.internal_size(false))
            .collect();
        assert_eq!(sizes, ["1600×1120", "2080×1456", "3200×2240"]);
        let wide: Vec<String> = Quality::ALL
            .into_iter()
            .map(|q| q.ps2_scale(true))
            .collect();
        assert_eq!(wide, ["2.5", "3.25", "5"]);
    }

    #[test]
    fn saturation_defaults_and_clamps() {
        let settings: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(settings.saturation(), 100);
        let settings: Settings = serde_json::from_str(r#"{"saturation": 400}"#).unwrap();
        assert_eq!(settings.saturation(), 150);
        assert!(settings.describe().contains("saturation 150%"));
    }

    #[test]
    fn contrast_defaults_and_clamps() {
        let settings: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(settings.contrast(), 100);
        let settings: Settings = serde_json::from_str(r#"{"contrast": 10}"#).unwrap();
        assert_eq!(settings.contrast(), 50);
        assert!(settings.describe().contains("contrast 50%"));
    }

    #[test]
    fn effects_default_off_and_clamp() {
        let settings: Settings = serde_json::from_str("{}").unwrap();
        assert!(settings.effects().is_empty());
        let settings: Settings =
            serde_json::from_str(r#"{"sharpen": 30, "crt": 400, "grain": 0, "bloom": 20}"#)
                .unwrap();
        assert_eq!(
            settings.effects(),
            [("sharpen", 30), ("bloom", 20), ("crt", 100)]
        );
        assert!(settings.describe().contains("crt 100%"));
        let saved: Settings =
            serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        assert_eq!(saved.effects(), settings.effects());
    }

    #[test]
    fn hdr_defaults_off_and_survives_a_save() {
        let settings: Settings = serde_json::from_str("{}").unwrap();
        assert!(!settings.hdr && !settings.describe().contains("HDR"));
        let settings: Settings = serde_json::from_str(r#"{"hdr": true}"#).unwrap();
        assert!(settings.describe().contains("HDR"));
        let saved: Settings =
            serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        assert!(saved.hdr);
    }

    #[test]
    fn quality_survives_a_save() {
        let settings = Settings::from_json(r#"{"quality": "high"}"#).unwrap();
        assert_eq!(settings.quality, Quality::High);
        let text = serde_json::to_string(&settings).unwrap();
        assert!(text.contains(r#""quality":"high""#) && !text.contains("resolution"));
        assert!(!settings.upscale());
        assert_eq!(
            settings.describe().split(',').next(),
            Some("high quality (3.25x)")
        );
        let settings = Settings::from_json(r#"{"quality": "native4k"}"#).unwrap();
        assert_eq!(settings.quality, Quality::Ultra);
        assert!(
            serde_json::to_string(&settings)
                .unwrap()
                .contains(r#""quality":"ultra""#)
        );
        assert_eq!(
            settings.describe().split(',').next(),
            Some("ultra quality (5x)")
        );
    }

    #[test]
    fn old_resolutions_are_read_as_qualities() {
        // #297: 1080p is Standard, 1440p and 4K were both 3.25x, and 4K always had MetalFX on.
        let read = |text: &str| Settings::from_json(text).unwrap();
        let s = read(r#"{"resolution": "1080p", "metalfx": false}"#);
        assert_eq!((s.quality, s.metalfx), (Quality::Standard, false));
        let s = read(r#"{"resolution": "1440p", "metalfx": false}"#);
        assert_eq!((s.quality, s.metalfx), (Quality::High, false));
        let s = read(r#"{"resolution": "4k", "metalfx": false}"#);
        assert_eq!((s.quality, s.metalfx), (Quality::High, true));
        assert_eq!(s.describe().split(", ").nth(1), Some("MetalFX"));
    }
}
