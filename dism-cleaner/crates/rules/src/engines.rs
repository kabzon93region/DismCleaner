//! Native cleanup engines — the counterpart of `Custom` actions in `Data.xml`.
//!
//! Each engine has the two-phase contract the original documents: measure
//! (`dry_run`) and execute. Engines that are not implemented return `None`, and
//! the rule is reported as "нужен движок" instead of silently doing nothing.
//!
//! The engines that need whole-system knowledge (restore points, CompactOS,
//! Appx, drivers, hard links) live in `engines_extra` and are re-exported here.

use std::path::PathBuf;

use crate::actions::{self, Ctx, Outcome};
use crate::winapi;

pub use super::engines_extra::{
    compact_os, corrupted_appx, driver_cleanup, hardlink_merge, restore_points, stale_appx,
};

/// Engines this build can actually run.
pub const KNOWN_ENGINES: &[&str] = &[
    "NCWinEventLogOnlineCleanup",
    "NCInstallerFolderCleanup",
    "NCDOCacheOnlineCleanup",
    "NCPackageCacheFolderCleanup",
    "NCVSPackageCacheCleanup",
    "DismComponentCleanup",
    "NCSRPointOnlineCleanup",
    "NCCorruptedAppXOnlineCleanup",
    "DismAppxsCleanup",
    "DismDriverCleanup",
    "DismCompactOs",
    "DismHardLinkMerge",
];

/// Engines the original has, but this build does not implement yet.
pub const PLANNED_ENGINES: &[&str] = &[];

pub fn is_known(name: &str) -> bool {
    KNOWN_ENGINES.iter().any(|e| *e == name)
}

/// Run one engine. `None` means "unknown engine".
///
/// `flags` is the raw `Flags="…"` attribute of the `<Custom>` action; the
/// original passes bit 0 as "use ResetBase" for the component cleanup.
pub fn run(name: &str, flags: Option<&str>, ctx: &Ctx, dry_run: bool) -> Option<Outcome> {
    let out = match name {
        "NCWinEventLogOnlineCleanup" => event_logs(ctx, dry_run),
        "DismComponentCleanup" => component_cleanup(flags, ctx, dry_run),
        "NCInstallerFolderCleanup" => installer_orphans(ctx, dry_run),
        "NCDOCacheOnlineCleanup" => dirs_engine(&docache_dirs(ctx), ctx, dry_run),
        "NCPackageCacheFolderCleanup" => dirs_engine(&package_cache_dirs(ctx), ctx, dry_run),
        "NCVSPackageCacheCleanup" => dirs_engine(&vs_cache_dirs(ctx), ctx, dry_run),
        "NCSRPointOnlineCleanup" => restore_points(ctx, dry_run),
        "NCCorruptedAppXOnlineCleanup" => corrupted_appx(ctx, dry_run),
        "DismAppxsCleanup" => stale_appx(ctx, dry_run),
        "DismDriverCleanup" => driver_cleanup(ctx, dry_run),
        "DismCompactOs" => compact_os(ctx, dry_run),
        "DismHardLinkMerge" => hardlink_merge(ctx, dry_run),
        _ => return None,
    };
    Some(out)
}

fn expand(ctx: &Ctx, raw: &str) -> PathBuf {
    ctx.probe.expand(raw)
}

// ------------------------------------------------------------------ event logs

/// `%SystemRoot%\System32\winevt\Logs` — the physical log files.
fn event_logs(ctx: &Ctx, dry_run: bool) -> Outcome {
    let mut out = Outcome::default();
    let dir = winapi::event_log_dir().or_else(|| {
        let p = expand(ctx, "%SystemRoot%\\System32\\winevt\\Logs");
        p.exists().then_some(p)
    });
    let Some(dir) = dir else {
        out.notes.push(crate::tr!("каталог журналов не найден").into());
        return out;
    };

    // Measure before clearing: open logs still report their on-disk size.
    let files = winapi::files_with_ext(&dir, &[".evtx"]);
    let total: u64 = files
        .iter()
        .map(|f| std::fs::metadata(f).map(|m| m.len()).unwrap_or(0))
        .sum();
    out.add_bytes_at(&dir, total);
    out.files = files.len() as u64;

    if dry_run {
        return out;
    }

    let channels = winapi::enumerate_event_channels();
    if channels.is_empty() {
        out.notes.push(crate::tr!("каналы событий не перечислены").into());
        return out;
    }
    let mut cleared = 0u64;
    let mut failed = 0u64;
    for ch in &channels {
        if (ctx.cancel)() {
            out.notes.push(crate::tr!("отменено").into());
            break;
        }
        // Analytic/debug channels cannot be cleared; that is expected.
        if winapi::clear_event_log(ch) {
            cleared += 1;
        } else {
            failed += 1;
        }
    }
    out.notes.push(crate::tf!("каналов очищено {0}, недоступно {1}", format!("{:}", cleared), format!("{:}", failed)));
    // Report bytes as freed only when something was actually cleared.
    if cleared == 0 {
        out.clear_bytes();
    }
    if failed > 20 {
        out.notes.push(crate::tr!("много недоступных каналов — нужны права администратора").into());
    }
    out
}

