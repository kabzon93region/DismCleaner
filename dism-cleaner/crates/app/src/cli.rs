//! Headless mode: run the rule engine without a window.
//!
//! Useful for verification and for scripting:
//! `dism_cleaner.exe --scan` — estimate every supported rule,
//! `dism_cleaner.exe --clean` — actually delete (asks for confirmation).

use std::sync::atomic::AtomicBool;

use dism_rules::engine::{summarize, ItemStatus};
use dism_rules::{human_bytes, CleanItem, Engine, RuleSet, SysProbe, WinProbe};

/// The fields the closing lines need from a `Summary`: the two commands below
/// come from different modules, so the helper is written over this small trait.
trait ConsoleSummary {
    fn text(&self) -> String;
    fn errors(&self) -> &[String];
    fn failed(&self) -> usize;
}

impl ConsoleSummary for dism_rules::dism_cli::Summary {
    fn text(&self) -> String {
        dism_rules::dism_cli::Summary::text(self)
    }
    fn errors(&self) -> &[String] {
        &self.errors
    }
    fn failed(&self) -> usize {
        self.failed
    }
}

impl ConsoleSummary for dism_rules::updates::Summary {
    fn text(&self) -> String {
        dism_rules::updates::Summary::text(self)
    }
    fn errors(&self) -> &[String] {
        &self.errors
    }
    fn failed(&self) -> usize {
        self.failed
    }
}

/// Print the closing lines shared by the removal, install and feature commands:
/// the `итог:` line, one indented line per error, then the process exit code.
fn print_summary(summary: &dyn ConsoleSummary) -> i32 {
    println!();
    println!("итог: {}", summary.text());
    for error in summary.errors() {
        println!("  ошибка: {error}");
    }
    if summary.failed() > 0 {
        1
    } else {
        0
    }
}

/// Does this command line ask to change the machine?
///
/// Reading and estimating are always allowed; anything that writes, deletes or
/// installs is refused while the rules cannot be trusted.
fn wants_change(args: &[String]) -> bool {
    let changing = [
        "--clean",
        "--remove-updates",
        "--install-update",
        "--enable-feature",
        "--disable-feature",
    ];
    args.iter()
        .any(|a| changing.iter().any(|c| a == c))
}

