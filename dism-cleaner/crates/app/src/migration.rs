//! User data left behind by the old launcher.
//!
//! The first launcher copied the whole program into
//! `%LOCALAPPDATA%\DismCleaner\run` and started it from there. That folder is not
//! an install: an ordinary user can replace its files, so the program refuses to
//! change the system from it. The files are also not needed any more.
//!
//! Two things are worth keeping: the presets the user saved while running from
//! that copy. Everything else — executables, rules, logs — is either rebuilt from
//! the release or belongs to the old program.
//!
//! This module only *plans* and *copies* user files:
//!
//! * nothing from the old folder is ever executed;
//! * presets are copied, never moved, and an existing file is never overwritten;
//! * removal is a separate, explicit choice and only touches the folder that looks
//!   like the old program copy.
//!
//! The window shows the plan and the user decides; nothing here runs by itself.

use std::path::{Path, PathBuf};

/// Folder the old launcher used.
pub fn legacy_root() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
    let root = base.join("DismCleaner").join("run");
    if root.is_dir() {
        Some(root)
    } else {
        None
    }
}

/// Is this folder a copy of the old program (not some random folder)?
pub fn looks_like_legacy(root: &Path) -> bool {
    root.join("dism-cleaner.exe").is_file() || root.join("dism-scan.exe").is_file()
}

/// What migrating the old folder would copy.
#[derive(Clone, Debug, Default)]
pub struct MigrationPlan {
    /// Files to copy: `(from, to)`.
    pub copies: Vec<(PathBuf, PathBuf)>,
    /// Names that already exist in the target and are left untouched.
    pub existing: Vec<String>,
    /// Old presets that are not `.txt` and are not copied.
    pub ignored: Vec<String>,
}

impl MigrationPlan {
    pub fn is_empty(&self) -> bool {
        self.copies.is_empty()
    }

    /// Short line for the window and the log.
    pub fn summary(&self) -> String {
        let mut text = dism_rules::tf!("наборов к переносу: {0}", format!("{:}", self.copies.len()));
        if !self.existing.is_empty() {
            text.push_str(&dism_rules::tf!(", уже есть: {0}", format!("{:}", self.existing.len())));
        }
        if !self.ignored.is_empty() {
            text.push_str(&dism_rules::tf!(", пропущено файлов: {0}", format!("{:}", self.ignored.len())));
        }
        text
    }
}

/// Plan copying the old presets into `data_dir`.
///
/// Only `*.txt` files from `<legacy>/presets` are considered: that is the format
/// the program writes. A file with the same name in the target wins, because it is
/// the one the user sees now.
pub fn plan(legacy: &Path, data_dir: &Path) -> MigrationPlan {
    let mut plan = MigrationPlan::default();
    let source = legacy.join("presets");
    let Ok(entries) = std::fs::read_dir(&source) else {
        return plan;
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .collect();
    files.sort();
    for file in files {
        let Some(name) = file.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let is_text = file
            .extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| ext.eq_ignore_ascii_case("txt"))
            .unwrap_or(false);
        if !is_text {
            plan.ignored.push(name.to_string());
            continue;
        }
        let target = data_dir.join(name);
        let already = plan
            .existing
            .iter()
            .any(|seen| seen.eq_ignore_ascii_case(name))
            || target.exists();
        if already {
            plan.existing.push(name.to_string());
            continue;
        }
        plan.copies.push((file.clone(), target));
    }
    plan
}

/// Copy the planned files. Returns how many were copied.
pub fn apply(plan: &MigrationPlan) -> Result<usize, String> {
    let mut copied = 0usize;
    for (from, to) in &plan.copies {
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|error| {
                dism_rules::tf!("не удалось создать {0}: {1}", format!("{:}", parent.display()), format!("{:}", error))
            })?;
        }
        std::fs::copy(from, to).map_err(|error| {
            dism_rules::tf!("не удалось скопировать {0} в {1}: {2}", format!("{:}", from.display()), format!("{:}", to.display()), format!("{:}", error))
        })?;
        copied += 1;
    }
    Ok(copied)
}

/// What removing the old folder did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoveResult {
    Removed,
    /// Refused: the folder does not look like the old copy.
    NotALegacyCopy,
    Failed(String),
}