// ------------------------------------------------- WinSxS component store

/// `Flags="#1"` means "use ResetBase" (makes installed updates permanent).
fn flag_bit(flags: Option<&str>, bit: u32) -> bool {
    let raw = flags.unwrap_or("").trim().trim_start_matches('#');
    u32::from_str_radix(raw, 16)
        .map(|v| v & bit != 0)
        .unwrap_or(false)
}

/// Component store cleanup.
///
/// Estimation is intentionally *not* attempted: the only way to learn the
/// reclaimable size is the undocumented CBS analysis the original used, and
/// parsing DISM text is language dependent. Instead the freed space is measured
/// as the difference of free disk space before and after.
fn component_cleanup(flags: Option<&str>, ctx: &Ctx, dry_run: bool) -> Outcome {
    let mut out = Outcome::default();
    let dism = expand(ctx, "%SystemRoot%\\System32\\Dism.exe");
    if !dism.exists() {
        out.notes.push(crate::tr!("Dism.exe не найден").into());
        return out;
    }

    if dry_run {
        out.size_unknown = true;
        out.notes.push(
            crate::tr!("объём заранее неизвестен: DISM не сообщает его без очистки; запустите очистку").into(),
        );
        return out;
    }

    let mut args: Vec<&str> = vec!["/Online", "/Cleanup-Image", "/StartComponentCleanup"];
    let reset_base = flag_bit(flags, 1);
    if reset_base {
        args.push("/ResetBase");
    }
    out.notes.push(crate::tf!("запуск DISM /StartComponentCleanup{0}", format!("{:}", if reset_base { " /ResetBase" } else { "" })));

    let before = winapi::free_space(&expand(ctx, "%SystemDrive%\\"));
    let started = std::time::Instant::now();
    // Component cleanup legitimately takes a long while.
    let (code, text, timed_out) = winapi::run_and_capture(&dism, &args, 3600);
    let secs = started.elapsed().as_secs();
    if timed_out {
        out.errors += 1;
        out.notes.push(crate::tr!("DISM не завершился за час и был остановлен").into());
        return out;
    }
    let ok = matches!(code, Some(0));
    if !ok {
        out.errors += 1;
        let hint = code
            .and_then(winapi::hresult_hint)
            .unwrap_or(crate::tr!("неизвестная ошибка"));
        out.notes.push(crate::tf!("DISM завершился с кодом {0} — {1}", format!("{:}", code.map(|c| format!("0x{:08X}", c as u32))
                .unwrap_or_else(|| "?".into())), format!("{:}", hint)));
        // A failed run usually tells nothing to the user; keep one ASCII line.
        if let Some(line) = text
            .lines()
            .find(|l| l.to_ascii_lowercase().contains("error"))
        {
            out.notes.push(line.trim().to_string());
        }
        return out;
    }

    out.notes
        .push(crate::tf!("DISM сообщил об успехе за {0} с", format!("{:}", secs)));

    // Report freed space as the delta of free disk space.
    if let (Some(a), Some(b)) = (before, winapi::free_space(&expand(ctx, "%SystemDrive%\\"))) {
        if b > a {
            out.add_bytes_at(&expand(ctx, "%SystemDrive%\\"), b - a);
        }
    }
    out
}

// ------------------------------------------------------- installer orphans

