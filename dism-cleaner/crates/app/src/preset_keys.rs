//! Stable keys inside a preset (format v3).
//!
//! Version 2 stored programs and Appx packages by their *display name*. A name is
//! not an identity: two editions of the same program share it, and a package
//! update changes the version but not the application. Loading such a file on
//! another day could tick a different program than the one the user saved.
//!
//! v3 stores an identity instead, and keeps the old name only as a comment for
//! the person reading the file:
//!
//! ```text
//! [programs]
//! + program:HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{6F32…}  # 7-Zip
//!
//! [appx]
//! + appx:Microsoft.SkypeApp_kzf8qxf38zg5c   # любая версия этой программы
//! - appx!Microsoft.SkypeApp_15.1.0.0_x64__kzf8qxf38zg5c   # ровно эта сборка
//! ```
//!
//! * `program:` — full registry key of the uninstall entry. It does not change
//!   when the list is refreshed or re-sorted.
//! * `appx:` — package family (`Name_PublisherId`): the intent "this program",
//!   whatever version Windows currently has.
//! * `appx!` — the full package name, version included: "exactly this build".
//! * `appx-prov:` — a provisioned (image) package name.
//!
//! Old files have no keys, so loading them keeps the name comparison of v1/v2.

use dism_rules::apps::InstalledApp;
use dism_rules::appx::AppxPackage;

/// Prefix of a program key (registry path of the uninstall entry).
pub const PROGRAM: &str = "program:";
/// Prefix of an Appx family key (any version of the package).
pub const APPX_FAMILY: &str = "appx:";
/// Prefix of an exact Appx package name (one build).
pub const APPX_EXACT: &str = "appx!";
/// Prefix of a provisioned Appx package.
pub const APPX_PROVISIONED: &str = "appx-prov:";

/// One target in a keyed preset line.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TargetKey {
    /// What goes into the file and is compared with the live list.
    pub text: String,
    /// Human name, written as a comment so the file stays readable.
    pub label: String,
}

/// Key of an installed program, or `None` when the entry has no stable identity.
///
/// A registry entry without a path cannot be found again after a refresh; such a
/// program stays addressable only by its name, which is what v2 did.
pub fn program_key(app: &InstalledApp) -> Option<TargetKey> {
    let path = app.key_path.trim().trim_end_matches('\\');
    if path.is_empty() {
        return None;
    }
    Some(TargetKey {
        text: format!("{PROGRAM}{path}"),
        label: app.name.clone(),
    })
}

/// Package family name: `Name_PublisherId`, the part that survives a version
/// update. Taken from the full name (`Name_Version_Arch_ResourceId_PublisherId`).
pub fn appx_family(full_name: &str) -> Option<String> {
    dism_rules::appx::family_name(full_name)
}

/// Keys that may address an installed package, most specific first.
///
/// The exact name comes first on purpose: a file that says `- appx!<build>` means
/// "keep this build", and that must win over the family rule even in a white
/// list, where an unknown family would otherwise be ticked.
pub fn appx_keys(package: &AppxPackage) -> Vec<TargetKey> {
    let mut keys = Vec::with_capacity(2);
    let full = package.full_name.trim();
    if !full.is_empty() {
        keys.push(TargetKey {
            text: format!("{APPX_EXACT}{full}"),
            label: dism_rules::tf!("{0} (эта сборка)", format!("{:}", package.name)),
        });
    }
    if let Some(family) = appx_family(full) {
        keys.push(TargetKey {
            text: format!("{APPX_FAMILY}{family}"),
            label: dism_rules::tf!("{0} (любая версия)", format!("{:}", package.name)),
        });
    }
    keys
}

/// Key of a provisioned package (it exists in the image, not in a profile).
pub fn provisioned_key(package_name: &str, title: &str) -> Option<TargetKey> {
    let name = package_name.trim();
    if name.is_empty() {
        return None;
    }
    Some(TargetKey {
        text: format!("{APPX_PROVISIONED}{name}"),
        label: title.to_string(),
    })
}

/// Is this line a key rather than a display name?
pub fn is_key(text: &str) -> bool {
    let text = text.trim();
    text.starts_with(PROGRAM)
        || text.starts_with(APPX_FAMILY)
        || text.starts_with(APPX_EXACT)
        || text.starts_with(APPX_PROVISIONED)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str, key: &str) -> InstalledApp {
        InstalledApp {
            name: name.into(),
            version: None,
            publisher: None,
            install_date: None,
            size_kb: None,
            install_location: None,
            uninstall_command: Some("C:\\Program Files\\App\\unins000.exe".into()),
            quiet_uninstall: None,
            is_msi: false,
            product_code: None,
            key_path: key.into(),
            broken: false,
        }
    }

    fn package(full_name: &str) -> AppxPackage {
        AppxPackage {
            name: full_name.split('_').next().unwrap_or(full_name).to_string(),
            full_name: full_name.to_string(),
            version: "1.0.0.0".into(),
            architecture: "x64".into(),
            is_framework: false,
            publisher_id: "kzf8qxf38zg5c".into(),
            location: String::new(),
        }
    }

    #[test]
    fn a_program_key_points_at_its_registry_entry() {
        let key = program_key(&app(
            "7-Zip",
            r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{6F32}",
        ))
        .expect("ключ");
        assert_eq!(
            key.text,
            r"program:HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{6F32}"
        );
        assert_eq!(key.label, "7-Zip");
    }

    #[test]
    fn a_program_without_a_registry_path_has_no_key() {
        assert!(program_key(&app("Проба", "")).is_none());
    }

    #[test]
    fn family_survives_a_version_change_but_exact_key_does_not() {
        let old = appx_keys(&package("Microsoft.SkypeApp_15.1.0.0_x64__kzf8qxf38zg5c"));
        let new = appx_keys(&package("Microsoft.SkypeApp_15.60.0.0_x64__kzf8qxf38zg5c"));
        let family_old = old.iter().find(|k| k.text.starts_with(APPX_FAMILY)).unwrap();
        let family_new = new.iter().find(|k| k.text.starts_with(APPX_FAMILY)).unwrap();
        assert_eq!(family_old.text, family_new.text, "семейство не зависит от версии");
        let exact_old = old.iter().find(|k| k.text.starts_with(APPX_EXACT)).unwrap();
        let exact_new = new.iter().find(|k| k.text.starts_with(APPX_EXACT)).unwrap();
        assert_ne!(exact_old.text, exact_new.text, "точная сборка меняется");
    }

    #[test]
    fn family_ignores_the_resource_id() {
        // Resource id may be empty; the publisher is the last segment.
        assert_eq!(
            appx_family("Microsoft.WindowsStore_12107.1.0.0_neutral_~_8wekyb3d8bbwe").as_deref(),
            Some("Microsoft.WindowsStore_8wekyb3d8bbwe")
        );
        assert_eq!(
            appx_family("Microsoft.SkypeApp_15.1.0.0_x64__kzf8qxf38zg5c").as_deref(),
            Some("Microsoft.SkypeApp_kzf8qxf38zg5c")
        );
    }

    #[test]
    fn key_prefixes_are_recognised() {
        assert!(is_key("program:HKLM\\X"));
        assert!(is_key("appx:Microsoft.A_b"));
        assert!(is_key("appx!Microsoft.A_1.0.0.0_x64__b"));
        assert!(is_key("appx-prov:Microsoft.A"));
        assert!(!is_key("7-Zip 20.00 alpha (x64)"));
        assert!(!is_key("KB5011048"));
    }
}
