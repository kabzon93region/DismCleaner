//! Installed Windows updates ("Обновления").
//!
//! Two sources, for the same reason as with AppX: DISM may be unusable while the
//! registry still knows everything. The CBS component store keeps every package
//! in `Component Based Servicing\Packages`, including the KB number, the state
//! and the install time.
//!
//! Installation and removal go through `dism.exe`, not through `DismApi.dll`: the
//! API needs a healthy servicing stack to open a session, while the command line
//! tool keeps working on machines where `DismOpenSession` fails (this one
//! included). The original Dism++ only calls the API and therefore shows nothing
//! at all on such a machine.

use std::path::{Path, PathBuf};

use crate::dism;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// `dism /online /get-packages` — the same data the original asks the API for.
    DismCli,
    /// `DismGetPackages` — official, needs a working servicing stack.
    DismApi,
    /// `Component Based Servicing\Packages` in the registry.
    CbsRegistry,
    /// `dism.exe` plus registry-only packages it does not report separately.
    DismAndRegistry,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Source::DismCli => "dism.exe",
            Source::DismApi => "DISM API",
            Source::CbsRegistry => crate::tr!("реестр CBS"),
            Source::DismAndRegistry => crate::tr!("dism.exe + реестр CBS"),
        }
    }
}

/// One installed package.
#[derive(Debug, Clone)]
pub struct UpdatePackage {
    pub name: String,
    /// `KB1234567` when the package name contains one.
    pub kb: Option<String>,
    pub state: String,
    /// Formatted install time, `YYYY-MM-DD HH:MM`, when known.
    pub installed: Option<String>,
    pub client: Option<String>,
}

impl UpdatePackage {
    pub fn display_name(&self) -> String {
        match &self.kb {
            Some(kb) => format!("{kb}  ({})", short_name(&self.name)),
            None => short_name(&self.name),
        }
    }
}

fn short_name(name: &str) -> String {
    // `Package_for_KB5011048~31bf3856ad364e35~amd64~~10.0.9195.7`
    name.split('~').next().unwrap_or(name).to_string()
}

/// Extract the KB number from a package name.
pub fn kb_from_name(name: &str) -> Option<String> {
    let upper = name.to_ascii_uppercase();
    let pos = upper.find("KB")?;
    let rest = &name[pos + 2..];
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.len() >= 6 {
        Some(format!("KB{digits}"))
    } else {
        None
    }
}

/// CBS `CurrentState` → words.
///
/// The values are a bit field; `0x70` is what an installed package reports.
pub fn state_label(raw: u32) -> String {
    match raw {
        0x70 => crate::tr!("установлено").to_string(),
        0x40 => crate::tr!("установлено частично").to_string(),
        0x50 => crate::tr!("подготовлено").to_string(),
        0x60 => crate::tr!("удалено").to_string(),
        0x20 => crate::tr!("ожидает установки").to_string(),
        0x30 => crate::tr!("ожидает удаления").to_string(),
        0 => crate::tr!("неизвестно").to_string(),
        other => crate::tf!("состояние 0x{0}", format!("{:X}", other)),
    }
}

/// Windows FILETIME → `YYYY-MM-DD HH:MM` (UTC).
pub fn format_filetime(ft: u64) -> Option<String> {
    if ft < 116_444_736_000_000_000 {
        return None;
    }
    let secs = (ft - 116_444_736_000_000_000) / 10_000_000;
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (y, m, d) = civil_from_days(days);
    if !(1600..=9999).contains(&y) {
        return None;
    }
    Some(format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}",
        rem / 3600,
        (rem % 3600) / 60
    ))
}

/// Howard Hinnant's `civil_from_days`.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

const CBS_ROOT: &str =
    r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Component Based Servicing\Packages";

/// Read installed packages from the CBS registry.
pub fn list_from_registry() -> Vec<UpdatePackage> {
    let mut out = Vec::new();
    for sub in crate::winapi::reg_subkeys(CBS_ROOT) {
        // Only update packages carry a KB number; others are components.
        let Some(kb) = kb_from_name(&sub) else {
            continue;
        };
        let key = format!("{CBS_ROOT}\\{sub}");
        let raw_state = crate::winapi::reg_dword(&key, "CurrentState").unwrap_or(0);
        // Skip packages that are not installed: staged/removed noise.
        if raw_state != 0x70 && raw_state != 0x40 {
            continue;
        }
        let high = crate::winapi::reg_dword(&key, "InstallTimeHigh").unwrap_or(0) as u64;
        let low = crate::winapi::reg_dword(&key, "InstallTimeLow").unwrap_or(0) as u64;
        let installed = format_filetime((high << 32) | low);
        out.push(UpdatePackage {
            name: sub.clone(),
            kb: Some(kb),
            state: state_label(raw_state),
            installed,
            client: crate::winapi::reg_string(&key, "InstallClient"),
        });
    }
    out.sort_by(|a, b| {
        a.kb
            .as_deref()
            .unwrap_or("")
            .cmp(b.kb.as_deref().unwrap_or(""))
    });
    out.dedup_by(|a, b| a.kb == b.kb && a.name == b.name);
    out
}

