//! Loadable interface language.
//!
//! Every user-visible text of the program is looked up here instead of being
//! printed straight from the source. Language files live next to the executable
//! (`locales/ru.txt`, `locales/en.txt`) and are plain UTF-8 lines:
//!
//! ```text
//! # comment
//! Удалить=C:\...   (only the first '=' separates)
//! ```
//!
//! The key is the Russian source text, so a missing translation always falls
//! back to Russian and an incomplete file never breaks the program. Values use
//! `\n` for a line break, `\t` for a tab and `\\` for a backslash.
//!
//! `ru.txt` overrides the built-in Russian wording too, so texts can be fixed
//! without rebuilding the program.

use std::collections::HashMap;
use std::fmt::Display;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Language code and its name in that language.
pub const LANGUAGES: &[(&str, &str)] = &[("ru", "Русский"), ("en", "English")];

const DEFAULT_LANGUAGE: &str = "ru";

struct Loaded {
    code: String,
    /// Source text (already unescaped) -> translated text, leaked for `&'static str`.
    entries: HashMap<String, &'static str>,
}

static LANG: OnceLock<Loaded> = OnceLock::new();

/// Directory with the language files: `<exe dir>/locales`.
pub fn locales_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("locales")
}

/// Load `<dir>/<code>.txt`. A missing or broken file only means "use Russian".
///
/// Must be called once at startup, before the first window or console line.
pub fn init(dir: &Path, code: &str) {
    let code = if LANGUAGES.iter().any(|(c, _)| *c == code) {
        code.to_string()
    } else {
        DEFAULT_LANGUAGE.to_string()
    };
    let path = dir.join(format!("{code}.txt"));
    let entries = match std::fs::read_to_string(&path) {
        Ok(text) => parse(&text),
        Err(_) => HashMap::new(),
    };
    let _ = LANG.set(Loaded { code, entries });
}

/// Load the language stored in the settings file, from `<exe dir>/locales`.
pub fn init_for_exe(code: &str) {
    init(&locales_dir(), code);
}

/// Current language code; `ru` before [`init`] runs.
pub fn current_code() -> &'static str {
    LANG.get().map(|l| l.code.as_str()).unwrap_or(DEFAULT_LANGUAGE)
}

/// Is a language file loaded for this code (not just the fallback)?
pub fn is_loaded() -> bool {
    LANG.get().is_some()
}

/// Translate a source text. Unknown texts stay as they are (Russian).
pub fn translate(text: &'static str) -> &'static str {
    LANG.get()
        .and_then(|loaded| lookup(loaded, text))
        .unwrap_or(text)
}

fn lookup(loaded: &Loaded, text: &str) -> Option<&'static str> {
    loaded.entries.get(text).copied()
}

/// Translate a text that is not a `'static` literal (rule names, error strings
/// built at runtime). Falls back to the input.
pub fn translate_owned(text: &str) -> String {
    if let Some(loaded) = LANG.get() {
        if let Some(v) = loaded.entries.get(text) {
            return (*v).to_string();
        }
    }
    text.to_string()
}

/// Render a translated template with `{}`/`{0}` placeholders.
///
/// Only display formatting is supported; exotic specifiers fall back to the
/// plain value instead of breaking the message.
pub fn format(template: &str, args: &[&dyn Display]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let bytes = template.as_bytes();
    let mut i = 0;
    let mut next = 0usize;
    while i < bytes.len() {
        let c = template[i..].chars().next().unwrap_or('\0');
        if c == '{' {
            if template[i + 1..].starts_with('{') {
                out.push('{');
                i += 2;
                continue;
            }
            let close = match template[i + 1..].find('}') {
                Some(n) => i + 1 + n,
                None => {
                    out.push('{');
                    i += 1;
                    continue;
                }
            };
            let spec = &template[i + 1..close];
            let (index, rest) = placeholder_index(spec, next);
            if spec.is_empty() || spec.starts_with(':') {
                next += 1;
            }
            let value = args.get(index).map(|a| a.to_string()).unwrap_or_default();
            out.push_str(&apply_spec(&value, rest));
            i = close + 1;
            continue;
        }
        if c == '}' && template[i + 1..].starts_with('}') {
            out.push('}');
            i += 2;
            continue;
        }
        out.push(c);
        i += c.len_utf8();
    }
    out
}

