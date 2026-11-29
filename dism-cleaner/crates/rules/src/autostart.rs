//! Programs Windows starts by itself: the `Run` keys and the Startup folders.
//!
//! The rule of this program is that a change must be perfectly reversible and must
//! not destroy anything, so «disable» here means *hide*, not delete:
//!
//! * a registry value is renamed to `Dism+++ disabled: <name>` in the same key —
//!   the program and its command line stay exactly as they were;
//! * a file in a Startup folder is moved into
//!   `%LOCALAPPDATA%\DismCleaner\disabled-autostart\<source>__<name>`;
//! * «включить обратно» moves both back.
//!
//! The state is therefore visible without any journal: a value with the prefix is
//! disabled, a file in the disabled folder is disabled, everything else runs at
//! the next sign-in. Nothing here starts anything or deletes anything, and no
//! command is ever executed — commands are only shown as text.
//!
//! Reading and writing go through [`AutostartHost`], so the whole logic is tested
//! against a fake table instead of the real machine.

use std::path::{Path, PathBuf};

/// Prefix that marks a hidden registry value. Part of the on-disk state: changing
/// it would orphan values disabled by an older version, so it never changes.
pub const DISABLED_PREFIX: &str = "Dism+++ disabled: ";

/// One of the four `Run` keys.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RunSource {
    /// `HKCU\...\Run` — starts for this user only.
    User,
    /// `HKLM\...\Run` — starts for every user on the machine.
    Machine,
    /// The 32-bit view of the user key.
    User32,
    /// The 32-bit view of the machine key.
    Machine32,
}

impl RunSource {
    pub fn key(self) -> &'static str {
        match self {
            RunSource::User => {
                r"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run"
            }
            RunSource::Machine => {
                r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Run"
            }
            RunSource::User32 => {
                r"HKEY_CURRENT_USER\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run"
            }
            RunSource::Machine32 => {
                r"HKLM\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Run"
            }
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            RunSource::User => crate::tr!("реестр · этот пользователь"),
            RunSource::Machine => crate::tr!("реестр · все пользователи"),
            RunSource::User32 => crate::tr!("реестр · этот пользователь (32 бита)"),
            RunSource::Machine32 => crate::tr!("реестр · все пользователи (32 бита)"),
        }
    }

    /// Tag used by the fake host in tests.
    #[cfg(test)]
    fn tag(self) -> &'static str {
        match self {
            RunSource::User => "user",
            RunSource::Machine => "machine",
            RunSource::User32 => "user32",
            RunSource::Machine32 => "machine32",
        }
    }

    const ALL: [RunSource; 4] = [
        RunSource::User,
        RunSource::Machine,
        RunSource::User32,
        RunSource::Machine32,
    ];
}

/// One of the two Startup folders.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FolderSource {
    /// `%APPDATA%\...\Startup` — this user.
    User,
    /// `%ProgramData%\...\Startup` — every user.
    Common,
}

impl FolderSource {
    pub fn path(self) -> PathBuf {
        match self {
            FolderSource::User => {
                let base = std::env::var_os("APPDATA")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("."));
                base.join(r"Microsoft\Windows\Start Menu\Programs\Startup")
            }
            FolderSource::Common => {
                let base = std::env::var_os("ProgramData")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("."));
                base.join(r"Microsoft\Windows\Start Menu\Programs\Startup")
            }
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            FolderSource::User => crate::tr!("папка автозапуска · этот пользователь"),
            FolderSource::Common => crate::tr!("папка автозапуска · все пользователи"),
        }
    }

    fn tag(self) -> &'static str {
        match self {
            FolderSource::User => "startup-user",
            FolderSource::Common => "startup-common",
        }
    }

    const ALL: [FolderSource; 2] = [FolderSource::User, FolderSource::Common];
}

