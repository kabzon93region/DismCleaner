//! Console installer for Dism+++.
//!
//! ```text
//! dism-installer.exe install   [--dir "C:\DismCleaner"] [--dry-run] [--silent]
//! dism-installer.exe uninstall [--dry-run] [--silent]
//! dism-installer.exe status
//! ```
//!
//! What it does, in order, for `install`:
//!
//! 1. reads the list of program files next to itself and refuses to continue when
//!    the program files are not there;
//! 2. refuses a folder that an ordinary user could change, or a folder that
//!    belongs to another install record;
//! 3. creates the target folder and gives it the access list that makes it an
//!    "installed" copy: administrators and SYSTEM may change it, ordinary users
//!    may read and run it, and nothing is inherited from a weak parent folder;
//! 4. copies the program files;
//! 5. writes the install record, so Windows lists the program in «Программы и
//!    компоненты» and its own removal command works;
//! 6. reads the folder back through the same check the program uses at startup
//!    and says plainly whether the result is an installed copy or not.
//!
//! Per-user data (presets, journals, logs) lives in `%LOCALAPPDATA%\DismCleaner`
//! and neither install nor uninstall touches it.
//!
//! `--dry-run` prints the same plan and changes nothing; it also works without
//! administrator rights, which is how the install can be inspected before it runs.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use dism_app::install::{self, WindowsFacts};
use dism_app::installer::{self, Record, TargetState};

const EXIT_FAIL: i32 = 2;
const EXIT_REFUSED: i32 = 3;

fn main() {
    dism_rules::i18n::init_for_exe(&dism_app::settings::language());
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(run(&args));
}

fn run(args: &[String]) -> i32 {
    let first = args.first().map(String::as_str).unwrap_or("--help");
    let command = first.to_ascii_lowercase();
    let dry_run = args.iter().any(|arg| arg == "--dry-run");
    let silent = args.iter().any(|arg| arg == "--silent");
    match command.as_str() {
        "--help" | "-h" | "help" | "" => {
            help();
            0
        }
        "install" => install(args, dry_run, silent),
        "uninstall" | "remove" => uninstall(args, dry_run, silent),
        "status" => status(),
        "verify" => verify(args),
        other => {
            println!("{}", dism_rules::tf!("Неизвестная команда: {0}", format!("{:}", other)));
            println!();
            help();
            EXIT_FAIL
        }
    }
}

fn help() {
    println!("{}", dism_rules::tr!("Установщик Dism+++"));
    println!();
    println!("{}", dism_rules::tr!("  dism-installer install   [--dir <папка>] [--dry-run] [--silent] [--no-record] [--no-shortcut]"));
    println!("  dism-installer uninstall [--dry-run] [--silent] [--no-record] [--no-shortcut]");
    println!("{}", dism_rules::tr!("  dism-installer verify    [--dir <папка>] [--sums <файл>]"));
    println!("  dism-installer status");
    println!();
    println!("{}", dism_rules::tr!("Без --dir программа ставится в «Program Files\\DismCleaner»."));
    println!("{}", dism_rules::tr!("Второй вариант — C:\\DismCleaner: dism-installer install --dir C:\\DismCleaner"));
    println!();
    println!("{}", dism_rules::tr!("Нужны права администратора (кроме --dry-run и status)."));
    println!("{}", dism_rules::tr!("--no-record — не писать запись об установке (для проверки без следов)."));
    println!("{}", dism_rules::tr!("--no-shortcut — не создавать ярлыки в меню «Пуск» и на рабочем столе."));
    println!("{}", dism_rules::tr!("--ignore-hashes — не сверять файлы с SHA256SUMS.txt (не рекомендуется)."));
    println!("{}", dism_rules::tr!("Наборы и журналы пользователя лежат отдельно, в %LOCALAPPDATA%\\DismCleaner,"));
    println!("{}", dism_rules::tr!("и при удалении программы не удаляются."));
}

fn arg_value(args: &[String], name: &str) -> Option<String> {
    let index = args.iter().position(|arg| arg == name)?;
    args.get(index + 1).cloned()
}

fn source_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

fn install_rights_ok(elevated: bool, integrity: u32) -> bool {
    // Program Files needs a full high-integrity administrator token. A process
    // can carry the administrator flag but still run at low integrity when it
    // was started from an untrusted folder, and then every write is denied.
    elevated && integrity >= 0x2000
}

