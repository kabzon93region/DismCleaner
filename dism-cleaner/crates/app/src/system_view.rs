//! "Сведения" tab: what this computer and this copy of the program are.
//!
//! Everything here is read-only: the tab reads the registry, the memory status and
//! the free space, then shows it. Nothing here changes the system or the program;
//! the only write is the report file the user asks for, saved next to the presets.
//! That is why this tab can be trusted even in a portable copy.

use std::path::PathBuf;

use eframe::egui;
use egui::RichText;

use dism_rules::{human_bytes, RuleSet, WinProbe};

/// One value group shown on the tab.
pub struct Info {
    /// System name, e.g. «Windows 10 Pro 22H2 (сборка 19045.4046)».
    pub system: String,
    /// Processor description from Windows.
    pub cpu: String,
    /// Memory line, or `None` when Windows did not answer.
    pub memory: Option<String>,
    /// How long Windows has been running.
    pub uptime: Option<String>,
    /// Computer name.
    pub computer: String,
    /// Fixed drives with free space, in the order Windows returned them.
    pub drives: Vec<(String, u64)>,
    /// Program version.
    pub version: String,
    /// Where this copy runs from: installed or portable.
    pub place: &'static str,
    /// Counts of what this build knows.
    pub rules: usize,
    pub tweaks: usize,
    pub services: usize,
    /// Reasons Windows says a restart is required; empty means none.
    pub pending: Vec<String>,
}

/// Format a duration in the words a person reads.
pub fn format_uptime(seconds: u64) -> String {
    let days = seconds / 86_400;
    let hours = (seconds % 86_400) / 3_600;
    let minutes = (seconds % 3_600) / 60;
    if days > 0 {
        dism_rules::tf!("{0} д {1} ч {2} мин", format!("{:}", days), format!("{:}", hours), format!("{:}", minutes))
    } else if hours > 0 {
        dism_rules::tf!("{0} ч {1} мин", format!("{:}", hours), format!("{:}", minutes))
    } else if minutes > 0 {
        dism_rules::tf!("{0} мин", format!("{:}", minutes))
    } else {
        dism_rules::tr!("меньше минуты").to_string()
    }
}

/// «15,6 ГБ всего, свободно 9,1 ГБ (58%)» — or only what Windows told us.
pub fn format_memory(total: Option<u64>, available: Option<u64>) -> Option<String> {
    let total = total?;
    if total == 0 {
        return None;
    }
    let mut text = dism_rules::tf!("{0} всего", format!("{:}", human_bytes(total)));
    if let Some(available) = available {
        let percent = (available as f64 / total as f64 * 100.0).round() as u32;
        text.push_str(&dism_rules::tf!(", свободно {0} ({1}%)", format!("{:}", human_bytes(available)), format!("{:}", percent)));
    }
    Some(text)
}

/// Read everything the tab shows. Never changes anything.
pub fn collect(probe: &WinProbe, rules: &RuleSet, place: crate::install::LaunchPlace) -> Info {
    let product = dism_rules::winapi::reg_string(
        r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion",
        "ProductName",
    )
    .unwrap_or_else(|| "Windows".to_string());
    let edition = dism_rules::winapi::reg_string(
        r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion",
        "DisplayVersion",
    );
    let build = probe.version.0[2];
    let ubr = dism_rules::winapi::reg_dword(
        r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion",
        "UBR",
    );
    let mut system = product;
    if let Some(edition) = edition {
        system.push(' ');
        system.push_str(&edition);
    }
    match ubr {
        Some(ubr) => system.push_str(&dism_rules::tf!(" (сборка {0}.{1})", format!("{:}", build), format!("{:}", ubr))),
        None => system.push_str(&dism_rules::tf!(" (сборка {0})", format!("{:}", build))),
    }
    system.push_str(&format!(", {}", arch_name(probe)));

    let cpu = dism_rules::winapi::reg_string(
        r"HKLM\HARDWARE\DESCRIPTION\System\CentralProcessor\0",
        "ProcessorNameString",
    )
    .map(|name| name.trim().to_string())
    .filter(|name| !name.is_empty())
    .unwrap_or_else(|| dism_rules::tr!("неизвестно").to_string());

    let (memory_total, memory_available) = match dism_rules::winapi::memory_status() {
        Some((total, available)) => (Some(total), Some(available)),
        None => (None, None),
    };

    let drives = dism_rules::winapi::fixed_drives()
        .into_iter()
        .filter_map(|drive| {
            let path = std::path::PathBuf::from(format!("{drive}\\"));
            dism_rules::winapi::free_space(&path).map(|free| (drive, free))
        })
        .collect();

    Info {
        system,
        cpu,
        memory: format_memory(memory_total, memory_available),
        uptime: dism_rules::winapi::uptime_seconds().map(format_uptime),
        computer: std::env::var("COMPUTERNAME").unwrap_or_else(|_| dism_rules::tr!("этот компьютер").to_string()),
        drives,
        version: env!("CARGO_PKG_VERSION").to_string(),
        place: place.label(),
        rules: rules.cleanup.len(),
        tweaks: dism_rules::tweaks::catalog().len(),
        services: dism_rules::services::catalog().len(),
        pending: pending_reboot_reasons(),
    }
}

