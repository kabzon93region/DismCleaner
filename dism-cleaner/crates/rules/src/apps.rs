//! Installed programs ("Приложения и возможности").
//!
//! Data source is the classic `Uninstall` registry key, exactly like the
//! original (confirmed by the strings `SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall`
//! and `UninstallString` inside `Dism++x64.exe`).

use std::path::{Path, PathBuf};

use crate::winapi;

/// One entry of "Программы и компоненты".
#[derive(Debug, Clone)]
pub struct InstalledApp {
    pub name: String,
    pub version: Option<String>,
    pub publisher: Option<String>,
    pub install_date: Option<String>,
    pub size_kb: Option<u64>,
    pub install_location: Option<String>,
    pub uninstall_command: Option<String>,
    pub quiet_uninstall: Option<String>,
    pub is_msi: bool,
    pub product_code: Option<String>,
    pub key_path: String,
    /// Entry cannot be removed cleanly (missing uninstaller or files).
    pub broken: bool,
}

impl InstalledApp {
    pub fn size_text(&self) -> String {
        match self.size_kb {
            Some(kb) if kb > 0 => crate::human_bytes(kb * 1024),
            _ => "—".to_string(),
        }
    }

    /// Command line that should be executed to remove this program.
    pub fn uninstall_argv(&self) -> Option<(PathBuf, Vec<String>)> {
        build_uninstall_argv(self)
    }

    /// Where the entry came from: the machine or just this user.
    ///
    /// The difference matters: a machine entry is installed for everyone and is
    /// normally removed with administrator rights, while a user entry belongs to
    /// one account and its command may point anywhere that account can write.
    pub fn origin(&self) -> AppOrigin {
        if self.key_path.to_ascii_lowercase().starts_with("hkcu") {
            AppOrigin::User
        } else {
            AppOrigin::Machine
        }
    }
}

/// Which `Uninstall` key the entry was read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppOrigin {
    Machine,
    User,
}

impl AppOrigin {
    pub fn label(self) -> &'static str {
        match self {
            AppOrigin::Machine => crate::tr!("для всех пользователей"),
            AppOrigin::User => crate::tr!("только для этого пользователя"),
        }
    }
}

const UNINSTALL_ROOTS: &[&str] = &[
    r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
    r"HKLM\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
    r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
    r"HKCU\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
];

/// Read every installed program from the registry, sorted by name.
pub fn enumerate() -> Vec<InstalledApp> {
    let mut out: Vec<InstalledApp> = Vec::new();
    for root in UNINSTALL_ROOTS {
        for sub in winapi::reg_subkeys(root) {
            let key = format!("{root}\\{sub}");
            if let Some(app) = parse_entry(&key) {
                out.push(app);
            }
        }
    }
    // Deduplicate 32/64-bit duplicates of the same program.
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out.dedup_by(|a, b| {
        a.name.eq_ignore_ascii_case(&b.name)
            && a.version.as_deref().unwrap_or("") == b.version.as_deref().unwrap_or("")
    });
    out
}

fn parse_entry(key: &str) -> Option<InstalledApp> {
    let name = winapi::reg_string(key, "DisplayName")?;
    // Hidden system components and updates are not "programs".
    if winapi::reg_dword(key, "SystemComponent").unwrap_or(0) == 1 {
        return None;
    }
    if winapi::reg_string(key, "ParentKeyName").is_some()
        || winapi::reg_string(key, "ReleaseType").is_some()
    {
        return None;
    }

    let uninstall_command = winapi::reg_string(key, "UninstallString");
    let quiet_uninstall = winapi::reg_string(key, "QuietUninstallString");
    let install_location = winapi::reg_string(key, "InstallLocation");
    let product_code = product_code_from_key(key);

    let windows_installer = winapi::reg_dword(key, "WindowsInstaller").unwrap_or(0) == 1;
    let is_msi = windows_installer
        || product_code.is_some()
        || uninstall_command
            .as_deref()
            .map(|c| c.to_lowercase().contains("msiexec"))
            .unwrap_or(false);

    let mut app = InstalledApp {
        name,
        version: winapi::reg_string(key, "DisplayVersion"),
        publisher: winapi::reg_string(key, "Publisher"),
        install_date: winapi::reg_string(key, "InstallDate"),
        size_kb: winapi::reg_dword(key, "EstimatedSize").map(|v| v as u64),
        install_location,
        uninstall_command,
        quiet_uninstall,
        is_msi,
        product_code,
        key_path: key.to_string(),
        broken: false,
    };
    app.broken = app.broken_reason().is_some();
    Some(app)
}