pub fn run(
    rules: &RuleSet,
    probe: &WinProbe,
    args: &[String],
    trust: crate::trust::RulesTrust,
    place: crate::install::LaunchPlace,
) -> i32 {
    // A rule file an ordinary user can edit may describe what to delete and
    // which commands to run; with it, only reading and estimating is allowed.
    if !trust.mutating_allowed() && wants_change(args) {
        println!("Остановлено: {}", trust.label());
        println!("{}", trust.detail());
        println!();
        println!("Разрешены только чтение и оценка: --scan, --list-*.");
        return 5;
    }
    // A copy from a user-writable folder could have been replaced by anything
    // running as this user; elevation would run that file. Reading is fine.
    if !place.may_change() && wants_change(args) {
        println!("Остановлено: это переносимая копия, изменения запрещены.");
        println!("{}", place.detail());
        println!();
        println!("Разрешены только чтение и оценка: --scan, --list-*.");
        return 5;
    }
    if args.iter().any(|a| a == "--list-tweaks") {
        return list_tweaks();
    }
    if args.iter().any(|a| a == "--list-services") {
        return list_services();
    }
    if args.iter().any(|a| a == "--list-autostart") {
        return list_autostart();
    }
    if let Some(i) = args.iter().position(|a| a == "--plan-preset") {
        let raw = args.get(i + 1).cloned().unwrap_or_default();
        return plan_preset(rules, probe, &raw);
    }
    if let Some(i) = args.iter().position(|a| a == "--import-tweaker") {
        let file = args.get(i + 1).cloned().unwrap_or_default();
        let out = args
            .iter()
            .position(|a| a == "--out")
            .and_then(|i| args.get(i + 1))
            .cloned();
        return import_tweaker(&file, out.as_deref());
    }
    if args.iter().any(|a| a == "--where") {
        return explain_place(place);
    }
    if args.iter().any(|a| a == "--list-rules") {
        return list_rules(rules);
    }
    if args.iter().any(|a| a == "--list-apps") {
        return list_apps();
    }
    if args.iter().any(|a| a == "--list-features") {
        return list_features(args.iter().any(|a| a == "--capabilities"));
    }
    if let Some(i) = args.iter().position(|a| a == "--enable-feature") {
        let name = args.get(i + 1).cloned().unwrap_or_default();
        let dry = args.iter().any(|a| a == "--dry-run");
        return change_feature(&name, true, dry);
    }
    if let Some(i) = args.iter().position(|a| a == "--disable-feature") {
        let name = args.get(i + 1).cloned().unwrap_or_default();
        let dry = args.iter().any(|a| a == "--dry-run");
        return change_feature(&name, false, dry);
    }
    if args.iter().any(|a| a == "--list-updates") {
        return list_updates();
    }
    if let Some(i) = args.iter().position(|a| a == "--remove-updates") {
        let raw = args.get(i + 1).map(|s| s.as_str()).unwrap_or("");
        let dry = args.iter().any(|a| a == "--dry-run");
        return remove_updates(raw, dry);
    }
    if let Some(i) = args.iter().position(|a| a == "--install-update") {
        let raw = args.get(i + 1).map(|s| s.as_str()).unwrap_or("");
        let dry = args.iter().any(|a| a == "--dry-run");
        return install_update(raw, dry);
    }
    if args.iter().any(|a| a == "--list-appx") {
        return list_appx(
            args.iter().any(|a| a == "--all-users"),
            args.iter().any(|a| a == "--provisioned"),
        );
    }
    if args.iter().any(|a| a == "--list-optimizations") {
        return list_optimizations(rules, probe);
    }
    if args.iter().any(|a| a == "--report-optimizations") {
        return report_optimizations(rules, probe);
    }
    if let Some(i) = args.iter().position(|a| a == "--save-optimization-preset") {
        let path = args.get(i + 1).cloned().unwrap_or_default();
        if path.is_empty() {
            println!("укажите путь к файлу после --save-optimization-preset");
            return 2;
        }
        return save_optimization_preset(rules, probe, &path);
    }
    if let Some(i) = args.iter().position(|a| a == "--plan-optimization") {
        let needle = args.get(i + 1).map(|s| s.as_str()).unwrap_or("");
        if needle.is_empty() {
            println!("укажите часть названия настройки после --plan-optimization");
            return 2;
        }
        return plan_optimization(rules, probe, needle);
    }
    let mode_clean = args.iter().any(|a| a == "--clean");
    let all = args.iter().any(|a| a == "--all");
    let expert = args.iter().any(|a| a == "--expert");
    let group_filter = args
        .iter()
        .position(|a| a == "--group")
        .and_then(|i| args.get(i + 1))
        .cloned();

    let selected: Vec<&CleanItem> = rules
        .cleanup
        .iter()
        .filter(|i| i.is_supported())
        .filter(|i| expert || i.level != 0)
        .filter(|i| {
            group_filter
                .as_ref()
                .map(|g| i.group.to_lowercase().contains(&g.to_lowercase()))
                .unwrap_or(true)
        })
        .filter(|i| all || i.level >= 1)
        .collect();

    if selected.is_empty() {
        println!("Нет подходящих правил (проверьте --group/--expert/--all).");
        return 2;
    }

    println!(
        "Dism+++ консольный режим, {} правил ({} доступно, язык ru)",
        rules.cleanup.len(),
        selected.len()
    );
    println!(
        "режим: {}   (система {} / арх. {})",
        if mode_clean { "УДАЛЕНИЕ" } else { "оценка, без удаления" },
        probe.os_version(),
        probe.arch()
    );
    println!("{:-<78}", "");

    if mode_clean {
        println!("Это удалит файлы без возможности восстановления.");
        println!("Введите YES, чтобы продолжить:");
        let mut line = String::new();
        if std::io::stdin().read_line(&mut line).is_err() || line.trim() != "YES" {
            println!("Отменено.");
            return 3;
        }
    }

    let cancel = AtomicBool::new(false);
    let mut engine = Engine::new(rules, probe, &cancel);
    engine.allow_mutations = trust.mutating_allowed() && place.may_change();
    let total_work = engine.total_work(&selected).max(1);
    let mut results = Vec::new();

    for item in &selected {
        let r = engine.run(&[*item], !mode_clean, &mut |_, _| {});
        for res in &r {
            let status = match res.status {
                ItemStatus::Done => "ok",
                ItemStatus::Unsupported => "нет движка",
                ItemStatus::NoApplicable => "не применимо",
                ItemStatus::Skipped => "пропущено",
                ItemStatus::Cancelled => "отменено",
            };
            if matches!(res.status, ItemStatus::Done) && res.bytes > 0 {
                println!(
                    "{:<58} {:>12}  {}",
                    truncate(&res.name, 58),
                    human_bytes(res.bytes),
                    status
                );
                // The same rule can measure several volumes: say which ones.
                if res.drives.len() > 1 {
                    println!(
                        "     └ по дискам: {}",
                        dism_rules::drives_text(&res.drives)
                    );
                }
            } else if !matches!(res.status, ItemStatus::Done) {
                println!("{:<58} {:>12}  {}", truncate(&res.name, 58), "", status);
            }
            if res.errors > 0 {
                println!("     └ ошибок: {}", res.errors);
            }
            for n in res.notes.iter().take(2) {
                println!("     └ {n}");
            }
        }
        results.extend(r);
    }

    let (bytes, files, errors, skipped) = summarize(&results);
    println!("{:-<78}", "");
    println!(
        "{}: {} в {} файлах; ошибок: {}; пропущено правил: {}",
        if mode_clean { "Освобождено" } else { "Можно освободить" },
        human_bytes(bytes),
        files,
        errors,
        skipped
    );
    let per_disk = dism_rules::drives_text(&dism_rules::drives_of(&results));
    if !per_disk.is_empty() {
        println!("по дискам: {per_disk}");
    }
    println!("(всего весов прогресса: {total_work})");
    // A script has to see the failure: the same numbers in the log are not
    // enough when the caller only checks the exit code.
    if errors > 0 {
        1
    } else {
        0
    }
}