fn arch_name(probe: &WinProbe) -> &'static str {
    match probe.arch {
        0 => "x86",
        5 => "ARM",
        6 => "IA64",
        9 => "x64",
        12 => "ARM64",
        _ => "?",
    }
}

/// Why Windows says a restart is pending, in words a person reads.
///
/// Only reads three well-known flags; if a key is absent, that reason is absent.
pub fn pending_reboot_reasons() -> Vec<String> {
    let mut reasons = Vec::new();
    if dism_rules::winapi::reg_key_exists(
        r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Component Based Servicing\RebootPending",
    ) {
        reasons.push(dism_rules::tr!("обновления компонентов").to_string());
    }
    if dism_rules::winapi::reg_key_exists(
        r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired",
    ) {
        reasons.push(dism_rules::tr!("обновления Windows").to_string());
    }
    if dism_rules::winapi::reg_query(
        r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager",
        Some("PendingFileRenameOperations"),
    )
    .is_some()
    {
        reasons.push(dism_rules::tr!("замена файлов при перезагрузке").to_string());
    }
    reasons
}

/// The same values as text, for the report file.
pub fn info_text(info: &Info) -> String {
    let mut text = String::new();
    text.push_str(dism_rules::tr!("Dism+++: сведения о компьютере\n"));
    text.push('\n');
    text.push_str(&dism_rules::tf!("ОС: {0}\n", format!("{:}", info.system)));
    text.push_str(&dism_rules::tf!("Компьютер: {0}\n", format!("{:}", info.computer)));
    text.push_str(&dism_rules::tf!("Процессор: {0}\n", format!("{:}", info.cpu)));
    text.push_str(&dism_rules::tf!("Время работы: {0}\n", format!("{:}", info.uptime.as_deref().unwrap_or(dism_rules::tr!("неизвестно")))));
    text.push_str(&dism_rules::tf!("Память: {0}\n", format!("{:}", info.memory.as_deref().unwrap_or(dism_rules::tr!("неизвестно")))));
    text.push_str(&dism_rules::tf!("Перезагрузка: {0}\n", format!("{:}", if info.pending.is_empty() {
            dism_rules::tr!("не требуется").to_string()
        } else {
            dism_rules::tf!("требуется ({0})", format!("{:}", info.pending.join(", ")))
        })));
    text.push('\n');
    text.push_str(dism_rules::tr!("Диски (свободно):\n"));
    for (drive, free) in &info.drives {
        text.push_str(&format!("  {drive}: {}\n", human_bytes(*free)));
    }
    text.push('\n');
    text.push_str(dism_rules::tr!("Программа:\n"));
    text.push_str(&dism_rules::tf!("  версия: {0}\n", format!("{:}", info.version)));
    text.push_str(&dism_rules::tf!("  режим: {0}\n", format!("{:}", info.place)));
    text.push_str(&dism_rules::tf!("  правил очистки: {0}, настроек: {1}, служб: {2}\n", format!("{:}", info.rules), format!("{:}", info.tweaks), format!("{:}", info.services)));
    text.push('\n');
    text.push_str(dism_rules::tr!("Сведения только прочитаны: отчёт ничего не меняет.\n"));
    text
}

#[derive(Default)]
pub struct SystemView {
    info: Option<Info>,
    status: String,
}

