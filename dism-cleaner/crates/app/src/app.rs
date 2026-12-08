//! egui front-end: five tabs, with the cleanup tab fully wired to the engine.

use std::sync::Arc;
use std::time::Duration;

use eframe::egui;
use egui::{Color32, RichText};

use dism_rules::actions::FailureKind;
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
            RowState::Measured => dism_rules::tr!("измерено"),
            RowState::Empty => dism_rules::tr!("пусто"),
            RowState::UnknownSize => dism_rules::tr!("неизвестно"),
            RowState::Cleaned => dism_rules::tr!("очищено"),
            RowState::Partial => dism_rules::tr!("частично"),
            RowState::Failed => dism_rules::tr!("ошибки"),
            RowState::Skipped => dism_rules::tr!("пропущено"),
            RowState::Unsupported => dism_rules::tr!("нет движка"),
            RowState::NotApplicable => dism_rules::tr!("не применимо"),
        }
    }

    /// Colour code: green — всё хорошо, серый — ничего не делали, orange —
    /// нужно внимание, red — не получилось. The exact shade comes from the
    /// active theme, otherwise pale green disappeared on a light background.
    fn colour(self, visuals: &egui::Visuals) -> Color32 {
        let p = crate::theme::of(visuals);
        match self {
            RowState::Measured | RowState::Cleaned => p.ok,
            RowState::Empty | RowState::Unsupported | RowState::NotApplicable => p.faint,
            RowState::UnknownSize | RowState::Skipped | RowState::Partial => p.warn,
            RowState::Failed => p.danger,
            RowState::Idle => p.faint,
        }
    }

    /// Plain-language explanation for the hover hint.
    fn hint(self) -> &'static str {
        match self {
            RowState::Idle => dism_rules::tr!("Правило ещё не проверялось — нажмите «Сканировать»."),
            RowState::Measured => {
                dism_rules::tr!("Правило проверено, объём посчитан. Сколько и на каких дисках — справа и в панели с подробностями.")
            }
            RowState::Empty => {
                dism_rules::tr!("Правило проверено: удалять нечего — папок и файлов по этому пункту нет.")
            }
            RowState::UnknownSize => {
                dism_rules::tr!("Правило проверено, но Windows не сообщает размер заранее (очистка хранилища компонентов). Освобождённое место станет известно после очистки.")
            }
            RowState::Cleaned => dism_rules::tr!("Очистка выполнена, всё, что нашлось, удалено."),
            RowState::Partial => {
                dism_rules::tr!("Очистка выполнена частично: часть файлов удалена, часть удалить не удалось. Причина и количество — в журнале.")
            }
            RowState::Failed => {
                dism_rules::tr!("Удалить ничего не удалось: нет прав или файлы заняты другими программами. Точная причина и количество — в журнале.")
            }
            RowState::Skipped => {
                dism_rules::tr!("Правило пропущено: его условие не удалось вычислить — например, путь берётся из реестра, а записи нет. Ничего не удалялось.")
            }
            RowState::Unsupported => {
                dism_rules::tr!("Эта версия программы пока не умеет выполнять такое правило — движка нет.")
            }
            RowState::NotApplicable => {
                dism_rules::tr!("Правило не подходит этой системе: другая версия Windows, нет нужной папки или другой режим работы.")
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
            let size_unknown = result.size_unknown;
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

/// Human name of a language code, or the code itself for unknown ones.
fn language_name(code: &str) -> &str {
    dism_rules::i18n::LANGUAGES
        .iter()
        .find(|(c, _)| *c == code)
        .map(|(_, name)| *name)
        .unwrap_or(code)
}

/// Left/top of the name text in a cleanup row, after the checkbox.
const ROW_NAME_X: f32 = 32.0;
/// Small margin between the last table cell and the right border.
const ROW_RIGHT_PAD: f32 = 6.0;
/// Gap between the name and the three right-hand cells.
const ROW_COL_GAP: f32 = 8.0;

/// Geometry of the four visible cells of one cleanup row.
///
/// The old row reserved a fixed 255 px on the right, so widening the window
/// only stretched the name column and left the status/size cells at the same
/// narrow width. Here every column gets a share of the width, with a readable
/// minimum; the name gets what is left. The status column takes the largest
/// share because its words are the longest; disk and size grow with it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct RuleColumns {
    name_right: f32,
    status_left: f32,
    status_right: f32,
    drive_left: f32,
    drive_right: f32,
    size_right: f32,
}

impl RuleColumns {
    fn for_row(rect: egui::Rect) -> Self {
        let right = rect.max.x - ROW_RIGHT_PAD;
        let usable = (right - (rect.min.x + ROW_NAME_X)).max(120.0);
        let free = (usable - 3.0 * ROW_COL_GAP).max(60.0);
        let mut status = (free * 0.24).max(100.0);
        let mut drive = (free * 0.13).max(60.0);
        let mut size = (free * 0.13).max(72.0);
        let mut name = free - status - drive - size;
        // On a very narrow window keep at least a little room for the name:
        // shrink the three right cells proportionally instead of letting the
        // name fall out of the row.
        if name < 80.0 {
            let scale = (free - 80.0).max(1.0) / (status + drive + size).max(1.0);
            status *= scale;
            drive *= scale;
            size *= scale;
            name = 80.0;
        }
        let size_left = right - size;
        let drive_right = size_left - ROW_COL_GAP;
        let drive_left = drive_right - drive;
        let status_right = drive_left - ROW_COL_GAP;
        let status_left = status_right - status;
        let name_right = (status_left - ROW_COL_GAP).max(rect.min.x + ROW_NAME_X + name);
        Self {
            name_right,
            status_left,
            status_right,
            drive_left,
            drive_right,
            size_right: right,
        }
    }
}

/// Track and thumb of the hand-painted cleanup scrollbar.
fn scrollbar_rects(
    pane: egui::Rect,
    content_h: f32,
    max_scroll: f32,
    scroll: f32,
) -> Option<(egui::Rect, egui::Rect)> {
    if max_scroll <= 0.0 {
        return None;
    }
    let track = egui::Rect::from_min_max(
        egui::pos2(pane.right() - 11.0, pane.top() + 3.0),
        egui::pos2(pane.right() - 3.0, pane.bottom() - 3.0),
    );
    let frac = (pane.height() / content_h).clamp(0.0, 1.0);
    let thumb_h = (track.height() * frac).max(28.0);
    let travel = (track.height() - thumb_h).max(1.0);
    let t = (scroll / max_scroll).clamp(0.0, 1.0);
    let thumb = egui::Rect::from_min_size(
        egui::pos2(track.left(), track.top() + travel * t),
        egui::vec2(track.width(), thumb_h),
    );
    Some((track, thumb))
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
    /// Offset from the top of the scrollbar thumb to the pointer while it is
    /// being dragged. `None` — the thumb is not captured.
    list_scroll_drag: Option<f32>,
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
    /// Is the program settings window (language and similar) open?
    settings_open: bool,
    /// Language picked in settings. Applied at the next start, not live.
    settings_language: String,
    /// Theme picked in settings. Applied at once, unlike the language.
    settings_theme: crate::theme::ThemeChoice,
    /// Result of the last settings change, shown under the picker.
    settings_note: Option<String>,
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
    /// Failed deletes of the last cleanup, waiting for the user's decision.
    reboot_offer: Option<RebootOffer>,
    /// Rule names of the failures seen during the current clean run. The
    /// end-of-run dialogs use them to show which list items failed.
    failure_rules: Vec<(String, FailureKind)>,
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

/// Failed deletes of one cleanup rule, grouped for the end-of-run dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
struct RuleFailures {
    name: String,
    denied: usize,
    busy: usize,
    other: usize,
}

impl RuleFailures {
    fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            denied: 0,
            busy: 0,
            other: 0,
        }
    }

    fn total(&self) -> usize {
        self.denied + self.busy + self.other
    }

    /// One readable line: which list item failed and for which reasons.
    fn summary(&self) -> String {
        let mut reasons = Vec::new();
        if self.denied > 0 {
            reasons.push(dism_rules::tf!("нет прав {0}", format!("{:}", self.denied)));
        }
        if self.busy > 0 {
            reasons.push(dism_rules::tf!("занято программами {0}", format!("{:}", self.busy)));
        }
        if self.other > 0 {
            reasons.push(dism_rules::tf!("прочее {0}", format!("{:}", self.other)));
        }
        if reasons.is_empty() {
            format!("{} — {}", self.name, self.total())
        } else {
            format!("{} — {} ({})", self.name, self.total(), reasons.join(", "))
        }
    }
}

/// Group failures by the cleanup rule that produced them.
///
/// The engine reports failures per rule, so the UI can say *which* list item
/// left files behind instead of only a machine-wide total. Sorted by count.
fn failure_summaries(entries: &[(String, FailureKind)]) -> Vec<RuleFailures> {
    let mut grouped: std::collections::BTreeMap<String, RuleFailures> =
        std::collections::BTreeMap::new();
    for (name, kind) in entries {
        let rule = grouped
            .entry(name.clone())
            .or_insert_with(|| RuleFailures::new(name.clone()));
        match kind {
            FailureKind::Denied => rule.denied += 1,
            FailureKind::Busy => rule.busy += 1,
            FailureKind::Other => rule.other += 1,
            // Already gone is not a failure the user has to deal with.
            FailureKind::Vanished => {}
        }
    }
    let mut out: Vec<RuleFailures> = grouped.into_values().collect();
    out.sort_by(|a, b| b.total().cmp(&a.total()).then_with(|| a.name.cmp(&b.name)));
    out
}

