//! "Компоненты" tab: Windows features and optional capabilities, with enable and
//! disable.
//!
//! Same shape as the updates tab on purpose: a list, tick marks, one button that
//! opens a confirmation, and a background thread that streams what `dism.exe`
//! prints. Changing a feature is a system change, so nothing happens on a single
//! click.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;

use eframe::egui;
use egui::{Color32, RichText};

use dism_rules::dism_cli::{self, Summary};
use dism_rules::features::{self, Item, Source, State};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Features,
    Capabilities,
}

impl Kind {
    fn title(self) -> &'static str {
        match self {
            Kind::Features => dism_rules::tr!("компонент"),
            Kind::Capabilities => dism_rules::tr!("возможность"),
        }
    }
}

/// What the user asked to do, waiting for confirmation.
#[derive(Debug, Clone)]
struct Action {
    names: Vec<String>,
    enable: bool,
    kind: Kind,
}

enum JobEvent {
    Event(dism_cli::Event),
    Done(Result<Summary, String>),
}

pub struct FeaturesView {
    kind: Kind,
    items: Vec<Item>,
    source: Option<Source>,
    error: Option<String>,
    filter: String,
    loaded: bool,
    elapsed_ms: u128,
    /// Names ticked by the user.
    selected: HashSet<String>,
    dry_run: bool,
    confirm: Option<Action>,
    /// Confirmed action waiting behind the support window.
    pending_start: Option<Action>,
    gate: crate::support::Gate,
    job: Option<Receiver<JobEvent>>,
    /// List request that runs in the background.
    listing: Option<(Kind, Receiver<Result<(Vec<Item>, Source), String>>)>,
    /// When the list request started, for the elapsed time in the status line.
    list_started: Option<std::time::Instant>,
    cancel: Arc<AtomicBool>,
    started: Option<std::time::Instant>,
    progress: (usize, usize),
    log: Vec<String>,
    show_log: bool,
    result: Option<String>,
    /// Row whose details are shown on the right.
    focus: Option<String>,
    /// Which column the list is sorted by.
    sort: crate::rowlist::Sort,
    fresh: bool,
}

impl Default for FeaturesView {
    fn default() -> Self {
        FeaturesView {
            kind: Kind::Features,
            items: Vec::new(),
            source: None,
            error: None,
            filter: String::new(),
            loaded: false,
            elapsed_ms: 0,
            selected: HashSet::new(),
            dry_run: false,
            confirm: None,
            pending_start: None,
            gate: crate::support::Gate::default(),
            job: None,
            listing: None,
            list_started: None,
            cancel: Arc::new(AtomicBool::new(false)),
            started: None,
            progress: (0, 0),
            log: Vec::new(),
            show_log: false,
            result: None,
            focus: None,
            sort: crate::rowlist::Sort::default(),
            fresh: false,
        }
    }
}

impl FeaturesView {
    /// Start loading the list in the background.
    ///
    /// `dism.exe /get-features` sometimes takes minutes (it retries a busy
    /// servicing stack), and doing that on the UI thread freezes the window.
    fn reload(&mut self) {
        if self.listing.is_some() {
            return;
        }
        let kind = self.kind;
        let (tx, rx) = channel::<Result<(Vec<Item>, Source), String>>();
        self.listing = Some((kind, rx));
        self.list_started = Some(std::time::Instant::now());
        std::thread::Builder::new()
            .name("dism-features-list".into())
            .spawn(move || {
                let result = match kind {
                    Kind::Features => features::features(),
                    Kind::Capabilities => features::capabilities(),
                };
                let _ = tx.send(result);
            })
            .ok();
    }

