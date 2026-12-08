//! Can the rule file next to the program be trusted with system changes?
//!
//! The program compiles its rules into the executable. A file lying next to it
//! may be our own copy (the launcher makes one), a byte-edited copy, or a file
//! deliberately replaced to make an elevated program delete something else.
//! Rules decide *what to delete*, *which registry keys to write* and *which
//! commands to run*, so an edited file is a policy change, not a preference.
//!
//! The rule used here is deliberately simple and testable:
//!
//! * the embedded copy is always trusted;
//! * an external copy with the same bytes is trusted (nothing was changed);
//! * an external copy in a folder ordinary users cannot write to is trusted —
//!   replacing it needs administrator rights, which is the normal Windows
//!   trust boundary;
//! * anything else is *unverified*: the program may show and estimate with it,
//!   but never changes the machine.

use std::path::{Path, PathBuf};

/// How much the program trusts the rules it is running on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RulesTrust {
    /// Compiled into the program.
    Embedded,
    /// Same bytes as the embedded copy, or stored where users cannot write.
    Verified,
    /// Came from a folder an ordinary user can change.
    Unverified,
}

impl RulesTrust {
    /// May this rule set change the machine?
    pub fn mutating_allowed(self) -> bool {
        !matches!(self, RulesTrust::Unverified)
    }

    /// Short word for the status bar.
    pub fn label(self) -> &'static str {
        match self {
            RulesTrust::Embedded => dism_rules::tr!("встроенные правила"),
            RulesTrust::Verified => dism_rules::tr!("проверенные правила"),
            RulesTrust::Unverified => dism_rules::tr!("непроверенные правила"),
        }
    }

    /// The sentence shown next to the label.
    pub fn detail(self) -> &'static str {
        match self {
            RulesTrust::Embedded => {
                dism_rules::tr!("Правила собраны в саму программу и не читаются с диска: изменить их нельзя.")
            }
            RulesTrust::Verified => {
                dism_rules::tr!("Файл правил совпадает со встроенным или лежит в папке, куда обычный пользователь не может записать: изменять его может только администратор.")
            }
            RulesTrust::Unverified => {
                dism_rules::tr!("Файл правил лежит в папке, доступной обычному пользователю, и отличается от встроенного. Такой файл может выбрать другие файлы для удаления и команды для запуска, поэтому с ним доступны только просмотр и оценка объёма. Чтобы разрешить изменение системы, положите правила в папку программы (например, C:\\DismCleaner) или запустите встроенные правила.")
            }
        }
    }
}

/// May the loaded rules, in this launch place, change the machine?
///
/// This is the single owner of the rule: the rules must be trusted, and the
/// program must be installed where an ordinary user cannot replace it. Every
/// mutating entry point asks this function instead of repeating the conjunction.
pub fn may_change(trust: RulesTrust, place: crate::install::LaunchPlace) -> bool {
    trust.mutating_allowed() && place.may_change()
}

/// Decide the trust level of the rules that were loaded.
///
/// `path` is the file that was read, `found` says whether an external file was
/// used at all, and `same_bytes` says whether it equals the embedded copy.
pub fn classify(path: Option<&Path>, same_bytes: bool) -> RulesTrust {
    let Some(path) = path else {
        return RulesTrust::Embedded;
    };
    if same_bytes {
        return RulesTrust::Verified;
    }
    if is_protected_dir(path) {
        RulesTrust::Verified
    } else {
        RulesTrust::Unverified
    }
}

/// Is `path` outside every folder an ordinary user can write to?
///
/// Delegates to the rule crate: the same question decides whether the program
/// may run an uninstaller with administrator rights.
pub fn is_protected_dir(path: &Path) -> bool {
    dism_rules::paths::is_admin_only(path)
}

/// Folder of the running program.
pub fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install::LaunchPlace;

    #[test]
    fn both_rules_and_place_are_required() {
        assert!(may_change(RulesTrust::Embedded, LaunchPlace::Installed));
        assert!(may_change(RulesTrust::Verified, LaunchPlace::Installed));
        assert!(!may_change(RulesTrust::Unverified, LaunchPlace::Installed));
        assert!(!may_change(RulesTrust::Embedded, LaunchPlace::Portable));
        assert!(!may_change(RulesTrust::Verified, LaunchPlace::Portable));
        assert!(!may_change(RulesTrust::Unverified, LaunchPlace::Portable));
    }

    #[test]
    fn embedded_rules_are_trusted() {
        assert_eq!(classify(None, false), RulesTrust::Embedded);
        assert!(RulesTrust::Embedded.mutating_allowed());
    }

    #[test]
    fn identical_copy_is_trusted_even_in_the_profile() {
        let path = PathBuf::from(r"C:\Users\Ann\AppData\Local\DismCleaner\run\Config\Data.xml");
        assert_eq!(classify(Some(&path), true), RulesTrust::Verified);
    }

    #[test]
    fn edited_copy_in_the_profile_is_not_trusted() {
        let path = PathBuf::from(r"C:\Users\Ann\AppData\Local\DismCleaner\run\Config\Data.xml");
        assert_eq!(classify(Some(&path), false), RulesTrust::Unverified);
        assert!(!RulesTrust::Unverified.mutating_allowed());
    }

    #[test]
    fn edited_copy_in_a_protected_folder_is_trusted() {
        // Requires administrator rights to replace, which is the trust boundary.
        let path = PathBuf::from(r"C:\DismCleaner\Config\Data.xml");
        assert!(is_protected_dir(&path));
        assert_eq!(classify(Some(&path), false), RulesTrust::Verified);
    }

    #[test]
    fn profile_folders_are_recognised() {
        if std::env::var("LOCALAPPDATA").is_err() {
            return;
        }
        let profile = PathBuf::from(std::env::var("LOCALAPPDATA").unwrap());
        assert!(!is_protected_dir(&profile.join("DismCleaner").join("Config")));
        assert!(is_protected_dir(Path::new(r"C:\Program Files\DismCleaner\Config\Data.xml")));
    }

    #[test]
    fn long_path_prefix_and_case_do_not_matter() {
        // The same file, spelled differently, must land in the same bucket.
        assert_eq!(
            dism_rules::paths::fold_normalise(r"\\?\C:\TEMP\run\Data.xml"),
            r"c:\temp\run\data.xml"
        );
        assert_eq!(
            dism_rules::paths::fold_normalise("c:/temp/run/"),
            r"c:\temp\run"
        );
    }

    #[test]
    fn other_user_profiles_are_not_protected_either() {
        // `C:\Users\<anyone>` is writable by that user, so rules kept there are
        // not a trust boundary.
        assert!(!is_protected_dir(Path::new(r"C:\Users\Someone\Config\Data.xml")));
        assert!(is_protected_dir(Path::new(r"C:\ProgramData\DismCleaner\Data.xml")));
    }
}
