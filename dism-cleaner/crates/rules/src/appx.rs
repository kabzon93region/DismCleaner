//! AppX packages ("Управление Appx").
//!
//! Primary source is the AppX cmdlets; a registry-based fallback is used when
//! PowerShell is unavailable or blocked (verified on a locked-down profile).
//!
//! Enumeration is delegated to the AppX cmdlets, because the native path
//! (`Windows.Management.Deployment.PackageManager` + `AppxAllUserStore`) needs a
//! WinRT/COM layer that is not worth writing for a read-only list. The original
//! used those interfaces directly; a native implementation is the planned
//! upgrade (see docs/14-m5-appx.md).
//!
//! Removal also goes through `Remove-AppxPackage`: it uses the same AppX APIs,
//! does not touch CBS, and therefore works even when DISM is broken.

use std::path::PathBuf;

/// One installed AppX package.
#[derive(Debug, Clone)]
pub struct AppxPackage {
    pub name: String,
    pub full_name: String,
    pub version: String,
    pub architecture: String,
    pub is_framework: bool,
    pub publisher_id: String,
    pub location: String,
}

impl AppxPackage {
    /// Dependency package: removing it breaks the applications that use it.
    pub fn is_dependency(&self) -> bool {
        self.is_framework
    }

    /// Warning from the original UI, if this package is dangerous to remove.
    pub fn warning(&self) -> Option<&'static str> {
        critical_warning(&self.name)
    }
}

/// The three packages the original warns about (UI strings 0448, 0449, 0459).
pub fn critical_warning(name: &str) -> Option<&'static str> {
    let n = name.trim();
    if n.eq_ignore_ascii_case("Microsoft.WindowsStore") {
        return Some(
            crate::tr!("Без Магазина Windows нельзя будет скачивать и обновлять приложения Appx"),
        );
    }
    if n.eq_ignore_ascii_case("Microsoft.XboxIdentityProvider") {
        return Some(crate::tr!("Удаление может сделать Магазин Windows нерабочим"));
    }
    if n.eq_ignore_ascii_case("Microsoft.StorePurchaseApp") {
        return Some(crate::tr!("Удаление может сделать Магазин Windows нерабочим"));
    }
    None
}

/// Package names are `Name_Version_Arch_ResourceId_PublisherId` — only these
/// characters are legal, which also makes the name safe to pass to PowerShell.
pub fn is_valid_full_name(full_name: &str) -> bool {
    !full_name.is_empty()
        && full_name.len() < 300
        && full_name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-' | '+' | '~'))
}

/// Package family: `Name_PublisherId`, the part that survives a version update.
pub fn family_name(full_name: &str) -> Option<String> {
    let parts: Vec<&str> = full_name.split('_').collect();
    if parts.len() < 2 {
        return None;
    }
    let name = parts[0].trim();
    let publisher = parts[parts.len() - 1].trim();
    if name.is_empty() || publisher.is_empty() {
        return None;
    }
    Some(format!("{name}_{publisher}"))
}

/// A package named by a preset: the family (any version) or the exact build.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum PackageKey {
    /// `appx:Name_PublisherId` — this application, whatever version is installed.
    Family(String),
    /// `appx!Name_Version_Arch_ResourceId_PublisherId` — exactly this build.
    Exact(String),
}

impl PackageKey {
    /// Read one preset key. `appx-prov:` is not handled here: a package in the
    /// image is removed by a different operation, and the preset run reports it
    /// instead of guessing.
    pub fn parse(text: &str) -> Option<PackageKey> {
        let text = text.trim();
        if let Some(rest) = text.strip_prefix("appx!") {
            let full = rest.trim();
            if !is_valid_full_name(full) {
                return None;
            }
            return Some(PackageKey::Exact(full.to_string()));
        }
        let rest = text.strip_prefix("appx:")?;
        let family = rest.trim();
        let parts: Vec<&str> = family.split('_').collect();
        if parts.len() != 2 || parts[0].is_empty() || parts[1].is_empty() {
            return None;
        }
        if !family
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
        {
            return None;
        }
        Some(PackageKey::Family(family.to_string()))
    }