/// List installed updates, preferring `dism.exe`, then the API, then the registry.
pub fn list() -> Result<(Vec<UpdatePackage>, Source), String> {
    // `dism.exe` reports the same packages the API would, including the install
    // time and the state, and it works on machines where the API cannot open a
    // session (see docs/22-features.md).
    let cli_error;
    match crate::dism_cli::packages() {
        Ok(packages) => {
            let mut items: Vec<UpdatePackage> = packages
                .into_iter()
                .filter(|p| kb_from_name(&p.identity).is_some())
                .map(|p| UpdatePackage {
                    kb: kb_from_name(&p.identity),
                    state: p.state,
                    installed: if p.installed.is_empty() {
                        None
                    } else {
                        Some(p.installed)
                    },
                    client: if p.release.is_empty() {
                        None
                    } else {
                        Some(p.release)
                    },
                    name: p.identity,
                })
                .collect();
            if !items.is_empty() {
                // DISM does not list every package CBS knows (servicing stack and
                // Windows Update agent parts stay hidden), but a user looking for
                // an update wants to see those too. Add the missing KBs and say
                // where they came from.
                let mut merged = 0usize;
                for extra in list_from_registry() {
                    let known = items.iter().any(|i| i.kb == extra.kb);
                    if !known {
                        items.push(extra);
                        merged += 1;
                    }
                }
                items.sort_by(|a, b| {
                    a.kb
                        .as_deref()
                        .unwrap_or("")
                        .cmp(b.kb.as_deref().unwrap_or(""))
                });
                let source = if merged > 0 {
                    Source::DismAndRegistry
                } else {
                    Source::DismCli
                };
                return Ok((items, source));
            }
            cli_error = crate::tr!("dism.exe не вернул обновлений").to_string();
        }
        Err(e) => cli_error = e,
    }

    match dism::with_session(|s| s.packages()) {
        Ok(raw) => {
            let mut items: Vec<UpdatePackage> = raw
                .into_iter()
                .map(|(name, state, ft)| UpdatePackage {
                    kb: kb_from_name(&name),
                    state: state_label(state as u32),
                    installed: format_filetime(ft as u64),
                    client: None,
                    name,
                })
                .collect();
            items.sort_by(|a, b| {
                a.kb
                    .as_deref()
                    .unwrap_or("")
                    .cmp(b.kb.as_deref().unwrap_or(""))
            });
            if items.is_empty() {
                let items = list_from_registry();
                if items.is_empty() {
                    return Err(cli_error);
                }
                return Ok((items, Source::CbsRegistry));
            }
            Ok((items, Source::DismApi))
        }
        Err(dism_error) => {
            let items = list_from_registry();
            if items.is_empty() {
                Err(format!("{cli_error}; {dism_error}"))
            } else {
                Ok((items, Source::CbsRegistry))
            }
        }
    }
}

/// One row per KB number: a single update is often split into several
/// sub-packages (`Package_10_for_KB…`, `Package_11_for_KB…`).
#[derive(Debug, Clone)]
pub struct UpdateRow {
    pub kb: String,
    pub packages: usize,
    pub installed: Option<String>,
    pub state: String,
    pub client: Option<String>,
}

/// Collapse packages into one row per KB, newest first.
pub fn group_by_kb(items: &[UpdatePackage]) -> Vec<UpdateRow> {
    let mut rows: Vec<UpdateRow> = Vec::new();
    for item in items {
        let Some(kb) = item.kb.clone() else { continue };
        match rows.iter_mut().find(|r| r.kb == kb) {
            Some(row) => {
                row.packages += 1;
                // Keep the most recent install time.
                if let Some(new) = &item.installed {
                    if row.installed.as_ref().map(|old| new > old).unwrap_or(true) {
                        row.installed = Some(new.clone());
                    }
                }
                if row.client.is_none() && item.client.is_some() {
                    row.client = item.client.clone();
                }
            }
            None => rows.push(UpdateRow {
                kb,
                packages: 1,
                installed: item.installed.clone(),
                state: item.state.clone(),
                client: item.client.clone(),
            }),
        }
    }
    rows.sort_by(|a, b| b.installed.cmp(&a.installed).then_with(|| b.kb.cmp(&a.kb)));
    rows
}

