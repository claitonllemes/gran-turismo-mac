//! Report a Problem: the bug form on GitHub, opened with everything the launcher knows already typed in.
//!
//! The fields are those of `.github/ISSUE_TEMPLATE/bug_report.yml`, filled through the address by their `id`. GitHub
//! documents that for text fields only, so the form has no list to pick from. The logs' .zip cannot go through an
//! address: the launcher shows it in Finder and the player drags it to the form's upload field.
//! What goes into the address is in English, like the repository, and has already been through `logs::redact`.

use crate::updates::REPOSITORY;

/// GitHub answers a longer address with "414 URI Too Long"; it gives no number, 8 KB is the usual server limit.
const MAX_URL: usize = 7000;

/// A longer line is cut: Ninja repeats the whole link command, hundreds of objects, when it fails.
const MAX_LINE: usize = 240;

/// Which button was pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum About {
    /// The installation that failed.
    Installation,
    /// The game that stopped on its own.
    Game,
    /// Settings or the menu: only the player knows what it is.
    Other,
}

/// What goes into the form, besides the .zip.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub title: String,
    /// The start of "What happened", for the player to go on from.
    pub happened: String,
    /// The Mac, the app, the disc and the settings (`logs::details`).
    pub details: String,
    /// The end of the failed tool's or of the game's log.
    pub error: String,
}

impl Report {
    /// The form's address. An error that does not fit loses its first lines: the reason is at the end.
    pub fn url(&self) -> String {
        let base = format!(
            "{REPOSITORY}/issues/new?template=bug_report.yml&title={}&what-happened={}&details={}",
            encode(&self.title),
            encode(&self.happened),
            encode(self.details.trim())
        );
        let header = encode("\n\nerror:\n");
        let mut room = MAX_URL.saturating_sub(base.len() + header.len());
        let mut kept = Vec::new();
        for line in self.error.trim().lines().rev() {
            let line = encode(&format!("{}\n", shorten(line)));
            if line.len() > room {
                break;
            }
            room -= line.len();
            kept.push(line);
        }
        if kept.is_empty() {
            return base;
        }
        kept.reverse();
        format!("{base}{header}{}", kept.concat())
    }
}

fn shorten(line: &str) -> String {
    match line.char_indices().nth(MAX_LINE) {
        Some((end, _)) => format!("{} [...]", &line[..end]),
        None => line.to_string(),
    }
}

/// Percent-encoding for a query value.
fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 3 / 2);
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The names in the address are the form's: a renamed field would open empty.
    #[test]
    fn the_form_has_the_fields_the_address_fills() {
        let form = include_str!("../../.github/ISSUE_TEMPLATE/bug_report.yml");
        for id in ["what-happened", "details"] {
            assert!(form.contains(&format!("id: {id}\n")), "{id}");
            assert!(Report::default().url().contains(&format!("&{id}=")), "{id}");
        }
    }

    #[test]
    fn values_are_encoded() {
        let report = Report {
            title: "a&b #1".into(),
            details: "50% ção\n".into(),
            ..Report::default()
        };
        let url = report.url();
        assert!(url.contains("&title=a%26b%20%231&"), "{url}");
        assert!(url.ends_with("&details=50%25%20%C3%A7%C3%A3o"), "{url}");
    }

    /// As in #399: the link command is one huge line and the reason comes after it.
    #[test]
    fn a_long_error_keeps_its_end_and_fits() {
        let command = "obj/fn.o ".repeat(4000);
        let noise = "[1/330] CXX obj/part.o\n".repeat(400);
        let report = Report {
            details: "macOS: 26.2".into(),
            error: format!(
                "{noise}{command}\n  \"_OBJC_CLASS_$_Missing\"\nld: symbol(s) not found\n"
            ),
            ..Report::default()
        };
        let url = report.url();
        assert!(url.len() <= MAX_URL, "{}", url.len());
        assert!(url.contains("OBJC_CLASS_%24_Missing"));
        assert!(url.contains("%5B...%5D"), "the command is cut, not dropped");
        assert!(url.ends_with("ld%3A%20symbol%28s%29%20not%20found%0A"));
    }
}
