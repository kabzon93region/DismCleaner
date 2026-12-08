//! Executors for the actions a `<Activate>` block can contain.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use crate::cond::SysProbe;
use crate::model::{Action, GeneralFlags, Notify, NotifyKind, RegOp};
use crate::paths;
use crate::wildcard;
use crate::winapi;

/// Why one delete/remove attempt failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    /// Access denied: the file needs ownership or another account.
    Denied,
    /// Locked by another process: Windows can queue it for the next reboot.
    Busy,
    /// Already gone: someone else removed it first.
    Vanished,
    /// Any other Win32 error.
    Other,
}

/// One entry that could not be removed, with the reason.
#[derive(Debug, Clone)]
pub struct Failure {
    pub path: PathBuf,
    pub kind: FailureKind,
}

/// How many failed entries are remembered for the "delete at reboot" offer.
/// A run can fail on thousands of files; the pending-rename list has its own
/// practical limits, so the first few hundred are enough to offer.
const FAILURES_KEPT: usize = 500;

#[derive(Debug, Default, Clone)]
pub struct Outcome {
    pub bytes: u64,
    pub files: u64,
    pub dirs: u64,
    pub errors: u64,
    /// Why deletions failed, grouped: no rights / file in use / already gone /
    /// anything else. Filled only for file-system actions.
    pub denied: u64,
    pub busy: u64,
    pub vanished: u64,
    pub other_err: u64,
    /// Bytes per drive letter (`'C'`, `'R'`, …); `'?'` means "no drive letter".
    /// Sorted by letter. This is what lets the UI say *where* space will come
    /// from: one rule can touch several volumes at once.
    pub drives: Vec<(char, u64)>,
    /// Entries queued for deletion at the next reboot (locked right now).
    pub deferred: u64,
    /// The rule was skipped as a whole (its condition could not be evaluated).
    /// Typed on purpose: reading the reason from a note prefix would break the
    /// row status whenever the note wording changes.
    pub skipped: bool,
    /// The size cannot be known before the operation (DISM/WinSxS cases).
    pub size_unknown: bool,
    /// Failed entries (capped), so the UI can offer "delete at reboot" after a
    /// run instead of only counting them.
    pub failures: Vec<Failure>,
    pub notes: Vec<String>,
}

/// How many times per run the program may take ownership of a protected entry.
/// Taking ownership spawns a system tool, so the number has to stay bounded.
const ACCESS_FIX_BUDGET: u32 = 400;

/// The one counter shared by [`reset_access_budget`] and the spending path.
///
/// A function-local `static` would be a separate object per function, so the
/// reset used to write into a counter nobody read. Keeping the counter at module
/// level makes the reset and [`take_budget`] use the same object.
static ACCESS_BUDGET: AtomicU32 = AtomicU32::new(ACCESS_FIX_BUDGET);

/// Start a new run: the ownership budget is per run, not per process.
pub fn reset_access_budget() {
    reset_budget(&ACCESS_BUDGET);
}

fn reset_budget(budget: &AtomicU32) {
    budget.store(ACCESS_FIX_BUDGET, Ordering::Relaxed);
}

fn take_budget() -> bool {
    spend_budget(&ACCESS_BUDGET)
}

fn spend_budget(budget: &AtomicU32) -> bool {
    let mut cur = budget.load(Ordering::Relaxed);
    loop {
        if cur == 0 {
            return false;
        }
        match budget.compare_exchange_weak(cur, cur - 1, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return true,
            Err(now) => cur = now,
        }
    }
}

/// Drive letter of a path: `C:\x` → `Some('C')`; UNC and relative paths → `None`.
pub fn drive_of(p: &Path) -> Option<char> {
    match p.components().next()? {
        std::path::Component::Prefix(prefix) => match prefix.kind() {
            std::path::Prefix::Disk(letter) | std::path::Prefix::VerbatimDisk(letter) => {
                Some((letter as char).to_ascii_uppercase())
            }
            _ => None,
        },
        _ => None,
    }
}

/// Add `bytes` to the per-drive table; `None` is collected under `'?'`.
fn add_drive(map: &mut Vec<(char, u64)>, drive: Option<char>, bytes: u64) {
    if bytes == 0 {
        return;
    }
    crate::engine::merge_drive(map, drive.unwrap_or('?'), bytes);
}

impl Outcome {
    pub fn merge(&mut self, other: Outcome) {
        self.bytes += other.bytes;
        self.files += other.files;
        self.dirs += other.dirs;
        self.errors += other.errors;
        self.denied += other.denied;
        self.busy += other.busy;
        self.vanished += other.vanished;
        self.other_err += other.other_err;
        for (drive, bytes) in other.drives {
            add_drive(&mut self.drives, Some(drive), bytes);
        }
        self.deferred += other.deferred;
        self.skipped |= other.skipped;
        self.size_unknown |= other.size_unknown;
        for failure in other.failures {
            if self.failures.len() < FAILURES_KEPT {
                self.failures.push(failure);
            }
        }
        self.notes.extend(other.notes);
    }

    /// Delete one file: retry with ownership on "access denied", queue for the
    /// next reboot when the file is locked. Returns true when the file is gone
    /// (now or after a reboot).
    fn remove_file(&mut self, path: &Path, size: u64, action: &str, policy: Policy) -> bool {
        match winapi::delete_file_code(path) {
            Ok(()) => {
                self.add_bytes_at(path, size);
                self.files += 1;
                true
            }
            Err(code) if code == 5 || code == 19 => {
                // Protected by TrustedInstaller or another account: take it and
                // try once more — only when the caller allowed that.
                if policy.access_fixes && take_budget() && winapi::take_ownership(path) {
                    if winapi::delete_file_code(path).is_ok() {
                        self.add_bytes_at(path, size);
                        self.files += 1;
                        return true;
                    }
                }
                self.fail(action, path, code);
                false
            }
            Err(code) if code == 32 || code == 33 => {
                // Open in another process: Windows can queue it for the next
                // reboot — only when the caller allowed that.
                if policy.deferred && winapi::delete_on_reboot(path) {
                    // Queued for the next restart: the file is still there, so
                    // its bytes are not freed now. Counting them made the total
                    // promise space that had not come back yet.
                    self.deferred += 1;
                    true
                } else {
                    self.fail(action, path, code);
                    false
                }
            }
            Err(code) => {
                self.fail(action, path, code);
                false
            }
        }
    }

    /// Remove one empty folder, fixing attributes and ownership first.
    fn remove_dir(&mut self, path: &Path, action: &str, policy: Policy) -> bool {
        match winapi::remove_dir_code(path) {
            Ok(()) => {
                self.dirs += 1;
                true
            }
            // ERROR_DIR_NOT_EMPTY only repeats the failures of the children.
            Err(145) => false,
            Err(code) if code == 5 || code == 19 => {
                if policy.access_fixes && take_budget() && winapi::take_ownership(path) {
                    if winapi::remove_dir_code(path).is_ok() {
                        self.dirs += 1;
                        return true;
                    }
                }
                self.fail(action, path, code);
                false
            }
            Err(code) if code == 32 || code == 33 => {
                if policy.deferred && winapi::delete_on_reboot(path) {
                    self.deferred += 1;
                    true
                } else {
                    self.fail(action, path, code);
                    false
                }
            }
            Err(code) => {
                self.fail(action, path, code);
                false
            }
        }
    }

    /// Add bytes that belong to a known path.
    pub(crate) fn add_bytes_at(&mut self, path: &Path, bytes: u64) {
        self.bytes += bytes;
        add_drive(&mut self.drives, drive_of(path), bytes);
    }