// ---------------------------------------------------------------- install / remove

/// What the user pointed the program at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallKind {
    /// A single package: `.cab`, `.mum` or `.esd`.
    Package,
    /// A `.msu` bundle — a CAB that holds one or more `.cab` packages.
    Msu,
    /// A folder with packages inside.
    Directory,
    Unknown,
}

/// Classify a path by its extension (directories win over everything else).
pub fn classify(path: &Path) -> InstallKind {
    if path.is_dir() {
        return InstallKind::Directory;
    }
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "msu" => InstallKind::Msu,
        "cab" | "mum" | "esd" => InstallKind::Package,
        _ => InstallKind::Unknown,
    }
}

/// One command the plan is going to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub program: String,
    pub args: Vec<String>,
    /// Human description, shown in the log instead of the raw arguments.
    pub note: String,
}

impl Step {
    /// Command line as the user would type it.
    pub fn text(&self) -> String {
        let mut out = String::new();
        // Quote the program only when it needs it; keep the rest readable.
        if self.program.contains(' ') {
            out.push('"');
            out.push_str(&self.program);
            out.push('"');
        } else {
            out.push_str(&self.program);
        }
        for arg in &self.args {
            out.push(' ');
            if arg.contains(' ') || arg.contains('=') {
                if arg.contains(' ') {
                    out.push('"');
                    out.push_str(arg);
                    out.push('"');
                } else {
                    // `/PackagePath:C:\...` — quote only the value.
                    match arg.split_once(':') {
                        Some((head, tail)) if tail.contains(' ') => {
                            out.push_str(head);
                            out.push_str(":\"");
                            out.push_str(tail);
                            out.push('"');
                        }
                        _ => out.push_str(arg),
                    }
                }
            } else {
                out.push_str(arg);
            }
        }
        out
    }
}

/// Progress and log lines produced while installing or removing.
#[derive(Debug, Clone)]
pub enum Event {
    /// Command that is being run (or would be run, in dry-run mode).
    Command(String),
    /// A line of program output worth showing.
    Output(String),
    /// `done` of `total` packages finished, optionally with percent inside one.
    Progress { done: usize, total: usize },
    /// Something noteworthy that is not program output.
    Note(String),
}

/// What a run achieved.
#[derive(Debug, Clone, Default)]
pub struct Summary {
    pub ok: usize,
    pub failed: usize,
    /// A reboot is required for the result to take effect (exit code 3010).
    pub reboot: bool,
    /// One line per failure, ready for the log and the UI.
    pub errors: Vec<String>,
    /// Steps that were built but not run (dry-run mode).
    pub planned: usize,
    /// The user stopped the run.
    pub cancelled: bool,
}

impl Summary {
    pub fn text(&self) -> String {
        if self.planned > 0 && self.ok == 0 && self.failed == 0 {
            return crate::tf!("план: {0} {1} — ничего не выполнено", format!("{:}", self.planned), format!("{:}", plural(self.planned, crate::tr!("команда"), crate::tr!("команды"), crate::tr!("команд"))));
        }
        if self.cancelled {
            return crate::tr!("остановлено пользователем").to_string();
        }
        let mut text = crate::tf!("успешно: {0}, ошибок: {1}", format!("{:}", self.ok), format!("{:}", self.failed));
        // One failure is worth spelling out right in the status line, so the
        // reason is visible without scrolling the log.
        if self.failed == 1 && self.errors.len() == 1 {
            text.push_str(" — ");
            text.push_str(&self.errors[0]);
        }
        if self.reboot {
            text.push_str(crate::tr!(", требуется перезагрузка"));
        }
        text
    }
}

/// Russian plural form for a number: `plural(1, "пакет", "пакета", "пакетов")`.
pub fn plural<'a>(n: usize, one: &'a str, few: &'a str, many: &'a str) -> &'a str {
    let tail = n % 100;
    if (11..=14).contains(&tail) {
        return many;
    }
    match n % 10 {
        1 => one,
        2..=4 => few,
        _ => many,
    }
}

