//! Import of settings profiles saved by the second project (Win-10-Tweaker).
//!
//! Its profile is a small JSON file with the identifiers of enabled settings:
//!
//! ```json
//! { "version": 1, "tweaks": ["PRIV-01", "UI-08"] }
//! ```
//!
//! Only identifiers are stored there, and that is exactly what this program uses
//! too, so an import is a mapping job rather than a conversion of registry values:
//!
//! * an identifier this build knows becomes a ticked row of a `[tweaks]` preset
//!   section, and the values are read from the current machine when it is applied;
//! * an identifier this build does not know is *reported*, never guessed and never
//!   silently dropped — otherwise "12 settings imported" could quietly mean 3;
//! * duplicates are written once, because the same identifier twice is still one
//!   change (this is what `equivalent_settings_write_once` checks).
//!
//! Nothing here touches the registry: preparing an import only builds a preset.
//!
//! The JSON reader is deliberately small: the profile format has one object with
//! scalar fields and one array of strings. Anything else is rejected with a
//! readable reason instead of being half-understood. No new dependency is pulled
//! into the program for this.

use dism_rules::tweaks::TweakDef;

use crate::presets::{Preset, Section, Tab};

/// Identifier written by the second project: `PRIV-01`, `SVC-02`, `UI-08`.
pub fn is_profile_id(text: &str) -> bool {
    let text = text.trim();
    let Some((prefix, number)) = text.split_once('-') else {
        return false;
    };
    !prefix.is_empty()
        && prefix.chars().all(|ch| ch.is_ascii_uppercase())
        && number.len() >= 2
        && number.chars().all(|ch| ch.is_ascii_digit())
}

/// What a profile file contained.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ProfileIds {
    pub version: u32,
    /// Identifiers in the order they appear in the file, duplicates removed.
    pub ids: Vec<String>,
}

/// Read identifiers from a profile file.
pub fn parse_profile(text: &str) -> Result<ProfileIds, String> {
    let json = parse_json(text.trim())?;
    let Json::Object(fields) = json else {
        return Err(dism_rules::tr!("ожидался объект JSON").to_string());
    };
    let mut version = 1u32;
    let mut tweaks: Option<Vec<String>> = None;
    for (key, value) in fields {
        match key.as_str() {
            "version" => {
                let Json::Number(number) = value else {
                    return Err(dism_rules::tr!("поле version должно быть числом").to_string());
                };
                if number < 0.0 || number.fract() != 0.0 {
                    return Err(dism_rules::tf!("непонятная версия профиля: {0}", format!("{:}", number)));
                }
                if number > 1.0 {
                    return Err(dism_rules::tf!("профиль версии {0} новее, чем умеет эта программа (1)", format!("{:}", number)));
                }
                version = number as u32;
            }
            "tweaks" => {
                let Json::Array(items) = value else {
                    return Err(dism_rules::tr!("поле tweaks должно быть списком").to_string());
                };
                let mut ids: Vec<String> = Vec::new();
                for item in items {
                    let Json::String(id) = item else {
                        return Err(dism_rules::tr!("в списке tweaks должны быть только строки").to_string());
                    };
                    let id = id.trim();
                    if id.is_empty() {
                        continue;
                    }
                    if !ids.iter().any(|seen| seen.eq_ignore_ascii_case(id)) {
                        ids.push(id.to_string());
                    }
                }
                tweaks = Some(ids);
            }
            // A newer version may add fields; not understanding one is fine while
            // the fields that matter are present and readable.
            _ => {}
        }
    }
    let ids = tweaks.ok_or_else(|| dism_rules::tr!("в профиле нет списка tweaks").to_string())?;
    if ids.is_empty() {
        return Err(dism_rules::tr!("профиль пуст: в нём нет ни одной настройки").to_string());
    }
    Ok(ProfileIds { version, ids })
}

/// Result of mapping a profile onto the settings this build has.
#[derive(Clone, Debug)]
pub struct Import {
    /// Ready to save preset: the known identifiers, once each.
    pub preset: Preset,
    /// Identifiers this build knows, in the catalogue's spelling.
    pub known: Vec<String>,
    /// Identifiers this build does not have, as they were written in the file.
    pub unknown: Vec<String>,
}

