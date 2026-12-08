//! "Обновления" tab: installed Windows updates, their removal and installing
//! updates from a file.
//!
//! Removal and installation run on a background thread: DISM takes minutes, and a
//! frozen window would look like a hang. Everything the tool prints goes to the
//! log panel, so a failure can be read without opening the journal file.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;

use eframe::egui;
use egui::{Color32, RichText};

use dism_rules::updates::{self, Source, Summary, UpdatePackage, UpdateRow};

/// What the user asked to do, waiting for confirmation.
#[derive(Debug, Clone)]
enum Action {
    Remove(Vec<(String, String)>),
    Install(std::path::PathBuf),
}

/// Message from the worker thread.
enum JobEvent {
    Event(updates::Event),
    Done(Result<Summary, String>),
}

pub struct UpdatesView {
    rows: Vec<UpdateRow>,
    /// KB → package names, needed because one KB is often several packages.
    by_kb: HashMap<String, Vec<String>>,
    source: Option<Source>,
    error: Option<String>,
    filter: String,
    loaded: bool,
    elapsed_ms: u128,
    packages: usize,
    /// KB numbers ticked by the user.
    selected: HashSet<String>,
    /// Path typed into the "install from file" field.
    install_path: String,
    /// Do not touch the system, only show the commands.
    dry_run: bool,
    /// Confirmation dialog.
    confirm: Option<Action>,
    /// Confirmed action waiting behind the support window.
    pending_start: Option<Action>,
    gate: crate::support::Gate,
    /// Running job, if any.
    job: Option<Receiver<JobEvent>>,
    progress: (usize, usize),
    log: Vec<String>,
    show_log: bool,
    result: Option<String>,
    fresh: bool,
    /// Set to stop the running job.
    cancel: Arc<AtomicBool>,
    /// When the current job started, for the elapsed-time indicator.
    started: Option<std::time::Instant>,
    /// Row whose details are shown on the right.
    focus: Option<String>,
    /// Which column the list is sorted by.
    sort: crate::rowlist::Sort,
    /// Background listing of the installed packages.
    listing: Option<Receiver<Result<(Vec<UpdatePackage>, Source), String>>>,
    list_started: Option<std::time::Instant>,
}

impl Default for UpdatesView {
    fn default() -> Self {
        UpdatesView {
            rows: Vec::new(),
            by_kb: HashMap::new(),
            source: None,
            error: None,
            filter: String::new(),
            loaded: false,
            elapsed_ms: 0,
            packages: 0,
            selected: HashSet::new(),
            install_path: String::new(),
            dry_run: false,
            confirm: None,
            pending_start: None,
            gate: crate::support::Gate::default(),
            job: None,
            progress: (0, 0),
            log: Vec::new(),
            show_log: false,
            result: None,
            fresh: false,
            focus: None,
            sort: crate::rowlist::Sort::default(),
            cancel: Arc::new(AtomicBool::new(false)),
            started: None,
            listing: None,
            list_started: None,
        }
    }
}

impl UpdatesView {
    /// Start loading the installed packages in the background.
    ///
    /// `dism /online /get-packages` (and the registry fallback) can take seconds
    /// to a minute; doing that on the UI thread froze the window on this tab.
    fn reload(&mut self) {
        if self.listing.is_some() {
            return;
        }
        let (tx, rx) = channel();
        self.listing = Some(rx);
        self.list_started = Some(std::time::Instant::now());
        std::thread::Builder::new()
            .name("updates-list".into())
            .spawn(move || {
                let _ = tx.send(updates::list());
            })
            .ok();
    }

    /// True while the background loader is still working.
    /// Is anything happening on this tab (listing or a change)?
    pub fn is_busy(&self) -> bool {
        self.listing_busy() || self.running()
    }

    /// Is a question or the voluntary support window drawn above this tab?
    ///
    /// Used by the main window to keep hand-resolved list clicks from reaching
    /// the list while a window is on screen.
    pub fn window_open(&self) -> bool {
        self.confirm.is_some() || self.gate.active()
    }

