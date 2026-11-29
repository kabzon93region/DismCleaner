//! Shared code for the GUI binary (`dism-cleaner.exe`) and the console binary
//! (`dism-scan.exe`).

pub mod app;
pub mod appx_view;
pub mod apps_view;
pub mod autostart_view;
pub mod cli;
pub mod confirm_dialog;
pub mod executor;
pub mod features_view;
pub mod install;
pub mod installer;
pub mod job;
pub mod logging;
pub mod migration;
pub mod optimize_view;
pub mod presets;
pub mod preset_keys;
pub mod preset_run;
pub mod rowlist;
pub mod services_view;
pub mod settings;
pub mod system_view;
pub mod run_plan;
pub mod support;
pub mod trust;
pub mod tweaks_view;
pub mod tweaker_profile;
pub mod updates_view;
pub mod worker;

use std::path::{Path, PathBuf};

use dism_rules::RuleSet;

/// Compiled-in copy of the rules, used when no external file is found.
pub const EMBEDDED_DATA: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/Data.xml"));
pub const EMBEDDED_RU: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/ru.xml"));
pub const EMBEDDED_EN: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/en.xml"));

/// Load rules: next to the executable first, embedded copy as a fallback.
///
/// Search order (first hit wins):
/// 1. `<exe>/Config/Data.xml` + `<exe>/Config/Languages/ru.xml`
/// 2. `<exe>/assets/Data.xml`
/// 3. `<exe>/Data.xml`
/// 4. compiled-in copy
///
/// The third value says how much the loaded file can be trusted; see
/// [`trust`]. An edited file in a user-writable folder is still loaded, so the
/// user can look at it, but it may not change the machine.
pub fn load_rules() -> (RuleSet, String, trust::RulesTrust) {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."));

    let candidates: [PathBuf; 3] = [
        exe_dir.join("Config").join("Data.xml"),
        exe_dir.join("assets").join("Data.xml"),
        exe_dir.join("Data.xml"),
    ];

    for data in &candidates {
        if !data.exists() {
            continue;
        }
        // The rule names and descriptions are data, translated by the shipped
        // language XML. The interface language picks the file; Russian is the
        // fallback when the chosen language has no data translation.
        let preferred = if dism_rules::i18n::current_code() == "en" {
            "en.xml"
        } else {
            "ru.xml"
        };
        let lang = data
            .parent()
            .map(|d| d.join("Languages").join(preferred))
            .filter(|p| p.exists())
            .or_else(|| {
                data.parent()
                    .map(|d| d.join("Languages").join("ru.xml"))
                    .filter(|p| p.exists())
            })
            .or_else(|| data.parent().map(|d| d.join(preferred)).filter(|p| p.exists()))
            .or_else(|| data.parent().map(|d| d.join("ru.xml")).filter(|p| p.exists()));
        match dism_rules::load(data, lang.as_deref()) {
            Ok(loaded) => {
                let src = lang
                    .as_ref()
                    .map(|l| format!("{} + {}", data.display(), l.display()))
                    .unwrap_or_else(|| data.display().to_string());
                let same = std::fs::read_to_string(data)
                    .map(|text| {
                        dism_rules::hash::text_digest(&text)
                            == dism_rules::hash::text_digest(EMBEDDED_DATA)
                    })
                    .unwrap_or(false);
                let trust = trust::classify(Some(data), same);
                logging::info(dism_rules::tf!("правила из {0}: {1} (совпадают со встроенными: {2})", format!("{:}", data.display()), format!("{:}", trust.label()), format!("{:}", same)));
                if !trust.mutating_allowed() {
                    logging::warn(dism_rules::tf!("изменение системы с этими правилами запрещено: {0}", format!("{:}", trust.detail())));
                }
                return (loaded.rules, src, trust);
            }
            Err(e) => logging::warn(dism_rules::tf!("не удалось прочитать {0}: {1}", format!("{:}", data.display()), format!("{:}", e))),
        }
    }

    logging::info(dism_rules::tr!("внешние правила не найдены, используются встроенные"));
    let embedded_lang = if dism_rules::i18n::current_code() == "en" {
        (EMBEDDED_EN, "en")
    } else {
        (EMBEDDED_RU, "ru")
    };
    match dism_rules::load_str(EMBEDDED_DATA, Some(embedded_lang)) {
        Ok(loaded) => (
            loaded.rules,
            dism_rules::tr!("встроенные (assets/Data.xml + ru.xml)").to_string(),
            trust::RulesTrust::Embedded,
        ),
        Err(e) => {
            logging::error(dism_rules::tf!("встроенные правила не разобраны: {0}", format!("{:}", e)));
            (
                RuleSet::default(),
                dism_rules::tr!("нет правил").to_string(),
                trust::RulesTrust::Unverified,
            )
        }
    }
}

/// Shared start-up: logging, rules, how far they can be trusted, and whether
/// this copy is installed or only portable.
pub fn bootstrap() -> (RuleSet, String, trust::RulesTrust, install::LaunchPlace) {
    if let Err(e) = logging::init() {
        eprintln!("{}", dism_rules::tf!("журнал недоступен: {0}", format!("{:}", e)));
    }
    logging::info(format!(
        "executable: {}",
        std::env::current_exe().unwrap_or_default().display()
    ));
    // Privileges are requested by the operation that needs them, not at start-up:
    // a program that only reads a list must not hold backup/debug rights.
    logging::info(dism_rules::tr!("привилегии: запрашиваются только на время изменения (см. журнал операции)"));
    let level = dism_rules::winapi::integrity_level();
    logging::info(dism_rules::tf!("запуск: {0} (уровень доступа 0x{1})", format!("{:}", dism_rules::winapi::integrity_name(level)), format!("{:04X}", level)));
    if level != 0 && level < 0x2000 {
        logging::warn(
            dism_rules::tr!("программа запущена из небезопасного места: Windows не разрешает ей менять системные файлы, поэтому часть пунктов очистки закончится отказом. Скопируйте программу в обычную папку (например, C:\\DismCleaner) и запустите оттуда"),
        );
    }
    let (rules, source, trust) = load_rules();
    // Was this copy installed into a folder an ordinary user cannot change? A
    // portable copy may look and estimate, never change the machine — otherwise
    // the "restart as administrator" button would launch a file anyone could have
    // replaced.
    let place = install::detect();
    logging::info(dism_rules::tf!("место запуска: {0}", format!("{:}", place.label())));
    // The one switch every mutating path in the engine checks.
    let allowed = trust.mutating_allowed() && place.may_change();
    dism_rules::guard::set_mutations_allowed(allowed);
    logging::info(dism_rules::tf!("rules loaded: {0} items ({1}), изменение системы разрешено: {2}", format!("{:}", rules.cleanup.len()), format!("{:}", trust.label()), format!("{:}", allowed)));
    if !place.may_change() {
        logging::warn(place.detail().replace('\n', " "));
    }
    (rules, source, trust, place)
}