    /// Does this key name the package?
    pub fn matches(&self, package: &AppxPackage) -> bool {
        match self {
            PackageKey::Exact(full) => package.full_name.eq_ignore_ascii_case(full),
            PackageKey::Family(family) => family_name(&package.full_name)
                .map(|seen| seen.eq_ignore_ascii_case(family))
                .unwrap_or(false),
        }
    }
}

/// Packages matched by `keys`, each at most once, in the order Windows lists them.
pub fn match_keys<'a>(packages: &'a [AppxPackage], keys: &[PackageKey]) -> Vec<&'a AppxPackage> {
    let mut out: Vec<&AppxPackage> = Vec::new();
    for package in packages {
        if !keys.iter().any(|key| key.matches(package)) {
            continue;
        }
        if out
            .iter()
            .any(|seen| seen.full_name.eq_ignore_ascii_case(&package.full_name))
        {
            continue;
        }
        out.push(package);
    }
    out
}

/// Parse the delimited output of `appx_list.ps1`.
pub fn parse_records(text: &str) -> Vec<AppxPackage> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("ERR:") {
            continue;
        }
        let f: Vec<&str> = line.split('|').collect();
        if f.len() < 7 {
            continue;
        }
        let is_framework = f[4].trim().eq_ignore_ascii_case("true");
        if f[0].trim().is_empty() || f[1].trim().is_empty() {
            continue;
        }
        out.push(AppxPackage {
            name: f[0].trim().to_string(),
            full_name: f[1].trim().to_string(),
            version: f[2].trim().to_string(),
            architecture: f[3].trim().to_string(),
            is_framework,
            publisher_id: f[5].trim().to_string(),
            location: f[6].trim().to_string(),
        });
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out.dedup_by(|a, b| a.full_name.eq_ignore_ascii_case(&b.full_name));
    out
}

/// The listing script, ready to be passed as `-EncodedCommand`.
///
/// It is compiled into the program and handed to PowerShell as text. Writing it
/// to a file first (as this did) put a script in a folder the user can change,
/// and the elevated process then ran whatever was there by the time it started.
/// `all` is passed by setting `$args` inside the script, because an encoded
/// command takes no arguments.
fn encoded_script(all_users: bool) -> String {
    let text = if all_users {
        format!("$args = @('all')\n{SCRIPT}")
    } else {
        SCRIPT.to_string()
    };
    String::from_utf8_lossy(&crate::winapi::powershell_command(&text)).to_string()
}

const SCRIPT: &str = include_str!("../../../assets/appx_list.ps1");

fn powershell() -> PathBuf {
    let root = crate::winapi::windows_directory().to_string_lossy().to_string();
    PathBuf::from(root)
        .join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe")
}

/// List packages of the current user, or of every user when `all_users` is set.
pub fn list(all_users: bool) -> Result<Vec<AppxPackage>, String> {
    let ps = powershell();
    if !ps.exists() {
        return Err(crate::tr!("PowerShell не найден").to_string());
    }
    let encoded = encoded_script(all_users);
    let args = vec![
        "-NoProfile",
        "-NonInteractive",
        "-EncodedCommand",
        encoded.as_str(),
    ];
    let (code, output, timed_out) =
        crate::winapi::run_and_capture_with(&ps, &args, 120, crate::winapi::CREATE_NEW_CONSOLE_FLAG);
    if timed_out {
        return Err(crate::tr!("PowerShell не ответил за 2 минуты").to_string());
    }
    // A partial result is worse than none: the cmdlet can fail half way (for
    // example with UnauthorizedAccessException) and still print a few records,
    // which would make "unregistered folder" checks delete live payload.
    if output.lines().any(|l| l.trim_start().starts_with("ERRDIAG|")) {
        let err = output
            .lines()
            .find(|l| l.trim_start().starts_with("ERRDIAG|"))
            .map(|l| l.trim().to_string())
            .unwrap_or_else(|| crate::tr!("ошибка Appx-командлета").to_string());
        return Err(err);
    }
    let packages = parse_records(&output);
    if packages.is_empty() {
        let err = output
            .lines()
            .find(|l| l.trim_start().starts_with("ERRDIAG|"))
            .map(|l| l.trim().to_string());
        let tail: Vec<&str> = output
            .lines()
            .map(|l| l.trim())
            .filter(|l| !l.is_empty())
            .take(3)
            .collect();
        return Err(err.unwrap_or_else(|| {
            crate::tf!("пустой список приложений (код {0}), вывод: {1}", format!("{:}", code.map(|c| c.to_string()).unwrap_or_else(|| "?".into())), format!("{:}", tail.join(" / ")))
        }));
    }
    Ok(packages)
}