/// `{GUID}` product code when the subkey name looks like one.
fn product_code_from_key(key: &str) -> Option<String> {
    let leaf = key.rsplit('\\').next()?;
    if leaf.starts_with('{') && leaf.ends_with('}') && leaf.len() == 38 {
        Some(leaf.to_string())
    } else {
        None
    }
}

impl InstalledApp {
    /// Why this entry cannot be removed, if it cannot.
    ///
    /// Deliberately conservative: a stale `InstallLocation` is *not* an error,
    /// because many installers keep files elsewhere. Only two cases count:
    /// no usable command at all, or a command that points at a missing file.
    pub fn broken_reason(&self) -> Option<String> {
        let Some((exe, _)) = build_uninstall_argv(self) else {
            return Some(crate::tr!("нет команды удаления").to_string());
        };
        if exe.as_os_str().is_empty() {
            return Some(crate::tr!("пустая команда удаления").to_string());
        }
        // A bare name (`powershell`, `rundll32`, `msiexec`) is resolved via
        // PATH, so its absence on disk says nothing.
        let has_separator = exe.components().count() > 1
            || exe.to_string_lossy().contains(['\\', '/']);
        if has_separator && !winapi::file_exists(&exe) {
            return Some(crate::tf!("нет файла {0}", format!("{:}", exe.display())));
        }
        None
    }
}

/// Split `"C:\Program Files\X\u.exe" /S` into program and arguments.
pub fn split_command(cmd: &str) -> (PathBuf, Vec<String>) {
    let cmd = cmd.trim();
    if cmd.is_empty() {
        return (PathBuf::new(), Vec::new());
    }
    let (exe, rest) = if let Some(stripped) = cmd.strip_prefix('"') {
        match stripped.find('"') {
            Some(end) => (&stripped[..end], &stripped[end + 1..]),
            None => (stripped, ""),
        }
    } else {
        // Old installers write unquoted paths with spaces
        // (`C:\Program Files\WinRAR\uninstall.exe`). Take the longest prefix
        // that really exists, otherwise fall back to the first token.
        let mut split_at: Option<usize> = None;
        for (i, c) in cmd.char_indices() {
            if !c.is_whitespace() {
                continue;
            }
            if winapi::file_exists(Path::new(&cmd[..i])) {
                split_at = Some(i);
            }
        }
        if winapi::file_exists(Path::new(cmd)) {
            split_at = Some(cmd.len());
        }
        match split_at {
            Some(i) => (&cmd[..i], &cmd[i..]),
            None => match cmd.find(char::is_whitespace) {
                Some(pos) => (&cmd[..pos], &cmd[pos..]),
                None => (cmd, ""),
            },
        }
    };
    let args = split_args_windows(rest);
    (PathBuf::from(exe), args)
}

/// Split arguments the way Windows does.
///
/// Installers write real command lines: `--dir "C:\Program Files\App"` must stay
/// one argument, and an empty `""` is a real (empty) argument. A plain
/// `split_whitespace` turned both cases into the wrong command, which either
/// installed somewhere unexpected or made the uninstaller show a usage dialog.
pub fn split_args_windows(rest: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut has_chars = false;

    for ch in rest.chars() {
        match ch {
            '"' => {
                in_quotes = !in_quotes;
                has_chars = true;
            }
            c if c.is_whitespace() && !in_quotes => {
                if has_chars || !current.is_empty() {
                    args.push(std::mem::take(&mut current));
                    has_chars = false;
                }
            }
            c => {
                current.push(c);
                has_chars = true;
            }
        }
    }
    if has_chars || !current.is_empty() {
        args.push(current);
    }
    args
}

