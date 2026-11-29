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
    println!("{}", dism_rules::tf!("итог: {0}", format!("{:}", summary.text())));
    for error in summary.errors() {
        println!("{}", dism_rules::tf!("  ошибка: {0}", format!("{:}", error)));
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
        println!("{}", dism_rules::tf!("Остановлено: {0}", format!("{:}", trust.label())));
        println!("{}", trust.detail());
        println!();
        println!("{}", dism_rules::tr!("Разрешены только чтение и оценка: --scan, --list-*."));
        return 5;
    }
    // A copy from a user-writable folder could have been replaced by anything
    // running as this user; elevation would run that file. Reading is fine.
    if !place.may_change() && wants_change(args) {
        println!("{}", dism_rules::tr!("Остановлено: это переносимая копия, изменения запрещены."));
        println!("{}", place.detail());
        println!();
        println!("{}", dism_rules::tr!("Разрешены только чтение и оценка: --scan, --list-*."));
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
            println!("{}", dism_rules::tr!("укажите путь к файлу после --save-optimization-preset"));
            return 2;
        }
        return save_optimization_preset(rules, probe, &path);
    }
    if let Some(i) = args.iter().position(|a| a == "--plan-optimization") {
        let needle = args.get(i + 1).map(|s| s.as_str()).unwrap_or("");
        if needle.is_empty() {
            println!("{}", dism_rules::tr!("укажите часть названия настройки после --plan-optimization"));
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
        println!("{}", dism_rules::tr!("Нет подходящих правил (проверьте --group/--expert/--all)."));
        return 2;
    }

    println!("{}", dism_rules::tf!("Dism+++ консольный режим, {0} правил ({1} доступно, язык ru)", format!("{:}", rules.cleanup.len()), format!("{:}", selected.len())));
    println!("{}", dism_rules::tf!("режим: {0}   (система {1} / арх. {2})", format!("{:}", if mode_clean { dism_rules::tr!("УДАЛЕНИЕ") } else { dism_rules::tr!("оценка, без удаления") }), format!("{:}", probe.os_version()), format!("{:}", probe.arch())));
    println!("{:-<78}", "");

    if mode_clean {
        println!("{}", dism_rules::tr!("Это удалит файлы без возможности восстановления."));
        println!("{}", dism_rules::tr!("Введите YES, чтобы продолжить:"));
        let mut line = String::new();
        if std::io::stdin().read_line(&mut line).is_err() || line.trim() != "YES" {
            println!("{}", dism_rules::tr!("Отменено."));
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
                ItemStatus::Unsupported => dism_rules::tr!("нет движка"),
                ItemStatus::NoApplicable => dism_rules::tr!("не применимо"),
                ItemStatus::Skipped => dism_rules::tr!("пропущено"),
                ItemStatus::Cancelled => dism_rules::tr!("отменено"),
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
                    println!("{}", dism_rules::tf!("     └ по дискам: {0}", format!("{:}", dism_rules::drives_text(&res.drives))));
                }
            } else if !matches!(res.status, ItemStatus::Done) {
                println!("{:<58} {:>12}  {}", truncate(&res.name, 58), "", status);
            }
            if res.errors > 0 {
                println!("{}", dism_rules::tf!("     └ ошибок: {0}", format!("{:}", res.errors)));
            }
            for n in res.notes.iter().take(2) {
                println!("     └ {n}");
            }
        }
        results.extend(r);
    }

    let (bytes, files, errors, skipped) = summarize(&results);
    println!("{:-<78}", "");
    println!("{}", dism_rules::tf!("{0}: {1} в {2} файлах; ошибок: {3}; пропущено правил: {4}", format!("{:}", if mode_clean { dism_rules::tr!("Освобождено") } else { dism_rules::tr!("Можно освободить") }), format!("{:}", human_bytes(bytes)), format!("{:}", files), format!("{:}", errors), format!("{:}", skipped)));
    let per_disk = dism_rules::drives_text(&dism_rules::drives_of(&results));
    if !per_disk.is_empty() {
        println!("{}", dism_rules::tf!("по дискам: {0}", format!("{:}", per_disk)));
    }
    println!("{}", dism_rules::tf!("(всего весов прогресса: {0})", format!("{:}", total_work)));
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
        let verified = if def.checked { dism_rules::tr!("проверено") } else { dism_rules::tr!("не проверено") };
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
            if entry.enabled { dism_rules::tr!("включена") } else { dism_rules::tr!("отключена") },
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
        let verified = if def.checked { dism_rules::tr!("проверено") } else { dism_rules::tr!("не проверено") };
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
        println!("{}", dism_rules::tr!("Укажите файл профиля: --import-tweaker \"профиль.json\" [--out \"набор.txt\"]"));
        return 2;
    }
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) => {
            println!("{}", dism_rules::tf!("Не удалось прочитать {0}: {1}", format!("{:}", path), format!("{:}", error)));
            return 2;
        }
    };
    let profile = match crate::tweaker_profile::parse_profile(&text) {
        Ok(profile) => profile,
        Err(error) => {
            println!("{}", dism_rules::tf!("Профиль не прочитан: {0}", format!("{:}", error)));
            return 2;
        }
    };
    let import =
        crate::tweaker_profile::prepare(&profile.ids, &dism_rules::tweaks::catalog());
    println!("{}", dism_rules::tf!("профиль версии {0}: {1}", format!("{:}", profile.version), format!("{:}", import.summary())));
    if !import.unknown.is_empty() {
        println!("{}", dism_rules::tf!("не перенесены: {0}", format!("{:}", import.unknown.join(", "))));
    }
    if import.is_empty() {
        println!();
        println!("{}", dism_rules::tr!("Ни одна настройка этого профиля ещё не перенесена в программу."));
        return 0;
    }
    println!("{}", dism_rules::tf!("будут отмечены: {0}", format!("{:}", import.known.join(", "))));
    let preset_text = crate::presets::render(&import.preset);
    match out.map(str::trim).filter(|path| !path.is_empty()) {
        Some(path) => match std::fs::write(path, preset_text) {
            Ok(()) => {
                println!("{}", dism_rules::tf!("набор сохранён: {0}", format!("{:}", path)));
                0
            }
            Err(error) => {
                println!("{}", dism_rules::tf!("Не удалось записать {0}: {1}", format!("{:}", path), format!("{:}", error)));
                2
            }
        },
        None => {
            println!();
            print!("{preset_text}");
            println!();
            println!("{}", dism_rules::tr!("Чтобы сохранить: добавьте --out \"путь\\набор.txt\"."));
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
        println!("{}", dism_rules::tr!("Укажите файл набора: --plan-preset \"путь\\набор.txt\""));
        return 2;
    }
    let path = std::path::Path::new(path);
    let preset = match crate::presets::load_preset(path) {
        Ok(preset) => preset,
        Err(error) => {
            println!("{}", dism_rules::tf!("Не удалось прочитать набор: {0}", format!("{:}", error)));
            return 2;
        }
    };
    let plan = crate::run_plan::build(
        &preset,
        rules,
        probe,
        &dism_rules::tf!("набор «{0}»", format!("{:}", crate::presets::title_of(path))),
    );
    println!("{}", plan.source);
    println!("{}", plan.preview(25));
    println!();
    if plan.is_empty() {
        println!("{}", dism_rules::tr!("Запускать нечего."));
    } else {
        println!("{}", dism_rules::tr!("Это предварительный просмотр: ничего не изменено."));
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
    println!("{}", dism_rules::tf!("место запуска: {0}", format!("{:}", place.label())));
    println!("{}", dism_rules::tf!("исполняемый файл: {0}", format!("{:}", exe.display())));
    println!("{}", dism_rules::tf!("  может ли обычный пользователь его изменить: {0}", format!("{:}", answer(dism_rules::winapi::users_may_change(&exe)))));
    println!("{}", dism_rules::tf!("папка: {0}", format!("{:}", dir.display())));
    println!("{}", dism_rules::tf!("  может ли обычный пользователь заменить в ней записи: {0}", format!("{:}", answer(dism_rules::winapi::users_may_replace_children(&dir)))));
    println!();
    println!("{}", place.detail());
    0
}

fn answer(value: Option<bool>) -> &'static str {
    match value {
        Some(true) => dism_rules::tr!("да"),
        Some(false) => dism_rules::tr!("нет"),
        None => dism_rules::tr!("неизвестно (считается «нельзя»)"),
    }
}