fn elevated_or_refuse() -> bool {
    let elevated = dism_rules::winapi::is_elevated();
    let integrity = dism_rules::winapi::integrity_level();
    if install_rights_ok(elevated, integrity) {
        return true;
    }
    if elevated {
        // A folder such as a project, network or removable disk can make
        // Windows start the process with a low integrity level. The
        // administrator flag is still set, so `net session` and this check
        // pass, but writing to Program Files is denied by the kernel.
        println!("{}", dism_rules::tr!("Windows запустила установщик с ограниченным доступом (низкий уровень целостности), поэтому запись в Program Files невозможна даже от администратора."));
        println!("{}", dism_rules::tr!("Скопируйте всю папку программы на локальный диск C: (например, в папку C:/DismCleaner-setup) и запустите установщик оттуда."));
    } else {
        println!("{}", dism_rules::tr!("Нужны права администратора: закройте это окно и запустите установщик"));
        println!("{}", dism_rules::tr!("через «Запуск.cmd» или правой кнопкой → «Запуск от имени администратора»."));
    }
    false
}

fn install(args: &[String], dry_run: bool, silent: bool) -> i32 {
    let no_record = args.iter().any(|arg| arg == "--no-record");
    let no_shortcut = args.iter().any(|arg| arg == "--no-shortcut");
    let ignore_hashes = args.iter().any(|arg| arg == "--ignore-hashes");
    let source = source_dir();
    let target = match arg_value(args, "--dir") {
        Some(dir) if !dir.trim().is_empty() => absolute(Path::new(dir.trim())),
        _ => installer::default_target(),
    };
    let files = match installer::manifest(&source) {
        Ok(files) => files,
        Err(error) => {
            println!("{}", dism_rules::tf!("Установка невозможна: {0}", format!("{:}", error)));
            return EXIT_REFUSED;
        }
    };
    let size_kb = installer::size_kb(&source, &files);
    // A release folder carries SHA256SUMS.txt. If it does, the files must match it
    // before anything is written: a damaged or swapped download stops here.
    let sums = read_sums(&source);
    if let Some(sums) = &sums {
        if ignore_hashes {
            println!("{}", dism_rules::tr!("Контрольные суммы: пропущены (--ignore-hashes)."));
        } else {
            let report = installer::verify_files(&source, sums);
            if !report.ok() {
                println!("{}", dism_rules::tr!("Отказ: файлы программы не совпали с SHA256SUMS.txt:"));
                for problem in report.problems.iter().take(10) {
                    println!("  {problem}");
                }
                if report.problems.len() > 10 {
                    println!("{}", dism_rules::tf!("  …и ещё {0}", format!("{:}", report.problems.len() - 10)));
                }
                println!();
                println!("{}", dism_rules::tr!("Скачайте программу заново. Если вы собрали её сами, пересоздайте"));
                println!("{}", dism_rules::tr!("контрольные суммы инструментом выпуска."));
                return EXIT_REFUSED;
            }
            println!("{}", dism_rules::tf!("  контрольные суммы: {0} файлов совпало", format!("{:}", report.checked)));
        }
    }
    let record_location =
        dism_rules::winapi::reg_string(installer::UNINSTALL_KEY, "InstallLocation")
            .map(PathBuf::from);
    let facts = WindowsFacts;
    let state = installer::target_state(&target, record_location.as_deref(), &facts);

    println!("{}", dism_rules::tr!("Установка Dism+++"));
    println!("{}", dism_rules::tf!("  откуда : {0}", format!("{:}", source.display())));
    println!("{}", dism_rules::tf!("  куда   : {0}", format!("{:}", target.display())));
    println!("{}", dism_rules::tf!("  файлов : {0} ({1} КиБ)", format!("{:}", files.len()), format!("{:}", size_kb)));
    match &state {
        TargetState::New => println!("{}", dism_rules::tr!("  папки ещё нет — будет создана")),
        TargetState::Upgrade => println!("{}", dism_rules::tr!("  здесь уже стоит эта программа — файлы будут заменены")),
        TargetState::Insecure(reason) => {
            println!("{}", dism_rules::tf!("Отказ: {0}", format!("{:}", reason)));
            println!();
            println!("{}", dism_rules::tr!("Выберите другую папку: --dir \"C:\\DismCleaner\"."));
            println!("{}", dism_rules::tr!("Папка, которую может изменить обычный пользователь, не годится:"));
            println!("{}", dism_rules::tr!("в ней программу сможет подменить кто угодно под этим пользователем."));
            return EXIT_REFUSED;
        }
    }
    if dry_run {
        println!();
        println!("{}", dism_rules::tr!("--dry-run: ничего не изменено. План выше — это и есть установка."));
        return 0;
    }
    if !elevated_or_refuse() {
        return EXIT_REFUSED;
    }
    if let Err(error) = std::fs::create_dir_all(&target) {
        println!("{}", dism_rules::tf!("Не удалось создать {0}: {1}", format!("{:}", target.display()), format!("{:}", error)));
        println!("{}", dism_rules::tr!("Скопируйте всю папку программы на локальный диск C: (например, в папку C:/DismCleaner-setup) и запустите установщик оттуда."));
        return EXIT_FAIL;
    }
    if let Err(error) = grant_access(&target) {
        println!("{}", dism_rules::tf!("Не удалось выдать права на папку: {0}", format!("{:}", error)));
        println!("{}", dism_rules::tr!("Без этого папка не станет защищённой, установка остановлена."));
        return EXIT_FAIL;
    }
    let mut copied = 0usize;
    let mut errors = 0usize;
    for relative in &files {
        let from = source.join(relative);
        let to = target.join(relative);
        if let Some(parent) = to.parent() {
            if let Err(error) = std::fs::create_dir_all(parent) {
                println!("{}", dism_rules::tf!("  {0}: не удалось создать папку: {1}", format!("{:}", relative.display()), format!("{:}", error)));
                errors += 1;
                continue;
            }
        }
        match std::fs::copy(&from, &to) {
            Ok(_) => copied += 1,
            Err(error) => {
                println!("  {}: {error}", relative.display());
                errors += 1;
            }
        }
    }
    if errors > 0 {
        println!("{}", dism_rules::tf!("Скопировано {0} файлов, ошибок {1}: установка неполная.", format!("{:}", copied), format!("{:}", errors)));
        return EXIT_FAIL;
    }
    if let Some(sums) = &sums {
        if !ignore_hashes {
            // Only the files this install copied: the checksum file may also cover
            // files that stay in the release folder (a launcher, for example).
            let copied_paths: Vec<String> = files
                .iter()
                .map(|path| path.to_string_lossy().replace('\\', "/"))
                .collect();
            let copied_sums: Vec<installer::SumEntry> = sums
                .iter()
                .filter(|entry| {
                    copied_paths
                        .iter()
                        .any(|path| path.eq_ignore_ascii_case(&entry.path))
                })
                .cloned()
                .collect();
            let report = installer::verify_files(&target, &copied_sums);
            if !report.ok() {
                println!("{}", dism_rules::tr!("Установленные файлы не совпали с контрольными суммами:"));
                for problem in &report.problems {
                    println!("  {problem}");
                }
                return EXIT_FAIL;
            }
            if !silent {
                println!("{}", dism_rules::tf!("Установленные файлы сверены с контрольными суммами ({0} файлов).", format!("{:}", report.checked)));
            }
        }
    }
    let version = env!("CARGO_PKG_VERSION").to_string();
    let record = Record {
        location: target.clone(),
        version: version.clone(),
        size_kb,
    };
    if no_record {
        if !silent {
            println!("{}", dism_rules::tr!("Запись об установке не пишется (--no-record)."));
        }
    } else if let Err(error) = write_record(&record, silent) {
        println!("{}", dism_rules::tf!("Файлы на месте, но запись об установке не записана: {0}", format!("{:}", error)));
        println!("{}", dism_rules::tr!("Windows не покажет программу в списке установленных."));
        return EXIT_FAIL;
    }
    if !no_shortcut {
        for shortcut in shortcuts(args) {
            match create_shortcut(&shortcut, &target.join("dism-cleaner.exe")) {
                Ok(()) => println!("{}", dism_rules::tf!("Ярлык: {0}", format!("{:}", shortcut.display()))),
                Err(error) => {
                    println!("{}", dism_rules::tf!("Ярлык не создан ({0}): {1}", format!("{:}", shortcut.display()), format!("{:}", error)));
                }
            }
        }
    }
    let place = install::classify(&target.join("dism-cleaner.exe"), &facts);
    println!();
    println!("{}", dism_rules::tf!("Установлено: {0} файлов в {1}", format!("{:}", copied), format!("{:}", target.display())));
    if no_record {
        println!("{}", dism_rules::tf!("Версия: {0}; запись об установке не создавалась.", format!("{:}", version)));
    } else {
        println!("{}", dism_rules::tf!("Версия: {0}; запись об установке создана.", format!("{:}", version)));
    }
    if place.may_change() {
        println!("{}", dism_rules::tr!("Режим: защищённая установка — изменения системы разрешены."));
    } else {
        println!("{}", dism_rules::tr!("Внимание: папка не стала защищённой, программа будет только смотреть."));
        println!("{}", dism_rules::tr!("Права, выданные установщиком, не применились — проверьте папку."));
    }
    if !silent {
        println!();
        println!("{}", dism_rules::tf!("Запустить: \"{0}\"", format!("{:}", target.join("dism-cleaner.exe").display())));
    }
    if place.may_change() {
        0
    } else {
        EXIT_FAIL
    }
}