/// Remove one package for the current user.
pub fn remove(full_name: &str, timeout_secs: u64) -> Result<i32, String> {
    if !is_valid_full_name(full_name) {
        return Err(crate::tr!("недопустимое имя пакета").to_string());
    }
    let ps = powershell();
    let cmd = format!("Remove-AppxPackage -Package '{full_name}' -ErrorAction Stop");
    let (code, output, timed_out) = crate::winapi::run_and_capture(
        &ps,
        &["-NoProfile", "-NonInteractive", "-Command", &cmd],
        timeout_secs,
    );
    if timed_out {
        return Err(crate::tr!("удаление не завершилось за отведённое время").to_string());
    }
    if code == Some(0) {
        return Ok(0);
    }
    let tail = output
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or(crate::tr!("удаление не выполнено"))
        .trim()
        .to_string();
    Err(tail)
}

// ------------------------------------------------------------ registry path

/// Where the package list came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// AppX cmdlets through PowerShell (richer: users, signature, location).
    PowerShell,
    /// `AppModel\\Repository\\Packages` in the registry (works when PowerShell
    /// refuses, e.g. under a restricted profile).
    Registry,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Source::PowerShell => "Get-AppxPackage",
            Source::Registry => crate::tr!("реестр AppModel"),
        }
    }
}

const REG_ROOT: &str = r"HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";

/// Split `Name_Version_Arch_ResourceId_PublisherId`.
pub fn split_full_name(full_name: &str) -> (String, String, String) {
    let parts: Vec<&str> = full_name.split('_').collect();
    if parts.len() >= 4 {
        (
            parts[0].to_string(),
            parts[1].to_string(),
            parts[2].to_string(),
        )
    } else {
        (full_name.to_string(), String::new(), String::new())
    }
}

/// Pull `<DisplayName>` and `<Framework>` out of an `AppxManifest.xml`.
///
/// Store packages use `ms-resource:` indirection, which needs resource lookup;
/// such names are reported as `None` and the caller falls back to the package id.
pub fn parse_manifest(xml: &str) -> (Option<String>, bool) {
    let Ok(doc) = roxmltree::Document::parse(xml) else {
        return (None, false);
    };
    let mut display = None;
    let mut framework = false;
    for node in doc.descendants() {
        if !node.is_element() {
            continue;
        }
        match node.tag_name().name() {
            "DisplayName" if display.is_none() => {
                if let Some(text) = node.text() {
                    let text = text.trim();
                    if !text.is_empty() && !text.to_ascii_lowercase().starts_with("ms-resource:") {
                        display = Some(text.to_string());
                    }
                }
            }
            "Framework" => {
                framework = node
                    .text()
                    .map(|t| t.trim().eq_ignore_ascii_case("true"))
                    .unwrap_or(false);
            }
            _ => {}
        }
    }
    (display, framework)
}

