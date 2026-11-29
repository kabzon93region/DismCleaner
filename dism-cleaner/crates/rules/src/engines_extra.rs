// Native cleanup engines that need whole-system knowledge.
//
// This file is compiled into `engines` as a child module: the dispatcher in
// `engines.rs` calls these functions, so every engine stays behind the same
// measure/execute contract.
//
// Behaviour of every engine was checked against the original binaries
// (`vendor/program/Dism++x64.exe`, `Config/amd64/NCleaner.dll`) decompiled with
// Ghidra; see `docs/19-missing-engines.md`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::actions::{self, Ctx, Outcome};
use crate::appx;
use crate::winapi;

/// `NCSRPointOnlineCleanup` — restore points.
///
/// Original behaviour (decompiled, NCleaner.dll): measure asks VSS for the space
/// used by shadow copies and subtracts 512 MB; execute deletes **all** snapshots
/// and then creates a fresh restore point named "After Cleanup By Dism++".
pub fn restore_points(ctx: &Ctx, dry_run: bool) -> Outcome {
    let mut out = Outcome::default();
    if !image_allows_cleanup(ctx) {
        out.notes
            .push(crate::tr!("система не подходит для очистки точек восстановления").into());
        return out;
    }

    let (used, count, notes) = winapi::shadow_copy_usage();
    out.notes.extend(notes);
    out.files = count;
    // The original hides the first 512 MB of a shadow storage area.
    const HIDDEN: u64 = 512 * 1024 * 1024;
    let reportable = used.saturating_sub(HIDDEN);

    if dry_run {
        // Shadow copies live on the system drive; say so instead of leaving the
        // bytes without a disk.
        out.add_bytes_at(&expand(ctx, "%SystemDrive%\\"), reportable);
        out.notes.push(crate::tf!("точек восстановления: {0}, занято {1}", format!("{:}", count), format!("{:}", crate::human_bytes(used))));
        if used > 0 && reportable == 0 {
            out.notes
                .push(crate::tr!("меньше 512 МБ — как и оригинал, объём не показывается").into());
        }
        return out;
    }

    if count == 0 && used < HIDDEN {
        out.notes.push(crate::tr!("точек восстановления нет").into());
        return out;
    }

    let (ok, msg) = winapi::shadow_copy_delete_all();
    if !ok {
        out.errors += 1;
        out.notes.push(msg);
        return out;
    }
    out.add_bytes_at(&expand(ctx, "%SystemDrive%\\"), reportable);
    out.dirs = count;
    out.notes
        .push(crate::tf!("удалено точек восстановления: {0}", format!("{:}", count)));

    // The original always leaves a fresh restore point behind.
    match winapi::create_restore_point("After Cleanup By Dism++") {
        Ok(()) => out
            .notes
            .push(crate::tr!("создана новая точка восстановления «After Cleanup By Dism++»").into()),
        Err(e) => {
            out.errors += 1;
            out.notes.push(e);
        }
    }
    out
}

/// `DismCompactOs` — CompactOS (WOF compression of system files).
///
/// The original compresses files itself through WOF and sets
/// `HKLM\SYSTEM\Setup\Compact`. `compact.exe /CompactOS:always` is the supported
/// way to reach exactly the same state, so it is used here.
pub fn compact_os(ctx: &Ctx, dry_run: bool) -> Outcome {
    let mut out = Outcome::default();
    let compact = expand(ctx, "%SystemRoot%\\System32\\compact.exe");
    if !compact.exists() {
        out.notes.push(crate::tr!("compact.exe не найден").into());
        out.errors += 1;
        return out;
    }
    if !wof_available(ctx) {
        out.notes
            .push(crate::tr!("драйвер WOF (wof.sys) не найден — сжатие недоступно").into());
        return out;
    }

    if dry_run {
        out.size_unknown = true;
        out.notes.push(
            crate::tr!("объём заранее неизвестен: Windows не сообщает его без сжатия; после сжатия он измеряется по приросту свободного места")
                .into(),
        );
        return out;
    }

    let drive = expand(ctx, "%SystemDrive%\\");
    let before = winapi::free_space(&drive);
    let (code, text, timed_out) = winapi::run_and_capture(
        &compact,
        &["/CompactOS:always", "/Q"],
        3600,
    );
    if timed_out {
        out.errors += 1;
        out.notes.push(crate::tr!("compact.exe не завершился за час").into());
        return out;
    }
    if code != Some(0) {
        out.errors += 1;
        let hint = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
        out.notes.push(crate::tf!("compact.exe вернул код {0} — {1}", format!("{:}", code.map(|c| c.to_string()).unwrap_or_else(|| "?".into())), format!("{:}", hint.trim())));
        return out;
    }
    out.notes.push(crate::tr!("система сжата (CompactOS включён)").into());
    if let (Some(a), Some(b)) = (before, winapi::free_space(&drive)) {
        if b > a {
            out.add_bytes_at(&drive, b - a);
        }
    }
    out
}

