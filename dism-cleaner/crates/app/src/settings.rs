//! Program settings stored per user.
//!
//! Only what must survive a restart lives here: the interface language and the
//! theme. The file is `%LOCALAPPDATA%\DismCleaner\settings.ini`, the same
//! per-user folder that keeps presets and logs; uninstalling does not remove it.

use std::io;
use std::path::PathBuf;

use dism_rules::i18n;

/// Settings of the program itself (not Windows tweaks).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Language code such as `ru` or `en`.
    pub language: String,
    /// Theme code: `system`, `light` or `dark`.
    pub theme: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            language: "ru".to_string(),
            theme: "system".to_string(),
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

/// Read just the theme code.
pub fn theme() -> String {
    load().theme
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

/// Save the theme choice. Unlike the language it is applied at once.
pub fn set_theme(code: &str) -> io::Result<()> {
    let mut settings = load();
    settings.theme = crate::theme::ThemeChoice::from_code(code).code().to_string();
    save(&settings)
}

/// Write settings atomically enough for a small preferences file.
pub fn save(settings: &Settings) -> io::Result<()> {
    let path = file_path();
    if let Some(parent) = path.parent() {
        if let Err(error) = std::fs::create_dir_all(parent) {
            note_write_error(&path, &error);
            return Err(error);
        }
    }
    let text = format!("language={}\ntheme={}\n", settings.language, settings.theme);
    let result = std::fs::write(&path, text);
    if let Err(error) = &result {
        note_write_error(&path, error);
    }
    result
}

/// A refused write is invisible in the interface beyond a short note, so the
/// full path and the system reason go to the program log.
fn note_write_error(path: &std::path::Path, error: &io::Error) {
    crate::logging::warn(dism_rules::tf!(
        "не удалось записать настройки: {0} ({1})",
        format!("{}", path.display()),
        format!("{error}")
    ));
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
        } else if key.trim().eq_ignore_ascii_case("theme") {
            settings.theme = crate::theme::ThemeChoice::from_code(value.trim())
                .code()
                .to_string();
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
    fn theme_defaults_to_system_and_unknown_means_system() {
        assert_eq!(parse("").theme, "system");
        assert_eq!(parse("theme=neon").theme, "system");
        assert_eq!(parse("theme=dark").theme, "dark");
        assert_eq!(parse("theme=light").theme, "light");
        assert_eq!(parse(" THEME = Dark \n").theme, "dark");
    }

    #[test]
    fn round_trip_keeps_both_settings() {
        let settings = Settings {
            language: "en".to_string(),
            theme: "light".to_string(),
        };
        let text = format!(
            "language={}\ntheme={}\n",
            settings.language, settings.theme
        );
        assert_eq!(parse(&text), settings);
    }
}
