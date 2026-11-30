//! Rule engine for a Dism++-compatible cleaner.
//!
//! The crate is deliberately UI-free: it parses `Data.xml`, evaluates
//! `<Applicable>` conditions against the real machine and executes the actions
//! it understands (`General`, registry operations, `ExplorerNotify`,
//! `SetServiceStart`). Native engines (`Custom`) are recognised, reported and
//! deliberately not executed yet.
//!
//! ```no_run
//! use dism_rules::{load, Engine, WinProbe};
//! use std::sync::atomic::AtomicBool;
//!
//! let loaded = load(std::path::Path::new("assets/Data.xml"), Some(std::path::Path::new("assets/ru.xml"))).unwrap();
//! let probe = WinProbe::new(std::env::current_exe().unwrap().parent().unwrap().to_path_buf());
//! let cancel = AtomicBool::new(false);
//! let engine = Engine::new(&loaded.rules, &probe, &cancel);
//! let items: Vec<_> = loaded.rules.cleanup.iter().collect();
//! let results = engine.run(&items, true, &mut |_done, _name| {});
//! println!("{} правил обработано", results.len());
//! ```

pub mod actions;
pub mod apps;
pub mod autostart;
pub mod appx;
pub mod cond;
pub mod dism;
pub mod dism_cli;
pub mod engine;
pub mod engines;
pub mod engines_extra;
pub mod features;
pub mod guard;
pub mod hash;
pub mod i18n;
pub mod lang;
pub mod model;
pub mod optimize;
pub mod parse;
pub mod paths;
pub mod services;
pub mod tweaks;
pub mod updates;
pub mod wildcard;
pub mod winapi;

pub use cond::{SysProbe, WinProbe};
pub use engine::{drive_label, drives_of, drives_text, Engine, ItemResult, ItemStatus, Totals};
pub use lang::Lang;
pub use model::{CleanItem, RuleSet, Scan};

use std::path::Path;

/// Everything needed to drive the UI.
pub struct Loaded {
    pub rules: RuleSet,
    pub lang: Lang,
}

/// Load rules (and optionally a language file) from disk.
pub fn load(data_xml: &Path, lang_xml: Option<&Path>) -> Result<Loaded, String> {
    let xml = std::fs::read_to_string(data_xml)
        .map_err(|e| crate::tf!("не удалось прочитать {0}: {1}", format!("{:}", data_xml.display()), format!("{:}", e)))?;
    let lang = match lang_xml {
        Some(p) => match std::fs::read_to_string(p) {
            Ok(text) => Lang::parse(&text, &p.file_stem().unwrap_or_default().to_string_lossy()),
            Err(_) => Lang::empty(),
        },
        None => Lang::empty(),
    };
    let rules = parse::parse_ruleset(&xml, &lang)?;
    Ok(Loaded { rules, lang })
}

/// Parse from memory (used by tests and by the embedded fallback).
pub fn load_str(xml: &str, lang: Option<(&str, &str)>) -> Result<Loaded, String> {
    let lang = match lang {
        Some((text, name)) => Lang::parse(text, name),
        None => Lang::empty(),
    };
    let rules = parse::parse_ruleset(xml, &lang)?;
    Ok(Loaded { rules, lang })
}

/// Human readable size, e.g. `1.4 ГБ`.
pub fn human_bytes(bytes: u64) -> String {
    let units = [crate::tr!("Б"), crate::tr!("КБ"), crate::tr!("МБ"), crate::tr!("ГБ"), crate::tr!("ТБ")];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < units.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{} {}", bytes, units[0])
    } else {
        format!("{:.1} {}", value, units[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn data_path() -> Option<PathBuf> {
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("assets")
            .join("Data.xml");
        p.exists().then_some(p)
    }

    fn lang_path(name: &str) -> Option<PathBuf> {
        data_path().map(|p| p.parent().unwrap().join(name))
    }

    /// The built-in egui font has no CJK glyphs: an untranslated rule name is
    /// painted as a row of empty squares. The shipped language files must cover
    /// every group, setting and dropdown shown on the "Оптимизация" tab.
    fn has_untranslated_cjk(text: &str) -> bool {
        text.chars().any(|c| {
            matches!(
                c as u32,
                0x3000..=0x303F | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF
            )
        })
    }

    #[test]
    fn every_shipped_optimization_name_is_translated() {
        let Some(path) = data_path() else {
            eprintln!("assets/Data.xml отсутствует — тест пропущен");
            return;
        };
        let data = std::fs::read_to_string(&path).unwrap();
        for name in ["ru.xml", "en.xml"] {
            let Some(lang_path) = lang_path(name) else {
                panic!("assets/{name} отсутствует");
            };
            let lang_text = std::fs::read_to_string(&lang_path).unwrap();
            let lang = Lang::parse(&lang_text, name);
            let rules = parse::parse_ruleset(&data, &lang).unwrap();
            for group in &rules.optimizations {
                assert!(
                    !has_untranslated_cjk(&group.name),
                    "{name}: группа без перевода: {:?}",
                    group.name
                );
                for item in &group.items {
                    assert!(
                        !has_untranslated_cjk(&item.name),
                        "{name}: настройка без перевода в группе {:?}: {:?}",
                        group.name,
                        item.name
                    );
                    for option in &item.current.options {
                        assert!(
                            !has_untranslated_cjk(&option.name),
                            "{name}: вариант без перевода у {:?}: {:?}",
                            item.name,
                            option.name
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn real_data_xml_parses_completely() {
        let Some(path) = data_path() else {
            eprintln!("assets/Data.xml отсутствует — тест пропущен");
            return;
        };
        let lang_path = path.parent().unwrap().join("ru.xml");
        let loaded = load(&path, Some(&lang_path)).unwrap();

        // Numbers verified against the original file.
        assert_eq!(loaded.rules.cleanup.len(), 73, "73 cleanup rules expected");
        assert_eq!(loaded.rules.protect.len(), 32, "32 protected entries expected");
        assert_eq!(loaded.rules.wsus.len(), 22, "22 WSUS entries expected");

        let groups = loaded.rules.groups();
        assert_eq!(groups.len(), 6, "six groups expected: {groups:?}");

        // Localisation actually applied.
        let winsxs = loaded
            .rules
            .cleanup
            .iter()
            .find(|i| i.name_key.contains("WinSxS"))
            .expect("WinSxS rule present");
        assert!(
            !winsxs.name.contains('被'),
            "name should be translated, got {:?}",
            winsxs.name
        );

        let supported = loaded.rules.cleanup.iter().filter(|i| i.is_supported()).count();
        println!(
            "rules={} supported={} unsupported={} groups={}",
            loaded.rules.cleanup.len(),
            supported,
            loaded.rules.cleanup.len() - supported,
            loaded.rules.groups().len()
        );
        assert!(supported >= 55, "at least 55 rules runnable, got {supported}");
    }

    #[test]
    fn human_sizes() {
        assert_eq!(human_bytes(512), "512 Б");
        assert_eq!(human_bytes(1536), "1.5 КБ");
    }
}
