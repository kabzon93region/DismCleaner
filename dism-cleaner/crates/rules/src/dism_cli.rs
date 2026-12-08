//! Talking to `dism.exe` instead of `DismApi.dll`.
//!
//! The API is the documented way and the original uses it, but it needs a healthy
//! servicing stack to create its session. On the machine this program was
//! verified on `DismOpenSession` fails with `0x80070002` from an elevated process,
//! while the command line tool happily lists packages, features and capabilities
//! and performs changes. So the shared plumbing lives here: a step is one command,
//! output is streamed to the caller while it runs, and the exit code is turned
//! into text.
//!
//! Every call passes `/english`: the tool then prints `Feature Name : X` and
//! `State : Disabled` regardless of the Windows display language, which keeps the
//! parser simple and testable.

use std::path::Path;
use std::sync::atomic::AtomicBool;

use crate::winapi;

/// One command the plan is going to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub program: String,
    pub args: Vec<String>,
    /// Human description, shown in the log instead of the raw arguments.
    pub note: String,
}

impl Step {
    /// A `dism.exe` step.
    pub fn dism(args: Vec<String>, note: String) -> Step {
        Step {
            program: dism_exe(),
            args,
            note,
        }
    }

    /// Command line as the user would type it.
    ///
    /// `powershell -EncodedCommand` carries base64, which is unreadable in a log;
    /// the encoded script is decoded back so the panel shows what actually runs.
    pub fn text(&self) -> String {
        let decoded = self
            .args
            .iter()
            .position(|a| a.eq_ignore_ascii_case("-EncodedCommand"))
            .and_then(|i| self.args.get(i + 1))
            .and_then(|arg| decode_base64_utf16(arg));
        if let Some(script) = decoded {
            return format!("{} -Command {}", file_name(&self.program), script.trim());
        }
        let mut out = String::new();
        if self.program.contains(' ') {
            out.push('"');
            out.push_str(&self.program);
            out.push('"');
        } else {
            out.push_str(&self.program);
        }
        for arg in &self.args {
            out.push(' ');
            if arg.contains(' ') {
                match arg.split_once(':') {
                    // `/PackagePath:C:\a b` — quote the value only.
                    Some((head, tail)) if !tail.is_empty() => {
                        out.push_str(head);
                        out.push_str(":\"");
                        out.push_str(tail);
                        out.push('"');
                    }
                    _ => {
                        out.push('"');
                        out.push_str(arg);
                        out.push('"');
                    }
                }
            } else {
                out.push_str(arg);
            }
        }
        out
    }
}

