//! egui front-end: five tabs, with the cleanup tab fully wired to the engine.

use std::sync::Arc;
use std::time::Duration;

use eframe::egui;
use egui::{Color32, RichText};

use dism_rules::engine::ItemStatus;
use dism_rules::{human_bytes, ItemResult, RuleSet, WinProbe};

use crate::appx_view::AppxView;
use crate::apps_view::AppsView;
use crate::features_view::FeaturesView;
use crate::optimize_view::OptimizeView;
use crate::updates_view::UpdatesView;
use crate::logging;
use crate::worker::{Command, Event, Mode, Worker};

/// Which list the «Запуск» tab shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum StartupPage {
    Services,
    Autostart,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Cleanup,
    Tweaks,
    Services,
    Appx,
    Updates,
    Optimize,
    Features,
    Apps,
    System,
}

/// A result window: "освобождено 73.9 ГБ" with the details behind the number.
///
/// The journal stays as the full history, but a finished operation must say what
/// it did in the user's face — otherwise the result scrolls away unnoticed.
#[derive(Clone)]
struct Popup {
    title: String,
    headline: String,
    /// Label/value pairs shown under the headline.
    rows: Vec<(String, String)>,
    /// Free-form lines for the tabs that only have text to report.
    lines: Vec<String>,
    ok: bool,
    copy: String,
}

impl Popup {
    fn new(title: impl Into<String>, headline: impl Into<String>) -> Popup {
        Popup {
            title: title.into(),
            headline: headline.into(),
            rows: Vec::new(),
            lines: Vec::new(),
            ok: true,
            copy: String::new(),
        }
    }

    fn row(&mut self, label: impl Into<String>, value: impl Into<String>) {
        self.rows.push((label.into(), value.into()));
    }

    fn line(&mut self, text: impl Into<String>) {
        self.lines.push(text.into());
    }
}

/// Text for the clipboard: the same numbers the window shows.
fn popup_plain(headline: &str, rows: &[(String, String)], lines: &[String]) -> String {
    let mut out = String::from(headline);
    out.push('\n');
    for (label, value) in rows {
        out.push_str(&format!("{label}: {value}\n"));
    }
    for line in lines {
        out.push_str(line);
        out.push('\n');
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum RowState {
    Idle,
    /// Rule was checked: its size is known.
    Measured,
    /// Rule was checked: there is nothing to clean.
    Empty,
    /// Rule was checked, but Windows does not report the size before cleaning
    /// (component store, DISM).
    UnknownSize,
    Cleaned,
    /// Something was removed, something else failed (locked or no rights).
    Partial,
    Failed,
    Skipped,
    Unsupported,
    NotApplicable,
}

impl RowState {
    fn label(self) -> &'static str {
        match self {
            RowState::Idle => "",
            RowState::Measured => "измерено",
            RowState::Empty => "пусто",
            RowState::UnknownSize => "неизвестно",
            RowState::Cleaned => "очищено",
            RowState::Partial => "частично",
            RowState::Failed => "ошибки",
            RowState::Skipped => "пропущено",
            RowState::Unsupported => "нет движка",
            RowState::NotApplicable => "не применимо",
        }
    }

    /// Colour code: green — всё хорошо, grey — ничего не делали, orange —
    /// нужно внимание, red — не получилось.
    fn colour(self) -> Color32 {
        match self {
            RowState::Measured | RowState::Cleaned => Color32::from_rgb(150, 200, 150),
            RowState::Empty | RowState::Unsupported | RowState::NotApplicable => {
                Color32::from_rgb(150, 150, 150)
            }
            RowState::UnknownSize | RowState::Skipped | RowState::Partial => {
                Color32::from_rgb(230, 170, 80)
            }
            RowState::Failed => Color32::LIGHT_RED,
            RowState::Idle => Color32::GRAY,
        }
    }

    /// Plain-language explanation for the hover hint.
    fn hint(self) -> &'static str {
        match self {
            RowState::Idle => "Правило ещё не проверялось — нажмите «Сканировать».",
            RowState::Measured => {
                "Правило проверено, объём посчитан. Сколько и на каких дисках — справа и в панели \
                 с подробностями."
            }
            RowState::Empty => {
                "Правило проверено: удалять нечего — папок и файлов по этому пункту нет."
            }
            RowState::UnknownSize => {
                "Правило проверено, но Windows не сообщает размер заранее (очистка хранилища \
                 компонентов). Освобождённое место станет известно после очистки."
            }
            RowState::Cleaned => "Очистка выполнена, всё, что нашлось, удалено.",
            RowState::Partial => {
                "Очистка выполнена частично: часть файлов удалена, часть удалить не удалось. \
                 Причина и количество — в журнале."
            }
            RowState::Failed => {
                "Удалить ничего не удалось: нет прав или файлы заняты другими программами. \
                 Точная причина и количество — в журнале."
            }
            RowState::Skipped => {
                "Правило пропущено: его условие не удалось вычислить — например, путь берётся из \
                 реестра, а записи нет. Ничего не удалялось."
            }
            RowState::Unsupported => {
                "Эта версия программы пока не умеет выполнять такое правило — движка нет."
            }
            RowState::NotApplicable => {
                "Правило не подходит этой системе: другая версия Windows, нет нужной папки или \
                 другой режим работы."
            }
        }
    }
}

/// Turn one engine result into what the row shows. Kept outside the UI code so
/// it can be tested: "ошибки" must not appear after a run that deleted
/// everything, and "измерено" without a size is a lie.
fn row_state_for(mode: Mode, result: &ItemResult) -> RowState {
    match result.status {
        ItemStatus::Unsupported => RowState::Unsupported,
        ItemStatus::NoApplicable => RowState::NotApplicable,
        ItemStatus::Skipped => RowState::Skipped,
        ItemStatus::Cancelled => RowState::Idle,
        ItemStatus::Done => {
            // `errors` counts the failures that *remain*; locked entries queued
            // for the reboot are not in it.
            let hard_failures = result.errors;
            let nothing_removed =
                result.bytes == 0 && result.files == 0 && result.deferred == 0;
            let size_unknown = result
                .notes
                .iter()
                .any(|n| n.contains("объём заранее неизвестен"));
            if mode == Mode::Clean {
                if hard_failures == 0 {
                    if nothing_removed {
                        RowState::Empty
                    } else {
                        RowState::Cleaned
                    }
                } else if nothing_removed {
                    RowState::Failed
                } else {
                    RowState::Partial
                }
            } else if result.errors > 0 {
                RowState::Failed
            } else if result.bytes > 0 {
                RowState::Measured
            } else if size_unknown || result.files > 0 {
                // Something was found, but Windows does not report its size:
                // the component store, the driver store, restore points.
                RowState::UnknownSize
            } else {
                RowState::Empty
            }
        }
    }
}

struct Row {
    idx: usize,
    checked: bool,
    state: RowState,
    size: Option<u64>,
    /// Where this rule's bytes live: `('C', 1.6 ГБ), ('R', 56.9 ГБ)`.
    drives: Vec<(char, u64)>,
    /// Counters behind the status: they become the hover hint.
    files: u64,
    fail_denied: u64,
    fail_busy: u64,
    fail_other: u64,
    /// Entries queued for deletion at the next reboot.
    fail_deferred: u64,
}

/// `C:`, `R:`, or `прочее` for paths without a drive letter.
fn drive_label(drive: char) -> String {
    if drive == '?' {
        "прочее".to_string()
    } else {
        format!("{drive}:")
    }
}

/// "C: 1.6 ГБ, R: 56.9 ГБ" — the per-disk part of the summary lines.
fn drives_text(drives: &[(char, u64)]) -> String {
    drives
        .iter()
        .filter(|(_, bytes)| *bytes > 0)
        .map(|(drive, bytes)| format!("{} {}", drive_label(*drive), human_bytes(*bytes)))
        .collect::<Vec<_>>()
        .join(", ")
}

pub struct App {
    rules: Arc<RuleSet>,
    probe: Arc<WinProbe>,
    worker: Worker,
    rows: Vec<Row>,
    expert: bool,
    tab: Tab,
    progress: (u32, u32, String),
    running: Option<Mode>,
    log: Vec<String>,
    confirm: Option<Confirmed>,
    elevated: bool,
    selected: Option<usize>,
    show_log: bool,
    /// Was an egui menu/popup open when this frame started? Used to keep clicks
    /// on a drop-down from also hitting the list row under it.
    popup_open: bool,
    /// Process runs below medium integrity (a sandbox): Windows will refuse
    /// most deletions, so the UI has to say it up front.
    sandboxed: bool,
    /// Raw integrity level of the process (0x2000 = medium, 0x3000 = high).
    integrity: u32,
    /// Per-disk summary of the last run ("очищено: C: 1.4 ГБ"), kept visible in
    /// the status bar after the job is over.
    last_result: Option<String>,
    /// Result window of the last finished operation (shown automatically).
    popup: Option<Popup>,
    /// Same window kept for the «Итог» button.
    last_popup: Option<Popup>,
    /// When the running job started, to show how long it took.
    run_started: Option<std::time::Instant>,
    source: String,
    /// How far the loaded rule file can be trusted with real changes.
    trust: crate::trust::RulesTrust,
    /// Installed copy or a portable one. A portable copy may look, not change.
    place: crate::install::LaunchPlace,
    apps: AppsView,
    features: FeaturesView,
    appx: AppxView,
    updates: UpdatesView,
    optimize: OptimizeView,
    /// Ported Windows settings: reversible, each with a before-value snapshot.
    tweaks: crate::tweaks_view::TweaksView,
    services: crate::services_view::ServicesView,
    autostart: crate::autostart_view::AutostartView,
    startup_page: StartupPage,
    system: crate::system_view::SystemView,
    /// Set by `DISM_CLEANER_DEBUG_UI=1`: draws egui hit-test overlays and logs geometry.
    dbg: bool,
    dbg_rows: Vec<String>,
    dbg_last: f64,
    /// Screen rects of the drawn list rows and group headings, used to resolve
    /// mouse input by hand (see `resolve_list_input`).
    row_bands: Vec<(usize, egui::Rect)>,
    header_bands: Vec<(String, egui::Rect)>,
    collapsed: std::collections::HashSet<String>,
    list_scroll: f32,
    /// Native window handle, used to read the real cursor position.
    hwnd: usize,
    resync_done: bool,
    /// Name being typed in the "save preset" dialog; `None` means it is closed.
    preset_save_name: Option<String>,
    /// Preset files found on disk, refreshed when the menu opens.
    preset_files: Vec<std::path::PathBuf>,
    /// Last preset action result, shown in the log panel.
    preset_msg: Option<String>,
    /// Is the standalone «Поддержать проект» window open?
    support_open: bool,
    /// The old launcher's copy in the profile, while the user has not decided.
    legacy_root: Option<std::path::PathBuf>,
    /// Result line of the legacy copy window.
    legacy_status: String,
    /// A confirmed cleanup run waiting behind the support window.
    clean_gate: crate::support::Gate,
    /// What the gate will start when «ОК» is pressed.
    pending_run: Option<(Mode, Vec<usize>)>,
    /// A whole-machine preset shown for confirmation.
    preset_plan: Option<crate::run_plan::RunPlan>,
    /// Is the «which set to run» window open?
    preset_picker: bool,
    /// Is the «import a settings profile» window open?
    profile_picker: bool,
    /// A confirmed preset waiting behind the support window.
    preset_gate: crate::support::Gate,
    pending_preset: Option<crate::run_plan::RunPlan>,
    /// The preset run in progress (or just finished).
    preset_run: Option<crate::preset_run::PresetRun>,
}

/// What the user is agreeing to in the confirmation window.
///
/// The list of rules is copied when the window opens. Ticking another rule (or
/// unticking one) while the question is on screen must not change what the
/// button does: the run uses exactly what was shown.
#[derive(Clone)]
struct Confirmed {
    mode: Mode,
    /// Rule indices, in list order, frozen at the moment of the question.
    rules: Vec<usize>,
    bytes: u64,
    per_disk: String,
}

impl Confirmed {
    fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }
}
const CYRILLIC_TIP: &str = "Совместимо с правилами Dism++ (Data.xml, MIT).";

/// «Windows 10.0.19045, x64» instead of a debug dump of the version tuple.
fn os_text(probe: &dism_rules::cond::WinProbe) -> String {
    let arch = match probe.arch {
        0 => "x86",
        5 => "ARM",
        6 => "IA64",
        9 => "x64",
        12 => "ARM64",
        _ => "?",
    };
    let [major, minor, build, _] = probe.version.0;
    format!("Windows {major}.{minor} (сборка {build}), {arch}")
}

/// Short form of the rule source for the status bar: file names only.
fn short_source(source: &str) -> String {
    let names: Vec<String> = source
        .split(" + ")
        .map(|part| {
            std::path::Path::new(part.trim())
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(part.trim())
                .to_string()
        })
        .collect();
    names.join(" + ")
}

/// Smallest text size used anywhere in the window.
///
/// It equals the size the confirmation dialogs use, because those were the
/// easiest to read: nothing in the interface may go below it.
pub const FONT_MIN: f32 = 14.0;