/// `NCCorruptedAppXOnlineCleanup` — packages whose payload is gone or damaged.
///
/// Decompiled original: it walks every user's packages and removes those whose
/// status field is zero (payload broken); removal goes through `DismRemoveAppx`.
/// Here "broken" means: the package is registered, but its install folder or
/// `AppxManifest.xml` is missing — the exact failure the plugin documents.
pub fn corrupted_appx(ctx: &Ctx, dry_run: bool) -> Outcome {
    let mut out = Outcome::default();
    if !image_allows_cleanup(ctx) {
        out.notes.push(crate::tr!("система не подходит для этой очистки").into());
        return out;
    }
    let (packages, source) = match appx::list_with_source(true) {
        Ok(v) => v,
        Err(e) => {
            out.errors += 1;
            out.notes.push(crate::tf!("список Appx недоступен: {0}", format!("{:}", e)));
            return out;
        }
    };

    let mut broken: Vec<&appx::AppxPackage> = Vec::new();
    let mut unknown = 0usize;
    for p in &packages {
        match classify_package(p) {
            PackageState::Ok => {}
            PackageState::Broken => broken.push(p),
            PackageState::Unknown => unknown += 1,
        }
    }
    out.notes.push(crate::tf!("пакетов: {0}, повреждённых: {1} (источник: {2})", format!("{:}", packages.len()), format!("{:}", broken.len()), format!("{:}", source.label())));
    if unknown > 0 {
        out.notes.push(crate::tf!("у {0} пакетов не удалось определить каталог установки", format!("{:}", unknown)));
    }

    if broken.is_empty() {
        return out;
    }

    if dry_run {
        for p in &broken {
            let path = Path::new(&p.location);
            out.add_bytes_at(path, dir_size(path));
            out.files += 1;
        }
        for p in broken.iter().take(3) {
            out.notes.push(crate::tf!("повреждён: {0}", format!("{:}", p.full_name)));
        }
        return out;
    }

    for p in broken {
        if (ctx.cancel)() {
            out.notes.push(crate::tr!("отменено пользователем").into());
            break;
        }
        match appx::remove(&p.full_name, 300) {
            Ok(_) => {
                out.files += 1;
                out.notes.push(crate::tf!("удалён: {0}", format!("{:}", p.full_name)));
            }
            Err(e) => {
                out.errors += 1;
                out.notes.push(format!("{}: {e}", p.full_name));
            }
        }
    }
    out
}

enum PackageState {
    Ok,
    Broken,
    Unknown,
}

fn classify_package(p: &appx::AppxPackage) -> PackageState {
    if p.location.trim().is_empty() {
        return PackageState::Unknown;
    }
    let dir = Path::new(&p.location);
    if !dir.exists() {
        return PackageState::Broken;
    }
    let has_manifest = dir.join("AppxManifest.xml").exists();
    let in_windows_apps = p.location.to_lowercase().contains("\\windowsapps\\");
    if in_windows_apps && !has_manifest {
        return PackageState::Broken;
    }
    if has_manifest {
        return PackageState::Ok;
    }
    // Sparse packages (Edge, Teams) keep their files outside WindowsApps and
    // legitimately have no manifest next to the reported folder.
    PackageState::Unknown
}