/// Where one entry lives.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    Run(RunSource),
    Folder(FolderSource),
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Source::Run(source) => source.label(),
            Source::Folder(source) => source.label(),
        }
    }

    fn order(self) -> u8 {
        match self {
            Source::Run(RunSource::User) => 0,
            Source::Run(RunSource::Machine) => 1,
            Source::Run(RunSource::User32) => 2,
            Source::Run(RunSource::Machine32) => 3,
            Source::Folder(FolderSource::User) => 4,
            Source::Folder(FolderSource::Common) => 5,
        }
    }

    /// Short label for the row: where the entry lives, in two or three words.
    pub fn short(self) -> &'static str {
        match self {
            Source::Run(RunSource::User) => "HKCU",
            Source::Run(RunSource::Machine) => "HKLM",
            Source::Run(RunSource::User32) => "HKCU 32",
            Source::Run(RunSource::Machine32) => "HKLM 32",
            Source::Folder(FolderSource::User) => crate::tr!("папка"),
            Source::Folder(FolderSource::Common) => crate::tr!("папка (все)"),
        }
    }
}

/// Where disabled startup files are kept.
pub fn disabled_files_dir() -> PathBuf {
    if let Some(base) = std::env::var_os("LOCALAPPDATA") {
        return PathBuf::from(base)
            .join("DismCleaner")
            .join("disabled-autostart");
    }
    crate::winapi::writable_dir().join("disabled-autostart")
}

/// One program Windows would start by itself.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Entry {
    pub source: Source,
    /// Value name, or file name in a Startup folder.
    pub name: String,
    /// Command line (registry) or path of the shortcut (folder). For a disabled
    /// file the original path is shown, so the user knows what it was.
    pub command: String,
    /// Does it start at the next sign-in?
    pub enabled: bool,
}

impl Entry {
    /// Stable text for logs: where + name.
    pub fn key(&self) -> String {
        format!("{}|{}", self.source.label(), self.name)
    }
}

/// Reading and hiding startup entries, behind a trait for tests.
pub trait AutostartHost {
    fn run_values(&self, source: RunSource) -> Vec<(String, String)>;
    fn run_value(&self, source: RunSource, name: &str) -> Option<String>;
    fn move_run_value(&mut self, source: RunSource, from: &str, to: &str)
        -> Result<(), String>;
    fn folder_files(&self, source: FolderSource) -> Vec<String>;
    fn disabled_folder_files(&self, source: FolderSource) -> Vec<String>;
    fn move_folder_file(
        &mut self,
        source: FolderSource,
        name: &str,
        hide: bool,
    ) -> Result<(), String>;
}

/// Name a file gets inside the disabled folder.
pub fn hidden_file_name(source: FolderSource, name: &str) -> String {
    format!("{}__{name}", source.tag())
}

/// Original file name of a hidden file, if it belongs to `source`.
pub fn restore_file_name(source: FolderSource, hidden: &str) -> Option<String> {
    hidden
        .strip_prefix(&format!("{}__", source.tag()))
        .map(str::to_string)
}