fn read_manifest(location: &str) -> (Option<String>, bool) {
    if location.trim().is_empty() {
        return (None, false);
    }
    let path = std::path::Path::new(location).join("AppxManifest.xml");
    match std::fs::read_to_string(&path) {
        Ok(xml) => parse_manifest(&xml),
        Err(_) => (None, false),
    }
}

/// Read the package repository from the registry.
pub fn list_from_registry() -> Vec<AppxPackage> {
    let mut out = Vec::new();
    for full_name in crate::winapi::reg_subkeys(REG_ROOT) {
        let key = format!("{REG_ROOT}\\{full_name}");
        let location = crate::winapi::reg_string(&key, "PackageRootFolder").unwrap_or_default();
        let (name, version, arch) = split_full_name(&full_name);
        let (display, framework) = read_manifest(&location);
        out.push(AppxPackage {
            name: display.unwrap_or(name),
            full_name,
            version,
            architecture: arch,
            is_framework: framework,
            publisher_id: String::new(),
            location,
        });
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

/// List packages, preferring PowerShell and falling back to the registry.
pub fn list_with_source(all_users: bool) -> Result<(Vec<AppxPackage>, Source), String> {
    match list(all_users) {
        Ok(items) => Ok((items, Source::PowerShell)),
        Err(ps_error) => {
            let items = list_from_registry();
            if items.is_empty() {
                Err(ps_error)
            } else {
                Ok((items, Source::Registry))
            }
        }
    }
}

// ---------------------------------------------------------- provisioned

/// A package that Windows installs for every new user account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Provisioned {
    /// `Microsoft.WindowsCalculator_11.2210.0.0_neutral_~_8wekyb3d8bbwe`
    pub package_name: String,
    pub display_name: String,
    pub version: String,
    pub architecture: String,
    /// Where the payload sits in the image (`...\WindowsApps\...`).
    pub path: String,
}

impl Provisioned {
    /// The readable name, falling back to the package name.
    pub fn title(&self) -> &str {
        if self.display_name.trim().is_empty() {
            &self.package_name
        } else {
            &self.display_name
        }
    }
}

const PROVISIONED_SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
try {
    $items = Get-AppxProvisionedPackage -Online
    foreach ($p in $items) {
        $display = ''
        if ($null -ne $p.DisplayName) { $display = [string]$p.DisplayName }
        $display = $display -replace '\|', '/'
        ($display + '|' + $p.PackageName + '|' + $p.Version.ToString() + '|' + $p.Architecture.ToString() + '|' + $p.InstallLocation)
    }
} catch {
    $msg = $_.Exception.Message -replace '\|', '/'
    $type = $_.Exception.GetType().FullName -replace '\|', '/'
    Write-Output ("ERRDIAG|$msg|$type")
}
"#;

/// Parse the delimited output of the provisioning script.
pub fn parse_provisioned(text: &str) -> Vec<Provisioned> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("ERR:") || line.starts_with("ERRDIAG|") {
            continue;
        }
        let f: Vec<&str> = line.split('|').collect();
        if f.len() < 5 {
            continue;
        }
        let package_name = f[1].trim();
        if package_name.is_empty() || !is_valid_full_name(package_name) {
            continue;
        }
        // This cmdlet reports the architecture as a number; the package name
        // carries it as text (`_x64__`, `_neutral_`), which is readable.
        let (_, _, arch_from_name) = split_full_name(package_name);
        let architecture = if arch_from_name.is_empty() {
            f[3].trim().to_string()
        } else {
            arch_from_name
        };
        // The location usually points at the manifest; show the folder instead.
        let mut path = f[4].trim().to_string();
        for suffix in [r"\AppxMetadata\AppxBundleManifest.xml", r"\AppxManifest.xml"] {
            if let Some(cut) = path.rfind(suffix) {
                path.truncate(cut);
            }
        }
        out.push(Provisioned {
            display_name: f[0].trim().to_string(),
            package_name: package_name.to_string(),
            version: f[2].trim().to_string(),
            architecture,
            path,
        });
    }
    out.sort_by(|a, b| a.title().to_lowercase().cmp(&b.title().to_lowercase()));
    out
}