/// `DismAppxsCleanup` — stale AppX payload that no user has registered.
///
/// The package folders under `%ProgramFiles%\WindowsApps` are compared with the
/// registered package list. Folders that no user has registered are leftovers of
/// removed applications; old *registered* versions are left to Windows itself
/// (removing them behind the deployment service is not safe).
pub fn stale_appx(ctx: &Ctx, dry_run: bool) -> Outcome {
    let mut out = Outcome::default();
    let root = expand(ctx, "%ProgramFiles%\\WindowsApps");
    if !root.exists() {
        out.notes.push(crate::tr!("каталог WindowsApps не найден").into());
        return out;
    }
    let packages = match appx::list_with_source(true) {
        Ok((p, _)) => p,
        Err(e) => {
            out.errors += 1;
            out.notes.push(crate::tf!("список Appx недоступен: {0}", format!("{:}", e)));
            return out;
        }
    };
    // A one-package answer means the enumeration broke: deleting "unregistered"
    // folders then would wipe the payload of installed applications.
    if packages.len() < 5 {
        out.notes.push(crate::tf!("список пакетов недостоверен ({0}) — правило пропущено", format!("{:}", packages.len())));
        return out;
    }
    let registered: HashSet<String> = packages
        .iter()
        .map(|p| p.full_name.to_lowercase())
        .collect();

    let mut stale: Vec<(PathBuf, u64)> = Vec::new();
    let entries = match std::fs::read_dir(&root) {
        Ok(e) => e,
        Err(e) => {
            out.errors += 1;
            out.notes
                .push(crate::tf!("не удалось прочитать {0}: {1}", format!("{:}", root.display()), format!("{:}", e)));
            return out;
        }
    };
    for entry in entries.flatten() {
        if (ctx.cancel)() {
            break;
        }
        let path = entry.path();
        let meta = match std::fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(_) => continue,
        };
        // Reparse points are the package payload of registered packages.
        if meta.file_type().is_symlink() || !meta.is_dir() {
            continue;
        }
        let name = match path.file_name().and_then(|n| n.to_str()) {
            Some(n) => n,
            None => continue,
        };
        if name.starts_with('$') || name.starts_with('.') {
            continue;
        }
        // Windows uses this folder while a package is being removed.
        if name.eq_ignore_ascii_case("deleted") {
            continue;
        }
        let lower = name.to_lowercase();
        if registered.contains(&lower) {
            continue;
        }
        // Resource packages (`…_split.language-…`, `…_split.scale-…`) belong to
        // an installed application and are registered through their parent.
        if lower.contains("_split.") {
            continue;
        }
        if staged_for_any_user(&lower) {
            continue;
        }
        if !path.join("AppxManifest.xml").exists() {
            continue;
        }
        if actions::is_protected(&path, ctx.protect) {
            continue;
        }
        let size = actions::measure_tree(&path);
        stale.push((path, size));
    }

    out.notes.push(crate::tf!("папок без регистрации: {0} (всего пакетов: {1})", format!("{:}", stale.len()), format!("{:}", packages.len())));

    if dry_run {
        for (path, size) in &stale {
            out.add_bytes_at(path, *size);
            out.files += 1;
            if out.notes.len() < 8 {
                if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                    out.notes.push(crate::tf!("лишняя папка: {0}", format!("{:}", name)));
                }
            }
        }
        return out;
    }

    // Deleting package folders behind the deployment service breaks resource
    // packages and updates, so this engine only reports what it found and points
    // the user at the Appx tab, where packages are removed through Windows.
    out.notes.push(
        crate::tr!("удаление папок Appx не выполняется: пакеты удаляются службой развёртывания (вкладка «Приложения Appx»), иначе ломаются ресурсы и обновления")
            .into(),
    );
    out
}