impl SystemView {
    fn refresh(&mut self, rules: &RuleSet, probe: &WinProbe, place: crate::install::LaunchPlace) {
        self.info = Some(collect(probe, rules, place));
        self.status = dism_rules::tr!("обновлено").to_string();
    }

    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        rules: &RuleSet,
        probe: &WinProbe,
        place: crate::install::LaunchPlace,
    ) {
        if self.info.is_none() {
            self.refresh(rules, probe, place);
        }
        ui.horizontal(|ui| {
            if ui.button(dism_rules::tr!("Обновить")).clicked() {
                self.refresh(rules, probe, place);
            }
            if ui
                .button(dism_rules::tr!("Сохранить в файл"))
                .on_hover_text(dism_rules::tr!("Записать эти же сведения в текстовый файл рядом с наборами"))
                .clicked()
            {
                self.save();
            }
            if !self.status.is_empty() {
                ui.label(RichText::new(&self.status).small().color(crate::theme::muted()));
            }
        });
        ui.add_space(6.0);
        let Some(info) = &self.info else {
            return;
        };
        egui::ScrollArea::vertical()
            .id_salt("system_info")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                section(ui, dism_rules::tr!("Система"));
                row(ui, dism_rules::tr!("ОС"), &info.system);
                row(ui, dism_rules::tr!("Компьютер"), &info.computer);
                row(ui, dism_rules::tr!("Процессор"), &info.cpu);
                row(ui, dism_rules::tr!("Время работы"), info.uptime.as_deref().unwrap_or(dism_rules::tr!("неизвестно")));
                let pending = if info.pending.is_empty() {
                    dism_rules::tr!("не требуется").to_string()
                } else {
                    dism_rules::tf!("требуется: {0}", format!("{:}", info.pending.join(", ")))
                };
                row(ui, dism_rules::tr!("Перезагрузка"), &pending);
                if let Some(memory) = &info.memory {
                    row(ui, dism_rules::tr!("Память"), memory);
                } else {
                    row(ui, dism_rules::tr!("Память"), dism_rules::tr!("неизвестно"));
                }
                ui.add_space(8.0);
                section(ui, dism_rules::tr!("Диски (свободно)"));
                if info.drives.is_empty() {
                    row(ui, "—", dism_rules::tr!("ни одного диска Windows не вернула"));
                }
                for (drive, free) in &info.drives {
                    row(ui, drive, &human_bytes(*free));
                }
                ui.add_space(8.0);
                section(ui, dism_rules::tr!("Программа"));
                row(ui, dism_rules::tr!("Версия"), &info.version);
                row(ui, dism_rules::tr!("Режим"), info.place);
                row(
                    ui,
                    dism_rules::tr!("Что умеет эта версия"),
                    &dism_rules::tf!("правил очистки: {0}, настроек: {1}, служб: {2}", format!("{:}", info.rules), format!("{:}", info.tweaks), format!("{:}", info.services)),
                );
                ui.add_space(8.0);
                ui.label(
                    RichText::new(
                        dism_rules::tr!("Сведения только читаются: вкладка ничего не меняет на этом ПК и в программе. «Сохранить в файл» пишет только текстовый отчёт рядом с наборами."),
                    )
                    .small()
                    .color(crate::theme::muted()),
                );
            });
    }

    /// Write the same values to a text file next to the presets.
    fn save(&mut self) {
        let Some(info) = &self.info else {
            self.status = dism_rules::tr!("нечего сохранять").to_string();
            return;
        };
        let text = info_text(info);
        let dir = crate::presets::dir()
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(crate::presets::dir);
        if let Err(error) = std::fs::create_dir_all(&dir) {
            self.status = dism_rules::tf!("не удалось создать {0}: {1}", format!("{:}", dir.display()), format!("{:}", error));
            return;
        }
        let stamp: String = dism_rules::winapi::local_time_text()
            .chars()
            .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
            .collect();
        let path = dir.join(format!("system-info-{stamp}.txt"));
        match std::fs::write(&path, text) {
            Ok(()) => {
                self.status = dism_rules::tf!("сохранено: {0}", format!("{:}", path.display()));
                crate::logging::info(dism_rules::tf!("сведения: отчёт сохранён в {0}", format!("{:}", path.display())));
            }
            Err(error) => self.status = dism_rules::tf!("не сохранено: {0}", format!("{:}", error)),
        }
    }
}