/// Print every cleanup rule with its level, group and availability.
///
/// The level is what the "уровень 0 — есть риск" warning counts: 0 is risky,
/// 1 — better keep, 2 — can be removed, 3 — recommended.
fn list_rules(rules: &RuleSet) -> i32 {
    println!("{}", dism_rules::tf!("Правила очистки: {0} (встроенный набор Data.xml)\n", format!("{:}", rules.cleanup.len())));
    let mut by_level: std::collections::BTreeMap<u8, Vec<&dism_rules::CleanItem>> =
        std::collections::BTreeMap::new();
    for item in &rules.cleanup {
        by_level.entry(item.level).or_default().push(item);
    }
    for (level, items) in &by_level {
        let title = match level {
            0 => dism_rules::tr!("уровень 0 — есть риск"),
            1 => dism_rules::tr!("уровень 1 — лучше сохранить"),
            2 => dism_rules::tr!("уровень 2 — можно удалить"),
            _ => dism_rules::tr!("уровень 3 — рекомендуется удалить"),
        };
        let supported = items.iter().filter(|i| i.is_supported()).count();
        println!("{}", dism_rules::tf!("== {0}: {1} правил, выполняются {2} ==", format!("{:}", title), format!("{:}", items.len()), format!("{:}", supported)));
        for item in items {
            let mark = if item.is_supported() { " " } else { "✗" };
            println!(
                " {mark} {:<52} {:<22} {}",
                truncate(&item.name, 52),
                truncate(&item.group, 22),
                if item.is_supported() { "" } else { dism_rules::tr!("нет движка") }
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
        println!("{}", dism_rules::tr!("укажите номера KB через запятую, например: --remove-updates KB5011048"));
        return 2;
    }
    let (items, source) = match dism_rules::updates::list() {
        Ok(v) => v,
        Err(e) => {
            println!("{}", dism_rules::tf!("список обновлений недоступен: {0}", format!("{:}", e)));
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
            println!("{}", dism_rules::tf!("{0}: не найдено среди установленных", format!("{:}", kb)));
            continue;
        }
        for name in packages {
            targets.push((kb.clone(), name));
        }
    }
    if targets.is_empty() {
        println!("{}", dism_rules::tr!("нечего удалять"));
        return 2;
    }
    println!("{}", dism_rules::tf!("к удалению: {0} пакетов (источник списка: {1}){2}", format!("{:}", targets.len()), format!("{:}", source.label()), format!("{:}", if dry_run { dism_rules::tr!(", режим «только план»") } else { "" })));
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
        println!("{}", dism_rules::tr!("укажите путь к .msu, .cab или папке: --install-update C:\\path\\KB123.msu"));
        return 2;
    }
    let path = std::path::PathBuf::from(raw.trim().trim_matches('"'));
    let kind = dism_rules::updates::classify(&path);
    println!("{}", dism_rules::tf!("установка: {0} (тип: {1}){2}", format!("{:}", path.display()), format!("{:?}", kind), format!("{:}", if dry_run { dism_rules::tr!(", режим «только план»") } else { "" })));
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
            println!("{}", dism_rules::tf!("Установленные обновления: {0} (источник: {1}), за {2} мс", format!("{:}", items.len()), format!("{:}", source.label()), format!("{:}", started.elapsed().as_millis())));
            let rows = dism_rules::updates::group_by_kb(&items);
            println!("{}", dism_rules::tf!("уникальных обновлений: {0}", format!("{:}", rows.len())));
            println!("{:-<88}", "");
            println!("{:<14} {:<10} {:<16} {:<14} {}", "KB", dism_rules::tr!("Пакетов"), dism_rules::tr!("Установлено"), dism_rules::tr!("Состояние"), dism_rules::tr!("Клиент"));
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
            println!("{}", dism_rules::tf!("Список обновлений недоступен: {0}", format!("{:}", e)));
            println!();
            println!("{}", dism_rules::tr!("Пробовались DISM API и реестр CBS. Если недоступны оба,"));
            println!("{}", dism_rules::tr!("история обновлений не читается — остальные вкладки работают."));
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
                println!("{}", dism_rules::tf!("Предустановленные пакеты AppX: {0} шт., за {1} мс", format!("{:}", items.len()), format!("{:}", started.elapsed().as_millis())));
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
                println!("{}", dism_rules::tf!("Предустановленные пакеты недоступны: {0}", format!("{:}", e)));
                5
            }
        };
    }
    match dism_rules::appx::list_with_source(all_users) {
        Ok((items, source)) => {
            println!("{}", dism_rules::tf!("Приложения AppX{0}: {1} шт., за {2} мс (источник: {3})", format!("{:}", if all_users { dism_rules::tr!(" (все пользователи)") } else { "" }), format!("{:}", items.len()), format!("{:}", started.elapsed().as_millis()), format!("{:}", source.label())));
            println!("{:-<92}", "");
            for p in &items {
                let mark = if p.is_framework {
                    dism_rules::tr!(" [зависимость]")
                } else if p.warning().is_some() {
                    dism_rules::tr!(" [осторожно]")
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
            println!("{}", dism_rules::tf!("зависимостей: {0}; пакетов с предупреждением: {1}", format!("{:}", deps), format!("{:}", items.iter().filter(|p| p.warning().is_some()).count())));
            0
        }
        Err(e) => {
            println!("{}", dism_rules::tf!("Список AppX недоступен: {0}", format!("{:}", e)));
            println!();
            println!("{}", dism_rules::tr!("Чтение идёт через Get-AppxPackage. Если служба AppX недоступна,"));
            println!("{}", dism_rules::tr!("удалить или перечислить пакеты нельзя — остальные вкладки работают."));
            5
        }
    }
}

/// Enable or disable one Windows feature from the command line.
fn change_feature(name: &str, enable: bool, dry_run: bool) -> i32 {
    let name = name.trim();
    if name.is_empty() {
        println!("{}", dism_rules::tr!("укажите имя компонента после --enable-feature / --disable-feature"));
        return 2;
    }
    println!(
        "{}: {name}{}",
        if enable { dism_rules::tr!("включение") } else { dism_rules::tr!("отключение") },
        if dry_run { dism_rules::tr!(", режим «только план»") } else { "" }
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
            println!("{}", dism_rules::tf!("{0}: {1} (включено {2}, в ожидании {3}), источник {4}, за {5} мс", format!("{:}", if capabilities { dism_rules::tr!("Дополнительные возможности") } else { dism_rules::tr!("Компоненты Windows") }), format!("{:}", total), format!("{:}", enabled), format!("{:}", pending), format!("{:}", source.label()), format!("{:}", started.elapsed().as_millis())));
            println!("{:-<76}", "");
            for i in items.iter() {
                println!("{:<56} {}", truncate(&i.name, 56), i.state.label());
            }
            0
        }
        Err(e) => {
            println!("{}", dism_rules::tf!("DISM недоступен: {0}", format!("{:}", e)));
            println!();
            println!("{}", dism_rules::tr!("Список читается командой dism /online /get-features, а если она"));
            println!("{}", dism_rules::tr!("не отвечает — через DismApi.dll. Когда не работает ни то, ни другое,"));
            println!("{}", dism_rules::tr!("остальные функции программы при этом доступны."));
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
    println!("{}", dism_rules::tf!("\nнастроек: {0} (всего в правилах {1}), состояние не определено: {2}", format!("{:}", shown), format!("{:}", rules.opt_count()), format!("{:}", unknown)));
    0
}

/// Markdown table with every available setting and its current value.
fn report_optimizations(rules: &RuleSet, probe: &WinProbe) -> i32 {
    println!("{}", dism_rules::tr!("| Группа | Настройка | Сейчас | Вид |"));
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
                    dism_rules::model::OptKind::CheckBox => dism_rules::tr!("флажок"),
                    dism_rules::model::OptKind::Combo => dism_rules::tr!("выбор"),
                }
            );
        }
    }
    println!();
    println!("{}", dism_rules::tf!("всего настроек: {0}", format!("{:}", shown)));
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
            println!("{}", dism_rules::tf!("набор сохранён: {0} ({1} настроек)", format!("{:}", path), format!("{:}", count)));
            0
        }
        Err(e) => {
            eprintln!("{}", dism_rules::tf!("не удалось записать {0}: {1}", format!("{:}", path), format!("{:}", e)));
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
            println!("{}", dism_rules::tf!("   доступна: {0}, текущее: {1} ({2})", format!("{:}", dism_rules::optimize::available(item, probe)), format!("{:?}", dism_rules::optimize::current(item, probe)), format!("{:}", dism_rules::optimize::describe(
                    item,
                    dism_rules::optimize::current(item, probe)
                ))));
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
                println!("{}", dism_rules::tf!("   -> {0}: действий {1}", format!("{:}", dism_rules::optimize::describe(item, value)), format!("{:}", actions.len())));
                for (n, action) in actions.iter().enumerate() {
                    println!("      [{}] {:?}", n + 1, action);
                }
            }
        }
    }
    if found == 0 {
        println!("{}", dism_rules::tf!("настройка по запросу «{0}» не найдена", format!("{:}", needle)));
        return 2;
    }
    println!("{}", dism_rules::tf!("\nнайдено настроек: {0}", format!("{:}", found)));
    0
}

fn list_apps() -> i32 {
    let started = std::time::Instant::now();
    let apps = dism_rules::apps::enumerate();
    println!("{}", dism_rules::tf!("Установленные программы (реестр Uninstall): {0} шт.", format!("{:}", apps.len())));
    println!("{}", dism_rules::tf!("загружено за {0} мс", format!("{:}", started.elapsed().as_millis())));
    println!("{:-<104}", "");
    println!(
        "{:<46} {:<16} {:<22} {:>10}",
        dism_rules::tr!("Название"), dism_rules::tr!("Версия"), dism_rules::tr!("Издатель"), dism_rules::tr!("Размер")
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
    println!("{}", dism_rules::tf!("итого: {0} программ, битых записей: {1}, суммарный размер: {2}", format!("{:}", apps.len()), format!("{:}", broken), format!("{:}", dism_rules::human_bytes(total))));
    println!("{}", dism_rules::tr!("(размер показан по данным самих программ, часть установщиков его не пишет)"));
    0
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_string();
    }
    let cut: String = s.chars().take(n.saturating_sub(1)).collect();
    format!("{cut}…")
}