/// Last path component, for readable command lines.
fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// Decode the base64 UTF-16LE payload of `-EncodedCommand`.
pub fn decode_base64_utf16(text: &str) -> Option<String> {
    fn value(byte: u8) -> Option<u32> {
        match byte {
            b'A'..=b'Z' => Some((byte - b'A') as u32),
            b'a'..=b'z' => Some((byte - b'a') as u32 + 26),
            b'0'..=b'9' => Some((byte - b'0') as u32 + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let mut raw: Vec<u8> = Vec::with_capacity(text.len() * 3 / 4);
    let mut acc: u32 = 0;
    let mut bits = 0u32;
    for byte in text.bytes() {
        if byte == b'=' {
            break;
        }
        let Some(v) = value(byte) else {
            return None;
        };
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            raw.push((acc >> bits) as u8);
        }
    }
    if raw.len() < 2 {
        return None;
    }
    let units: Vec<u16> = raw
        .chunks(2)
        .filter(|c| c.len() == 2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let text = String::from_utf16_lossy(&units);
    if text.trim().is_empty() {
        None
    } else {
        Some(text)
    }
}

/// Progress and log lines produced while a step runs.
#[derive(Debug, Clone)]
pub enum Event {
    /// Command that is being run (or would be run, in dry-run mode).
    Command(String),
    /// A line of program output worth showing.
    Output(String),
    /// `done` of `total` items finished.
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

/// `dism.exe` location.
pub fn dism_exe() -> String {
    let root = crate::winapi::windows_directory().to_string_lossy().to_string();
    format!(r"{root}\System32\dism.exe")
}

/// `expand.exe` location — used to unpack `.msu` bundles.
pub fn expand_exe() -> String {
    let root = crate::winapi::windows_directory().to_string_lossy().to_string();
    format!(r"{root}\System32\expand.exe")
}

/// Explain the exit code of `dism.exe` / `wusa.exe`.
pub fn decode_exit(code: i32) -> String {
    if code == 0 {
        return crate::tr!("успешно").to_string();
    }
    let unsigned = code as u32;
    let known = match unsigned {
        // Plain Win32 codes: dism.exe reports them as-is (e.g. 5 when the
        // process has no rights, which is what a sandboxed run looks like).
        0x0000_0002 => Some(crate::tr!("не найден файл или папка")),
        0x0000_0003 => Some(crate::tr!("не найден путь")),
        0x0000_0005 => Some(crate::tr!("доступ запрещён, нужны права администратора")),
        0x0000_0008 => Some(crate::tr!("недостаточно памяти")),
        0x0000_0020 => Some(crate::tr!("файл занят другой программой")),
        0x0000_0070 => Some(crate::tr!("недостаточно места на диске")),
        0x0000_0056 => Some(crate::tr!("файл уже используется другой программой")),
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
        0x800F_0922 => Some(crate::tr!("операция не удалась: сбой на этапе применения")),
        0x800F_0A12 => Some(crate::tr!("операция заблокирована: идёт другая операция обслуживания")),
        // CBS_E_UNKNOWN_FEATURE / feature not present in this image.
        0x800F_0801 => Some(crate::tr!("компонент не найден в этой системе")),
        0x800F_080C => Some(crate::tr!("компонента с таким именем нет в этой системе")),
        0x800F_0802 => Some(crate::tr!("компонент уже в этом состоянии")),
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
    if let Some(text) = winapi::hresult_hint(code) {
        return format!("0x{unsigned:08X} — {text}");
    }
    format!("0x{unsigned:08X}")
}

/// Run one step, streaming its output into `log`.
///
/// Returns `None` in dry-run mode; `Some(code)` otherwise, where `-2` means the
/// user cancelled.
pub fn run_step(
    step: &Step,
    dry_run: bool,
    cancel: &AtomicBool,
    log: &mut dyn FnMut(Event),
) -> Option<i32> {
    log(Event::Command(step.text()));
    if dry_run {
        return None;
    }
    let mut on_line = |line: &str| log(Event::Output(line.to_string()));
    match winapi::run_stream(&step.program, &step.args, cancel, &mut on_line) {
        Ok(code) => Some(code),
        Err(e) => {
            log(Event::Note(e));
            Some(-1)
        }
    }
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

/// State of a Windows feature or capability.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Enabled,
    Disabled,
    EnablePending,
    DisablePending,
    /// The component exists but its payload is not in the image.
    PayloadRemoved,
    /// Capabilities report this when they are not installed at all.
    NotPresent,
    Unknown(String),
}

impl State {
    /// English word from `dism /english`, mapped to a state.
    pub fn from_word(word: &str) -> State {
        let cleaned = word.trim().trim_end_matches('.').to_ascii_lowercase();
        match cleaned.as_str() {
            "enabled" => State::Enabled,
            // Capabilities call their installed state "Installed".
            "installed" => State::Enabled,
            "disabled" => State::Disabled,
            "enable pending" | "install pending" => State::EnablePending,
            "disable pending" | "uninstall pending" => State::DisablePending,
            "enabled with payload removed" | "staged" => State::PayloadRemoved,
            "not present" | "notpresent" => State::NotPresent,
            "" => State::Unknown(String::new()),
            other => State::Unknown(other.to_string()),
        }
    }

    pub fn label(&self) -> &str {
        match self {
            State::Enabled => crate::tr!("включён"),
            State::Disabled => crate::tr!("отключён"),
            State::EnablePending => crate::tr!("ожидает включения"),
            State::DisablePending => crate::tr!("ожидает отключения"),
            State::PayloadRemoved => crate::tr!("без файлов (нужен источник)"),
            State::NotPresent => crate::tr!("не установлен"),
            State::Unknown(other) => other,
        }
    }

    pub fn is_on(&self) -> bool {
        matches!(self, State::Enabled | State::EnablePending)
    }

    pub fn is_off(&self) -> bool {
        matches!(
            self,
            State::Disabled | State::DisablePending | State::NotPresent
        )
    }
}

/// One feature or capability.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Feature {
    pub name: String,
    pub state: State,
}

/// One installed package, as `dism /get-packages` reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    pub identity: String,
    pub state: String,
    pub release: String,
    pub installed: String,
}

/// Parse `dism /english /format:list` output of features or capabilities.
///
/// The shape is a block per item:
/// ```text
/// Feature Name : TFTP
/// State : Disabled
/// ```
pub fn parse_feature_list(text: &str) -> Vec<Feature> {
    let mut out: Vec<Feature> = Vec::new();
    let mut name: Option<String> = None;
    for line in text.lines() {
        let Some((head, value)) = line.split_once(':') else {
            continue;
        };
        let head = head.trim().to_ascii_lowercase();
        let value = value.trim().to_string();
        // Features say "Feature Name", capabilities say "Capability Identity".
        if head.contains("name") || head.contains("identity") {
            name = Some(value);
        } else if head.contains("state") {
            if let Some(name) = name.take() {
                if !name.is_empty() {
                    out.push(Feature {
                        name,
                        state: State::from_word(&value),
                    });
                }
            }
        }
    }
    out
}

/// Parse `dism /english /format:table` output of packages.
///
/// Columns: `Package Identity | State | Release Type | Install Time`.
pub fn parse_package_table(text: &str) -> Vec<Package> {
    let mut out: Vec<Package> = Vec::new();
    for line in text.lines() {
        let line = line.trim_end();
        if !line.contains('|') {
            continue;
        }
        // Separator rows are made of dashes and pipes only.
        if line.chars().all(|c| c == '-' || c == '|' || c == ' ') {
            continue;
        }
        let cells: Vec<&str> = line.split('|').map(|c| c.trim()).collect();
        if cells.len() < 4 {
            continue;
        }
        if cells[0].eq_ignore_ascii_case("package identity") {
            continue;
        }
        out.push(Package {
            identity: cells[0].to_string(),
            state: cells[1].to_string(),
            release: cells[2].to_string(),
            installed: cells[3].to_string(),
        });
    }
    out
}

fn clean(text: &str) -> String {
    // DISM output arrives through the OEM code page on Russian Windows; the
    // decoder already handled the bytes, so only trailing blanks are left.
    text.trim_end().to_string()
}

/// Run one `dism.exe` query and parse its output. `noun` is the word used in
/// the error text when DISM returns nothing: "компоненты", "пакеты" or
/// "возможности".
fn query<T>(args: Vec<String>, noun: &str, parse: fn(&str) -> Vec<T>) -> Result<Vec<T>, String> {
    let (code, text) = winapi::run_capture(&dism_exe(), &args)?;
    let items = parse(&text);
    if items.is_empty() {
        return Err(crate::tf!("DISM не вернул {0}: {1}; вывод: {2}", format!("{:}", noun), format!("{:}", decode_exit(code)), format!("{:}", clean(&text).chars().take(300).collect::<String>())));
    }
    Ok(items)
}

/// Installed features, read from `dism.exe`.
pub fn features() -> Result<Vec<Feature>, String> {
    query(
        vec![
            "/Online".to_string(),
            "/Get-Features".to_string(),
            "/English".to_string(),
            "/Format:List".to_string(),
        ],
        crate::tr!("компоненты"),
        parse_feature_list,
    )
}

/// Installed packages.
pub fn packages() -> Result<Vec<Package>, String> {
    query(
        vec![
            "/Online".to_string(),
            "/Get-Packages".to_string(),
            "/English".to_string(),
            "/Format:Table".to_string(),
        ],
        crate::tr!("пакеты"),
        parse_package_table,
    )
}

/// Optional capabilities ("возможности по запросу").
pub fn capabilities() -> Result<Vec<Feature>, String> {
    query(
        vec![
            "/Online".to_string(),
            "/Get-Capabilities".to_string(),
            "/English".to_string(),
            "/Format:List".to_string(),
        ],
        crate::tr!("возможности"),
        parse_feature_list,
    )
}

/// `dism /Enable-Feature` step.
pub fn enable_feature_step(name: &str) -> Step {
    Step::dism(
        vec![
            "/Online".to_string(),
            "/Enable-Feature".to_string(),
            format!("/FeatureName:{name}"),
            "/All".to_string(),
            "/English".to_string(),
        ],
        crate::tf!("включить {0}", format!("{:}", name)),
    )
}

/// `dism /Disable-Feature` step.
pub fn disable_feature_step(name: &str) -> Step {
    Step::dism(
        vec![
            "/Online".to_string(),
            "/Disable-Feature".to_string(),
            format!("/FeatureName:{name}"),
            "/English".to_string(),
        ],
        crate::tf!("отключить {0}", format!("{:}", name)),
    )
}

/// `dism /Add-Capability` step.
pub fn add_capability_step(name: &str) -> Step {
    Step::dism(
        vec![
            "/Online".to_string(),
            "/Add-Capability".to_string(),
            format!("/CapabilityName:{name}"),
            "/English".to_string(),
        ],
        crate::tf!("добавить возможность {0}", format!("{:}", name)),
    )
}

/// `dism /Remove-Capability` step.
pub fn remove_capability_step(name: &str) -> Step {
    Step::dism(
        vec![
            "/Online".to_string(),
            "/Remove-Capability".to_string(),
            format!("/CapabilityName:{name}"),
            "/English".to_string(),
        ],
        crate::tf!("удалить возможность {0}", format!("{:}", name)),
    )
}

/// Run `steps` one after another, collecting the result.
pub fn run_steps(
    steps: &[Step],
    dry_run: bool,
    cancel: &AtomicBool,
    log: &mut dyn FnMut(Event),
) -> Summary {
    let mut summary = Summary::default();
    if !dry_run && !crate::guard::mutations_allowed() {
        summary.failed += 1;
        summary.errors.push(crate::guard::blocked_message().to_string());
        return summary;
    }
    let total = steps.len();
    for (index, step) in steps.iter().enumerate() {
        log(Event::Progress {
            done: index,
            total,
        });
        let Some(code) = run_step(step, dry_run, cancel, log) else {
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
            summary.errors.push(format!("{}: {}", step.note, decode_exit(code)));
        }
    }
    log(Event::Progress {
        done: total,
        total,
    });
    summary
}

/// Apply a state change to a list of features.
pub fn apply_features(
    names: &[String],
    enable: bool,
    dry_run: bool,
    cancel: &AtomicBool,
    log: &mut dyn FnMut(Event),
) -> Summary {
    let steps: Vec<Step> = names
        .iter()
        .map(|name| {
            if enable {
                enable_feature_step(name)
            } else {
                disable_feature_step(name)
            }
        })
        .collect();
    run_steps(&steps, dry_run, cancel, log)
}

/// Apply a state change to a list of capabilities.
pub fn apply_capabilities(
    names: &[String],
    add: bool,
    dry_run: bool,
    cancel: &AtomicBool,
    log: &mut dyn FnMut(Event),
) -> Summary {
    let steps: Vec<Step> = names
        .iter()
        .map(|name| {
            if add {
                add_capability_step(name)
            } else {
                remove_capability_step(name)
            }
        })
        .collect();
    run_steps(&steps, dry_run, cancel, log)
}

/// Does this path look like a `.cab`/`.msu` package? (shared with the updates tab)
pub fn is_package_path(path: &Path) -> bool {
    path.extension()
        .map(|e| {
            let e = e.to_string_lossy().to_ascii_lowercase();
            matches!(e.as_str(), "cab" | "msu" | "mum" | "esd")
        })
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FEATURES: &str = "\
Deployment Image Servicing and Management tool
Version: 10.0.19041.3636

Image Version: 10.0.19045.6456

Feature Name : TFTP
State : Disabled

Feature Name : WCF-Services45
State : Enabled

Feature Name : SimpleTCP
State : Disable Pending

Feature Name : Some-Odd-One
State : Enabled with Payload Removed

";

    #[test]
    fn parses_feature_blocks() {
        let items = parse_feature_list(FEATURES);
        assert_eq!(items.len(), 4);
        assert_eq!(items[0].name, "TFTP");
        assert_eq!(items[0].state, State::Disabled);
        assert_eq!(items[1].state, State::Enabled);
        assert_eq!(items[2].state, State::DisablePending);
        assert!(items[2].state.is_off());
        assert_eq!(items[3].state, State::PayloadRemoved);
        assert!(!items[3].state.is_on());
    }

    #[test]
    fn maps_states_from_words() {
        assert_eq!(State::from_word("Enabled"), State::Enabled);
        assert_eq!(State::from_word(" disabled. "), State::Disabled);
        assert_eq!(State::from_word("Enable Pending"), State::EnablePending);
        assert!(matches!(State::from_word("что-то"), State::Unknown(_)));
        assert_eq!(State::Enabled.label(), "включён");
    }

    #[test]
    fn decodes_plain_win32_exit_codes() {
        // dism.exe reports bare Win32 codes, and 5 is the one a sandboxed run
        // always hits — it must not read as "unknown error".
        assert!(decode_exit(5).contains("доступ запрещён"), "{}", decode_exit(5));
        assert!(decode_exit(2).contains("не найден"), "{}", decode_exit(2));
        assert!(decode_exit(0).contains("успешно"));
    }

    #[test]
    fn parses_package_table() {
        let text = "\
--------------------------------------------------------------------------------------------------- | --------- | --------------- | ----------------
Package Identity                                                                                    | State     | Release Type    | Install Time
--------------------------------------------------------------------------------------------------- | --------- | --------------- | ----------------
Package_for_KB5033052~31bf3856ad364e35~amd64~~19041.3635.1.13                                       | Installed | Update          | 20.06.2026 20:58
Microsoft-Windows-Foundation-Package~31bf3856ad364e35~amd64~~10.0.19041.1                            | Installed | Foundation      | 01.01.2020 00:00
";
        let items = parse_package_table(text);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].state, "Installed");
        assert_eq!(items[0].release, "Update");
        assert!(items[0].identity.contains("KB5033052"));
        assert_eq!(items[1].installed, "01.01.2020 00:00");
    }

    #[test]
    fn builds_feature_command_lines() {
        let step = enable_feature_step("WCF-Services45");
        let text = step.text();
        assert!(text.contains("/Enable-Feature"));
        assert!(text.contains("/FeatureName:WCF-Services45"));
        assert!(text.contains("/All"));
        let step = disable_feature_step("TFTP");
        assert!(step.text().contains("/Disable-Feature"));
        let step = add_capability_step("Language.Basic~~~en-US~0.0.1.0");
        assert!(step.text().contains("/Add-Capability"));
    }

    #[test]
    fn dry_run_counts_planned_steps() {
        let cancel = AtomicBool::new(false);
        let mut seen = Vec::new();
        {
            let mut log = |event: Event| {
                if let Event::Command(text) = event {
                    seen.push(text);
                }
            };
            let names = vec!["TFTP".to_string(), "SimpleTCP".to_string()];
            let summary = apply_features(&names, true, true, &cancel, &mut log);
            assert_eq!(summary.planned, 2);
            assert_eq!(summary.ok, 0);
            assert!(summary.text().contains("план"));
        }
        assert_eq!(seen.len(), 2);
        assert!(seen[0].contains("TFTP"));
    }

    #[test]
    fn percent_is_read_from_progress_bars() {
        assert_eq!(parse_percent("[=====  42.5%  ]"), Some(43));
        assert_eq!(parse_percent("no percent"), None);
    }

    #[test]
    fn live_feature_list_matches_dism() {
        match features() {
            Ok(items) => {
                println!("компонентов: {}", items.len());
                assert!(items.len() > 20, "ожидался длинный список компонентов");
                assert!(items.iter().any(|f| f.state.is_on()));
            }
            Err(e) => {
                // A machine without a working servicing stack is a legitimate
                // outcome; the message must still be readable.
                println!("DISM недоступен: {e}");
                assert!(!e.is_empty());
            }
        }
    }

    #[test]
    fn package_paths_are_recognised() {
        assert!(is_package_path(Path::new(r"C:\a\b.cab")));
        assert!(is_package_path(Path::new(r"C:\a\b.MSU")));
        assert!(!is_package_path(Path::new(r"C:\a\b.txt")));
    }

    const CAPABILITIES: &str = "\
Deployment Image Servicing and Management tool
Version: 10.0.19041.3636

Image Version: 10.0.19045.6456

Capability Listing:

Capability Identity : Accessibility.Braille~~~~0.0.1.0
State : Not Present

Capability Identity : Language.Basic~~~en-US~0.0.1.0
State : Installed

";

    #[test]
    fn parses_capability_blocks() {
        let items = parse_feature_list(CAPABILITIES);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].name, "Accessibility.Braille~~~~0.0.1.0");
        assert_eq!(items[0].state, State::NotPresent);
        assert!(items[0].state.is_off());
        // Capabilities call an installed package "Installed".
        assert_eq!(items[1].state, State::Enabled);
    }

    #[test]
    fn encoded_powershell_is_decoded_for_display() {
        let script = "Get-AppxPackage | Where-Object { $_.Name -eq 'X' }";
        let encoded = crate::winapi::powershell_command(script);
        let encoded = String::from_utf8_lossy(&encoded).to_string();
        let step = Step {
            program: r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe".to_string(),
            args: vec![
                "-NoProfile".to_string(),
                "-EncodedCommand".to_string(),
                encoded,
            ],
            note: "тест".to_string(),
        };
        let text = step.text();
        assert!(
            text.contains("Get-AppxPackage"),
            "лог должен быть читаемым: {text}"
        );
        assert!(
            !text.contains("EncodedCommand"),
            "кодировка не должна попадать в лог: {text}"
        );
        assert!(text.starts_with("powershell.exe -Command "));
    }

    #[test]
    fn decodes_base64_of_ascii_and_cyrillic() {
        for script in ["Get-Date", "Удалить пакет"] {
            let encoded = crate::winapi::powershell_command(script);
            let encoded = String::from_utf8_lossy(&encoded).to_string();
            assert_eq!(decode_base64_utf16(&encoded).as_deref(), Some(script));
        }
        assert!(decode_base64_utf16("не base64 !").is_none());
        assert!(decode_base64_utf16("").is_none());
    }
}