/// Provisioned packages of the image.
pub fn list_provisioned() -> Result<Vec<Provisioned>, String> {
    let ps = powershell();
    if !ps.exists() {
        return Err(crate::tr!("PowerShell не найден").to_string());
    }
    let encoded = crate::winapi::powershell_command(PROVISIONED_SCRIPT);
    let encoded = String::from_utf8_lossy(&encoded).to_string();
    let (code, output, timed_out) = crate::winapi::run_and_capture(
        &ps,
        &[
            "-NoProfile",
            "-NonInteractive",
            "-EncodedCommand",
            encoded.as_str(),
        ],
        180,
    );
    if timed_out {
        return Err(crate::tr!("PowerShell не ответил за 3 минуты").to_string());
    }
    if let Some(diag) = output
        .lines()
        .find(|l| l.trim_start().starts_with("ERRDIAG|"))
    {
        return Err(diag.trim().to_string());
    }
    let items = parse_provisioned(&output);
    if items.is_empty() {
        let tail: Vec<&str> = output
            .lines()
            .map(|l| l.trim())
            .filter(|l| !l.is_empty())
            .take(3)
            .collect();
        return Err(crate::tf!("пустой список предустановленных пакетов (код {0}), вывод: {1}", format!("{:}", code.map(|c| c.to_string()).unwrap_or_else(|| "?".into())), format!("{:}", tail.join(" / "))));
    }
    Ok(items)
}

/// How a package should be removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoveMode {
    /// Only the current user account loses the app.
    CurrentUser,
    /// Every account loses it, and a new account will not get it back.
    AllUsers,
    /// The payload is removed from the image; installed copies stay.
    Provisioned,
}

impl RemoveMode {
    pub fn label(self) -> &'static str {
        match self {
            RemoveMode::CurrentUser => crate::tr!("у текущего пользователя"),
            RemoveMode::AllUsers => crate::tr!("у всех пользователей"),
            RemoveMode::Provisioned => crate::tr!("из образа (для новых пользователей)"),
        }
    }
}

/// PowerShell script that removes one package in the given mode.
///
/// Returned as text so it can be tested without running anything.
pub fn remove_script(full_name: &str, mode: RemoveMode) -> Result<String, String> {
    if !is_valid_full_name(full_name) {
        return Err(crate::tr!("недопустимое имя пакета").to_string());
    }
    let script = match mode {
        RemoveMode::CurrentUser => format!(
            "$ErrorActionPreference='Stop'; Remove-AppxPackage -Package '{full_name}'"
        ),
        RemoveMode::AllUsers => crate::tf!("$ErrorActionPreference='Stop'; Remove-AppxPackage -Package '{0}' -AllUsers; try {{ Remove-AppxProvisionedPackage -Online -PackageName '{0}' }} catch {{ Write-Output ('WARN|провизия не удалена: ' + $_.Exception.Message) }}", format!("{:}", full_name)),
        RemoveMode::Provisioned => format!(
            "$ErrorActionPreference='Stop'; \
             Remove-AppxProvisionedPackage -Online -PackageName '{full_name}'"
        ),
    };
    Ok(script)
}

/// A `powershell.exe` step that runs `script`.
pub fn powershell_step(script: String, note: String) -> crate::dism_cli::Step {
    let encoded = crate::winapi::powershell_command(&script);
    crate::dism_cli::Step {
        program: powershell().to_string_lossy().to_string(),
        args: vec![
            "-NoProfile".to_string(),
            "-NonInteractive".to_string(),
            "-EncodedCommand".to_string(),
            String::from_utf8_lossy(&encoded).to_string(),
        ],
        note,
    }
}

