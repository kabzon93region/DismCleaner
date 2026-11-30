//! One switch that decides whether this process may change the machine.
//!
//! It is set once at start-up from the trust level of the loaded rule file
//! (see `dism_app::trust`). Every path that writes, deletes or starts an
//! installer asks here first, at the lowest level, so a new button that forgets
//! to check cannot break the rule: without trust, nothing is changed.
//!
//! Reading and estimating are never blocked — they do not depend on this flag.

use std::sync::atomic::{AtomicBool, Ordering};

static ALLOWED: AtomicBool = AtomicBool::new(true);

/// Allow or forbid real changes for the rest of the process.
pub fn set_mutations_allowed(allow: bool) {
    ALLOWED.store(allow, Ordering::SeqCst);
}

/// May this process change the machine right now?
pub fn mutations_allowed() -> bool {
    ALLOWED.load(Ordering::SeqCst)
}

/// The message shown when an operation was stopped by this switch.
pub fn blocked_message() -> &'static str {
    crate::tr!("Операция не выполнена: загруженные правила не проверены, изменение системы запрещено. Положите файл правил в папку программы, куда обычный пользователь не может записать.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// The switch is process-wide, so a test that flips it must not overlap
    /// with another test that also flips it.
    static LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn message_explains_the_refusal() {
        let text = blocked_message();
        assert!(text.contains("не проверены"));
        assert!(text.contains("запрещено"));
    }

    #[test]
    fn reading_is_not_affected_by_the_switch() {
        // The switch only exists for callers that change something; reading its
        // value must work in any state without touching the machine.
        let _ = mutations_allowed();
    }

    #[test]
    fn a_blocked_switch_stops_a_real_command_before_it_starts() {
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        set_mutations_allowed(false);
        let step = crate::dism_cli::Step {
            program: "definitely-not-a-real-program.exe".to_string(),
            args: Vec::new(),
            note: "проверка".to_string(),
        };
        let cancel = AtomicBool::new(false);
        let mut lines = Vec::new();
        let mut log = |event: crate::dism_cli::Event| match event {
            crate::dism_cli::Event::Command(text) => lines.push(text),
            _ => {}
        };
        let summary = crate::dism_cli::run_steps(&[step], false, &cancel, &mut log);
        set_mutations_allowed(true);
        // The fake program would fail with "не удалось запустить"; the refusal
        // has to happen earlier and say why.
        assert_eq!(summary.failed, 1, "{summary:?}");
        assert!(summary.errors.join(" ").contains("не проверены"), "{summary:?}");
        assert!(lines.is_empty(), "команда не должна даже собираться: {lines:?}");
    }

    #[test]
    fn a_blocked_switch_stops_an_uninstaller() {
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        set_mutations_allowed(false);
        let app = crate::apps::InstalledApp {
            name: "Проба".into(),
            version: None,
            publisher: None,
            install_date: None,
            size_kb: None,
            install_location: None,
            uninstall_command: Some("C:\\Windows\\System32\\cmd.exe /c exit 0".into()),
            quiet_uninstall: None,
            is_msi: false,
            product_code: None,
            key_path: String::new(),
            broken: false,
        };
        let result = crate::apps::uninstall(&app, 5);
        set_mutations_allowed(true);
        match result {
            crate::apps::UninstallOutcome::Refused(text) => {
                assert!(text.contains("не проверены"), "{text}")
            }
            other => panic!("удаление не должно было запуститься: {other:?}"),
        }
    }
}
