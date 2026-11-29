//! What an install of this program consists of, and when it may replace a folder.
//!
//! The program is one folder: two executables, the rule files, licences and the
//! default presets. System changes are allowed only when that folder was installed
//! by an administrator into a place an ordinary user cannot change — the rule that
//! [`crate::install`] enforces when the window starts. This module holds the parts
//! of installing that can be decided and checked without changing the machine:
//!
//! * which files belong to an install ([`manifest`]);
//! * whether an existing folder may be replaced ([`target_state`]);
//! * what the install record says ([`record`]), so Windows shows the program in
//!   «Программы и компоненты» and offers to remove it;
//! * and what removal is allowed to delete ([`removable`]).
//!
//! The executable `dism-installer.exe` performs the operations; nothing in this
//! module copies a file or writes a registry value.

use std::path::{Path, PathBuf};

use crate::install::FolderFacts;

/// Registry key of the install record, in the 64-bit view.
pub const UNINSTALL_KEY: &str =
    r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\DismCleaner";

/// Files that must be present for the folder to be a working install.
pub const REQUIRED: &[&str] = &["dism-cleaner.exe", "dism-installer.exe"];

/// Optional top-level files that are copied when they exist.
const OPTIONAL: &[&str] = &[
    "dism-scan.exe",
    "LICENSE",
    "LICENSE-Dism-Multi-language.txt",
    "THIRD_PARTY_NOTICES.md",
    "ПРОЧТИ-МЕНЯ.txt",
    "SHA256SUMS.txt",
];

/// Folders copied recursively, with the file extensions that matter.
const TREES: &[(&str, &[&str])] = &[
    ("Config", &["xml"]),
    ("locales", &["txt"]),
    ("presets", &["txt"]),
];

/// One registry value of the install record.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct RecordValue {
    pub name: String,
    pub data: String,
    /// `true` — `REG_DWORD` (a number), `false` — `REG_SZ` (text).
    pub number: bool,
}

/// Everything Windows needs to list and remove the program.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Record {
    /// Folder the program lives in, as an absolute path.
    pub location: PathBuf,
    pub version: String,
    /// Size of the installed files, KiB.
    pub size_kb: u64,
}

impl Record {
    /// Values written under [`UNINSTALL_KEY`].
    pub fn values(&self) -> Vec<RecordValue> {
        let mut values = Vec::new();
        let mut text = |name: &str, data: String| {
            values.push(RecordValue {
                name: name.to_string(),
                data,
                number: false,
            })
        };
        text("DisplayName", dism_rules::tr!("Dism+++ — очистка и настройка Windows").to_string());
        text("DisplayVersion", self.version.clone());
        text("Publisher", "The Dism+++ authors".to_string());
        text(
            "InstallLocation",
            self.location.to_string_lossy().to_string(),
        );
        text(
            "DisplayIcon",
            self.location
                .join("dism-cleaner.exe")
                .to_string_lossy()
                .to_string(),
        );
        text("UninstallString", uninstall_string(&self.location));
        text(
            "QuietUninstallString",
            format!(
                "{} uninstall --silent",
                quote(&installer_path(&self.location).to_string_lossy())
            ),
        );
        text("NoModify", "1".to_string());
        text("NoRepair", "1".to_string());
        values.push(RecordValue {
            name: "EstimatedSize".to_string(),
            data: self.size_kb.to_string(),
            number: true,
        });
        values
    }
}

fn quote(text: &str) -> String {
    format!("\"{text}\"")
}

fn installer_path(location: &Path) -> PathBuf {
    location.join("dism-installer.exe")
}

/// Command line Windows runs to remove the program.
pub fn uninstall_string(location: &Path) -> String {
    format!("{} uninstall", quote(&installer_path(location).to_string_lossy()))
}

/// Folder for per-user data: presets, journals, logs.
///
/// Removal never touches it: an uninstall must not throw away the user's presets.
pub fn user_data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Users\Public"));
    base.join("DismCleaner")
}

/// Why a target folder cannot be used.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum TargetState {
    /// The folder does not exist yet.
    New,
    /// It already holds an install of this program (upgrade in place).
    Upgrade,
    /// Refuse: something is in the way.
    Insecure(String),
}