/// Steps that remove one package in the given mode.
pub fn remove_steps(full_name: &str, display: &str, mode: RemoveMode) -> Result<Vec<crate::dism_cli::Step>, String> {
    let script = remove_script(full_name, mode)?;
    Ok(vec![powershell_step(
        script,
        crate::tf!("удалить {0} {1}", format!("{:}", display), format!("{:}", mode.label())),
    )])
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
Windows.PrintDialog|Windows.PrintDialog_6.2.1.0_neutral_neutral_cw5n1h2txyewy|6.2.1.0|Neutral|False|cw5n1h2txyewy|C:\\Windows\\PrintDialog
Microsoft.VCLibs.140.00|Microsoft.VCLibs.140.00_14.0.30704.0_x64__8wekyb3d8bbwe|14.0.30704.0|X64|True|8wekyb3d8bbwe|C:\\Program Files\\WindowsApps\\VCLibs
ERR: something went wrong
";

    #[test]
    fn parses_records_and_skips_errors() {
        let items = parse_records(SAMPLE);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].name, "Microsoft.VCLibs.140.00"); // sorted by name
        assert!(items[0].is_framework);
        assert_eq!(items[1].architecture, "Neutral");
        assert!(!items[1].is_framework);
    }

    #[test]
    fn rejects_malformed_lines() {
        assert!(parse_records("too|few|fields").is_empty());
        assert!(parse_records("|Full|1|X64|False|pub|C:\\x").is_empty());
        assert!(parse_records("").is_empty());
    }

    #[test]
    fn critical_packages_are_flagged() {
        assert!(critical_warning("Microsoft.WindowsStore").is_some());
        assert!(critical_warning("Microsoft.XboxIdentityProvider").is_some());
        assert!(critical_warning("Microsoft.StorePurchaseApp").is_some());
        assert!(critical_warning("Microsoft.Paint").is_none());
    }

    #[test]
    fn full_name_validation_blocks_injection() {
        assert!(is_valid_full_name("Microsoft.Paint_11.2306.0.0_neutral_~_8wekyb3d8bbwe"));
        assert!(is_valid_full_name("A_B_1.0_x64__pub"));
        assert!(!is_valid_full_name(""));
        assert!(!is_valid_full_name("x'; Remove-Item C:\\ -Recurse; '"));
        assert!(!is_valid_full_name("pkg with space"));
    }

    #[test]
    fn splits_package_full_name() {
        let (n, v, a) = split_full_name("Microsoft.VCLibs.140.00_14.0.33728.0_x64__8wekyb3d8bbwe");
        assert_eq!(n, "Microsoft.VCLibs.140.00");
        assert_eq!(v, "14.0.33728.0");
        assert_eq!(a, "x64");
        let (n2, v2, a2) = split_full_name("BrokenName");
        assert_eq!(n2, "BrokenName");
        assert!(v2.is_empty() && a2.is_empty());
    }

    #[test]
    fn manifest_display_name_and_framework() {
        let xml = r#"<Package><Properties>
            <DisplayName>Microsoft Visual C++ 2015 UWP Desktop Runtime Package</DisplayName>
            <Framework>true</Framework>
        </Properties></Package>"#;
        let (name, fw) = parse_manifest(xml);
        assert_eq!(name.as_deref(), Some("Microsoft Visual C++ 2015 UWP Desktop Runtime Package"));
        assert!(fw);
    }

    #[test]
    fn ms_resource_names_are_ignored() {
        let xml = r#"<Package><Properties><DisplayName>ms-resource://FilePicker/Resources/AppxManifest_DisplayName</DisplayName></Properties></Package>"#;
        let (name, fw) = parse_manifest(xml);
        assert!(name.is_none());
        assert!(!fw);
        // Broken XML must not panic.
        assert_eq!(parse_manifest("<oops"), (None, false));
    }

    #[test]
    fn registry_listing_works_without_powershell() {
        let items = list_from_registry();
        println!("из реестра: {} пакетов", items.len());
        assert!(!items.is_empty(), "реестр AppModel должен содержать пакеты");
        assert!(items.iter().all(|i| !i.full_name.is_empty()));
        assert!(items.iter().any(|i| !i.name.starts_with("Microsoft.") || i.is_framework) || items.len() > 5);
    }

    #[test]
    fn listing_returns_packages_on_windows() {
        match list(false) {
            Ok(items) => {
                println!("приложений: {}", items.len());
                assert!(!items.is_empty());
                assert!(items.iter().all(|i| is_valid_full_name(&i.full_name)));
            }
            Err(e) => println!("список недоступен: {e}"),
        }
    }

    const PROVISIONED: &str = "\
Microsoft.WindowsCalculator|Microsoft.WindowsCalculator_11.2210.0.0_neutral_~_8wekyb3d8bbwe|11.2210.0.0|Neutral|C:\\Windows\\WindowsApps\\Microsoft.WindowsCalculator_11.2210.0.0_neutral_~_8wekyb3d8bbwe\\AppxManifest.xml
|Microsoft.YourPhone_1.22092.127.0_x64__8wekyb3d8bbwe|1.22092.127.0|9|C:\\Windows\\WindowsApps\\YourPhone\\AppxMetadata\\AppxBundleManifest.xml
ERRDIAG|нет доступа|UnauthorizedAccessException
";

    #[test]
    fn parses_provisioned_packages() {
        let items = parse_provisioned(PROVISIONED);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].display_name, "Microsoft.WindowsCalculator");
        // The architecture comes from the package name, not from DISM's number.
        assert_eq!(items[0].architecture, "neutral");
        // An empty display name falls back to the package name.
        assert_eq!(
            items[1].title(),
            "Microsoft.YourPhone_1.22092.127.0_x64__8wekyb3d8bbwe"
        );
        assert_eq!(items[1].architecture, "x64");
        // The manifest suffix is trimmed, so the path is a folder.
        assert!(items[0]
            .path
            .ends_with("Microsoft.WindowsCalculator_11.2210.0.0_neutral_~_8wekyb3d8bbwe"));
        assert!(items[1].path.ends_with(r"WindowsApps\YourPhone"));
    }

    #[test]
    fn remove_scripts_differ_by_mode() {
        let name = "Microsoft.Paint_11.0.0.0_neutral_~_8wekyb3d8bbwe";
        let user = remove_script(name, RemoveMode::CurrentUser).unwrap();
        assert!(user.contains("Remove-AppxPackage -Package"));
        assert!(!user.contains("-AllUsers"));
        let all = remove_script(name, RemoveMode::AllUsers).unwrap();
        assert!(all.contains("-AllUsers"));
        assert!(all.contains("Remove-AppxProvisionedPackage"));
        let prov = remove_script(name, RemoveMode::Provisioned).unwrap();
        assert!(prov.contains("Remove-AppxProvisionedPackage"));
        assert!(!prov.contains("Remove-AppxPackage "));
    }

    #[test]
    fn removal_rejects_dangerous_names() {
        assert!(remove_script("x'; Remove-Item C:\\ -Recurse; '", RemoveMode::AllUsers).is_err());
        assert!(remove_script("", RemoveMode::CurrentUser).is_err());
    }

    #[test]
    fn the_listing_script_is_passed_as_text_not_as_a_file() {
        // Base64 of UTF-16, i.e. what `-EncodedCommand` accepts. The script
        // itself must be inside, so nothing is read from a writable folder.
        let plain = encoded_script(false);
        assert!(!plain.contains("appx_list.ps1"), "скрипт не должен ссылаться на файл");
        assert!(plain.chars().all(|c| c.is_ascii_alphanumeric() || "+/=".contains(c)));
        let all = encoded_script(true);
        assert_ne!(plain, all, "режим «все пользователи» должен отличаться");
    }

    #[test]
    fn script_is_not_written_next_to_the_program() {
        // Older builds left a script in the cache; remove it, then make sure
        // the current code does not create it again.
        let path = crate::winapi::writable_dir().join("appx_list.ps1");
        let _ = std::fs::remove_file(&path);
        let _ = encoded_script(false);
        assert!(!path.exists(), "скрипт снова пишется в изменяемую папку");
    }

    #[test]
    fn powershell_steps_hide_the_raw_script() {
        let step = powershell_step("Get-Date".to_string(), "тест".to_string());
        assert!(step.program.to_lowercase().ends_with("powershell.exe"));
        assert!(step.args.iter().any(|a| a == "-EncodedCommand"));
        // The visible line is decoded for the log, never raw base64.
        let text = step.text();
        assert!(text.contains("Get-Date"), "лог должен показывать скрипт: {text}");
        assert!(!text.contains("EncodedCommand"), "кодировка в лог не идёт: {text}");
    }
}