    fn listing_busy(&self) -> bool {
        self.listing.is_some()
    }

    /// Pick up the list when the background loader is done.
    fn poll_listing(&mut self) -> bool {
        let Some(rx) = self.listing.as_ref() else {
            return false;
        };
        // Take the message out before touching `self`, the receiver borrows it.
        let message = match rx.try_recv() {
            Ok(result) => Some(Ok(result)),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(())),
        };
        match message {
            None => false,
            Some(Ok(result)) => {
                self.listing = None;
                self.elapsed_ms = self
                    .list_started
                    .map(|s| s.elapsed().as_millis())
                    .unwrap_or(0);
                self.apply_listing(result);
                true
            }
            Some(Err(())) => {
                self.listing = None;
                self.loaded = true;
                self.error = Some(dism_rules::tr!("поток загрузки списка завершился неожиданно").into());
                true
            }
        }
    }
    fn apply_listing(&mut self, result: Result<(Vec<UpdatePackage>, Source), String>) {
        match result {
            Ok((items, source)) => {
                self.packages = items.len();
                self.by_kb.clear();
                for item in &items {
                    if let Some(kb) = &item.kb {
                        self.by_kb
                            .entry(kb.clone())
                            .or_default()
                            .push(item.name.clone());
                    }
                }
                // Keep only selections that still exist.
                let known: HashSet<String> = self.by_kb.keys().cloned().collect();
                self.selected.retain(|kb| known.contains(kb));
                self.rows = updates::group_by_kb(&items);
                self.source = Some(source);
                self.error = None;
                crate::logging::info(dism_rules::tf!("обновления: {0} уникальных из {1} пакетов (источник {2}), за {3} мс", format!("{:}", self.rows.len()), format!("{:}", self.packages), format!("{:}", source.label()), format!("{:}", self.elapsed_ms)));
            }
            Err(e) => {
                self.rows.clear();
                self.by_kb.clear();
                self.source = None;
                self.error = Some(e.clone());
                crate::logging::warn(dism_rules::tf!("обновления недоступны: {0}", format!("{:}", e)));
            }
        }
        self.loaded = true;
    }

    fn running(&self) -> bool {
        self.job.is_some()
    }

    /// Start a job on a background thread.
    fn start(&mut self, action: Action) {
        if self.running() {
            return;
        }
        let (tx, rx) = channel::<JobEvent>();
        let dry_run = self.dry_run;
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = Arc::clone(&self.cancel);
        self.log.clear();
        self.result = None;
        self.progress = (0, 0);
        self.started = Some(std::time::Instant::now());
        self.job = Some(rx);
        let label = match &action {
            Action::Remove(items) => dism_rules::tf!("удаление обновлений: {0}", format!("{:}", items.len())),
            Action::Install(path) => dism_rules::tf!("установка: {0}", format!("{:}", path.display())),
        };
        crate::logging::info(format!("{label}{}", if dry_run { dism_rules::tr!(" (только план)") } else { "" }));
        std::thread::Builder::new()
            .name("dism-updates".into())
            .spawn(move || {
                let sender = tx.clone();
                let mut log = move |event: updates::Event| {
                    let _ = sender.send(JobEvent::Event(event));
                };
                let summary = match &action {
                    Action::Remove(items) => updates::remove(items, dry_run, &cancel, &mut log),
                    Action::Install(path) => updates::install(path, dry_run, &cancel, &mut log),
                };
                let _ = tx.send(JobEvent::Done(Ok(summary)));
            })
            .ok();
    }

    /// Collect worker messages; returns true when a repaint is needed.
    fn poll(&mut self) -> bool {
        // Take the receiver out: the handler below mutates the view (and reloads
        // the list), which cannot happen while `self.job` is borrowed.
        let Some(rx) = self.job.take() else {
            return false;
        };
        let mut repaint = false;
        let mut finished = false;
        loop {
            match rx.try_recv() {
                Ok(JobEvent::Event(event)) => {
                    repaint = true;
                    match event {
                        updates::Event::Command(text) => self.log.push(format!("> {text}")),
                        updates::Event::Output(line) => {
                            // Progress bars are noise in the log; keep them short.
                            if updates::parse_percent(&line).is_none() {
                                self.log.push(line);
                            }
                        }
                        updates::Event::Note(text) => self.log.push(text),
                        updates::Event::Progress { done, total } => self.progress = (done, total),
                    }
                }
                Ok(JobEvent::Done(result)) => {
                    repaint = true;
                    finished = true;
                    self.started = None;
                    match result {
                        Ok(summary) => {
                            self.result = Some(summary.text());
                            self.fresh = true;
                            crate::logging::info(dism_rules::tf!("обновления: {0}", format!("{:}", summary.text())));
                            for error in &summary.errors {
                                crate::logging::warn(format!("  {error}"));
                                self.log.push(dism_rules::tf!("ошибка: {0}", format!("{:}", error)));
                            }
                            if summary.reboot {
                                self.log
                                    .push(dism_rules::tr!("нужна перезагрузка, чтобы изменения вступили в силу").into());
                            }
                        }
                        Err(e) => {
                            self.result = Some(dism_rules::tf!("ошибка: {0}", format!("{:}", e)));
                            self.fresh = true;
                            crate::logging::warn(dism_rules::tf!("обновления: {0}", format!("{:}", e)));
                        }
                    }
                    self.reload();
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    finished = true;
                    break;
                }
            }
        }
        if !finished {
            self.job = Some(rx);
        }
        repaint
    }

    /// Result text produced by the last finished operation, once.
    pub fn take_fresh(&mut self) -> Option<String> {
        if !self.fresh {
            return None;
        }
        self.fresh = false;
        self.result.clone()
    }

    /// Collect finished background work without drawing anything (see
    /// `FeaturesView::poll_background`: the window polls every tab).
    pub fn poll_background(&mut self, ctx: &egui::Context) {
        let _ = self.poll_listing();
        if self.poll() {
            ctx.request_repaint();
        }
        if self.listing_busy() {
            // The loader cannot wake the UI by itself.
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
        }
        if self.running() {
            // The worker cannot wake the UI by itself.
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
    }
    pub fn ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if !self.loaded && !self.listing_busy() {
            self.reload();
        }
        self.poll_background(ctx);
        // Files dropped onto the window become the install path.
        if let Some(path) = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .find_map(|f| f.path.clone())
        }) {
            self.install_path = path.to_string_lossy().to_string();
            self.confirm = None;
        }

        self.toolbar(ui);
        self.status_line(ui);
        ui.separator();

        if self.listing_busy() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(dism_rules::tr!("читаю список установленных обновлений — это может занять до минуты"));
            });
        }

        if self.error.is_some() {
            self.error_block(ui);
            return;
        }

        let needle = self.filter.trim().to_ascii_uppercase();
        let mut visible: Vec<usize> = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| needle.is_empty() || r.kb.contains(&needle))
            .map(|(i, _)| i)
            .collect();

        let height = (ui.available_height() - if self.show_log { 240.0 } else { 8.0 }).max(80.0);
        let mut toggled: Option<String> = None;
        if let Some(column) = self.sort.column() {
            let order = self.sort.order();
            let rows = &self.rows;
            visible.sort_by(|&a, &b| {
                let (x, y) = (&rows[a], &rows[b]);
                match column {
                    1 => order.num(x.packages as u64, y.packages as u64),
                    2 => order.opt_num(
                        date_key(x.installed.as_deref()),
                        date_key(y.installed.as_deref()),
                    ),
                    3 => order.text(&x.state, &y.state),
                    4 => order.opt_text(x.client.as_deref(), y.client.as_deref()),
                    _ => order.text(&x.kb, &y.kb),
                }
            });
        }
        // Bound the row to `height`, otherwise the vertical separator takes the
        // whole panel and the log panel lands outside the window.
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), height),
            egui::Layout::left_to_right(egui::Align::Min),
            |ui| {
        ui.horizontal_top(|ui| {
        let list_w = (ui.available_width() * 0.66).max(460.0);
        ui.allocate_ui_with_layout(
            egui::vec2(list_w, height),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
        if let Some(column) = crate::rowlist::header_sorted(
            ui,
            &["KB", dism_rules::tr!("Пакетов"), dism_rules::tr!("Дата"), dism_rules::tr!("Состояние"), dism_rules::tr!("Клиент")],
            &[0.7, 0.75, 1.2, 1.1, 1.0],
            true,
            5,
            &self.sort,
        ) {
            self.sort.toggle(column);
        }
        egui::ScrollArea::vertical()
            .id_salt("updates_list")
            .auto_shrink([false, false])
            .max_height(height)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for index in visible {
                    let r = &self.rows[index];
                    let on = self.selected.contains(&r.kb);
                    let p = crate::theme::of(ui.visuals());
                    let text = p.text;
                    let weak = p.muted;
                    let multi = p.info;
                    let packages = r.packages.to_string();
                    let installed = match r.installed.as_deref() {
                        Some(text) => date_text(text),
                        None => "—".to_string(),
                    };
                    let client = r.client.clone().unwrap_or_else(|| "—".into());
                    let cells = [
                        crate::rowlist::Cell { text: &r.kb, colour: text, share: 1.0 },
                        crate::rowlist::Cell {
                            text: &packages,
                            colour: if r.packages > 1 { multi } else { text },
                            share: 0.9,
                        },
                        crate::rowlist::Cell { text: &installed, colour: text, share: 1.2 },
                        crate::rowlist::Cell { text: &r.state, colour: text, share: 1.1 },
                        crate::rowlist::Cell { text: &client, colour: weak, share: 1.0 },
                    ];
                    let spec = crate::rowlist::RowSpec {
                        checkbox: Some(on),
                        selected: self.focus.as_deref() == Some(r.kb.as_str()),
                        name: &r.kb,
                        name_colour: text,
                        cells: &cells[1..],
                        enabled: true,
                        name_share: None,
                    };
                    let resp = crate::rowlist::row(ui, &spec);
                    match crate::rowlist::hit(ui, &resp, true) {
                        crate::rowlist::RowHit::Select => self.focus = Some(r.kb.clone()),
                        crate::rowlist::RowHit::Toggle => toggled = Some(r.kb.clone()),
                        crate::rowlist::RowHit::None => {}
                    }
                }
            });
            },
        );
        ui.separator();
        let details_w = ui.available_width();
        ui.allocate_ui_with_layout(
            egui::vec2(details_w, height),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("updates_details")
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.details_ui(ui));
            },
        );
        });
            },
        );
        if let Some(kb) = toggled {
            if !self.selected.remove(&kb) {
                self.selected.insert(kb);
            }
        }

        if self.show_log {
            ui.separator();
            self.log_panel(ui);
        }

        self.confirm_dialog(ctx);
    }

    /// Right-hand pane: everything known about the picked update.
    fn details_ui(&mut self, ui: &mut egui::Ui) {
        use crate::rowlist::{detail, no_selection};
        let Some(kb) = self.focus.as_deref() else {
            no_selection(ui, dism_rules::tr!("Выберите обновление слева, чтобы увидеть подробности"));
            return;
        };
        let Some(row) = self.rows.iter().find(|r| r.kb == kb) else {
            no_selection(ui, dism_rules::tr!("Обновление пропало из списка — нажмите «Обновить»"));
            return;
        };
        ui.heading(&row.kb);
        ui.add_space(4.0);
        detail(ui, dism_rules::tr!("состояние:"), &row.state);
        detail(
            ui,
            dism_rules::tr!("установлено:"),
            &row.installed.as_deref().map(date_text).unwrap_or_else(|| "—".into()),
        );
        detail(ui, dism_rules::tr!("клиент:"), row.client.as_deref().unwrap_or("—"));
        detail(ui, dism_rules::tr!("пакетов в KB:"), &row.packages.to_string());
        if let Some(names) = self.by_kb.get(&row.kb) {
            if !names.is_empty() {
                ui.add_space(6.0);
                ui.label(egui::RichText::new(dism_rules::tr!("пакеты:")).small().color(crate::theme::muted()));
                for name in names.iter().take(8) {
                    ui.label(egui::RichText::new(name).small().monospace());
                }
                if names.len() > 8 {
                    ui.label(
                        egui::RichText::new(dism_rules::tf!("ещё {0}", format!("{:}", names.len() - 8)))
                            .small()
                            .color(crate::theme::muted()),
                    );
                }
            }
        }
        ui.add_space(6.0);
        ui.label(egui::RichText::new(dism_rules::tr!("удаление:")).small().color(crate::theme::muted()));
        ui.label(
            egui::RichText::new(format!("dism /online /remove-package /package-name:{}", row.kb))
                .small()
                .monospace(),
        );
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new(dism_rules::tr!("Одинарный щелчок выбирает строку, двойной — ставит галочку."))
                .small()
                .color(crate::theme::muted()),
        );
    }
    fn toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!self.running(), egui::Button::new(dism_rules::tr!("Обновить")))
                .clicked()
            {
                self.reload();
            }
            let count = self.selected.len();
            let label = if count > 0 {
                dism_rules::tf!("Удалить отмеченные ({0})", format!("{:}", count))
            } else {
                dism_rules::tr!("Удалить отмеченные").to_string()
            };
            let can = count > 0 && !self.running();
            let p = crate::theme::current();
            if ui
                .add_enabled(
                    can,
                    egui::Button::new(
                        RichText::new(label).color(if can { p.on_danger } else { p.text }),
                    )
                    .fill(if can { p.danger_fill } else { Color32::TRANSPARENT }),
                )
                .on_hover_text(dism_rules::tr!("Удалить выбранные обновления из системы"))
                .clicked()
            {
                let mut items: Vec<(String, String)> = Vec::new();
                let mut kbs: Vec<String> = self.selected.iter().cloned().collect();
                kbs.sort();
                for kb in kbs {
                    if let Some(packages) = self.by_kb.get(&kb) {
                        for name in packages {
                            items.push((kb.clone(), name.clone()));
                        }
                    }
                }
                if !items.is_empty() {
                    self.confirm = Some(Action::Remove(items));
                }
            }
            ui.separator();
            ui.label(dism_rules::tr!("файл:"));
            ui.add(
                egui::TextEdit::singleline(&mut self.install_path)
                    .hint_text(dism_rules::tr!("путь к .msu, .cab или папке (можно перетащить в окно)"))
                    .desired_width(320.0),
            );
            let path = std::path::PathBuf::from(self.install_path.trim());
            let can_install = !self.install_path.trim().is_empty()
                && !self.running()
                && (path.exists() || self.dry_run);
            if ui
                .add_enabled(can_install, egui::Button::new(dism_rules::tr!("Установить")))
                .on_hover_text(dism_rules::tr!("Установить обновление из файла"))
                .clicked()
            {
                self.confirm = Some(Action::Install(path));
            }
            ui.separator();
            if let Some(action) =
                crate::presets::menu_button(ui, crate::presets::Tab::Updates)
            {
                match crate::presets::resolve(action, crate::presets::Tab::Updates, self.preset_section())
                {
                    crate::presets::Resolved::Apply(section) => {
                        let text = self.apply_section(&section);
                        crate::logging::info(text.clone());
                        self.result = Some(text);
                        self.fresh = true;
                    }
                    crate::presets::Resolved::Say(text) => {
                        crate::logging::info(text.clone());
                        self.result = Some(text);
                        self.fresh = true;
                    }
                }
            }
            ui.checkbox(&mut self.dry_run, dism_rules::tr!("только план"))
                .on_hover_text(dism_rules::tr!("Показать команды, ничего не меняя"));
            ui.checkbox(&mut self.show_log, dism_rules::tr!("Журнал"))
                .on_hover_text(dism_rules::tr!("Показать команды и их вывод под списком"));
        });
    }

    /// Current state as a preset section: ticked KBs and all the rest as «keep».
    pub fn preset_section(&self) -> crate::presets::Section {
        use crate::presets::Section;
        let mut section = Section::new(crate::presets::Tab::Updates);
        for row in &self.rows {
            if self.selected.contains(&row.kb) {
                section.ticks.push(row.kb.clone());
            } else {
                section.keeps.push(row.kb.clone());
            }
        }
        section
    }

    /// Apply a preset section: tick the listed KBs, untick the «kept» ones, and
    /// in white-list mode tick every update the list does not mention.
    pub fn apply_section(&mut self, section: &crate::presets::Section) -> String {
        if !self.loaded {
            return dism_rules::tr!("список обновлений ещё не загружен — откройте вкладку и повторите").to_string();
        }
        let mut changed = 0usize;
        let mut missed = 0usize;
        for row in &self.rows {
            match section.decides(&row.kb) {
                Some(true) => {
                    if self.selected.insert(row.kb.clone()) {
                        changed += 1;
                    }
                }
                Some(false) => {
                    if self.selected.remove(&row.kb) {
                        changed += 1;
                    }
                }
                None => {}
            }
        }
        for name in section.ticks.iter().chain(section.keeps.iter()) {
            if !self.rows.iter().any(|r| r.kb.eq_ignore_ascii_case(name.trim())) {
                missed += 1;
            }
        }
        dism_rules::tf!("набор применён: изменено {0}, не найдено {1} ({2})", format!("{:}", changed), format!("{:}", missed), format!("{:}", section.mode.title()))
    }

    /// Fixed-height status line, so the list does not jump when it changes.    /// Fixed-height status line, so the list does not jump when it changes.
    fn status_line(&mut self, ui: &mut egui::Ui) {
        let mut text = String::new();
        if let Some(src) = self.source {
            text.push_str(&dism_rules::tf!("источник: {0}   уникальных: {1}   пакетов: {2}   за {3} мс", format!("{:}", src.label()), format!("{:}", self.rows.len()), format!("{:}", self.packages), format!("{:}", self.elapsed_ms)));
        }
        if let Some(result) = &self.result {
            if !text.is_empty() {
                text.push_str("   ·   ");
            }
            text.push_str(result);
        }
        let warn = self
            .result
            .as_deref()
            .map(|r| r.starts_with(dism_rules::tr!("успешно:")) && !r.contains(dism_rules::tr!("ошибок: 0")))
            .unwrap_or(false);
        ui.allocate_ui(egui::vec2(ui.available_width(), 18.0), |ui| {
            if !text.is_empty() {
                let rich = RichText::new(text).small();
                ui.label(if warn {
                    rich.color(crate::theme::current().warn)
                } else {
                    rich.color(crate::theme::muted())
                });
            }
        });
    }

    fn error_block(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.label(
            RichText::new(dism_rules::tr!("Список обновлений недоступен"))
                .color(crate::theme::current().danger)
                .strong(),
        );
        if let Some(err) = &self.error {
            ui.label(RichText::new(err).monospace().small());
        }
        ui.add_space(6.0);
        ui.label(
            RichText::new(
                dism_rules::tr!("Пробовались DISM API и реестр хранилища компонентов (CBS). Если недоступны оба, история обновлений не читается — остальные вкладки работают."),
            )
            .small()
            .color(crate::theme::muted()),
        );
    }

    fn log_panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.show_log, dism_rules::tr!("Журнал выполнения"));
            if self.running() {
                let (done, total) = self.progress;
                if total > 0 {
                    ui.add(
                        egui::ProgressBar::new(done as f32 / total as f32)
                            .desired_width(220.0)
                            .text(dism_rules::tf!("{0} из {1}", format!("{:}", done), format!("{:}", total))),
                    );
                } else {
                    ui.spinner();
                }
                // The stop button goes before the elapsed counter: the counter
                // grows every second and would otherwise move the button away
                // from under the user's cursor.
                if ui
                    .button(dism_rules::tr!("Остановить"))
                    .on_hover_text(dism_rules::tr!("Прервать текущую операцию"))
                    .clicked()
                {
                    self.cancel.store(true, Ordering::Relaxed);
                    crate::logging::warn(dism_rules::tr!("обновления: запрошена остановка"));
                }
                if let Some(started) = self.started {
                    ui.label(
                        RichText::new(dism_rules::tf!("{0} с", format!("{:.0}", started.elapsed().as_secs_f32())))
                            .small()
                            .color(crate::theme::muted()),
                    );
                }
            }
            if !self.log.is_empty() && ui.button(dism_rules::tr!("Очистить")).clicked() {
                self.log.clear();
            }
        });
        egui::ScrollArea::vertical()
            .max_height(138.0)
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                if self.log.is_empty() {
                    ui.label(
                        RichText::new(dism_rules::tr!("здесь появятся команды и их вывод"))
                            .small()
                            .color(crate::theme::muted()),
                    );
                }
                for line in &self.log {
                    let p = crate::theme::current();
                    let rich = RichText::new(line).monospace().small();
                    ui.label(if line.starts_with('>') {
                        rich.color(p.info)
                    } else if line.contains("Error") || line.contains(dism_rules::tr!("ошибка")) {
                        rich.color(p.danger)
                    } else {
                        rich
                    });
                }
            });
    }

    fn confirm_dialog(&mut self, ctx: &egui::Context) {
        use crate::confirm_dialog::Answer;
        let Some(action) = self.confirm.clone() else {
            return;
        };
        // The question is built from the frozen action, and the shared window
        // decides how it closes: Escape or the cross always mean «Отмена».
        let mut dialog = match &action {
            Action::Remove(items) => {
                let mut kbs: Vec<String> = items.iter().map(|(kb, _)| kb.clone()).collect();
                kbs.dedup();
                let count = items.len();
                let mut dialog = crate::confirm_dialog::Dialog::new(
                    dism_rules::tr!("Подтверждение"),
                    dism_rules::tr!("Удалить обновления?"),
                    if self.dry_run { dism_rules::tr!("Показать") } else { dism_rules::tr!("Выполнить") },
                )
                .fact(format!(
                    "{} {}, {} {}:",
                    count,
                    updates::plural(count, dism_rules::tr!("пакет"), dism_rules::tr!("пакета"), dism_rules::tr!("пакетов")),
                    kbs.len(),
                    updates::plural(kbs.len(), dism_rules::tr!("обновление"), dism_rules::tr!("обновления"), dism_rules::tr!("обновлений"))
                ))
                .note(
                    dism_rules::tr!("После удаления может потребоваться перезагрузка. Откатить удалённое обновление можно только повторной установкой из файла .msu."),
                );
                for kb in &kbs {
                    dialog.targets.push(kb.clone());
                }
                dialog
            }
            Action::Install(path) => crate::confirm_dialog::Dialog::new(
                dism_rules::tr!("Подтверждение"),
                dism_rules::tr!("Установить обновление?"),
                if self.dry_run { dism_rules::tr!("Показать") } else { dism_rules::tr!("Выполнить") },
            )
            .target(path.display().to_string())
            .note(
                dism_rules::tr!("Компоненты устанавливаются из файла; для .msu программа сначала распакует архив."),
            ),
        };
        if self.dry_run {
            dialog
                .facts
                .push(dism_rules::tr!("Режим «только план»: изменения не вносятся.").to_string());
        }
        match crate::confirm_dialog::ask(ctx, &dialog) {
            Some(Answer::Confirmed) => {
                self.confirm = None;
                // The list is agreed; the support window comes first.
                self.pending_start = Some(action);
                self.gate.begin(ctx.input(|input| input.time));
                ctx.request_repaint();
            }
            Some(Answer::Cancelled) => self.confirm = None,
            None => {}
        }
    }

    /// Draw the support window for a confirmed action; start it on «ОК».
    pub fn support_window(&mut self, ctx: &egui::Context) {
        if let crate::support::GateStep::Allowed(action) =
            crate::support::step_gate(ctx, &mut self.gate, &mut self.pending_start)
        {
            self.start(action);
        }
    }
}