/// May the installer write into `target`?
///
/// A folder that an ordinary user can change is refused even when it already looks
/// like an install: a program installed from there would be replaceable by any
/// process of that user, which is exactly what the "installed" rule must exclude.
/// An install record pointing at another folder is a conflict, not an upgrade.
pub fn target_state(
    target: &Path,
    record_location: Option<&Path>,
    facts: &dyn FolderFacts,
) -> TargetState {
    if let Some(installed) = record_location {
        let same = installed
            .to_string_lossy()
            .trim_end_matches('\\')
            .eq_ignore_ascii_case(target.to_string_lossy().trim_end_matches('\\'));
        if !same {
            return TargetState::Insecure(dism_rules::tf!("программа уже установлена в другую папку: {0}", format!("{:}", installed.display())));
        }
    }
    if !target.exists() {
        return TargetState::New;
    }
    if !target.is_dir() {
        return TargetState::Insecure(dism_rules::tf!("{0} — это не папка", format!("{:}", target.display())));
    }
    match facts.users_may_replace_children(target) {
        Some(false) => {
            // The folder is protected; a writable program file inside it would
            // still let the program itself be replaced, so it is not an upgrade.
            if facts.users_may_change(&target.join("dism-cleaner.exe")) == Some(true) {
                TargetState::Insecure(dism_rules::tf!("файл программы в {0} может заменить обычный пользователь", format!("{:}", target.display())))
            } else {
                TargetState::Upgrade
            }
        }
        _ => TargetState::Insecure(dism_rules::tf!("папка {0} доступна на запись обычному пользователю", format!("{:}", target.display()))),
    }
}

/// Files (relative to the source folder) that make up an install, in copy order.
///
/// `cache`, `logs` and anything else are not part of the program: they hold this
/// machine's state and must not travel into a new install.
pub fn manifest(source: &Path) -> Result<Vec<PathBuf>, String> {
    let mut files: Vec<PathBuf> = Vec::new();
    for required in REQUIRED {
        let path = source.join(required);
        if !path.is_file() {
            return Err(dism_rules::tf!("в папке {0} нет файла {1}: запустите установщик из папки программы", format!("{:}", source.display()), format!("{:}", required)));
        }
        files.push(PathBuf::from(required));
    }
    for optional in OPTIONAL {
        if source.join(optional).is_file() {
            files.push(PathBuf::from(optional));
        }
    }
    for (tree, extensions) in TREES {
        let dir = source.join(tree);
        if !dir.is_dir() {
            continue;
        }
        let mut found = Vec::new();
        collect(&dir, &mut found);
        found.sort();
        for file in found {
            let extension = file
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase())
                .unwrap_or_default();
            if !extensions.iter().any(|wanted| *wanted == extension) {
                continue;
            }
            let relative = file.strip_prefix(source).unwrap_or(&file).to_path_buf();
            if !files.contains(&relative) {
                files.push(relative);
            }
        }
    }
    Ok(files)
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, out);
        } else if path.is_file() {
            out.push(path);
        }
    }
}

/// Total size of the manifest, KiB (rounded up).
pub fn size_kb(source: &Path, files: &[PathBuf]) -> u64 {
    let bytes: u64 = files
        .iter()
        .filter_map(|file| std::fs::metadata(source.join(file)).ok())
        .map(|meta| meta.len())
        .sum();
    if bytes == 0 {
        0
    } else {
        bytes.div_ceil(1024)
    }
}

/// Which installed files removal may delete.
///
/// Only the files an install owns: a preset the user saved into the program folder
/// is not ours to delete, and a leftover file means the folder stays.
pub fn removable(target: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = Vec::new();
    for required in REQUIRED {
        if target.join(required).is_file() {
            files.push(PathBuf::from(required));
        }
    }
    for optional in OPTIONAL {
        if target.join(optional).is_file() {
            files.push(PathBuf::from(optional));
        }
    }
    for (tree, extensions) in TREES {
        let dir = target.join(tree);
        if !dir.is_dir() {
            continue;
        }
        let mut found = Vec::new();
        collect(&dir, &mut found);
        for file in found {
            let extension = file
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase())
                .unwrap_or_default();
            if extensions.iter().any(|wanted| *wanted == extension) {
                if let Ok(relative) = file.strip_prefix(target) {
                    files.push(relative.to_path_buf());
                }
            }
        }
    }
    files
}