    /// Forget the measured bytes (and the per-drive table with them).
    ///
    /// An engine may measure first and then decide the result is zero — for
    /// example event logs that are all locked: the size was real, but nothing
    /// was freed. Clearing only `bytes` left the per-disk totals claiming a
    /// hundred megabytes that never came back.
    pub fn clear_bytes(&mut self) {
        self.bytes = 0;
        self.drives.clear();
    }

    /// Remember one failed delete/remove together with the Win32 reason.
    fn fail(&mut self, action: &str, path: &Path, code: u32) {
        self.errors += 1;
        let kind = match code {
            // ERROR_FILE_NOT_FOUND / ERROR_PATH_NOT_FOUND
            2 | 3 => {
                self.vanished += 1;
                FailureKind::Vanished
            }
            // ERROR_ACCESS_DENIED / ERROR_WRITE_PROTECT
            5 | 19 => {
                self.denied += 1;
                FailureKind::Denied
            }
            // ERROR_SHARING_VIOLATION / ERROR_LOCK_VIOLATION
            32 | 33 => {
                self.busy += 1;
                FailureKind::Busy
            }
            _ => {
                self.other_err += 1;
                FailureKind::Other
            }
        };
        if self.failures.len() < FAILURES_KEPT {
            self.failures.push(Failure {
                path: path.to_path_buf(),
                kind,
            });
        }
        if self.notes.len() < 2 {
            self.notes
                .push(format!("{action} {}: {}", path.display(), describe_code(code)));
        }
    }

    /// Remember a failure that has no Win32 code of its own (a merge step that
    /// refused, for example). Counted like any other failure so the run stays
    /// honest about what it did not finish.
    pub fn fail_generic(&mut self, action: &str, path: &Path, reason: &str) {
        self.errors += 1;
        self.other_err += 1;
        if self.failures.len() < FAILURES_KEPT {
            self.failures.push(Failure {
                path: path.to_path_buf(),
                kind: FailureKind::Other,
            });
        }
        if self.notes.len() < 2 {
            self.notes
                .push(format!("{action} {}: {reason}", path.display()));
        }
    }

    /// Mark the rule as skipped and keep the human-readable reason.
    fn skip(&mut self, note: String) {
        self.skipped = true;
        self.notes.push(note);
    }

    /// Maybe the caller will want to delete these at reboot.
    pub fn failed_entries(&self) -> &[Failure] {
        &self.failures
    }

    /// One journal-friendly line about the failures, when there were any.
    fn failure_note(&self) -> Option<String> {
        if self.errors == 0 {
            return None;
        }
        let mut parts = Vec::new();
        if self.busy > 0 {
            parts.push(crate::tf!("занято другими программами {0}", format!("{:}", self.busy)));
        }
        if self.denied > 0 {
            parts.push(crate::tf!("нет прав {0}", format!("{:}", self.denied)));
        }
        if self.vanished > 0 {
            parts.push(crate::tf!("уже удалено {0}", format!("{:}", self.vanished)));
        }
        if self.other_err > 0 {
            parts.push(crate::tf!("прочие причины {0}", format!("{:}", self.other_err)));
        }
        Some(crate::tf!("не удалось удалить {0} объектов: {1}", format!("{:}", self.errors), format!("{:}", parts.join(", "))))
    }

    /// Locked files are not failures any more: Windows removes them on reboot.
    fn deferred_note(&self) -> Option<String> {
        (self.deferred > 0).then(|| {
            crate::tf!("отложено до перезагрузки: {0} (файл занят другой программой)", format!("{:}", self.deferred))
        })
    }
}

/// Plain-language reason for a Win32 error code.
pub fn describe_code(code: u32) -> &'static str {
    match code {
        2 => crate::tr!("файл уже удалён"),
        3 => crate::tr!("путь уже удалён"),
        5 => crate::tr!("нет прав (нужен администратор)"),
        19 => crate::tr!("защищено от записи"),
        32 => crate::tr!("файл занят другой программой"),
        33 => crate::tr!("файл заблокирован"),
        145 => crate::tr!("папка не пуста"),
        87 => crate::tr!("неверный путь"),
        _ => crate::tr!("ошибка Windows"),
    }
}

/// What a cleanup pass is allowed to do when a file refuses to go away.
///
/// Taking ownership and changing permissions rewrites the security of the
/// machine, and "delete it at the next reboot" makes a file disappear later,
/// outside the program. Both are off by default: a normal cleanup reports the
/// refusal instead of quietly escalating.
#[derive(Debug, Clone, Copy)]
pub struct Policy {
    pub access_fixes: bool,
    pub deferred: bool,
}

impl Policy {
    /// Report only: never touch permissions, never queue anything.
    pub const REPORT_ONLY: Policy = Policy {
        access_fixes: false,
        deferred: false,
    };
}

pub struct Ctx<'a> {
    pub probe: &'a dyn SysProbe,
    pub protect: &'a [String],
    pub cancel: &'a dyn Fn() -> bool,
    /// What a refused delete may do; see [`Policy`].
    pub policy: Policy,
    /// False when the rule file cannot be trusted: actions then only describe
    /// what they would change. Enforced here, at the bottom, so a caller that
    /// forgets the check still cannot change the machine.
    pub allow_mutations: bool,
}

/// Is any component of `path` listed in the protection list?
pub fn is_protected(path: &Path, protect: &[String]) -> bool {
    if protect.is_empty() {
        return false;
    }
    // Only the leaf name matters: `*\System Volume Information\Chkdsk` must be
    // allowed even though a parent folder is on the list, and `pagefile.sys`
    // must never be deleted anywhere.
    let leaf = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let hit = protect.iter().any(|p| {
        let p = p.trim();
        p.eq_ignore_ascii_case(&leaf) || wildcard::matches_pattern(p, &leaf)
    });
    if hit {
        return true;
    }
    let full = path.to_string_lossy();
    protect.iter().any(|p| {
        let p = p.trim();
        p.contains('\\') && wildcard::matches_pattern(p, &full)
    })
}

/// Evaluate one `Excluded` entry.
///
/// Plain names are returned as-is. `?Func(...)` is evaluated; if a function is
/// unknown or fails, `Err` is returned so the caller can skip the rule instead
/// of deleting something that had to be kept.
pub fn eval_excluded(pattern: &str, root: &Path, probe: &dyn SysProbe) -> Result<String, String> {
    let pattern = paths::subst_root(pattern.trim(), root);
    let Some(rest) = pattern.strip_prefix('?') else {
        return Ok(pattern);
    };
    // `?Func(a,b)` may be followed by a literal suffix such as `)\..\`.
    let open = rest.find('(').ok_or_else(|| crate::tf!("не вызов функции: ?{0}", format!("{:}", rest)))?;
    let close = rest.rfind(')')
        .ok_or_else(|| crate::tf!("нет закрывающей скобки: ?{0}", format!("{:}", rest)))?;
    if close < open {
        return Err(crate::tf!("неверный вызов: ?{0}", format!("{:}", rest)));
    }
    let name = rest[..open].to_string();
    let args = rest[open + 1..close].to_string();
    let suffix = rest[close + 1..].to_string();
    let parts: Vec<String> = split_args(&args);

    match name.trim().to_ascii_lowercase().as_str() {
        "getfileversion" => {
            let path = parts.first().ok_or(crate::tr!("GetFileVersion: нет аргумента"))?;
            let p = probe.expand(path);
            match winapi::file_version(&p) {
                Some(v) => Ok(version_string(&v)),
                None => Err(crate::tf!("GetFileVersion: файл не найден: {0}", format!("{:}", p.display()))),
            }
        }
        "getregsz" => {
            let key = parts.first().ok_or(crate::tr!("GetRegSz: нет ключа"))?;
            let value = parts.get(1).ok_or(crate::tr!("GetRegSz: нет значения"))?;
            match winapi::reg_query(key, Some(value)) {
                Some(v) => Ok(winapi::reg_value_to_string(&v)),
                None => Err(crate::tf!("GetRegSz: значение не найдено: {0}\\{1}", format!("{:}", key), format!("{:}", value))),
            }
        }
        "getinidata" => {
            let file = parts.first().ok_or(crate::tr!("GetIniData: нет файла"))?;
            let section = parts.get(1).ok_or(crate::tr!("GetIniData: нет секции"))?;
            let key = parts.get(2).ok_or(crate::tr!("GetIniData: нет ключа"))?;
            read_ini(&probe.expand(file), section, key)
                .ok_or_else(|| crate::tf!("GetIniData: не найдено {0}/{1} в {2}", format!("{:}", section), format!("{:}", key), format!("{:}", file)))
        }
        "getlocalename" => Ok(winapi::user_locale_name()),
        other => Err(crate::tf!("неизвестная функция исключения: ?{0}()", format!("{:}", other))),
    }
    .map(|s| format!("{}{}", s.trim(), suffix))
}