/// DISM prints «22.06.2026 4:19» and the registry «2026-06-22 04:19»; both are
/// turned into one number, so sorting by the date column is correct.
fn date_key(text: Option<&str>) -> Option<u64> {
    let (y, m, d, h, mi) = parse_date(text?)?;
    Some(
        y as u64 * 100_000_000
            + m as u64 * 1_000_000
            + d as u64 * 10_000
            + h as u64 * 100
            + mi as u64,
    )
}

/// The same date written one way: «22.06.2026 04:19».
fn date_text(text: &str) -> String {
    match parse_date(text) {
        Some((y, m, d, h, mi)) => format!("{d:02}.{m:02}.{y} {h:02}:{mi:02}"),
        None => text.to_string(),
    }
}

fn parse_date(text: &str) -> Option<(i64, u32, u32, u32, u32)> {
    let text = text.trim();
    let mut parts = text.split_whitespace();
    let date = parts.next()?;
    let time = parts.next().unwrap_or("");
    let (y, m, d) = if date.contains('-') {
        let mut it = date.split('-');
        (
            it.next()?.parse().ok()?,
            it.next()?.parse().ok()?,
            it.next()?.parse().ok()?,
        )
    } else if date.contains('.') {
        let mut it = date.split('.');
        let d: u32 = it.next()?.parse().ok()?;
        let m: u32 = it.next()?.parse().ok()?;
        let y: i64 = it.next()?.parse().ok()?;
        (y, m, d)
    } else if date.len() == 8 && date.chars().all(|c| c.is_ascii_digit()) {
        (
            date[0..4].parse().ok()?,
            date[4..6].parse().ok()?,
            date[6..8].parse().ok()?,
        )
    } else {
        return None;
    };
    let (h, mi) = if time.contains(':') {
        let mut it = time.split(':');
        let h: u32 = it.next()?.trim().parse().ok()?;
        let mi: u32 = it.next()?.trim().parse().ok()?;
        (h, mi)
    } else {
        (0, 0)
    };
    if !(1600..=9999).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some((y, m, d, h, mi))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_from_dism_and_registry_compare_equal() {
        let a = date_key(Some("22.06.2026 4:19")).unwrap();
        let b = date_key(Some("2026-06-22 04:19")).unwrap();
        assert_eq!(a, b);
        assert_eq!(date_text("2026-06-22 04:19"), "22.06.2026 04:19");
        assert_eq!(date_text("22.06.2026 4:19"), "22.06.2026 04:19");
    }

    #[test]
    fn later_dates_sort_after_earlier_ones() {
        let older = date_key(Some("08.09.2022 3:01")).unwrap();
        let newer = date_key(Some("22.06.2026 4:19")).unwrap();
        assert!(older < newer, "2022 год должен идти раньше 2026");
    }

    #[test]
    fn unknown_date_is_skipped() {
        assert!(date_key(None).is_none());
        assert!(date_key(Some("—")).is_none());
        assert_eq!(date_text("—"), "—");
    }
}
