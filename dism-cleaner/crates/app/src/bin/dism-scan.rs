//! `dism-scan.exe` — console build: estimate or perform cleanup without a window.

fn main() {
    dism_rules::i18n::init_for_exe(&dism_app::settings::language());
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (rules, source, trust, place) = dism_app::bootstrap();

    if args.is_empty() || args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{}", dism_rules::tr!("Dism+++ — очистка Windows на правилах Dism++"));
        println!("{}", dism_rules::tf!("правила: {0}", format!("{:}", source)));
        println!("{}", dism_rules::tf!("доверие: {0}", format!("{:}", trust.label())));
        println!("{}", dism_rules::tf!("запуск: {0}", format!("{:}", place.label())));
        if !place.may_change() {
            println!();
            println!("{}", place.detail());
            println!();
            println!("{}", dism_rules::tr!("Здесь можно только смотреть и оценивать: --scan, --list-*."));
        }
        println!();
        println!("{}", dism_rules::tr!("  dism-scan --scan            оценить объём (ничего не удаляет)"));
        println!("{}", dism_rules::tr!("  dism-scan --clean           выполнить очистку (нужно ввести YES)"));
        println!("{}", dism_rules::tr!("  dism-scan --group <имя>     только одна группа, напр. --group Кэш"));
        println!("{}", dism_rules::tr!("  dism-scan --expert          включить правила уровня 0 (есть риск)"));
        println!("{}", dism_rules::tr!("  dism-scan --all             все поддерживаемые правила"));
        println!("{}", dism_rules::tr!("  dism-scan --list-apps       список установленных программ"));
        println!("{}", dism_rules::tr!("  dism-scan --list-features   компоненты Windows (с --capabilities — возможности)"));
        println!("{}", dism_rules::tr!("  dism-scan --list-appx       приложения AppX (с --all-users — всех пользователей)"));
        println!("{}", dism_rules::tr!("  dism-scan --list-updates    установленные обновления Windows"));
        println!("{}", dism_rules::tr!("  dism-scan --list-tweaks     настройки Windows, которые умеет эта версия"));
        println!("{}", dism_rules::tr!("  dism-scan --list-services   службы Windows, тип запуска которых можно менять"));
        println!("{}", dism_rules::tr!("  dism-scan --list-autostart  программы в автозапуске (только чтение)"));
        println!("{}", dism_rules::tr!("  dism-scan --plan-preset <файл>   что сделает набор, без запуска"));
        println!("{}", dism_rules::tr!("  dism-scan --import-tweaker <профиль.json> [--out <набор.txt>]"));
        println!("{}", dism_rules::tr!("                              перенести профиль Win-10-Tweaker"));
        println!();
        println!("{}", dism_rules::tr!("Окно программы запускается файлом dism-cleaner.exe."));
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
