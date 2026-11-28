//! Where the program was started from, and what that place permits.
//!
//! The approved rule is simple: a copy that an ordinary user could replace may
//! only look. A program started from the profile, a project folder, a cloud or a
//! network share can be swapped by anything else running as that user — including
//! a program the user never meant to run — and the swapped copy would then ask
//! for administrator rights. So the folder decides, not the file name and not the
//! presence of administrator rights.
//!
//! [`classify`] answers with [`LaunchPlace`]: `Installed` only when Windows says
//! that this account cannot change either the program file or its folder.
//! Everything else, including "Windows could not tell", is `Portable`.

use std::path::Path;

/// How this copy of the program sits on disk.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LaunchPlace {
    /// Installed into a folder an ordinary user cannot change. System changes are
    /// allowed here (subject to the rules being trusted).
    Installed,
    /// Any other folder: viewing and estimating only.
    Portable,
}

impl LaunchPlace {
    /// May this copy change the machine?
    pub fn may_change(self) -> bool {
        matches!(self, LaunchPlace::Installed)
    }

    /// Short phrase for the status bar.
    pub fn label(self) -> &'static str {
        match self {
            LaunchPlace::Installed => "установленная программа",
            LaunchPlace::Portable => "переносимая копия — только просмотр",
        }
    }

    /// The sentence shown when the program refuses to change anything.
    pub fn detail(self) -> &'static str {
        match self {
            LaunchPlace::Installed => {
                "Программа установлена в защищённую папку: обычный пользователь не может \
                 заменить её файлы, поэтому изменения системы разрешены."
            }
            LaunchPlace::Portable => {
                "Программа запущена из папки, которую может изменить обычный пользователь \
                 (профиль, папка проекта, облачная или сетевая папка). В таком виде она \
                 показывает списки и оценивает объём, но не меняет систему: подменить файл \
                 программы здесь может кто угодно под этим пользователем, и повышение прав \
                 запустило бы подменённый файл.\n\nУстановите программу в \
                 C:\\Program Files\\DismCleaner или C:\\DismCleaner и запустите оттуда — \
                 тогда изменения станут доступны."
            }
        }
    }
}

/// What the file system says about a folder.
///
/// A trait, not a direct call, so the decision can be tested without touching
/// real access lists.
pub trait FolderFacts {
    /// Can an ordinary user write, replace or delete this file?
    ///
    /// `None` — Windows could not tell; callers must treat it as unsafe.
    fn users_may_change(&self, path: &Path) -> Option<bool>;

    /// Can an ordinary user replace or remove entries already inside this folder?
    fn users_may_replace_children(&self, dir: &Path) -> Option<bool>;
}

/// Real folders, real access lists.
pub struct WindowsFacts;

impl FolderFacts for WindowsFacts {
    fn users_may_change(&self, path: &Path) -> Option<bool> {
        dism_rules::winapi::users_may_change(path)
    }

    fn users_may_replace_children(&self, dir: &Path) -> Option<bool> {
        dism_rules::winapi::users_may_replace_children(dir)
    }
}

/// Decide the place from the executable path and what Windows says about it.
///
/// Both the file and its folder matter: a read-only file in a folder whose
/// entries can be replaced can simply be swapped, and a locked folder with a
/// writable file is no better.
pub fn classify(exe: &Path, facts: &dyn FolderFacts) -> LaunchPlace {
    let Some(dir) = exe.parent() else {
        return LaunchPlace::Portable;
    };
    let file_writable = facts.users_may_change(exe);
    let dir_replaceable = facts.users_may_replace_children(dir);
    if file_writable == Some(false) && dir_replaceable == Some(false) {
        LaunchPlace::Installed
    } else {
        LaunchPlace::Portable
    }
}

/// Classify the running program.
pub fn detect() -> LaunchPlace {
    match std::env::current_exe() {
        Ok(exe) => classify(&exe, &WindowsFacts),
        Err(_) => LaunchPlace::Portable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::path::PathBuf;

    /// A folder tree with answers chosen by the test.
    #[derive(Default)]
    struct FakeFacts {
        file: HashMap<String, Option<bool>>,
        children: HashMap<String, Option<bool>>,
    }

    impl FakeFacts {
        fn new() -> FakeFacts {
            FakeFacts::default()
        }

        fn file(mut self, path: &str, answer: Option<bool>) -> FakeFacts {
            self.file.insert(path.to_lowercase(), answer);
            self
        }

        fn children(mut self, path: &str, answer: Option<bool>) -> FakeFacts {
            self.children.insert(path.to_lowercase(), answer);
            self
        }
    }

    impl FolderFacts for FakeFacts {
        fn users_may_change(&self, path: &Path) -> Option<bool> {
            self.file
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

    fn exe() -> PathBuf {
        PathBuf::from(r"C:\Program Files\DismCleaner\dism-cleaner.exe")
    }

    #[test]
    fn an_installed_copy_may_change_the_system() {
        let facts = FakeFacts::new()
            .file(r"C:\Program Files\DismCleaner\dism-cleaner.exe", Some(false))
            .children(r"C:\Program Files\DismCleaner", Some(false));
        assert_eq!(classify(&exe(), &facts), LaunchPlace::Installed);
        assert!(LaunchPlace::Installed.may_change());
    }

    #[test]
    fn a_writable_folder_makes_the_copy_portable_even_if_the_file_is_locked() {
        // The classic hole: a read-only program file inside a folder whose entries
        // the user can replace. Replacing the folder replaces the program.
        let facts = FakeFacts::new()
            .file(r"C:\Program Files\DismCleaner\dism-cleaner.exe", Some(false))
            .children(r"C:\Program Files\DismCleaner", Some(true));
        assert_eq!(classify(&exe(), &facts), LaunchPlace::Portable);
        assert!(!classify(&exe(), &facts).may_change());
    }

    #[test]
    fn a_writable_program_file_makes_the_copy_portable() {
        let facts = FakeFacts::new()
            .file(r"C:\Program Files\DismCleaner\dism-cleaner.exe", Some(true))
            .children(r"C:\Program Files\DismCleaner", Some(false));
        assert_eq!(classify(&exe(), &facts), LaunchPlace::Portable);
    }

    #[test]
    fn unknown_rights_are_not_trusted() {
        // Windows could not read the access list: the safe answer is "look only".
        let facts = FakeFacts::new();
        assert_eq!(classify(&exe(), &facts), LaunchPlace::Portable);
        let facts = FakeFacts::new().children(r"C:\Program Files\DismCleaner", Some(false));
        assert_eq!(classify(&exe(), &facts), LaunchPlace::Portable);
    }

    #[test]
    fn a_portable_copy_stays_read_only_even_with_administrator_rights() {
        // Being an administrator changes nothing: the question is whether the
        // folder could have been replaced before the program asked for rights.
        let portable = LaunchPlace::Portable;
        assert!(!portable.may_change());
        assert!(portable.label().contains("только просмотр"));
        assert!(portable.detail().contains("C:\\DismCleaner"));
    }

    #[test]
    fn an_executable_without_a_folder_is_portable() {
        let facts = FakeFacts::new();
        assert_eq!(
            classify(Path::new("dism-cleaner.exe"), &facts),
            LaunchPlace::Portable
        );
    }
}