#[cfg(test)]
mod preset_key_tests {
    use super::*;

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
    fn a_family_key_matches_any_version_of_the_app() {
        let key = PackageKey::parse("appx:Microsoft.SkypeApp_kzf8qxf38zg5c").expect("ключ");
        assert!(key.matches(&package("Microsoft.SkypeApp_15.1.0.0_x64__kzf8qxf38zg5c")));
        assert!(key.matches(&package("Microsoft.SkypeApp_15.60.0.0_x64__kzf8qxf38zg5c")));
        assert!(!key.matches(&package("Microsoft.OtherApp_1.0.0.0_x64__kzf8qxf38zg5c")));
    }

    #[test]
    fn an_exact_key_matches_one_build_only() {
        let key = PackageKey::parse(
            "appx!Microsoft.SkypeApp_15.1.0.0_x64__kzf8qxf38zg5c",
        )
        .expect("ключ");
        assert!(key.matches(&package("Microsoft.SkypeApp_15.1.0.0_x64__kzf8qxf38zg5c")));
        assert!(!key.matches(&package("Microsoft.SkypeApp_15.60.0.0_x64__kzf8qxf38zg5c")));
    }

    #[test]
    fn malformed_or_foreign_keys_are_refused() {
        assert!(PackageKey::parse("Microsoft.SkypeApp").is_none());
        assert!(PackageKey::parse("appx:").is_none());
        assert!(PackageKey::parse("appx:NoPublisher").is_none());
        assert!(PackageKey::parse("appx!bad name").is_none());
        assert!(PackageKey::parse("program:HKLM\\X").is_none());
        // A provisioned package is a different operation, handled by the caller.
        assert!(PackageKey::parse("appx-prov:Microsoft.A").is_none());
    }