/// Evaluate a `?Func(...)` expression used as a `RootPath`.
pub fn eval_root(expr: &str, probe: &dyn SysProbe) -> Result<String, String> {
    eval_excluded(expr, Path::new(""), probe)
}

fn version_string(v: &crate::model::Ver) -> String {
    // Dism++ folders are usually named after the product version only.
    let parts = v.0;
    if parts[3] != 0 {
        format!("{}.{}.{}.{}", parts[0], parts[1], parts[2], parts[3])
    } else {
        format!("{}.{}.{}", parts[0], parts[1], parts[2])
    }
}

fn split_args(s: &str) -> Vec<String> {
    // Arguments never contain escaped dots in Data.xml, so a plain split works.
    s.split(',').map(|x| x.trim().to_string()).collect()
}

fn read_ini(path: &Path, section: &str, key: &str) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut in_section = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') && line.ends_with(']') {
            in_section = line[1..line.len() - 1].eq_ignore_ascii_case(section);
            continue;
        }
        if !in_section {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            if k.trim().eq_ignore_ascii_case(key) {
                return Some(v.trim().to_string());
            }
        }
    }
    None
}

fn expand_roots(root_raw: &str, probe: &dyn SysProbe) -> Vec<PathBuf> {
    let expanded = probe.expand(root_raw);
    paths::resolve_roots(&expanded.to_string_lossy())
}

/// Resolve a possibly multi-segment relative pattern under `root`.
///
/// Two rules keep a rule inside its own folder: `..` may not climb above the
/// root, and a folder that is really a link or junction is not descended into
/// (Windows would happily follow it to another volume).
fn resolve_relative(root: &Path, pattern: &str, want_file: bool, want_dir: bool) -> Vec<PathBuf> {
    let segs: Vec<&str> = pattern
        .split(['\\', '/'])
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();
    if segs.is_empty() {
        return Vec::new();
    }
    let root = lexical_normalize(root);
    let mut current = vec![root.clone()];
    for (i, seg) in segs.iter().enumerate() {
        let last = i + 1 == segs.len();
        let mut next = Vec::new();
        for dir in &current {
            if *seg == ".." {
                // Climb only within the rule's own folder.
                if let Some(p) = dir.parent() {
                    if is_within(p, &root) {
                        next.push(p.to_path_buf());
                    }
                }
                continue;
            }
            if wildcard::has_wildcard(seg) {
                let Ok(rd) = std::fs::read_dir(dir) else { continue };
                for entry in rd.flatten() {
                    let name = entry.file_name().to_string_lossy().to_string();
                    if !wildcard::matches(seg, &name) {
                        continue;
                    }
                    let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
                    if last {
                        if (is_dir && want_dir) || (!is_dir && want_file) {
                            next.push(entry.path());
                        }
                    } else if is_dir {
                        // A junction would take the walk outside this folder.
                        if !winapi::file_info(&entry.path()).map(|i| i.is_reparse).unwrap_or(false) {
                            next.push(entry.path());
                        }
                    }
                }
            } else {
                let p = dir.join(seg);
                match winapi::file_info(&p) {
                    Some(info) => {
                        let ok = if last {
                            (info.is_dir && want_dir) || (!info.is_dir && want_file)
                        } else {
                            info.is_dir && !info.is_reparse
                        };
                        if ok {
                            next.push(p);
                        }
                    }
                    None => {}
                }
            }
        }
        current = next;
        if current.is_empty() {
            return current;
        }
    }
    current
}

/// Size and file count of a tree, without following links into other volumes.
fn tree_size(p: &Path) -> u64 {
    let mut bytes = 0;
    let mut files = 0;
    walk_tree(p, &mut bytes, &mut files);
    bytes
}

/// Both numbers in one pass: bytes alone made the estimate look implausible
/// ("56 GB in 1 500 files"), because the depth of the tree was not counted.
fn walk_tree(p: &Path, bytes: &mut u64, files: &mut u64) {
    match winapi::file_info(p) {
        Some(info) if info.is_reparse => {}
        Some(info) if info.is_dir => {
            if let Ok(rd) = std::fs::read_dir(p) {
                for entry in rd.flatten() {
                    walk_tree(&entry.path(), bytes, files);
                }
            }
        }
        Some(_) => {
            *bytes += std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
            *files += 1;
        }
        None => {}
    }
}

