//! Orchestration: pick the applicable `<Scan>`, run its actions, report progress.

use std::sync::atomic::{AtomicBool, Ordering};

use crate::actions::{self, Ctx, Outcome};
use crate::cond::{self, SysProbe};
use crate::model::{Action, CleanItem, RuleSet, Scan};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemStatus {
    /// Actions ran (or were simulated) successfully.
    Done,
    /// Rule matched, but every action needs a native engine we do not have.
    Unsupported,
    /// No `<Scan>` variant matched this machine.
    NoApplicable,
    /// Cannot evaluate an exclusion — skipped on purpose, nothing deleted.
    Skipped,
    /// Cancelled by the user.
    Cancelled,
}

#[derive(Debug, Clone)]
pub struct ItemResult {
    pub name: String,
    pub bytes: u64,
    pub files: u64,
    pub dirs: u64,
    pub errors: u64,
    /// Failures by reason, so the UI can say "нет прав 40" instead of "ошибки".
    pub denied: u64,
    pub busy: u64,
    pub vanished: u64,
    pub other_err: u64,
    /// Entries queued for deletion at the next reboot (locked right now).
    pub deferred: u64,
    /// Bytes per drive letter; `'?'` marks paths without a drive letter.
    pub drives: Vec<(char, u64)>,
    pub status: ItemStatus,
    /// The rule was skipped as a whole; typed so the row status does not depend
    /// on the wording of a note.
    pub skipped: bool,
    /// The size cannot be known before the operation.
    pub size_unknown: bool,
    /// Failed entries (capped), used to offer "delete at reboot" after a run.
    pub failures: Vec<crate::actions::Failure>,
    pub notes: Vec<String>,
}

impl ItemResult {
    fn new(item: &CleanItem) -> ItemResult {
        ItemResult {
            name: item.name.clone(),
            bytes: 0,
            files: 0,
            dirs: 0,
            errors: 0,
            denied: 0,
            busy: 0,
            vanished: 0,
            other_err: 0,
            deferred: 0,
            drives: Vec::new(),
            status: ItemStatus::Done,
            skipped: false,
            size_unknown: false,
            failures: Vec::new(),
            notes: Vec::new(),
        }
    }

    fn absorb(&mut self, o: Outcome) {
        self.bytes += o.bytes;
        self.files += o.files;
        self.dirs += o.dirs;
        self.errors += o.errors;
        self.denied += o.denied;
        self.busy += o.busy;
        self.vanished += o.vanished;
        self.other_err += o.other_err;
        self.deferred += o.deferred;
        for (drive, bytes) in o.drives {
            merge_drive(&mut self.drives, drive, bytes);
        }
        self.skipped |= o.skipped;
        self.size_unknown |= o.size_unknown;
        for failure in o.failures {
            if self.failures.len() < 500 {
                self.failures.push(failure);
            }
        }
        self.notes.extend(o.notes);
    }

    /// Short reason line for the tooltip: `нет прав 40, занято 2`.
    pub fn failure_summary(&self) -> String {
        let mut parts = Vec::new();
        if self.denied > 0 {
            parts.push(crate::tf!("нет прав {0}", format!("{:}", self.denied)));
        }
        if self.busy > 0 {
            parts.push(crate::tf!("занято другими программами {0}", format!("{:}", self.busy)));
        }
        if self.vanished > 0 {
            parts.push(crate::tf!("уже удалено {0}", format!("{:}", self.vanished)));
        }
        if self.other_err > 0 {
            parts.push(crate::tf!("прочие причины {0}", format!("{:}", self.other_err)));
        }
        parts.join(", ")
    }
}

pub struct Engine<'a> {
    pub rules: &'a RuleSet,
    pub probe: &'a dyn SysProbe,
    pub cancel: &'a AtomicBool,
    /// False when the rules may not be trusted: every action then only reports
    /// what it *would* do, and nothing is written or deleted.
    pub allow_mutations: bool,
    /// What a refused delete may do (take ownership, queue for reboot).
    ///
    /// Reporting only by default: rewriting permissions or making a file vanish
    /// at the next reboot is a decision the caller has to ask for explicitly.
    pub policy: actions::Policy,
}

