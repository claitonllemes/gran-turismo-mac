//! Teclas da tela Controles: o nome que o GPUI dá à tecla vira o nome de
//! scancode do SDL, que é o que o `gt4-run --controls` lê.
//!
//! O GPUI entrega `Keystroke.key` ("a", "enter", "left"), não a posição da
//! tecla; os nomes abaixo supõem o teclado americano, como os do SDL.

/// Nome do GPUI → nome do SDL. Esc e F11 não entram: Esc cancela a captura e
/// F11 fica para a tela cheia do jogo.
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

/// Os símbolos do teclado americano; com Shift o GPUI manda o caractere de
/// cima ("!" no lugar de "1"), que volta para a tecla.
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

/// Uma tecla modificadora. Sozinha ela não gera `KeyDownEvent` no GPUI, só
/// `ModifiersChangedEvent`, sem dizer o lado.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Modifier {
    Shift,
    Control,
    Alt,
    Command,
    Function,
}

/// A modificadora que acabou de descer, comparando o antes e o depois.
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

// Bits de lado em `CGEventFlags` (`NX_DEVICE*KEYMASK`, em IOLLEvent.h).
const LEFT_CONTROL: u64 = 0x0001;
const LEFT_SHIFT: u64 = 0x0002;
const RIGHT_SHIFT: u64 = 0x0004;
const LEFT_COMMAND: u64 = 0x0008;
const RIGHT_COMMAND: u64 = 0x0010;
const LEFT_ALT: u64 = 0x0020;
const RIGHT_ALT: u64 = 0x0040;
const RIGHT_CONTROL: u64 = 0x2000;

/// O nome do SDL da modificadora; o lado vem dos bits de `flags`. Sem o bit
/// do lado direito, fica o esquerdo. A tecla fn não tem nome no SDL.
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

/// As modificadoras apertadas agora, com o lado (`kCGEventSourceStateHIDSystemState`).
pub fn device_flags() -> u64 {
    // SAFETY: só lê o estado do teclado; não há ponteiros.
    unsafe { CGEventSourceFlagsState(1) }
}

/// Como a tecla aparece na tela.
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
        // As teclas padrão do `gt4-run` saem iguais.
        for (_, default, _) in crate::settings::BUTTONS {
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
