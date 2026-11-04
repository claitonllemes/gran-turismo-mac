//! Padrões de nome de arquivo com `*` e `?`, sem diferenciar maiúsculas.
//! `*` também atravessa `/`, como no `fnmatch` do Python.

pub fn matches(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.to_uppercase().chars().collect();
    let text: Vec<char> = text.to_uppercase().chars().collect();
    let (mut p, mut t) = (0, 0);
    let mut star = None;
    while t < text.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == text[t]) {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some((p, t));
            p += 1;
        } else if let Some((star_p, star_t)) = star {
            p = star_p + 1;
            t = star_t + 1;
            star = Some((star_p, star_t + 1));
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|&c| c == '*')
}

#[cfg(test)]
mod tests {
    use super::matches;

    #[test]
    fn literal_is_case_insensitive() {
        assert!(matches("system.cnf", "SYSTEM.CNF"));
        assert!(!matches("SYSTEM.CNF", "SYSTEM.CN"));
        assert!(!matches("SYSTEM.CN", "SYSTEM.CNF"));
    }

    #[test]
    fn wildcards() {
        assert!(matches("*.GT4", "CORE.GT4"));
        assert!(matches("SC??_*", "SCUS_973.28"));
        assert!(matches("*", "A/B/C"));
        assert!(matches("A/*/C", "A/B/X/C"));
        assert!(matches("*CORE*", "CORE"));
        assert!(!matches("*.GT4", "CORE.GT5"));
        assert!(!matches("?", ""));
    }
}