impl Import {
    pub fn is_empty(&self) -> bool {
        self.known.is_empty()
    }

    /// Short line for the log and the result window.
    pub fn summary(&self) -> String {
        let mut text = dism_rules::tf!("настроек в профиле: {0}, из них знакомы этой версии: {1}", format!("{:}", self.known.len() + self.unknown.len()), format!("{:}", self.known.len()));
        if !self.unknown.is_empty() {
            text.push_str(&dism_rules::tf!(", не перенесены: {0}", format!("{:}", self.unknown.len())));
        }
        text
    }
}

/// Map profile identifiers onto the loaded catalogue.
///
/// Preparing never writes: it builds a preset section with the known identifiers.
/// Choosing names for the unknown ones would mean guessing what the original
/// setting did, so they stay in [`Import::unknown`].
pub fn prepare(ids: &[String], catalog: &[TweakDef]) -> Import {
    let mut preset = Preset::single(Section::new(Tab::Tweaks));
    let mut known: Vec<String> = Vec::new();
    let mut unknown: Vec<String> = Vec::new();
    for id in ids {
        let id = id.trim();
        if id.is_empty() {
            continue;
        }
        if let Some(def) = catalog
            .iter()
            .find(|def| def.id.eq_ignore_ascii_case(id))
        {
            if known.iter().any(|seen| seen == def.id) {
                continue;
            }
            known.push(def.id.to_string());
            preset
                .section_mut(Tab::Tweaks)
                .ticks
                .push(def.id.to_string());
        } else if !unknown.iter().any(|seen| seen.eq_ignore_ascii_case(id)) {
            unknown.push(id.to_string());
        }
    }
    Import {
        preset,
        known,
        unknown,
    }
}