/// Resolve `.` and `..` by text only, without touching the disk.
///
/// Works on the string instead of walking components: on Windows the components
/// are a drive prefix, a root separator and ordinary names, and rebuilding a
/// path from them produced `C:\\a` with a doubled separator, which then never
/// matched the root of the rule.
pub fn lexical_normalize(p: &Path) -> PathBuf {
    let text = p.to_string_lossy().replace('/', "\\");
    let (prefix, rest) = split_prefix(&text);
    let rooted = rest.starts_with('\\');
    let mut parts: Vec<&str> = Vec::new();
    for seg in rest.split('\\') {
        match seg {
            "" | "." => {}
            // Never climb above the prefix (the drive or the share).
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    let mut out = prefix;
    if rooted {
        out.push('\\');
    }
    for (index, part) in parts.iter().enumerate() {
        if index > 0 {
            out.push('\\');
        }
        out.push_str(part);
    }
    if out.is_empty() {
        return PathBuf::from(".");
    }
    PathBuf::from(out)
}

/// `C:`, `\\server\share`, or nothing — the part a path cannot climb above.
fn split_prefix(text: &str) -> (String, &str) {
    if text.starts_with("\\\\") {
        let mut seen = 0usize;
        for (index, ch) in text.char_indices() {
            if ch == '\\' {
                seen += 1;
                if seen == 4 {
                    return (text[..index].to_string(), &text[index..]);
                }
            }
        }
        return (text.to_string(), "");
    }
    let bytes = text.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' {
        return (text[..2].to_string(), &text[2..]);
    }
    (String::new(), text)
}

/// Is `child` inside `root` (or the same object)?
///
/// Compared after resolving `..` by text, so `C:\Temp\a\..\..\Windows` is not
/// mistaken for something inside `C:\Temp\a`.
pub fn is_within(child: &Path, root: &Path) -> bool {
    let child = crate::paths::fold_normalise(&lexical_normalize(child).to_string_lossy());
    let root = crate::paths::fold_normalise(&lexical_normalize(root).to_string_lossy());
    if root.is_empty() || child.is_empty() {
        return false;
    }
    if child == root {
        return true;
    }
    let with_sep = if root.ends_with('\\') { root.clone() } else { format!("{root}\\") };
    child.starts_with(&with_sep)
}

/// Does the path from `root` down to `child` pass through a link or junction?
///
/// Windows follows a junction at any component, so a folder checked as "inside
/// C:\Temp" can actually be `D:\Windows`. Each folder between the two is asked
/// whether it is a reparse point.
fn crosses_reparse(root: &Path, child: &Path) -> bool {
    // Both sides are normalised first: the caller may hold the root as the rule
    // wrote it (`C:\a\..\b`), while the child came out of a directory listing.
    let root = lexical_normalize(root);
    let child = lexical_normalize(child);
    let mut current = root.clone();
    let Ok(rest) = child.strip_prefix(&root) else {
        return true;
    };
    for part in rest.components() {
        current.push(part);
        if current == child {
            // The object itself may be a link: that is handled by delete_tree,
            // which removes the link itself and never its target.
            break;
        }
        if winapi::file_info(&current).map(|i| i.is_reparse).unwrap_or(false) {
            return true;
        }
    }
    false
}

fn delete_tree(p: &Path, out: &mut Outcome, ctx: &Ctx, dry_run: bool, check_self: bool) {
    if check_self && is_protected(p, ctx.protect) {
        out.notes.push(crate::tf!("защищено: {0}", format!("{:}", p.display())));
        return;
    }
    let Some(info) = winapi::file_info(p) else {
        out.fail(crate::tr!("не удалось открыть"), p, 2);
        return;
    };
    if info.is_reparse {
        // Delete the link itself; never follow it into another volume. A link
        // is also re-checked right here: between the caller's look and this
        // call the folder may have been replaced by a junction.
        if dry_run {
            out.files += 1;
            return;
        }
        let ok = if info.is_dir {
            out.remove_dir(p, crate::tr!("не удалось удалить ссылку"), ctx.policy)
        } else {
            out.remove_file(p, 0, crate::tr!("не удалось удалить ссылку"), ctx.policy)
        };
        if ok {
            out.files += 1;
        }
        return;
    }
    if info.is_dir {
        let mut entries = std::fs::read_dir(p).ok();
        if entries.is_none() && !dry_run && ctx.policy.access_fixes && take_budget() && winapi::take_ownership(p) {
            // A folder we cannot even list: ask for ownership, then retry.
            entries = std::fs::read_dir(p).ok();
        }
        if let Some(rd) = entries {
            for entry in rd.flatten() {
                let child = entry.path();
                if is_protected(&child, ctx.protect) {
                    out.notes.push(crate::tf!("защищено: {0}", format!("{:}", child.display())));
                    continue;
                }
                delete_tree(&child, out, ctx, dry_run, true);
            }
        } else if !dry_run {
            out.fail(crate::tr!("не удалось прочитать папку"), p, 5);
        }
        if dry_run {
            out.dirs += 1;
            return;
        }
        out.remove_dir(p, crate::tr!("не удалось удалить папку"), ctx.policy);
    } else {
        let size = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
        if dry_run {
            out.add_bytes_at(p, size);
            out.files += 1;
            return;
        }
        out.remove_file(p, size, crate::tr!("не удалось удалить"), ctx.policy);
    }
}

fn run_general(
    root: &str,
    flags: GeneralFlags,
    queries: &[String],
    excluded: &[String],
    ctx: &Ctx,
    dry_run: bool,
) -> Outcome {
    let mut out = Outcome::default();

    // The root itself may be a function call, e.g. `?GetRegSz(...,TEMP)`.
    let root_raw = if root.trim_start().starts_with('?') {
        match eval_root(root, ctx.probe) {
            Ok(v) => v,
            Err(e) => {
                out.skip(crate::tf!("пропущено: {0}", format!("{:}", e)));
                return out;
            }
        }
    } else {
        root.to_string()
    };

    let roots = expand_roots(&root_raw, ctx.probe);
    if roots.is_empty() {
        return out;
    }

    for r in &roots {
        // Safety: never treat a bare drive root as "clean its contents"
        // unless a query narrows the selection.
        if queries.is_empty() && r.parent().is_none() {
            out.skip(crate::tf!("пропущено: корень диска без маски ({0})", format!("{:}", r.display())));
            continue;
        }
        if (ctx.cancel)() {
            out.notes.push(crate::tr!("отменено").into());
            return out;
        }
        // Resolve exclusions for this root; unknown function => skip the root.
        let mut ex: Vec<String> = Vec::new();
        let mut failed = None;
        for pat in excluded {
            match eval_excluded(pat, r, ctx.probe) {
                Ok(s) => ex.push(s),
                Err(e) => {
                    failed = Some(e);
                    break;
                }
            }
        }
        if let Some(e) = failed {
            out.skip(crate::tf!("пропущено: {0}", format!("{:}", e)));
            continue;
        }

        let mut targets: Vec<PathBuf> = Vec::new();
        if queries.is_empty() {
            // Clean the contents, keep the folder itself.
            if let Ok(rd) = std::fs::read_dir(r) {
                for entry in rd.flatten() {
                    let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
                    if (is_dir && !flags.matches_dir()) || (!is_dir && !flags.matches_file()) {
                        continue;
                    }
                    let name = entry.file_name().to_string_lossy().to_string();
                    if ex.iter().any(|p| wildcard::matches_pattern(p, &name)) {
                        continue;
                    }
                    targets.push(entry.path());
                }
            }
        } else {
            for q in queries {
                let found = resolve_relative(r, q, flags.matches_file(), flags.matches_dir());
                for p in found {
                    let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    if ex.iter().any(|pat| wildcard::matches_pattern(pat, &name)) {
                        continue;
                    }
                    targets.push(p);
                }
            }
        }

        for t in targets {
            let explicit = !queries.is_empty();
            // A protected entry is skipped, with one exception: a directory that
            // the rule names explicitly (the recycle bin is the usual case) may
            // be cleaned inside, because the rule points at it on purpose. A
            // protected *file* is never deleted this way.
            if is_protected(&t, ctx.protect) {
                let is_dir = winapi::file_info(&t).map(|i| i.is_dir).unwrap_or(false);
                if !(explicit && is_dir) {
                    out.notes.push(crate::tf!("защищено: {0}", format!("{:}", t.display())));
                    continue;
                }
            }
            // The boundary of a rule is its own root. A query with `..`, a
            // wildcard that walked into a junction or a folder replaced by a
            // link must not turn one rule into "delete anywhere".
            if !is_within(&t, r) {
                out.notes.push(crate::tf!("вне области правила, пропущено: {0}", format!("{:}", t.display())));
                continue;
            }
            if crosses_reparse(r, &t) {
                out.notes.push(crate::tf!("путь проходит через ссылку, пропущено: {0}", format!("{:}", t.display())));
                continue;
            }
            let info = winapi::file_info(&t);
            match info {
                Some(i) if i.is_dir => {
                    if dry_run {
                        let (mut bytes, mut files) = (0u64, 0u64);
                        walk_tree(&t, &mut bytes, &mut files);
                        out.add_bytes_at(&t, bytes);
                        out.files += files;
                        out.dirs += 1;
                    } else {
                        delete_tree(&t, &mut out, ctx, false, !explicit);
                    }
                }
                Some(_) => {
                    let size = std::fs::metadata(&t).map(|m| m.len()).unwrap_or(0);
                    if dry_run {
                        out.add_bytes_at(&t, size);
                        out.files += 1;
                    } else {
                        out.remove_file(&t, size, crate::tr!("не удалось удалить"), ctx.policy);
                    }
                }
                None => {}
            }
        }
    }
    if let Some(note) = out.failure_note() {
        out.notes.push(note);
    }
    if let Some(note) = out.deferred_note() {
        out.notes.push(note);
    }
    out
}

fn run_registry(action: &Action, dry_run: bool) -> Outcome {
    let mut out = Outcome::default();
    if dry_run {
        return out;
    }
    let result = match action {
        Action::RegWrite {
            key,
            ty,
            value,
            data,
            op,
            default,
            wow64,
        } => {
            let ty_code = ty
                .as_deref()
                .and_then(winapi::reg_type_code)
                .unwrap_or(winapi::REG_SZ);
            let encoded = winapi::encode_reg_data(ty_code, data.as_deref().unwrap_or(""));
            let default_encoded = default
                .as_deref()
                .map(|d| winapi::encode_reg_data(winapi::REG_DWORD, d));
            winapi::reg_write(
                key,
                value.as_deref(),
                ty_code,
                &encoded,
                *op,
                default_encoded.as_deref(),
                *wow64,
            )
        }
        Action::RegDelete { key, value, wow64 } => match value {
            Some(v) => winapi::reg_delete_value(key, v, *wow64),
            None => winapi::reg_delete_tree(key, *wow64),
        },
        Action::RegMove {
            key,
            new_key,
            value,
            new_value,
            wow64,
        } => winapi::reg_move(key, new_key, value.as_deref(), new_value.as_deref(), *wow64),
        _ => Ok(()),
    };
    if let Err(code) = result {
        out.errors += 1;
        out.notes.push(crate::tf!("реестр: ошибка 0x{0}", format!("{:08X}", code)));
    }
    out
}

/// Commands a rule file may ask for, as a fixed program with fixed arguments.
///
/// `Data.xml` is data, and an elevated process must not turn data into a shell.
/// A `<ExplorerNotify Type="Cmd">` therefore only runs when the whole command
/// line is one of these known entries; everything else is reported and skipped.
pub fn fixed_command(text: &str) -> Option<(&'static str, Vec<&'static str>)> {
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match normalized.to_lowercase().as_str() {
        "powercfg -hibernate on" => Some(("powercfg.exe", vec!["-hibernate", "on"])),
        "powercfg -hibernate off" => Some(("powercfg.exe", vec!["-hibernate", "off"])),
        "netsh wfp set options netevents=off" => {
            Some(("netsh.exe", vec!["wfp", "set", "options", "netevents=off"]))
        }
        "netsh wfp set options netevents=on" => {
            Some(("netsh.exe", vec!["wfp", "set", "options", "netevents=on"]))
        }
        _ => None,
    }
}

fn run_notify(n: &Notify, dry_run: bool) -> Outcome {
    let mut out = Outcome::default();
    if dry_run {
        return out;
    }
    match n.kind {
        NotifyKind::AssocChanged => winapi::sh_change_notify_assoc(),
        NotifyKind::Cmd => {
            let Some(cmd) = n.cmd.as_deref() else {
                out.errors += 1;
                out.notes.push(crate::tr!("команда не указана").to_string());
                return out;
            };
            let Some((program, args)) = fixed_command(cmd) else {
                out.errors += 1;
                out.notes.push(crate::tf!("команда не входит в список разрешённых и не выполнена: {0}", format!("{:}", cmd)));
                return out;
            };
            // A bare name would come from PATH, where anything can shadow a
            // system tool; always start the real file from the Windows folder.
            let exe = winapi::system32_exe(program);
            let (code, text, timed_out) = winapi::run_and_capture(&exe, &args, 120);
            if timed_out {
                out.errors += 1;
                out.notes.push(crate::tf!("{0}: не ответил за 2 минуты", format!("{:}", program)));
            } else if code != Some(0) {
                out.errors += 1;
                out.notes.push(crate::tf!("{0}: код {1} ({2})", format!("{:}", program), format!("{:}", code.map(|c| format!("0x{:08X}", c as u32))
                        .unwrap_or_else(|| crate::tr!("нет").to_string())), format!("{:}", text.trim().lines().last().unwrap_or(crate::tr!("без вывода")))));
            }
        }
        NotifyKind::Custom => {
            let msg = n.msg.unwrap_or(0x1A);
            winapi::send_setting_change(
                msg,
                n.wparam.unwrap_or(0) as usize,
                n.lparam.unwrap_or(0),
                n.explorer_only,
            );
        }
    }
    out
}

/// One-line description of an action for the log.
///
/// The user sees only the result of a whole setting, so when a setting does not
/// take effect the log has to name the exact registry value, service or command
/// that was attempted. Values are shown as they are written; they are settings,
/// not secrets.
pub fn describe(action: &Action) -> String {
    match action {
        Action::General { root, .. } => crate::tf!("очистка {0}", format!("{:}", root)),
        Action::RegWrite {
            key,
            ty,
            value,
            data,
            op,
            default,
            wow64,
        } => {
            let target = match value {
                Some(value) => format!("{key}\\{value}"),
                None => key.clone(),
            };
            let operation = match op {
                RegOp::Set => "=",
                RegOp::Or => "|=",
                RegOp::And => "&=",
                RegOp::Xor => "^=",
            };
            let mut text = crate::tf!(
                "реестр {0} {1} {2}",
                format!("{:}", target),
                format!("{:}", operation),
                format!("{:}", data.as_deref().unwrap_or(""))
            );
            if let Some(ty) = ty {
                text.push_str(&format!(" ({ty})"));
            }
            if let Some(default) = default {
                text.push_str(&crate::tf!(", профиль по умолчанию: {0}", format!("{:}", default)));
            }
            if *wow64 {
                text.push_str(&crate::tr!(", 32-битный вид реестра"));
            }
            text
        }
        Action::RegDelete { key, value, wow64 } => {
            let target = match value {
                Some(value) => format!("{key}\\{value}"),
                None => crate::tf!("ветку {0}", format!("{:}", key)),
            };
            let mut text = crate::tf!("реестр: удалить {0}", format!("{:}", target));
            if *wow64 {
                text.push_str(&crate::tr!(", 32-битный вид реестра"));
            }
            text
        }
        Action::RegMove {
            key,
            new_key,
            value,
            new_value,
            wow64,
        } => {
            let from = match value {
                Some(value) => format!("{key}\\{value}"),
                None => key.clone(),
            };
            let to = match new_value {
                Some(value) => format!("{new_key}\\{value}"),
                None => new_key.clone(),
            };
            let mut text = crate::tf!("реестр: перенести {0} в {1}", format!("{:}", from), format!("{:}", to));
            if *wow64 {
                text.push_str(&crate::tr!(", 32-битный вид реестра"));
            }
            text
        }
        Action::Notify(notify) => match (&notify.kind, &notify.cmd) {
            (NotifyKind::Cmd, Some(cmd)) => crate::tf!("команда {0}", format!("{:}", cmd)),
            (NotifyKind::AssocChanged, _) => crate::tr!("уведомление Explorer: настройки по умолчанию").to_string(),
            (NotifyKind::Custom, _) => crate::tf!(
                "уведомление Explorer: сообщение {0}",
                format!("{:#X}", notify.msg.unwrap_or(0x1A))
            ),
            (NotifyKind::Cmd, None) => crate::tr!("команда не указана").to_string(),
        },
        Action::SetServiceStart { name, ty } => crate::tf!(
            "служба {0}: тип запуска {1}",
            format!("{:}", name),
            format!("{:}", ty)
        ),
        Action::Custom { proc_name, flags } => match flags {
            Some(flags) => crate::tf!(
                "нативный движок {0} ({1})",
                format!("{:}", proc_name),
                format!("{:}", flags)
            ),
            None => crate::tf!("нативный движок {0}", format!("{:}", proc_name)),
        },
        Action::Unsupported { tag } => crate::tf!("неподдерживаемое действие {0}", format!("{:}", tag)),
    }
}

/// Execute (or estimate) a single action.
///
/// With `ctx.allow_mutations == false` nothing is changed even when the caller
/// asked for a real run: the action only reports what it would have done.
pub fn run(action: &Action, ctx: &Ctx, dry_run: bool) -> Outcome {
    let dry_run = dry_run || !ctx.allow_mutations;
    match action {
        Action::General {
            root,
            flags,
            queries,
            excluded,
        } => run_general(root, *flags, queries, excluded, ctx, dry_run),
        Action::RegWrite { .. } | Action::RegDelete { .. } | Action::RegMove { .. } => {
            run_registry(action, dry_run)
        }
        Action::Notify(n) => run_notify(n, dry_run),
        Action::SetServiceStart { name, ty } => {
            let mut out = Outcome::default();
            if !dry_run && !winapi::set_service_start(name, *ty) {
                out.errors += 1;
                out.notes.push(crate::tf!("служба {0}: не удалось изменить тип запуска", format!("{:}", name)));
            }
            out
        }
        Action::Custom { proc_name, flags } => match crate::engines::run(
            proc_name,
            flags.as_deref(),
            ctx,
            dry_run,
        ) {
            Some(out) => out,
            None => {
                let mut out = Outcome::default();
                out.notes
                    .push(crate::tf!("нативный движок не реализован: {0}", format!("{:}", proc_name)));
                out
            }
        },
        Action::Unsupported { tag } => {
            let mut out = Outcome::default();
            out.notes.push(crate::tf!("действие не поддерживается: {0}", format!("{:}", tag)));
            out
        }
    }
}

/// Public measurement helper for the native engines: total size of a tree.
pub fn measure_tree(p: &Path) -> u64 {
    tree_size(p)
}

/// Size and file count of a tree, so a rule can report both numbers.
pub fn measure_tree_counts(p: &Path) -> (u64, u64) {
    let mut bytes = 0;
    let mut files = 0;
    walk_tree(p, &mut bytes, &mut files);
    (bytes, files)
}

/// Delete a single entry (file, directory tree or link) honouring protection.
pub fn delete_entry(p: &Path, ctx: &Ctx, dry_run: bool) -> Outcome {
    let mut out = Outcome::default();
    let Some(info) = winapi::file_info(p) else {
        return out;
    };
    if info.is_dir {
        if dry_run {
            let (mut bytes, mut files) = (0u64, 0u64);
            walk_tree(p, &mut bytes, &mut files);
            out.add_bytes_at(p, bytes);
            out.files += files;
            out.dirs += 1;
        } else {
            delete_tree(p, &mut out, ctx, false, true);
        }
    } else {
        let size = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
        if is_protected(p, ctx.protect) {
            out.notes.push(crate::tf!("защищено: {0}", format!("{:}", p.display())));
            return out;
        }
        if dry_run {
            out.add_bytes_at(p, size);
            out.files += 1;
        } else {
            out.remove_file(p, size, crate::tr!("не удалось удалить"), ctx.policy);
        }
    }
    out
}

/// Measure / clear the *contents* of several directories.
pub fn dirs_outcome(dirs: &[std::path::PathBuf], ctx: &Ctx, dry_run: bool) -> Outcome {
    let mut out = Outcome::default();
    for dir in dirs {
        let Ok(rd) = std::fs::read_dir(dir) else { continue };
        for entry in rd.flatten() {
            let child = entry.path();
            if is_protected(&child, ctx.protect) {
                out.notes.push(crate::tf!("защищено: {0}", format!("{:}", child.display())));
                continue;
            }
            out.merge(delete_entry(&child, ctx, dry_run));
        }
    }
    if let Some(note) = out.failure_note() {
        out.notes.push(note);
    }
    if let Some(note) = out.deferred_note() {
        out.notes.push(note);
    }
    out
}

/// Convenience wrapper used by the engine to merge outcomes.
pub fn merge(a: &mut Outcome, b: Outcome) {
    a.merge(b);
}

/// True when the action's registry key would actually be touched.
pub fn reg_op_of(a: &Action) -> Option<RegOp> {
    match a {
        Action::RegWrite { op, .. } => Some(*op),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describe_names_the_exact_target() {
        let write = Action::RegWrite {
            key: "HKEY_CURRENT_USER\\Software\\Test".to_string(),
            ty: Some("REG_DWORD".to_string()),
            value: Some("Flag".to_string()),
            data: Some("1".to_string()),
            op: RegOp::Set,
            default: None,
            wow64: false,
        };
        let text = describe(&write);
        assert!(text.contains("HKEY_CURRENT_USER\\Software\\Test\\Flag"), "{text}");
        assert!(text.contains("= 1"), "{text}");
        assert!(text.contains("REG_DWORD"), "{text}");

        let service = Action::SetServiceStart {
            name: "DiagTrack".to_string(),
            ty: 4,
        };
        let text = describe(&service);
        assert!(text.contains("DiagTrack"), "{text}");
        assert!(text.contains('4'), "{text}");
    }

    #[test]
    fn reset_and_spend_use_one_counter() {
        let budget = AtomicU32::new(0);
        reset_budget(&budget);
        assert_eq!(budget.load(Ordering::Relaxed), ACCESS_FIX_BUDGET);
        assert!(spend_budget(&budget));
        assert_eq!(budget.load(Ordering::Relaxed), ACCESS_FIX_BUDGET - 1);
        for _ in 0..(ACCESS_FIX_BUDGET - 1) {
            assert!(spend_budget(&budget));
        }
        assert_eq!(budget.load(Ordering::Relaxed), 0);
        assert!(!spend_budget(&budget));
    }

    /// Real registry round trip through the same code path the settings use.
    /// Touches only a throwaway value under HKCU and removes it afterwards.
    /// A sandboxed (low integrity) process cannot write HKCU at all, so the test
    /// reports the limitation instead of failing.
    #[test]
    fn reg_write_roundtrip() {
        use crate::cond::MockProbe;
        if crate::winapi::integrity_level() < 0x2000 {
            eprintln!("пропуск: процесс в ограниченной среде, запись в HKCU запрещена");
            return;
        }
        let probe = MockProbe::default();
        let cancel = || false;
        let protect: Vec<String> = Vec::new();
        let ctx = Ctx {
            probe: &probe,
            protect: &protect,
            cancel: &cancel,
            allow_mutations: true,
            policy: Policy::REPORT_ONLY,
        };
        let key = "HKEY_CURRENT_USER\\SOFTWARE\\DismppSelfTest";
        let action = Action::RegWrite {
            key: key.to_string(),
            ty: Some("REG_DWORD".to_string()),
            value: Some("Flag".to_string()),
            data: Some("7".to_string()),
            op: RegOp::Set,
            default: None,
            wow64: false,
        };
        let out = run(&action, &ctx, false);
        assert_eq!(out.errors, 0, "запись не удалась: {:?}", out.notes);
        let back = crate::winapi::reg_query(key, Some("Flag"));
        let bytes = back.expect("значение не читается обратно").data;
        assert_eq!(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]), 7);
        let delete = Action::RegDelete {
            key: key.to_string(),
            value: Some("Flag".to_string()),
            wow64: false,
        };
        let out = run(&delete, &ctx, false);
        assert_eq!(out.errors, 0, "удаление не удалось: {:?}", out.notes);
    }

    #[test]
    fn protection_matches_leaf_name() {
        let protect = vec!["pagefile.sys".to_string(), "$Recycle.Bin".to_string()];
        // System files are protected wherever they are.
        assert!(is_protected(Path::new(r"C:\pagefile.sys"), &protect));
        assert!(is_protected(Path::new(r"D:\pagefile.sys"), &protect));
        // A protected folder itself is protected…
        assert!(is_protected(Path::new(r"C:\$Recycle.Bin"), &protect));
        // …but cleaning *inside* it (what the recycle-bin rule does) is allowed.
        assert!(!is_protected(Path::new(r"C:\$Recycle.Bin\S-1-5-21"), &protect));
        // A deep rule target under a protected parent is allowed.
        assert!(!is_protected(
            Path::new(r"C:\System Volume Information\Chkdsk"),
            &["System Volume Information".to_string()]
        ));
        assert!(!is_protected(Path::new(r"C:\Temp\x.tmp"), &protect));
    }

    #[test]
    fn dirs_outcome_measures_and_clears_contents() {
        let base = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join("tmp")
            .join("dirs_outcome");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("sub")).unwrap();
        std::fs::write(base.join("a.bin"), vec![0u8; 1000]).unwrap();
        std::fs::write(base.join("sub").join("b.bin"), vec![0u8; 500]).unwrap();

        let probe = crate::cond::MockProbe::default();
        let cancel = || false;
        let ctx = Ctx {
            probe: &probe,
            protect: &[],
            cancel: &cancel,
            allow_mutations: true,
            policy: Policy::REPORT_ONLY,
        };
        let measured = dirs_outcome(&[base.clone()], &ctx, true);
        assert_eq!(measured.bytes, 1500, "содержимое должно измеряться рекурсивно");
        assert_eq!(
            measured.files, 2,
            "вложенные файлы тоже должны считаться: иначе выходит «56 ГБ в 1500 файлах»"
        );
        assert!(base.join("a.bin").exists(), "измерение не удаляет");

        let cleaned = dirs_outcome(&[base.clone()], &ctx, false);
        assert_eq!(cleaned.bytes, 1500);
        assert!(!base.join("a.bin").exists());
        assert!(!base.join("sub").exists());
        assert!(base.exists(), "сам каталог должен остаться");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn dirs_outcome_respects_protection() {
        let base = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join("tmp")
            .join("dirs_protect");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(base.join("pagefile.sys"), b"x").unwrap();
        std::fs::write(base.join("junk.tmp"), b"x").unwrap();

        let protect = vec!["pagefile.sys".to_string()];
        let probe = crate::cond::MockProbe::default();
        let cancel = || false;
        let ctx = Ctx {
            probe: &probe,
            protect: &protect,
            cancel: &cancel,
            allow_mutations: true,
            policy: Policy::REPORT_ONLY,
        };
        let o = dirs_outcome(&[base.clone()], &ctx, false);
        assert!(base.join("pagefile.sys").exists(), "защищённый файл не удаляется");
        assert!(!base.join("junk.tmp").exists());
        assert_eq!(o.files, 1);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn protection_accepts_full_paths_with_separators() {
        let protect = vec![r"C:\Windows\Temp\keep.txt".to_string()];
        assert!(is_protected(Path::new(r"C:\Windows\Temp\keep.txt"), &protect));
        assert!(!is_protected(Path::new(r"C:\Windows\Temp\other.txt"), &protect));
    }

    #[test]
    fn exclusion_without_function_stays_literal() {
        let probe = crate::cond::MockProbe::default();
        assert_eq!(
            eval_excluded("Temp", Path::new(r"C:\X"), &probe).unwrap(),
            "Temp"
        );
    }

    #[test]
    fn unknown_function_is_an_error() {
        let probe = crate::cond::MockProbe::default();
        assert!(eval_excluded("?NoSuchFn(1)", Path::new(r"C:\X"), &probe).is_err());
    }

    #[test]
    fn locale_function_returns_something() {
        let probe = crate::cond::MockProbe::default();
        let v = eval_excluded("?GetLocaleName().zip", Path::new(r"C:\X"), &probe);
        assert!(v.is_ok(), "GetLocaleName must work on Windows");
    }

    #[test]
    fn missing_file_version_is_an_error_not_silent() {
        let probe = crate::cond::MockProbe::default();
        let r = eval_excluded("?GetFileVersion(C:\\nope.exe)", Path::new(r"C:\X"), &probe);
        assert!(r.is_err());
    }

    #[test]
    fn failures_are_grouped_by_reason() {
        let mut out = Outcome::default();
        out.fail("не удалось удалить", Path::new(r"C:\Temp\busy.log"), 32);
        out.fail("не удалось удалить", Path::new(r"C:\Temp\busy2.log"), 33);
        out.fail("не удалось удалить", Path::new(r"C:\Windows\x.sys"), 5);
        out.fail("не удалось удалить", Path::new(r"C:\Temp\gone.tmp"), 2);
        assert_eq!(out.errors, 4);
        assert_eq!(out.busy, 2);
        assert_eq!(out.denied, 1);
        assert_eq!(out.vanished, 1);
        let note = out.failure_note().expect("итог по ошибкам");
        assert!(note.contains("занято другими программами 2"), "{note}");
        assert!(note.contains("нет прав 1"), "{note}");
        // Only the first two examples are kept, the rest is aggregated.
        assert!(out.notes.len() <= 2);
        // The same failures are kept as typed entries, so the UI can offer
        // "delete at reboot" without guessing from the notes.
        let kinds: Vec<FailureKind> = out.failed_entries().iter().map(|f| f.kind).collect();
        assert_eq!(
            kinds,
            vec![
                FailureKind::Busy,
                FailureKind::Busy,
                FailureKind::Denied,
                FailureKind::Vanished
            ]
        );
    }

    #[test]
    fn skip_flag_does_not_depend_on_note_wording() {
        let mut out = Outcome::default();
        out.skip("совсем другая формулировка".into());
        assert!(out.skipped);
        // A failure without a Win32 code is still counted and remembered.
        out.fail_generic("объединение", Path::new(r"C:\WinSxS\dup.bin"), "отказ");
        assert_eq!(out.errors, 1);
        assert_eq!(out.failed_entries().len(), 1);
        assert_eq!(out.failed_entries()[0].kind, FailureKind::Other);
    }

    #[test]
    fn win32_codes_have_plain_reasons() {
        assert!(describe_code(5).contains("нет прав"));
        assert!(describe_code(32).contains("занят"));
        assert!(describe_code(2).contains("удалён"));
    }

    #[test]
    fn drive_letter_is_read_from_the_path() {
        assert_eq!(drive_of(Path::new(r"C:\Windows\Temp")), Some('C'));
        assert_eq!(drive_of(Path::new(r"r:\Temp\a.bin")), Some('R'));
        assert_eq!(drive_of(Path::new(r"\\server\share\x")), None);
        assert_eq!(drive_of(Path::new(r"relative\x")), None);
    }

    /// A rule that touches two volumes must report both, not just the total.
    #[test]
    fn bytes_are_tracked_per_drive() {
        let base = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join("tmp")
            .join("per_drive");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("one")).unwrap();
        std::fs::write(base.join("one").join("a.bin"), vec![0u8; 1000]).unwrap();
        std::fs::write(base.join("one").join("b.bin"), vec![0u8; 24]).unwrap();

        let probe = crate::cond::MockProbe::default();
        let cancel = || false;
        let ctx = Ctx {
            probe: &probe,
            protect: &[],
            cancel: &cancel,
            allow_mutations: true,
            policy: Policy::REPORT_ONLY,
        };
        let measured = dirs_outcome(&[base.join("one")], &ctx, true);
        assert_eq!(measured.bytes, 1024);
        assert_eq!(measured.drives.len(), 1, "{:?}", measured.drives);
        let (drive, bytes) = measured.drives[0];
        assert_eq!(bytes, 1024);
        assert_eq!(Some(drive), drive_of(&base));

        let mut merged = Outcome::default();
        merged.merge(measured);
        merged.merge({
            let mut other = Outcome::default();
            other.add_bytes_at(Path::new(r"C:\Temp\x"), 2048);
            other
        });
        assert_eq!(merged.bytes, 3072);
        assert_eq!(merged.drives.len(), 2, "{:?}", merged.drives);
        let text = crate::drives_text(&merged.drives);
        assert!(text.contains("C: 2.0 КБ"), "{text}");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A file held open without sharing rights must not become a plain error:
    /// it is either queued for the next reboot (normal case) or reported as
    /// "занято" when the reboot queue is not writable (sandboxed run).
    #[test]
    fn locked_file_goes_to_reboot_or_busy() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join("tmp")
            .join("locked");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("busy.tmp");
        std::fs::write(&path, b"x").unwrap();
        let handle = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();

        let probe = crate::cond::MockProbe::default();
        let cancel = || false;
        let ctx = Ctx {
            probe: &probe,
            protect: &[],
            cancel: &cancel,
            allow_mutations: true,
            policy: Policy::REPORT_ONLY,
        };
        let o = dirs_outcome(&[dir.clone()], &ctx, false);
        if o.deferred > 0 {
            assert_eq!(o.errors, 0, "отложенное удаление — не ошибка: {:?}", o.notes);
            assert!(
                o.notes.iter().any(|n| n.contains("отложено до перезагрузки")),
                "нет пояснения про перезагрузку: {:?}",
                o.notes
            );
        } else {
            // No rights to the reboot queue: the honest answer is "занят".
            assert_eq!(o.busy, 1, "{:?}", o.notes);
        }

        drop(handle);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Files under TrustedInstaller-style protection are unlocked by taking
    /// ownership, not by giving up. Needs an elevated process.
    #[test]
    fn protected_file_is_removed_after_taking_ownership() {
        if crate::winapi::integrity_level() < 0x2000 {
            eprintln!("пропуск: нужны права администратора");
            return;
        }
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join("tmp")
            .join("protected");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("denied.tmp");
        std::fs::write(&path, b"payload").unwrap();
        // Deny delete to Administrators: the first attempt must fail.
        let denied = crate::winapi::run_capture(
            "icacls.exe",
            &[
                path.to_string_lossy().to_string(),
                "/deny".to_string(),
                "*S-1-5-32-544:(D)".to_string(),
            ],
        )
        .map(|(code, _)| code == 0)
        .unwrap_or(false);
        if !denied {
            eprintln!("пропуск: не удалось поставить запрет через icacls");
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        // The deny must actually block a plain delete, otherwise there is nothing
        // to fall back from. On a folder that grants "delete child" to
        // administrators (some drives do) the file can be removed through the
        // parent despite its own deny; that is the environment, not the code.
        if crate::winapi::delete_file_code(&path).is_ok() {
            eprintln!(
                "пропуск: родительская папка разрешает удаление в обход запрета на файле"
            );
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }

        let probe = crate::cond::MockProbe::default();
        let cancel = || false;
        let ctx = Ctx {
            probe: &probe,
            protect: &[],
            cancel: &cancel,
            allow_mutations: true,
            policy: Policy::REPORT_ONLY,
        };
        let o = dirs_outcome(&[dir.clone()], &ctx, false);
        assert!(
            !path.exists(),
            "файл должен удалиться после смены владельца: {:?}",
            o.notes
        );
        assert_eq!(o.errors, 0, "{:?}", o.notes);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ------------------------------------------------ границы области очистки

    fn test_root(name: &str) -> std::path::PathBuf {
        let base = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join("tmp")
            .join("bounds");
        let dir = base.join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn lexical_normalize_resolves_dots_without_the_disk() {
        assert_eq!(
            lexical_normalize(Path::new(r"C:\Temp\a\..\b")).to_string_lossy(),
            r"C:\Temp\b"
        );
        assert_eq!(
            lexical_normalize(Path::new("C:/Temp/./a/")).to_string_lossy(),
            r"C:\Temp\a"
        );
        // Climbing above the drive is refused, not rewritten to something else.
        assert_eq!(
            lexical_normalize(Path::new(r"C:\..\..\Windows")).to_string_lossy(),
            r"C:\Windows"
        );
        assert_eq!(
            lexical_normalize(Path::new(r"\\server\share\a\..\b")).to_string_lossy(),
            r"\\server\share\b"
        );
    }

    #[test]
    fn is_within_rejects_escape_and_siblings() {
        let root = Path::new(r"C:\Temp\cleanup");
        assert!(is_within(Path::new(r"C:\Temp\cleanup\a\b"), root));
        assert!(is_within(Path::new(r"C:\Temp\cleanup"), root));
        assert!(is_within(Path::new(r"C:\Temp\cleanup\..\cleanup\a"), root));
        // `..` must be applied before the comparison, not ignored.
        assert!(!is_within(Path::new(r"C:\Temp\cleanup\..\..\Windows"), root));
        assert!(!is_within(Path::new(r"C:\Temp\cleanup2\a"), root));
        assert!(!is_within(Path::new(r"C:\Windows\System32"), root));
    }

    #[test]
    fn parent_climb_in_a_query_stays_inside_the_rule() {
        let root = test_root("climb");
        std::fs::create_dir_all(root.join("inner")).unwrap();
        std::fs::write(root.join("victim.tmp"), b"x").unwrap();
        let outer = root.parent().unwrap().join("outside.tmp");
        std::fs::write(&outer, b"x").unwrap();

        // `..\outside.tmp` would leave the rule's folder.
        let found = resolve_relative(&root, r"..\outside.tmp", true, false);
        assert!(found.is_empty(), "выход за папку правила: {found:?}");

        let inside = resolve_relative(&root, r"inner\..\victim.tmp", true, false);
        assert_eq!(inside.len(), 1, "{inside:?}");
        // `resolve_relative` works on a cleaned-up root, so compare cleaned paths.
        assert_eq!(inside[0], lexical_normalize(&root.join("victim.tmp")));

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_file(&outer);
    }

    #[test]
    fn a_junction_inside_the_folder_is_not_entered() {
        let root = test_root("junction");
        let elsewhere = test_root("junction-target");
        std::fs::write(elsewhere.join("keep.me"), b"x").unwrap();
        let link = root.join("link");
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&elsewhere)
            .output();
        let created = made.map(|o| o.status.success()).unwrap_or(false) && link.exists();
        if !created {
            // Creating junctions is allowed for normal users on NTFS; if this
            // volume is not NTFS, the check cannot be exercised here.
            eprintln!("пропуск: не удалось создать junction");
            let _ = std::fs::remove_dir_all(&root);
            let _ = std::fs::remove_dir_all(&elsewhere);
            return;
        }

        // A rule rooted at `root` with a wildcard must not walk into the link.
        let found = resolve_relative(&root, r"link\*", true, false);
        assert!(found.is_empty(), "пролезли через junction: {found:?}");
        assert!(crosses_reparse(&root, &link.join("keep.me")));

        let _ = std::fs::remove_dir(&link);
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&elsewhere);
    }

    #[test]
    fn report_only_policy_never_queues_a_file_for_reboot() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = test_root("policy");
        let path = dir.join("busy.bin");
        std::fs::write(&path, b"data").unwrap();
        let _hold = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();

        let probe = crate::cond::MockProbe::default();
        let cancel = || false;
        let ctx = Ctx {
            probe: &probe,
            protect: &[],
            cancel: &cancel,
            allow_mutations: true,
            policy: Policy::REPORT_ONLY,
        };
        let o = dirs_outcome(&[dir.clone()], &ctx, false);
        assert_eq!(o.deferred, 0, "без разрешения ничего не планируется: {:?}", o.notes);
        assert!(path.exists(), "файл остался занят");

        let _ = std::fs::remove_dir_all(&dir);
    }
}