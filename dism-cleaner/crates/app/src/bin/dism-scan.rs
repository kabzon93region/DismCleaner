//! `dism-scan.exe` — console build: estimate or perform cleanup without a window.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (rules, source, trust, place) = dism_app::bootstrap();

    if args.is_empty() || args.iter().any(|a| a == "--help" || a == "-h") {
        println!("Dism+++ — очистка Windows на правилах Dism++");
        println!("правила: {source}");
        println!("доверие: {}", trust.label());
        println!("запуск: {}", place.label());
        if !place.may_change() {
            println!();
            println!("{}", place.detail());
            println!();
            println!("Здесь можно только смотреть и оценивать: --scan, --list-*.");
        }
        println!();
        println!("  dism-scan --scan            оценить объём (ничего не удаляет)");
        println!("  dism-scan --clean           выполнить очистку (нужно ввести YES)");
        println!("  dism-scan --group <имя>     только одна группа, напр. --group Кэш");
        println!("  dism-scan --expert          включить правила уровня 0 (есть риск)");
        println!("  dism-scan --all             все поддерживаемые правила");
        println!("  dism-scan --list-apps       список установленных программ");
        println!("  dism-scan --list-features   компоненты Windows (с --capabilities — возможности)");
        println!("  dism-scan --list-appx       приложения AppX (с --all-users — всех пользователей)");
        println!("  dism-scan --list-updates    установленные обновления Windows");
        println!("  dism-scan --list-tweaks     настройки Windows, которые умеет эта версия");
        println!("  dism-scan --list-services   службы Windows, тип запуска которых можно менять");
        println!("  dism-scan --list-autostart  программы в автозапуске (только чтение)");
        println!("  dism-scan --plan-preset <файл>   что сделает набор, без запуска");
        println!("  dism-scan --import-tweaker <профиль.json> [--out <набор.txt>]");
        println!("                              перенести профиль Win-10-Tweaker");
        println!();
        println!("Окно программы запускается файлом dism-cleaner.exe.");
        std::process::exit(0);
    }

    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    let probe = dism_rules::WinProbe::new(exe_dir);
    let code = dism_app::cli::run(&rules, &probe, &args, trust, place);
    std::process::exit(code);
}