/// Every startup entry Windows knows about, enabled first inside each source.
pub fn entries(host: &dyn AutostartHost) -> Vec<Entry> {
    let mut all: Vec<Entry> = Vec::new();
    for source in RunSource::ALL {
        for (name, command) in host.run_values(source) {
            if let Some(real) = name.strip_prefix(DISABLED_PREFIX) {
                if real.trim().is_empty() {
                    continue;
                }
                all.push(Entry {
                    source: Source::Run(source),
                    name: real.to_string(),
                    command,
                    enabled: false,
                });
            } else if !name.trim().is_empty() {
                all.push(Entry {
                    source: Source::Run(source),
                    name,
                    command,
                    enabled: true,
                });
            }
        }
    }
    for source in FolderSource::ALL {
        let base = source.path();
        for name in host.folder_files(source) {
            all.push(Entry {
                source: Source::Folder(source),
                command: base.join(&name).to_string_lossy().to_string(),
                name,
                enabled: true,
            });
        }
        for hidden in host.disabled_folder_files(source) {
            let Some(name) = restore_file_name(source, &hidden) else {
                continue;
            };
            all.push(Entry {
                source: Source::Folder(source),
                command: base.join(&name).to_string_lossy().to_string(),
                name,
                enabled: false,
            });
        }
    }
    all.sort_by(|a, b| {
        a.source
            .order()
            .cmp(&b.source.order())
            .then_with(|| b.enabled.cmp(&a.enabled))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    all
}

/// Hide one entry from the next sign-in, or bring it back.
///
/// The result is read again through the same host: "moved" is not the same as
/// "hidden".
pub fn set_enabled(
    host: &mut dyn AutostartHost,
    entry: &Entry,
    enabled: bool,
) -> Result<(), String> {
    match entry.source {
        Source::Run(source) => {
            let (from, to) = if enabled {
                (
                    format!("{DISABLED_PREFIX}{}", entry.name),
                    entry.name.clone(),
                )
            } else {
                (
                    entry.name.clone(),
                    format!("{DISABLED_PREFIX}{}", entry.name),
                )
            };
            host.move_run_value(source, &from, &to)?;
            let seen = host.run_value(source, &to);
            if seen.is_some() {
                Ok(())
            } else {
                Err(crate::tr!("значение не появилось после переименования").to_string())
            }
        }
        Source::Folder(source) => {
            host.move_folder_file(source, &entry.name, !enabled)?;
            let now = if enabled {
                host.folder_files(source)
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(&entry.name))
            } else {
                host.disabled_folder_files(source)
                    .iter()
                    .any(|hidden| restore_file_name(source, hidden).as_deref()
                        == Some(entry.name.as_str()))
            };
            if now {
                Ok(())
            } else {
                Err(crate::tr!("файл не оказался на новом месте").to_string())
            }
        }
    }
}

/// The real startup list: registry and files.
pub struct WindowsAutostartHost;

impl AutostartHost for WindowsAutostartHost {
    fn run_values(&self, source: RunSource) -> Vec<(String, String)> {
        let key = source.key();
        let Some(names) = crate::winapi::reg_values(key) else {
            return Vec::new();
        };
        names
            .into_iter()
            .filter_map(|name| {
                let value = crate::winapi::reg_query(key, Some(&name))?;
                let command = crate::winapi::reg_value_to_string(&value);
                Some((name, command))
            })
            .collect()
    }

    fn run_value(&self, source: RunSource, name: &str) -> Option<String> {
        let value = crate::winapi::reg_query(source.key(), Some(name))?;
        Some(crate::winapi::reg_value_to_string(&value))
    }

    fn move_run_value(
        &mut self,
        source: RunSource,
        from: &str,
        to: &str,
    ) -> Result<(), String> {
        crate::winapi::reg_move(source.key(), source.key(), Some(from), Some(to), false)
            .map_err(|code| crate::tf!("реестр отказал, код {0}", format!("{:}", code)))
    }

    fn folder_files(&self, source: FolderSource) -> Vec<String> {
        file_names(&source.path())
    }

    fn disabled_folder_files(&self, source: FolderSource) -> Vec<String> {
        file_names(&disabled_files_dir())
            .into_iter()
            .filter(|name| restore_file_name(source, name).is_some())
            .collect()
    }

    fn move_folder_file(
        &mut self,
        source: FolderSource,
        name: &str,
        hide: bool,
    ) -> Result<(), String> {
        let startup = source.path();
        let hidden_dir = disabled_files_dir();
        let (from, to) = if hide {
            (
                startup.join(name),
                hidden_dir.join(hidden_file_name(source, name)),
            )
        } else {
            (
                hidden_dir.join(hidden_file_name(source, name)),
                startup.join(name),
            )
        };
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| crate::tf!("не удалось создать {0}: {1}", format!("{:}", parent.display()), format!("{:}", error)))?;
        }
        std::fs::rename(&from, &to)
            .map_err(|error| crate::tf!("не удалось перенести {0}: {1}", format!("{:}", from.display()), format!("{:}", error)))
    }
}