/// Give administrators and SYSTEM full access, ordinary users read and run, and
/// drop inheritance so a weak parent folder cannot open the install again.
fn grant_access(target: &Path) -> Result<(), String> {
    let icacls = dism_rules::winapi::system32_exe("icacls.exe");
    let output = Command::new(&icacls)
        .arg(target)
        .arg("/inheritance:r")
        .arg("/grant:r")
        .arg("*S-1-5-32-544:(OI)(CI)F")
        .arg("/grant:r")
        .arg("*S-1-5-18:(OI)(CI)F")
        .arg("/grant:r")
        .arg("*S-1-5-32-545:(OI)(CI)RX")
        .creation_flags(dism_rules::winapi::CREATE_NO_WINDOW_FLAG)
        .output()
        .map_err(|error| dism_rules::tf!("не удалось запустить icacls: {0}", format!("{:}", error)))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(dism_rules::tf!("icacls вернул {0}: {1}", format!("{:}", output.status.code().unwrap_or(-1)), format!("{:}", String::from_utf8_lossy(&output.stdout).trim().to_string())))
    }
}

fn write_record(record: &Record, silent: bool) -> Result<(), String> {
    for value in record.values() {
        let type_name = if value.number { "REG_DWORD" } else { "REG_SZ" };
        let ty = dism_rules::winapi::reg_type_code(type_name)
            .ok_or_else(|| dism_rules::tf!("неизвестный тип значения {0}", format!("{:}", type_name)))?;
        let data = dism_rules::winapi::encode_reg_data(ty, &value.data);
        dism_rules::winapi::reg_write(
            installer::UNINSTALL_KEY,
            Some(&value.name),
            ty,
            &data,
            dism_rules::model::RegOp::Set,
            None,
            false,
        )
        .map_err(|code| dism_rules::tf!("{0}: код {1}", format!("{:}", value.name), format!("{:}", code)))?;
    }
    if !silent {
        println!("{}", dism_rules::tf!("Запись об установке: {0}", format!("{:}", installer::UNINSTALL_KEY)));
    }
    Ok(())
}