/// Split `{0:.2}` into index and the part after `:`. A bare spec means the
/// next positional argument.
fn placeholder_index(spec: &str, next: usize) -> (usize, &str) {
    if spec.is_empty() {
        return (next, "");
    }
    let (head, rest) = match spec.split_once(':') {
        Some((h, r)) => (h, r),
        None => (spec, ""),
    };
    if head.is_empty() {
        (next, rest)
    } else if let Ok(n) = head.parse::<usize>() {
        (n, rest)
    } else {
        (next, rest)
    }
}

/// Width/alignment/precision for display values. Numbers are zero padded when
/// the spec asks for it, text is padded with spaces.
fn apply_spec(value: &str, spec: &str) -> String {
    if spec.is_empty() {
        return value.to_string();
    }
    // Debug/hex/binary and other trait-specific forms need the real argument
    // type; keep the plain value rather than print a wrong one.
    if spec
        .chars()
        .any(|c| matches!(c, '?' | 'x' | 'X' | 'o' | 'b' | 'e' | 'E' | '+' | '#'))
    {
        return value.to_string();
    }
    let (width, align, fill, precision) = parse_spec(spec);
    let mut text = value.to_string();
    if let Some(p) = precision {
        if p == 0 {
            text.clear();
        } else if text.chars().count() > p {
            text = text.chars().take(p).collect();
        }
    }
    if let Some(w) = width {
        let len = text.chars().count();
        if len < w {
            let pad = w - len;
            match align {
                '>' => {
                    let mut s = String::new();
                    for _ in 0..pad {
                        s.push(fill);
                    }
                    s.push_str(&text);
                    text = s;
                }
                '^' => {
                    let left = pad / 2;
                    let right = pad - left;
                    text = format!(
                        "{}{}{}",
                        fill.to_string().repeat(left),
                        text,
                        fill.to_string().repeat(right)
                    );
                }
                _ => {
                    for _ in 0..pad {
                        text.push(fill);
                    }
                }
            }
        }
    }
    text
}

/// `>8`, `08`, `.2`, `*>8`, `.2` etc. Returns width, alignment, fill, precision.
fn parse_spec(spec: &str) -> (Option<usize>, char, char, Option<usize>) {
    let mut chars = spec.chars().peekable();
    let mut fill = ' ';
    let mut align = '<';
    if let Some(c) = chars.peek().copied() {
        let mut clone = chars.clone();
        clone.next();
        if matches!(clone.peek(), Some('<') | Some('>') | Some('^')) {
            fill = c;
            chars.next();
        }
    }
    if let Some(c) = chars.peek().copied() {
        if matches!(c, '<' | '>' | '^') {
            align = c;
            chars.next();
        }
    }
    let mut width = None;
    let mut number = String::new();
    while let Some(c) = chars.peek().copied() {
        if c.is_ascii_digit() {
            number.push(c);
            chars.next();
        } else {
            break;
        }
    }
    if !number.is_empty() {
        width = number.parse().ok();
        if number.starts_with('0') {
            // `{:05}` zero pads on the left even for text values.
            fill = '0';
            align = '>';
        }
    }
    let mut precision = None;
    if chars.peek() == Some(&'.') {
        chars.next();
        let mut p = String::new();
        while let Some(c) = chars.peek().copied() {
            if c.is_ascii_digit() {
                p.push(c);
                chars.next();
            } else {
                break;
            }
        }
        precision = p.parse().ok();
    }
    (width, align, fill, precision)
}

/// Parse a language file into a map. Later lines win, comments (`#`) and empty
/// lines are skipped, `\n`, `\t`, `\\` are unescaped in keys and values.
pub fn parse(text: &str) -> HashMap<String, &'static str> {
    let mut out = HashMap::new();
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = split_entry(line) else {
            continue;
        };
        if key.is_empty() {
            continue;
        }
        let value: &'static str = Box::leak(value.into_boxed_str());
        out.insert(key, value);
    }
    out
}