/// Is the package staged for some user (HKLM `AppxAllUserStore\Applications`)?
fn staged_for_any_user(full_name_lower: &str) -> bool {
    const ROOT: &str = r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Appx\AppxAllUserStore\Applications";
    crate::winapi::reg_subkeys(ROOT)
        .iter()
        .any(|k| k.eq_ignore_ascii_case(full_name_lower))
}

/// `DismDriverCleanup` — third-party driver packages that no device uses.
///
/// Installed packages come from `pnputil /enum-drivers`; the set that is actually
/// bound to devices comes from `Win32_PnPSignedDriver`. A package in the first
/// set but not in the second is stale. Removal never forces: `pnputil` refuses
/// when the package is still needed.
pub fn driver_cleanup(ctx: &Ctx, dry_run: bool) -> Outcome {
    let mut out = Outcome::default();
    let packages = winapi::driver_packages();
    if packages.is_empty() {
        out.notes
            .push(crate::tr!("pnputil не вернул список драйверов — правило пропущено").into());
        return out;
    }
    let in_use = match winapi::device_inf_paths() {
        Some(v) => v,
        None => {
            out.errors += 1;
            out.notes.push(
                crate::tr!("не удалось получить список используемых драйверов — удаление отключено").into(),
            );
            return out;
        }
    };
    let used: HashSet<String> = in_use.iter().cloned().collect();

    let mut stale: Vec<(String, String, String)> = Vec::new();
    for (published, original, provider, class, _version) in &packages {
        if !published.to_lowercase().starts_with("oem") {
            continue;
        }
        if used.contains(&published.to_lowercase()) {
            continue;
        }
        // Драйверы, подписанные Microsoft, лучше не трогать.
        if provider.to_lowercase().contains("microsoft") {
            continue;
        }
        stale.push((published.clone(), original.clone(), class.clone()));
    }

    out.notes.push(crate::tf!("пакетов драйверов: {0}, не используются устройствами: {1}", format!("{:}", packages.len()), format!("{:}", stale.len())));
    for (inf, original, class) in stale.iter().take(5) {
        out.notes.push(format!("{inf} ({original}, {class})"));
    }

    if dry_run {
        out.files = stale.len() as u64;
        out.size_unknown = true;
        out.notes.push(
            crate::tr!("объём заранее неизвестен: размер пакета в хранилище драйверов не сообщается").into(),
        );
        return out;
    }

    for (inf, _original, _class) in &stale {
        if (ctx.cancel)() {
            out.notes.push(crate::tr!("отменено пользователем").into());
            break;
        }
        match winapi::driver_delete(inf) {
            Ok(()) => {
                out.files += 1;
                out.notes.push(crate::tf!("удалён пакет {0}", format!("{:}", inf)));
            }
            Err(e) => {
                out.errors += 1;
                out.notes.push(format!("{inf}: {e}"));
            }
        }
    }
    out
}

