//! Keys of the Controls screen: the name GPUI gives the key becomes the SDL
//! scancode name, which is what `gt4-run --controls` reads.
//!
//! GPUI delivers `Keystroke.key` ("a", "enter", "left"), not the key's
//! position; the names below assume the American keyboard, like SDL's.

/// GPUI name → SDL name. Esc and F11 are not included: Esc cancels the capture and
/// F11 is kept for the game's full screen.
pub fn sdl_key(key: &str) -> Option<String> {
    let mut chars = key.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        if c.is_ascii_alphabetic() {
            return Some(c.to_ascii_uppercase().to_string());
        }
        if c.is_ascii_digit() {
            return Some(c.to_string());
        }
        return symbol(c).map(String::from);
    }
    if let Some(number) = key.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()) {
        return matches!(number, 1..=10 | 12).then(|| format!("F{number}"));
    }
    let name = match key {
        "enter" => "Return",
        "backspace" => "Backspace",
        "tab" => "Tab",
        "space" => "Space",
        "insert" => "Insert",
        "home" => "Home",
        "pageup" => "PageUp",
        "delete" => "Delete",
        "end" => "End",
        "pagedown" => "PageDown",
        "up" => "Up",
        "down" => "Down",
        "left" => "Left",
        "right" => "Right",
        _ => return None,
    };
    Some(name.into())
}

/// The American keyboard symbols; with Shift GPUI sends the upper
/// character ("!" instead of "1"), which goes back to the key.
fn symbol(c: char) -> Option<&'static str> {
    Some(match c {
        '-' | '_' => "-",
        '=' | '+' => "=",
        '[' | '{' => "[",
        ']' | '}' => "]",
        '\\' | '|' => "\\",
        ';' | ':' => ";",
        '\'' | '"' => "'",
        '`' | '~' => "`",
        ',' | '<' => ",",
        '.' | '>' => ".",
        '/' | '?' => "/",
        '!' => "1",
        '@' => "2",
        '#' => "3",
        '$' => "4",
        '%' => "5",
        '^' => "6",
        '&' => "7",
        '*' => "8",
        '(' => "9",
        ')' => "0",
        _ => return None,
    })
}

/// A modifier key. Alone it does not generate `KeyDownEvent` in GPUI, only
/// `ModifiersChangedEvent`, without saying which side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Modifier {
    Shift,
    Control,
    Alt,
    Command,
    Function,
}

/// The modifier that just went down, comparing before and after.
pub fn pressed_modifier(before: gpui::Modifiers, after: gpui::Modifiers) -> Option<Modifier> {
    [
        (before.shift, after.shift, Modifier::Shift),
        (before.control, after.control, Modifier::Control),
        (before.alt, after.alt, Modifier::Alt),
        (before.platform, after.platform, Modifier::Command),
        (before.function, after.function, Modifier::Function),
    ]
    .into_iter()
    .find(|&(was, is, _)| !was && is)
    .map(|(.., modifier)| modifier)
}

// Side bits in `CGEventFlags` (`NX_DEVICE*KEYMASK`, in IOLLEvent.h).
const LEFT_CONTROL: u64 = 0x0001;
const LEFT_SHIFT: u64 = 0x0002;
const RIGHT_SHIFT: u64 = 0x0004;
const LEFT_COMMAND: u64 = 0x0008;
const RIGHT_COMMAND: u64 = 0x0010;
const LEFT_ALT: u64 = 0x0020;
const RIGHT_ALT: u64 = 0x0040;
const RIGHT_CONTROL: u64 = 0x2000;

/// The SDL name of the modifier; the side comes from the `flags` bits. Without the
/// right-side bit, the left one is used. The fn key has no SDL name.
pub fn modifier_name(modifier: Modifier, flags: u64) -> Option<&'static str> {
    let (left, right, names) = match modifier {
        Modifier::Shift => (LEFT_SHIFT, RIGHT_SHIFT, ["Left Shift", "Right Shift"]),
        Modifier::Control => (LEFT_CONTROL, RIGHT_CONTROL, ["Left Ctrl", "Right Ctrl"]),
        Modifier::Alt => (LEFT_ALT, RIGHT_ALT, ["Left Alt", "Right Alt"]),
        Modifier::Command => (LEFT_COMMAND, RIGHT_COMMAND, ["Left GUI", "Right GUI"]),
        Modifier::Function => return None,
    };
    let right_only = flags & right != 0 && flags & left == 0;
    Some(names[usize::from(right_only)])
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceFlagsState(state_id: i32) -> u64;
}

