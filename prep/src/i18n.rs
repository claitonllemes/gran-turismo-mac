//! Two languages: Portuguese and English, chosen once per process.
//!
//! The launcher picks from the macOS preferred languages and calls [`set`];
//! the `prep` command line and the tests fall back to the environment.
//! `GT4_LANG=pt` or `GT4_LANG=en` forces one.
//!
//! Text goes through [`t`] for plain strings and [`tr!`](crate::tr) for
//! formatted ones, with the Portuguese first and the English second.

use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Pt,
    En,
}

/// 0 while nobody chose: the first [`lang`] reads the environment.
static LANG: AtomicU8 = AtomicU8::new(0);

pub fn set(lang: Lang) {
    LANG.store(
        match lang {
            Lang::Pt => 1,
            Lang::En => 2,
        },
        Ordering::Relaxed,
    );
}

pub fn lang() -> Lang {
    match LANG.load(Ordering::Relaxed) {
        1 => Lang::Pt,
        2 => Lang::En,
        _ => {
            let lang = from_env();
            set(lang);
            lang
        }
    }
}

pub fn en() -> bool {
    lang() == Lang::En
}

/// The Portuguese or the English text.
pub fn t(pt: &'static str, en: &'static str) -> &'static str {
    if self::en() { en } else { pt }
}

/// `GT4_LANG` when set; otherwise the first of `LC_ALL`, `LC_MESSAGES` and
/// `LANG` that is set.
pub fn from_env() -> Lang {
    if let Some(forced) = forced() {
        return forced;
    }
    let tags: Vec<String> = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .filter(|value| !value.is_empty() && value != "C" && value != "POSIX")
        .collect();
    from_tags(tags.iter().map(String::as_str))
}

/// `GT4_LANG`, if it names one of the two languages.
pub fn forced() -> Option<Lang> {
    parse(&std::env::var("GT4_LANG").ok()?)
}

/// The first tag in Portuguese or English, in order of preference
/// (`["fr-FR", "pt-BR", "en-US"]` is Portuguese). English when none is.
pub fn from_tags<'a>(tags: impl IntoIterator<Item = &'a str>) -> Lang {
    tags.into_iter().find_map(parse).unwrap_or(Lang::En)
}

fn parse(tag: &str) -> Option<Lang> {
    let tag = tag.trim().to_ascii_lowercase();
    if tag.starts_with("pt") {
        Some(Lang::Pt)
    } else if tag.starts_with("en") {
        Some(Lang::En)
    } else {
        None
    }
}

/// `format!` in the language of the process: `tr!("{n} funções", "{n}
/// functions")`. Arguments after the two strings go to both.
#[macro_export]
macro_rules! tr {
    ($pt:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        if $crate::i18n::en() {
            format!($en $(, $arg)*)
        } else {
            format!($pt $(, $arg)*)
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_known_language_wins() {
        assert_eq!(from_tags(["fr-FR", "pt-BR", "en-US"]), Lang::Pt);
        assert_eq!(from_tags(["en-US", "pt-BR"]), Lang::En);
        assert_eq!(from_tags(["pt_BR.UTF-8"]), Lang::Pt);
        assert_eq!(from_tags(["de-DE"]), Lang::En);
        assert_eq!(from_tags([]), Lang::En);
    }

    #[test]
    fn tr_captures_names_from_the_call_site() {
        let n = 3;
        let text = tr!("{n} funções", "{n} functions");
        assert!(text == "3 funções" || text == "3 functions");
    }
}