/// Files in `%SystemRoot%\Installer` that no installed MSI product references.
///
/// Only `.msi` files are considered: patches (`.msp`) need their own product
/// enumeration and are left untouched on purpose.
///
/// The rule estimates and never deletes. Deleting here means "this file belongs
/// to no product", which is only true if the product list is complete — and the
/// list is built from one user's view of `MsiEnumProductsW`: a package installed
/// for another account, a product whose `LocalPackage` cannot be read, or an
/// enumeration that stops early all look exactly like "no product needs it".
/// A wrong guess breaks every future repair and uninstall of that program, so
/// the file stays and the rule only reports what it sees.
fn installer_orphans(ctx: &Ctx, _dry_run: bool) -> Outcome {
    let mut out = Outcome::default();
    let dir = expand(ctx, "%SystemRoot%\\Installer");
    if !dir.exists() {
        out.notes.push(crate::tr!("каталог Installer не найден").into());
        return out;
    }
    let inventory = winapi::msi_inventory();
    if inventory.packages.is_empty() {
        out.notes
            .push(crate::tr!("MSI не вернул список продуктов — правило пропущено").into());
        return out;
    }
    let mut orphans: Vec<PathBuf> = Vec::new();
    for file in winapi::files_with_ext(&dir, &[".msi"]) {
        let path = winapi::normalize_path(&file.to_string_lossy());
        if !inventory.packages.iter().any(|k| *k == path) {
            orphans.push(file);
        }
    }
    let mut bytes = 0u64;
    for file in &orphans {
        bytes += actions::measure_tree(file);
    }
    out.add_bytes_at(&dir, bytes);
    out.files += orphans.len() as u64;
    out.notes.push(crate::tf!("не занято ни одним продуктом: {0} файлов ({1}). Удаление не выполняется: список продуктов неполон по определению ({2})", format!("{:}", orphans.len()), format!("{:}", crate::human_bytes(bytes)), format!("{:}", if inventory.complete {
            crate::tr!("но пакеты могли быть установлены другим пользователем").to_string()
        } else {
            crate::tf!("перечисление прервалось, {0} записей без пути к пакету", format!("{:}", inventory.unreadable))
        })));
    out
}

/// May the Installer rule delete anything at all?
///
/// No. The product list is one user's view of the machine and may be partial,
/// so "no product references this file" is not something this program can
/// prove. The rule reports and stops; a future version needs a machine-wide,
/// verified inventory (all users, all contexts) before this can return true.
pub fn installer_may_delete(_inventory: &winapi::MsiInventory) -> bool {
    false
}
// ------------------------------------------------------- directory engines

fn docache_dirs(ctx: &Ctx) -> Vec<PathBuf> {
    [
        "%SystemRoot%\\SoftwareDistribution\\DeliveryOptimization",
        "%ProgramData%\\Microsoft\\Network\\Downloader",
        "%ProgramData%\\Microsoft\\Windows\\DeliveryOptimization",
        "%SystemRoot%\\ServiceProfiles\\NetworkService\\AppData\\Local\\Microsoft\\Windows\\DeliveryOptimization",
    ]
    .iter()
    .map(|p| expand(ctx, p))
    .collect()
}

fn package_cache_dirs(ctx: &Ctx) -> Vec<PathBuf> {
    [
        "%ProgramData%\\Package Cache",
        "%SystemRoot%\\Downloaded Installations",
    ]
    .iter()
    .map(|p| expand(ctx, p))
    .collect()
}

fn vs_cache_dirs(ctx: &Ctx) -> Vec<PathBuf> {
    [
        "%ProgramData%\\Microsoft\\VisualStudio\\Packages",
        "%ProgramData%\\Microsoft\\VisualStudio\\Setup",
    ]
    .iter()
    .map(|p| expand(ctx, p))
    .collect()
}

fn dirs_engine(dirs: &[PathBuf], ctx: &Ctx, dry_run: bool) -> Outcome {
    let mut out = Outcome::default();
    let existing: Vec<PathBuf> = dirs.iter().filter(|d| d.exists()).cloned().collect();
    if existing.is_empty() {
        out.notes.push(crate::tr!("каталоги не найдены").into());
        return out;
    }
    if dry_run {
        for d in &existing {
            if (ctx.cancel)() {
                break;
            }
            let (bytes, files) = actions::measure_tree_counts(d);
            out.add_bytes_at(d, bytes);
            out.files += files;
        }
        return out;
    }
    let o = actions::dirs_outcome(&existing, ctx, false);
    out.merge(o);
    out
}

/// Human-readable engine status for the UI.
pub fn status(name: &str) -> &'static str {
    if is_known(name) {
        crate::tr!("реализован")
    } else if PLANNED_ENGINES.iter().any(|e| *e == name) {
        crate::tr!("в плане (M2/M7)")
    } else {
        crate::tr!("неизвестен")
    }
}

/// Which engine names a rule needs that this build cannot run.
pub fn missing_engines(item: &crate::model::CleanItem) -> Vec<String> {
    item.custom_engines()
        .into_iter()
        .filter(|e| !is_known(e))
        .collect()
}