    /// Pick up the list when the background loader finishes.
    fn poll_listing(&mut self) -> bool {
        let Some((kind, rx)) = &self.listing else {
            return false;
        };
        let kind = *kind;
        match rx.try_recv() {
            Ok(result) => {
                self.elapsed_ms = self
                    .list_started
                    .map(|s| s.elapsed().as_millis())
                    .unwrap_or(0);
                if kind != self.kind {
                    // The user switched to the other kind while this was in
                    // flight. Publishing it would put features under the
                    // «возможности» heading and let the buttons send the wrong
                    // command, so the answer is dropped and the current kind is
                    // requested again.
                    crate::logging::info(
                        dism_rules::tr!("список устарел: вид вкладки сменился, запрос повторён").to_string(),
                    );
                    self.listing = None;
                    self.reload();
                    return true;
                }
                match result {
                    Ok((items, source)) => {
                        let (total, enabled, pending) = features::summary(&items);
                        let known: HashSet<String> = items.iter().map(|i| i.name.clone()).collect();
                        self.selected.retain(|name| known.contains(name));
                        self.items = items;
                        self.source = Some(source);
                        self.error = None;
                        crate::logging::info(dism_rules::tf!("компоненты ({0}): всего {1}, включено {2}, в ожидании {3}, источник {4}, за {5} мс", format!("{:}", match kind {
                                Kind::Features => dism_rules::tr!("компоненты"),
                                Kind::Capabilities => dism_rules::tr!("возможности"),
                            }), format!("{:}", total), format!("{:}", enabled), format!("{:}", pending), format!("{:}", source.label()), format!("{:}", self.elapsed_ms)));
                    }
                    Err(e) => {
                        self.items.clear();
                        self.source = None;
                        self.error = Some(e.clone());
                        crate::logging::warn(dism_rules::tf!("DISM недоступен: {0}", format!("{:}", e)));
                    }
                }
                self.loaded = true;
                self.listing = None;
                return true;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => return false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.error = Some(dism_rules::tr!("поток загрузки списка завершился неожиданно").to_string());
                self.listing = None;
                self.loaded = true;
                return true;
            }
        }
    }

    /// Is anything happening on this tab (listing or a change)?
    pub fn is_busy(&self) -> bool {
        self.listing_busy() || self.running()
    }

    /// Is a question or the voluntary support window drawn above this tab?
    pub fn window_open(&self) -> bool {
        self.confirm.is_some() || self.gate.active()
    }

    fn listing_busy(&self) -> bool {
        self.listing.is_some()
    }