/// One parsed JSON value. Only what the profile format needs.
#[derive(Clone, PartialEq, Debug)]
enum Json {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

struct Reader<'a> {
    text: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn new(text: &'a str) -> Reader<'a> {
        Reader {
            text: text.as_bytes(),
            at: 0,
        }
    }

    fn skip_space(&mut self) {
        while let Some(ch) = self.text.get(self.at) {
            if matches!(ch, b' ' | b'\t' | b'\r' | b'\n') {
                self.at += 1;
            } else {
                break;
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.text.get(self.at).copied()
    }

    fn expect(&mut self, byte: u8) -> Result<(), String> {
        self.skip_space();
        if self.peek() == Some(byte) {
            self.at += 1;
            Ok(())
        } else {
            Err(dism_rules::tf!("ожидался символ «{0}»", format!("{:}", byte as char)))
        }
    }

    fn value(&mut self) -> Result<Json, String> {
        self.skip_space();
        match self.peek() {
            Some(b'{') => self.object(),
            Some(b'[') => self.array(),
            Some(b'"') => self.string().map(Json::String),
            Some(b't') => {
                self.word("true")?;
                Ok(Json::Bool(true))
            }
            Some(b'f') => {
                self.word("false")?;
                Ok(Json::Bool(false))
            }
            Some(b'n') => {
                self.word("null")?;
                Ok(Json::Null)
            }
            Some(ch) if ch == b'-' || ch.is_ascii_digit() => self.number(),
            _ => Err(dism_rules::tr!("непонятное значение в JSON").to_string()),
        }
    }

    fn word(&mut self, wanted: &str) -> Result<(), String> {
        let bytes = wanted.as_bytes();
        let end = self.at + bytes.len();
        if self.text.len() >= end && &self.text[self.at..end] == bytes {
            self.at = end;
            Ok(())
        } else {
            Err(dism_rules::tf!("ожидалось «{0}»", format!("{:}", wanted)))
        }
    }

    fn number(&mut self) -> Result<Json, String> {
        let start = self.at;
        if self.peek() == Some(b'-') {
            self.at += 1;
        }
        let mut digits = 0usize;
        while let Some(ch) = self.peek() {
            if ch.is_ascii_digit() {
                self.at += 1;
                digits += 1;
            } else if ch == b'.' || ch == b'e' || ch == b'E' || ch == b'+' || ch == b'-' {
                self.at += 1;
            } else {
                break;
            }
        }
        if digits == 0 {
            return Err(dism_rules::tr!("непонятное число в JSON").to_string());
        }
        let text = std::str::from_utf8(&self.text[start..self.at])
            .map_err(|_| dism_rules::tr!("непонятное число в JSON").to_string())?;
        text.parse::<f64>()
            .map(Json::Number)
            .map_err(|_| dism_rules::tf!("непонятное число: {0}", format!("{:}", text)))
    }

    fn string(&mut self) -> Result<String, String> {
        self.expect(b'"')?;
        let mut out = String::new();
        loop {
            let Some(ch) = self.peek() else {
                return Err(dism_rules::tr!("строка оборвалась до кавычки").to_string());
            };
            self.at += 1;
            match ch {
                b'"' => return Ok(out),
                b'\\' => {
                    let Some(escaped) = self.peek() else {
                        return Err(dism_rules::tr!("строка оборвалась на обратной косой черте").to_string());
                    };
                    self.at += 1;
                    match escaped {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let hex = self.text.get(self.at..self.at + 4).ok_or_else(|| {
                                dism_rules::tr!("в \\u не хватает четырёх знаков").to_string()
                            })?;
                            let hex = std::str::from_utf8(hex)
                                .map_err(|_| dism_rules::tr!("непонятный \\u").to_string())?;
                            let code = u32::from_str_radix(hex, 16)
                                .map_err(|_| dism_rules::tf!("непонятный \\u{0}", format!("{:}", hex)))?;
                            out.push(char::from_u32(code).unwrap_or('\u{fffd}'));
                            self.at += 4;
                        }
                        other => {
                            return Err(dism_rules::tf!("непонятное экранирование \\{0}", format!("{:}", other as char)))
                        }
                    }
                }
                _ => out.push(ch as char),
            }
        }
    }

    fn array(&mut self) -> Result<Json, String> {
        self.expect(b'[')?;
        let mut items = Vec::new();
        self.skip_space();
        if self.peek() == Some(b']') {
            self.at += 1;
            return Ok(Json::Array(items));
        }
        loop {
            items.push(self.value()?);
            self.skip_space();
            match self.peek() {
                Some(b',') => self.at += 1,
                Some(b']') => {
                    self.at += 1;
                    return Ok(Json::Array(items));
                }
                _ => return Err(dism_rules::tr!("ожидалась запятая или конец списка").to_string()),
            }
        }
    }

    fn object(&mut self) -> Result<Json, String> {
        self.expect(b'{')?;
        let mut fields = Vec::new();
        self.skip_space();
        if self.peek() == Some(b'}') {
            self.at += 1;
            return Ok(Json::Object(fields));
        }
        loop {
            self.skip_space();
            let key = self.string()?;
            self.expect(b':')?;
            let value = self.value()?;
            fields.push((key, value));
            self.skip_space();
            match self.peek() {
                Some(b',') => self.at += 1,
                Some(b'}') => {
                    self.at += 1;
                    return Ok(Json::Object(fields));
                }
                _ => return Err(dism_rules::tr!("ожидалась запятая или конец объекта").to_string()),
            }
        }
    }
}

/// Parse a whole JSON document; trailing garbage is an error, not ignored.
fn parse_json(text: &str) -> Result<Json, String> {
    if text.is_empty() {
        return Err(dism_rules::tr!("пустой файл").to_string());
    }
    let mut reader = Reader::new(text);
    let value = reader.value()?;
    reader.skip_space();
    if reader.at != text.len() {
        return Err(dism_rules::tr!("после конца JSON есть лишний текст").to_string());
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dism_rules::tweaks::catalog;

    #[test]
    fn a_profile_yields_its_identifiers() {
        let ids = parse_profile(r#"{"version":1,"tweaks":["PRIV-01","UI-08"]}"#).expect("профиль");
        assert_eq!(ids.version, 1);
        assert_eq!(ids.ids, vec!["PRIV-01", "UI-08"]);
    }

    #[test]
    fn duplicate_identifiers_are_written_once() {
        // The same identifier twice is still one change.
        let ids = parse_profile(r#"{"tweaks":["PRIV-01","priv-01","PRIV-01"]}"#).expect("профиль");
        assert_eq!(ids.ids, vec!["PRIV-01"]);
        let import = prepare(&ids.ids, &catalog());
        assert_eq!(import.known, vec!["PRIV-01"]);
        assert_eq!(import.preset.section(Tab::Tweaks).unwrap().ticks.len(), 1);
    }

    #[test]
    fn unknown_identifiers_are_reported_not_planned() {
        let ids = parse_profile(r#"{"tweaks":["PRIV-01","SVC-02","PRIV-99"]}"#).expect("профиль");
        let import = prepare(&ids.ids, &catalog());
        assert_eq!(import.known, vec!["PRIV-01"]);
        assert_eq!(import.unknown, vec!["SVC-02", "PRIV-99"]);
        let section = import.preset.section(Tab::Tweaks).expect("раздел");
        assert_eq!(section.ticks, vec!["PRIV-01"]);
        assert!(import.summary().contains("не перенесены: 2"), "{}", import.summary());
    }

    #[test]
    fn an_import_only_prepares_a_preset_and_does_not_apply_anything() {
        let ids = parse_profile(r#"{"version":1,"tweaks":["UI-08"]}"#).expect("профиль");
        let import = prepare(&ids.ids, &catalog());
        assert!(!import.is_empty());
        // The result is a preset section with a tick, nothing else: applying it is
        // a separate, confirmed action.
        assert_eq!(import.preset.sections.len(), 1);
        assert_eq!(import.preset.sections[0].tab, Tab::Tweaks);
        assert_eq!(import.preset.sections[0].mode, crate::presets::Mode::Black);
    }

    #[test]
    fn a_profile_with_no_known_settings_is_reported_as_such() {
        let ids = parse_profile(r#"{"tweaks":["SVC-02","SVC-03"]}"#).expect("профиль");
        let import = prepare(&ids.ids, &catalog());
        assert!(import.is_empty());
        assert_eq!(import.unknown.len(), 2);
        assert!(import.summary().contains("не перенесены: 2"));
    }

    #[test]
    fn broken_or_empty_profiles_are_rejected_with_a_reason() {
        assert!(parse_profile("{oops").is_err());
        assert!(parse_profile("").is_err());
        assert!(parse_profile(r#"{"tweaks":[]}"#).is_err());
        assert!(parse_profile(r#"{"version":1}"#).is_err());
        assert!(parse_profile(r#"{"version":99,"tweaks":["PRIV-01"]}"#).is_err());
        assert!(parse_profile(r#"{"tweaks":"PRIV-01"}"#).is_err());
        assert!(parse_profile(r#"{"tweaks":[1,2]}"#).is_err());
        // Trailing garbage is a broken file, not "mostly fine".
        assert!(parse_profile(r#"{"tweaks":["PRIV-01"]} oops"#).is_err());
    }

    #[test]
    fn unknown_fields_of_a_newer_profile_are_ignored() {
        // A newer version may add fields; the ones that matter still read.
        let ids = parse_profile(
            r#"{"version":1,"saved_at":"2026-11-27","tweaks":["PRIV-01"],"extra":{"a":1}}"#,
        )
        .expect("профиль");
        assert_eq!(ids.ids, vec!["PRIV-01"]);
    }

    #[test]
    fn identifiers_are_recognised_by_shape() {
        assert!(is_profile_id("PRIV-01"));
        assert!(is_profile_id("UI-08"));
        assert!(!is_profile_id("7-Zip"));
        assert!(!is_profile_id("priv-01"));
        assert!(!is_profile_id("PRIV"));
        assert!(!is_profile_id("PRIV-1"));
    }
}