/// Files a finished cleanup could not remove, offered for deletion at reboot.
///
/// The run itself never changes permissions or queues anything on its own: the
/// user sees this dialog after the first attempt and decides. "Delete at reboot"
/// is the deferred policy the engine otherwise keeps switched off.
#[derive(Clone)]
struct RebootOffer {
    paths: Vec<std::path::PathBuf>,
    denied: usize,
    busy: usize,
    other: usize,
    /// Failures grouped by the cleanup rule, largest first.
    by_rule: Vec<RuleFailures>,
}
fn cyrillic_tip() -> &'static str {
    dism_rules::tr!("Совместимо с правилами Dism++ (Data.xml, MIT).")
}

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
    dism_rules::tf!("Windows {0}.{1} (сборка {2}), {3}", format!("{:}", major), format!("{:}", minor), format!("{:}", build), format!("{:}", arch))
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
        // One readable text size everywhere and the same palette for both
        // themes. The theme itself comes from the saved settings and can be
        // switched by hand; following Windows is only the default.
        let theme_choice = crate::theme::ThemeChoice::from_code(&crate::settings::theme());
        crate::theme::apply(&cc.egui_ctx, theme_choice);
        let dbg = std::env::var_os("DISM_CLEANER_DEBUG_UI").is_some();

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
        logging::info(dism_rules::tf!("правил загружено: {0} (источник: {1}), прав администратора: {2}", format!("{:}", rules.cleanup.len()), format!("{:}", source), format!("{:}", elevated)));

        let mut app = App {
            rules,
            probe,
            worker,
            rows,
            expert: false,
            tab: Tab::Cleanup,
            progress: (0, 1, String::new()),
            running: None,
            log: vec![dism_rules::tf!("Правила: {0} правил из {1}", format!("{:}", rule_count), format!("{:}", source))],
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
            list_scroll_drag: None,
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
            reboot_offer: None,
            failure_rules: Vec::new(),
            preset_picker: false,
        profile_picker: false,
            settings_open: false,
            settings_language: dism_rules::i18n::current_code().to_string(),
            settings_theme: theme_choice,
            settings_note: None,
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
        by_rule: &[RuleFailures],
    ) -> Popup {
        let mut popup = Popup::new(
            if mode == Mode::Clean { dism_rules::tr!("Итог очистки") } else { dism_rules::tr!("Итог оценки") },
            if mode == Mode::Clean {
                dism_rules::tf!("Освобождено {0}", format!("{:}", human_bytes(bytes)))
            } else {
                dism_rules::tf!("Можно освободить {0}", format!("{:}", human_bytes(bytes)))
            },
        );
        popup.ok = errors == 0;
        popup.row(dism_rules::tr!("Файлов"), files.to_string());
        if errors > 0 {
            let (denied, busy, other): (u64, u64, u64) = if by_rule.is_empty() {
                (
                    self.rows.iter().map(|r| r.fail_denied).sum(),
                    self.rows.iter().map(|r| r.fail_busy).sum(),
                    self.rows.iter().map(|r| r.fail_other).sum(),
                )
            } else {
                (
                    by_rule.iter().map(|r| r.denied as u64).sum(),
                    by_rule.iter().map(|r| r.busy as u64).sum(),
                    by_rule.iter().map(|r| r.other as u64).sum(),
                )
            };
            let mut reasons = Vec::new();
            if denied > 0 {
                reasons.push(dism_rules::tf!("нет прав {0}", format!("{:}", denied)));
            }
            if busy > 0 {
                reasons.push(dism_rules::tf!("занято программами {0}", format!("{:}", busy)));
            }
            if other > 0 {
                reasons.push(dism_rules::tf!("прочее {0}", format!("{:}", other)));
            }
            let text = if reasons.is_empty() {
                errors.to_string()
            } else {
                format!("{errors} ({})", reasons.join(", "))
            };
            popup.row(dism_rules::tr!("Ошибок"), text);
            if !by_rule.is_empty() {
                popup.line(dism_rules::tr!("Не удалось удалить из пунктов:").to_string());
                for rule in by_rule.iter().take(8) {
                    popup.line(format!("  {}", rule.summary()));
                }
                if by_rule.len() > 8 {
                    popup.line(format!(
                        "  {}",
                        dism_rules::tf!("и ещё {0} пунктов", format!("{:}", by_rule.len() - 8))
                    ));
                }
            }
        }
        if deferred > 0 {
            popup.row(
                dism_rules::tr!("Отложено"),
                dism_rules::tf!("{0} — удалится при перезагрузке", format!("{:}", deferred)),
            );
        }
        let per_disk = dism_rules::drives_text(drives);
        if !per_disk.is_empty() {
            popup.row(dism_rules::tr!("По дискам"), per_disk);
        }
        if let Some(started) = self.run_started {
            let secs = started.elapsed().as_secs();
            popup.row(
                dism_rules::tr!("Заняло"),
                if secs >= 60 {
                    dism_rules::tf!("{0} мин {1} с", format!("{:}", secs / 60), format!("{:}", secs % 60))
                } else {
                    dism_rules::tf!("{0} с", format!("{:}", secs))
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
            popup.lines.push(dism_rules::tr!("Больше всего дали:").to_string());
            for (name, size) in heavy.into_iter().take(5) {
                popup.lines.push(format!("  {name} — {}", human_bytes(size)));
            }
        }
        popup.copy = popup_plain(&popup.headline, &popup.rows, &popup.lines);
        popup
    }

    /// The window itself: headline, numbers, heavy rules, copy/close.
    ///
    /// A modal, not a plain window: a result shown after a run must not let a
    /// click on «Закрыть» also reach the list row at the same screen position.
    fn result_window(&mut self, ctx: &egui::Context) {
        let Some(popup) = self.popup.clone() else {
            return;
        };
        let mut close = false;
        let response = egui::Modal::new(egui::Id::new("operation-result")).show(ctx, |ui| {
                let p = crate::theme::current();
                ui.set_max_width(680.0);
                ui.label(RichText::new(&popup.title).small().color(p.muted));
                ui.label(
                    RichText::new(&popup.headline)
                        .heading()
                        .color(if popup.ok { p.ok } else { p.warn }),
                );
                ui.add_space(4.0);
                egui::Grid::new("popup-rows")
                    .num_columns(2)
                    .spacing([18.0, 4.0])
                    .show(ui, |ui| {
                        for (label, value) in &popup.rows {
                            ui.label(RichText::new(label).color(crate::theme::muted()));
                            ui.label(RichText::new(value).monospace());
                            ui.end_row();
                        }
                    });
                if !popup.lines.is_empty() {
                    ui.add_space(6.0);
                    // Long text results (updates, programs, components) must
                    // scroll instead of growing off the screen.
                    egui::ScrollArea::vertical()
                        .id_salt("popup-lines")
                        .max_height(320.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            for line in &popup.lines {
                                ui.label(RichText::new(line).small());
                            }
                        });
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button(dism_rules::tr!("Копировать")).clicked() {
                        ui.ctx().copy_text(popup.copy.clone());
                    }
                    if ui.button(RichText::new(dism_rules::tr!("Закрыть")).strong()).clicked() {
                        close = true;
                    }
                });
        });
        if close || response.should_close() {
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
                self.log_line(dism_rules::tr!("Окно закрыто клавишей Escape").to_string());
            }
            return;
        }
        if self.foreground_window_open() {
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
                    if let Some(now) = self.toggle_row(rule) {
                        self.log_line(dism_rules::tf!("Галочка «{0}»: {1}", format!("{:}", self.rules.cleanup[rule].name), format!("{:}", if now { dism_rules::tr!("включена") } else { dism_rules::tr!("снята") })));
                    }
                }
            }
        }
    }

    /// Toggle the check mark of the row that shows rule `idx` and return its new
    /// state; `None` when the row is not in the list.
    fn toggle_row(&mut self, idx: usize) -> Option<bool> {
        let row = self.rows.iter_mut().find(|r| r.idx == idx)?;
        row.checked = !row.checked;
        Some(row.checked)
    }

    fn handle_events(&mut self, ctx: &egui::Context) {
        while let Some(ev) = self.worker.try_recv() {
            match ev {
                Event::Started { mode, total_work } => {
                    self.running = Some(mode);
                    self.last_result = None;
                    self.run_started = Some(std::time::Instant::now());
                    self.progress = (0, total_work, String::new());
                    self.failure_rules.clear();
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
                    // Keep the rule name with every kept failure: at the end
                    // the user must see which cleanup item left files behind.
                    if mode == Mode::Clean && !result.failures.is_empty() {
                        let name = self.rules.cleanup[index].name.clone();
                        for failure in &result.failures {
                            if failure.kind != FailureKind::Vanished {
                                self.failure_rules.push((name.clone(), failure.kind));
                            }
                        }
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
                        let mut line = dism_rules::tf!("{0}: {1} в {2} файлах", format!("{:}", name), format!("{:}", human_bytes(result.bytes)), format!("{:}", result.files));
                        if result.errors > 0 {
                            line.push_str(&dism_rules::tf!(", ошибок: {0}", format!("{:}", result.errors)));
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
                    failures,
                    cancelled,
                } => {
                    self.running = None;
                    let verb = match mode {
                        Mode::Scan => dism_rules::tr!("Просканировано"),
                        Mode::Clean => dism_rules::tr!("Освобождено"),
                    };
                    let mut line = dism_rules::tf!("{0}: {1} в {2} файлах", format!("{:}", verb), format!("{:}", human_bytes(bytes)), format!("{:}", files));
                    if errors > 0 {
                        line.push_str(&dism_rules::tf!(", ошибок: {0}", format!("{:}", errors)));
                    }
                    if cancelled {
                        line.push_str(dism_rules::tr!(" (отменено)"));
                    }
                    self.log_line(line);
                    // The totals are only useful with the "where": one run can
                    // free space on several volumes at once.
                    let per_disk = dism_rules::drives_text(&drives);
                    if !per_disk.is_empty() {
                        let prefix = if mode == Mode::Clean {
                            dism_rules::tr!("освобождено по дискам")
                        } else {
                            dism_rules::tr!("объём по дискам")
                        };
                        self.log_line(format!("{prefix}: {per_disk}"));
                        self.last_result = Some(match mode {
                            Mode::Scan => dism_rules::tf!("оценка: {0}", format!("{:}", per_disk)),
                            Mode::Clean => dism_rules::tf!("очищено: {0}", format!("{:}", per_disk)),
                        });
                    }
                    let by_rule = failure_summaries(&self.failure_rules);
                    self.popup = Some(self.build_run_popup(
                        mode, bytes, files, errors, deferred, &drives, &by_rule,
                    ));
                    self.last_popup = self.popup.clone();
                    // Only a real cleanup can offer this; an estimate removes nothing.
                    if mode == Mode::Clean && !cancelled && self.may_change() {
                        let paths: Vec<std::path::PathBuf> = failures
                            .iter()
                            .filter(|f| f.kind != FailureKind::Vanished)
                            .map(|f| f.path.clone())
                            .collect();
                        if !paths.is_empty() {
                            let denied = by_rule.iter().map(|r| r.denied).sum();
                            let busy = by_rule.iter().map(|r| r.busy).sum();
                            let other = by_rule.iter().map(|r| r.other).sum();
                            self.reboot_offer = Some(RebootOffer {
                                paths,
                                denied,
                                busy,
                                other,
                                by_rule,
                            });
                        }
                    }
                    self.failure_rules.clear();

                }
                Event::Failed(e) => {
                    self.running = None;
                    self.log_line(dism_rules::tf!("ОШИБКА: {0}", format!("{:}", e)));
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
            return Some(dism_rules::tr!("идёт очистка"));
        }
        if self.apps.is_busy() {
            return Some(dism_rules::tr!("идёт удаление программ"));
        }
        if self.features.is_busy() {
            return Some(dism_rules::tr!("идёт работа с компонентами"));
        }
        if self.appx.is_busy() {
            return Some(dism_rules::tr!("идёт работа с приложениями Appx"));
        }
        if self.updates.is_busy() {
            return Some(dism_rules::tr!("идёт работа с обновлениями"));
        }
        None
    }

    /// May this copy change the machine at all?
    ///
    /// Delegates to the one rule in [`crate::trust::may_change`]: the loaded rules
    /// must be trusted, and the program must be installed into a folder an
    /// ordinary user cannot replace.
    pub fn may_change(&self) -> bool {
        crate::trust::may_change(self.trust, self.place)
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

    /// Is any window of the program drawn above the list right now?
    ///
    /// The cleanup list resolves clicks by hand from raw pointer input, so it
    /// cannot rely on egui's layer routing: without this check a click on a
    /// button of a window would also hit the row underneath it.
    fn foreground_window_open(&self) -> bool {
        self.confirm.is_some()
            || self.preset_plan.is_some()
            || self.preset_save_name.is_some()
            || self.preset_picker
            || self.profile_picker
            || self.legacy_root.is_some()
            || self.settings_open
            || self.reboot_offer.is_some()
            || self.popup.is_some()
            || self.support_open
            || self.clean_gate.active()
            || self.preset_gate.active()
            || self.features.window_open()
            || self.appx.window_open()
            || self.updates.window_open()
            || self.apps.window_open()
            || self.tweaks.window_open()
            || self.services.window_open()
            || self.autostart.window_open()
    }

    /// Freeze the current ticks and sizes into a confirmation record.
    fn freeze_confirmation(&self, mode: Mode) -> Confirmed {
        Confirmed {
            mode,
            rules: self.checked_indices(),
            bytes: self.selected_bytes(),
            per_disk: dism_rules::drives_text(&self.selected_drives()),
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
            self.log_line(dism_rules::tf!("Нельзя начать: {0}. Дождитесь окончания операции.", format!("{:}", what)));
            return;
        }
        // A new run replaces the previous summary window.
        self.popup = None;
        if indices.is_empty() {
            self.log_line(dism_rules::tr!("Ничего не выбрано"));
            return;
        }
        let cmd = match mode {
            Mode::Scan => Command::Scan(indices),
            Mode::Clean => Command::Clean(indices),
        };
        self.worker.send(cmd);
        self.running = Some(mode);
        self.log_line(match mode {
            Mode::Scan => dism_rules::tr!("Запущена оценка объёма").to_string(),
            Mode::Clean => dism_rules::tr!("Запущена очистка").to_string(),
        });
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading("Dism+++");
            ui.separator();
            ui.selectable_value(&mut self.tab, Tab::Cleanup, dism_rules::tr!("Очистка"));
            ui.selectable_value(&mut self.tab, Tab::Tweaks, dism_rules::tr!("Настройки"));
            ui.selectable_value(&mut self.tab, Tab::Services, dism_rules::tr!("Запуск"));
            ui.selectable_value(&mut self.tab, Tab::Optimize, dism_rules::tr!("Оптимизация"));
            ui.selectable_value(&mut self.tab, Tab::Appx, "Appx");
            ui.selectable_value(&mut self.tab, Tab::Updates, dism_rules::tr!("Обновления"));
            ui.selectable_value(&mut self.tab, Tab::Features, dism_rules::tr!("Компоненты"));
            ui.selectable_value(&mut self.tab, Tab::Apps, dism_rules::tr!("Программы"));
            ui.selectable_value(&mut self.tab, Tab::System, dism_rules::tr!("Сведения"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.checkbox(&mut self.expert, dism_rules::tr!("Эксперт"));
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
                    .button("⚙")
                    .on_hover_text(dism_rules::tr!(
                        "Настройки программы: язык интерфейса и другие параметры."
                    ))
                    .clicked()
                {
                    self.settings_open = true;
                }
                if ui
                    .button(dism_rules::tr!("Поддержать ♥"))
                    .on_hover_text(
                        dism_rules::tr!("Страница добровольной поддержки проекта. Ничего не меняет и не требуется для работы."),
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
                                RichText::new(dism_rules::tr!("Нет прав администратора")).color(crate::theme::current().danger),
                            )
                            .on_hover_text(
                                dism_rules::tr!("Часть файлов будет недоступна. Нажмите, чтобы перезапустить с правами."),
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
                            RichText::new(dism_rules::tr!("Только просмотр · почему?"))
                                .color(crate::theme::current().danger),
                        )
                        .on_hover_text(
                            dism_rules::tr!("Программа запущена не из установки, поэтому менять систему не может. Нажмите, чтобы узнать, что сделать."),
                        )
                        .clicked()
                    {
                        let text = dism_rules::tf!("{0}\n\nСейчас программа запущена из папки:\n{1}", format!("{:}", self.place.detail()), format!("{:}", std::env::current_exe()
                                .ok()
                                .and_then(|p| p.parent().map(|d| d.display().to_string()))
                                .unwrap_or_default()));
                        self.show_text_result(dism_rules::tr!("Только просмотр"), text);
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
        dism_rules::tf!("очистка: изменено {0}, не найдено {1} ({2})", format!("{:}", changed), format!("{:}", missed), format!("{:}", section.mode.title()))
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
        let title = dism_rules::tf!("весь ПК {0}", format!("{:}", stamp));
        match crate::presets::save(&title, &preset) {
            Ok(path) => self.log_line(dism_rules::tf!("набор для всего ПК сохранён: {0} ({1} вкладок)", format!("{:}", path.display()), format!("{:}", preset.sections.len()))),
            Err(e) => self.log_line(dism_rules::tf!("набор не сохранён: {0}", format!("{:}", e))),
        }
    }

    /// Apply a preset file to every tab it mentions.
    fn load_global_preset(&mut self, path: &std::path::Path) {
        use crate::presets::Tab;
        let preset = match crate::presets::load_preset(path) {
            Ok(preset) => preset,
            Err(e) => {
                self.log_line(dism_rules::tf!("не удалось прочитать {0}: {1}", format!("{:}", path.display()), format!("{:}", e)));
                return;
            }
        };
        let mut messages: Vec<String> = Vec::new();
        if !preset.unknown_sections.is_empty() {
            let list = preset.unknown_sections.join(", ");
            messages.push(dism_rules::tf!("непонятные разделы пропущены: {0}", format!("{:}", list)));
            self.log_line(dism_rules::tf!("набор «{0}»: разделы не распознаны — {1}", format!("{:}", crate::presets::title_of(path)), format!("{:}", list)));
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
            messages.push(dism_rules::tf!("оптимизация: настроек {0}, не найдено {1}", format!("{:}", hit), format!("{:}", unknown.len())));
        }
        if let Some(section) = preset.section(Tab::Tweaks) {
            messages.push(self.tweaks.apply_section(section));
        }
        let summary = dism_rules::tf!("набор «{0}»: {1}", format!("{:}", crate::presets::title_of(path)), format!("{:}", messages.join("; ")));
        self.last_result = Some(summary.clone());
        self.log_line(summary);
    }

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
        let mut chosen: Option<std::path::PathBuf> = None;
        let response = egui::Modal::new(egui::Id::new("profile-picker")).show(ctx, |ui| {
                ui.set_max_width(560.0);
                ui.label(RichText::new(dism_rules::tr!("Импорт профиля Win-10-Tweaker")).strong());
                ui.label(
                    RichText::new(
                        dism_rules::tr!("Профиль — это файл .json со списком идентификаторов настроек. Знакомые станут набором, незнакомые попадут в отчёт и не будут угаданы."),
                    )
                    .small()
                    .color(crate::theme::muted()),
                );
                ui.add_space(6.0);
                if files.is_empty() {
                    ui.label(dism_rules::tr!("Файлов профиля .json не найдено."));
                    ui.label(
                        RichText::new(dism_rules::tf!("Папка наборов: {0}", format!("{:}", crate::presets::dir().display())))
                        .small()
                        .color(crate::theme::muted()),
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
                if ui.button(dism_rules::tr!("Отмена")).clicked() {
                    self.profile_picker = false;
                }
        });
        if let Some(path) = chosen {
            self.profile_picker = false;
            self.import_profile(&path);
        }
        if response.should_close() {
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
                    dism_rules::tr!("Профиль не прочитан"),
                    format!("{}: {error}", path.display()),
                );
                return;
            }
        };
        let profile = match crate::tweaker_profile::parse_profile(&text) {
            Ok(profile) => profile,
            Err(error) => {
                self.show_text_result(
                    dism_rules::tr!("Профиль не прочитан"),
                    format!("{}: {error}", path.display()),
                );
                return;
            }
        };
        let import = crate::tweaker_profile::prepare(&profile.ids, &dism_rules::tweaks::catalog());
        let mut lines: Vec<String> = vec![import.summary()];
        if !import.unknown.is_empty() {
            lines.push(dism_rules::tf!("Не перенесены (этой версии не знакомы): {0}", format!("{:}", import.unknown.join(", "))));
        }
        if import.is_empty() {
            lines.push(dism_rules::tr!("Ни одна настройка этого профиля ещё не перенесена в программу.").to_string());
        } else {
            let title = dism_rules::tf!("импорт {0}", format!("{:}", crate::presets::title_of(path)));
            match crate::presets::save(&title, &import.preset) {
                Ok(saved) => {
                    lines.push(dism_rules::tf!("Набор сохранён: {0}", format!("{:}", saved.display())));
                    if let Some(section) = import.preset.section(crate::presets::Tab::Tweaks) {
                        lines.push(self.tweaks.apply_section(section));
                    }
                    self.tab = Tab::Tweaks;
                }
                Err(error) => lines.push(dism_rules::tf!("Набор не сохранён: {0}", format!("{:}", error))),
            }
        }
        self.log_line(dism_rules::tf!("импорт профиля {0}: {1}", format!("{:}", path.display()), format!("{:}", import.summary())));
        self.show_text_result(dism_rules::tr!("Импорт профиля Win-10-Tweaker"), lines.join("\n"));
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
        let mut transfer = false;
        let mut remove = false;
        let mut dismiss = false;
        let response = egui::Modal::new(egui::Id::new("legacy-copy")).show(ctx, |ui| {
                ui.set_max_width(560.0);
                ui.label(RichText::new(dism_rules::tr!("Старая копия в профиле")).strong());
                ui.label(
                    RichText::new(
                        dism_rules::tr!("В профиле осталась старая копия программы, установленная прежним запускателем. Из неё нельзя менять систему, и она больше не нужна."),
                    )
                    .small()
                    .color(crate::theme::muted()),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(dism_rules::tf!("папка: {0}", format!("{:}", legacy.display())))
                        .small()
                        .monospace()
                        .color(crate::theme::muted()),
                );
                ui.add_space(4.0);
                ui.label(RichText::new(plan.summary()));
                if !plan.existing.is_empty() {
                    ui.label(
                        RichText::new(dism_rules::tf!("уже есть и не перезаписывается: {0}", format!("{:}", plan.existing.join(", "))))
                        .small()
                        .color(crate::theme::muted()),
                    );
                }
                if !plan.ignored.is_empty() {
                    ui.label(
                        RichText::new(dism_rules::tf!("не наборы, не переносятся: {0}", format!("{:}", plan.ignored.join(", "))))
                        .small()
                        .color(crate::theme::muted()),
                    );
                }
                ui.add_space(6.0);
                ui.label(
                    RichText::new(
                        dism_rules::tr!("Файлы из старой папки не запускаются. Наборы копируются, старые остаются на месте; удаление — отдельный шаг и только после переноса."),
                    )
                    .small()
                    .color(crate::theme::muted()),
                );
                if !self.legacy_status.is_empty() {
                    ui.add_space(4.0);
                    ui.label(RichText::new(&self.legacy_status).small().color(crate::theme::muted()));
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !plan.copies.is_empty(),
                            egui::Button::new(dism_rules::tf!("Перенести наборы ({0})", format!("{:}", plan.copies.len()))),
                        )
                        .clicked()
                    {
                        transfer = true;
                    }
                    if ui.button(dism_rules::tr!("Удалить старую копию")).clicked() {
                        remove = true;
                    }
                    if ui.button(dism_rules::tr!("Оставить как есть")).clicked() {
                        dismiss = true;
                    }
                });
        });
        if transfer {
            match crate::migration::apply(&plan) {
                Ok(copied) => {
                    self.legacy_status =
                        dism_rules::tf!("перенесено наборов: {0}; старые файлы не тронуты", format!("{:}", copied));
                    self.log_line(dism_rules::tf!("старая копия в профиле: перенесено наборов {0} из {1}", format!("{:}", copied), format!("{:}", legacy.display())));
                }
                Err(error) => {
                    self.legacy_status = dism_rules::tf!("перенос не удался: {0}", format!("{:}", error));
                    self.log_line(dism_rules::tf!("старая копия: {0}", format!("{:}", error)));
                }
            }
        }
        if remove {
            match crate::migration::remove_legacy(&legacy, &data) {
                crate::migration::RemoveResult::Removed => {
                    self.log_line(dism_rules::tf!("старая копия в профиле удалена: {0}", format!("{:}", legacy.display())));
                    self.legacy_status = dism_rules::tr!("старая копия удалена").to_string();
                    self.legacy_root = None;
                }
                crate::migration::RemoveResult::NotALegacyCopy => {
                    self.legacy_status =
                        dism_rules::tr!("это не папка старой копии — ничего не удалено").to_string();
                }
                crate::migration::RemoveResult::Failed(reason) => {
                    self.legacy_status = reason;
                }
            }
        }
        if dismiss || response.should_close() {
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
        let mut chosen: Option<std::path::PathBuf> = None;
        let response = egui::Modal::new(egui::Id::new("preset-picker")).show(ctx, |ui| {
                ui.set_max_width(520.0);
                ui.label(RichText::new(dism_rules::tr!("Выполнить пресет ПК")).strong());
                ui.label(
                    RichText::new(
                        dism_rules::tr!("Сначала будет показано, что именно изменится. Ничего не запускается без подтверждения."),
                    )
                    .small()
                    .color(crate::theme::muted()),
                );
                ui.add_space(6.0);
                if files.is_empty() {
                    ui.label(dism_rules::tr!("Наборов для всего ПК пока нет. Сначала сохраните весь ПК."));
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
                if ui.button(dism_rules::tr!("Отмена")).clicked() {
                    self.preset_picker = false;
                }
        });
        if let Some(path) = chosen {
            self.preset_picker = false;
            self.plan_preset(&path);
        }
        if response.should_close() {
            self.preset_picker = false;
        }
    }

    /// «Выполнить пресет ПК…»: build the plan for a whole-machine preset and show it
    /// for confirmation.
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
                self.log_line(dism_rules::tf!("не удалось прочитать {0}: {1}", format!("{:}", path.display()), format!("{:}", error)));
                return;
            }
        };
        let plan = crate::run_plan::build(
            &preset,
            self.rules.as_ref(),
            self.probe.as_ref(),
            &dism_rules::tf!("набор «{0}»", format!("{:}", crate::presets::title_of(path))),
        );
        self.log_line(dism_rules::tf!("{0}: шагов {1}, вне запуска {2}", format!("{:}", plan.source), format!("{:}", plan.steps.len()), format!("{:}", plan.skipped.len())));
        if plan.is_empty() {
            self.show_text_result(dism_rules::tr!("Набор: запускать нечего"), plan.preview(20));
            return;
        }
        self.preset_plan = Some(plan);
    }

    fn cleanup_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.horizontal(|ui| {
            let busy = self.busy_with(None).is_some();
            if ui
                .add_enabled(!busy, egui::Button::new(dism_rules::tr!("Сканировать")))
                .on_hover_text(dism_rules::tr!("Оценить объём, ничего не удаляя"))
                .clicked()
            {
                self.start(Mode::Scan);
            }
            if ui
                .add_enabled(
                    !busy && self.may_change(),
                    egui::Button::new(RichText::new(dism_rules::tr!("Очистить")).strong()),
                )
                .on_hover_text(if self.may_change() {
                    dism_rules::tr!("Удалить выбранное без возможности восстановления")
                } else {
                    dism_rules::tr!("Недоступно: программа не может менять систему (см. предупреждение сверху)")
                })
                .clicked()
            {
                let frozen = self.freeze_confirmation(Mode::Clean);
                if frozen.is_empty() {
                    self.log_line(dism_rules::tr!("Ничего не отмечено — очищать нечего").to_string());
                } else {
                    self.confirm = Some(frozen);
                }
            }
            if ui.add_enabled(busy, egui::Button::new(dism_rules::tr!("Отмена"))).clicked() {
                self.worker.cancel();
                self.log_line(dism_rules::tr!("Запрошена отмена"));
            }

            ui.separator();
            if ui
                .button(dism_rules::tr!("Отметить всё"))
                .on_hover_text(dism_rules::tr!("Отметить все правила, которые умеет чистить эта версия"))
                .clicked()
            {
                for r in &mut self.rows {
                    r.checked = self.rules.cleanup[r.idx].is_supported();
                }
            }
            if ui.button(dism_rules::tr!("Снять всё")).clicked() {
                for r in &mut self.rows {
                    r.checked = false;
                }
            }
            if ui
                .button(dism_rules::tr!("По умолчанию"))
                .on_hover_text(dism_rules::tr!("Отметить правила уровня «рекомендуется удалить»"))
                .clicked()
            {
                for r in &mut self.rows {
                    let item = &self.rules.cleanup[r.idx];
                    r.checked = item.level == 3 && item.is_supported();
                }
            }
            ui.separator();
            let menu = ui
                .menu_button(dism_rules::tr!("Пресеты"), |ui| self.presets_menu_ui(ui))
                .response;
            menu.on_hover_text(dism_rules::tr!("Сохранить или загрузить набор галочек"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.checkbox(&mut self.show_log, dism_rules::tr!("Журнал"));
                ui.separator();
                if ui
                    .add_enabled(!busy && self.last_popup.is_some(), egui::Button::new(dism_rules::tr!("Итог")))
                    .on_hover_text(dism_rules::tr!("Показать окно с итогом последнего сканирования или очистки"))
                    .clicked()
                {
                    self.popup = self.last_popup.clone();
                }
            });
        });

        // The summary carries a drive list that easily gets wider than the
        // window, so it lives on its own line and wraps instead of pushing the
        // right-hand buttons out of the toolbar.
        let selected = self.rows.iter().filter(|r| r.checked).count();
        let total = self.selected_bytes();
        let per_disk = dism_rules::drives_text(&self.selected_drives());
        let mut summary = dism_rules::tf!("выбрано {0}, оценка {1}", format!("{:}", selected), format!("{:}", if total > 0 {
                human_bytes(total)
            } else {
                "—".to_string()
            }));
        if total > 0 && !per_disk.is_empty() {
            summary.push_str(&format!(" ({per_disk})"));
        }
        ui.horizontal_wrapped(|ui| {
            ui.add(egui::Label::new(summary).wrap());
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
            let per_disk = dism_rules::drives_text(&self.selected_drives());
            let text = if bytes > 0 {
                if per_disk.is_empty() {
                    dism_rules::tf!("готово к очистке: {0}", format!("{:}", human_bytes(bytes)))
                } else {
                    dism_rules::tf!("готово к очистке: {0} · {1}", format!("{:}", human_bytes(bytes)), format!("{:}", per_disk))
                }
            } else {
                dism_rules::tr!("нажмите «Сканировать», чтобы увидеть объём").to_string()
            };
            ui.add(egui::ProgressBar::new(0.0).text(text).animate(false));
        }

        ui.separator();

        let mut clicked_scan = false;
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
                                        egui::Button::new(dism_rules::tr!("Оценить это правило")),
                                    )
                                    .on_hover_text(if can_estimate {
                                        dism_rules::tr!("Оценить объём только этого правила")
                                    } else {
                                        dism_rules::tr!("Недоступно, пока идёт другая операция")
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
                                ui.label(RichText::new(dism_rules::tr!("Выберите правило слева, чтобы увидеть подробности")).color(crate::theme::muted()));
                                ui.add_space(8.0);
                                ui.label(RichText::new(cyrillic_tip()).small().color(crate::theme::muted()));
                            }
                        });
                },
            );
        });

        if clicked_scan {
            self.start(Mode::Scan);
        }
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
        // A window above the list swallows the pointer: the hand-driven
        // scrollbar and wheel must not react through it either.
        let blocked = self.foreground_window_open() || self.popup_open;
        let pointer = if blocked {
            None
        } else {
            self.pointer_client(ctx).or(hover_pos)
        };
        let (pressed, down) = ctx.input(|i| {
            (
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
            )
        });
        if !blocked && hover_pos.is_some_and(|p| pane.contains(p)) {
            let delta = ctx.input(|i| i.raw_scroll_delta.y);
            if delta != 0.0 {
                self.list_scroll -= delta;
            }
        }
        // The list is hand-painted, so its scrollbar has to be hand-driven too:
        // drag the thumb, click the free track to page up/down, and keep the
        // thumb captured while the pointer moves outside the list.
        if blocked {
            self.list_scroll_drag = None;
        } else if let Some((track, thumb)) = scrollbar_rects(pane, content_h, max_scroll, self.list_scroll) {
            if let Some(p) = pointer {
                let thumb_hit = thumb.expand2(egui::vec2(8.0, 0.0));
                if thumb_hit.contains(p) || track.contains(p) {
                    ctx.set_cursor_icon(egui::CursorIcon::ResizeVertical);
                }
                if pressed {
                    if thumb_hit.contains(p) {
                        self.list_scroll_drag = Some(p.y - thumb.top());
                    } else if track.contains(p) {
                        let page = pane.height() * 0.85;
                        self.list_scroll = if p.y < thumb.top() {
                            self.list_scroll - page
                        } else {
                            self.list_scroll + page
                        };
                    }
                }
                if down {
                    if let Some(grab) = self.list_scroll_drag {
                        let travel = (track.height() - thumb.height()).max(1.0);
                        let top = (p.y - grab).clamp(track.top(), track.top() + travel);
                        self.list_scroll = ((top - track.top()) / travel) * max_scroll;
                    }
                }
            }
            if !down {
                self.list_scroll_drag = None;
            }
        } else if !down {
            self.list_scroll_drag = None;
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

        if let Some((track, thumb)) = scrollbar_rects(pane, content_h, max_scroll, scroll) {
            list_ui
                .painter()
                .rect_filled(track, 3.0, visuals.widgets.noninteractive.bg_fill);
            let thumb_colour = if self.list_scroll_drag.is_some() {
                visuals.widgets.active.bg_fill
            } else if pointer.is_some_and(|p| thumb.expand2(egui::vec2(8.0, 0.0)).contains(p)) {
                visuals.widgets.hovered.bg_fill
            } else {
                visuals.widgets.active.bg_fill
            };
            list_ui.painter().rect_filled(thumb, 3.0, thumb_colour);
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
            if open { "v" } else { ">" },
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
        let p = crate::theme::of(visuals);
        let accent = p.accent_fill;
        let cb = egui::Rect::from_center_size(
            egui::pos2(rect.min.x + 16.0, cy),
            egui::vec2(15.0, 15.0),
        );
        let outline = if supported { p.border } else { p.disabled };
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

        let name_x = rect.min.x + ROW_NAME_X;
        let columns = RuleColumns::for_row(rect);
        let name_right = columns.name_right;
        let colour = if selected {
            p.selected_text
        } else {
            match level {
                0 => p.warn,
                3 => p.ok,
                _ => p.text,
            }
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
                egui::pos2(columns.status_left - 14.0, cy),
                egui::Align2::CENTER_CENTER,
                "⛔",
                font_small.clone(),
                p.faint,
            );
        }

        // Status column: colour carries the meaning, the hover hint spells it out.
        let status = state.label();
        if !status.is_empty() {
            painter.with_clip_rect(egui::Rect::from_min_max(
                egui::pos2(columns.status_left, rect.min.y),
                egui::pos2(columns.status_right, rect.max.y),
            ))
            .text(
                egui::pos2(columns.status_left, cy),
                egui::Align2::LEFT_CENTER,
                status,
                font_small.clone(),
                state.colour(visuals),
            );
            // Hovering the status cell explains it: the wording alone does not
            // tell "не применимо" from "пропущено".
            let over_status = ui
                .ctx()
                .input(|i| i.pointer.hover_pos())
                .is_some_and(|p| {
                    p.x >= columns.status_left
                        && p.x <= columns.status_right
                        && p.y >= rect.min.y
                        && p.y <= rect.max.y
                });
            if over_status {
                let mut text = format!("{status} — {}", state.hint());
                if state == RowState::Failed || state == RowState::Partial {
                    let mut reasons = Vec::new();
                    if fail_denied > 0 {
                        reasons.push(dism_rules::tf!("нет прав {0}", format!("{:}", fail_denied)));
                    }
                    if fail_busy > 0 {
                        reasons.push(dism_rules::tf!("занято программами {0}", format!("{:}", fail_busy)));
                    }
                    if fail_other > 0 {
                        reasons.push(dism_rules::tf!("прочее {0}", format!("{:}", fail_other)));
                    }
                    if !reasons.is_empty() {
                        text.push_str(&dism_rules::tf!("\n\nНе удалось: {0}", format!("{:}", reasons.join(", "))));
                    }
                    if fail_deferred > 0 {
                        text.push_str(&dism_rules::tf!("\n\nОтложено до перезагрузки: {0} — файл занят другой программой, Windows удалит его при следующем запуске.", format!("{:}", fail_deferred)));
                    }
                    if self.sandboxed {
                        text.push_str(
                            dism_rules::tr!("\n\nПрограмма запущена с ограниченными правами: Windows не даёт ей удалять системные файлы. Запустите «Запуск.cmd» рядом с программой: он поставит её в защищённую папку."),
                        );
                    }
                }
                if files > 0 {
                    text.push_str(&dism_rules::tf!("\n\nФайлов обработано: {0}", format!("{:}", files)));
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
                dism_rules::drive_label(drives[0].0)
            } else if drives.len() == 2 {
                format!("{}, {}", dism_rules::drive_label(drives[0].0), dism_rules::drive_label(drives[1].0))
            } else {
                dism_rules::tf!("{0} диска", format!("{:}", drives.len()))
            };
            painter.with_clip_rect(egui::Rect::from_min_max(
                egui::pos2(columns.drive_left, rect.min.y),
                egui::pos2(columns.drive_right, rect.max.y),
            ))
            .text(
                egui::pos2(columns.drive_left, cy),
                egui::Align2::LEFT_CENTER,
                tag,
                font_small.clone(),
                p.muted,
            );
        }

        if let Some(b) = size {
            if b > 0 {
                painter.text(
                    egui::pos2(columns.size_right, cy),
                    egui::Align2::RIGHT_CENTER,
                    human_bytes(b),
                    font_mono,
                    visuals.text_color(),
                );
            } else if files > 0 {
                // Objects were found, bytes are not reported: show the count
                // instead of an empty column.
                painter.text(
                    egui::pos2(columns.size_right, cy),
                    egui::Align2::RIGHT_CENTER,
                    dism_rules::tf!("{0} шт.", format!("{:}", files)),
                    font_small,
                    p.faint,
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
            ui.label(RichText::new(dism_rules::tf!("группа: {0}", format!("{:}", item.group))).small());
            ui.separator();
            let level_text = match item.level {
                0 => dism_rules::tr!("уровень 0 — есть риск"),
                1 => dism_rules::tr!("уровень 1 — лучше сохранить"),
                2 => dism_rules::tr!("уровень 2 — можно удалить"),
                _ => dism_rules::tr!("уровень 3 — рекомендуется удалить"),
            };
            let p = crate::theme::current();
            let c = if item.level == 0 { p.warn } else { p.faint };
            ui.label(RichText::new(level_text).small().color(c));
        });
        if let Some(d) = &item.description {
            ui.add_space(6.0);
            ui.label(d);
        }
        ui.add_space(6.0);
        if !item.is_supported() {
            let p = crate::theme::current();
            ui.label(
                RichText::new(dism_rules::tr!("Движок этого правила ещё не реализован (следующие этапы плана)."))
                    .color(p.warn),
            );
            for e in dism_rules::engines::missing_engines(item) {
                let st = dism_rules::engines::status(&e);
                ui.label(
                    RichText::new(dism_rules::tf!("требуется движок: {0} — {1}", format!("{:}", e), format!("{:}", st)))
                        .small()
                        .monospace(),
                );
            }
        }
        if let Some(scan) = item.scans.iter().find(|s| s.applicable.is_some()) {
            if let Some(w) = &scan.warning {
                let p = crate::theme::current();
                ui.add_space(6.0);
                ui.label(RichText::new(dism_rules::tr!("⚠ предупреждение")).color(p.danger).strong());
                ui.label(RichText::new(w).color(p.warn));
            }
            if self.expert {
                if let Some(c) = &scan.applicable {
                    ui.add_space(6.0);
                    ui.label(RichText::new(dism_rules::tr!("условие применимости:")).small().color(crate::theme::muted()));
                    ui.label(RichText::new(dism_rules::cond::describe(c)).monospace().small());
                }
            }
        }
        if self.expert {
            ui.add_space(6.0);
            ui.label(RichText::new(dism_rules::tf!("вариантов условий: {0}", format!("{:}", item.scans.len()))).small().color(crate::theme::muted()));
            ui.label(RichText::new(dism_rules::tf!("вес в прогрессе: {0}", format!("{:}", item.max_work()))).small().color(crate::theme::muted()));
        }
        // Where the bytes are: one rule can touch several drives at once (paths
        // like `%TEMP%` may point to another drive entirely), and a single total
        // hides that.
        if let Some(row) = self.rows.iter().find(|r| r.idx == idx) {
            if let Some(size) = row.size {
                if size > 0 && !row.drives.is_empty() {
                    ui.add_space(6.0);
                    ui.label(RichText::new(dism_rules::tr!("по дискам:")).small().color(crate::theme::muted()));
                    for (drive, bytes) in &row.drives {
                        ui.label(
                            RichText::new(format!(
                                "{} — {}",
                                dism_rules::drive_label(*drive),
                                human_bytes(*bytes)
                            ))
                            .small()
                            .monospace(),
                        );
                    }
                    if row.drives.len() > 1 {
                        ui.label(
                            RichText::new(dism_rules::tf!("итого: {0}", format!("{:}", human_bytes(size))))
                                .small()
                                .color(crate::theme::muted()),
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
            ui.label(RichText::new(dism_rules::tr!("где ищет:")).small().color(crate::theme::muted()));
            for root in roots {
                ui.label(RichText::new(root).small().monospace());
            }
        }
    }

    /// Menu with saved selections: save the current one, load an existing file.
    fn presets_menu_ui(&mut self, ui: &mut egui::Ui) {
        // Always re-read the folder, so files copied in by hand show up at once.
        self.preset_files = crate::presets::list_for(crate::presets::Tab::Cleanup);
        if ui.button(dism_rules::tr!("Сохранить текущий набор…")).clicked() {
            self.preset_save_name = Some(crate::presets::now_text().replace([':', ' '], "-"));
            ui.close_menu();
        }
        ui.separator();
        if self.preset_files.is_empty() {
            ui.label(RichText::new(dism_rules::tr!("сохранённых наборов пока нет")).small().color(crate::theme::muted()));
        } else {
            ui.label(RichText::new(dism_rules::tr!("загрузить набор")).small().color(crate::theme::muted()));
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
        if ui.button(dism_rules::tr!("Открыть папку с наборами")).clicked() {
            let dir = crate::presets::dir();
            let _ = std::process::Command::new("explorer").arg(&dir).spawn();
        }
        if let Some(msg) = &self.preset_msg {
            ui.separator();
            ui.label(RichText::new(msg).small().color(crate::theme::muted()));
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
            let msg = dism_rules::tr!("нечего сохранять: ни одно правило не отмечено").to_string();
            self.log_line(msg.clone());
            self.preset_msg = Some(msg);
            return;
        }
        let preset = crate::presets::Preset::single(section);
        match crate::presets::save(title, &preset) {
            Ok(path) => {
                let msg = dism_rules::tf!("набор сохранён: {0} ({1} правил)", format!("{:}", path.display()), format!("{:}", preset.sections.first().map(|s| s.ticks.len()).unwrap_or(0)));
                self.log_line(msg.clone());
                self.preset_msg = Some(msg);
                self.preset_files = crate::presets::list_for(crate::presets::Tab::Cleanup);
            }
            Err(e) => {
                let msg = dism_rules::tf!("не удалось сохранить набор: {0}", format!("{:}", e));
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
                let msg = dism_rules::tf!("не удалось прочитать {0}: {1}", format!("{:}", path.display()), format!("{:}", e));
                self.log_line(msg.clone());
                self.preset_msg = Some(msg);
                return;
            }
        };
        let Some(section) = preset.section(crate::presets::Tab::Cleanup) else {
            let msg = dism_rules::tf!("в наборе «{0}» нет раздела для очистки", format!("{:}", crate::presets::title_of(path)));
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
        let mut msg = dism_rules::tf!("набор загружен: {0} — отмечено {1} из {2}", format!("{:}", crate::presets::title_of(path)), format!("{:}", applied), format!("{:}", section.ticks.len()));
        if unsupported > 0 {
            msg.push_str(&dism_rules::tf!(", без движка: {0}", format!("{:}", unsupported)));
        }
        if !unknown.is_empty() {
            msg.push_str(&dism_rules::tf!(", неизвестных правил: {0}", format!("{:}", unknown.len())));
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
        let mut save = false;
        let mut cancel = false;
        let response = egui::Modal::new(egui::Id::new("preset-save")).show(ctx, |ui| {
                ui.set_max_width(420.0);
                ui.label(RichText::new(dism_rules::tr!("Сохранить набор галочек")).strong());
                ui.label(dism_rules::tr!("Название набора:"));
                let edit = ui.text_edit_singleline(&mut name);
                edit.request_focus();
                if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    save = true;
                }
                ui.label(
                    RichText::new(dism_rules::tf!("файл: {0}", format!("{:}", crate::presets::dir()
                            .join(format!("{}.txt", crate::presets::file_name(&name)))
                            .display())))
                    .small()
                    .color(crate::theme::muted()),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button(dism_rules::tr!("Сохранить")).clicked() {
                        save = true;
                    }
                    if ui.button(dism_rules::tr!("Отмена")).clicked() {
                        cancel = true;
                    }
                });
        });
        if save {
            self.preset_save_name = None;
            self.save_preset(&name);
        } else if cancel || response.should_close() {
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
                    logging::info(dism_rules::tf!("окно: hwnd={0}", format!("{:#x}", self.hwnd)));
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
                logging::warn(dism_rules::tf!("положение окна разошлось на {0} px, пересинхронизация: {1}", format!("{:.0}", diff), format!("{:}", ok)));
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

    /// Program settings: today only the interface language.
    ///
    /// Changing the language here does not rebuild the interface live: the file
    /// is read at the next start, so mixed Russian/English frames never appear.
    fn settings_window(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            return;
        }
        let mut close = false;
        let response = egui::Modal::new(egui::Id::new("app-settings")).show(ctx, |ui| {
                ui.set_max_width(460.0);
                ui.label(RichText::new(dism_rules::tr!("Настройки программы")).strong());
                ui.horizontal(|ui| {
                    ui.label(dism_rules::tr!("Тема интерфейса:"));
                    let current = self.settings_theme;
                    egui::ComboBox::from_id_salt("app-theme")
                        .selected_text(current.label())
                        .show_ui(ui, |ui| {
                            for choice in [
                                crate::theme::ThemeChoice::System,
                                crate::theme::ThemeChoice::Light,
                                crate::theme::ThemeChoice::Dark,
                            ] {
                                if ui.selectable_label(choice == current, choice.label()).clicked()
                                    && choice != current
                                {
                                    self.settings_theme = choice;
                                    crate::theme::apply(ui.ctx(), choice);
                                    self.settings_note = Some(
                                        match crate::settings::set_theme(choice.code()) {
                                            Ok(()) => dism_rules::tr!(
                                                "Тема применена сразу."
                                            )
                                            .to_string(),
                                            Err(e) => format!(
                                                "{}: {e}",
                                                dism_rules::tr!("Не удалось сохранить настройку")
                                            ),
                                        },
                                    );
                                    ui.ctx().request_repaint();
                                }
                            }
                        });
                });
                ui.horizontal(|ui| {
                    ui.label(dism_rules::tr!("Язык интерфейса:"));
                    let current = self.settings_language.clone();
                    egui::ComboBox::from_id_salt("app-language")
                        .selected_text(language_name(&current))
                        .show_ui(ui, |ui| {
                            for (code, name) in dism_rules::i18n::LANGUAGES {
                                if ui.selectable_label(*code == current, *name).clicked()
                                    && *code != current
                                {
                                    self.settings_language = (*code).to_string();
                                    self.settings_note = Some(
                                        match crate::settings::set_language(code) {
                                            Ok(()) => dism_rules::tr!(
                                                "Язык изменится после перезапуска программы."
                                            )
                                            .to_string(),
                                            Err(e) => format!(
                                                "{}: {e}",
                                                dism_rules::tr!("Не удалось сохранить настройку")
                                            ),
                                        },
                                    );
                                }
                            }
                        });
                });
                if let Some(note) = &self.settings_note {
                    ui.add_space(6.0);
                    ui.label(RichText::new(note).strong());
                }
                ui.add_space(4.0);
                ui.label(
                    RichText::new(dism_rules::tr!(
                        "Файлы языка лежат в папке locales рядом с программой."
                    ))
                    .small()
                    .color(crate::theme::muted()),
                );
                ui.add_space(8.0);
                if ui.button(RichText::new(dism_rules::tr!("Закрыть")).strong()).clicked() {
                    close = true;
                }
        });
        if close || response.should_close() {
            self.settings_open = false;
        }
    }

    /// Turn a mouse click into list actions (select / toggle / collapse).
    ///
    /// egui's hit-test does not deliver input to widgets inside this pane, so the
    /// rows are resolved here from raw pointer input and their drawn rects.
    /// After a cleanup with failed deletes: offer to queue them for the reboot.
    ///
    /// The first attempt never changes permissions and never queues anything on
    /// its own. If it failed, the user decides here: skip these entries or ask
    /// Windows to delete them at the next start (the deferred policy).
    fn reboot_offer_window(&mut self, ctx: &egui::Context) {
        let Some(offer) = self.reboot_offer.clone() else {
            return;
        };
        let mut choice: Option<bool> = None;
        let response = egui::Modal::new(egui::Id::new("reboot-offer")).show(ctx, |ui| {
                ui.set_max_width(620.0);
                ui.label(RichText::new(dism_rules::tr!("Часть файлов удалить не удалось")).strong());
                ui.label(dism_rules::tf!("Не удалось удалить объектов: {0}. Заняты другими программами: {1}, нет прав: {2}.", format!("{:}", offer.paths.len()), format!("{:}", offer.busy), format!("{:}", offer.denied)));
                if offer.other > 0 {
                    ui.label(RichText::new(dism_rules::tf!("прочее: {0}", format!("{:}", offer.other))).small());
                }
                if !offer.by_rule.is_empty() {
                    ui.add_space(6.0);
                    ui.label(RichText::new(dism_rules::tr!("Не удалось удалить из пунктов:")).strong());
                    egui::ScrollArea::vertical()
                        .max_height(200.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            for rule in &offer.by_rule {
                                ui.label(rule.summary());
                            }
                        });
                }
                ui.add_space(6.0);
                ui.label(
                    dism_rules::tr!("Можно попробовать удалить их при следующей перезагрузке Windows. Это запись в системный список отложенных операций; при отказе ничего не изменится."),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui
                        .button(dism_rules::tr!("Пропустить"))
                        .on_hover_text(dism_rules::tr!("Оставить эти файлы как есть"))
                        .clicked()
                    {
                        choice = Some(false);
                    }
                    if ui
                        .button(dism_rules::tr!("Удалить при перезагрузке"))
                        .on_hover_text(dism_rules::tr!("Запланировать удаление на следующий запуск Windows"))
                        .clicked()
                    {
                        choice = Some(true);
                    }
                });
        });
        // Clicking outside or pressing Escape means "leave these files as is":
        // the safe choice that changes nothing.
        if choice.is_none() && response.should_close() {
            choice = Some(false);
        }
        match choice {
            Some(false) => {
                self.log_line(dism_rules::tf!("оставлено как есть: {0} объектов удалить не удалось", format!("{:}", offer.paths.len())));
                self.reboot_offer = None;
            }
            Some(true) => {
                let mut scheduled = 0usize;
                let mut failed = 0usize;
                for path in &offer.paths {
                    if dism_rules::winapi::delete_on_reboot(path) {
                        scheduled += 1;
                    } else {
                        failed += 1;
                    }
                }
                if scheduled > 0 {
                    self.log_line(dism_rules::tf!("удаление при перезагрузке запланировано: {0} объектов", format!("{:}", scheduled)));
                }
                if failed > 0 {
                    self.log_line(dism_rules::tf!("не удалось запланировать удаление при перезагрузке: {0} объектов", format!("{:}", failed)));
                }
                self.reboot_offer = None;
            }
            None => {}
        }
    }
    fn resolve_list_input(&mut self, ctx: &egui::Context) {
        // Windows and menus are drawn above the list. Tooltips are drawn right
        // at the pointer too, but they never take clicks, so they are not part
        // of this check — otherwise a row with a hover hint could never be
        // unchecked.
        if self.foreground_window_open() || self.popup_open {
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
                if let Some(now) = self.toggle_row(idx) {
                    logging::info(dism_rules::tf!("Галочка «{0}»: {1}", format!("{:}", self.rules.cleanup[idx].name), format!("{:}", if now { dism_rules::tr!("включена") } else { dism_rules::tr!("снята") })));
                }
            }
        } else {
            self.selected = Some(idx);
            // Double click anywhere on the row sets the check mark too, so the
            // user does not have to aim at the small box.
            if double && self.rules.cleanup[idx].is_supported() {
                if let Some(now) = self.toggle_row(idx) {
                    logging::info(dism_rules::tf!("Галочка «{0}» (двойной щелчок): {1}", format!("{:}", self.rules.cleanup[idx].name), format!("{:}", if now { dism_rules::tr!("включена") } else { dism_rules::tr!("снята") })));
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
        // Keep the helpers that paint by hand in step with the active theme,
        // including a Windows theme change while "Как в Windows" is selected.
        crate::theme::refresh(&ctx.style().visuals);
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
                        dism_rules::tr!("Изменение системы запрещено: программа запущена не из установки")
                    } else {
                        dism_rules::tr!("Изменение системы запрещено: правила не проверены")
                    };
                    ui.label(
                        RichText::new(headline)
                            .strong()
                            .color(crate::theme::current().warn),
                    )
                    .on_hover_text(reason.clone());
                    ui.label(
                        RichText::new(dism_rules::tr!("Просмотр и оценка объёма работают как обычно."))
                            .small()
                            .color(crate::theme::muted()),
                    );
                });
            }
            ui.add_space(4.0);
        });

        if self.show_log {
            egui::TopBottomPanel::bottom("log").resizable(true).min_height(120.0).default_height(190.0).show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(dism_rules::tr!("Журнал")).strong());
                    if let Some(p) = logging::log_path() {
                        let name = p
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("dism-cleaner.log")
                            .to_string();
                        ui.label(RichText::new(name).small().color(crate::theme::muted()))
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
                    RichText::new(dism_rules::tf!("правил: {0}  ·  {1}", format!("{:}", self.rules.cleanup.len()), format!("{:}", short_source(&self.source))))
                    .small()
                    .color(crate::theme::muted()),
                )
                .on_hover_text(dism_rules::tf!("источник правил: {0}", format!("{:}", self.source)));
                if let Some(result) = &self.last_result {
                    ui.separator();
                    ui.label(
                        RichText::new(result.clone())
                            .small()
                            .color(crate::theme::current().ok),
                    );
                }
                if let Some(run) = &self.preset_run {
                    ui.separator();
                    ui.label(
                        RichText::new(dism_rules::tf!("набор: шаг {0}/{1}", format!("{:}", run.progress.0), format!("{:}", run.progress.1)))
                        .small()
                        .color(crate::theme::muted()),
                    );
                    if ui
                        .button(dism_rules::tr!("Остановить набор"))
                        .on_hover_text(dism_rules::tr!("Остановит следующие шаги; текущий шаг доработает"))
                        .clicked()
                    {
                        run.cancel();
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.checkbox(&mut self.show_log, dism_rules::tr!("Журнал"))
                        .on_hover_text(dism_rules::tr!("Показать или скрыть журнал внизу окна"));
                    ui.separator();
                    if self.sandboxed {
                        ui.label(
                            RichText::new(dism_rules::tr!("запуск из небезопасного места"))
                                .small()
                                .color(crate::theme::current().danger),
                        )
                        .on_hover_text(dism_rules::tf!("Программа лежит в папке, которую Windows считает небезопасной (папка проекта, облачная или синхронизируемая). Из-за этого система запрещает ей менять системные файлы, чистить хранилище компонентов и читать журналы — отсюда «ошибок: тысячи» и очистка почти без результата.\n\nПрава администратора здесь не помогают: ограничение стоит на самой папке, а не на правах.\n\nЧто сделать: запустите «Запуск.cmd» рядом с программой — он поставит её в C:\\DismCleaner; есть вариант «Установить в Program Files.cmd».\n\nТехнически: уровень доступа процесса 0x{0}; 0x1000 — Windows ограничила программу из-за места запуска.", format!("{:X}", self.integrity)));
                        ui.separator();
                    }
                });
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new(os_text(&self.probe)).small().color(crate::theme::muted()));
                ui.separator();
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.elevated {
                        ui.label(
                            RichText::new(dism_rules::tr!("права администратора: да"))
                                .small()
                                .color(crate::theme::current().ok),
                        );
                    } else {
                        ui.label(
                            RichText::new(dism_rules::tr!("права администратора: нет"))
                                .small()
                                .color(crate::theme::current().danger),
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
                    self.show_text_result(dism_rules::tr!("Настройки Windows"), text);
                }
            }
            Tab::System => {
                self.system
                    .ui(ui, self.rules.as_ref(), self.probe.as_ref(), self.place);
            }
            Tab::Services => {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.startup_page, StartupPage::Services, dism_rules::tr!("Службы"));
                    ui.selectable_value(
                        &mut self.startup_page,
                        StartupPage::Autostart,
                        dism_rules::tr!("Автозагрузка"),
                    );
                });
                ui.separator();
                match self.startup_page {
                    StartupPage::Services => {
                        let allow = self.may_change();
                        let mut host = crate::services_view::WindowsServiceHost;
                        self.services.ui(ui, ctx, &mut host, allow);
                        if let Some(text) = self.services.take_fresh() {
                            self.show_text_result(dism_rules::tr!("Службы Windows"), text);
                        }
                    }
                    StartupPage::Autostart => {
                        let allow = self.may_change();
                        let mut host = dism_rules::autostart::WindowsAutostartHost;
                        self.autostart.ui(ui, ctx, &mut host, allow);
                        if let Some(text) = self.autostart.take_fresh() {
                            self.show_text_result(dism_rules::tr!("Автозагрузка"), text);
                        }
                    }
                }
            }
            Tab::Optimize => {
                self.optimize.set_allow_mutations(self.may_change());
                let messages = self.optimize.ui(ui, &self.rules, self.probe.as_ref(), ctx);
                for line in messages {
                    self.log_line(line);
                }
                if let Some(text) = self.optimize.take_fresh() {
                    self.show_text_result(dism_rules::tr!("Итог оптимизации"), text);
                }
            }
            Tab::Appx => {
                self.appx.ui(ui, ctx);
                if let Some(text) = self.appx.take_fresh() {
                    self.show_text_result(dism_rules::tr!("Итог: приложения Appx"), text);
                }
            }
            Tab::Updates => {
                self.updates.ui(ui, ctx);
                if let Some(text) = self.updates.take_fresh() {
                    self.show_text_result(dism_rules::tr!("Итог: обновления"), text);
                }
            }
            Tab::Features => {
                self.features.ui(ui, ctx);
                if let Some(text) = self.features.take_fresh() {
                    self.show_text_result(dism_rules::tr!("Итог: компоненты Windows"), text);
                }
            }
            Tab::Apps => {
                self.apps.ui(ui, ctx);
                if let Some(text) = self.apps.take_fresh() {
                    self.show_text_result(dism_rules::tr!("Итог: программы"), text);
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
                dism_rules::tr!("Подтверждение"),
                match mode {
                    Mode::Scan => dism_rules::tr!("Оценить объём выбранного?"),
                    Mode::Clean => dism_rules::tr!("Удалить выбранные файлы?"),
                },
                match mode {
                    Mode::Scan => dism_rules::tr!("Сканировать"),
                    Mode::Clean => dism_rules::tr!("Очистить"),
                },
            )
            .fact(dism_rules::tf!("Правил выбрано: {0}", format!("{:}", total_selected)));
            if bytes > 0 {
                dialog
                    .facts
                    .push(dism_rules::tf!("Ожидается освободить: {0}", format!("{:}", human_bytes(bytes))));
                if !per_disk.is_empty() {
                    dialog.facts.push(dism_rules::tf!("по дискам: {0}", format!("{:}", per_disk)));
                }
            }
            if matches!(mode, Mode::Clean) {
                dialog.warnings.push(
                    dism_rules::tr!("Файлы будут удалены без возможности восстановления из корзины.").to_string(),
                );
            }
            if risky > 0 {
                dialog.warnings.push(dism_rules::tf!("Внимание: {0} правил уровня 0 (есть риск) — это пункты, которые нельзя отменить или которые понадобятся позже (источники установки, драйверы, сжатие системы).", format!("{:}", risky)));
                if !risky_names.is_empty() {
                    let mut text = risky_names.join(", ");
                    if risky > risky_names.len() {
                        text.push_str(&dism_rules::tf!(" и ещё {0}", format!("{:}", risky - risky_names.len())));
                    }
                    dialog.facts.push(text);
                }
            }
            if matches!(mode, Mode::Scan) {
                dialog
                    .facts
                    .push(dism_rules::tr!("Режим: только оценка, удаления не будет.").to_string());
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
                        dism_rules::tr!("Программа запущена из небезопасного места — папки, которой Windows не доверяет. Поэтому система не даёт ей менять системные файлы, и часть пунктов закончится отказом в доступе."),
                    )
                    .color(crate::theme::current().danger),
                );
                ui.label(
                    RichText::new(
                        dism_rules::tr!("Права администратора здесь не помогают: ограничение стоит на самой папке, из которой запущена программа."),
                    )
                    .small()
                    .color(crate::theme::muted()),
                );
                ui.label(
                    RichText::new(dism_rules::tf!("папка запуска: {0}", format!("{:}", exe_dir)))
                        .small()
                        .monospace()
                        .color(crate::theme::muted()),
                );
                ui.label(
                    RichText::new(dism_rules::tf!("Что сделать: запустить «Запуск.cmd» рядом с программой — он поставит её в защищённую папку (C:\\DismCleaner), ограничение исчезнет. Технически: уровень доступа процесса 0x{0}.", format!("{:04X}", level)))
                    .small()
                    .color(crate::theme::muted()),
                );
                ui.horizontal(|ui| {
                    // Explorer cannot even start from a low-integrity process
                    // (0xc0000142), so the dialog copies the path instead of
                    // pretending to open a window.
                    if ui
                        .button(RichText::new(dism_rules::tr!("Скопировать путь к папке")).strong())
                        .on_hover_text(
                            dism_rules::tr!("Вставьте путь в адресную строку проводника (Win+E), затем скопируйте эту папку, например в C:\\DismCleaner."),
                        )
                        .clicked()
                    {
                        ui.ctx().copy_text(exe_dir.clone());
                        copied_path = true;
                    }
                    ui.label(
                        RichText::new(dism_rules::tr!("Win+E, затем вставить путь и скопировать папку"))
                            .small()
                            .color(crate::theme::muted()),
                    );
                });
            });
            if copied_path {
                self.log_line(dism_rules::tf!("скопирован путь к папке запуска: {0}", format!("{:}", exe_dir)));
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
                dism_rules::tr!("Запуск набора"),
                dism_rules::tf!("Выполнить {0}?", format!("{:}", plan.source)),
                dism_rules::tr!("Выполнить"),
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
                dism_rules::tr!("Шаги выполняются по одному. «Отмена» остановит следующие.").to_string(),
            );
            // Building a plan only reads; running it needs the right to change the
            // machine. In a portable copy the user can still look at the plan.
            let allowed = self.may_change();
            dialog.confirm_enabled = allowed;
            if !allowed {
                dialog.warnings.push(
                    self.blocked_reason()
                        .unwrap_or_else(|| dism_rules::tr!("Изменение системы запрещено.").to_string()),
                );
                dialog.note = Some(
                    dism_rules::tr!("Это только просмотр плана: отсюда набор не запустится.").to_string(),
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
                            dism_rules::tr!("шагов не было").to_string()
                        } else {
                            report.lines.join("\n")
                        }
                    );
                    self.log_line(format!("{}: {}", run.source, report.summary()));
                    self.show_text_result(dism_rules::tr!("Набор ПК: итог"), text);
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
        self.settings_window(ctx);
        self.reboot_offer_window(ctx);
        self.support_windows(ctx);
        self.result_window(ctx);
        self.debug_dump(ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(
        status: ItemStatus,
        bytes: u64,
        files: u64,
        errors: u64,
        notes: &[&str],
        size_unknown: bool,
    ) -> ItemResult {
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
            skipped: status == ItemStatus::Skipped,
            size_unknown,
            failures: Vec::new(),
            notes: notes.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn scan_states_follow_the_numbers() {
        assert_eq!(
            row_state_for(Mode::Scan, &result(ItemStatus::Done, 4096, 3, 0, &[], false)),
            RowState::Measured
        );
        // Nothing found at all: saying "измерено" next to an empty size was the
        // reason the list looked broken.
        assert_eq!(
            row_state_for(Mode::Scan, &result(ItemStatus::Done, 0, 0, 0, &[], false)),
            RowState::Empty
        );
        // DISM refuses to size the component store before cleaning.
        let winsxs = result(
            ItemStatus::Done,
            0,
            0,
            0,
            &["объём заранее неизвестен: DISM не сообщает его без очистки"],
            true,
        );
        assert_eq!(row_state_for(Mode::Scan, &winsxs), RowState::UnknownSize);
        // Driver store: packages found, size not reported by the engine.
        let drivers = result(
            ItemStatus::Done,
            0,
            3,
            0,
            &["объём заранее неизвестен: размер пакета не сообщается"],
            true,
        );
        assert_eq!(row_state_for(Mode::Scan, &drivers), RowState::UnknownSize);
        // Counted objects without a note still mean "размер неизвестен", not
        // "измерено без числа".
        assert_eq!(
            row_state_for(Mode::Scan, &result(ItemStatus::Done, 0, 2, 0, &[], false)),
            RowState::UnknownSize
        );
    }

    #[test]
    fn clean_states_separate_success_from_failure() {
        assert_eq!(
            row_state_for(Mode::Clean, &result(ItemStatus::Done, 4096, 3, 0, &[], false)),
            RowState::Cleaned
        );
        // Some files removed, some locked: this is "частично", not "ошибки".
        assert_eq!(
            row_state_for(Mode::Clean, &result(ItemStatus::Done, 4096, 3, 5, &[], false)),
            RowState::Partial
        );
        // Nothing removed and errors: the honest word is "ошибки".
        assert_eq!(
            row_state_for(Mode::Clean, &result(ItemStatus::Done, 0, 0, 7, &[], false)),
            RowState::Failed
        );
        // Nothing to remove and no errors: "пусто", not a failure.
        assert_eq!(
            row_state_for(Mode::Clean, &result(ItemStatus::Done, 0, 0, 0, &[], false)),
            RowState::Empty
        );
    }

    #[test]
    fn engine_statuses_keep_their_words() {
        assert_eq!(
            row_state_for(Mode::Scan, &result(ItemStatus::Unsupported, 0, 0, 0, &[], false)),
            RowState::Unsupported
        );
        assert_eq!(
            row_state_for(Mode::Scan, &result(ItemStatus::NoApplicable, 0, 0, 0, &[], false)),
            RowState::NotApplicable
        );
        assert_eq!(
            row_state_for(Mode::Scan, &result(ItemStatus::Skipped, 0, 0, 0, &[], false)),
            RowState::Skipped
        );
        assert_eq!(
            row_state_for(Mode::Clean, &result(ItemStatus::Cancelled, 0, 0, 0, &[], false)),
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
        let visuals = egui::Visuals::dark();
        for state in states {
            assert!(!state.hint().is_empty(), "{state:?} без подсказки");
            assert_ne!(state.colour(&visuals), Color32::TRANSPARENT, "{state:?} без цвета");
        }
        // The three "not my fault" states must not be green any more.
        assert_ne!(
            RowState::Skipped.colour(&visuals),
            RowState::Measured.colour(&visuals)
        );
        assert_ne!(
            RowState::NotApplicable.colour(&visuals),
            RowState::Measured.colour(&visuals)
        );
        assert_eq!(RowState::label(RowState::UnknownSize), "неизвестно");
    }

    #[test]
    fn wide_rows_grow_the_status_cells_not_only_the_name() {
        let narrow = RuleColumns::for_row(egui::Rect::from_min_size(
            egui::pos2(0.0, 0.0),
            egui::vec2(760.0, 28.0),
        ));
        let wide = RuleColumns::for_row(egui::Rect::from_min_size(
            egui::pos2(0.0, 0.0),
            egui::vec2(1600.0, 28.0),
        ));
        let narrow_status = narrow.status_right - narrow.status_left;
        let wide_status = wide.status_right - wide.status_left;
        let narrow_drive = narrow.drive_right - narrow.drive_left;
        let wide_drive = wide.drive_right - wide.drive_left;
        assert!(wide_status > narrow_status + 60.0, "{narrow_status} -> {wide_status}");
        assert!(wide_drive > narrow_drive + 30.0, "{narrow_drive} -> {wide_drive}");
        // The name may grow, but it must not take almost the whole row on a
        // wide window: the right-hand cells grow together with it.
        let wide_name = wide.name_right - ROW_NAME_X;
        assert!(wide_name < 1600.0 * 0.55, "name {wide_name} of 1600");
        assert!(narrow.name_right >= ROW_NAME_X + 80.0);
        assert!(wide.status_right <= wide.size_right);
        assert!(wide.status_left > wide.name_right);
        assert!(wide.drive_left > wide.status_right);
        assert!(wide.size_right > wide.drive_right);
    }

    #[test]
    fn narrow_rows_keep_all_columns_inside_the_row() {
        let columns = RuleColumns::for_row(egui::Rect::from_min_size(
            egui::pos2(0.0, 0.0),
            egui::vec2(320.0, 28.0),
        ));
        assert!(columns.name_right >= ROW_NAME_X + 40.0);
        assert!(columns.status_left > columns.name_right);
        assert!(columns.drive_left > columns.status_right);
        assert!(columns.size_right > columns.drive_right);
        assert!(columns.size_right <= 320.0 - ROW_RIGHT_PAD + 0.01);
    }

    #[test]
    fn scrollbar_thumb_follows_the_scroll_offset() {
        let pane = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 200.0));
        let (track, top) = scrollbar_rects(pane, 1000.0, 800.0, 0.0).expect("нужен ползунок");
        let (_, bottom) = scrollbar_rects(pane, 1000.0, 800.0, 800.0).expect("нужен ползунок");
        assert!(top.top() >= track.top() - 0.01);
        assert!(bottom.bottom() <= track.bottom() + 0.01);
        assert!(bottom.top() > top.top() + 100.0, "ползунок должен доехать до низа");
        assert!(top.height() >= 28.0);
        assert!(
            scrollbar_rects(pane, 150.0, 0.0, 0.0).is_none(),
            "короткий список не показывает ползунок"
        );
    }

    #[test]
    fn failures_are_grouped_by_cleanup_rule() {
        let entries = vec![
            ("Устаревшие драйверы".to_string(), FailureKind::Denied),
            ("Устаревшие драйверы".to_string(), FailureKind::Denied),
            ("Устаревшие драйверы".to_string(), FailureKind::Busy),
            ("Временные файлы".to_string(), FailureKind::Other),
            ("Временные файлы".to_string(), FailureKind::Vanished),
        ];
        let grouped = failure_summaries(&entries);
        assert_eq!(grouped.len(), 2, "две группы правил, а не пять файлов");
        assert_eq!(grouped[0].name, "Устаревшие драйверы");
        assert_eq!(grouped[0].total(), 3);
        assert_eq!(grouped[0].denied, 2);
        assert_eq!(grouped[0].busy, 1);
        assert_eq!(grouped[1].name, "Временные файлы");
        assert_eq!(grouped[1].total(), 1, "исчезнувшие файлы не считаются");
        assert_eq!(grouped[1].other, 1);
        let line = grouped[0].summary();
        assert!(line.contains("Устаревшие драйверы"), "{line}");
        assert!(line.contains("нет прав 2"), "{line}");
        assert!(line.contains("занято программами 1"), "{line}");
    }
}