    fn running(&self) -> bool {
        self.job.is_some()
    }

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
        crate::logging::info(format!(
            "{}: {} {} {}",
            match action.kind {
                Kind::Features => dism_rules::tr!("компоненты"),
                Kind::Capabilities => dism_rules::tr!("возможности"),
            },
            if action.enable { dism_rules::tr!("включение") } else { dism_rules::tr!("отключение") },
            action.names.len(),
            if dry_run { dism_rules::tr!("(только план)") } else { "" }
        ));
        std::thread::Builder::new()
            .name("dism-features".into())
            .spawn(move || {
                let sender = tx.clone();
                let mut log = move |event: dism_cli::Event| {
                    let _ = sender.send(JobEvent::Event(event));
                };
                let summary = match action.kind {
                    Kind::Features => dism_cli::apply_features(
                        &action.names,
                        action.enable,
                        dry_run,
                        &cancel,
                        &mut log,
                    ),
                    Kind::Capabilities => dism_cli::apply_capabilities(
                        &action.names,
                        action.enable,
                        dry_run,
                        &cancel,
                        &mut log,
                    ),
                };
                let _ = tx.send(JobEvent::Done(Ok(summary)));
            })
            .ok();
    }

    fn poll(&mut self) -> bool {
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
                        dism_cli::Event::Command(text) => self.log.push(format!("> {text}")),
                        dism_cli::Event::Output(line) => {
                            if dism_cli::parse_percent(&line).is_none() {
                                self.log.push(line);
                            }
                        }
                        dism_cli::Event::Note(text) => self.log.push(text),
                        dism_cli::Event::Progress { done, total } => {
                            self.progress = (done, total)
                        }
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
                            crate::logging::info(dism_rules::tf!("компоненты: {0}", format!("{:}", summary.text())));
                            for error in &summary.errors {
                                crate::logging::warn(format!("  {error}"));
                                self.log.push(dism_rules::tf!("ошибка: {0}", format!("{:}", error)));
                            }
                            if summary.reboot {
                                self.log.push(
                                    dism_rules::tr!("нужна перезагрузка, чтобы изменения вступили в силу").into(),
                                );
                            }
                        }
                        Err(e) => {
                            self.result = Some(dism_rules::tf!("ошибка: {0}", format!("{:}", e)));
                            self.fresh = true;
                            crate::logging::warn(dism_rules::tf!("компоненты: {0}", format!("{:}", e)));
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

    /// Collect finished background work without drawing anything.
    ///
    /// The window calls this for every tab, not only the visible one: otherwise a
    /// list or a change that finished while another tab was open would stay
    /// "running" until the user came back, and the window-wide rule "one
    /// operation at a time" would keep everything else disabled.
    pub fn poll_background(&mut self, ctx: &egui::Context) {
        if self.poll_listing() {
            ctx.request_repaint();
        }
        if self.poll() {
            ctx.request_repaint();
        }
        if self.listing_busy() || self.running() {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if !self.loaded && !self.listing_busy() {
            self.reload();
        }
        self.poll_background(ctx);

        self.toolbar(ui);
        self.status_line(ui);
        ui.separator();

        if self.error.is_some() {
            self.error_block(ui);
            return;
        }

        let needle = self.filter.trim().to_lowercase();
        let mut visible: Vec<usize> = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, i)| needle.is_empty() || i.name.to_lowercase().contains(&needle))
            .map(|(i, _)| i)
            .collect();

        let height = (ui.available_height() - if self.show_log { 240.0 } else { 8.0 }).max(80.0);
        let mut toggled: Option<String> = None;
        let titles = [dism_rules::tf!("Компонент ({0} всего)", format!("{:}", visible.len())), dism_rules::tr!("Состояние").to_string()];
        if let Some(column) = self.sort.column() {
            let order = self.sort.order();
            let items = &self.items;
            visible.sort_by(|&a, &b| {
                let (x, y) = (&items[a], &items[b]);
                match column {
                    1 => order.text(x.state.label(), y.state.label()),
                    _ => order.text(&x.name, &y.name),
                }
            });
        }
        // Bound the whole two-pane row to `height`: an unbounded `ui.separator`
        // in a horizontal layout takes the full panel height, which used to push
        // the log panel below the window and leave a blank strip under the list.
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), height),
            egui::Layout::left_to_right(egui::Align::Min),
            |ui| {
        ui.horizontal_top(|ui| {
            let list_w = (ui.available_width() * 0.62).max(420.0);
            ui.allocate_ui_with_layout(
                egui::vec2(list_w, height),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    if let Some(column) = crate::rowlist::header_sorted(
                        ui,
                        &[titles[0].as_str(), titles[1].as_str()],
                        &[1.4],
                        true,
                        2,
                        &self.sort,
                    ) {
                        self.sort.toggle(column);
                    }
                    egui::ScrollArea::vertical()
                        .id_salt("features_list")
                        .auto_shrink([false, false])
                        .max_height(height)
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            for index in visible {
                                let item = &self.items[index];
                                let on = self.selected.contains(&item.name);
                                let state_text = item.state.label().to_string();
                                let cells = [crate::rowlist::Cell {
                                    text: &state_text,
                                    colour: colour_for(&item.state, ui.visuals()),
                                    share: 1.4,
                                }];
                                let spec = crate::rowlist::RowSpec {
                                    checkbox: Some(on),
                                    selected: self.focus.as_deref() == Some(item.name.as_str()),
                                    name: &item.name,
                                    name_colour: ui.visuals().text_color(),
                                    cells: &cells,
                                    enabled: true,
                                    name_share: None,
                                };
                                let resp = crate::rowlist::row(ui, &spec);
                                match crate::rowlist::hit(ui, &resp, true) {
                                    crate::rowlist::RowHit::Select => {
                                        self.focus = Some(item.name.clone())
                                    }
                                    crate::rowlist::RowHit::Toggle => {
                                        toggled = Some(item.name.clone())
                                    }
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
                        .id_salt("features_details")
                        .auto_shrink([false, false])
                        .show(ui, |ui| self.details_ui(ui));
                },
            );
        });
            },
        );
        if let Some(name) = toggled {
            if !self.selected.remove(&name) {
                self.selected.insert(name);
            }
        }

        if self.show_log {
            ui.separator();
            self.log_panel(ui);
        }

        self.confirm_dialog(ctx);
    }

    /// Right-hand pane: what the picked component is and what a change does.
    fn details_ui(&mut self, ui: &mut egui::Ui) {
        use crate::rowlist::{detail, detail_mono, no_selection};
        let Some(name) = self.focus.as_deref() else {
            no_selection(ui, dism_rules::tr!("Выберите компонент слева, чтобы увидеть подробности"));
            return;
        };
        let Some(item) = self.items.iter().find(|i| i.name == name) else {
            no_selection(ui, dism_rules::tr!("Компонент пропал из списка — нажмите «Обновить»"));
            return;
        };
        ui.heading(&item.name);
        ui.add_space(4.0);
        detail(ui, dism_rules::tr!("состояние:"), item.state.label());
        detail(ui, dism_rules::tr!("вид:"), self.kind.title());
        if let Some(src) = self.source {
            detail(ui, dism_rules::tr!("источник списка:"), src.label());
        }
        ui.add_space(6.0);
        let hint = match item.state {
            dism_rules::features::State::Enabled => {
                dism_rules::tr!("Включён: кнопка «Отключить» уберёт его из системы (может потребоваться перезагрузка).")
            }
            dism_rules::features::State::Disabled => {
                dism_rules::tr!("Отключён: кнопка «Включить» вернёт его, если файлы компонента на месте.")
            }
            dism_rules::features::State::NotPresent => {
                dism_rules::tr!("Не установлен и файлов нет — сначала нужны исходники установки Windows.")
            }
            dism_rules::features::State::PayloadRemoved => {
                dism_rules::tr!("Включён, но файлы удалены — включение потребует источника установки Windows.")
            }
            _ => dism_rules::tr!("Состояние меняется в процессе — дождитесь окончания операции или перезагрузки."),
        };
        ui.label(egui::RichText::new(hint).small());
        ui.add_space(6.0);
        detail_mono(
            ui,
            dism_rules::tr!("команда:"),
            &format!(
                "dism /online /{} /featurename:{}",
                if matches!(item.state, dism_rules::features::State::Enabled) {
                    "disable-feature"
                } else {
                    "enable-feature"
                },
                item.name
            ),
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
            let mut changed = false;
            if ui
                .selectable_label(self.kind == Kind::Features, dism_rules::tr!("Компоненты Windows"))
                .clicked()
                && self.kind != Kind::Features
            {
                self.kind = Kind::Features;
                self.selected.clear();
                changed = true;
            }
            if ui
                .selectable_label(self.kind == Kind::Capabilities, dism_rules::tr!("Дополнительные возможности"))
                .clicked()
                && self.kind != Kind::Capabilities
            {
                self.kind = Kind::Capabilities;
                self.selected.clear();
                changed = true;
            }
            ui.separator();
            if ui
                .add_enabled(!self.running() && !self.listing_busy(), egui::Button::new(dism_rules::tr!("Обновить")))
                .clicked()
            {
                changed = true;
            }
            ui.add(
                egui::TextEdit::singleline(&mut self.filter)
                    .hint_text(dism_rules::tr!("фильтр по имени"))
                    .desired_width(220.0),
            );
            if changed {
                self.reload();
            }
        });

        ui.horizontal(|ui| {
            let count = self.selected.len();
            let enable_label = if count > 0 {
                dism_rules::tf!("Включить ({0})", format!("{:}", count))
            } else {
                dism_rules::tr!("Включить").to_string()
            };
            let disable_label = if count > 0 {
                dism_rules::tf!("Отключить ({0})", format!("{:}", count))
            } else {
                dism_rules::tr!("Отключить").to_string()
            };
            let can = count > 0 && !self.running() && !self.listing_busy();
            if ui
                .add_enabled(can, egui::Button::new(enable_label))
                .on_hover_text(dism_rules::tr!("Включить отмеченные компоненты"))
                .clicked()
            {
                self.confirm = Some(Action {
                    names: self.sorted_selection(),
                    enable: true,
                    kind: self.kind,
                });
            }
            let p = crate::theme::current();
            if ui
                .add_enabled(
                    can,
                    egui::Button::new(
                        RichText::new(disable_label).color(if can { p.on_danger } else { p.text }),
                    )
                    .fill(if can { p.danger_fill } else { Color32::TRANSPARENT }),
                )
                .on_hover_text(dism_rules::tr!("Отключить отмеченные компоненты"))
                .clicked()
            {
                self.confirm = Some(Action {
                    names: self.sorted_selection(),
                    enable: false,
                    kind: self.kind,
                });
            }
            if ui.button(dism_rules::tr!("Отметить включённые")).clicked() {
                let needle = self.filter.trim().to_lowercase();
                for item in &self.items {
                    if item.state.is_on()
                        && (needle.is_empty() || item.name.to_lowercase().contains(&needle))
                    {
                        self.selected.insert(item.name.clone());
                    }
                }
            }
            if count > 0 && ui.button(dism_rules::tr!("Снять всё")).clicked() {
                self.selected.clear();
            }
            ui.separator();
            if let Some(action) =
                crate::presets::menu_button(ui, crate::presets::Tab::Features)
            {
                match crate::presets::resolve(action, crate::presets::Tab::Features, self.preset_section())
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

    fn sorted_selection(&self) -> Vec<String> {
        let mut names: Vec<String> = self.selected.iter().cloned().collect();
        names.sort();
        names
    }

    /// Current state as a preset section: ticked components and the rest.
    pub fn preset_section(&self) -> crate::presets::Section {
        use crate::presets::Section;
        let mut section = Section::new(crate::presets::Tab::Features);
        for item in &self.items {
            if self.selected.contains(&item.name) {
                section.ticks.push(item.name.clone());
            } else {
                section.keeps.push(item.name.clone());
            }
        }
        section
    }

    /// Apply a preset section to the tick marks of the current list.
    pub fn apply_section(&mut self, section: &crate::presets::Section) -> String {
        if !self.loaded {
            return dism_rules::tr!("список компонентов ещё не загружен — откройте вкладку и повторите").to_string();
        }
        let mut changed = 0usize;
        let mut missed = 0usize;
        for item in &self.items {
            match section.decides(&item.name) {
                Some(true) => {
                    if self.selected.insert(item.name.clone()) {
                        changed += 1;
                    }
                }
                Some(false) => {
                    if self.selected.remove(&item.name) {
                        changed += 1;
                    }
                }
                None => {}
            }
        }
        for name in section.ticks.iter().chain(section.keeps.iter()) {
            if !self.items.iter().any(|i| i.name.eq_ignore_ascii_case(name.trim())) {
                missed += 1;
            }
        }
        dism_rules::tf!("набор применён: изменено {0}, не найдено {1} ({2})", format!("{:}", changed), format!("{:}", missed), format!("{:}", section.mode.title()))
    }

    /// Fixed-height status line, so the list does not jump when it changes.
    fn status_line(&mut self, ui: &mut egui::Ui) {
        let mut text = String::new();
        if let Some(source) = self.source {
            let (total, enabled, pending) = features::summary(&self.items);
            text.push_str(&dism_rules::tf!("источник: {0}   всего: {1}   включено: {2}   в ожидании: {3}   за {4} мс", format!("{:}", source.label()), format!("{:}", total), format!("{:}", enabled), format!("{:}", pending), format!("{:}", self.elapsed_ms)));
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
            RichText::new(dism_rules::tr!("DISM недоступен на этой системе"))
                .color(crate::theme::current().danger)
                .strong(),
        );
        if let Some(err) = &self.error {
            ui.label(RichText::new(err).monospace().small());
        }
        ui.add_space(6.0);
        ui.label(
            RichText::new(
                dism_rules::tr!("Список читается командой dism /online /get-features, а если она не отвечает — через DismApi.dll. Когда не работает ни то, ни другое, вкладка показывает причину, а остальные вкладки продолжают работать."),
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
                if ui
                    .button(dism_rules::tr!("Остановить"))
                    .on_hover_text(dism_rules::tr!("Прервать текущую операцию"))
                    .clicked()
                {
                    self.cancel.store(true, Ordering::Relaxed);
                    crate::logging::warn(dism_rules::tr!("компоненты: запрошена остановка"));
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
        let verb = if self.dry_run { dism_rules::tr!("Показать") } else { dism_rules::tr!("Выполнить") };
        let mut dialog = crate::confirm_dialog::Dialog::new(
            dism_rules::tr!("Подтверждение"),
            if action.enable {
                dism_rules::tf!("Включить {0}?", format!("{:}", action.kind.title()))
            } else {
                dism_rules::tf!("Отключить {0}?", format!("{:}", action.kind.title()))
            },
            verb,
        )
        .fact(format!(
            "{} {}:",
            action.names.len(),
            dism_cli::plural(
                action.names.len(),
                action.kind.title(),
                if action.kind == Kind::Features {
                    dism_rules::tr!("компонента")
                } else {
                    dism_rules::tr!("возможности")
                },
                if action.kind == Kind::Features {
                    dism_rules::tr!("компонентов")
                } else {
                    dism_rules::tr!("возможностей")
                }
            )
        ))
        .note(if action.enable {
            dism_rules::tr!("Компонент может занять место на диске; иногда нужен источник файлов и перезагрузка.")
        } else {
            dism_rules::tr!("Отключение убирает роль или средство из системы; понадобится перезагрузка.")
        });
        for name in &action.names {
            dialog.targets.push(name.clone());
        }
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

fn colour_for(state: &State, visuals: &egui::Visuals) -> Color32 {
    let p = crate::theme::of(visuals);
    match state {
        State::Enabled => p.ok,
        State::EnablePending | State::DisablePending => p.warn,
        State::Disabled | State::NotPresent => p.faint,
        State::PayloadRemoved => p.warn,
        State::Unknown(_) => p.muted,
    }
}