impl<'a> Engine<'a> {
    pub fn new(rules: &'a RuleSet, probe: &'a dyn SysProbe, cancel: &'a AtomicBool) -> Self {
        Engine {
            rules,
            probe,
            cancel,
            allow_mutations: true,
            policy: actions::Policy::REPORT_ONLY,
        }
    }

    /// First `<Scan>` whose `<Applicable>` holds for this machine.
    pub fn applicable_scan<'b>(&self, item: &'b CleanItem) -> Option<&'b Scan> {
        item.scans.iter().find(|s| match &s.applicable {
            None => true,
            Some(c) => cond::eval(c, self.probe),
        })
    }

    /// Sum of `Work` weights, used to render an honest progress bar.
    pub fn total_work(&self, items: &[&CleanItem]) -> u32 {
        items.iter().map(|i| i.max_work()).sum()
    }

    /// Run `items`. When `dry_run` is true nothing is modified on disk.
    pub fn run(
        &self,
        items: &[&CleanItem],
        dry_run: bool,
        progress: &mut dyn FnMut(u32, &str),
    ) -> Vec<ItemResult> {
        let ctx = Ctx {
            probe: self.probe,
            protect: &self.rules.protect,
            cancel: &|| self.cancel.load(Ordering::Relaxed),
            allow_mutations: self.allow_mutations,
            policy: self.policy,
        };
        // Ownership fixes spawn a system tool, so the allowance is per run.
        crate::actions::reset_access_budget();
        // File privileges are needed only by a real pass; an estimate reads
        // metadata that is already visible and must not widen the token.
        if !dry_run && self.allow_mutations {
            crate::winapi::enable_file_privileges();
        }
        let mut out = Vec::new();
        let mut done_work = 0u32;

        for item in items {
            if self.cancel.load(Ordering::Relaxed) {
                let mut r = ItemResult::new(item);
                r.status = ItemStatus::Cancelled;
                out.push(r);
                continue;
            }
            progress(done_work, &item.name);

            let mut res = ItemResult::new(item);
            let Some(scan) = self.applicable_scan(item) else {
                res.status = ItemStatus::NoApplicable;
                done_work += item.max_work();
                out.push(res);
                continue;
            };

            let executable: Vec<&Action> = scan
                .actions
                .iter()
                .filter(|a| match a {
                    Action::Custom { proc_name, .. } => crate::engines::is_known(proc_name),
                    Action::Unsupported { .. } => false,
                    _ => true,
                })
                .collect();

            if executable.is_empty() {
                res.status = ItemStatus::Unsupported;
                for engine in crate::engines::missing_engines(item) {
                    res.notes.push(crate::tf!("нужен движок {0}", format!("{:}", engine)));
                }
                done_work += item.max_work();
                out.push(res);
                continue;
            }

            for action in executable {
                if self.cancel.load(Ordering::Relaxed) {
                    res.status = ItemStatus::Cancelled;
                    break;
                }
                let o = actions::run(action, &ctx, dry_run);
                if o.skipped {
                    res.status = ItemStatus::Skipped;
                }
                res.absorb(o);
            }

            done_work += item.max_work();
            progress(done_work, &item.name);
            out.push(res);
        }
        out
    }
}

/// Add bytes to a per-drive table kept sorted by drive letter.
///
/// The table is small (one entry per drive letter), so a binary search and an
/// insert are cheaper than a map, and callers get a deterministic order.
pub(crate) fn merge_drive(map: &mut Vec<(char, u64)>, drive: char, bytes: u64) {
    match map.binary_search_by_key(&drive, |(d, _)| *d) {
        Ok(i) => map[i].1 += bytes,
        Err(i) => map.insert(i, (drive, bytes)),
    }
}

/// Totals for a whole run, accumulated one [`ItemResult`] at a time.
///
/// The window used to repeat this loop by hand, while the engine had its own
/// copies; a change in how results are merged could miss one of them. The
/// per-rule cap on remembered failures stays in [`ItemResult::absorb`], so
/// accumulating results keeps the existing limit and does not add a global one.
#[derive(Debug, Clone, Default)]
pub struct Totals {
    pub bytes: u64,
    pub files: u64,
    pub errors: u64,
    pub deferred: u64,
    /// Bytes per drive letter, `'?'` for paths without one.
    pub drives: Vec<(char, u64)>,
    pub failures: Vec<crate::actions::Failure>,
}