/// The modifiers pressed now, with the side (`kCGEventSourceStateHIDSystemState`).
pub fn device_flags() -> u64 {
    // SAFETY: only reads the keyboard state; there are no pointers.
    unsafe { CGEventSourceFlagsState(1) }
}

/// How the key appears on the screen.
pub fn key_label(name: Option<&str>) -> String {
    let Some(name) = name.filter(|name| !name.is_empty()) else {
        return "—".into();
    };
    match name {
        "Up" => "↑",
        "Down" => "↓",
        "Left" => "←",
        "Right" => "→",
        "Return" => "Return ↵",
        "Backspace" => "Delete ⌫",
        "Space" => prep::i18n::t("Espaço", "Space"),
        "Left Shift" => prep::i18n::t("⇧ esquerdo", "Left ⇧"),
        "Right Shift" => prep::i18n::t("⇧ direito", "Right ⇧"),
        "Left Ctrl" => prep::i18n::t("⌃ esquerdo", "Left ⌃"),
        "Right Ctrl" => prep::i18n::t("⌃ direito", "Right ⌃"),
        "Left Alt" => prep::i18n::t("⌥ esquerdo", "Left ⌥"),
        "Right Alt" => prep::i18n::t("⌥ direito", "Right ⌥"),
        "Left GUI" => prep::i18n::t("⌘ esquerdo", "Left ⌘"),
        "Right GUI" => prep::i18n::t("⌘ direito", "Right ⌘"),
        other => other,
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Modifiers;

    fn key(name: &str) -> Option<String> {
        sdl_key(name)
    }

    #[test]
    fn letters_and_digits() {
        assert_eq!(key("z").as_deref(), Some("Z"));
        assert_eq!(key("a").as_deref(), Some("A"));
        assert_eq!(key("1").as_deref(), Some("1"));
        assert_eq!(key("0").as_deref(), Some("0"));
    }

    #[test]
    fn named_keys_match_the_default_controls() {
        assert_eq!(key("enter").as_deref(), Some("Return"));
        assert_eq!(key("backspace").as_deref(), Some("Backspace"));
        assert_eq!(key("up").as_deref(), Some("Up"));
        assert_eq!(key("pagedown").as_deref(), Some("PageDown"));
        assert_eq!(key("space").as_deref(), Some("Space"));
        // `gt4-run`'s default keys come out the same.
        for (_, default, ..) in crate::settings::BUTTONS {
            if default.is_empty() {
                continue;
            }
            let gpui = match default {
                "Return" => "enter".to_string(),
                "Backspace" => "backspace".to_string(),
                other => other.to_lowercase(),
            };
            assert_eq!(key(&gpui).as_deref(), Some(default), "{gpui}");
        }
    }

    #[test]
    fn shifted_symbols_go_back_to_the_key() {
        assert_eq!(key("!").as_deref(), Some("1"));
        assert_eq!(key("_").as_deref(), Some("-"));
        assert_eq!(key("?").as_deref(), Some("/"));
        assert_eq!(key("\"").as_deref(), Some("'"));
        assert_eq!(key(";").as_deref(), Some(";"));
    }

    #[test]
    fn function_keys_without_f11() {
        assert_eq!(key("f1").as_deref(), Some("F1"));
        assert_eq!(key("f12").as_deref(), Some("F12"));
        assert_eq!(key("f11"), None);
        assert_eq!(key("f13"), None);
    }

    #[test]
    fn unknown_keys() {
        assert_eq!(key("escape"), None);
        assert_eq!(key("ç"), None);
        assert_eq!(key("shift"), None);
        assert_eq!(key(""), None);
    }

    #[test]
    fn modifiers_pick_the_side() {
        let none = Modifiers::default();
        let shift = Modifiers {
            shift: true,
            ..Default::default()
        };
        assert_eq!(pressed_modifier(none, shift), Some(Modifier::Shift));
        assert_eq!(pressed_modifier(shift, none), None);
        assert_eq!(
            modifier_name(Modifier::Shift, LEFT_SHIFT),
            Some("Left Shift")
        );
        assert_eq!(
            modifier_name(Modifier::Shift, RIGHT_SHIFT),
            Some("Right Shift")
        );
        assert_eq!(modifier_name(Modifier::Command, 0), Some("Left GUI"));
        assert_eq!(
            modifier_name(Modifier::Control, RIGHT_CONTROL),
            Some("Right Ctrl")
        );
        assert_eq!(modifier_name(Modifier::Function, 0), None);
    }

    #[test]
    fn labels() {
        assert_eq!(key_label(None), "—");
        assert_eq!(key_label(Some("")), "—");
        assert_eq!(key_label(Some("Left")), "←");
        assert_eq!(key_label(Some("Z")), "Z");
    }
}