/// Run an uninstaller only when the program is allowed to.
///
/// Two things are checked: the command must name a real file (a bare name would
/// be looked up in `PATH`, where anything can shadow a system tool), and a
/// command that lives in a folder this account can write to is not started with
/// administrator rights — otherwise a user-writable file would get the full
/// rights of the elevated process.
pub fn resolve_launch(app: &InstalledApp) -> Result<(PathBuf, Vec<String>), String> {
    let (exe, args) = build_uninstall_argv(app)
        .ok_or_else(|| crate::tr!("не найдена команда удаления").to_string())?;
    if exe.as_os_str().is_empty() {
        return Err(crate::tr!("пустая команда удаления").to_string());
    }
    let text = exe.to_string_lossy().to_string();
    let has_separator = text.contains('\\') || text.contains('/');
    let exe = if has_separator {
        exe
    } else {
        // `msiexec`, `rundll32`, `MsiExec.exe`: the registry often stores just
        // the name. Map it to the real file instead of letting PATH decide.
        match bare_tool(&text) {
            Some(path) => path,
            None => {
                return Err(crate::tf!("команда «{0}» задана без пути; запуск по имени из PATH запрещён", format!("{:}", text)))
            }
        }
    };
    if !winapi::file_exists(&exe) {
        return Err(crate::tf!("файл удаления не найден: {0}", format!("{:}", exe.display())));
    }
    if winapi::is_elevated() && crate::paths::is_user_writable(&exe) {
        return Err(crate::tf!("файл удаления лежит в папке, доступной обычному пользователю ({0}). С правами администратора его запускать нельзя: запустите программу без повышения прав или удалите это приложение через «Параметры → Приложения».", format!("{:}", exe.display())));
    }
    Ok((exe, args))
}

/// Bare names installers put into `UninstallString`, mapped to real files.
fn bare_tool(name: &str) -> Option<PathBuf> {
    let leaf = name.rsplit(['\\', '/']).next().unwrap_or(name).trim();
    let lowered = leaf.to_ascii_lowercase();
    let file = match lowered.as_str() {
        "msiexec" | "msiexec.exe" => "msiexec.exe",
        "rundll32" | "rundll32.exe" => "rundll32.exe",
        "powershell" | "powershell.exe" => "WindowsPowerShell\\v1.0\\powershell.exe",
        _ => return None,
    };
    let path = system32(file);
    path.exists().then_some(path)
}

/// Decide how to remove a program.
///
/// Preference order, matching the registry semantics:
/// 1. `QuietUninstallString` — no dialogs;
/// 2. MSI product code — `msiexec /x {GUID} /qb`;
/// 3. `UninstallString` as written by the installer.
pub fn build_uninstall_argv(app: &InstalledApp) -> Option<(PathBuf, Vec<String>)> {
    if let Some(q) = app.quiet_uninstall.as_deref().filter(|s| !s.trim().is_empty()) {
        return Some(split_command(q));
    }
    if let Some(code) = &app.product_code {
        if app.is_msi {
            let exe = system32("msiexec.exe");
            let args = vec![
                "/x".to_string(),
                code.clone(),
                "/qb".to_string(),
                "REBOOT=ReallySuppress".to_string(),
            ];
            return Some((exe, args));
        }
    }
    if let Some(cmd) = app.uninstall_command.as_deref().filter(|s| !s.trim().is_empty()) {
        return Some(split_command(cmd));
    }
    None
}

fn system32(file: &str) -> PathBuf {
    let root = crate::winapi::windows_directory().to_string_lossy().to_string();
    PathBuf::from(root).join("System32").join(file)
}

/// What happened when an uninstaller was started.
///
/// The exit codes are not "success / failure": Windows uses `1605` for an app
/// that is already gone and `3010` when the removal only completes after a
/// restart. Reporting both as plain success hides the reboot the user still has
/// to do, so each case has its own name here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UninstallOutcome {
    Removed,
    /// The product was not installed any more.
    AlreadyGone,
    /// Removed, but Windows needs a restart to finish.
    RebootRequired,
    Failed(String),
    /// Refused before starting anything (see [`resolve_launch`]).
    Refused(String),
}

impl UninstallOutcome {
    /// Did the program actually go away (now or after a reboot)?
    pub fn ok(&self) -> bool {
        matches!(
            self,
            UninstallOutcome::Removed
                | UninstallOutcome::AlreadyGone
                | UninstallOutcome::RebootRequired
        )
    }

    pub fn text(&self) -> String {
        match self {
            UninstallOutcome::Removed => crate::tr!("удалено").to_string(),
            UninstallOutcome::AlreadyGone => crate::tr!("уже было удалено").to_string(),
            UninstallOutcome::RebootRequired => crate::tr!("удалено, нужен перезапуск").to_string(),
            UninstallOutcome::Failed(why) => crate::tf!("не удалено: {0}", format!("{:}", why)),
            UninstallOutcome::Refused(why) => crate::tf!("отказано: {0}", format!("{:}", why)),
        }
    }
}