/// Explain the exit code of `dism.exe` / `wusa.exe`.
pub fn decode_exit(code: i32) -> String {
    if code == 0 {
        return crate::tr!("успешно").to_string();
    }
    let unsigned = code as u32;
    let known = match unsigned {
        0x0000_0BC2 => Some(crate::tr!("требуется перезагрузка")),
        0x800F_0805 => Some(crate::tr!("пакет не найден в хранилище компонентов")),
        0x800F_081E => Some(crate::tr!("пакет не применим к этой системе")),
        0x800F_081F => Some(crate::tr!("не найдены исходные файлы, нужен источник компонентов")),
        0x800F_0823 => Some(crate::tr!("пакет не применим: другая версия уже установлена")),
        // CBS_E_CANNOT_UNINSTALL — permanent packages (servicing stack, .NET
        // rollups marked permanent) refuse removal; Windows owns that decision.
        0x800F_0825 => Some(crate::tr!("пакет нельзя удалить: он постоянный или нужен системе")),
        0x800F_0831 => Some(crate::tr!("пакет отсутствует в хранилище, нужен источник")),
        0x800F_0906 => Some(crate::tr!("не найдены исходные файлы, нужен источник компонентов")),
        0x800F_0922 => Some(crate::tr!("установка не удалась: сбой на этапе применения")),
        0x800F_0A12 => Some(crate::tr!("установка заблокирована: идёт другая операция обслуживания")),
        0x8007_3712 => Some(crate::tr!("хранилище компонентов повреждено")),
        0x8007_3701 => Some(crate::tr!("в хранилище нет нужных компонентов")),
        0x8007_0070 => Some(crate::tr!("недостаточно места на диске")),
        0x8007_0005 => Some(crate::tr!("доступ запрещён, нужны права администратора")),
        0x8007_0002 => Some(crate::tr!("не найден файл (проверьте путь и временную папку)")),
        0x0000_0057 => Some(crate::tr!("неверные параметры команды")),
        0x0000_0001 => Some(crate::tr!("неверный вызов")),
        // ERROR_NOT_SUPPORTED from DISM: the file is not a package at all.
        0x0000_0032 => Some(crate::tr!("файл не является пакетом обновления")),
        // 0x80240017: WUA "not applicable".
        0x8024_0017 => Some(crate::tr!("обновление не применимо к этой системе")),
        0x8024_0005 => Some(crate::tr!("обновление не найдено в Windows Update")),
        _ => None,
    };
    if let Some(text) = known {
        return format!("0x{unsigned:08X} — {text}");
    }
    if let Some(text) = crate::winapi::hresult_hint(code) {
        return format!("0x{unsigned:08X} — {text}");
    }
    format!("0x{unsigned:08X}")
}

/// `dism.exe` location.
pub fn dism_exe() -> String {
    let root = crate::winapi::windows_directory().to_string_lossy().to_string();
    format!(r"{root}\System32\dism.exe")
}

/// `wusa.exe` location (Windows Update Standalone Installer).
fn wusa_exe() -> String {
    let root = crate::winapi::windows_directory().to_string_lossy().to_string();
    format!(r"{root}\System32\wusa.exe")
}

/// `expand.exe` location — used to unpack `.msu` bundles.
fn expand_exe() -> String {
    let root = crate::winapi::windows_directory().to_string_lossy().to_string();
    format!(r"{root}\System32\expand.exe")
}

/// A writable scratch directory for unpacked `.msu` content.
///
/// Unique per call: two unpackings in one process (or two instances of the
/// program) must not share a folder, because each one deletes its own scratch
/// afterwards. A shared, predictable name also lets one run read or remove
/// another's files.
pub fn scratch_dir() -> PathBuf {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let base = if let Ok(local) = std::env::var("LOCALAPPDATA") {
        PathBuf::from(local).join("DismCleaner").join("temp")
    } else {
        std::env::temp_dir().join("DismCleaner")
    };
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    base.join(format!("msu-{}-{n}-{nanos}", std::process::id()))
}

/// `.msu` unpacking step.
pub fn expand_step(msu: &Path, into: &Path) -> Step {
    Step {
        program: expand_exe(),
        args: vec![
            msu.to_string_lossy().to_string(),
            "-F:*.cab".to_string(),
            into.to_string_lossy().to_string(),
        ],
        note: crate::tf!("распаковать {0}", format!("{:}", msu.file_name().unwrap_or_default().to_string_lossy())),
    }
}

/// `dism /Add-Package` step for one package file.
pub fn add_step(package: &Path) -> Step {
    Step {
        program: dism_exe(),
        args: vec![
            "/Online".to_string(),
            "/Add-Package".to_string(),
            format!("/PackagePath:{}", package.to_string_lossy()),
            "/English".to_string(),
        ],
        note: crate::tf!("установить {0}", format!("{:}", package.file_name().unwrap_or_default().to_string_lossy())),
    }
}

/// `dism /Remove-Package` step for one installed package name.
pub fn remove_step(package_name: &str) -> Step {
    Step {
        program: dism_exe(),
        args: vec![
            "/Online".to_string(),
            "/Remove-Package".to_string(),
            format!("/PackageName:{package_name}"),
            "/English".to_string(),
        ],
        note: crate::tf!("удалить {0}", format!("{:}", package_name)),
    }
}