/// Remove the old folder, but only after checking what it is.
///
/// This deletes executables and rules of the old copy. User presets are not
/// deleted: the caller must copy them first, and the function refuses to run when
/// presets are still there and were not migrated — a lost preset cannot be
/// recreated.
pub fn remove_legacy(legacy: &Path, data_dir: &Path) -> RemoveResult {
    if !looks_like_legacy(legacy) {
        return RemoveResult::NotALegacyCopy;
    }
    let remaining = plan(legacy, data_dir);
    if !remaining.copies.is_empty() {
        return RemoveResult::Failed(
            dism_rules::tr!("в старой копии есть наборы, которые ещё не перенесены").to_string(),
        );
    }
    match std::fs::remove_dir_all(legacy) {
        Ok(()) => RemoveResult::Removed,
        Err(error) => RemoveResult::Failed(dism_rules::tf!("не удалось удалить: {0}", format!("{:}", error))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn root(name: &str) -> PathBuf {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-tmp")
            .join(name);
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("run/presets")).expect("папки");
        fs::create_dir_all(root.join("data")).expect("папки");
        root
    }

    fn legacy(root: &Path) -> PathBuf {
        root.join("run")
    }

    fn data(root: &Path) -> PathBuf {
        root.join("data")
    }

    #[test]
    fn presets_are_copied_and_nothing_else_is() {
        let root = root("migration-plan");
        fs::write(legacy(&root).join("dism-cleaner.exe"), b"exe").expect("файл");
        fs::write(legacy(&root).join("presets/мой.txt"), b"preset").expect("файл");
        fs::write(legacy(&root).join("presets/readme.md"), b"text").expect("файл");
        let plan = plan(&legacy(&root), &data(&root));
        assert_eq!(plan.copies.len(), 1);
        assert!(plan.copies[0].1.ends_with("мой.txt"));
        assert_eq!(plan.ignored, vec!["readme.md".to_string()]);
        assert!(looks_like_legacy(&legacy(&root)));
    }

    #[test]
    fn an_existing_preset_is_not_overwritten() {
        let root = root("migration-existing");
        fs::write(legacy(&root).join("presets/общий.txt"), b"old").expect("файл");
        fs::write(data(&root).join("общий.txt"), b"new").expect("файл");
        let plan = plan(&legacy(&root), &data(&root));
        assert!(plan.copies.is_empty());
        assert_eq!(plan.existing, vec!["общий.txt".to_string()]);
    }

    #[test]
    fn apply_copies_and_keeps_the_source() {
        let root = root("migration-apply");
        fs::write(legacy(&root).join("presets/мой.txt"), b"preset").expect("файл");
        let plan = plan(&legacy(&root), &data(&root));
        assert_eq!(apply(&plan).expect("копирование"), 1);
        assert!(data(&root).join("мой.txt").is_file());
        assert!(legacy(&root).join("presets/мой.txt").is_file(), "источник не тронут");
    }

    #[test]
    fn a_foreign_folder_is_not_removed() {
        let root = root("migration-foreign");
        assert_eq!(
            remove_legacy(&legacy(&root), &data(&root)),
            RemoveResult::NotALegacyCopy
        );
        assert!(legacy(&root).is_dir());
    }

    #[test]
    fn removal_refuses_while_presets_are_not_migrated() {
        let root = root("migration-unmigrated");
        fs::write(legacy(&root).join("dism-cleaner.exe"), b"exe").expect("файл");
        fs::write(legacy(&root).join("presets/мой.txt"), b"preset").expect("файл");
        match remove_legacy(&legacy(&root), &data(&root)) {
            RemoveResult::Failed(reason) => assert!(reason.contains("не перенесены"), "{reason}"),
            other => panic!("ожидался отказ, а не {other:?}"),
        }
        assert!(legacy(&root).is_dir());
    }

    #[test]
    fn removal_after_migration_removes_the_old_copy_only() {
        let root = root("migration-remove");
        fs::write(legacy(&root).join("dism-cleaner.exe"), b"exe").expect("файл");
        fs::write(legacy(&root).join("presets/мой.txt"), b"preset").expect("файл");
        let plan = plan(&legacy(&root), &data(&root));
        apply(&plan).expect("копирование");
        assert_eq!(
            remove_legacy(&legacy(&root), &data(&root)),
            RemoveResult::Removed
        );
        assert!(!legacy(&root).exists());
        assert!(data(&root).join("мой.txt").is_file(), "набор остался");
    }

    #[test]
    fn an_absent_folder_is_not_found() {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/test-tmp");
        let missing = base.join("no-such-legacy-folder");
        assert!(!looks_like_legacy(&missing));
        assert_eq!(
            remove_legacy(&missing, &base),
            RemoveResult::NotALegacyCopy
        );
    }
}