fn file_names(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|entry| entry.path().is_file())
        .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
        // `desktop.ini` lives in every shell folder; it is not a startup program.
        .filter(|name| {
            !name.eq_ignore_ascii_case("desktop.ini") && !name.starts_with('.')
        })
        .collect();
    names.sort();
    names
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::rc::Rc;

    /// A startup list substituted by a table.
    #[derive(Clone, Default)]
    struct FakeHost {
        /// Run values: source tag → (name → command).
        runs: Rc<RefCell<BTreeMap<&'static str, BTreeMap<String, String>>>>,
        /// Visible startup files: source tag → names.
        files: Rc<RefCell<BTreeMap<&'static str, Vec<String>>>>,
        /// Hidden files as they sit in the disabled folder.
        hidden: Rc<RefCell<Vec<String>>>,
        fail: Rc<RefCell<bool>>,
    }

    impl FakeHost {
        fn with_run(self, source: RunSource, name: &str, command: &str) -> FakeHost {
            self.runs
                .borrow_mut()
                .entry(source.tag())
                .or_default()
                .insert(name.to_string(), command.to_string());
            self
        }

        fn with_file(self, source: FolderSource, name: &str) -> FakeHost {
            self.files
                .borrow_mut()
                .entry(source.tag())
                .or_default()
                .push(name.to_string());
            self
        }

        fn names(&self, source: RunSource) -> Vec<String> {
            self.runs
                .borrow()
                .get(source.tag())
                .map(|values| values.keys().cloned().collect())
                .unwrap_or_default()
        }
    }

    impl AutostartHost for FakeHost {
        fn run_values(&self, source: RunSource) -> Vec<(String, String)> {
            self.runs
                .borrow()
                .get(source.tag())
                .map(|values| {
                    values
                        .iter()
                        .map(|(name, command)| (name.clone(), command.clone()))
                        .collect()
                })
                .unwrap_or_default()
        }

        fn run_value(&self, source: RunSource, name: &str) -> Option<String> {
            self.runs
                .borrow()
                .get(source.tag())
                .and_then(|values| values.get(name).cloned())
        }

        fn move_run_value(
            &mut self,
            source: RunSource,
            from: &str,
            to: &str,
        ) -> Result<(), String> {
            if *self.fail.borrow() {
                return Err("отказано".to_string());
            }
            let mut runs = self.runs.borrow_mut();
            let values = runs.entry(source.tag()).or_default();
            let command = values
                .remove(from)
                .ok_or_else(|| format!("нет значения {from}"))?;
            values.insert(to.to_string(), command);
            Ok(())
        }

        fn folder_files(&self, source: FolderSource) -> Vec<String> {
            self.files
                .borrow()
                .get(source.tag())
                .cloned()
                .unwrap_or_default()
        }

        fn disabled_folder_files(&self, source: FolderSource) -> Vec<String> {
            self.hidden
                .borrow()
                .iter()
                .filter(|name| restore_file_name(source, name).is_some())
                .cloned()
                .collect()
        }

        fn move_folder_file(
            &mut self,
            source: FolderSource,
            name: &str,
            hide: bool,
        ) -> Result<(), String> {
            if *self.fail.borrow() {
                return Err("отказано".to_string());
            }
            let hidden = hidden_file_name(source, name);
            let mut files = self.files.borrow_mut();
            let visible = files.entry(source.tag()).or_default();
            if hide {
                visible.retain(|item| item != name);
                self.hidden.borrow_mut().push(hidden);
            } else {
                self.hidden.borrow_mut().retain(|item| item != &hidden);
                visible.push(name.to_string());
            }
            Ok(())
        }
    }

    fn setup() -> FakeHost {
        FakeHost::default()
            .with_run(RunSource::User, "OneDrive", r"C:\...\OneDrive.exe /background")
            .with_run(RunSource::User, "Steam", r"C:\Steam\steam.exe -silent")
            .with_run(RunSource::Machine, "SecurityHealth", r"C:\...\SecurityHealthSystray.exe")
            .with_file(FolderSource::User, "Мой ярлык.lnk")
    }

    #[test]
    fn entries_come_from_every_source_with_state() {
        let host = setup();
        let all = entries(&host);
        assert!(all.len() >= 4, "{all:?}");
        assert!(all
            .iter()
            .any(|entry| entry.name == "OneDrive" && entry.enabled));
        assert!(all
            .iter()
            .any(|entry| entry.name == "SecurityHealth"
                && entry.source == Source::Run(RunSource::Machine)));
        assert!(all
            .iter()
            .any(|entry| entry.name == "Мой ярлык.lnk"
                && entry.source == Source::Folder(FolderSource::User)));
    }

    #[test]
    fn a_hidden_value_is_listed_as_disabled_with_its_own_name() {
        let host = FakeHost::default().with_run(
            RunSource::User,
            &format!("{DISABLED_PREFIX}Steam"),
            r"C:\Steam\steam.exe",
        );
        let all = entries(&host);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].name, "Steam");
        assert!(!all[0].enabled);
    }

    #[test]
    fn disabling_renames_and_enabling_puts_it_back() {
        let mut host = setup();
        let all = entries(&host);
        let steam = all
            .iter()
            .find(|entry| entry.name == "Steam")
            .expect("Steam");
        set_enabled(&mut host, steam, false).expect("отключить");
        let names = host.names(RunSource::User);
        assert!(
            names.iter().any(|name| name == &format!("{DISABLED_PREFIX}Steam")),
            "{names:?}"
        );
        assert!(!names.iter().any(|name| name == "Steam"));
        let after = entries(&host);
        let disabled = after
            .iter()
            .find(|entry| entry.name == "Steam")
            .expect("Steam после");
        assert!(!disabled.enabled);
        set_enabled(&mut host, disabled, true).expect("включить");
        assert!(host.names(RunSource::User).iter().any(|name| name == "Steam"));
    }

    #[test]
    fn a_startup_file_moves_to_the_hidden_folder_and_back() {
        let mut host = setup();
        let all = entries(&host);
        let file = all
            .iter()
            .find(|entry| entry.source == Source::Folder(FolderSource::User))
            .expect("файл");
        set_enabled(&mut host, file, false).expect("спрятать");
        assert!(host
            .disabled_folder_files(FolderSource::User)
            .iter()
            .any(|name| name == "startup-user__Мой ярлык.lnk"));
        let after = entries(&host);
        let hidden = after
            .iter()
            .find(|entry| entry.source == Source::Folder(FolderSource::User))
            .expect("файл после");
        assert!(!hidden.enabled);
        set_enabled(&mut host, hidden, true).expect("вернуть");
        assert!(host
            .folder_files(FolderSource::User)
            .iter()
            .any(|name| name == "Мой ярлык.lnk"));
    }

    #[test]
    fn a_refused_move_is_an_error_not_a_silent_success() {
        let mut host = setup();
        *host.fail.borrow_mut() = true;
        let all = entries(&host);
        let steam = all.iter().find(|entry| entry.name == "Steam").expect("Steam");
        let error = set_enabled(&mut host, steam, false).expect_err("должен отказать");
        assert!(error.contains("отказано"), "{error}");
    }

    #[test]
    fn hidden_file_names_round_trip_per_source() {
        for source in FolderSource::ALL {
            let hidden = hidden_file_name(source, "Мой ярлык.lnk");
            assert_eq!(
                restore_file_name(source, &hidden).as_deref(),
                Some("Мой ярлык.lnk")
            );
            // A file hidden from the other folder is not this folder's.
            let other = if source == FolderSource::User {
                FolderSource::Common
            } else {
                FolderSource::User
            };
            assert!(restore_file_name(other, &hidden).is_none());
        }
    }

    #[test]
    fn the_disabled_prefix_never_changes() {
        // Values from older versions stay recognisable only while this is stable.
        assert_eq!(DISABLED_PREFIX, "Dism+++ disabled: ");
    }

    #[test]
    fn entries_are_grouped_and_sorted() {
        let host = setup();
        let all = entries(&host);
        let orders: Vec<u8> = all.iter().map(|entry| entry.source.order()).collect();
        let mut sorted = orders.clone();
        sorted.sort();
        assert_eq!(orders, sorted, "сначала реестр пользователя, потом машина и папки");
        // Enabled entries before disabled ones inside one source.
        let user_runs: Vec<bool> = all
            .iter()
            .filter(|entry| entry.source == Source::Run(RunSource::User))
            .map(|entry| entry.enabled)
            .collect();
        assert!(user_runs.iter().take_while(|enabled| **enabled).count() == user_runs.len());
    }
}