/// List the ported Windows settings and their current state. Read-only.
fn list_tweaks() -> i32 {
    use dism_rules::tweaks;
    let probe = tweaks::WindowsTweakProbe;
    for def in tweaks::catalog() {
        let state = tweaks::detect(&def, &probe);
        let verified = if def.checked { "проверено" } else { "не проверено" };
        println!(
            "{}  {:<12} {:<9} {:<16} {}",
            def.id,
            state.label(),
            def.risk.label(),
            def.scope.label(),
            verified
        );
        println!("    {}", def.title);
    }
    0
}

/// Read-only list of programs Windows starts by itself.
fn list_autostart() -> i32 {
    use dism_rules::autostart;
    let host = autostart::WindowsAutostartHost;
    for entry in autostart::entries(&host) {
        println!(
            "{:<24} {:<34} {}",
            entry.source.short(),
            if entry.enabled { "включена" } else { "отключена" },
            entry.name
        );
        println!("    {}", entry.command);
    }
    0
}
/// Read-only list of the Windows services this version can change.
fn list_services() -> i32 {
    use dism_rules::services;
    let probe = services::WindowsServiceProbe;
    for def in services::catalog() {
        let state = services::detect(&def, &probe);
        let verified = if def.checked { "проверено" } else { "не проверено" };
        println!(
            "{}  {:<16} {:<14} {:<9} {}",
            def.id,
            def.service,
            state.label(),
            def.risk.label(),
            verified
        );
        println!("    {}", def.title);
    }
    0
}