fn uninstall(args: &[String], dry_run: bool, silent: bool) -> i32 {
    let no_record = args.iter().any(|arg| arg == "--no-record");
    let no_shortcut = args.iter().any(|arg| arg == "--no-shortcut");
    let record_location =
        dism_rules::winapi::reg_string(installer::UNINSTALL_KEY, "InstallLocation")
            .map(PathBuf::from);
    let explicit = arg_value(args, "--dir").map(|dir| absolute(Path::new(dir.trim())));
    let Some(target) = record_location.clone().or(explicit) else {
        println!("{}", dism_rules::tr!("Программа не установлена: записи об установке нет."));
        return EXIT_REFUSED;
    };
    println!("{}", dism_rules::tr!("Удаление Dism+++"));
    println!("{}", dism_rules::tf!("  папка : {0}", format!("{:}", target.display())));
    if !target.is_dir() {
        println!("{}", dism_rules::tr!("  папки нет — будет удалена только запись об установке"));
    } else {
        let files = installer::removable(&target);
        println!("{}", dism_rules::tf!("  файлов к удалению: {0}", format!("{:}", files.len())));
        if !installer::looks_like_install(&target) {
            println!("{}", dism_rules::tr!("Отказ: в папке нет программы этой версии — похоже, путь из записи"));
            println!("{}", dism_rules::tr!("указывает не туда. Удалите запись вручную, если она неверна."));
            return EXIT_REFUSED;
        }
        if dry_run {
            for file in files.iter().take(20) {
                println!("    {}", file.display());
            }
            if files.len() > 20 {
                println!("{}", dism_rules::tf!("    …и ещё {0}", format!("{:}", files.len() - 20)));
            }
            println!();
            println!("{}", dism_rules::tr!("--dry-run: ничего не изменено."));
            return 0;
        }
        // Windows will not delete a running executable. When the installer is
        // started from the folder being removed, it copies itself to the temp
        // folder, hands the removal over and lets this process exit.
        if std::env::var_os("DISM_INSTALLER_TEMP").is_none() {
            if let Ok(exe) = std::env::current_exe() {
                if exe.starts_with(&target) {
                    match relaunch_from_temp(&exe) {
                        Ok(()) => {
                            println!("{}", dism_rules::tr!("Установщик запущен из удаляемой папки: удаление"));
                            println!("{}", dism_rules::tr!("продолжает временная копия, это окно можно закрыть."));
                            return 0;
                        }
                        Err(error) => {
                            println!("{}", dism_rules::tf!("Не удалось продолжить из временной папки: {0}", format!("{:}", error)));
                            println!("{}", dism_rules::tr!("Перезапустите удаление из папки вне установки."));
                            return EXIT_FAIL;
                        }
                    }
                }
            }
        }
        if !elevated_or_refuse() {
            return EXIT_REFUSED;
        }
        let mut removed = 0usize;
        let mut errors = 0usize;
        for relative in &files {
            match remove_with_retry(&target.join(relative)) {
                Ok(true) => removed += 1,
                Ok(false) => {}
                Err(error) => {
                    println!("  {}: {error}", relative.display());
                    errors += 1;
                }
            }
        }
        // Empty folders of the manifest go too, but only inside the install.
        for tree in ["Config\\Languages", "Config", "presets"] {
            let _ = std::fs::remove_dir(target.join(tree));
        }
        println!("{}", dism_rules::tf!("  удалено файлов: {0}, ошибок: {1}", format!("{:}", removed), format!("{:}", errors)));
        if errors > 0 {
            println!("{}", dism_rules::tr!("Папка не удалена: часть файлов занята или защищена."));
            return EXIT_FAIL;
        }
        match std::fs::remove_dir(&target) {
            Ok(()) => println!("{}", dism_rules::tr!("  папка удалена")),
            Err(_) => {
                println!("{}", dism_rules::tr!("  папка оставлена: в ней есть файлы, которые ставил не установщик"));
            }
        }
    }
    if dry_run {
        println!("{}", dism_rules::tr!("--dry-run: ничего не изменено."));
        return 0;
    }
    if !elevated_or_refuse() {
        return EXIT_REFUSED;
    }
    if !no_shortcut {
        let removed = remove_shortcuts(args);
        if removed > 0 {
            println!("{}", dism_rules::tf!("Ярлыков удалено: {0}", format!("{:}", removed)));
        }
    }
    if no_record {
        println!("{}", dism_rules::tr!("Запись об установке не трогалась (--no-record)."));
    } else {
        match dism_rules::winapi::reg_delete_tree(installer::UNINSTALL_KEY, false) {
            Ok(()) => println!("{}", dism_rules::tr!("Запись об установке удалена.")),
            Err(code) => {
                println!("{}", dism_rules::tf!("Не удалось удалить запись об установке: код {0}", format!("{:}", code)));
                return EXIT_FAIL;
            }
        }
    }
    let data = installer::user_data_dir();
    println!("{}", dism_rules::tf!("Ваши наборы и журналы сохранены: {0}", format!("{:}", data.display())));
    if !silent {
        println!("{}", dism_rules::tr!("Удаление завершено."));
    }
    if std::env::var_os("DISM_INSTALLER_TEMP").is_some() {
        // This copy lives in the temp folder. It cannot delete itself while it
        // runs, so Windows will remove it at the next restart.
        let exe = std::env::current_exe().unwrap_or_default();
        if dism_rules::winapi::delete_on_reboot(&exe) {
            println!("{}", dism_rules::tr!("Временный файл установщика будет удалён после перезагрузки."));
        }
    }
    0
}