impl App {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        rules: RuleSet,
        source: String,
        trust: crate::trust::RulesTrust,
        place: crate::install::LaunchPlace,
    ) -> App {
        // One readable text size everywhere: the size the confirmation dialogs
        // use. Nothing in the program is allowed to be smaller, and the rows are
        // high enough for this size (see `rowlist::ROW_H`).
        let mut style = (*cc.egui_ctx.style()).clone();
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.text_styles = [
            (
                egui::TextStyle::Small,
                egui::FontId::new(FONT_MIN, egui::FontFamily::Proportional),
            ),
            (
                egui::TextStyle::Body,
                egui::FontId::new(FONT_MIN, egui::FontFamily::Proportional),
            ),
            (
                egui::TextStyle::Button,
                egui::FontId::new(FONT_MIN, egui::FontFamily::Proportional),
            ),
            (
                egui::TextStyle::Monospace,
                egui::FontId::new(FONT_MIN, egui::FontFamily::Monospace),
            ),
            (
                egui::TextStyle::Heading,
                egui::FontId::new(FONT_MIN + 5.0, egui::FontFamily::Proportional),
            ),
        ]
        .into();
        let dbg = std::env::var_os("DISM_CLEANER_DEBUG_UI").is_some();
        cc.egui_ctx.set_style(style);

        let rules = Arc::new(rules);
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|p| p.to_path_buf()))
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        let probe = Arc::new(WinProbe::new(exe_dir));
        let worker = Worker::spawn(
            Arc::clone(&rules),
            Arc::clone(&probe),
            trust.mutating_allowed() && place.may_change(),
        );
        let rule_count = rules.cleanup.len();

        let rows = rules
            .cleanup
            .iter()
            .enumerate()
            .map(|(idx, item)| Row {
                idx,
                checked: item.level == 3 && item.is_supported(),
                state: if item.is_supported() {
                    RowState::Idle
                } else {
                    RowState::Unsupported
                },
                size: None,
                drives: Vec::new(),
                files: 0,
                fail_denied: 0,
                fail_busy: 0,
                fail_other: 0,
                fail_deferred: 0,
            })
            .collect();

        let elevated = dism_rules::winapi::is_elevated();
        logging::info(format!(
            "правил загружено: {} (источник: {source}), прав администратора: {elevated}",
            rules.cleanup.len()
        ));

        let mut app = App {
            rules,
            probe,
            worker,
            rows,
            expert: false,
            tab: Tab::Cleanup,
            progress: (0, 1, String::new()),
            running: None,
            log: vec![format!("Правила: {rule_count} правил из {source}")],
            confirm: None,
            elevated,
            selected: None,
            show_log: false,
            popup_open: false,
            sandboxed: {
                let level = dism_rules::winapi::integrity_level();
                level != 0 && level < 0x2000
            },
            integrity: dism_rules::winapi::integrity_level(),
            last_result: None,
            popup: None,
            last_popup: None,
            run_started: None,
            source,
            trust,
            place,
            apps: AppsView::default(),
            features: FeaturesView::default(),
            appx: AppxView::default(),
            updates: UpdatesView::default(),
            optimize: OptimizeView::default(),
            tweaks: crate::tweaks_view::TweaksView::default(),
        services: crate::services_view::ServicesView::default(),
        autostart: crate::autostart_view::AutostartView::default(),
        startup_page: StartupPage::Services,
        system: crate::system_view::SystemView::default(),
            dbg,
            dbg_rows: Vec::new(),
            dbg_last: 0.0,
            row_bands: Vec::new(),
            header_bands: Vec::new(),
            collapsed: std::collections::HashSet::new(),
            list_scroll: 0.0,
            hwnd: 0,
            resync_done: false,
            preset_save_name: None,
            preset_files: Vec::new(),
            preset_msg: None,
            support_open: false,
            legacy_root: None,
            legacy_status: String::new(),
            clean_gate: crate::support::Gate::default(),
            pending_run: None,
            preset_plan: None,
            preset_picker: false,
        profile_picker: false,
            preset_gate: crate::support::Gate::default(),
            pending_preset: None,
            preset_run: None,
        };
        app.legacy_root = Self::legacy_startup();
        app
    }

    /// The old launcher's copy in the profile, while the user has not been asked.
    fn legacy_startup() -> Option<std::path::PathBuf> {
        let root = crate::migration::legacy_root()?;
        if !crate::migration::looks_like_legacy(&root) {
            return None;
        }
        let marker = crate::presets::dir()
            .parent()
            .map(|data| data.join(".legacy-offer-seen"))
            .unwrap_or_else(|| crate::presets::dir().join(".legacy-offer-seen"));
        if marker.is_file() {
            return None;
        }
        Some(root)
    }

    fn checked_indices(&self) -> Vec<usize> {
        self.rows
            .iter()
            .filter(|r| {
                r.checked
                    && !matches!(r.state, RowState::Unsupported | RowState::NotApplicable)
            })
            .map(|r| r.idx)
            .collect()
    }

    fn selected_bytes(&self) -> u64 {
        self.rows
            .iter()
            .filter(|r| r.checked)
            .filter_map(|r| r.size)
            .sum()
    }

    /// Bytes per drive over the checked rules, biggest share first.
    fn selected_drives(&self) -> Vec<(char, u64)> {
        let mut map: std::collections::BTreeMap<char, u64> = std::collections::BTreeMap::new();
        for row in self.rows.iter().filter(|r| r.checked) {
            for (drive, bytes) in &row.drives {
                *map.entry(*drive).or_default() += bytes;
            }
        }
        let mut out: Vec<(char, u64)> = map.into_iter().collect();
        out.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        out
    }

    /// Result window for a finished scan/clean run.
    fn build_run_popup(
        &self,
        mode: Mode,
        bytes: u64,
        files: u64,
        errors: u64,
        deferred: u64,
        drives: &[(char, u64)],
    ) -> Popup {
        let mut popup = Popup::new(
            if mode == Mode::Clean { "Итог очистки" } else { "Итог оценки" },
            if mode == Mode::Clean {
                format!("Освобождено {}", human_bytes(bytes))
            } else {
                format!("Можно освободить {}", human_bytes(bytes))
            },
        );
        popup.ok = errors == 0;
        popup.row("Файлов", files.to_string());
        if errors > 0 {
            let denied: u64 = self.rows.iter().map(|r| r.fail_denied).sum();
            let busy: u64 = self.rows.iter().map(|r| r.fail_busy).sum();
            let other: u64 = self.rows.iter().map(|r| r.fail_other).sum();
            let mut reasons = Vec::new();
            if denied > 0 {
                reasons.push(format!("нет прав {denied}"));
            }
            if busy > 0 {
                reasons.push(format!("занято программами {busy}"));
            }
            if other > 0 {
                reasons.push(format!("прочее {other}"));
            }
            let text = if reasons.is_empty() {
                errors.to_string()
            } else {
                format!("{errors} ({})", reasons.join(", "))
            };
            popup.row("Ошибок", text);
        }
        if deferred > 0 {
            popup.row(
                "Отложено",
                format!("{deferred} — удалится при перезагрузке"),
            );
        }
        let per_disk = drives_text(drives);
        if !per_disk.is_empty() {
            popup.row("По дискам", per_disk);
        }
        if let Some(started) = self.run_started {
            let secs = started.elapsed().as_secs();
            popup.row(
                "Заняло",
                if secs >= 60 {
                    format!("{} мин {} с", secs / 60, secs % 60)
                } else {
                    format!("{secs} с")
                },
            );
        }
        // The five heaviest rules, so the total has a visible source.
        let mut heavy: Vec<(&str, u64)> = self
            .rows
            .iter()
            .filter(|r| r.checked)
            .filter_map(|r| r.size.map(|size| (self.rules.cleanup[r.idx].name.as_str(), size)))
            .filter(|(_, size)| *size > 0)
            .collect();
        heavy.sort_by(|a, b| b.1.cmp(&a.1));
        if !heavy.is_empty() {
            popup.lines.push("Больше всего дали:".to_string());
            for (name, size) in heavy.into_iter().take(5) {
                popup.lines.push(format!("  {name} — {}", human_bytes(size)));
            }
        }
        popup.copy = popup_plain(&popup.headline, &popup.rows, &popup.lines);
        popup
    }

    /// The window itself: headline, numbers, heavy rules, copy/close.
    fn result_window(&mut self, ctx: &egui::Context) {
        let Some(popup) = self.popup.clone() else {
            return;
        };
        let mut open = true;
        let mut close = false;
        egui::Window::new(&popup.title)
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(&popup.headline)
                        .heading()
                        .color(if popup.ok {
                            Color32::from_rgb(140, 200, 140)
                        } else {
                            Color32::from_rgb(230, 170, 80)
                        }),
                );
                ui.add_space(4.0);
                egui::Grid::new("popup-rows")
                    .num_columns(2)
                    .spacing([18.0, 4.0])
                    .show(ui, |ui| {
                        for (label, value) in &popup.rows {
                            ui.label(RichText::new(label).weak());
                            ui.label(RichText::new(value).monospace());
                            ui.end_row();
                        }
                    });
                if !popup.lines.is_empty() {
                    ui.add_space(6.0);
                    for line in &popup.lines {
                        ui.label(RichText::new(line).small());
                    }
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Копировать").clicked() {
                        ui.ctx().copy_text(popup.copy.clone());
                    }
                    if ui.button(RichText::new("Закрыть").strong()).clicked() {
                        close = true;
                    }
                });
            });
        if close || !open {
            self.popup = None;
        }
    }

    /// Show a plain-text result (updates, components, Appx, programs).
    fn show_text_result(&mut self, title: &str, text: String) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }
        let mut popup = Popup::new(
            title.to_string(),
            trimmed.lines().next().unwrap_or_default().to_string(),
        );
        for line in trimmed.lines().skip(1) {
            if !line.trim().is_empty() {
                popup.lines.push(line.trim().to_string());
            }
        }
        popup.copy = trimmed.to_string();
        self.last_popup = Some(popup.clone());
        self.popup = Some(popup);
    }

    /// The voluntary support window and any change waiting behind it.
    ///
    /// The window never changes anything by itself: a confirmed action starts only
    /// after the countdown and an explicit «ОК», and closing it drops the action.
    fn support_windows(&mut self, ctx: &egui::Context) {
        use crate::support::{self, GateResult};
        if self.support_open {
            let now = ctx.input(|input| input.time);
            if support::show(ctx, None, now).is_some() {
                self.support_open = false;
            }
        }
        if self.clean_gate.active() {
            match support::drive(ctx, &mut self.clean_gate) {
                GateResult::Allowed => {
                    if let Some((mode, rules)) = self.pending_run.take() {
                        self.start_with(mode, rules);
                    }
                }
                GateResult::Cancelled => self.pending_run = None,
                GateResult::Pending => {}
            }
        }
        if self.preset_gate.active() {
            match support::drive(ctx, &mut self.preset_gate) {
                GateResult::Allowed => {
                    if let Some(plan) = self.pending_preset.take() {
                        let allow = self.may_change();
                        self.preset_run = Some(crate::preset_run::PresetRun::start(
                            plan,
                            Arc::clone(&self.rules),
                            Arc::clone(&self.probe),
                            allow,
                        ));
                    }
                }
                GateResult::Cancelled => self.pending_preset = None,
                GateResult::Pending => {}
            }
        }
        // One gate per tab that changes the machine.
        self.features.support_window(ctx);
        self.appx.support_window(ctx);
        self.updates.support_window(ctx);
        self.apps.support_window(ctx);
    }

    fn log_line(&mut self, line: impl Into<String>) {
        let line = line.into();
        logging::info(&line);
        self.log.push(line);
        if self.log.len() > 500 {
            self.log.remove(0);
        }
    }

    /// Keyboard on the rule list: arrows move the selection, Space ticks it,
    /// Escape closes the question on screen.
    ///
    /// The list is painted by hand, so egui gives it no focus of its own; until
    /// now the only way to use it was the mouse. Keys are ignored while a text
    /// field has focus, so typing a search word does not move the selection.
    fn handle_keys(&mut self, ctx: &egui::Context) {
        if ctx.wants_keyboard_input() {
            return;
        }
        let (up, down, space, escape) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::ArrowDown),
                i.key_pressed(egui::Key::Space),
                i.key_pressed(egui::Key::Escape),
            )
        });
        if escape {
            // Escape never confirms anything: it only dismisses the question.
            if self.confirm.is_some() || self.preset_save_name.is_some() {
                self.confirm = None;
                self.preset_save_name = None;
                self.log_line("Окно закрыто клавишей Escape".to_string());
            }
            return;
        }
        if self.confirm.is_some() || self.preset_save_name.is_some() {
            return;
        }
        if self.tab != Tab::Cleanup || self.collapsed.len() == self.rules.cleanup.len() {
            return;
        }
        // Only the rules that are really on screen can be reached this way.
        let collapsed = self.collapsed.clone();
        let rules = &self.rules;
        let visible: Vec<usize> = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| !collapsed.contains(&rules.cleanup[row.idx].group))
            .map(|(index, _)| index)
            .collect();
        if visible.is_empty() || (!up && !down && !space) {
            return;
        }
        let current = self
            .selected
            .and_then(|idx| self.rows.iter().position(|r| r.idx == idx));
        let next = match (up, down) {
            (true, _) => current
                .and_then(|pos| visible.iter().position(|v| *v == pos))
                .map(|pos| visible[pos.saturating_sub(1)])
                .or_else(|| visible.first().copied()),
            (_, true) => current
                .and_then(|pos| visible.iter().position(|v| *v == pos))
                .map(|pos| visible[(pos + 1).min(visible.len() - 1)])
                .or_else(|| visible.first().copied()),
            _ => current,
        };
        if let Some(index) = next {
            let rule = self.rows[index].idx;
            self.selected = Some(rule);
        }
        if space {
            if let Some(rule) = self.selected {
                if self.rules.cleanup[rule].is_supported() {
                    // The message is built after the borrow of the row ends.
                    let now = {
                        let Some(row) = self.rows.iter_mut().find(|r| r.idx == rule) else {
                            return;
                        };
                        row.checked = !row.checked;
                        row.checked
                    };
                    self.log_line(format!(
                        "Галочка «{}»: {}",
                        self.rules.cleanup[rule].name,
                        if now { "включена" } else { "снята" }
                    ));
                }
            }
        }
    }

    fn handle_events(&mut self, ctx: &egui::Context) {
        while let Some(ev) = self.worker.try_recv() {
            match ev {
                Event::Started { mode, total_work } => {
                    self.running = Some(mode);
                    self.last_result = None;
                    self.run_started = Some(std::time::Instant::now());
                    self.progress = (0, total_work, String::new());
                    for row in &mut self.rows {
                        if row.checked && !matches!(row.state, RowState::Unsupported) {
                            row.state = RowState::Idle;
                            row.files = 0;
                            row.fail_denied = 0;
                            row.fail_busy = 0;
                            row.fail_other = 0;
                            row.fail_deferred = 0;
                            if mode == Mode::Scan {
                                row.size = None;
                            }
                        }
                    }
                }
                Event::Item { index, result } => {
                    let mode = self.running.unwrap_or(Mode::Scan);
                    if let Some(row) = self.rows.iter_mut().find(|r| r.idx == index) {
                        row.size = Some(result.bytes);
                        row.files = result.files;
                        row.drives = result.drives.clone();
                        row.fail_denied = result.denied;
                        row.fail_busy = result.busy;
                        row.fail_other = result.other_err + result.vanished;
                        row.fail_deferred = result.deferred;
                        row.state = row_state_for(mode, &result);
                    }
                    if !result.notes.is_empty() {
                        let name = self.rules.cleanup[index].name.clone();
                        for n in result.notes.iter().take(3) {
                            self.log_line(format!("{name}: {n}"));
                        }
                    }
                    // Per-rule numbers: without them a big total cannot be
                    // traced back to the rule that produced it.
                    if result.bytes > 0 || result.errors > 0 {
                        let name = self.rules.cleanup[index].name.clone();
                        let mut line = format!(
                            "{name}: {} в {} файлах",
                            human_bytes(result.bytes),
                            result.files
                        );
                        if result.errors > 0 {
                            line.push_str(&format!(", ошибок: {}", result.errors));
                        }
                        self.log_line(line);
                    }
                }
                Event::Progress {
                    done_work,
                    total_work,
                    name,
                } => {
                    self.progress = (done_work, total_work.max(1), name);
                }
                Event::Finished {
                    mode,
                    bytes,
                    files,
                    errors,
                    deferred,
                    drives,
                    cancelled,
                } => {
                    self.running = None;
                    let verb = match mode {
                        Mode::Scan => "Просканировано",
                        Mode::Clean => "Освобождено",
                    };
                    let mut line = format!("{verb}: {} в {files} файлах", human_bytes(bytes));
                    if errors > 0 {
                        line.push_str(&format!(", ошибок: {errors}"));
                    }
                    if cancelled {
                        line.push_str(" (отменено)");
                    }
                    self.log_line(line);
                    // The totals are only useful with the "where": one run can
                    // free space on several volumes at once.
                    let per_disk = drives_text(&drives);
                    if !per_disk.is_empty() {
                        let prefix = if mode == Mode::Clean {
                            "освобождено по дискам"
                        } else {
                            "объём по дискам"
                        };
                        self.log_line(format!("{prefix}: {per_disk}"));
                        self.last_result = Some(match mode {
                            Mode::Scan => format!("оценка: {per_disk}"),
                            Mode::Clean => format!("очищено: {per_disk}"),
                        });
                    }
                    self.popup = Some(self.build_run_popup(
                        mode, bytes, files, errors, deferred, &drives,
                    ));
                    self.last_popup = self.popup.clone();
                }
                Event::Failed(e) => {
                    self.running = None;
                    self.log_line(format!("ОШИБКА: {e}"));
                }
            }
        }
        if self.running.is_some() {
            ctx.request_repaint_after(Duration::from_millis(120));
        }
    }

    /// Is any operation running in the window, on any tab?
    ///
    /// Two changes at once on one machine is how a "cleanup" ends up deleting a
    /// file another operation is writing. Every start goes through here.
    pub fn busy_with(&self, except: Option<Mode>) -> Option<&'static str> {
        if self.running.is_some() && except.is_none() {
            return Some("идёт очистка");
        }
        if self.apps.is_busy() {
            return Some("идёт удаление программ");
        }
        if self.features.is_busy() {
            return Some("идёт работа с компонентами");
        }
        if self.appx.is_busy() {
            return Some("идёт работа с приложениями Appx");
        }
        if self.updates.is_busy() {
            return Some("идёт работа с обновлениями");
        }
        None
    }

    /// May this copy change the machine at all?
    ///
    /// Two separate conditions: the loaded rules must be trusted, and the program
    /// must be installed into a folder an ordinary user cannot replace. Before
    /// this existed only the first one was checked, so a portable copy in the
    /// profile could restart itself elevated.
    pub fn may_change(&self) -> bool {
        self.trust.mutating_allowed() && self.place.may_change()
    }

    /// Why changing the system is forbidden, when it is.
    pub fn blocked_reason(&self) -> Option<String> {
        if !self.trust.mutating_allowed() {
            return Some(self.trust.detail().to_string());
        }
        if !self.place.may_change() {
            return Some(self.place.detail().to_string());
        }
        None
    }

    /// Freeze the current ticks and sizes into a confirmation record.
    fn freeze_confirmation(&self, mode: Mode) -> Confirmed {
        Confirmed {
            mode,
            rules: self.checked_indices(),
            bytes: self.selected_bytes(),
            per_disk: drives_text(&self.selected_drives()),
        }
    }
    fn start(&mut self, mode: Mode) {
        let indices = self.checked_indices();
        self.start_with(mode, indices);
    }

    /// Start a run on an explicit list of rules.
    ///
    /// Used by the confirmation window, so the run covers the rules that were
    /// shown there even if the ticks changed in the meantime.
    fn start_with(&mut self, mode: Mode, indices: Vec<usize>) {
        if let Some(what) = self.busy_with(None) {
            self.log_line(format!(
                "Нельзя начать: {what}. Дождитесь окончания операции."
            ));
            return;
        }
        // A new run replaces the previous summary window.
        self.popup = None;
        if indices.is_empty() {
            self.log_line("Ничего не выбрано");
            return;
        }
        let cmd = match mode {
            Mode::Scan => Command::Scan(indices),
            Mode::Clean => Command::Clean(indices),
        };
        self.worker.send(cmd);
        self.running = Some(mode);
        self.log_line(match mode {
            Mode::Scan => "Запущена оценка объёма".to_string(),
            Mode::Clean => "Запущена очистка".to_string(),
        });
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading("Dism+++");
            ui.separator();
            ui.selectable_value(&mut self.tab, Tab::Cleanup, "Очистка");
            ui.selectable_value(&mut self.tab, Tab::Tweaks, "Настройки");
            ui.selectable_value(&mut self.tab, Tab::Services, "Запуск");
            ui.selectable_value(&mut self.tab, Tab::Optimize, "Оптимизация");
            ui.selectable_value(&mut self.tab, Tab::Appx, "Appx");
            ui.selectable_value(&mut self.tab, Tab::Updates, "Обновления");
            ui.selectable_value(&mut self.tab, Tab::Features, "Компоненты");
            ui.selectable_value(&mut self.tab, Tab::Apps, "Программы");
            ui.selectable_value(&mut self.tab, Tab::System, "Сведения");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.checkbox(&mut self.expert, "Эксперт");
                ui.separator();
                if let Some(action) = crate::presets::global_menu_button(ui) {
                    match action {
                        crate::presets::GlobalAction::Save => self.save_global_preset(),
                        crate::presets::GlobalAction::Load(path) => self.load_global_preset(&path),
                        crate::presets::GlobalAction::Execute(path) => self.plan_preset(&path),
                        crate::presets::GlobalAction::PickExecute => self.preset_picker = true,
                        crate::presets::GlobalAction::ImportProfile => {
                            self.profile_picker = true
                        }
                        crate::presets::GlobalAction::Message(text) => self.log_line(text),
                    }
                }
                if ui
                    .button("Поддержать ♥")
                    .on_hover_text(
                        "Страница добровольной поддержки проекта. Ничего не меняет и не \
                         требуется для работы.",
                    )
                    .clicked()
                {
                    self.support_open = true;
                }
                if !self.elevated {
                    if self.place.may_change() {
                        // Installed copy: restarting with administrator rights is
                        // safe, because nobody but an administrator could have
                        // changed the program between saving and running it.
                        if ui
                            .button(
                                RichText::new("Нет прав администратора").color(Color32::LIGHT_RED),
                            )
                            .on_hover_text(
                                "Часть файлов будет недоступна. Нажмите, чтобы перезапустить \
                                 с правами.",
                            )
                            .clicked()
                        {
                            if let Ok(exe) = std::env::current_exe() {
                                if dism_rules::winapi::run_elevated(&exe) {
                                    std::process::exit(0);
                                }
                            }
                        }
                    } else if ui
                        .button(
                            RichText::new("Только просмотр · почему?")
                                .color(Color32::LIGHT_RED),
                        )
                        .on_hover_text(
                            "Программа запущена не из установки, поэтому менять систему не \
                             может. Нажмите, чтобы узнать, что сделать.",
                        )
                        .clicked()
                    {
                        let text = format!(
                            "{}\n\nСейчас программа запущена из папки:\n{}",
                            self.place.detail(),
                            std::env::current_exe()
                                .ok()
                                .and_then(|p| p.parent().map(|d| d.display().to_string()))
                                .unwrap_or_default()
                        );
                        self.show_text_result("Только просмотр", text);
                    }
                }
            });
        });
    }

    /// Current cleanup ticks as a preset section.
    pub fn cleanup_section(&self) -> crate::presets::Section {
        use crate::presets::Section;
        let mut section = Section::new(crate::presets::Tab::Cleanup);
        for row in &self.rows {
            let name = &self.rules.cleanup[row.idx].name;
            if row.checked {
                section.ticks.push(name.clone());
            } else {
                section.keeps.push(name.clone());
            }
        }
        section
    }

    /// Ticked rules named by a preset section; returns how many rows changed
    /// and how many names the rule file does not know.
    pub fn apply_cleanup_section(&mut self, section: &crate::presets::Section) -> String {
        let mut changed = 0usize;
        let mut missed = 0usize;
        for row in self.rows.iter_mut() {
            let item = &self.rules.cleanup[row.idx];
            if !item.is_supported() {
                continue;
            }
            match section.decides(&item.name) {
                Some(true) => {
                    if !row.checked {
                        row.checked = true;
                        changed += 1;
                    }
                }
                Some(false) => {
                    if row.checked {
                        row.checked = false;
                        changed += 1;
                    }
                }
                None => {}
            }
        }
        for name in section.ticks.iter().chain(section.keeps.iter()) {
            if !self.rules.cleanup.iter().any(|c| c.name.eq_ignore_ascii_case(name.trim())) {
                missed += 1;
            }
        }
        format!(
            "очистка: изменено {changed}, не найдено {missed} ({})",
            section.mode.title()
        )
    }

    /// Everything ticked on every tab, in one file.
    fn save_global_preset(&mut self) {
        use crate::presets::{Preset, Tab};
        let mut preset = Preset::default();
        *preset.section_mut(Tab::Cleanup) = self.cleanup_section();
        *preset.section_mut(Tab::Updates) = self.updates.preset_section();
        *preset.section_mut(Tab::Features) = self.features.preset_section();
        *preset.section_mut(Tab::Appx) = self.appx.preset_section();
        *preset.section_mut(Tab::Programs) = self.apps.preset_section();
        *preset.section_mut(Tab::Optimization) =
            self.optimize.preset_section(self.rules.as_ref());
        *preset.section_mut(Tab::Tweaks) = self.tweaks.preset_section();
        preset.sections.retain(|s| !s.is_empty());
        let stamp = crate::presets::now_text().replace([':', ' '], "-");
        let title = format!("весь ПК {stamp}");
        match crate::presets::save(&title, &preset) {
            Ok(path) => self.log_line(format!(
                "набор для всего ПК сохранён: {} ({} вкладок)",
                path.display(),
                preset.sections.len()
            )),
            Err(e) => self.log_line(format!("набор не сохранён: {e}")),
        }
    }

    /// Apply a preset file to every tab it mentions.
    fn load_global_preset(&mut self, path: &std::path::Path) {
        use crate::presets::Tab;
        let preset = match crate::presets::load_preset(path) {
            Ok(preset) => preset,
            Err(e) => {
                self.log_line(format!("не удалось прочитать {}: {e}", path.display()));
                return;
            }
        };
        let mut messages: Vec<String> = Vec::new();
        if !preset.unknown_sections.is_empty() {
            let list = preset.unknown_sections.join(", ");
            messages.push(format!("непонятные разделы пропущены: {list}"));
            self.log_line(format!(
                "набор «{}»: разделы не распознаны — {list}",
                crate::presets::title_of(path)
            ));
        }
        if let Some(section) = preset.section(Tab::Cleanup) {
            messages.push(self.apply_cleanup_section(section));
        }
        if let Some(section) = preset.section(Tab::Updates) {
            messages.push(self.updates.apply_section(section));
        }
        if let Some(section) = preset.section(Tab::Features) {
            messages.push(self.features.apply_section(section));
        }
        if let Some(section) = preset.section(Tab::Appx) {
            messages.push(self.appx.apply_section(section));
        }
        if let Some(section) = preset.section(Tab::Programs) {
            messages.push(self.apps.apply_section(section));
        }
        if let Some(section) = preset.section(Tab::Optimization) {
            let (hit, unknown) = self
                .optimize
                .apply_section(self.rules.as_ref(), self.probe.as_ref(), section);
            messages.push(format!(
                "оптимизация: настроек {hit}, не найдено {}",
                unknown.len()
            ));
        }
        if let Some(section) = preset.section(Tab::Tweaks) {
            messages.push(self.tweaks.apply_section(section));
        }
        let summary = format!(
            "набор «{}»: {}",
            crate::presets::title_of(path),
            messages.join("; ")
        );
        self.last_result = Some(summary.clone());
        self.log_line(summary);
    }

    /// «Выполнить пресет ПК…»: pick the set, then show its plan.
    /// Folders where a settings profile may be dropped: the preset folder and the
    /// folder the program was started from.
    fn profile_files(&self) -> Vec<std::path::PathBuf> {
        let mut dirs: Vec<std::path::PathBuf> = vec![crate::presets::dir()];
        if let Some(dir) = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|parent| parent.to_path_buf()))
        {
            if !dirs.iter().any(|seen| seen == &dir) {
                dirs.push(dir);
            }
        }
        let mut files: Vec<std::path::PathBuf> = Vec::new();
        for dir in dirs {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let json = path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .map(|ext| ext.eq_ignore_ascii_case("json"))
                    .unwrap_or(false);
                if json && path.is_file() {
                    files.push(path);
                }
            }
        }
        files.sort();
        files
    }

    fn profile_picker_window(&mut self, ctx: &egui::Context) {
        if !self.profile_picker {
            return;
        }
        let files = self.profile_files();
        let mut open = true;
        let mut chosen: Option<std::path::PathBuf> = None;
        egui::Window::new("Импорт профиля Win-10-Tweaker")
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(
                        "Профиль — это файл .json со списком идентификаторов настроек. \
                         Знакомые станут набором, незнакомые попадут в отчёт и не будут \
                         угаданы.",
                    )
                    .small()
                    .weak(),
                );
                ui.add_space(6.0);
                if files.is_empty() {
                    ui.label("Файлов профиля .json не найдено.");
                    ui.label(
                        RichText::new(format!(
                            "Папка наборов: {}",
                            crate::presets::dir().display()
                        ))
                        .small()
                        .weak(),
                    );
                }
                for path in &files {
                    if ui
                        .button(RichText::new(crate::presets::title_of(path)).strong())
                        .clicked()
                    {
                        chosen = Some(path.clone());
                    }
                }
                ui.add_space(8.0);
                if ui.button("Отмена").clicked() {
                    self.profile_picker = false;
                }
            });
        if let Some(path) = chosen {
            self.profile_picker = false;
            self.import_profile(&path);
        }
        if !open {
            self.profile_picker = false;
        }
    }

    /// Read one profile, turn the known identifiers into a preset and tick them.
    ///
    /// Nothing is applied here: an import only prepares a preset, and the settings
    /// are written by the normal confirmed action.
    fn import_profile(&mut self, path: &std::path::Path) {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) => {
                self.show_text_result(
                    "Профиль не прочитан",
                    format!("{}: {error}", path.display()),
                );
                return;
            }
        };
        let profile = match crate::tweaker_profile::parse_profile(&text) {
            Ok(profile) => profile,
            Err(error) => {
                self.show_text_result(
                    "Профиль не прочитан",
                    format!("{}: {error}", path.display()),
                );
                return;
            }
        };
        let import = crate::tweaker_profile::prepare(&profile.ids, &dism_rules::tweaks::catalog());
        let mut lines: Vec<String> = vec![import.summary()];
        if !import.unknown.is_empty() {
            lines.push(format!(
                "Не перенесены (этой версии не знакомы): {}",
                import.unknown.join(", ")
            ));
        }
        if import.is_empty() {
            lines.push("Ни одна настройка этого профиля ещё не перенесена в программу.".to_string());
        } else {
            let title = format!("импорт {}", crate::presets::title_of(path));
            match crate::presets::save(&title, &import.preset) {
                Ok(saved) => {
                    lines.push(format!("Набор сохранён: {}", saved.display()));
                    if let Some(section) = import.preset.section(crate::presets::Tab::Tweaks) {
                        lines.push(self.tweaks.apply_section(section));
                    }
                    self.tab = Tab::Tweaks;
                }
                Err(error) => lines.push(format!("Набор не сохранён: {error}")),
            }
        }
        self.log_line(format!(
            "импорт профиля {}: {}",
            path.display(),
            import.summary()
        ));
        self.show_text_result("Импорт профиля Win-10-Tweaker", lines.join("\n"));
    }

    /// Offer to keep the presets from the old launcher's profile copy and remove it.
    ///
    /// The old folder is a copy of the program, not an install, and nothing from it
    /// is ever executed. Only `*.txt` presets are copied; removal is a second,
    /// explicit choice and refuses while a preset is still not migrated.
    fn legacy_window(&mut self, ctx: &egui::Context) {
        let Some(legacy) = self.legacy_root.clone() else {
            return;
        };
        let data = crate::presets::dir();
        let plan = crate::migration::plan(&legacy, &data);
        let mut open = true;
        let mut transfer = false;
        let mut remove = false;
        let mut dismiss = false;
        egui::Window::new("Старая копия в профиле")
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(
                        "В профиле осталась старая копия программы, установленная прежним \
                         запускателем. Из неё нельзя менять систему, и она больше не нужна.",
                    )
                    .small()
                    .weak(),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(format!("папка: {}", legacy.display()))
                        .small()
                        .monospace()
                        .weak(),
                );
                ui.add_space(4.0);
                ui.label(RichText::new(plan.summary()));
                if !plan.existing.is_empty() {
                    ui.label(
                        RichText::new(format!(
                            "уже есть и не перезаписывается: {}",
                            plan.existing.join(", ")
                        ))
                        .small()
                        .weak(),
                    );
                }
                if !plan.ignored.is_empty() {
                    ui.label(
                        RichText::new(format!(
                            "не наборы, не переносятся: {}",
                            plan.ignored.join(", ")
                        ))
                        .small()
                        .weak(),
                    );
                }
                ui.add_space(6.0);
                ui.label(
                    RichText::new(
                        "Файлы из старой папки не запускаются. Наборы копируются, старые \
                         остаются на месте; удаление — отдельный шаг и только после переноса.",
                    )
                    .small()
                    .weak(),
                );
                if !self.legacy_status.is_empty() {
                    ui.add_space(4.0);
                    ui.label(RichText::new(&self.legacy_status).small().weak());
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !plan.copies.is_empty(),
                            egui::Button::new(format!(
                                "Перенести наборы ({})",
                                plan.copies.len()
                            )),
                        )
                        .clicked()
                    {
                        transfer = true;
                    }
                    if ui.button("Удалить старую копию").clicked() {
                        remove = true;
                    }
                    if ui.button("Оставить как есть").clicked() {
                        dismiss = true;
                    }
                });
            });
        if transfer {
            match crate::migration::apply(&plan) {
                Ok(copied) => {
                    self.legacy_status =
                        format!("перенесено наборов: {copied}; старые файлы не тронуты");
                    self.log_line(format!(
                        "старая копия в профиле: перенесено наборов {copied} из {}",
                        legacy.display()
                    ));
                }
                Err(error) => {
                    self.legacy_status = format!("перенос не удался: {error}");
                    self.log_line(format!("старая копия: {error}"));
                }
            }
        }
        if remove {
            match crate::migration::remove_legacy(&legacy, &data) {
                crate::migration::RemoveResult::Removed => {
                    self.log_line(format!(
                        "старая копия в профиле удалена: {}",
                        legacy.display()
                    ));
                    self.legacy_status = "старая копия удалена".to_string();
                    self.legacy_root = None;
                }
                crate::migration::RemoveResult::NotALegacyCopy => {
                    self.legacy_status =
                        "это не папка старой копии — ничего не удалено".to_string();
                }
                crate::migration::RemoveResult::Failed(reason) => {
                    self.legacy_status = reason;
                }
            }
        }
        if dismiss || !open {
            // Do not ask again on every start; the folder stays where it is.
            if let Some(data) = crate::presets::dir().parent() {
                let _ = std::fs::create_dir_all(data);
                let _ = std::fs::write(data.join(".legacy-offer-seen"), b"1");
            }
            self.legacy_root = None;
        }
    }

    fn preset_picker_window(&mut self, ctx: &egui::Context) {
        if !self.preset_picker {
            return;
        }
        let files = crate::presets::list_global();
        let mut open = true;
        let mut chosen: Option<std::path::PathBuf> = None;
        egui::Window::new("Выполнить пресет ПК")
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(
                        "Сначала будет показано, что именно изменится. Ничего не запускается \
                         без подтверждения.",
                    )
                    .small()
                    .weak(),
                );
                ui.add_space(6.0);
                if files.is_empty() {
                    ui.label("Наборов для всего ПК пока нет. Сначала сохраните весь ПК.");
                }
                for path in &files {
                    if ui
                        .button(RichText::new(crate::presets::title_of(path)).strong())
                        .clicked()
                    {
                        chosen = Some(path.clone());
                    }
                }
                ui.add_space(8.0);
                if ui.button("Отмена").clicked() {
                    self.preset_picker = false;
                }
            });
        if let Some(path) = chosen {
            self.preset_picker = false;
            self.plan_preset(&path);
        }
        if !open {
            self.preset_picker = false;
        }
    }

    /// Build the plan for a whole-machine preset and show it for confirmation.
    ///
    /// Loading a preset only sets ticks. This is the separate "run it" action: it
    /// shows every step and every excluded target before anything starts.
    ///
    /// Building the plan only reads the catalogue, so a portable copy can show it
    /// too: the confirmation button is disabled there, but the user still sees what
    /// the file would do.
    fn plan_preset(&mut self, path: &std::path::Path) {
        let preset = match crate::presets::load_preset(path) {
            Ok(preset) => preset,
            Err(error) => {
                self.log_line(format!("не удалось прочитать {}: {error}", path.display()));
                return;
            }
        };
        let plan = crate::run_plan::build(
            &preset,
            self.rules.as_ref(),
            self.probe.as_ref(),
            &format!("набор «{}»", crate::presets::title_of(path)),
        );
        self.log_line(format!(
            "{}: шагов {}, вне запуска {}",
            plan.source,
            plan.steps.len(),
            plan.skipped.len()
        ));
        if plan.is_empty() {
            self.show_text_result("Набор: запускать нечего", plan.preview(20));
            return;
        }
        self.preset_plan = Some(plan);
    }

    fn cleanup_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.horizontal(|ui| {
            let busy = self.busy_with(None).is_some();
            if ui
                .add_enabled(!busy, egui::Button::new("Сканировать"))
                .on_hover_text("Оценить объём, ничего не удаляя")
                .clicked()
            {
                self.start(Mode::Scan);
            }
            if ui
                .add_enabled(
                    !busy && self.may_change(),
                    egui::Button::new(RichText::new("Очистить").strong()),
                )
                .on_hover_text(if self.may_change() {
                    "Удалить выбранное без возможности восстановления"
                } else {
                    "Недоступно: программа не может менять систему (см. предупреждение сверху)"
                })
                .clicked()
            {
                let frozen = self.freeze_confirmation(Mode::Clean);
                if frozen.is_empty() {
                    self.log_line("Ничего не отмечено — очищать нечего".to_string());
                } else {
                    self.confirm = Some(frozen);
                }
            }
            if ui.add_enabled(busy, egui::Button::new("Отмена")).clicked() {
                self.worker.cancel();
                self.log_line("Запрошена отмена");
            }

            ui.separator();
            if ui
                .button("Отметить всё")
                .on_hover_text("Отметить все правила, которые умеет чистить эта версия")
                .clicked()
            {
                for r in &mut self.rows {
                    r.checked = self.rules.cleanup[r.idx].is_supported();
                }
            }
            if ui.button("Снять всё").clicked() {
                for r in &mut self.rows {
                    r.checked = false;
                }
            }
            if ui
                .button("По умолчанию")
                .on_hover_text("Отметить правила уровня «рекомендуется удалить»")
                .clicked()
            {
                for r in &mut self.rows {
                    let item = &self.rules.cleanup[r.idx];
                    r.checked = item.level == 3 && item.is_supported();
                }
            }
            ui.separator();
            let menu = ui
                .menu_button("Пресеты ▾", |ui| self.presets_menu_ui(ui))
                .response;
            menu.on_hover_text("Сохранить или загрузить набор галочек");
            ui.separator();
            let selected = self.rows.iter().filter(|r| r.checked).count();
            let total = self.selected_bytes();
            let per_disk = drives_text(&self.selected_drives());
            let mut summary = format!(
                "выбрано {selected}, оценка {}",
                if total > 0 {
                    human_bytes(total)
                } else {
                    "—".to_string()
                }
            );
            if total > 0 && !per_disk.is_empty() {
                summary.push_str(&format!(" ({per_disk})"));
            }
            ui.label(summary);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.checkbox(&mut self.show_log, "Журнал");
                ui.separator();
                if ui
                    .add_enabled(!busy && self.last_popup.is_some(), egui::Button::new("Итог"))
                    .on_hover_text("Показать окно с итогом последнего сканирования или очистки")
                    .clicked()
                {
                    self.popup = self.last_popup.clone();
                }
            });
        });

        if self.running.is_some() {
            let (done, total, name) = self.progress.clone();
            let frac = (done as f32 / total as f32).clamp(0.0, 1.0);
            ui.add(
                egui::ProgressBar::new(frac)
                    .text(format!("{name}  ({done}/{total})"))
                    .animate(true),
            );
        } else {
            let bytes = self.selected_bytes();
            let per_disk = drives_text(&self.selected_drives());
            let text = if bytes > 0 {
                if per_disk.is_empty() {
                    format!("готово к очистке: {}", human_bytes(bytes))
                } else {
                    format!("готово к очистке: {} · {per_disk}", human_bytes(bytes))
                }
            } else {
                "нажмите «Сканировать», чтобы увидеть объём".to_string()
            };
            ui.add(egui::ProgressBar::new(0.0).text(text).animate(false));
        }

        ui.separator();

        let mut clicked_scan = false;
        let clicked_clean = false;
        // CentralPanel space already excludes the top/status/log panels.
        let available = ui.available_height() - 4.0;
        let hover_pos = self.pointer_client(ctx);
        if self.dbg {
            self.dbg_rows.push(format!(
                "outer max={:?} clip={:?} avail_h={:.0} available={:.0}",
                ui.max_rect(),
                ui.clip_rect(),
                ui.available_height(),
                available
            ));
        }
        ui.horizontal_top(|ui| {
            // The rule list is painted and hit-tested by hand: egui delivers no
            // input to widgets inside this pane, so the list owns its geometry,
            // its scrolling and its clicks.
            let pane_w = ui.available_width() * 0.62;
            let (pane, _) = ui.allocate_exact_size(
                egui::vec2(pane_w, available.max(80.0)),
                egui::Sense::hover(),
            );
            self.paint_list(ui, ctx, pane, hover_pos);
            ui.separator();
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), available),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            if let Some(idx) = self.selected {
                                self.details_ui(ui, idx);
                                let can_estimate = self.busy_with(None).is_none();
                                if ui
                                    .add_enabled(
                                        can_estimate,
                                        egui::Button::new("Оценить это правило"),
                                    )
                                    .on_hover_text(if can_estimate {
                                        "Оценить объём только этого правила"
                                    } else {
                                        "Недоступно, пока идёт другая операция"
                                    })
                                    .clicked()
                                {
                                    self.rows.iter_mut().for_each(|r| r.checked = false);
                                    if let Some(row) = self.rows.iter_mut().find(|r| r.idx == idx) {
                                        row.checked = true;
                                    }
                                    clicked_scan = true;
                                }
                            } else {
                                ui.label(RichText::new("Выберите правило слева, чтобы увидеть подробности").weak());
                                ui.add_space(8.0);
                                ui.label(RichText::new(CYRILLIC_TIP).small().weak());
                            }
                        });
                },
            );
        });

        if clicked_scan {
            self.start(Mode::Scan);
        }
        let _ = clicked_clean;
    }

    /// Paint the whole rule list into `pane` and resolve its scrolling.
    ///
    /// Everything is drawn by hand: egui delivers no input to widgets inside this
    /// pane, so the list owns its geometry, its scroll offset and its clicks.
    fn paint_list(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pane: egui::Rect,
        hover_pos: Option<egui::Pos2>,
    ) {
        const ROW_H: f32 = 28.0;
        const HEADER_H: f32 = 28.0;
        const GROUP_GAP: f32 = 8.0;

        struct Group {
            name: String,
            visible: Vec<usize>,
            total: usize,
            sizes: u64,
            checked: usize,
            open: bool,
        }

        let mut groups: Vec<Group> = Vec::new();
        for (group_name, _count) in self.rules.groups() {
            let mut rows: Vec<usize> = Vec::new();
            for (i, row) in self.rows.iter().enumerate() {
                if self.rules.cleanup[row.idx].group == group_name {
                    rows.push(i);
                }
            }
            let sizes = rows.iter().filter_map(|i| self.rows[*i].size).sum();
            let checked = rows.iter().filter(|i| self.rows[**i].checked).count();
            let open = !self.collapsed.contains(&group_name);
            let total = rows.len();
            groups.push(Group {
                name: group_name.clone(),
                visible: rows,
                total,
                sizes,
                checked,
                open,
            });
        }

        let mut content_h = 0.0f32;
        for g in &groups {
            content_h += HEADER_H;
            if g.open {
                content_h += g.visible.len() as f32 * ROW_H + GROUP_GAP;
            }
        }
        let max_scroll = (content_h - pane.height()).max(0.0);
        if hover_pos.is_some_and(|p| pane.contains(p)) {
            let delta = ctx.input(|i| i.raw_scroll_delta.y);
            if delta != 0.0 {
                self.list_scroll -= delta;
            }
        }
        self.list_scroll = self.list_scroll.clamp(0.0, max_scroll);
        let scroll = self.list_scroll;

        let mut list_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(pane)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        list_ui.set_clip_rect(pane);

        let visuals = list_ui.visuals().clone();
        list_ui.painter().rect_filled(pane, 4.0, visuals.faint_bg_color);
        list_ui.painter().rect_stroke(
            pane,
            4.0,
            egui::Stroke::new(1.0_f32, visuals.widgets.noninteractive.bg_stroke.color),
            egui::StrokeKind::Inside,
        );

        let left = pane.left() + 2.0;
        let right = pane.right() - 14.0;
        let mut y = pane.top() + 2.0 - scroll;

        for g in &groups {
            let head_rect =
                egui::Rect::from_min_max(egui::pos2(left, y), egui::pos2(right, y + HEADER_H));
            if head_rect.intersects(pane) {
                self.paint_group_header(
                    &list_ui,
                    head_rect,
                    &g.name,
                    g.sizes,
                    g.checked,
                    g.total,
                    g.open,
                    hover_pos,
                );
            }
            y += HEADER_H;
            if !g.open {
                continue;
            }
            for i in &g.visible {
                let row_rect =
                    egui::Rect::from_min_max(egui::pos2(left, y), egui::pos2(right, y + ROW_H));
                if row_rect.intersects(pane) {
                    self.paint_row(&list_ui, row_rect, *i, hover_pos);
                }
                y += ROW_H;
            }
            y += GROUP_GAP;
        }

        if max_scroll > 0.0 {
            let track = egui::Rect::from_min_max(
                egui::pos2(pane.right() - 10.0, pane.top() + 3.0),
                egui::pos2(pane.right() - 4.0, pane.bottom() - 3.0),
            );
            list_ui
                .painter()
                .rect_filled(track, 3.0, visuals.widgets.noninteractive.bg_fill);
            let frac = (pane.height() / content_h).clamp(0.0, 1.0);
            let thumb_h = (track.height() * frac).max(28.0);
            let t = scroll / max_scroll;
            let thumb = egui::Rect::from_min_size(
                egui::pos2(track.left(), track.top() + (track.height() - thumb_h) * t),
                egui::vec2(track.width(), thumb_h),
            );
            list_ui
                .painter()
                .rect_filled(thumb, 3.0, visuals.widgets.active.bg_fill);
        }

        if self.dbg {
            self.dbg_rows.push(format!(
                "list pane={:?} content_h={:.0} scroll={:.0} rows={}",
                pane,
                content_h,
                scroll,
                self.row_bands.len()
            ));
        }
    }

    /// Group heading: clickable band that collapses or expands the group.
    fn paint_group_header(
        &mut self,
        ui: &egui::Ui,
        rect: egui::Rect,
        name: &str,
        sizes: u64,
        checked: usize,
        total: usize,
        open: bool,
        hover_pos: Option<egui::Pos2>,
    ) {
        let visuals = ui.visuals();
        let style = ui.style();
        let painter = ui.painter();

        let hovered = hover_pos.is_some_and(|p| rect.contains(p));
        // A tinted band makes groups easy to tell apart at a glance.
        painter.rect_filled(rect, 3.0, visuals.widgets.inactive.weak_bg_fill);
        if hovered {
            painter.rect_filled(rect, 3.0, visuals.widgets.hovered.weak_bg_fill);
        }

        let font = egui::TextStyle::Body.resolve(style);
        let text_colour = visuals.strong_text_color();
        let cy = rect.center().y;
        let arrow_x = rect.min.x + 6.0;
        painter.text(
            egui::pos2(arrow_x, cy),
            egui::Align2::LEFT_CENTER,
            if open { "▾" } else { "▸" },
            font.clone(),
            text_colour,
        );

        let mut label = name.to_string();
        if sizes > 0 {
            label.push_str("  ·  ");
            label.push_str(&human_bytes(sizes));
        }
        label.push_str(&format!("  ·  {checked}/{total}"));
        painter.text(
            egui::pos2(arrow_x + 16.0, cy),
            egui::Align2::LEFT_CENTER,
            label,
            font,
            text_colour,
        );

        self.header_bands.push((name.to_string(), rect));
    }


    /// Draw one rule row as a single full-width band and remember its rect.
    ///
    /// Draw one rule row as a single full-width band and remember its rect.
    fn paint_row(
        &mut self,
        ui: &egui::Ui,
        rect: egui::Rect,
        row_index: usize,
        hover_pos: Option<egui::Pos2>,
    ) {
        let (idx, supported, level) = {
            let r = &self.rows[row_index];
            (r.idx, self.rules.cleanup[r.idx].is_supported(), self.rules.cleanup[r.idx].level)
        };

        let name = self.rules.cleanup[idx].name.clone();
        let checked = self.rows[row_index].checked;
        let state = self.rows[row_index].state;
        let size = self.rows[row_index].size;
        let drives = self.rows[row_index].drives.clone();
        let files = self.rows[row_index].files;
        let fail_denied = self.rows[row_index].fail_denied;
        let fail_busy = self.rows[row_index].fail_busy;
        let fail_other = self.rows[row_index].fail_other;
        let fail_deferred = self.rows[row_index].fail_deferred;
        let selected = self.selected == Some(idx);

        let visuals = ui.visuals();
        let style = ui.style();
        let painter = ui.painter();
        let cy = rect.center().y;

        let hovered = hover_pos.is_some_and(|p| rect.contains(p));
        let bg = if selected {
            visuals.selection.bg_fill
        } else if hovered {
            visuals.widgets.hovered.weak_bg_fill
        } else {
            Color32::TRANSPARENT
        };
        if bg != Color32::TRANSPARENT {
            painter.rect_filled(rect, 4.0, bg);
        }

        // Checkbox, painted by hand so the whole band stays clickable.
        let accent = Color32::from_rgb(86, 156, 214);
        let cb = egui::Rect::from_center_size(
            egui::pos2(rect.min.x + 16.0, cy),
            egui::vec2(15.0, 15.0),
        );
        let outline = if supported {
            Color32::from_rgb(150, 150, 150)
        } else {
            Color32::from_rgb(80, 80, 80)
        };
        if checked && supported {
            painter.rect_filled(cb, 3.0, accent);
            painter.line_segment(
                [
                    egui::pos2(cb.center().x - 3.5, cy),
                    egui::pos2(cb.center().x - 1.0, cy + 2.5),
                ],
                egui::Stroke::new(1.6_f32, Color32::WHITE),
            );
            painter.line_segment(
                [
                    egui::pos2(cb.center().x - 1.0, cy + 2.5),
                    egui::pos2(cb.center().x + 3.5, cy - 2.5),
                ],
                egui::Stroke::new(1.6_f32, Color32::WHITE),
            );
        } else {
            painter.rect_stroke(
                cb,
                3.0,
                egui::Stroke::new(1.0_f32, outline),
                egui::StrokeKind::Inside,
            );
        }

        let font_body = egui::TextStyle::Body.resolve(&style);
        let font_mono = egui::TextStyle::Monospace.resolve(&style);
        let font_small = egui::TextStyle::Small.resolve(&style);

        let name_x = rect.min.x + 32.0;
        // Room for the disk tag and a wide size column on the right.
        let name_right = rect.max.x - 255.0;
        let colour = match level {
            0 => Color32::from_rgb(230, 150, 60),
            3 => Color32::from_rgb(120, 200, 120),
            _ => visuals.text_color(),
        };
        let name_area = egui::Rect::from_min_max(
            egui::pos2(name_x, rect.min.y),
            egui::pos2(name_right.max(name_x + 40.0), rect.max.y),
        );
        painter.with_clip_rect(name_area).text(
            egui::pos2(name_x, cy),
            egui::Align2::LEFT_CENTER,
            &name,
            font_body,
            colour,
        );
        if !supported {
            painter.text(
                egui::pos2(rect.max.x - 250.0, cy),
                egui::Align2::LEFT_CENTER,
                "⛔",
                font_small.clone(),
                Color32::GRAY,
            );
        }

        // Status column: colour carries the meaning, the hover hint spells it out.
        let status = state.label();
        if !status.is_empty() {
            painter.with_clip_rect(egui::Rect::from_min_max(
                egui::pos2(rect.max.x - 245.0, rect.min.y),
                egui::pos2(rect.max.x - 155.0, rect.max.y),
            ))
            .text(
                egui::pos2(rect.max.x - 245.0, cy),
                egui::Align2::LEFT_CENTER,
                status,
                font_small.clone(),
                state.colour(),
            );
            // Hovering the status cell explains it: the wording alone does not
            // tell "не применимо" from "пропущено".
            let over_status = ui
                .ctx()
                .input(|i| i.pointer.hover_pos())
                .is_some_and(|p| {
                    p.x >= rect.max.x - 250.0 && p.x <= rect.max.x - 60.0 && p.y >= rect.min.y
                        && p.y <= rect.max.y
                });
            if over_status {
                let mut text = format!("{status} — {}", state.hint());
                if state == RowState::Failed || state == RowState::Partial {
                    let mut reasons = Vec::new();
                    if fail_denied > 0 {
                        reasons.push(format!("нет прав {fail_denied}"));
                    }
                    if fail_busy > 0 {
                        reasons.push(format!("занято программами {fail_busy}"));
                    }
                    if fail_other > 0 {
                        reasons.push(format!("прочее {fail_other}"));
                    }
                    if !reasons.is_empty() {
                        text.push_str(&format!("\n\nНе удалось: {}", reasons.join(", ")));
                    }
                    if fail_deferred > 0 {
                        text.push_str(&format!(
                            "\n\nОтложено до перезагрузки: {fail_deferred} — файл занят другой \
                             программой, Windows удалит его при следующем запуске."
                        ));
                    }
                    if self.sandboxed {
                        text.push_str(
                            "\n\nПрограмма запущена с ограниченными правами: Windows не даёт \
                             ей удалять системные файлы. Запустите «Запуск.cmd» рядом с программой: \
                             он поставит её в защищённую папку.",
                        );
                    }
                }
                if files > 0 {
                    text.push_str(&format!("\n\nФайлов обработано: {files}"));
                }
                egui::show_tooltip_at_pointer(
                    ui.ctx(),
                    ui.layer_id(),
                    egui::Id::new(("rule-status", idx)),
                    |ui| {
                        ui.set_max_width(360.0);
                        ui.label(text);
                    },
                );
            }
        }

        // Which disk the bytes belong to: one short tag, the exact split is in
        // the details pane. Nothing is drawn while the rule is unmeasured.
        if size.is_some_and(|bytes| bytes > 0) && !drives.is_empty() {
            let tag = if drives.len() == 1 {
                drive_label(drives[0].0)
            } else if drives.len() == 2 {
                format!("{}, {}", drive_label(drives[0].0), drive_label(drives[1].0))
            } else {
                format!("{} диска", drives.len())
            };
            painter.with_clip_rect(egui::Rect::from_min_max(
                egui::pos2(rect.max.x - 150.0, rect.min.y),
                egui::pos2(rect.max.x - 70.0, rect.max.y),
            ))
            .text(
                egui::pos2(rect.max.x - 150.0, cy),
                egui::Align2::LEFT_CENTER,
                tag,
                font_small.clone(),
                Color32::from_rgb(140, 160, 190),
            );
        }

        if let Some(b) = size {
            if b > 0 {
                painter.text(
                    egui::pos2(rect.max.x - 8.0, cy),
                    egui::Align2::RIGHT_CENTER,
                    human_bytes(b),
                    font_mono,
                    visuals.text_color(),
                );
            } else if files > 0 {
                // Objects were found, bytes are not reported: show the count
                // instead of an empty column.
                painter.text(
                    egui::pos2(rect.max.x - 8.0, cy),
                    egui::Align2::RIGHT_CENTER,
                    format!("{files} шт."),
                    font_small,
                    Color32::from_rgb(200, 180, 140),
                );
            }
        }

        if hovered {
            painter.rect_stroke(
                rect,
                0.0,
                egui::Stroke::new(1.0_f32, visuals.widgets.hovered.bg_stroke.color),
                egui::StrokeKind::Inside,
            );
        }

        self.row_bands.push((idx, rect));
    }

    fn details_ui(&mut self, ui: &mut egui::Ui, idx: usize) {
        let item = &self.rules.cleanup[idx];
        ui.heading(&item.name);
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("группа: {}", item.group)).small());
            ui.separator();
            let level_text = match item.level {
                0 => "уровень 0 — есть риск",
                1 => "уровень 1 — лучше сохранить",
                2 => "уровень 2 — можно удалить",
                _ => "уровень 3 — рекомендуется удалить",
            };
            let c = if item.level == 0 { Color32::from_rgb(230, 150, 60) } else { Color32::GRAY };
            ui.label(RichText::new(level_text).small().color(c));
        });
        if let Some(d) = &item.description {
            ui.add_space(6.0);
            ui.label(d);
        }
        ui.add_space(6.0);
        if !item.is_supported() {
            ui.label(
                RichText::new("Движок этого правила ещё не реализован (следующие этапы плана).")
                    .color(Color32::from_rgb(230, 150, 60)),
            );
            for e in dism_rules::engines::missing_engines(item) {
                let st = dism_rules::engines::status(&e);
                ui.label(
                    RichText::new(format!("требуется движок: {e} — {st}"))
                        .small()
                        .monospace(),
                );
            }
        }
        if let Some(scan) = item.scans.iter().find(|s| s.applicable.is_some()) {
            if let Some(w) = &scan.warning {
                ui.add_space(6.0);
                ui.label(RichText::new("⚠ предупреждение").color(Color32::LIGHT_RED).strong());
                ui.label(RichText::new(w).color(Color32::from_rgb(230, 190, 120)));
            }
            if self.expert {
                if let Some(c) = &scan.applicable {
                    ui.add_space(6.0);
                    ui.label(RichText::new("условие применимости:").small().weak());
                    ui.label(RichText::new(dism_rules::cond::describe(c)).monospace().small());
                }
            }
        }
        if self.expert {
            ui.add_space(6.0);
            ui.label(RichText::new(format!("вариантов условий: {}", item.scans.len())).small().weak());
            ui.label(RichText::new(format!("вес в прогрессе: {}", item.max_work())).small().weak());
        }
        // The folders the rule will walk. `%TEMP%` and friends can point to
        // another drive entirely, and a big estimate is only believable when
        // the path is visible next to it.
        // Where the bytes are: one rule can touch several drives at once, and a
        // single total hides that.
        if let Some(row) = self.rows.iter().find(|r| r.idx == idx) {
            if let Some(size) = row.size {
                if size > 0 && !row.drives.is_empty() {
                    ui.add_space(6.0);
                    ui.label(RichText::new("по дискам:").small().weak());
                    for (drive, bytes) in &row.drives {
                        ui.label(
                            RichText::new(format!(
                                "{} — {}",
                                drive_label(*drive),
                                human_bytes(*bytes)
                            ))
                            .small()
                            .monospace(),
                        );
                    }
                    if row.drives.len() > 1 {
                        ui.label(
                            RichText::new(format!("итого: {}", human_bytes(size)))
                                .small()
                                .weak(),
                        );
                    }
                }
            }
        }
        let mut roots: Vec<String> = Vec::new();
        for action in item
            .scans
            .iter()
            .filter(|s| s.applicable.is_some())
            .flat_map(|s| s.actions.iter())
        {
            let dism_rules::model::Action::General { root, .. } = action else {
                continue;
            };
            let expanded = if root.trim_start().starts_with('?') {
                match dism_rules::actions::eval_root(root, self.probe.as_ref()) {
                    Ok(value) => dism_rules::SysProbe::expand(self.probe.as_ref(), &value),
                    Err(_) => dism_rules::SysProbe::expand(self.probe.as_ref(), root),
                }
            } else {
                dism_rules::SysProbe::expand(self.probe.as_ref(), root)
            };
            let text = expanded.display().to_string();
            if !roots.contains(&text) && roots.len() < 4 {
                roots.push(text);
            }
        }
        if !roots.is_empty() {
            ui.add_space(6.0);
            ui.label(RichText::new("где ищет:").small().weak());
            for root in roots {
                ui.label(RichText::new(root).small().monospace());
            }
        }
    }

    /// Menu with saved selections: save the current one, load an existing file.
    fn presets_menu_ui(&mut self, ui: &mut egui::Ui) {
        // Always re-read the folder, so files copied in by hand show up at once.
        self.preset_files = crate::presets::list_for(crate::presets::Tab::Cleanup);
        if ui.button("Сохранить текущий набор…").clicked() {
            self.preset_save_name = Some(crate::presets::now_text().replace([':', ' '], "-"));
            ui.close_menu();
        }
        ui.separator();
        if self.preset_files.is_empty() {
            ui.label(RichText::new("сохранённых наборов пока нет").small().weak());
        } else {
            ui.label(RichText::new("загрузить набор").small().weak());
            let files = self.preset_files.clone();
            for path in files {
                let title = crate::presets::title_of(&path);
                if ui.button(title).clicked() {
                    self.load_preset(&path);
                    ui.close_menu();
                }
            }
        }
        ui.separator();
        if ui.button("Открыть папку с наборами").clicked() {
            let dir = crate::presets::dir();
            let _ = std::process::Command::new("explorer").arg(&dir).spawn();
        }
        if let Some(msg) = &self.preset_msg {
            ui.separator();
            ui.label(RichText::new(msg).small().weak());
        }
    }

    /// Names of the rules that are currently checked.
    fn checked_rule_names(&self) -> Vec<String> {
        self.rows
            .iter()
            .filter(|r| r.checked)
            .map(|r| self.rules.cleanup[r.idx].name.clone())
            .collect()
    }

    /// Store the current selection under `title`.
    fn save_preset(&mut self, title: &str) {
        let section = self.cleanup_section();
        if section.ticks.is_empty() {
            let msg = "нечего сохранять: ни одно правило не отмечено".to_string();
            self.log_line(msg.clone());
            self.preset_msg = Some(msg);
            return;
        }
        let preset = crate::presets::Preset::single(section);
        match crate::presets::save(title, &preset) {
            Ok(path) => {
                let msg = format!(
                    "набор сохранён: {} ({} правил)",
                    path.display(),
                    preset.sections.first().map(|s| s.ticks.len()).unwrap_or(0)
                );
                self.log_line(msg.clone());
                self.preset_msg = Some(msg);
                self.preset_files = crate::presets::list_for(crate::presets::Tab::Cleanup);
            }
            Err(e) => {
                let msg = format!("не удалось сохранить набор: {e}");
                self.log_line(msg.clone());
                self.preset_msg = Some(msg);
            }
        }
    }

    /// Apply a preset file to the cleanup list.
    fn load_preset(&mut self, path: &std::path::Path) {
        let preset = match crate::presets::load_preset(path) {
            Ok(p) => p,
            Err(e) => {
                let msg = format!("не удалось прочитать {}: {e}", path.display());
                self.log_line(msg.clone());
                self.preset_msg = Some(msg);
                return;
            }
        };
        let Some(section) = preset.section(crate::presets::Tab::Cleanup) else {
            let msg = format!(
                "в наборе «{}» нет раздела для очистки",
                crate::presets::title_of(path)
            );
            self.log_line(msg.clone());
            self.preset_msg = Some(msg);
            return;
        };
        let mut applied = 0usize;
        let mut unknown: Vec<String> = Vec::new();
        let mut unsupported = 0usize;
        for row in &mut self.rows {
            let item = &self.rules.cleanup[row.idx];
            let hit = section.decides(&item.name) == Some(true);
            row.checked = hit && item.is_supported();
            if hit {
                applied += 1;
                if !item.is_supported() {
                    unsupported += 1;
                }
            }
        }
        for name in section.ticks.iter().chain(section.keeps.iter()) {
            if !self.rules.cleanup.iter().any(|i| i.name.eq_ignore_ascii_case(name.trim())) {
                unknown.push(name.clone());
            }
        }
        let mut msg = format!(
            "набор загружен: {} — отмечено {applied} из {}",
            crate::presets::title_of(path),
            section.ticks.len()
        );
        if unsupported > 0 {
            msg.push_str(&format!(", без движка: {unsupported}"));
        }
        if !unknown.is_empty() {
            msg.push_str(&format!(", неизвестных правил: {}", unknown.len()));
            for n in unknown.iter().take(3) {
                msg.push_str(&format!(" ({n})"));
            }
        }
        self.log_line(msg.clone());
        self.preset_msg = Some(msg);
    }

    /// Dialog that asks for a preset name before saving.
    fn preset_save_window(&mut self, ctx: &egui::Context) {
        let Some(mut name) = self.preset_save_name.clone() else {
            return;
        };
        let mut open = true;
        let mut save = false;
        let mut cancel = false;
        egui::Window::new("Сохранить набор галочек")
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label("Название набора:");
                let edit = ui.text_edit_singleline(&mut name);
                edit.request_focus();
                if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    save = true;
                }
                ui.label(
                    RichText::new(format!(
                        "файл: {}",
                        crate::presets::dir()
                            .join(format!("{}.txt", crate::presets::file_name(&name)))
                            .display()
                    ))
                    .small()
                    .weak(),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("Сохранить").clicked() {
                        save = true;
                    }
                    if ui.button("Отмена").clicked() {
                        cancel = true;
                    }
                });
            });
        if save {
            self.preset_save_name = None;
            self.save_preset(&name);
        } else if cancel || !open {
            self.preset_save_name = None;
        } else {
            self.preset_save_name = Some(name);
        }
    }

    /// Grab the native window handle once and repair a stale window offset.
    fn sync_window_handle(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if self.hwnd == 0 {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(handle) = frame.window_handle() {
                if let RawWindowHandle::Win32(win32) = handle.as_raw() {
                    self.hwnd = win32.hwnd.get() as usize;
                    logging::info(format!("окно: hwnd={:#x}", self.hwnd));
                }
            }
        }
        if self.hwnd == 0 || self.resync_done {
            return;
        }
        // If the backend's pointer position disagrees with the real one, the
        // window was moved by Windows during start-up and the backend still uses
        // the old place. Move the window once to make it re-read the position.
        let some = self.pointer_client(ctx).zip(ctx.input(|i| i.pointer.latest_pos()));
        if let Some((real_pos, backend_pos)) = some {
            let diff = (real_pos - backend_pos).length();
            if diff > 2.0 {
                let hwnd = self.hwnd as *mut core::ffi::c_void;
                let ok = dism_rules::winapi::resync_window_position(hwnd);
                self.resync_done = true;
                logging::warn(format!(
                    "положение окна разошлось на {diff:.0} px, пересинхронизация: {ok}"
                ));
            } else {
                self.resync_done = true;
            }
        }
    }

    /// Real pointer position inside the window, in egui points.
    ///
    /// Read from Windows instead of the window backend, whose cached window
    /// offset can lag behind the real window position after start-up. Without
    /// this, clicks land on the wrong row (or in the gap between rows).
    fn pointer_client(&self, ctx: &egui::Context) -> Option<egui::Pos2> {
        if self.hwnd == 0 {
            return None;
        }
        let hwnd = self.hwnd as *mut core::ffi::c_void;
        let (x, y) = dism_rules::winapi::cursor_in_client(hwnd)?;
        let ppp = ctx.pixels_per_point();
        Some(egui::pos2(x / ppp, y / ppp))
    }

    /// Turn a mouse click into list actions (select / toggle / collapse).
    ///
    /// egui's hit-test does not deliver input to widgets inside this pane, so the
    /// rows are resolved here from raw pointer input and their drawn rects.
    fn resolve_list_input(&mut self, ctx: &egui::Context) {
        if self.confirm.is_some() || self.preset_save_name.is_some() {
            return;
        }
        let (clicked, double) = ctx.input(|i| {
            (
                i.pointer.button_clicked(egui::PointerButton::Primary),
                i.pointer.button_double_clicked(egui::PointerButton::Primary),
            )
        });
        if !clicked {
            return;
        }
        let Some(pos) = self.pointer_client(ctx) else {
            return;
        };
        // Menus and drop-downs are drawn above the list: a click that lands on
        // them must not also act on the row underneath. Tooltips are drawn right
        // at the pointer too, but they never take clicks, so they must not
        // swallow the input — otherwise a row with a hover hint could never be
        // unchecked.
        if self.popup_open {
            return;
        }

        if let Some((name, _)) = self.header_bands.iter().find(|(_, r)| r.contains(pos)) {
            let name = name.clone();
            if !self.collapsed.remove(&name) {
                self.collapsed.insert(name);
            }
            return;
        }

        let Some((idx, rect)) = self
            .row_bands
            .iter()
            .find(|(_, r)| r.contains(pos))
            .copied()
        else {
            return;
        };

        if pos.x < rect.min.x + 26.0 {
            // Click on the checkbox: toggle only this rule.
            if self.rules.cleanup[idx].is_supported() {
                if let Some(row) = self.rows.iter_mut().find(|r| r.idx == idx) {
                    row.checked = !row.checked;
                    logging::info(format!(
                        "Галочка «{}»: {}",
                        self.rules.cleanup[idx].name,
                        if row.checked { "включена" } else { "снята" }
                    ));
                }
            }
        } else {
            self.selected = Some(idx);
            // Double click anywhere on the row sets the check mark too, so the
            // user does not have to aim at the small box.
            if double && self.rules.cleanup[idx].is_supported() {
                if let Some(row) = self.rows.iter_mut().find(|r| r.idx == idx) {
                    row.checked = !row.checked;
                    logging::info(format!(
                        "Галочка «{}» (двойной щелчок): {}",
                        self.rules.cleanup[idx].name,
                        if row.checked { "включена" } else { "снята" }
                    ));
                }
            }
        }
    }

    /// Debug aid (`DISM_CLEANER_DEBUG_UI=1`): logs pointer/geometry facts once
    /// per second and on every click, so hit-testing can be diagnosed directly.
    fn debug_dump(&mut self, ctx: &egui::Context) {
        if !self.dbg {
            return;
        }
        let hover = ctx.input(|i| i.pointer.hover_pos());
        let screen = ctx.screen_rect();
        if let Some(h) = hover {
            // Crosshair + coordinate readout on the debug layer, above everything.
            let p = ctx.debug_painter();
            let col = Color32::from_rgb(255, 220, 60);
            p.hline(h.x - 12.0..=h.x + 12.0, h.y, egui::Stroke::new(1.0_f32, col));
            p.vline(h.x, h.y - 12.0..=h.y + 12.0, egui::Stroke::new(1.0_f32, col));
            p.text(
                h + egui::vec2(14.0, -14.0),
                egui::Align2::LEFT_BOTTOM,
                format!("{:.0},{:.0}", h.x, h.y),
                egui::FontId::monospace(12.0),
                col,
            );
        }
        let now = ctx.input(|i| i.time);
        let clicked = ctx.input(|i| i.pointer.any_click());
        let raw_scroll_any = ctx.input(|i| i.raw_scroll_delta.y);
        if !clicked && raw_scroll_any == 0.0 && now - self.dbg_last < 1.0 {
            return;
        }
        self.dbg_last = now;
        let layer_at = hover.and_then(|h| ctx.layer_id_at(h));
        let top_layer = ctx.top_layer_id();
        let (interact_pos, latest_pos, any_down, primary_down, dragging, raw_scroll, smooth_scroll) =
            ctx.input(|i| {
                (
                    i.pointer.interact_pos(),
                    i.pointer.latest_pos(),
                    i.pointer.any_down(),
                    i.pointer.primary_down(),
                    i.pointer.is_decidedly_dragging(),
                    i.raw_scroll_delta.y,
                    i.smooth_scroll_delta.y,
                )
            });
        let mut text = format!(
            "UI-DEBUG click={clicked} hover={:?} screen=({:.0}x{:.0}) layer_at={:?} top={:?}\n  pointer latest={:?} interact={:?} down={any_down}/{primary_down} dragging={dragging} scroll raw={raw_scroll:.1} smooth={smooth_scroll:.1}",
            hover.map(|p| (p.x as i32, p.y as i32)),
            screen.width(),
            screen.height(),
            layer_at,
            top_layer,
            latest_pos.map(|p| (p.x as i32, p.y as i32)),
            interact_pos.map(|p| (p.x as i32, p.y as i32)),
        );
        for line in &self.dbg_rows {
            text.push_str("\n  ");
            text.push_str(line);
        }
        logging::info(text);
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.dbg_rows.clear();
        self.row_bands.clear();
        self.header_bands.clear();
        // Remembered before any widget runs: a menu that is open at the start of
        // the frame swallows this click, and it is already closed by the time the
        // list input is resolved at the end of the frame.
        self.popup_open = ctx.memory(|m| m.any_popup_open());
        self.sync_window_handle(ctx, frame);
        self.handle_keys(ctx);
        self.handle_events(ctx);
        // Every tab collects its finished work, not only the one on screen:
        // otherwise an operation that ends while another tab is open stays
        // "running" and keeps the window-wide rule blocking everything else.
        self.features.poll_background(ctx);
        self.updates.poll_background(ctx);
        self.appx.poll_background(ctx);
        self.apps.poll_background(ctx);

        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.add_space(4.0);
            self.top_bar(ui);
            if let Some(reason) = self.blocked_reason() {
                ui.add_space(2.0);
                ui.horizontal_wrapped(|ui| {
                    let headline = if !self.place.may_change() {
                        "Изменение системы запрещено: программа запущена не из установки"
                    } else {
                        "Изменение системы запрещено: правила не проверены"
                    };
                    ui.label(
                        RichText::new(headline)
                            .strong()
                            .color(Color32::from_rgb(235, 150, 90)),
                    )
                    .on_hover_text(reason.clone());
                    ui.label(
                        RichText::new("Просмотр и оценка объёма работают как обычно.")
                            .small()
                            .weak(),
                    );
                });
            }
            ui.add_space(4.0);
        });

        if self.show_log {
            egui::TopBottomPanel::bottom("log").resizable(true).min_height(120.0).default_height(190.0).show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Журнал").strong());
                    if let Some(p) = logging::log_path() {
                        let name = p
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("dism-cleaner.log")
                            .to_string();
                        ui.label(RichText::new(name).small().weak())
                            .on_hover_text(p.display().to_string());
                    }
                });
                egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink([false, true]).show(ui, |ui| {
                    for line in &self.log {
                        ui.add(egui::Label::new(RichText::new(line).monospace().small()).wrap());
                    }
                });
            });
        }

        // Status bar: two short lines instead of one long one that gets cut.
        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!(
                        "правил: {}  ·  {}",
                        self.rules.cleanup.len(),
                        short_source(&self.source)
                    ))
                    .small()
                    .weak(),
                )
                .on_hover_text(format!("источник правил: {}", self.source));
                if let Some(result) = &self.last_result {
                    ui.separator();
                    ui.label(
                        RichText::new(result.clone())
                            .small()
                            .color(Color32::from_rgb(150, 200, 150)),
                    );
                }
                if let Some(run) = &self.preset_run {
                    ui.separator();
                    ui.label(
                        RichText::new(format!(
                            "набор: шаг {}/{}",
                            run.progress.0, run.progress.1
                        ))
                        .small()
                        .weak(),
                    );
                    if ui
                        .button("Остановить набор")
                        .on_hover_text("Остановит следующие шаги; текущий шаг доработает")
                        .clicked()
                    {
                        run.cancel();
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.checkbox(&mut self.show_log, "Журнал")
                        .on_hover_text("Показать или скрыть журнал внизу окна");
                    ui.separator();
                    if self.sandboxed {
                        ui.label(
                            RichText::new("запуск из небезопасного места")
                                .small()
                                .color(Color32::LIGHT_RED),
                        )
                        .on_hover_text(format!(
                            "Программа лежит в папке, которую Windows считает небезопасной \
                             (папка проекта, облачная или синхронизируемая). Из-за этого \
                             система запрещает ей менять системные файлы, чистить хранилище \
                             компонентов и читать журналы — отсюда «ошибок: тысячи» и очистка \
                             почти без результата.\n\n\
                             Права администратора здесь не помогают: ограничение стоит на \
                             самой папке, а не на правах.\n\n\
                             Что сделать: запустите «Запуск.cmd» рядом с программой — он \
                             поставит её в C:\\DismCleaner; есть вариант «Установить в \
                             Program Files.cmd».\n\n\
                             Технически: уровень доступа процесса 0x{:X}; 0x1000 — Windows \
                             ограничила программу из-за места запуска.",
                            self.integrity
                        ));
                        ui.separator();
                    }
                });
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new(os_text(&self.probe)).small().weak());
                ui.separator();
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.elevated {
                        ui.label(
                            RichText::new("права администратора: да")
                                .small()
                                .color(Color32::from_rgb(140, 200, 140)),
                        );
                    } else {
                        ui.label(
                            RichText::new("права администратора: нет")
                                .small()
                                .color(Color32::LIGHT_RED),
                        );
                    }
                });
            });
        });
        egui::CentralPanel::default().show(ctx, |ui| match self.tab {
            Tab::Cleanup => self.cleanup_tab(ui, ctx),
            Tab::Tweaks => {
                self.tweaks
                    .ui(ui, ctx, &self.rules, self.probe.as_ref(), self.may_change());
                if let Some(text) = self.tweaks.take_fresh() {
                    self.show_text_result("Настройки Windows", text);
                }
            }
            Tab::System => {
                self.system
                    .ui(ui, self.rules.as_ref(), self.probe.as_ref(), self.place);
            }
            Tab::Services => {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.startup_page, StartupPage::Services, "Службы");
                    ui.selectable_value(
                        &mut self.startup_page,
                        StartupPage::Autostart,
                        "Автозагрузка",
                    );
                });
                ui.separator();
                match self.startup_page {
                    StartupPage::Services => {
                        let allow = self.may_change();
                        let mut host = crate::services_view::WindowsServiceHost;
                        self.services.ui(ui, ctx, &mut host, allow);
                        if let Some(text) = self.services.take_fresh() {
                            self.show_text_result("Службы Windows", text);
                        }
                    }
                    StartupPage::Autostart => {
                        let allow = self.may_change();
                        let mut host = dism_rules::autostart::WindowsAutostartHost;
                        self.autostart.ui(ui, ctx, &mut host, allow);
                        if let Some(text) = self.autostart.take_fresh() {
                            self.show_text_result("Автозагрузка", text);
                        }
                    }
                }
            }
            Tab::Optimize => {
                let messages = self.optimize.ui(ui, &self.rules, self.probe.as_ref(), ctx);
                for line in messages {
                    self.log_line(line);
                }
                if let Some(text) = self.optimize.take_fresh() {
                    self.show_text_result("Итог оптимизации", text);
                }
            }
            Tab::Appx => {
                self.appx.ui(ui, ctx);
                if let Some(text) = self.appx.take_fresh() {
                    self.show_text_result("Итог: приложения Appx", text);
                }
            }
            Tab::Updates => {
                self.updates.ui(ui, ctx);
                if let Some(text) = self.updates.take_fresh() {
                    self.show_text_result("Итог: обновления", text);
                }
            }
            Tab::Features => {
                self.features.ui(ui, ctx);
                if let Some(text) = self.features.take_fresh() {
                    self.show_text_result("Итог: компоненты Windows", text);
                }
            }
            Tab::Apps => {
                self.apps.ui(ui, ctx);
                if let Some(text) = self.apps.take_fresh() {
                    self.show_text_result("Итог: программы", text);
                }
            }
        });

        // Confirmation dialog: built from the frozen snapshot, drawn by the one
        // shared modal window. What the user reads here is exactly what the
        // button will do, and closing the window always means «Отмена».
        if let Some(confirmed) = self.confirm.clone() {
            let mode = confirmed.mode;
            let total_selected = confirmed.rules.len();
            let risky = confirmed
                .rules
                .iter()
                .filter(|idx| self.rules.cleanup[**idx].level == 0)
                .count();
            let bytes = confirmed.bytes;
            let per_disk = confirmed.per_disk.clone();
            let level = dism_rules::winapi::integrity_level();
            let risky_names: Vec<String> = self
                .rows
                .iter()
                .filter(|r| r.checked)
                .filter(|r| self.rules.cleanup[r.idx].level == 0)
                .map(|r| self.rules.cleanup[r.idx].name.clone())
                .take(4)
                .collect();
            let mut dialog = crate::confirm_dialog::Dialog::new(
                "Подтверждение",
                match mode {
                    Mode::Scan => "Оценить объём выбранного?",
                    Mode::Clean => "Удалить выбранные файлы?",
                },
                match mode {
                    Mode::Scan => "Сканировать",
                    Mode::Clean => "Очистить",
                },
            )
            .fact(format!("Правил выбрано: {total_selected}"));
            if bytes > 0 {
                dialog
                    .facts
                    .push(format!("Ожидается освободить: {}", human_bytes(bytes)));
                if !per_disk.is_empty() {
                    dialog.facts.push(format!("по дискам: {per_disk}"));
                }
            }
            if matches!(mode, Mode::Clean) {
                dialog.warnings.push(
                    "Файлы будут удалены без возможности восстановления из корзины.".to_string(),
                );
            }
            if risky > 0 {
                dialog.warnings.push(format!(
                    "Внимание: {risky} правил уровня 0 (есть риск) — это пункты, \
                     которые нельзя отменить или которые понадобятся позже \
                     (источники установки, драйверы, сжатие системы)."
                ));
                if !risky_names.is_empty() {
                    let mut text = risky_names.join(", ");
                    if risky > risky_names.len() {
                        text.push_str(&format!(" и ещё {}", risky - risky_names.len()));
                    }
                    dialog.facts.push(text);
                }
            }
            if matches!(mode, Mode::Scan) {
                dialog
                    .facts
                    .push("Режим: только оценка, удаления не будет.".to_string());
            }
            let sandboxed = self.sandboxed;
            let mut copied_path = false;
            let exe_dir = std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.display().to_string()))
                .unwrap_or_default();
            let answer = crate::confirm_dialog::ask_with(ctx, &dialog, |ui| {
                if !sandboxed {
                    return;
                }
                ui.add_space(6.0);
                ui.label(
                    RichText::new(
                        "Программа запущена из небезопасного места — папки, которой Windows \
                         не доверяет. Поэтому система не даёт ей менять системные файлы, и \
                         часть пунктов закончится отказом в доступе.",
                    )
                    .color(Color32::LIGHT_RED),
                );
                ui.label(
                    RichText::new(
                        "Права администратора здесь не помогают: ограничение стоит на самой \
                         папке, из которой запущена программа.",
                    )
                    .small()
                    .weak(),
                );
                ui.label(
                    RichText::new(format!("папка запуска: {exe_dir}"))
                        .small()
                        .monospace()
                        .weak(),
                );
                ui.label(
                    RichText::new(format!(
                        "Что сделать: запустить «Запуск.cmd» рядом с программой — он \
                         поставит её в защищённую папку (C:\\DismCleaner), ограничение исчезнет. \
                         Технически: уровень доступа процесса 0x{level:04X}."
                    ))
                    .small()
                    .weak(),
                );
                ui.horizontal(|ui| {
                    // Explorer cannot even start from a low-integrity process
                    // (0xc0000142), so the dialog copies the path instead of
                    // pretending to open a window.
                    if ui
                        .button(RichText::new("Скопировать путь к папке").strong())
                        .on_hover_text(
                            "Вставьте путь в адресную строку проводника (Win+E), затем \
                             скопируйте эту папку, например в C:\\DismCleaner.",
                        )
                        .clicked()
                    {
                        ui.ctx().copy_text(exe_dir.clone());
                        copied_path = true;
                    }
                    ui.label(
                        RichText::new("Win+E, затем вставить путь и скопировать папку")
                            .small()
                            .weak(),
                    );
                });
            });
            if copied_path {
                self.log_line(format!("скопирован путь к папке запуска: {exe_dir}"));
            }
            match answer {
                Some(crate::confirm_dialog::Answer::Confirmed) => {
                    let rules = confirmed.rules.clone();
                    self.confirm = None;
                    // The user agreed to the exact list; now show the support window.
                    // The run starts only after «ОК», and only once.
                    self.pending_run = Some((mode, rules));
                    self.clean_gate.begin(ctx.input(|input| input.time));
                }
                Some(crate::confirm_dialog::Answer::Cancelled) => self.confirm = None,
                None => {}
            }
        }

        // A whole-machine preset: confirm the exact plan first, then run it.
        if let Some(plan) = self.preset_plan.clone() {
            let mut dialog = crate::confirm_dialog::Dialog::new(
                "Запуск набора",
                format!("Выполнить {}?", plan.source),
                "Выполнить",
            );
            for line in plan.preview(12).lines().skip(1) {
                let line = line.trim();
                if let Some(rest) = line.strip_prefix('•') {
                    dialog.facts.push(rest.trim().to_string());
                } else if !line.is_empty() {
                    dialog.facts.push(line.to_string());
                }
            }
            dialog.note = Some(
                "Шаги выполняются по одному. «Отмена» остановит следующие.".to_string(),
            );
            // Building a plan only reads; running it needs the right to change the
            // machine. In a portable copy the user can still look at the plan.
            let allowed = self.may_change();
            dialog.confirm_enabled = allowed;
            if !allowed {
                dialog.warnings.push(
                    self.blocked_reason()
                        .unwrap_or_else(|| "Изменение системы запрещено.".to_string()),
                );
                dialog.note = Some(
                    "Это только просмотр плана: отсюда набор не запустится.".to_string(),
                );
            }
            match crate::confirm_dialog::ask(ctx, &dialog) {
                Some(crate::confirm_dialog::Answer::Confirmed) if allowed => {
                    self.preset_plan = None;
                    self.pending_preset = Some(plan);
                    self.preset_gate.begin(ctx.input(|input| input.time));
                }
                Some(crate::confirm_dialog::Answer::Confirmed)
                | Some(crate::confirm_dialog::Answer::Cancelled) => self.preset_plan = None,
                None => {}
            }
        }

        // The preset run reports its steps here, on every frame.
        if let Some(mut run) = self.preset_run.take() {
            if run.poll() {
                if let Some(report) = run.finished.take() {
                    let text = format!(
                        "{}\n\n{}\n\n{}",
                        run.source,
                        report.summary(),
                        if report.lines.is_empty() {
                            "шагов не было".to_string()
                        } else {
                            report.lines.join("\n")
                        }
                    );
                    self.log_line(format!("{}: {}", run.source, report.summary()));
                    self.show_text_result("Набор ПК: итог", text);
                    // The run may have changed Windows settings: read them again so
                    // the "Настройки" tab does not show the states from before.
                    self.tweaks.refresh();
                }
            } else {
                self.preset_run = Some(run);
                ctx.request_repaint_after(std::time::Duration::from_millis(200));
            }
        }

        self.resolve_list_input(ctx);
        self.preset_save_window(ctx);
        self.preset_picker_window(ctx);
        self.profile_picker_window(ctx);
        self.legacy_window(ctx);
        self.support_windows(ctx);
        self.result_window(ctx);
        self.debug_dump(ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(status: ItemStatus, bytes: u64, files: u64, errors: u64, notes: &[&str]) -> ItemResult {
        ItemResult {
            name: "проба".into(),
            bytes,
            files,
            dirs: 0,
            errors,
            denied: 0,
            busy: 0,
            vanished: 0,
            other_err: 0,
            deferred: 0,
            drives: Vec::new(),
            status,
            notes: notes.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn scan_states_follow_the_numbers() {
        assert_eq!(
            row_state_for(Mode::Scan, &result(ItemStatus::Done, 4096, 3, 0, &[])),
            RowState::Measured
        );
        // Nothing found at all: saying "измерено" next to an empty size was the
        // reason the list looked broken.
        assert_eq!(
            row_state_for(Mode::Scan, &result(ItemStatus::Done, 0, 0, 0, &[])),
            RowState::Empty
        );
        // DISM refuses to size the component store before cleaning.
        let winsxs = result(
            ItemStatus::Done,
            0,
            0,
            0,
            &["объём заранее неизвестен: DISM не сообщает его без очистки"],
        );
        assert_eq!(row_state_for(Mode::Scan, &winsxs), RowState::UnknownSize);
        // Driver store: packages found, size not reported by the engine.
        let drivers = result(
            ItemStatus::Done,
            0,
            3,
            0,
            &["объём заранее неизвестен: размер пакета не сообщается"],
        );
        assert_eq!(row_state_for(Mode::Scan, &drivers), RowState::UnknownSize);
        // Counted objects without a note still mean "размер неизвестен", not
        // "измерено без числа".
        assert_eq!(
            row_state_for(Mode::Scan, &result(ItemStatus::Done, 0, 2, 0, &[])),
            RowState::UnknownSize
        );
    }

    #[test]
    fn clean_states_separate_success_from_failure() {
        assert_eq!(
            row_state_for(Mode::Clean, &result(ItemStatus::Done, 4096, 3, 0, &[])),
            RowState::Cleaned
        );
        // Some files removed, some locked: this is "частично", not "ошибки".
        assert_eq!(
            row_state_for(Mode::Clean, &result(ItemStatus::Done, 4096, 3, 5, &[])),
            RowState::Partial
        );
        // Nothing removed and errors: the honest word is "ошибки".
        assert_eq!(
            row_state_for(Mode::Clean, &result(ItemStatus::Done, 0, 0, 7, &[])),
            RowState::Failed
        );
        // Nothing to remove and no errors: "пусто", not a failure.
        assert_eq!(
            row_state_for(Mode::Clean, &result(ItemStatus::Done, 0, 0, 0, &[])),
            RowState::Empty
        );
    }

    #[test]
    fn engine_statuses_keep_their_words() {
        assert_eq!(
            row_state_for(Mode::Scan, &result(ItemStatus::Unsupported, 0, 0, 0, &[])),
            RowState::Unsupported
        );
        assert_eq!(
            row_state_for(Mode::Scan, &result(ItemStatus::NoApplicable, 0, 0, 0, &[])),
            RowState::NotApplicable
        );
        assert_eq!(
            row_state_for(Mode::Scan, &result(ItemStatus::Skipped, 0, 0, 0, &[])),
            RowState::Skipped
        );
        assert_eq!(
            row_state_for(Mode::Clean, &result(ItemStatus::Cancelled, 0, 0, 0, &[])),
            RowState::Idle
        );
    }

    #[test]
    fn popup_text_contains_every_number() {
        let mut popup = Popup::new("Итог очистки", "Освобождено 1.5 ГБ");
        popup.row("Файлов", "42");
        popup.row("По дискам", "C: 1.0 ГБ, D: 0.5 ГБ");
        popup.line("Больше всего дали:");
        popup.line("  Временные файлы — 1.0 ГБ");
        let text = popup_plain(&popup.headline, &popup.rows, &popup.lines);
        assert!(text.starts_with("Освобождено 1.5 ГБ"), "{text}");
        assert!(text.contains("Файлов: 42"), "{text}");
        assert!(text.contains("C: 1.0 ГБ, D: 0.5 ГБ"), "{text}");
        assert!(text.contains("Временные файлы"), "{text}");
    }

    #[test]
    fn every_state_has_a_hint_and_a_colour() {
        let states = [
            RowState::Idle,
            RowState::Measured,
            RowState::Empty,
            RowState::UnknownSize,
            RowState::Cleaned,
            RowState::Partial,
            RowState::Failed,
            RowState::Skipped,
            RowState::Unsupported,
            RowState::NotApplicable,
        ];
        for state in states {
            assert!(!state.hint().is_empty(), "{state:?} без подсказки");
            assert_ne!(state.colour(), Color32::TRANSPARENT, "{state:?} без цвета");
        }
        // The three "not my fault" states must not be green any more.
        assert_ne!(RowState::Skipped.colour(), RowState::Measured.colour());
        assert_ne!(RowState::NotApplicable.colour(), RowState::Measured.colour());
        assert_eq!(RowState::label(RowState::UnknownSize), "неизвестно");
    }
}