/// Map a settings profile from the other project onto this build's settings.
///
/// Reads the file and, with `--out`, writes a v3 preset. Nothing is applied: the
/// preset is a list of settings, and running it is a separate confirmed action.
/// Identifiers this build does not have are listed, so "imported 12" can never
/// quietly mean 3.
fn import_tweaker(path: &str, out: Option<&str>) -> i32 {
    if path.trim().is_empty() {
        println!("Укажите файл профиля: --import-tweaker \"профиль.json\" [--out \"набор.txt\"]");
        return 2;
    }
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) => {
            println!("Не удалось прочитать {path}: {error}");
            return 2;
        }
    };
    let profile = match crate::tweaker_profile::parse_profile(&text) {
        Ok(profile) => profile,
        Err(error) => {
            println!("Профиль не прочитан: {error}");
            return 2;
        }
    };
    let import =
        crate::tweaker_profile::prepare(&profile.ids, &dism_rules::tweaks::catalog());
    println!("профиль версии {}: {}", profile.version, import.summary());
    if !import.unknown.is_empty() {
        println!("не перенесены: {}", import.unknown.join(", "));
    }
    if import.is_empty() {
        println!();
        println!("Ни одна настройка этого профиля ещё не перенесена в программу.");
        return 0;
    }
    println!("будут отмечены: {}", import.known.join(", "));
    let preset_text = crate::presets::render(&import.preset);
    match out.map(str::trim).filter(|path| !path.is_empty()) {
        Some(path) => match std::fs::write(path, preset_text) {
            Ok(()) => {
                println!("набор сохранён: {path}");
                0
            }
            Err(error) => {
                println!("Не удалось записать {path}: {error}");
                2
            }
        },
        None => {
            println!();
            print!("{preset_text}");
            println!();
            println!("Чтобы сохранить: добавьте --out \"путь\\набор.txt\".");
            0
        }
    }
}

/// Show what a whole-machine preset would do. Nothing is changed here.
///
/// A preset is data, so the plan can be built on any machine: this is the way to
/// look at somebody else's preset before running it.
fn plan_preset(rules: &RuleSet, probe: &WinProbe, path: &str) -> i32 {
    if path.trim().is_empty() {
        println!("Укажите файл набора: --plan-preset \"путь\\набор.txt\"");
        return 2;
    }
    let path = std::path::Path::new(path);
    let preset = match crate::presets::load_preset(path) {
        Ok(preset) => preset,
        Err(error) => {
            println!("Не удалось прочитать набор: {error}");
            return 2;
        }
    };
    let plan = crate::run_plan::build(
        &preset,
        rules,
        probe,
        &format!("набор «{}»", crate::presets::title_of(path)),
    );
    println!("{}", plan.source);
    println!("{}", plan.preview(25));
    println!();
    if plan.is_empty() {
        println!("Запускать нечего.");
    } else {
        println!("Это предварительный просмотр: ничего не изменено.");
    }
    0
}

/// Explain why this copy may or may not change the machine.
///
/// The decision is made from the file system, so a support question ("why does it
/// say view only?") is answered by two numbers instead of a screenshot.
fn explain_place(place: crate::install::LaunchPlace) -> i32 {
    let exe = std::env::current_exe().unwrap_or_default();
    let dir = exe.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    println!("место запуска: {}", place.label());
    println!("исполняемый файл: {}", exe.display());
    println!(
        "  может ли обычный пользователь его изменить: {}",
        answer(dism_rules::winapi::users_may_change(&exe))
    );
    println!("папка: {}", dir.display());
    println!(
        "  может ли обычный пользователь заменить в ней записи: {}",
        answer(dism_rules::winapi::users_may_replace_children(&dir))
    );
    println!();
    println!("{}", place.detail());
    0
}

fn answer(value: Option<bool>) -> &'static str {
    match value {
        Some(true) => "да",
        Some(false) => "нет",
        None => "неизвестно (считается «нельзя»)",
    }
}