/// Run the uninstaller and wait for it.
pub fn uninstall(app: &InstalledApp, timeout_secs: u64) -> UninstallOutcome {
    if !crate::guard::mutations_allowed() {
        return UninstallOutcome::Refused(crate::guard::blocked_message().to_string());
    }
    let (exe, args) = match resolve_launch(app) {
        Ok(pair) => pair,
        Err(why) => return UninstallOutcome::Refused(why),
    };
    let arg_refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (code, output, timed_out) = winapi::run_and_capture(&exe, &arg_refs, timeout_secs);
    if timed_out {
        return UninstallOutcome::Failed(crate::tf!("не завершилось за {0} мин; программа может ещё работать", format!("{:}", (timeout_secs / 60).max(1))));
    }
    match code {
        Some(0) => UninstallOutcome::Removed,
        // ERROR_UNKNOWN_PRODUCT (MSI) and "not installed" from other installers.
        Some(1605) => UninstallOutcome::AlreadyGone,
        // ERROR_SUCCESS_REBOOT_REQUIRED and the older 1641.
        Some(3010) | Some(1641) => UninstallOutcome::RebootRequired,
        // The user pressed "Cancel" in the installer's own dialog.
        Some(1602) => UninstallOutcome::Failed(crate::tr!("отменено в окне удаления").to_string()),
        Some(c) => UninstallOutcome::Failed(crate::tf!("код 0x{0}{1}", format!("{:08X}", c as u32), format!("{:}", crate::winapi::hresult_hint(c)
                .map(|h| format!(" — {h}"))
                .unwrap_or_default()))),
        None => {
            let tail = output.lines().rev().find(|l| !l.trim().is_empty());
            UninstallOutcome::Failed(
                tail.unwrap_or(crate::tr!("программа удаления ничего не сообщила"))
                    .trim()
                    .to_string(),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app_with(
        uninstall: Option<&str>,
        quiet: Option<&str>,
        msi: bool,
        code: Option<&str>,
    ) -> InstalledApp {
        InstalledApp {
            name: "X".into(),
            version: None,
            publisher: None,
            install_date: None,
            size_kb: None,
            install_location: None,
            uninstall_command: uninstall.map(|s| s.to_string()),
            quiet_uninstall: quiet.map(|s| s.to_string()),
            is_msi: msi,
            product_code: code.map(|s| s.to_string()),
            key_path: r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\X".into(),
            broken: false,
        }
    }

    #[test]
    fn splits_quoted_command() {
        let (exe, args) = split_command(r#""C:\Program Files\App\uninst.exe" /S /norestart"#);
        assert_eq!(exe, PathBuf::from(r"C:\Program Files\App\uninst.exe"));
        assert_eq!(args, vec!["/S", "/norestart"]);
    }

    #[test]
    fn splits_unquoted_command() {
        let (exe, args) = split_command(r"C:\App\setup.exe -uninstall");
        assert_eq!(exe, PathBuf::from(r"C:\App\setup.exe"));
        assert_eq!(args, vec!["-uninstall"]);
    }

    #[test]
    fn splits_unquoted_path_with_spaces() {
        let base = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..").join("..").join("target").join("tmp")
            .join("apps_split");
        let _ = std::fs::remove_dir_all(&base);
        let dir = base.join("Program Files").join("App");
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("uninstall.exe");
        std::fs::write(&exe, b"x").unwrap();
        let cmd = format!("{} /S", exe.display());
        let (parsed, args) = split_command(&cmd);
        assert_eq!(parsed, exe, "путь с пробелами должен разбираться целиком");
        assert_eq!(args, vec!["/S"]);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn path_resolved_program_is_not_broken() {
        let mut app = app_with(Some("powershell -NoProfile -Command exit"), None, false, None);
        app.broken = false;
        assert!(app.broken_reason().is_none(), "powershell ищется через PATH");
    }

    #[test]
    fn empty_command_is_safe() {
        let (exe, args) = split_command("   ");
        assert!(exe.as_os_str().is_empty());
        assert!(args.is_empty());
    }

    #[test]
    fn quiet_string_wins() {
        let app = app_with(
            Some(r#""C:\A\u.exe" /i"#),
            Some(r#""C:\A\u.exe" /q"#),
            false,
            None,
        );
        let (_, args) = app.uninstall_argv().unwrap();
        assert_eq!(args, vec!["/q"]);
    }

    #[test]
    fn msi_uses_product_code_and_quiet_flag() {
        let app = app_with(None, None, true, Some("{12345678-1234-1234-1234-123456789012}"));
        let (exe, args) = app.uninstall_argv().unwrap();
        assert!(exe.to_string_lossy().to_lowercase().ends_with("msiexec.exe"));
        assert_eq!(args[0], "/x");
        assert!(args[1].starts_with('{'));
        assert!(args.contains(&"REBOOT=ReallySuppress".to_string()));
    }

    #[test]
    fn plain_command_is_used_when_nothing_else() {
        let app = app_with(Some(r#""C:\B\remove.exe""#), None, false, None);
        let (exe, args) = app.uninstall_argv().unwrap();
        assert_eq!(exe, PathBuf::from(r"C:\B\remove.exe"));
        assert!(args.is_empty());
    }

    #[test]
    fn product_code_detected_from_key() {
        assert_eq!(
            product_code_from_key(
                r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{11111111-2222-3333-4444-555555555555}"
            )
            .as_deref(),
            Some("{11111111-2222-3333-4444-555555555555}")
        );
        assert!(product_code_from_key(r"HKLM\SOFTWARE\...\Uninstall\Notepad++").is_none());
    }

    #[test]
    fn arguments_keep_their_quotes() {
        // The old split_whitespace turned this into four wrong arguments.
        assert_eq!(
            split_args_windows(r#"/S --dir "C:\Program Files\App" /norestart"#),
            vec!["/S", "--dir", r"C:\Program Files\App", "/norestart"]
        );
        // A path with spaces passed as one argument, not three.
        assert_eq!(
            split_args_windows(r#""C:\My Apps\a b.exe" helper"#),
            vec![r"C:\My Apps\a b.exe", "helper"]
        );
        // Empty arguments exist and must survive.
        assert_eq!(split_args_windows(r#"/x "" /q"#), vec!["/x", "", "/q"]);
        assert!(split_args_windows("   ").is_empty());
    }

    #[test]
    fn origin_separates_machine_from_user_entries() {
        let mut app = app_with(None, None, false, None);
        assert_eq!(app.origin(), AppOrigin::Machine);
        app.key_path = r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\X".into();
        assert_eq!(app.origin(), AppOrigin::User);
        // The 32-bit view of the machine key is still a machine entry.
        app.key_path = r"HKLM\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\X".into();
        assert_eq!(app.origin(), AppOrigin::Machine);
    }

    #[test]
    fn bare_names_are_mapped_to_real_system_tools_or_refused() {
        // msiexec exists on every Windows; the mapped path must be absolute.
        let path = bare_tool("MsiExec.exe").expect("msiexec должен находиться");
        assert!(path.is_absolute(), "{}", path.display());
        // Something unknown is not run through PATH.
        assert!(bare_tool("totally-unknown-tool").is_none());
        let app = app_with(Some("totally-unknown-tool /q"), None, false, None);
        assert!(resolve_launch(&app).is_err());
    }

    #[test]
    fn a_missing_uninstaller_is_refused_before_launch() {
        let app = app_with(Some(r#""C:\No Such Folder\uninst.exe" /S"#), None, false, None);
        match resolve_launch(&app) {
            Err(why) => assert!(why.contains("не найден"), "{why}"),
            Ok((exe, _)) => panic!("запуск не должен был разрешиться: {}", exe.display()),
        }
    }

    #[test]
    fn exit_codes_have_separate_meanings() {
        assert!(UninstallOutcome::Removed.ok());
        assert!(UninstallOutcome::AlreadyGone.ok());
        assert!(UninstallOutcome::RebootRequired.ok());
        assert!(!UninstallOutcome::Failed("x".into()).ok());
        assert!(!UninstallOutcome::Refused("x".into()).ok());
        assert!(UninstallOutcome::RebootRequired.text().contains("перезапуск"));
        assert!(UninstallOutcome::AlreadyGone.text().contains("уже"));
    }

    #[test]
    fn enumeration_returns_something_on_windows() {
        let apps = enumerate();
        // Every Windows has at least a few programs; the list must be sorted.
        assert!(apps.len() > 3, "найдено программ: {}", apps.len());
        let mut sorted = apps.clone();
        sorted.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        assert_eq!(apps[0].name.to_lowercase(), sorted[0].name.to_lowercase());
        for a in apps.iter().take(50) {
            assert!(!a.name.contains('\\'), "мусор в имени: {}", a.name);
        }
    }
}