/// `DismHardLinkMerge` — merge identical files into NTFS hard links.
///
/// Decompiled original walks the Windows folder (skipping `Boot`, `Users`,
/// `Recovery`, `System Volume Information`), hashes files and links identical
/// ones. Doing that across the whole Windows tree on a live system is dangerous,
/// so this implementation is limited to `WinSxS`, only handles files of at least
/// 128 KB, compares the bytes before touching anything, and replaces a duplicate
/// atomically through a temporary link.
pub fn hardlink_merge(ctx: &Ctx, dry_run: bool) -> Outcome {
    let mut out = Outcome::default();
    let root = expand(ctx, "%SystemRoot%\\WinSxS");
    if !root.exists() {
        out.notes.push(crate::tr!("каталог WinSxS не найден").into());
        return out;
    }

    // Cap the walk: WinSxS holds hundreds of thousands of files and a full pass
    // takes many minutes on a spinning disk.
    const FILE_LIMIT: u64 = 60_000;
    let mut by_size: HashMap<u64, Vec<PathBuf>> = HashMap::new();
    let mut scanned = 0u64;
    collect_files(&root, 128 * 1024, &mut by_size, &mut scanned, ctx.cancel, FILE_LIMIT);
    let mut groups = 0u64;
    let mut planned: Vec<(PathBuf, PathBuf, u64)> = Vec::new();
    for (_size, files) in by_size.iter() {
        if files.len() < 2 {
            continue;
        }
        groups += 1;
        // Первый файл группы становится источником.
        let source = &files[0];
        for candidate in files.iter().skip(1).take(50) {
            if (ctx.cancel)() {
                break;
            }
            if same_content(source, candidate) {
                planned.push((source.clone(), candidate.clone(), file_len(candidate)));
            }
        }
    }

    out.notes.push(crate::tf!("просмотрено файлов: {0}, групп одинакового размера: {1}, пар на объединение: {2}", format!("{:}", scanned), format!("{:}", groups), format!("{:}", planned.len())));

    if planned.is_empty() {
        return out;
    }

    if dry_run {
        for (_, candidate, size) in &planned {
            out.add_bytes_at(candidate, *size);
        }
        out.files = planned.len() as u64;
        out.notes.push(crate::tf!("объединение не выполнялось: режим оценки, пар: {0}", format!("{:}", planned.len())));
        return out;
    }

    // A real pass is allowed only from a cleanup run that the user confirmed on
    // this risky rule (expert level). Every pair is verified byte by byte above
    // and replaced atomically by `link_replacing`: on any failure the original
    // file stays in place, and a refused pair is reported, not retried.
    let mut merged = 0u64;
    for (source, candidate, size) in &planned {
        if (ctx.cancel)() {
            out.notes.push(crate::tr!("отменено пользователем").into());
            break;
        }
        match link_replacing(source, candidate) {
            Ok(()) => {
                out.add_bytes_at(candidate, *size);
                out.files += 1;
                merged += 1;
            }
            Err(reason) => out.fail_generic(crate::tr!("объединение"), candidate, &reason),
        }
    }
    out.notes.push(crate::tf!("объединено пар: {0}", format!("{:}", merged)));
    out
}
fn file_len(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

fn collect_files(
    dir: &Path,
    min_size: u64,
    by_size: &mut HashMap<u64, Vec<PathBuf>>,
    scanned: &mut u64,
    cancel: &dyn Fn() -> bool,
    limit: u64,
) {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        if cancel() || *scanned >= limit {
            return;
        }
        let path = entry.path();
        let meta = match std::fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(_) => continue,
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            collect_files(&path, min_size, by_size, scanned, cancel, limit);
            continue;
        }
        let size = meta.len();
        if size < min_size {
            continue;
        }
        *scanned += 1;
        by_size.entry(size).or_default().push(path);
    }
}

fn same_content(a: &Path, b: &Path) -> bool {
    use std::io::Read;
    let (mut fa, mut fb) = match (std::fs::File::open(a), std::fs::File::open(b)) {
        (Ok(x), Ok(y)) => (x, y),
        _ => return false,
    };
    let mut buf_a = vec![0u8; 64 * 1024];
    let mut buf_b = vec![0u8; 64 * 1024];
    loop {
        let na = match fa.read(&mut buf_a) {
            Ok(n) => n,
            Err(_) => return false,
        };
        let nb = match fb.read(&mut buf_b) {
            Ok(n) => n,
            Err(_) => return false,
        };
        if na != nb {
            return false;
        }
        if na == 0 {
            return true;
        }
        if buf_a[..na] != buf_b[..nb] {
            return false;
        }
    }
}