    #[test]
    fn keys_match_each_package_once() {
        let packages = [
            package("Microsoft.SkypeApp_15.1.0.0_x64__kzf8qxf38zg5c"),
            package("Microsoft.OtherApp_1.0.0.0_x64__abc"),
        ];
        let keys = [
            PackageKey::Family("Microsoft.SkypeApp_kzf8qxf38zg5c".into()),
            PackageKey::Exact("Microsoft.SkypeApp_15.1.0.0_x64__kzf8qxf38zg5c".into()),
        ];
        let matched = match_keys(&packages, &keys);
        assert_eq!(matched.len(), 1, "два ключа — один пакет");
        assert_eq!(matched[0].name, "Microsoft.SkypeApp");
    }

    #[test]
    fn a_removed_version_matches_nothing() {
        let packages = [package("Microsoft.SkypeApp_15.60.0.0_x64__kzf8qxf38zg5c")];
        let keys = [PackageKey::Exact("Microsoft.SkypeApp_15.1.0.0_x64__kzf8qxf38zg5c".into())];
        assert!(match_keys(&packages, &keys).is_empty());
    }

    #[test]
    fn family_name_uses_the_first_and_last_segments() {
        assert_eq!(
            family_name("Microsoft.WindowsStore_12107.1.0.0_neutral_~_8wekyb3d8bbwe").as_deref(),
            Some("Microsoft.WindowsStore_8wekyb3d8bbwe")
        );
        assert_eq!(family_name("broken"), None);
    }
}