/// Is the folder an install of this program (not just a random folder)?
pub fn looks_like_install(target: &Path) -> bool {
    REQUIRED.iter().all(|file| target.join(file).is_file())
}
/// Name of the release checksum file: `<sha256>  <relative path>`.
pub const SUMS_FILE: &str = "SHA256SUMS.txt";

/// One line of the checksum file.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SumEntry {
    /// Lowercase hex SHA-256, 64 characters.
    pub hash: String,
    /// Path relative to the release folder, with `/` separators.
    pub path: String,
}

/// Read a checksum file.
///
/// The format is the same as `sha256sum` writes: a hash, two spaces, a path.
/// Blank lines and `#` comments are allowed; backslashes are accepted because the
/// release tool writes Windows paths on one line.
pub fn parse_sums(text: &str) -> Result<Vec<SumEntry>, String> {
    let mut entries: Vec<SumEntry> = Vec::new();
    for (number, raw) in text.lines().enumerate() {
        let line = raw.trim().trim_start_matches('\u{feff}');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (hash, rest) = match line.split_once(' ') {
            Some((hash, rest)) => (hash.trim(), rest.trim()),
            None => return Err(dism_rules::tf!("строка {0}: нет пути", format!("{:}", number + 1))),
        };
        let path = rest.trim_start_matches('*').trim();
        if hash.len() != 64 || !hash.chars().all(|ch| ch.is_ascii_hexdigit()) {
            return Err(dism_rules::tf!("строка {0}: это не хэш SHA-256", format!("{:}", number + 1)));
        }
        if path.is_empty() {
            return Err(dism_rules::tf!("строка {0}: нет пути", format!("{:}", number + 1)));
        }
        entries.push(SumEntry {
            hash: hash.to_ascii_lowercase(),
            path: path.replace('\\', "/"),
        });
    }
    if entries.is_empty() {
        return Err(dism_rules::tr!("в файле контрольных сумм нет ни одной строки").to_string());
    }
    Ok(entries)
}

/// SHA-256 of one file.
pub fn file_sha256(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|error| dism_rules::tf!("не читается: {0}", format!("{:}", error)))?;
    Ok(dism_rules::hash::sha256(&bytes))
}

/// What checking a folder against a checksum file found.
#[derive(Clone, Debug, Default)]
pub struct VerifyReport {
    /// Files that were present and hashed.
    pub checked: usize,
    /// One line per missing or changed file.
    pub problems: Vec<String>,
}

impl VerifyReport {
    pub fn ok(&self) -> bool {
        self.problems.is_empty()
    }
}

/// Hash every file named in `sums` under `root` and compare.
///
/// This is integrity, not authenticity: it catches a damaged or swapped file, but
/// a checksum that travels next to the files cannot prove who built them. The
/// signature, when there is one, is checked by Windows itself.
pub fn verify_files(root: &Path, sums: &[SumEntry]) -> VerifyReport {
    let mut report = VerifyReport::default();
    for entry in sums {
        let relative = entry.path.replace('/', std::path::MAIN_SEPARATOR_STR);
        let path = root.join(&relative);
        if !path.is_file() {
            report.problems.push(dism_rules::tf!("{0}: файла нет", format!("{:}", entry.path)));
            continue;
        }
        match file_sha256(&path) {
            Ok(actual) => {
                report.checked += 1;
                if !actual.eq_ignore_ascii_case(&entry.hash) {
                    let wanted: String = entry.hash.chars().take(12).collect();
                    let seen: String = actual.chars().take(12).collect();
                    report.problems.push(dism_rules::tf!("{0}: хэш не совпал (ожидался {1}…, получен {2}…)", format!("{:}", entry.path), format!("{:}", wanted), format!("{:}", seen)));
                }
            }
            Err(error) => report.problems.push(format!("{}: {error}", entry.path)),
        }
    }
    report
}

/// Default folder: «Program Files\DismCleaner».
pub fn default_target() -> PathBuf {
    let base = std::env::var_os("ProgramFiles")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"));
    base.join("DismCleaner")
}

/// Start Menu and desktop shortcuts that belong to an install.
///
/// Both point at the folder the user chose, so after installing to
/// `Program Files` the shortcuts do not lead to `C:\DismCleaner`.
pub fn shortcut_paths() -> Vec<PathBuf> {
    let name = "Dism+++.lnk";
    let mut paths = Vec::new();
    if let Some(program_data) = std::env::var_os("ProgramData") {
        paths.push(
            PathBuf::from(program_data)
                .join(r"Microsoft\Windows\Start Menu\Programs")
                .join(name),
        );
    }
    if let Some(public) = std::env::var_os("PUBLIC") {
        paths.push(PathBuf::from(public).join("Desktop").join(name));
    }
    paths
}

