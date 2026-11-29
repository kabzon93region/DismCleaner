//! Minimal wildcard matcher: `*` (any run) and `?` (single char).
//! Windows semantics, so matching is case-insensitive.

pub fn has_wildcard(s: &str) -> bool {
    s.contains('*') || s.contains('?')
}

/// Case-insensitive wildcard match.
pub fn matches(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().flat_map(|c| c.to_lowercase()).collect();
    let mut t: Vec<char> = text.chars().flat_map(|c| c.to_lowercase()).collect();
    // Trim trailing separators from the candidate; rules rarely rely on them.
    while matches!(t.last(), Some('\\') | Some('/')) {
        t.pop();
    }
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_pi, mut star_ti) = (usize::MAX, 0usize);

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_pi = pi;
            star_ti = ti;
            pi += 1;
        } else if star_pi != usize::MAX {
            pi = star_pi + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Exact match when the pattern has no wildcard, wildcard match otherwise.
pub fn matches_pattern(pattern: &str, text: &str) -> bool {
    if has_wildcard(pattern) {
        matches(pattern, text)
    } else {
        // Exact comparison ignoring case, trailing separators and case only.
        let a = pattern.trim_end_matches(['\\', '/']);
        let b = text.trim_end_matches(['\\', '/']);
        a.eq_ignore_ascii_case(b) || a.to_lowercase() == b.to_lowercase()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn star_matches_anything() {
        assert!(matches("*", "anything"));
        assert!(matches("*.log", "report.LOG"));
        assert!(matches("Windows.old*", "Windows.old"));
        assert!(matches("Windows.old*", "Windows.old.000"));
        assert!(matches("*log.txt", "mylog.txt"));
    }

    #[test]
    fn question_mark_is_single_char() {
        assert!(matches("a?c", "abc"));
        assert!(!matches("a?c", "abbc"));
    }

    #[test]
    fn middle_wildcards() {
        assert!(matches("Microsoft\\Windows\\*.log", "Microsoft\\Windows\\a.log"));
        assert!(matches("jre*.*.*_*", "jre1.8.0_311"));
        assert!(!matches("*.bak", "file.txt"));
    }

    #[test]
    fn exact_when_no_wildcard() {
        assert!(matches_pattern("Temp", "temp"));
        assert!(matches_pattern("Temp", "Temp\\"));
        assert!(!matches_pattern("Temp", "Temporary"));
    }

    #[test]
    fn brace_pattern_is_literal() {
        // `{*}` appears in Data.xml; `*` inside must still work as wildcard.
        assert!(matches("{*}", "{1234-5678}"));
    }
}