/// Can this rule run here at all (после учёта реализованных движков)?
pub fn is_runnable(item: &crate::model::CleanItem) -> bool {
    item.scans.iter().any(|s| {
        s.actions.iter().any(|a| match a {
            crate::model::Action::Custom { proc_name, .. } => is_known(proc_name),
            crate::model::Action::Unsupported { .. } => false,
            _ => true,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cond::MockProbe;

    #[test]
    fn installer_rule_never_deletes_whatever_the_inventory_says() {
        // A complete list is not proof either: another account may hold the
        // product, and the file may be needed for its next repair.
        let complete = winapi::MsiInventory {
            packages: vec![r"c:\windows\installer\a.msi".to_string()],
            complete: true,
            unreadable: 0,
        };
        let partial = winapi::MsiInventory {
            packages: vec![r"c:\windows\installer\a.msi".to_string()],
            complete: false,
            unreadable: 3,
        };
        assert!(!installer_may_delete(&complete));
        assert!(!installer_may_delete(&partial));
        assert!(!installer_may_delete(&winapi::MsiInventory::default()));
    }

    #[test]
    fn known_engines_are_registered_and_runnable() {
        for e in KNOWN_ENGINES {
            assert!(is_known(e), "{e} должен считаться реализованным");
            assert_eq!(status(e), "реализован");
        }
    }

    #[test]
    fn planned_engines_are_not_known_yet() {
        for e in PLANNED_ENGINES {
            assert!(!is_known(e), "{e} пока не реализован");
            assert!(status(e).starts_with("в плане"));
        }
        // Sanity: the two lists must not overlap.
        for e in PLANNED_ENGINES {
            assert!(!KNOWN_ENGINES.contains(e));
        }
    }

    #[test]
    fn flag_bit_reads_hex_value() {
        assert!(flag_bit(Some("#1"), 1));
        assert!(!flag_bit(Some("#2"), 1));
        assert!(flag_bit(Some("1"), 1));
        assert!(!flag_bit(None, 1));
        assert!(!flag_bit(Some(""), 1));
    }

    #[test]
    fn component_cleanup_estimate_is_instant_and_honest() {
        let probe = MockProbe::default();
        let cancel = || false;
        let ctx = Ctx {
            probe: &probe,
            protect: &[],
            cancel: &cancel,
            allow_mutations: true,
            policy: crate::actions::Policy::REPORT_ONLY,
        };
        let o = run("DismComponentCleanup", Some("#1"), &ctx, true).expect("engine exists");
        // Estimation must never spawn DISM (it takes minutes).
        assert_eq!(o.bytes, 0);
        assert!(o.notes.iter().any(|n| n.contains("неизвестен")), "{o:?}");
    }

    #[test]
    fn unknown_engine_returns_none() {
        let probe = MockProbe::default();
        let cancel = || false;
        let ctx = Ctx {
            probe: &probe,
            protect: &[],
            cancel: &cancel,
            allow_mutations: true,
            policy: crate::actions::Policy::REPORT_ONLY,
        };
        assert!(run("NoSuchEngine", None, &ctx, true).is_none());
    }

    #[test]
    fn event_log_engine_measures_without_deleting() {
        let probe = MockProbe::default();
        let cancel = || false;
        let ctx = Ctx {
            probe: &probe,
            protect: &[],
            cancel: &cancel,
            allow_mutations: true,
            policy: crate::actions::Policy::REPORT_ONLY,
        };
        let o = run("NCWinEventLogOnlineCleanup", None, &ctx, true).expect("engine exists");
        // The folder exists on every Windows install; size may be 0 in WinPE.
        assert!(o.errors == 0, "измерение не должно давать ошибок");
    }

    /// Probe whose paths never resolve, to test the "nothing found" path.
    struct NoSysProbe;
    impl crate::cond::SysProbe for NoSysProbe {
        fn os_version(&self) -> crate::model::Ver {
            crate::model::Ver([10, 0, 19045, 0])
        }
        fn image_flags(&self) -> u32 {
            1
        }
        fn arch(&self) -> u32 {
            9
        }
        fn reg_key_exists(&self, _k: &str) -> bool {
            false
        }
        fn reg_value(&self, _k: &str, _v: Option<&str>) -> Option<(u32, String)> {
            None
        }
        fn file_exists(&self, _p: &std::path::Path) -> bool {
            false
        }
        fn file_version(&self, _p: &std::path::Path) -> Option<crate::model::Ver> {
            None
        }
        fn service_start_type(&self, _n: &str) -> Option<u32> {
            None
        }
        fn expand(&self, raw: &str) -> std::path::PathBuf {
            std::path::PathBuf::from(format!("C:\\__dismpp_nope__\\{raw}"))
        }
    }

    #[test]
    fn directory_engines_report_missing_folders_gracefully() {
        let probe = NoSysProbe;
        let cancel = || false;
        let ctx = Ctx {
            probe: &probe,
            protect: &[],
            cancel: &cancel,
            allow_mutations: true,
            policy: crate::actions::Policy::REPORT_ONLY,
        };
        for e in ["NCPackageCacheFolderCleanup", "NCVSPackageCacheCleanup", "NCDOCacheOnlineCleanup"] {
            let o = run(e, None, &ctx, true).expect("engine exists");
            assert_eq!(o.bytes, 0, "{e}");
            assert!(o.notes.iter().any(|n| n.contains("не найдены")), "{e}: {o:?}");
        }
    }
}