/// Print every cleanup rule with its level, group and availability.
///
/// The level is what the "уровень 0 — есть риск" warning counts: 0 is risky,
/// 1 — better keep, 2 — can be removed, 3 — recommended.
fn list_rules(rules: &RuleSet) -> i32 {
    println!(
        "Правила очистки: {} (встроенный набор Data.xml)\n",
        rules.cleanup.len()
    );
    let mut by_level: std::collections::BTreeMap<u8, Vec<&dism_rules::CleanItem>> =
        std::collections::BTreeMap::new();
    for item in &rules.cleanup {
        by_level.entry(item.level).or_default().push(item);
    }
    for (level, items) in &by_level {
        let title = match level {
            0 => "уровень 0 — есть риск",
            1 => "уровень 1 — лучше сохранить",
            2 => "уровень 2 — можно удалить",
            _ => "уровень 3 — рекомендуется удалить",
        };
        let supported = items.iter().filter(|i| i.is_supported()).count();
        println!("== {title}: {} правил, выполняются {supported} ==", items.len());
        for item in items {
            let mark = if item.is_supported() { " " } else { "✗" };
            println!(
                " {mark} {:<52} {:<22} {}",
                truncate(&item.name, 52),
                truncate(&item.group, 22),
                if item.is_supported() { "" } else { "нет движка" }
            );
        }
        println!();
    }
    0
}

/// Print installed Windows updates.
fn remove_updates(raw: &str, dry_run: bool) -> i32 {
    let wanted: Vec<String> = raw
        .split([',', ' ', ';'])
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty())
        .map(|s| if s.starts_with("KB") { s } else { format!("KB{s}") })
        .collect();
    if wanted.is_empty() {
        println!("укажите номера KB через запятую, например: --remove-updates KB5011048");
        return 2;
    }
    let (items, source) = match dism_rules::updates::list() {
        Ok(v) => v,
        Err(e) => {
            println!("список обновлений недоступен: {e}");
            return 6;
        }
    };
    let mut targets: Vec<(String, String)> = Vec::new();
    for kb in &wanted {
        let packages: Vec<String> = items
            .iter()
            .filter(|i| i.kb.as_deref() == Some(kb.as_str()))
            .map(|i| i.name.clone())
            .collect();
        if packages.is_empty() {
            println!("{kb}: не найдено среди установленных");
            continue;
        }
        for name in packages {
            targets.push((kb.clone(), name));
        }
    }
    if targets.is_empty() {
        println!("нечего удалять");
        return 2;
    }
    println!(
        "к удалению: {} пакетов (источник списка: {}){}",
        targets.len(),
        source.label(),
        if dry_run { ", режим «только план»" } else { "" }
    );
    let mut log = |event: dism_rules::updates::Event| match event {
        dism_rules::updates::Event::Command(text) => println!("> {text}"),
        dism_rules::updates::Event::Output(line) => println!("  {line}"),
        dism_rules::updates::Event::Note(text) => println!("  {text}"),
        dism_rules::updates::Event::Progress { done, total } => {
            if total > 0 && done < total {
                println!("[{}/{}]", done + 1, total);
            }
        }
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let summary = dism_rules::updates::remove(&targets, dry_run, &cancel, &mut log);
    print_summary(&summary)
}