/// Replace `candidate` with a hard link to `source` without ever losing data:
/// the link is created under a temporary name first, then moved over the target.
fn link_replacing(source: &Path, candidate: &Path) -> Result<(), String> {
    let tmp = candidate.with_extension("dismpp-link");
    let _ = std::fs::remove_file(&tmp);
    if !winapi::create_hard_link(&tmp, source) {
        return Err(crate::tr!("не удалось создать жёсткую ссылку").into());
    }
    // MoveFileEx with REPLACE_EXISTING keeps the data safe if anything fails.
    let from = winapi::to_wide(&tmp.to_string_lossy());
    let to = winapi::to_wide(&candidate.to_string_lossy());
    const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x8;
    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
    }
    let ok = unsafe {
        MoveFileExW(
            from.as_ptr(),
            to.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok == 0 {
        let _ = std::fs::remove_file(&tmp);
        return Err(crate::tr!("не удалось заменить файл ссылкой").into());
    }
    Ok(())
}

fn expand(ctx: &Ctx, raw: &str) -> PathBuf {
    ctx.probe.expand(raw)
}

/// Whole recursions are only meaningful on a normal online Windows.
fn image_allows_cleanup(_ctx: &Ctx) -> bool {
    let flags = winapi::image_flags();
    // Bit 0 is the "online" flag the original tests in `DismGetSystemInfoBySession`.
    flags & 1 != 0
}

fn wof_available(ctx: &Ctx) -> bool {
    expand(ctx, "%SystemRoot%\\System32\\drivers\\wof.sys").exists()
}

/// Recursive size of a directory, `0` when it is unreadable.
fn dir_size(dir: &Path) -> u64 {
    if !dir.is_dir() {
        return 0;
    }
    actions::measure_tree(dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appx::AppxPackage;
    use crate::cond::SysProbe;
    use crate::model::Ver;
    use crate::actions::Policy;

    /// Probe that maps `%SystemRoot%` to a temporary directory, so engines
    /// which walk the system tree can be tested without touching Windows.
    struct TempProbe {
        root: PathBuf,
    }

    impl SysProbe for TempProbe {
        fn os_version(&self) -> Ver {
            Ver([10, 0, 19045, 0])
        }
        fn image_flags(&self) -> u32 {
            1
        }
        fn arch(&self) -> u32 {
            9
        }
        fn reg_key_exists(&self, _key: &str) -> bool {
            false
        }
        fn reg_value(&self, _key: &str, _value: Option<&str>) -> Option<(u32, String)> {
            None
        }
        fn file_exists(&self, path: &Path) -> bool {
            path.exists()
        }
        fn file_version(&self, _path: &Path) -> Option<Ver> {
            None
        }
        fn service_start_type(&self, _name: &str) -> Option<u32> {
            None
        }
        fn expand(&self, raw: &str) -> PathBuf {
            PathBuf::from(raw.replace("%SystemRoot%", &self.root.to_string_lossy()))
        }
    }

    fn work_dir(tag: &str) -> PathBuf {
        let dir = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .join(format!("dismpp-engine-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn package(location: &str) -> AppxPackage {
        AppxPackage {
            name: "Test.Package".into(),
            full_name: "Test.Package_1.0.0.0_x64__abc".into(),
            version: "1.0.0.0".into(),
            architecture: "x64".into(),
            is_framework: false,
            publisher_id: "abc".into(),
            location: location.into(),
        }
    }

    #[test]
    fn package_with_payload_is_healthy() {
        let dir = work_dir("appx-ok");
        std::fs::write(dir.join("AppxManifest.xml"), "<Package/>").unwrap();
        assert!(matches!(
            classify_package(&package(&dir.to_string_lossy())),
            PackageState::Ok
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn package_without_payload_is_broken() {
        // Registered folder under WindowsApps that has no manifest.
        let dir = work_dir("appx-broken");
        let payload = dir.join("WindowsApps").join("Test.Package_1.0.0.0_x64__abc");
        std::fs::create_dir_all(&payload).unwrap();
        assert!(matches!(
            classify_package(&package(&payload.to_string_lossy())),
            PackageState::Broken
        ));
        // Missing folder is broken as well.
        let gone = dir.join("WindowsApps").join("Gone_1.0.0.0_x64__abc");
        assert!(matches!(
            classify_package(&package(&gone.to_string_lossy())),
            PackageState::Broken
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn package_outside_windows_apps_is_unknown() {
        // Sparse packages (Edge, Teams) keep files elsewhere and have no
        // manifest next to the reported folder: never call those broken.
        let dir = work_dir("appx-unknown");
        let external = dir.join("Edge").join("Application");
        std::fs::create_dir_all(&external).unwrap();
        assert!(matches!(
            classify_package(&package(&external.to_string_lossy())),
            PackageState::Unknown
        ));
        // No location at all is unknown too.
        assert!(matches!(
            classify_package(&package("")),
            PackageState::Unknown
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn same_content_compares_bytes() {
        let dir = work_dir("content");
        let a = dir.join("a.bin");
        let b = dir.join("b.bin");
        let c = dir.join("c.bin");
        std::fs::write(&a, vec![7u8; 200_000]).unwrap();
        std::fs::write(&b, vec![7u8; 200_000]).unwrap();
        std::fs::write(&c, vec![8u8; 200_000]).unwrap();
        assert!(same_content(&a, &b));
        assert!(!same_content(&a, &c));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn link_replacing_keeps_content_and_creates_link() {
        let dir = work_dir("link");
        let source = dir.join("source.bin");
        let target = dir.join("target.bin");
        std::fs::write(&source, b"payload").unwrap();
        std::fs::write(&target, b"payload").unwrap();

        link_replacing(&source, &target).expect("замена должна пройти");

        assert_eq!(std::fs::read(&target).unwrap(), b"payload");
        // A hard link means a write through one name is visible through the other.
        std::fs::write(&target, b"updated").unwrap();
        assert_eq!(std::fs::read(&source).unwrap(), b"updated");
        // No temporary file is left behind.
        assert!(!dir.join("target.dismpp-link").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Two identical files above the 128 KB threshold inside a fake WinSxS.
    fn hardlink_tree(tag: &str) -> PathBuf {
        let dir = work_dir(tag);
        let root = dir.join("WinSxS");
        std::fs::create_dir_all(root.join("a")).unwrap();
        std::fs::create_dir_all(root.join("b")).unwrap();
        std::fs::write(root.join("a").join("first.bin"), vec![0x5Au8; 200 * 1024]).unwrap();
        std::fs::write(root.join("b").join("second.bin"), vec![0x5Au8; 200 * 1024]).unwrap();
        dir
    }

    fn temp_ctx<'a>(dir: &'a Path, probe: &'a TempProbe) -> Ctx<'a> {
        let _ = dir;
        Ctx {
            probe,
            protect: &[],
            cancel: &|| false,
            policy: Policy::REPORT_ONLY,
            allow_mutations: true,
        }
    }

    #[test]
    fn hardlink_merge_estimate_does_not_link_files() {
        let dir = hardlink_tree("hardlink-estimate");
        let probe = TempProbe { root: dir.clone() };
        let ctx = temp_ctx(&dir, &probe);

        let out = hardlink_merge(&ctx, true);

        assert_eq!(out.errors, 0, "оценка не должна давать ошибок");
        assert_eq!(out.files, 1, "пара должна быть найдена");
        assert_eq!(out.bytes, 200 * 1024);
        // A dry run must not link: truncating the candidate leaves the source whole.
        std::fs::write(dir.join("WinSxS").join("b").join("second.bin"), b"short").unwrap();
        assert_eq!(
            std::fs::metadata(dir.join("WinSxS").join("a").join("first.bin"))
                .unwrap()
                .len(),
            200 * 1024
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hardlink_merge_replaces_verified_pair() {
        let dir = hardlink_tree("hardlink-run");
        let probe = TempProbe { root: dir.clone() };
        let ctx = temp_ctx(&dir, &probe);

        let out = hardlink_merge(&ctx, false);

        assert_eq!(out.errors, 0, "ошибки: {:?}", out.failures);
        assert_eq!(out.files, 1, "одна пара объединена");
        assert_eq!(out.bytes, 200 * 1024);
        let source = dir.join("WinSxS").join("a").join("first.bin");
        let target = dir.join("WinSxS").join("b").join("second.bin");
        std::fs::write(&target, b"updated").unwrap();
        assert_eq!(std::fs::read(&source).unwrap(), b"updated");
        assert!(!dir
            .join("WinSxS")
            .join("b")
            .join("second.dismpp-link")
            .exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}