/// `wusa /uninstall /kb:` step — the fallback when DISM does not know the package
/// but the KB number is known.
pub fn wusa_remove_step(kb: &str) -> Option<Step> {
    let digits: String = kb.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return None;
    }
    Some(Step {
        program: wusa_exe(),
        args: vec![
            format!("/uninstall"),
            format!("/kb:{digits}"),
            "/quiet".to_string(),
            "/norestart".to_string(),
        ],
        note: crate::tf!("удалить {0} через wusa", format!("{:}", kb)),
    })
}

/// Percent DISM prints inside its progress bar, if any.
pub fn parse_percent(line: &str) -> Option<u8> {
    let pos = line.find('%')?;
    let before = &line[..pos];
    let digits: String = before
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == ',')
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    if digits.is_empty() {
        return None;
    }
    let value: f32 = digits.replace(',', ".").parse().ok()?;
    if !(0.0..=100.0).contains(&value) {
        return None;
    }
    Some(value.round() as u8)
}

/// Sort key for package file names: `Package_2` comes before `Package_10`.
pub fn natural_key(name: &str) -> (String, u64, String) {
    let lower = name.to_ascii_lowercase();
    let digits_pos = lower.find(|c: char| c.is_ascii_digit());
    match digits_pos {
        Some(pos) => {
            let head = lower[..pos].to_string();
            let rest = &lower[pos..];
            let num: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            let tail = rest[num.len()..].to_string();
            (head, num.parse().unwrap_or(0), tail)
        }
        None => (lower, 0, String::new()),
    }
}

/// List package files in a directory, in a stable order.
pub fn packages_in(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = match std::fs::read_dir(dir) {
        Ok(entries) => entries
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && matches!(classify(p), InstallKind::Package | InstallKind::Msu)
            })
            .collect(),
        Err(_) => Vec::new(),
    };
    out.sort_by_key(|p| natural_key(&p.file_name().unwrap_or_default().to_string_lossy()));
    out
}

/// Packages inside an unpacked `.msu`.
///
/// Real bundles hold one or more `*.cab` plus `WSUSSCAN.cab`; a test bundle or an
/// unusual one may name the payload differently, so a missing `.cab` is not an
/// error until every other file has been considered too.
pub fn unpacked_packages(dir: &Path) -> Vec<PathBuf> {
    let all: Vec<PathBuf> = match std::fs::read_dir(dir) {
        Ok(entries) => entries
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.is_file())
            .filter(|p| {
                !p.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .eq_ignore_ascii_case("WSUSSCAN.cab")
            })
            .collect(),
        Err(_) => Vec::new(),
    };
    let cabs: Vec<PathBuf> = all
        .iter()
        .filter(|p| {
            p.extension()
                .map(|e| e.to_string_lossy().eq_ignore_ascii_case("cab"))
                .unwrap_or(false)
        })
        .cloned()
        .collect();
    let mut out = if cabs.is_empty() { all } else { cabs };
    out.sort_by_key(|p| natural_key(&p.file_name().unwrap_or_default().to_string_lossy()));
    out
}

/// Run one step and report what happened. `dry_run` only reports the command.
///
/// Output is streamed to `log` while the tool runs: `dism.exe` may retry a broken
/// servicing stack for minutes, and silence looks like a hang.
fn run_step(
    step: &Step,
    dry_run: bool,
    cancel: &std::sync::atomic::AtomicBool,
    log: &mut dyn FnMut(Event),
) -> Option<i32> {
    log(Event::Command(step.text()));
    if dry_run {
        return None;
    }
    let mut on_line = |line: &str| log(Event::Output(line.to_string()));
    match crate::winapi::run_stream(&step.program, &step.args, cancel, &mut on_line) {
        Ok(code) => Some(code),
        Err(e) => {
            log(Event::Note(e));
            Some(-1)
        }
    }
}