/// Split a language line at the first unescaped `=`.
fn split_entry(line: &str) -> Option<(String, String)> {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'=' => {
                return Some((unescape(&line[..i]), unescape(&line[i + 1..])));
            }
            _ => i += 1,
        }
    }
    None
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('#') => out.push('#'),
            Some('=') => out.push('='),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// Translate a Russian source literal.
#[macro_export]
macro_rules! tr {
    ($text:literal) => {
        $crate::i18n::translate($text)
    };
}

/// Translate a template and substitute `{}`/`{0}` display arguments.
#[macro_export]
macro_rules! tf {
    ($tpl:literal $(, $arg:expr)* $(,)?) => {
        $crate::i18n::format(
            $crate::i18n::translate($tpl),
            &[$(&$arg as &dyn ::std::fmt::Display),*],
        )
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_translation_falls_back_to_russian() {
        assert_eq!(translate("Этого текста нет в файлах"), "Этого текста нет в файлах");
    }

    #[test]
    fn parse_handles_comments_equals_and_escapes() {
        let map = parse("# comment\n\nУдалить=Delete\nСтрока=one\\ntwo\nРавно=a=b\n");
        assert_eq!(map.get("Удалить"), Some(&"Delete"));
        assert_eq!(map.get("Строка"), Some(&"one\ntwo"));
        assert_eq!(map.get("Равно"), Some(&"a=b"));
    }

    #[test]
    fn format_substitutes_positional_and_escaped_braces() {
        let a = 7;
        let b = "файлов";
        assert_eq!(format("Удалено {} {}", &[&a, &b]), "Удалено 7 файлов");
        assert_eq!(format("{{литерал}} {}", &[&a]), "{литерал} 7");
        assert_eq!(format("нулевой {0}, снова {0}", &[&a]), "нулевой 7, снова 7");
    }

    #[test]
    fn format_applies_width_and_precision_safely() {
        let s = "abc";
        let n = 12;
        assert_eq!(format("[{:>5}]", &[&s]), "[  abc]");
        assert_eq!(format("[{:<5}]", &[&s]), "[abc  ]");
        assert_eq!(format("[{:05}]", &[&n]), "[00012]");
        // Precision on text truncates; numbers are not misformatted silently.
        assert_eq!(format("{:.2}", &[&s]), "ab");
        assert_eq!(format("{:?}", &[&s]), "abc");
    }

    #[test]
    fn lookup_uses_map_and_falls_back() {
        // Built directly instead of touching the global language: other tests
        // assert Russian messages and must not see a switched language.
        let loaded = Loaded {
            code: "en".to_string(),
            entries: parse("Удалить=Delete\n"),
        };
        assert_eq!(lookup(&loaded, "Удалить"), Some("Delete"));
        assert_eq!(lookup(&loaded, "Нет перевода"), None);
    }

    #[test]
    fn shipped_language_files_are_complete() {
        let ru_text = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/locales/ru.txt"
        ));
        let en_text = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/locales/en.txt"
        ));
        let ru = parse(ru_text);
        let en = parse(en_text);
        assert!(ru.len() > 1200, "русских строк слишком мало: {}", ru.len());
        let missing: Vec<&String> = ru.keys().filter(|key| !en.contains_key(*key)).collect();
        assert!(missing.is_empty(), "нет английского перевода: {missing:?}");
        let placeholder = |text: &str| {
            let mut found: Vec<String> = text
                .split('{')
                .skip(1)
                .filter_map(|part| part.split_once('}').map(|(head, _)| head.to_string()))
                .filter(|head| head.chars().all(|c| c.is_ascii_digit()))
                .collect();
            found.sort();
            found
        };
        for (key, value) in &ru {
            assert!(!value.is_empty(), "пустой перевод для {key:?}");
            let english = en.get(key).expect("ключ проверен выше");
            assert_eq!(
                placeholder(key),
                placeholder(english),
                "разное число подстановок у {key:?}"
            );
        }
    }
}