impl Totals {
    /// Add one rule result to the running totals.
    pub fn add(&mut self, result: &ItemResult) {
        self.bytes += result.bytes;
        self.files += result.files;
        self.errors += result.errors;
        self.deferred += result.deferred;
        for (drive, bytes) in &result.drives {
            merge_drive(&mut self.drives, *drive, *bytes);
        }
        self.failures.extend(result.failures.iter().cloned());
    }
}

/// Bytes per drive over a set of results, biggest share first.
pub fn drives_of(results: &[ItemResult]) -> Vec<(char, u64)> {
    let mut out = Vec::new();
    for r in results {
        for (drive, bytes) in &r.drives {
            merge_drive(&mut out, *drive, *bytes);
        }
    }
    out.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    out
}

/// `C:`, `R:`, or `прочее` for paths without a drive letter.
pub fn drive_label(drive: char) -> String {
    if drive == '?' {
        crate::tr!("прочее").to_string()
    } else {
        format!("{drive}:")
    }
}

/// `C: 1.6 ГБ, R: 56.9 ГБ` for status lines.
pub fn drives_text(drives: &[(char, u64)]) -> String {
    drives
        .iter()
        .filter(|(_, bytes)| *bytes > 0)
        .map(|(drive, bytes)| format!("{} {}", drive_label(*drive), crate::human_bytes(*bytes)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Convenience summary for the UI status bar.
pub fn summarize(results: &[ItemResult]) -> (u64, u64, u64, u64) {
    let bytes = results.iter().map(|r| r.bytes).sum();
    let files = results.iter().map(|r| r.files).sum();
    let errors = results.iter().map(|r| r.errors).sum();
    let skipped = results
        .iter()
        .filter(|r| matches!(r.status, ItemStatus::Unsupported | ItemStatus::NoApplicable | ItemStatus::Skipped))
        .count() as u64;
    (bytes, files, errors, skipped)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cond::MockProbe;
    use crate::model::{Cond, GeneralFlags, Ver};

    fn test_dir(name: &str) -> std::path::PathBuf {
        let base = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join("tmp")
            .join(name);
        let _ = std::fs::remove_dir_all(&base);
        base
    }

    fn item(name: &str, cond: Option<Cond>, action: Action) -> CleanItem {
        CleanItem {
            name_key: name.into(),
            name: name.into(),
            level: 2,
            description: None,
            group_key: "其他".into(),
            group: "Прочее".into(),
            scans: vec![Scan {
                work: 1,
                name: None,
                description: None,
                warning: None,
                applicable: cond,
                rescan: false,
                restart: None,
                actions: vec![action],
                group_raw: None,
            }],
        }
    }

    #[test]
    fn drive_label_keeps_letters_and_names_the_unknown_drive() {
        assert_eq!(drive_label('C'), "C:");
        assert_eq!(drive_label('r'), "r:");
        assert_eq!(drive_label('?'), crate::tr!("прочее"));
    }

    #[test]
    fn totals_merge_drives_and_keep_all_failures() {
        use crate::actions::{Failure, FailureKind};
        let mut first = ItemResult::new(&item(
            "first",
            None,
            Action::Custom {
                proc_name: "x".into(),
                flags: None,
            },
        ));
        first.bytes = 10;
        first.files = 1;
        first.errors = 2;
        first.deferred = 3;
        first.drives = vec![('C', 10)];
        first.failures = vec![Failure {
            path: std::path::PathBuf::from("one"),
            kind: FailureKind::Busy,
        }];
        let mut second = ItemResult::new(&item(
            "second",
            None,
            Action::Custom {
                proc_name: "x".into(),
                flags: None,
            },
        ));
        second.bytes = 20;
        second.files = 4;
        second.drives = vec![('?', 7), ('C', 5)];
        second.failures = vec![
            Failure {
                path: std::path::PathBuf::from("two"),
                kind: FailureKind::Denied,
            },
            Failure {
                path: std::path::PathBuf::from("three"),
                kind: FailureKind::Vanished,
            },
        ];
        let mut totals = Totals::default();
        totals.add(&first);
        totals.add(&second);
        assert_eq!(totals.bytes, 30);
        assert_eq!(totals.files, 5);
        assert_eq!(totals.errors, 2);
        assert_eq!(totals.deferred, 3);
        assert_eq!(totals.drives, vec![('?', 7), ('C', 15)]);
        assert_eq!(totals.failures.len(), 3);
    }

    #[test]
    fn unsupported_engine_is_reported() {
        let rules = RuleSet::default();
        let probe = MockProbe::default();
        let cancel = AtomicBool::new(false);
        let engine = Engine::new(&rules, &probe, &cancel);
        let unknown = "NoSuchEngineFromTheFuture";
        let it = item(
            "WinSxS",
            None,
            Action::Custom {
                proc_name: unknown.into(),
                flags: None,
            },
        );
        let res = engine.run(&[&it], true, &mut |_, _| {});
        assert_eq!(res[0].status, ItemStatus::Unsupported);
        assert!(res[0].notes.iter().any(|n| n.contains(unknown)));
    }

    #[test]
    fn every_declared_engine_is_dispatched() {
        // Guards against the list and the dispatcher drifting apart.
        for name in crate::engines::KNOWN_ENGINES {
            let rules = RuleSet::default();
            let probe = MockProbe::default();
            let cancel = AtomicBool::new(false);
            let engine = Engine::new(&rules, &probe, &cancel);
            let it = item(
                "WinSxS",
                None,
                Action::Custom {
                    proc_name: (*name).to_string(),
                    flags: None,
                },
            );
            let res = engine.run(&[&it], true, &mut |_, _| {});
            assert_ne!(
                res[0].status,
                ItemStatus::Unsupported,
                "движок {name} объявлен, но не обрабатывается"
            );
        }
    }

    #[test]
    fn condition_filters_out_items() {
        let rules = RuleSet::default();
        let mut probe = MockProbe::default();
        probe.version = Ver([6, 1, 7601, 0]);
        let cancel = AtomicBool::new(false);
        let engine = Engine::new(&rules, &probe, &cancel);
        let it = item(
            "только Win10",
            Some(Cond::OsVersion(crate::model::Cmp::Ge, Ver::parse("10.0"))),
            Action::General {
                root: "%0%".into(),
                flags: GeneralFlags::Both,
                queries: vec![],
                excluded: vec![],
            },
        );
        let res = engine.run(&[&it], true, &mut |_, _| {});
        assert_eq!(res[0].status, ItemStatus::NoApplicable);
    }

    #[test]
    fn dry_run_deletes_nothing() {
        let dir = test_dir("dismpp_test");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("victim.tmp");
        std::fs::write(&file, b"data").unwrap();

        let rules = RuleSet::default();
        let probe = MockProbe::default();
        let cancel = AtomicBool::new(false);
        let engine = Engine::new(&rules, &probe, &cancel);
        let it = item(
            "temp",
            None,
            Action::General {
                root: dir.to_string_lossy().to_string(),
                flags: GeneralFlags::File,
                queries: vec!["*.tmp".into()],
                excluded: vec![],
            },
        );
        let res = engine.run(&[&it], true, &mut |_, _| {});
        assert!(res[0].bytes >= 4);
        // The disk split must survive the trip to the UI.
        assert_eq!(res[0].drives.len(), 1, "{:?}", res[0].drives);
        assert_eq!(res[0].drives[0].1, res[0].bytes);
        assert!(file.exists(), "dry run must not delete");

        let res = engine.run(&[&it], false, &mut |_, _| {});
        assert!(res[0].files >= 1);
        assert!(!file.exists(), "real run must delete");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn protected_paths_survive() {
        let dir = test_dir("dismpp_prot");
        std::fs::create_dir_all(&dir).unwrap();
        let keep = dir.join("pagefile.sys");
        std::fs::write(&keep, b"x").unwrap();

        let mut rules = RuleSet::default();
        rules.protect = vec!["pagefile.sys".to_string()];
        let probe = MockProbe::default();
        let cancel = AtomicBool::new(false);
        let engine = Engine::new(&rules, &probe, &cancel);
        let it = item(
            "prot",
            None,
            Action::General {
                root: dir.to_string_lossy().to_string(),
                flags: GeneralFlags::Both,
                queries: vec![],
                excluded: vec![],
            },
        );
        let _ = engine.run(&[&it], false, &mut |_, _| {});
        assert!(keep.exists(), "protected file must survive");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