/// Install a package file, a `.msu` bundle or a directory of packages.
pub fn install(
    path: &Path,
    dry_run: bool,
    cancel: &std::sync::atomic::AtomicBool,
    log: &mut dyn FnMut(Event),
) -> Summary {
    let mut summary = Summary::default();
    if !dry_run && !crate::guard::mutations_allowed() {
        summary.failed += 1;
        summary.errors.push(crate::guard::blocked_message().to_string());
        return summary;
    }
    match classify(path) {
        InstallKind::Directory => {
            let packages = packages_in(path);
            if packages.is_empty() {
                summary.failed += 1;
                summary
                    .errors
                    .push(crate::tf!("в папке нет пакетов: {0}", format!("{:}", path.display())));
                return summary;
            }
            install_many(&packages, dry_run, cancel, log, &mut summary);
        }
        InstallKind::Msu => {
            let dir = scratch_dir();
            if !dry_run {
                // The folder name is fresh, so there is nothing to clear first;
                // removing a path we did not create could delete someone else's
                // content. In a dry run nothing is written at all.
                if let Err(e) = std::fs::create_dir_all(&dir) {
                    summary.failed += 1;
                    summary
                        .errors
                        .push(crate::tf!("временная папка {0}: {1}", format!("{:}", dir.display()), format!("{:}", e)));
                    return summary;
                }
            }
            let step = expand_step(path, &dir);
            let Some(code) = run_step(&step, dry_run, cancel, log) else {
                summary.planned += 1;
                // In a dry run we cannot know the file names, so say what happens next.
                log(Event::Note(
                    crate::tr!("затем каждый .cab из папки, кроме WSUSSCAN.cab").to_string(),
                ));
                return summary;
            };
            if code != 0 {
                summary.failed += 1;
                summary.errors.push(crate::tf!("не удалось распаковать {0}: {1}", format!("{:}", path.display()), format!("{:}", decode_exit(code))));
                if !dry_run {
                    let _ = std::fs::remove_dir_all(&dir);
                }
                return summary;
            }
            let packages = unpacked_packages(&dir);
            if packages.is_empty() {
                summary.failed += 1;
                summary
                    .errors
                    .push(crate::tr!("в архиве .msu не оказалось пакетов").to_string());
                if !dry_run {
                    let _ = std::fs::remove_dir_all(&dir);
                }
                return summary;
            }
            install_many(&packages, dry_run, cancel, log, &mut summary);
            if !dry_run {
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
        InstallKind::Package => {
            install_many(&[path.to_path_buf()], dry_run, cancel, log, &mut summary);
        }
        InstallKind::Unknown => {
            summary.failed += 1;
            summary.errors.push(crate::tf!("неизвестный тип файла: {0} (ожидается .msu, .cab, .mum, .esd или папка)", format!("{:}", path.display())));
        }
    }
    summary
}

fn install_many(
    packages: &[PathBuf],
    dry_run: bool,
    cancel: &std::sync::atomic::AtomicBool,
    log: &mut dyn FnMut(Event),
    summary: &mut Summary,
) {
    let total = packages.len();
    for (index, package) in packages.iter().enumerate() {
        log(Event::Progress {
            done: index,
            total,
        });
        let step = add_step(package);
        let Some(code) = run_step(&step, dry_run, cancel, log) else {
            summary.planned += 1;
            continue;
        };
        if code == -2 {
            summary.cancelled = true;
            break;
        }
        if code == 0 || code == 0x0BC2 {
            summary.ok += 1;
            if code == 0x0BC2 {
                summary.reboot = true;
            }
        } else {
            summary.failed += 1;
            let name = package
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            summary
                .errors
                .push(format!("{name}: {}", decode_exit(code)));
        }
    }
    log(Event::Progress {
        done: total,
        total,
    });
}

/// Remove installed packages. `items` is `(KB, package name)` pairs; a KB may be
/// split into several packages, and all of them have to go.
pub fn remove(
    items: &[(String, String)],
    dry_run: bool,
    cancel: &std::sync::atomic::AtomicBool,
    log: &mut dyn FnMut(Event),
) -> Summary {
    let mut summary = Summary::default();
    if !dry_run && !crate::guard::mutations_allowed() {
        summary.failed += 1;
        summary.errors.push(crate::guard::blocked_message().to_string());
        return summary;
    }
    let total = items.len();
    for (index, (kb, package)) in items.iter().enumerate() {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            summary.cancelled = true;
            break;
        }
        log(Event::Progress {
            done: index,
            total,
        });
        let step = remove_step(package);
        let Some(code) = run_step(&step, dry_run, cancel, log) else {
            summary.planned += 1;
            continue;
        };
        if code == 0 || code == 0x0BC2 {
            summary.ok += 1;
            if code == 0x0BC2 {
                summary.reboot = true;
            }
            continue;
        }
        // DISM may not know the package (broken enumeration on this machine);
        // fall back to the KB-based uninstaller.
        let mut done = false;
        if code as u32 == 0x800F_0805 {
            if let Some(alt) = wusa_remove_step(kb) {
                log(Event::Note(crate::tf!("DISM не нашёл пакет, пробуем wusa для {0}", format!("{:}", kb))));
                if let Some(wcode) = run_step(&alt, dry_run, cancel, log) {
                    if wcode == 0 || wcode == 0x0BC2 {
                        summary.ok += 1;
                        if wcode == 0x0BC2 {
                            summary.reboot = true;
                        }
                        done = true;
                    } else {
                        summary
                            .errors
                            .push(format!("{kb}: wusa {}", decode_exit(wcode)));
                    }
                }
            }
        }
        if !done {
            summary.failed += 1;
            summary
                .errors
                .push(format!("{kb}: {}", decode_exit(code)));
        }
    }
    log(Event::Progress {
        done: total,
        total,
    });
    summary
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_kb_numbers() {
        assert_eq!(
            kb_from_name("Package_for_KB5011048~31bf3856ad364e35~amd64~~10.0.9195.7").as_deref(),
            Some("KB5011048")
        );
        assert_eq!(
            kb_from_name("Package_10_for_KB5011048~31bf3856ad364e35~amd64~~10.0.9195.7").as_deref(),
            Some("KB5011048")
        );
        assert!(kb_from_name("Microsoft-Windows-Foundation-Package~31bf3856ad364e35~amd64~~10.0.1").is_none());
        // Too short to be a KB number.
        assert!(kb_from_name("Package_for_KB12~x").is_none());
    }

    #[test]
    fn maps_cbs_states() {
        assert_eq!(state_label(0x70), "установлено");
        assert_eq!(state_label(0x60), "удалено");
        assert_eq!(state_label(0), "неизвестно");
        assert!(state_label(0x1F).starts_with("состояние"));
    }

    #[test]
    fn formats_filetime() {
        // 2021-01-01 00:00:00 UTC
        let ft = 132_539_328_000_000_000u64;
        assert_eq!(format_filetime(ft).as_deref(), Some("2021-01-01 00:00"));
        assert!(format_filetime(0).is_none());
        assert!(format_filetime(123).is_none());
    }

    #[test]
    fn short_name_cuts_at_tilde() {
        assert_eq!(
            short_name("Package_for_KB5011048~31bf3856ad364e35~amd64~~10.0.9195.7"),
            "Package_for_KB5011048"
        );
    }

    fn pkg(kb: &str, name: &str, installed: Option<&str>) -> UpdatePackage {
        UpdatePackage {
            name: name.into(),
            kb: Some(kb.into()),
            state: "установлено".into(),
            installed: installed.map(|s| s.to_string()),
            client: None,
        }
    }

    #[test]
    fn groups_sub_packages_by_kb() {
        let items = vec![
            pkg("KB5011048", "Package_10_for_KB5011048", Some("2021-06-01 10:00")),
            pkg("KB5011048", "Package_11_for_KB5011048", Some("2021-06-02 11:00")),
            pkg("KB5020000", "Package_for_KB5020000", Some("2021-05-01 09:00")),
        ];
        let rows = group_by_kb(&items);
        assert_eq!(rows.len(), 2);
        // Newest first.
        assert_eq!(rows[0].kb, "KB5011048");
        assert_eq!(rows[0].packages, 2);
        assert_eq!(rows[0].installed.as_deref(), Some("2021-06-02 11:00"));
        assert_eq!(rows[1].packages, 1);
    }

    #[test]
    fn grouping_skips_entries_without_kb() {
        let mut items = vec![pkg("KB1", "Package_for_KB1000000", None)];
        items.push(UpdatePackage {
            name: "Some-Component".into(),
            kb: None,
            state: "установлено".into(),
            installed: None,
            client: None,
        });
        assert_eq!(group_by_kb(&items).len(), 1);
    }

    #[test]
    fn registry_listing_finds_updates() {
        let items = list_from_registry();
        println!("пакетов с KB из реестра: {}", items.len());
        assert!(!items.is_empty(), "в CBS должны быть установленные обновления");
        assert!(items.iter().all(|i| i.kb.is_some()));
        assert!(items.iter().any(|i| i.installed.is_some()));
    }

    #[test]
    fn classifies_input_paths() {
        assert_eq!(classify(Path::new(r"C:\x\KB1.msu")), InstallKind::Msu);
        assert_eq!(classify(Path::new(r"C:\x\KB1.MSU")), InstallKind::Msu);
        assert_eq!(classify(Path::new(r"C:\x\a.cab")), InstallKind::Package);
        assert_eq!(classify(Path::new(r"C:\x\a.mum")), InstallKind::Package);
        assert_eq!(classify(Path::new(r"C:\x\a.esd")), InstallKind::Package);
        assert_eq!(classify(Path::new(r"C:\x\a.zip")), InstallKind::Unknown);
        assert_eq!(
            classify(Path::new(env!("CARGO_MANIFEST_DIR"))),
            InstallKind::Directory
        );
    }

    #[test]
    fn builds_readable_command_lines() {
        let step = remove_step("Package_for_KB5011048~31bf3856ad364e35~amd64~~10.0.9195.7");
        let text = step.text();
        assert!(text.contains("/Online"));
        assert!(text.contains("/Remove-Package"));
        assert!(text.contains("/PackageName:Package_for_KB5011048~"));
        assert!(!text.contains('"'), "кавычки не нужны: {text}");

        let step = add_step(Path::new(r"C:\Temp\new build\KB1.cab"));
        let text = step.text();
        assert!(
            text.contains(r#"/PackagePath:C:\Temp\new build\KB1.cab"#),
            "путь с пробелом: {text}"
        );
    }

    #[test]
    fn decodes_exit_codes() {
        assert_eq!(decode_exit(0), "успешно");
        assert!(decode_exit(0x0BC2).contains("перезагрузка"));
        assert!(decode_exit(-2146498555).contains("пакет не найден"));
        assert!(decode_exit(0x800F_081E_u32 as i32).contains("не применим"));
        assert!(decode_exit(0x1234).starts_with("0x00001234"));
    }

    #[test]
    fn parses_dism_percent() {
        assert_eq!(parse_percent("[==========    45.0%    ]"), Some(45));
        assert_eq!(parse_percent("[=  100%  ]"), Some(100));
        assert_eq!(parse_percent("[ 3,5% "), Some(4));
        assert_eq!(parse_percent("нет процентов"), None);
        assert_eq!(parse_percent("999%"), None);
    }

    #[test]
    fn sorts_package_names_naturally() {
        let mut names = vec!["Package_10_for_KB1.cab", "Package_2_for_KB1.cab", "Package_1_for_KB1.cab"];
        names.sort_by_key(|n| natural_key(n));
        assert_eq!(
            names,
            vec!["Package_1_for_KB1.cab", "Package_2_for_KB1.cab", "Package_10_for_KB1.cab"]
        );
    }

    #[test]
    fn a_cancelled_list_is_not_started() {
        // The flag is checked before the first step, so a cancel that arrives
        // while the list is being prepared stops the whole run instead of
        // removing the first package anyway.
        let cancel = std::sync::atomic::AtomicBool::new(true);
        let mut lines: Vec<String> = Vec::new();
        let mut log = |event: Event| match event {
            Event::Command(text) => lines.push(text),
            _ => {}
        };
        let summary = remove(
            &[("KB1".to_string(), "Package_for_KB1~x".to_string())],
            false,
            &cancel,
            &mut log,
        );
        assert!(summary.cancelled, "{summary:?}");
        assert_eq!(summary.ok, 0);
        assert!(lines.is_empty(), "ни одна команда не должна запускаться: {lines:?}");
    }
    #[test]
    fn dry_run_reports_the_plan_only() {
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let mut lines: Vec<String> = Vec::new();
        {
            let mut log = |event: Event| {
                if let Event::Command(c) = event {
                    lines.push(c);
                }
            };
            let summary = install(Path::new(r"C:\nope\KB0000001.cab"), true, &cancel, &mut log);
            assert_eq!(summary.planned, 1);
            assert_eq!(summary.ok, 0);
            assert_eq!(summary.failed, 0);
        }
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains("/Add-Package"));

        let mut log = |_event: Event| {};
        let summary = remove(&[("KB1".into(), "Package_for_KB1".into())], true, &cancel, &mut log);
        assert_eq!(summary.planned, 1);
        assert!(summary.text().contains("план"));
    }

    #[test]
    fn plural_forms() {
        assert_eq!(plural(1, "пакет", "пакета", "пакетов"), "пакет");
        assert_eq!(plural(3, "пакет", "пакета", "пакетов"), "пакета");
        assert_eq!(plural(11, "пакет", "пакета", "пакетов"), "пакетов");
        assert_eq!(plural(23, "пакет", "пакета", "пакетов"), "пакета");
        assert_eq!(plural(0, "команда", "команды", "команд"), "команд");
    }

    #[test]
    fn rejects_unknown_input() {
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let mut log = |_event: Event| {};
        let summary = install(Path::new(r"C:\nope\archive.zip"), true, &cancel, &mut log);
        assert_eq!(summary.failed, 1);
        assert!(summary.errors[0].contains("неизвестный тип"));
    }

    #[test]
    fn msu_expansion_is_planned() {
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let mut notes = 0usize;
        let mut log = |event: Event| {
            if matches!(event, Event::Note(_)) {
                notes += 1;
            }
        };
        // A dry run never touches the file system, so the missing file is fine.
        let summary = install(Path::new(r"C:\nope\KB0000002.msu"), true, &cancel, &mut log);
        assert_eq!(summary.planned, 1);
        assert_eq!(notes, 1, "ожидается пояснение про .cab");
    }
}