/// PowerShell that creates one `.lnk` pointing at `exe` and its folder.
///
/// Quotes are doubled the way PowerShell expects, so a path with an apostrophe
/// cannot break out of the string. The script only creates a shortcut: it does
/// not start the program.
pub fn shortcut_script(shortcut: &Path, exe: &Path) -> String {
    let shortcut = ps_quote(&shortcut.to_string_lossy());
    let exe = ps_quote(&exe.to_string_lossy());
    dism_rules::tf!("$shell = New-Object -ComObject WScript.Shell\n$link = $shell.CreateShortcut({0})\n$link.TargetPath = {1}\n$link.WorkingDirectory = (Split-Path -Parent {1})\n$link.IconLocation = {1}\n$link.Description = 'Dism+++ - очистка и настройка Windows'\n$link.Save()\n", format!("{:}", shortcut), format!("{:}", exe))
}

fn ps_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::fs;

    fn root(name: &str) -> PathBuf {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-tmp")
            .join(name);
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("папка теста");
        root
    }

    fn touch(dir: &Path, relative: &str) {
        let path = dir.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("папка");
        }
        fs::write(path, b"x").expect("файл");
    }

    #[derive(Default)]
    struct FakeFacts {
        children: HashMap<String, Option<bool>>,
        files: HashMap<String, Option<bool>>,
    }

    impl FolderFacts for FakeFacts {
        fn users_may_change(&self, path: &Path) -> Option<bool> {
            self.files
                .get(&path.to_string_lossy().to_lowercase())
                .copied()
                .flatten()
        }

        fn users_may_replace_children(&self, dir: &Path) -> Option<bool> {
            self.children
                .get(&dir.to_string_lossy().to_lowercase())
                .copied()
                .flatten()
        }
    }

    fn fake(target: &Path, children: Option<bool>, file: Option<bool>) -> FakeFacts {
        let mut facts = FakeFacts::default();
        facts
            .children
            .insert(target.to_string_lossy().to_lowercase(), children);
        facts.files.insert(
            target
                .join("dism-cleaner.exe")
                .to_string_lossy()
                .to_lowercase(),
            file,
        );
        facts
    }

    #[test]
    fn the_manifest_takes_the_program_and_leaves_the_machine_state() {
        let source = root("installer-manifest");
        for file in REQUIRED.iter().chain(OPTIONAL.iter()) {
            touch(&source, file);
        }
        for file in ["cache/tmp.bin", "logs/dism-cleaner.log", "Config/Data.xml", "Config/Languages/ru.xml", "presets/мой.txt", "Config/old.ini"] {
            touch(&source, file);
        }
        let files = manifest(&source).expect("список файлов");
        assert!(files.contains(&PathBuf::from("dism-cleaner.exe")));
        assert!(files.contains(&PathBuf::from("Config/Data.xml")));
        assert!(files.contains(&PathBuf::from("Config/Languages/ru.xml")));
        assert!(files.contains(&PathBuf::from("presets/мой.txt")));
        assert!(!files.iter().any(|file| file.starts_with("cache")));
        assert!(!files.iter().any(|file| file.starts_with("logs")));
        assert!(!files.contains(&PathBuf::from("Config/old.ini")));
    }

    #[test]
    fn a_source_without_the_program_is_refused() {
        let source = root("installer-no-exe");
        touch(&source, "LICENSE");
        let error = manifest(&source).expect_err("должен отказать");
        assert!(error.contains("dism-cleaner.exe"), "{error}");
    }

    #[test]
    fn a_new_folder_may_be_installed_into() {
        let target = root("installer-new").join("DismCleaner");
        assert_eq!(
            target_state(&target, None, &FakeFacts::default()),
            TargetState::New
        );
    }

    #[test]
    fn a_protected_existing_install_is_an_upgrade() {
        let target = root("installer-upgrade");
        touch(&target, "dism-cleaner.exe");
        let facts = fake(&target, Some(false), Some(false));
        assert_eq!(
            target_state(&target, Some(&target), &facts),
            TargetState::Upgrade
        );
    }

    #[test]
    fn a_writable_existing_folder_is_refused() {
        // Installing here would create an "install" any program of this user can
        // replace — exactly what the trust rule forbids.
        let target = root("installer-insecure");
        touch(&target, "dism-cleaner.exe");
        let facts = fake(&target, Some(true), Some(false));
        match target_state(&target, None, &facts) {
            TargetState::Insecure(reason) => assert!(reason.contains("доступна"), "{reason}"),
            other => panic!("ожидался отказ, а не {other:?}"),
        }
        // Unknown rights are not trusted either.
        let facts = fake(&target, None, None);
        assert!(matches!(
            target_state(&target, None, &facts),
            TargetState::Insecure(_)
        ));
    }

    #[test]
    fn another_install_location_is_a_conflict_not_an_upgrade() {
        let target = root("installer-conflict");
        let facts = fake(&target, Some(false), Some(false));
        match target_state(&target, Some(Path::new(r"C:\DismCleaner")), &facts) {
            TargetState::Insecure(reason) => assert!(reason.contains("другую папку"), "{reason}"),
            other => panic!("ожидался конфликт, а не {other:?}"),
        }
    }

    #[test]
    fn a_file_in_the_way_is_refused() {
        let base = root("installer-file");
        let target = base.join("DismCleaner");
        fs::write(&target, b"x").expect("файл");
        assert!(matches!(
            target_state(&target, None, &FakeFacts::default()),
            TargetState::Insecure(_)
        ));
    }

    #[test]
    fn the_record_says_where_the_program_is_and_how_to_remove_it() {
        let record = Record {
            location: PathBuf::from(r"C:\Program Files\DismCleaner"),
            version: "1.0.1".to_string(),
            size_kb: 4096,
        };
        let values = record.values();
        let find = |name: &str| {
            values
                .iter()
                .find(|value| value.name == name)
                .unwrap_or_else(|| panic!("нет значения {name}"))
        };
        assert_eq!(find("DisplayVersion").data, "1.0.1");
        assert_eq!(
            find("InstallLocation").data,
            r"C:\Program Files\DismCleaner"
        );
        assert!(find("UninstallString")
            .data
            .contains("dism-installer.exe\" uninstall"), "{}", find("UninstallString").data);
        assert!(find("DisplayIcon").data.ends_with("dism-cleaner.exe"));
        assert!(find("EstimatedSize").number);
        assert_eq!(find("EstimatedSize").data, "4096");
        // Windows must offer removal, not "change" or "repair".
        assert_eq!(find("NoModify").data, "1");
        assert_eq!(find("NoRepair").data, "1");
    }

    #[test]
    fn removal_knows_only_the_files_it_installed() {
        let target = root("installer-removable");
        for file in [
            "dism-cleaner.exe",
            "dism-installer.exe",
            "LICENSE",
            "Config/Data.xml",
            "Config/Languages/ru.xml",
            "presets/мой набор.txt",
            "cache/чужое.bin",
            "посторонний.txt",
        ] {
            touch(&target, file);
        }
        let files = removable(&target);
        assert!(files.contains(&PathBuf::from("dism-cleaner.exe")));
        assert!(files.contains(&PathBuf::from("Config/Data.xml")));
        assert!(files.contains(&PathBuf::from("presets/мой набор.txt")));
        // Not ours: a stray file means the uninstall must keep the folder.
        assert!(!files.contains(&PathBuf::from("посторонний.txt")));
        assert!(!files.iter().any(|file| file.starts_with("cache")));
    }

    #[test]
    fn a_folder_without_the_program_is_not_an_install() {
        let target = root("installer-lookalike");
        touch(&target, "dism-cleaner.exe");
        assert!(!looks_like_install(&target));
        touch(&target, "dism-installer.exe");
        assert!(looks_like_install(&target));
    }

    #[test]
    fn user_data_lives_outside_the_program_folder() {
        let data = user_data_dir();
        assert_eq!(data.file_name().and_then(|n| n.to_str()), Some("DismCleaner"));
        assert!(
            data.to_string_lossy()
                .to_lowercase()
                .contains("appdata"),
            "данные должны быть в профиле пользователя: {}",
            data.display()
        );
        // Installing to Program Files must not put presets there.
        assert!(!data.to_string_lossy().to_lowercase().contains("program files"));
    }

    #[test]
    fn shortcuts_are_named_after_the_program_and_point_where_we_say() {
        let paths = shortcut_paths();
        assert!(!paths.is_empty(), "ни одного места для ярлыка");
        for path in &paths {
            assert_eq!(
                path.file_name().and_then(|n| n.to_str()),
                Some("Dism+++.lnk")
            );
        }
        // The folder from --dir is the target, not a hard-coded one.
        let script = shortcut_script(
            Path::new(r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Dism+++.lnk"),
            Path::new(r"D:\Apps\DismCheck\dism-cleaner.exe"),
        );
        assert!(script.contains(r"'D:\Apps\DismCheck\dism-cleaner.exe'"), "{script}");
        assert!(script.contains("CreateShortcut("), "{script}");
        assert!(script.contains("$link.Save()"), "{script}");
        assert!(!script.contains("C:\\DismCleaner"), "жёсткий путь не должен появляться: {script}");
    }

    #[test]
    fn an_apostrophe_in_a_path_cannot_break_the_shortcut_script() {
        let script = shortcut_script(
            Path::new(r"C:\Users\O'Brien\Desktop\Dism+++.lnk"),
            Path::new(r"C:\Users\O'Brien\DismCleaner\dism-cleaner.exe"),
        );
        // Inside PowerShell single quotes an apostrophe is written twice.
        assert!(script.contains("O''Brien"), "{script}");
        assert!(!script.contains("O'Brien"), "{script}");
    }

    #[test]
    fn a_checksum_file_is_read_with_paths_and_comments() {
        let hash = "a".repeat(64);
        let text = format!(
            "# собрано инструментом выпуска\n{hash}  dism-cleaner.exe\n{hash}  Config\\Data.xml\n"
        );
        let sums = parse_sums(&text).expect("суммы");
        assert_eq!(sums.len(), 2);
        assert_eq!(sums[0].path, "dism-cleaner.exe");
        // Windows separators become `/`, so one file compares the same anywhere.
        assert_eq!(sums[1].path, "Config/Data.xml");
        assert_eq!(sums[0].hash, hash);
    }

    #[test]
    fn a_broken_checksum_file_is_rejected_with_a_reason() {
        assert!(parse_sums("").is_err());
        assert!(parse_sums("не хэш  файл.exe").is_err());
        assert!(parse_sums("abc  файл.exe").is_err());
        // A line without a path is not a silent "file fine".
        assert!(parse_sums(&"a".repeat(64)).is_err());
    }

    #[test]
    fn verification_finds_a_changed_file_and_a_missing_one() {
        let root = root("installer-verify");
        std::fs::write(root.join("same.bin"), b"first").expect("файл");
        std::fs::write(root.join("changed.bin"), b"before").expect("файл");
        let same = file_sha256(&root.join("same.bin")).expect("хэш");
        let before = file_sha256(&root.join("changed.bin")).expect("хэш");
        // The file changes after the checksum was made — that must be caught.
        std::fs::write(root.join("changed.bin"), b"after").expect("файл");
        let sums = vec![
            SumEntry {
                hash: same,
                path: "same.bin".to_string(),
            },
            SumEntry {
                hash: before,
                path: "changed.bin".to_string(),
            },
            SumEntry {
                hash: "b".repeat(64),
                path: "gone.bin".to_string(),
            },
        ];
        let report = verify_files(&root, &sums);
        assert_eq!(report.checked, 2);
        assert!(!report.ok());
        assert!(
            report.problems.iter().any(|problem| problem.contains("changed.bin")
                && problem.contains("не совпал")),
            "{:?}",
            report.problems
        );
        assert!(
            report.problems.iter().any(|problem| problem.contains("gone.bin")
                && problem.contains("файла нет")),
            "{:?}",
            report.problems
        );
        // Nothing changed on disk: verification is read-only.
        assert_eq!(
            std::fs::read(root.join("changed.bin")).expect("файл"),
            b"after"
        );
    }

    #[test]
    fn a_folder_with_matching_files_passes() {
        let root = root("installer-verify-ok");
        std::fs::write(root.join("ok.bin"), b"data").expect("файл");
        let hash = file_sha256(&root.join("ok.bin")).expect("хэш");
        let report = verify_files(
            &root,
            &[SumEntry {
                hash,
                path: "ok.bin".to_string(),
            }],
        );
        assert!(report.ok(), "{:?}", report.problems);
        assert_eq!(report.checked, 1);
    }
}