fn install_update(raw: &str, dry_run: bool) -> i32 {
    if raw.trim().is_empty() {
        println!("укажите путь к .msu, .cab или папке: --install-update C:\\path\\KB123.msu");
        return 2;
    }
    let path = std::path::PathBuf::from(raw.trim().trim_matches('"'));
    let kind = dism_rules::updates::classify(&path);
    println!(
        "установка: {} (тип: {:?}){}",
        path.display(),
        kind,
        if dry_run { ", режим «только план»" } else { "" }
    );
    let mut log = |event: dism_rules::updates::Event| match event {
        dism_rules::updates::Event::Command(text) => println!("> {text}"),
        dism_rules::updates::Event::Output(line) => println!("  {line}"),
        dism_rules::updates::Event::Note(text) => println!("  {text}"),
        dism_rules::updates::Event::Progress { done, total } => {
            if total > 0 && done < total {
                println!("[{}/{}]", done + 1, total);
            }
        }
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let summary = dism_rules::updates::install(&path, dry_run, &cancel, &mut log);
    print_summary(&summary)
}

fn list_updates() -> i32 {
    let started = std::time::Instant::now();
    match dism_rules::updates::list() {
        Ok((items, source)) => {
            println!(
                "Установленные обновления: {} (источник: {}), за {} мс",
                items.len(),
                source.label(),
                started.elapsed().as_millis()
            );
            let rows = dism_rules::updates::group_by_kb(&items);
            println!("уникальных обновлений: {}", rows.len());
            println!("{:-<88}", "");
            println!("{:<14} {:<10} {:<16} {:<14} {}", "KB", "Пакетов", "Установлено", "Состояние", "Клиент");
            println!("{:-<88}", "");
            for r in &rows {
                println!(
                    "{:<14} {:<10} {:<16} {:<14} {}",
                    r.kb,
                    r.packages,
                    r.installed.as_deref().unwrap_or("-"),
                    r.state,
                    r.client.as_deref().unwrap_or("-")
                );
            }
            0
        }
        Err(e) => {
            println!("Список обновлений недоступен: {e}");
            println!();
            println!("Пробовались DISM API и реестр CBS. Если недоступны оба,");
            println!("история обновлений не читается — остальные вкладки работают.");
            6
        }
    }
}

/// Print installed AppX packages.
fn list_appx(all_users: bool, provisioned: bool) -> i32 {
    let started = std::time::Instant::now();
    if provisioned {
        return match dism_rules::appx::list_provisioned() {
            Ok(items) => {
                println!(
                    "Предустановленные пакеты AppX: {} шт., за {} мс",
                    items.len(),
                    started.elapsed().as_millis()
                );
                println!("{:-<92}", "");
                for p in &items {
                    println!(
                        "{:<44} {:<16} {:<8} {}",
                        truncate(p.title(), 44),
                        truncate(&p.version, 16),
                        p.architecture,
                        p.path
                    );
                }
                println!("{:-<92}", "");
                0
            }
            Err(e) => {
                println!("Предустановленные пакеты недоступны: {e}");
                5
            }
        };
    }
    match dism_rules::appx::list_with_source(all_users) {
        Ok((items, source)) => {
            println!(
                "Приложения AppX{}: {} шт., за {} мс (источник: {})",
                if all_users { " (все пользователи)" } else { "" },
                items.len(),
                started.elapsed().as_millis(),
                source.label()
            );
            println!("{:-<92}", "");
            for p in &items {
                let mark = if p.is_framework {
                    " [зависимость]"
                } else if p.warning().is_some() {
                    " [осторожно]"
                } else {
                    ""
                };
                println!(
                    "{:<40} {:<16} {:<8}{mark}",
                    truncate(&p.name, 40),
                    truncate(&p.version, 16),
                    p.architecture
                );
            }
            println!("{:-<92}", "");
            let deps = items.iter().filter(|p| p.is_framework).count();
            println!(
                "зависимостей: {deps}; пакетов с предупреждением: {}",
                items.iter().filter(|p| p.warning().is_some()).count()
            );
            0
        }
        Err(e) => {
            println!("Список AppX недоступен: {e}");
            println!();
            println!("Чтение идёт через Get-AppxPackage. Если служба AppX недоступна,");
            println!("удалить или перечислить пакеты нельзя — остальные вкладки работают.");
            5
        }
    }
}

/// Enable or disable one Windows feature from the command line.
fn change_feature(name: &str, enable: bool, dry_run: bool) -> i32 {
    let name = name.trim();
    if name.is_empty() {
        println!("укажите имя компонента после --enable-feature / --disable-feature");
        return 2;
    }
    println!(
        "{}: {name}{}",
        if enable { "включение" } else { "отключение" },
        if dry_run { ", режим «только план»" } else { "" }
    );
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let mut log = |event: dism_rules::dism_cli::Event| match event {
        dism_rules::dism_cli::Event::Command(text) => println!("> {text}"),
        dism_rules::dism_cli::Event::Output(line) => println!("  {line}"),
        dism_rules::dism_cli::Event::Note(text) => println!("  {text}"),
        dism_rules::dism_cli::Event::Progress { .. } => {}
    };
    let names = vec![name.to_string()];
    let summary = dism_rules::dism_cli::apply_features(&names, enable, dry_run, &cancel, &mut log);
    print_summary(&summary)
}

/// Print Windows features (or capabilities) and their state.
fn list_features(capabilities: bool) -> i32 {
    let started = std::time::Instant::now();
    let result = if capabilities {
        dism_rules::features::capabilities()
    } else {
        dism_rules::features::features()
    };
    match result {
        Ok((items, source)) => {
            let (total, enabled, pending) = dism_rules::features::summary(&items);
            println!(
                "{}: {total} (включено {enabled}, в ожидании {pending}), источник {}, за {} мс",
                if capabilities { "Дополнительные возможности" } else { "Компоненты Windows" },
                source.label(),
                started.elapsed().as_millis()
            );
            println!("{:-<76}", "");
            for i in items.iter() {
                println!("{:<56} {}", truncate(&i.name, 56), i.state.label());
            }
            0
        }
        Err(e) => {
            println!("DISM недоступен: {e}");
            println!();
            println!("Список читается командой dism /online /get-features, а если она");
            println!("не отвечает — через DismApi.dll. Когда не работает ни то, ни другое,");
            println!("остальные функции программы при этом доступны.");
            4
        }
    }
}

/// Print every optimization setting with its current value.
fn list_optimizations(rules: &RuleSet, probe: &WinProbe) -> i32 {
    let mut shown = 0usize;
    let mut unknown = 0usize;
    for group in &rules.optimizations {
        println!("\n== {} ({}) ==", group.name, group.items.len());
        for item in &group.items {
            if !dism_rules::optimize::available(item, probe) {
                continue;
            }
            let value = dism_rules::optimize::current(item, probe);
            if value == dism_rules::optimize::OptValue::Unknown {
                unknown += 1;
            }
            shown += 1;
            println!(
                "  {:<62} {}",
                item.name,
                dism_rules::optimize::describe(item, value)
            );
        }
    }
    println!(
        "\nнастроек: {} (всего в правилах {}), состояние не определено: {}",
        shown,
        rules.opt_count(),
        unknown
    );
    0
}

/// Markdown table with every available setting and its current value.
fn report_optimizations(rules: &RuleSet, probe: &WinProbe) -> i32 {
    println!("| Группа | Настройка | Сейчас | Вид |");
    println!("|---|---|---|---|");
    let mut shown = 0usize;
    for group in &rules.optimizations {
        for item in &group.items {
            if !dism_rules::optimize::available(item, probe) {
                continue;
            }
            let value = dism_rules::optimize::current(item, probe);
            shown += 1;
            println!(
                "| {} | {} | {} | {} |",
                group.name,
                item.name.replace('|', "/"),
                dism_rules::optimize::describe(item, value),
                match item.kind {
                    dism_rules::model::OptKind::CheckBox => "флажок",
                    dism_rules::model::OptKind::Combo => "выбор",
                }
            );
        }
    }
    println!();
    println!("всего настроек: {shown}");
    0
}

/// Write a preset file with the current value of every setting.
fn save_optimization_preset(rules: &RuleSet, probe: &WinProbe, path: &str) -> i32 {
    use crate::presets::{Preset, Section, Tab};
    let mut section = Section::new(Tab::Optimization);
    for group in &rules.optimizations {
        for item in &group.items {
            if !dism_rules::optimize::available(item, probe) {
                continue;
            }
            let value = dism_rules::optimize::current(item, probe);
            if value == dism_rules::optimize::OptValue::Unknown {
                continue;
            }
            section.ticks.push(item.name.clone());
            section.values.push((
                item.name.clone(),
                dism_rules::optimize::describe(item, value),
            ));
        }
    }
    let count = section.values.len();
    let preset = Preset::single(section);
    let text = crate::presets::render(&preset);
    match std::fs::write(path, text) {
        Ok(()) => {
            println!("набор сохранён: {path} ({count} настроек)");
            0
        }
        Err(e) => {
            eprintln!("не удалось записать {path}: {e}");
            1
        }
    }
}

/// Show the actions a setting would run, without touching the system.
fn plan_optimization(rules: &RuleSet, probe: &WinProbe, needle: &str) -> i32 {
    let needle = needle.to_lowercase();
    let mut found = 0usize;
    for group in &rules.optimizations {
        for item in &group.items {
            if !item.name.to_lowercase().contains(&needle) {
                continue;
            }
            found += 1;
            println!("\n== {} / {} ({:?}) ==", group.name, item.name, item.kind);
            println!(
                "   доступна: {}, текущее: {:?} ({})",
                dism_rules::optimize::available(item, probe),
                dism_rules::optimize::current(item, probe),
                dism_rules::optimize::describe(
                    item,
                    dism_rules::optimize::current(item, probe)
                )
            );
            let values: Vec<dism_rules::optimize::OptValue> = match item.kind {
                dism_rules::model::OptKind::CheckBox => vec![
                    dism_rules::optimize::OptValue::Bool(true),
                    dism_rules::optimize::OptValue::Bool(false),
                ],
                dism_rules::model::OptKind::Combo => item
                    .current
                    .options
                    .iter()
                    .enumerate()
                    .map(|(i, _)| dism_rules::optimize::OptValue::Choice(i))
                    .collect(),
            };
            for value in values {
                let actions = dism_rules::optimize::plan(item, value, false);
                println!(
                    "   -> {}: действий {}",
                    dism_rules::optimize::describe(item, value),
                    actions.len()
                );
                for (n, action) in actions.iter().enumerate() {
                    println!("      [{}] {:?}", n + 1, action);
                }
            }
        }
    }
    if found == 0 {
        println!("настройка по запросу «{needle}» не найдена");
        return 2;
    }
    println!("\nнайдено настроек: {found}");
    0
}

fn list_apps() -> i32 {
    let started = std::time::Instant::now();
    let apps = dism_rules::apps::enumerate();
    println!("Установленные программы (реестр Uninstall): {} шт.", apps.len());
    println!(
        "загружено за {} мс",
        started.elapsed().as_millis()
    );
    println!("{:-<104}", "");
    println!(
        "{:<46} {:<16} {:<22} {:>10}",
        "Название", "Версия", "Издатель", "Размер"
    );
    println!("{:-<104}", "");
    let mut total: u64 = 0;
    let mut broken = 0;
    for a in &apps {
        if a.broken {
            broken += 1;
        }
        total += a.size_kb.unwrap_or(0) * 1024;
        println!(
            "{:<46} {:<16} {:<22} {:>10}{}",
            truncate(&a.name, 46),
            truncate(a.version.as_deref().unwrap_or("-"), 16),
            truncate(a.publisher.as_deref().unwrap_or("-"), 22),
            a.size_text(),
            match a.broken_reason() { Some(r) => format!("  ⚠ {r}"), None => String::new() }
        );
    }
    println!("{:-<104}", "");
    println!(
        "итого: {} программ, битых записей: {broken}, суммарный размер: {}",
        apps.len(),
        dism_rules::human_bytes(total)
    );
    println!("(размер показан по данным самих программ, часть установщиков его не пишет)");
    0
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_string();
    }
    let cut: String = s.chars().take(n.saturating_sub(1)).collect();
    format!("{cut}…")
}