fn section(ui: &mut egui::Ui, title: &str) {
    ui.label(RichText::new(title).strong());
}

fn row(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(format!("{label}: ")).color(crate::theme::muted()));
        ui.label(value);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uptime_says_days_hours_and_minutes() {
        assert_eq!(format_uptime(0), "меньше минуты");
        assert_eq!(format_uptime(59), "меньше минуты");
        assert_eq!(format_uptime(60), "1 мин");
        assert_eq!(format_uptime(3_600), "1 ч 0 мин");
        assert_eq!(format_uptime(3_600 + 25 * 60), "1 ч 25 мин");
        assert_eq!(format_uptime(86_400 * 3 + 3_600 * 4 + 60 * 12), "3 д 4 ч 12 мин");
    }

    #[test]
    fn memory_line_has_total_and_free_when_both_are_known() {
        let gib = 1024u64 * 1024 * 1024;
        let line = format_memory(Some(16 * gib), Some(8 * gib)).expect("строка");
        assert!(line.contains("ГБ"), "{line}");
        assert!(line.contains("свободно"), "{line}");
        assert!(line.contains("50%"), "{line}");
        // Only the total is known: do not invent the rest.
        let line = format_memory(Some(16 * gib), None).expect("строка");
        assert!(!line.contains("свободно"), "{line}");
        assert!(format_memory(None, None).is_none());
        assert!(format_memory(Some(0), Some(0)).is_none());
    }

    #[test]
    fn the_tab_reads_plausible_values_and_changes_nothing() {
        // Read-only by construction; the point is that the numbers come from this
        // machine, not from a placeholder.
        let probe = WinProbe::new(std::path::PathBuf::from("."));
        let rules = dism_rules::parse::parse_ruleset("<Data></Data>", &dism_rules::Lang::default())
            .expect("правила");
        let info = collect(&probe, &rules, crate::install::LaunchPlace::Portable);
        assert!(info.system.starts_with("Windows"), "{}", info.system);
        assert!(!info.cpu.is_empty());
        assert!(info.computer.len() >= 2, "{}", info.computer);
        assert!(info.memory.is_some(), "Windows должна рассказать про память");
        assert!(info.uptime.is_some());
        assert_eq!(info.place, crate::install::LaunchPlace::Portable.label());
        assert!(info.tweaks > 0);
        assert!(info.services > 0);
    }

    fn fake_info() -> Info {
        Info {
            system: "Windows 10 Pro 22H2 (сборка 19045.1), x64".to_string(),
            cpu: "Тестовый процессор".to_string(),
            memory: Some("16,0 ГБ всего, свободно 8,0 ГБ (50%)".to_string()),
            uptime: Some("1 ч 2 мин".to_string()),
            computer: "TEST-PC".to_string(),
            drives: vec![("C:".to_string(), 1024)],
            version: "1.0.1".to_string(),
            place: "переносимая копия — только просмотр",
            rules: 3,
            tweaks: 12,
            services: 10,
            pending: vec!["обновления Windows".to_string()],
        }
    }

    #[test]
    fn the_report_text_has_every_value_and_the_restart_reason() {
        let text = info_text(&fake_info());
        assert!(text.contains("Windows 10 Pro"), "{text}");
        assert!(text.contains("TEST-PC"), "{text}");
        assert!(text.contains("1 ч 2 мин"), "{text}");
        assert!(text.contains("обновления Windows"), "{text}");
        assert!(text.contains("C:"), "{text}");
        assert!(text.contains("правил очистки: 3"), "{text}");
        assert!(text.contains("ничего не меняет"), "{text}");
        // A machine with nothing pending says so instead of staying silent.
        let mut info = fake_info();
        info.pending.clear();
        assert!(info_text(&info).contains("не требуется"));
    }

    #[test]
    fn restart_reasons_are_read_without_changing_anything() {
        // Read-only by construction: the function only asks Windows about flags.
        let reasons = pending_reboot_reasons();
        assert!(reasons.iter().all(|reason| !reason.trim().is_empty()));
    }

    #[test]
    fn a_missing_rule_set_is_just_zero_rules_not_a_panic() {
        let rules = dism_rules::parse::parse_ruleset("<Data></Data>", &dism_rules::Lang::default())
            .expect("правила");
        assert_eq!(rules.cleanup.len(), 0);
    }
}