/// Copy the installer to the temp folder and continue the same command there.
fn relaunch_from_temp(exe: &Path) -> Result<(), String> {
    let dir = std::env::temp_dir();
    let temp = dir.join(format!("dism-installer-{}.exe", std::process::id()));
    std::fs::copy(exe, &temp).map_err(|error| dism_rules::tf!("не удалось скопировать: {0}", format!("{:}", error)))?;
    let args: Vec<String> = std::env::args().skip(1).collect();
    Command::new(&temp)
        .args(&args)
        .env("DISM_INSTALLER_TEMP", "1")
        .creation_flags(dism_rules::winapi::CREATE_NO_WINDOW_FLAG)
        .spawn()
        .map_err(|error| dism_rules::tf!("не удалось запустить: {0}", format!("{:}", error)))?;
    Ok(())
}

/// Remove one file, giving a just-closed process a moment to release it.
fn remove_with_retry(path: &Path) -> std::io::Result<bool> {
    let mut last = None;
    for _ in 0..20 {
        match std::fs::remove_file(path) {
            Ok(()) => return Ok(true),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => {
                last = Some(error);
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::other(dism_rules::tr!("файл не удаляется"))))
}

/// Where the shortcuts go: Start Menu and desktop, or one folder named on the
/// command line for a check that leaves no traces.
fn shortcuts(args: &[String]) -> Vec<PathBuf> {
    match arg_value(args, "--shortcut-dir") {
        Some(dir) if !dir.trim().is_empty() => {
            vec![absolute(Path::new(dir.trim())).join("Dism+++.lnk")]
        }
        _ => installer::shortcut_paths(),
    }
}

/// Create one Start Menu or desktop shortcut via the Windows shell.
///
/// The shell object is the only supported way to write a `.lnk` without shipping
/// an extra library; a failure is reported and the install continues, because the
/// program works without a shortcut.
fn create_shortcut(shortcut: &Path, exe: &Path) -> Result<(), String> {
    if let Some(parent) = shortcut.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let script = installer::shortcut_script(shortcut, exe);
    let powershell =
        dism_rules::winapi::system32_exe(r"WindowsPowerShell\v1.0\powershell.exe");
    let output = Command::new(&powershell)
        .arg("-NoProfile")
        .arg("-NonInteractive")
        .arg("-ExecutionPolicy")
        .arg("Bypass")
        .arg("-Command")
        .arg(&script)
        .creation_flags(dism_rules::winapi::CREATE_NO_WINDOW_FLAG)
        .output()
        .map_err(|error| dism_rules::tf!("не удалось запустить PowerShell: {0}", format!("{:}", error)))?;
    if output.status.success() && shortcut.exists() {
        Ok(())
    } else {
        let text = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(if text.is_empty() {
            dism_rules::tr!("Windows не создал файл ярлыка").to_string()
        } else {
            text
        })
    }
}

/// Remove the shortcuts of an install, if they exist.
fn remove_shortcuts(args: &[String]) -> usize {
    let mut removed = 0usize;
    for shortcut in shortcuts(args) {
        if shortcut.is_file() && std::fs::remove_file(&shortcut).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// Read the release checksum file next to the installer, if there is one.
///
/// A missing file is normal for a source build; a file that does not parse is
/// printed and ignored, so a broken checksum file cannot block an install that
/// would otherwise work — but it is never silently treated as "all correct".
fn read_sums(source: &Path) -> Option<Vec<installer::SumEntry>> {
    let path = source.join(installer::SUMS_FILE);
    let text = std::fs::read_to_string(&path).ok()?;
    match installer::parse_sums(&text) {
        Ok(sums) => Some(sums),
        Err(error) => {
            println!("{}", dism_rules::tf!("SHA256SUMS.txt не прочитан: {0}", format!("{:}", error)));
            None
        }
    }
}

/// `verify`: check a folder against a checksum file, without changing anything.
fn verify(args: &[String]) -> i32 {
    let root = match arg_value(args, "--dir") {
        Some(dir) if !dir.trim().is_empty() => absolute(Path::new(dir.trim())),
        _ => source_dir(),
    };
    let sums_path = match arg_value(args, "--sums") {
        Some(file) if !file.trim().is_empty() => absolute(Path::new(file.trim())),
        _ => root.join(installer::SUMS_FILE),
    };
    let text = match std::fs::read_to_string(&sums_path) {
        Ok(text) => text,
        Err(error) => {
            println!("{}", dism_rules::tf!("Не прочитан {0}: {1}", format!("{:}", sums_path.display()), format!("{:}", error)));
            return EXIT_REFUSED;
        }
    };
    let sums = match installer::parse_sums(&text) {
        Ok(sums) => sums,
        Err(error) => {
            println!("{}", dism_rules::tf!("Контрольные суммы не прочитаны: {0}", format!("{:}", error)));
            return EXIT_REFUSED;
        }
    };
    // A release folder has files that an install does not copy (the launchers).
    // They are checked when present; their absence from an installed folder is
    // normal, so it is reported as a count and not as a problem.
    let install_paths: Option<Vec<String>> = installer::manifest(&root).ok().map(|files| {
        files
            .iter()
            .map(|path| path.to_string_lossy().replace('\\', "/"))
            .collect()
    });
    let (inside, outside): (Vec<installer::SumEntry>, Vec<installer::SumEntry>) =
        match &install_paths {
            Some(paths) => {
                let mut inside = Vec::new();
                let mut outside = Vec::new();
                for entry in sums {
                    if paths
                        .iter()
                        .any(|path| path.eq_ignore_ascii_case(&entry.path))
                    {
                        inside.push(entry);
                    } else {
                        outside.push(entry);
                    }
                }
                (inside, outside)
            }
            None => (sums, Vec::new()),
        };
    let mut report = installer::verify_files(&root, &inside);
    let total_sums = inside.len() + outside.len();
    let mut outside_checked = 0usize;
    let mut outside_absent = 0usize;
    for entry in outside {
        let relative = entry.path.replace('/', std::path::MAIN_SEPARATOR_STR);
        if root.join(&relative).is_file() {
            let one = installer::verify_files(&root, &[entry]);
            report.checked += one.checked;
            report.problems.extend(one.problems);
            outside_checked += 1;
        } else {
            outside_absent += 1;
        }
    }
    println!("{}", dism_rules::tf!("Проверка файлов: {0}", format!("{:}", root.display())));
    println!("{}", dism_rules::tf!("  контрольных сумм: {0}", format!("{:}", total_sums)));
    if outside_checked > 0 || outside_absent > 0 {
        println!("{}", dism_rules::tf!("  вне установки: проверено {0}, отсутствуют (это нормально) {1}", format!("{:}", outside_checked), format!("{:}", outside_absent)));
    }
    println!("{}", dism_rules::tf!("  проверено файлов: {0}", format!("{:}", report.checked)));
    if report.ok() {
        println!("{}", dism_rules::tr!("Всё совпало."));
        0
    } else {
        println!("{}", dism_rules::tr!("Расхождения:"));
        for problem in &report.problems {
            println!("  {problem}");
        }
        EXIT_REFUSED
    }
}

fn status() -> i32 {
    let exe = std::env::current_exe().unwrap_or_default();
    let dir = exe.parent().map(Path::to_path_buf).unwrap_or_default();
    let facts = WindowsFacts;
    let place = install::classify(&dir.join("dism-cleaner.exe"), &facts);
    println!("{}", dism_rules::tf!("Установщик: {0}", format!("{:}", exe.display())));
    println!("{}", dism_rules::tf!("Проверяемый комплект: {0}", format!("{:}", dir.display())));
    println!("{}", dism_rules::tf!("Режим: {0}", format!("{:}", place.label())));
    match dism_rules::winapi::reg_string(installer::UNINSTALL_KEY, "InstallLocation") {
        Some(location) => {
            let version = dism_rules::winapi::reg_string(installer::UNINSTALL_KEY, "DisplayVersion")
                .unwrap_or_else(|| "?".to_string());
            println!("{}", dism_rules::tf!("Запись об установке: {0} (версия {1})", format!("{:}", location), format!("{:}", version)));
        }
        None => println!("{}", dism_rules::tr!("Записи об установке нет.")),
    }
    println!("{}", dism_rules::tf!("Данные пользователя: {0}", format!("{:}", installer::user_data_dir().display())));
    0
}

#[cfg(test)]
mod tests {
    use super::install_rights_ok;

    #[test]
    fn low_integrity_is_refused_even_with_the_admin_flag() {
        assert!(!install_rights_ok(true, 0x1000));
        assert!(!install_rights_ok(true, 0x0000));
    }

    #[test]
    fn medium_and_high_integrity_are_judged_by_the_admin_flag() {
        assert!(!install_rights_ok(false, 0x2000));
        assert!(install_rights_ok(true, 0x2000));
        assert!(install_rights_ok(true, 0x3000));
    }
}
