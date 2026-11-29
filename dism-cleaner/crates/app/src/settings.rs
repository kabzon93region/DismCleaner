//! Program settings stored per user.
//!
//! Only what must survive a restart lives here: today that is the interface
//! language. The file is `%LOCALAPPDATA%\DismCleaner\settings.ini`, the same
//! per-user folder that keeps presets and logs; uninstalling does not remove it.

use std::io;
use std::path::PathBuf;

use dism_rules::i18n;

/// Settings of the program itself (not Windows tweaks).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Language code such as `ru` or `en`.
    pub language: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            language: "ru".to_string(),
        }
    }
}

/// Where the settings file lives.
pub fn file_path() -> PathBuf {
    crate::installer::user_data_dir().join("settings.ini")
}

/// Read settings; a missing or broken file means defaults.
pub fn load() -> Settings {
    match std::fs::read_to_string(file_path()) {
        Ok(text) => parse(&text),
        Err(_) => Settings::default(),
    }
}

/// Read just the language code.
pub fn language() -> String {
    load().language
}

/// Save the language choice. Kept separate from Windows tweaks: this is only
/// read at the next start, so no system change happens here.
pub fn set_language(code: &str) -> io::Result<()> {
    let mut settings = load();
    if i18n::LANGUAGES.iter().any(|(c, _)| *c == code) {
        settings.language = code.to_string();
    }
    save(&settings)
}

/// Write settings atomically enough for a small preferences file.
pub fn save(settings: &Settings) -> io::Result<()> {
    let path = file_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text = format!("language={}\n", settings.language);
    std::fs::write(path, text)
}

fn parse(text: &str) -> Settings {
    let mut settings = Settings::default();
    for line in text.lines() {
        let Some((key, value)) = line.trim().split_once('=') else {
            continue;
        };
        if key.trim().eq_ignore_ascii_case("language") {
            let value = value.trim();
            if i18n::LANGUAGES.iter().any(|(c, _)| *c == value) {
                settings.language = value.to_string();
            }
        }
    }
    settings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_or_unknown_language_means_russian() {
        assert_eq!(parse("").language, "ru");
        assert_eq!(parse("language=xx").language, "ru");
        assert_eq!(parse("language=en").language, "en");
        assert_eq!(parse("  language = en  \n").language, "en");
    }

    #[test]
    fn round_trip_keeps_language() {
        let text = format!("language={}\n", Settings::default().language);
        assert_eq!(parse(&text).language, "ru");
    }
}
