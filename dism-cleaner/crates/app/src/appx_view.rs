//! "Приложения Appx" tab: installed packages and provisioned ones.
//!
//! Two lists share one window: what is installed for the accounts on this machine,
//! and what Windows installs into every new account (the provisioned packages).
//! Removal works in three modes — current user, all users, and out of the image —
//! and, like the other tabs, goes through a confirmation and a background job.

use std::collections::HashSet;

use eframe::egui;
use egui::{Color32, RichText};

use dism_rules::appx::{self, AppxPackage, Provisioned, RemoveMode, Source};
use dism_rules::dism_cli::{self, Summary};

use crate::job::Job;

/// Result of a background listing.
enum Listing {
    Installed(Vec<AppxPackage>, Source),
    Provisioned(Vec<Provisioned>),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Installed,
    Provisioned,
}

/// What the user asked to remove, waiting for confirmation.
#[derive(Debug, Clone)]
struct Action {
    full_names: Vec<String>,
    mode: RemoveMode,
    /// Warnings to show in the dialog, one line each.
    warnings: Vec<String>,
}

pub struct AppxView {
    kind: Kind,
    items: Vec<AppxPackage>,
    provisioned: Vec<Provisioned>,
    source: Option<Source>,
    error: Option<String>,
    filter: String,
    loaded: bool,
    elapsed_ms: u128,
    /// Full names ticked by the user.
    selected: HashSet<String>,
    mode: RemoveMode,
    dry_run: bool,
    confirm: Option<Action>,
    /// Confirmed action waiting behind the support window.
    pending_start: Option<Action>,
    gate: crate::support::Gate,
    job: Job,
    /// Background list request: which list and where to get it.
    listing: Option<(Kind, std::sync::mpsc::Receiver<Result<Listing, String>>)>,
    list_started: Option<std::time::Instant>,
    log: Vec<String>,
    show_log: bool,
    result: Option<String>,
    /// Row whose details are shown on the right.
    focus: Option<String>,
    /// Which column each list is sorted by.
    sort: crate::rowlist::Sort,
    sort_provisioned: crate::rowlist::Sort,
    fresh: bool,
}

impl Default for AppxView {
    fn default() -> Self {
        AppxView {
            kind: Kind::Installed,
            items: Vec::new(),
            provisioned: Vec::new(),
            source: None,
            error: None,
            filter: String::new(),
            loaded: false,
            elapsed_ms: 0,
            selected: HashSet::new(),
            mode: RemoveMode::CurrentUser,
            dry_run: false,
            confirm: None,
            pending_start: None,
            gate: crate::support::Gate::default(),
            job: Job::default(),
            listing: None,
            list_started: None,
            log: Vec::new(),
            show_log: false,
            result: None,
            focus: None,
            sort: crate::rowlist::Sort::default(),
            sort_provisioned: crate::rowlist::Sort::default(),
            fresh: false,
        }
    }
}

impl AppxView {
    /// Start loading the list in the background.
    ///
    /// `Get-AppxProvisionedPackage` can take minutes on a busy machine, and doing
    /// that on the UI thread freezes the window and swallows clicks.
    fn reload(&mut self) {
        if self.listing.is_some() {
            return;
        }
        let kind = self.kind;
        let (tx, rx) = std::sync::mpsc::channel();
        self.listing = Some((kind, rx));
        self.list_started = Some(std::time::Instant::now());
        std::thread::Builder::new()
            .name("appx-list".into())
            .spawn(move || {
                let result = match kind {
                    Kind::Installed => appx::list_with_source(false)
                        .map(|(items, source)| Listing::Installed(items, source)),
                    Kind::Provisioned => {
                        appx::list_provisioned().map(Listing::Provisioned)
                    }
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
            Ok(Ok(listing)) => {
                self.elapsed_ms = self
                    .list_started
                    .map(|s| s.elapsed().as_millis())
                    .unwrap_or(0);
                // The answer is only useful if it belongs to the kind that is
                // shown now: an installed-package list under the "provisioned"
                // heading would offer rows the buttons cannot act on.
                let matches_kind = matches!(
                    (&listing, kind),
                    (Listing::Installed(..), Kind::Installed)
                        | (Listing::Provisioned(..), Kind::Provisioned)
                );
                if !matches_kind {
                    crate::logging::info(
                        dism_rules::tr!("список Appx устарел: вид вкладки сменился, запрос повторён").to_string(),
                    );
                    self.listing = None;
                    self.reload();
                    return true;
                }
                match listing {
                    Listing::Installed(items, source) => {
                        let deps = items.iter().filter(|i| i.is_framework).count();
                        self.items = items;
                        self.source = Some(source);
                        self.error = None;
                        crate::logging::info(dism_rules::tf!("appx: {0} пакетов, зависимостей {1} (источник {2}), за {3} мс", format!("{:}", self.items.len()), format!("{:}", deps), format!("{:}", source.label()), format!("{:}", self.elapsed_ms)));
                    }
                    Listing::Provisioned(items) => {
                        self.provisioned = items;
                        self.source = None;
                        self.error = None;
                        crate::logging::info(dism_rules::tf!("appx: {0} предустановленных пакетов, за {1} мс", format!("{:}", self.provisioned.len()), format!("{:}", self.elapsed_ms)));
                    }
                }
                let known: HashSet<String> = match self.kind {
                    Kind::Installed => self.items.iter().map(|i| i.full_name.clone()).collect(),
                    Kind::Provisioned => self
                        .provisioned
                        .iter()
                        .map(|p| p.package_name.clone())
                        .collect(),
                };
                self.selected.retain(|name| known.contains(name));
                self.loaded = true;
                self.listing = None;
                return true;
            }
            Ok(Err(e)) => {
                let what = match kind {
                    Kind::Installed => {
                        self.items.clear();
                        self.source = None;
                        "AppX"
                    }
                    Kind::Provisioned => {
                        self.provisioned.clear();
                        self.source = None;
                        dism_rules::tr!("предустановленные Appx")
                    }
                };
                self.error = Some(e.clone());
                crate::logging::warn(dism_rules::tf!("{0} недоступны: {1}", format!("{:}", what), format!("{:}", e)));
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
        self.listing_busy() || self.job.running()
    }

    /// Is a question or the voluntary support window drawn above this tab?
    pub fn window_open(&self) -> bool {
        self.confirm.is_some() || self.gate.active()
    }

    fn listing_busy(&self) -> bool {
        self.listing.is_some()
    }

    fn start(&mut self, action: Action) {
        if self.job.running() {
            return;
        }
        let mut steps = Vec::new();
        for name in &action.full_names {
            let display = self
                .items
                .iter()
                .find(|i| &i.full_name == name)
                .map(|i| i.name.clone())
                .or_else(|| {
                    self.provisioned
                        .iter()
                        .find(|p| &p.package_name == name)
                        .map(|p| p.title().to_string())
                })
                .unwrap_or_else(|| name.clone());
            match appx::remove_steps(name, &display, action.mode) {
                Ok(mut more) => steps.append(&mut more),
                Err(e) => {
                    self.result = Some(dism_rules::tf!("ошибка: {0}", format!("{:}", e)));
                    self.fresh = true;
                    return;
                }
            }
        }
        let dry_run = self.dry_run;
        self.log.clear();
        self.result = None;
        let count = steps.len();
        crate::logging::info(dism_rules::tf!("appx: удаление {0} пакетов ({1}){2}", format!("{:}", count), format!("{:}", action.mode.label()), format!("{:}", if dry_run { dism_rules::tr!(", только план") } else { "" })));
        self.job.start(move |cancel, log| {
            dism_cli::run_steps(&steps, dry_run, cancel, log)
        });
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
        if self.poll_listing() {
            ctx.request_repaint();
        }
        if self.listing_busy() {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }

        let mut events: Vec<dism_cli::Event> = Vec::new();
        let finished = self.job.poll(&mut |event| events.push(event));
        for event in events {
            match event {
                dism_cli::Event::Command(text) => self.log.push(format!("> {text}")),
                dism_cli::Event::Output(line) => {
                    if dism_cli::parse_percent(&line).is_none() {
                        self.log.push(line);
                    }
                }
                dism_cli::Event::Note(text) => self.log.push(text),
                dism_cli::Event::Progress { .. } => {}
            }
        }
        if self.job.running() {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
        if let Some(result) = finished {
            match result {
                Ok(summary) => {
                    self.result = Some(summary.text());
                    self.fresh = true;
                    crate::logging::info(format!("appx: {}", summary.text()));
                    for error in &summary.errors {
                        crate::logging::warn(format!("  {error}"));
                        self.log.push(dism_rules::tf!("ошибка: {0}", format!("{:}", error)));
                    }
                }
                Err(e) => {
                    self.result = Some(dism_rules::tf!("ошибка: {0}", format!("{:}", e)));
                    self.fresh = true;
                    crate::logging::warn(format!("appx: {e}"));
                }
            }
            self.reload();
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

        let height = (ui.available_height() - if self.show_log { 240.0 } else { 8.0 }).max(80.0);
        match self.kind {
            Kind::Installed => self.installed_list(ui, height),
            Kind::Provisioned => self.provisioned_list(ui, height),
        }

        if self.show_log {
            ui.separator();
            self.log_panel(ui);
        }

        self.confirm_dialog(ctx);
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let mut changed = false;
            if ui
                .selectable_label(self.kind == Kind::Installed, dism_rules::tr!("Установленные"))
                .clicked()
                && self.kind != Kind::Installed
            {
                self.kind = Kind::Installed;
                self.selected.clear();
                changed = true;
            }
            if ui
                .selectable_label(self.kind == Kind::Provisioned, dism_rules::tr!("Предустановленные"))
                .on_hover_text(dism_rules::tr!("Пакеты, которые Windows ставит каждому новому пользователю"))
                .clicked()
                && self.kind != Kind::Provisioned
            {
                self.kind = Kind::Provisioned;
                self.selected.clear();
                changed = true;
            }
            ui.separator();
            if ui
                .add_enabled(!self.job.running(), egui::Button::new(dism_rules::tr!("Обновить")))
                .clicked()
            {
                changed = true;
            }
            ui.add(
                egui::TextEdit::singleline(&mut self.filter)
                    .hint_text(dism_rules::tr!("фильтр по имени"))
                    .desired_width(240.0),
            );
            if changed {
                self.reload();
            }
        });

        ui.horizontal(|ui| {
            let count = self.selected.len();
            let label = if count > 0 {
                dism_rules::tf!("Удалить отмеченные ({0})", format!("{:}", count))
            } else {
                dism_rules::tr!("Удалить отмеченные").to_string()
            };
            let can = count > 0 && !self.job.running();
            let p = crate::theme::current();
            if ui
                .add_enabled(
                    can,
                    // Fixed width: the counter inside the label must not push the
                    // neighbouring buttons sideways between clicks.
                    egui::Button::new(
                        RichText::new(label).color(if can { p.on_danger } else { p.text }),
                    )
                    .min_size(egui::vec2(215.0, 0.0))
                    .fill(if can { p.danger_fill } else { Color32::TRANSPARENT }),
                )
                .clicked()
            {
                self.confirm = Some(self.build_action());
            }
            if count > 0 && ui.button(dism_rules::tr!("Снять всё")).clicked() {
                self.selected.clear();
            }
            if ui
                .button(dism_rules::tr!("Отметить всё"))
                .on_hover_text(dism_rules::tr!("Отметить все пакеты, попавшие в фильтр"))
                .clicked()
            {
                let needle = self.filter.trim().to_lowercase();
                match self.kind {
                    Kind::Installed => {
                        for p in &self.items {
                            if needle.is_empty() || p.name.to_lowercase().contains(&needle) {
                                self.selected.insert(p.full_name.clone());
                            }
                        }
                    }
                    Kind::Provisioned => {
                        for p in &self.provisioned {
                            if needle.is_empty() || p.title().to_lowercase().contains(&needle) {
                                self.selected.insert(p.package_name.clone());
                            }
                        }
                    }
                }
            }
            ui.separator();
            if let Some(action) =
                crate::presets::menu_button(ui, crate::presets::Tab::Appx)
            {
                match crate::presets::resolve(action, crate::presets::Tab::Appx, self.preset_section())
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
            ui.separator();
            // "Only a plan" sits before the mode radios: its position must not
            // move when the mode row appears or disappears.
            ui.checkbox(&mut self.dry_run, dism_rules::tr!("только план"))
                .on_hover_text(dism_rules::tr!("Показать команды, ничего не меняя"));
            ui.checkbox(&mut self.show_log, dism_rules::tr!("Журнал"))
                .on_hover_text(dism_rules::tr!("Показать команды и их вывод под списком"));
            if self.kind == Kind::Installed {
                ui.separator();
                ui.label(RichText::new(dism_rules::tr!("режим:")).small().color(crate::theme::muted()));
                ui.radio_value(
                    &mut self.mode,
                    RemoveMode::CurrentUser,
                    dism_rules::tr!("у текущего пользователя"),
                );
                ui.radio_value(
                    &mut self.mode,
                    RemoveMode::AllUsers,
                    dism_rules::tr!("у всех пользователей"),
                )
                .on_hover_text(dism_rules::tr!("Удалить и из профилей всех пользователей, и из образа"));
            }
        });
    }

    fn build_action(&self) -> Action {
        let mut full_names: Vec<String> = self.selected.iter().cloned().collect();
        full_names.sort();
        let mut warnings = Vec::new();
        let mut dependencies = 0usize;
        for name in &full_names {
            if let Some(pkg) = self.items.iter().find(|i| &i.full_name == name) {
                if let Some(w) = pkg.warning() {
                    warnings.push(format!("{}: {w}", pkg.name));
                }
                if pkg.is_framework {
                    dependencies += 1;
                }
            }
        }
        // One line per framework package would flood the dialog: count them.
        if dependencies > 0 {
            warnings.push(dism_rules::tf!("{0} {1} — пакеты-зависимости, приложения на них перестанут работать", format!("{:}", dependencies), format!("{:}", dism_cli::plural(dependencies, dism_rules::tr!("пакет"), dism_rules::tr!("пакета"), dism_rules::tr!("пакетов")))));
        }
        let mode = match self.kind {
            Kind::Provisioned => RemoveMode::Provisioned,
            Kind::Installed => self.mode,
        };
        Action {
            full_names,
            mode,
            warnings,
        }
    }

    fn installed_list(&mut self, ui: &mut egui::Ui, height: f32) {
        let needle = self.filter.trim().to_lowercase();
        let mut visible: Vec<usize> = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                needle.is_empty()
                    || p.name.to_lowercase().contains(&needle)
                    || p.full_name.to_lowercase().contains(&needle)
            })
            .map(|(i, _)| i)
            .collect();
        let mut toggled: Option<String> = None;
        if let Some(column) = self.sort.column() {
            let items = &self.items;
            let order = self.sort.order();
            visible.sort_by(|&a, &b| {
                let (x, y) = (&items[a], &items[b]);
                match column {
                    1 => order.text(&x.version, &y.version),
                    2 => order.text(&x.architecture, &y.architecture),
                    3 => order.opt_text(
                        Some(if x.is_framework { dism_rules::tr!("да") } else { "" }),
                        Some(if y.is_framework { dism_rules::tr!("да") } else { "" }),
                    ),
                    _ => order.text(&x.name, &y.name),
                }
            });
        }
        // Bound the row to `height`; otherwise the separator takes the whole
        // panel and the log panel is pushed out of the window.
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
                        &[dism_rules::tr!("Приложение"), dism_rules::tr!("Версия"), dism_rules::tr!("Архитектура"), dism_rules::tr!("Зависимость")],
                        &[1.0, 1.0, 0.7],
                        true,
                        4,
                        &self.sort,
                    ) {
                        self.sort.toggle(column);
                    }
                    egui::ScrollArea::vertical()
                        .id_salt("appx_installed_list")
                        .auto_shrink([false, false])
                        .max_height(height)
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            for i in visible {
                                let p = &self.items[i];
                                let pal = crate::theme::current();
                                let on = self.selected.contains(&p.full_name);
                                let colour = if p.warning().is_some() {
                                    pal.warn
                                } else if p.is_framework {
                                    pal.muted
                                } else {
                                    pal.text
                                };
                                let dep = if p.is_framework { dism_rules::tr!("да") } else { "" };
                                let cells = [
                                    crate::rowlist::Cell { text: &p.version, colour, share: 1.0 },
                                    crate::rowlist::Cell { text: &p.architecture, colour, share: 1.0 },
                                    crate::rowlist::Cell { text: dep, colour, share: 0.7 },
                                ];
                                let spec = crate::rowlist::RowSpec {
                                    checkbox: Some(on),
                                    selected: self.focus.as_deref() == Some(p.full_name.as_str()),
                                    name: &p.name,
                                    name_colour: colour,
                                    cells: &cells,
                                    enabled: true,
                                    name_share: None,
                                };
                                let resp = crate::rowlist::row(ui, &spec);
                                match crate::rowlist::hit(ui, &resp, true) {
                                    crate::rowlist::RowHit::Select => {
                                        self.focus = Some(p.full_name.clone())
                                    }
                                    crate::rowlist::RowHit::Toggle => {
                                        toggled = Some(p.full_name.clone())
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
                        .id_salt("appx_details")
                        .auto_shrink([false, false])
                        .show(ui, |ui| self.installed_details_ui(ui));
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
    }

    fn provisioned_list(&mut self, ui: &mut egui::Ui, height: f32) {
        let needle = self.filter.trim().to_lowercase();
        let mut visible: Vec<usize> = self
            .provisioned
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                needle.is_empty()
                    || p.title().to_lowercase().contains(&needle)
                    || p.package_name.to_lowercase().contains(&needle)
            })
            .map(|(i, _)| i)
            .collect();
        let mut toggled: Option<String> = None;
        if let Some(column) = self.sort_provisioned.column() {
            let items = &self.provisioned;
            let order = self.sort_provisioned.order();
            visible.sort_by(|&a, &b| {
                let (x, y) = (&items[a], &items[b]);
                match column {
                    1 => order.text(&x.version, &y.version),
                    2 => order.text(&x.architecture, &y.architecture),
                    3 => order.text(&x.path, &y.path),
                    _ => order.text(x.title(), y.title()),
                }
            });
        }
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
                        &[dism_rules::tr!("Пакет"), dism_rules::tr!("Версия"), dism_rules::tr!("Архитектура"), dism_rules::tr!("Путь")],
                        &[1.0, 1.0, 1.4],
                        true,
                        4,
                        &self.sort_provisioned,
                    ) {
                        self.sort_provisioned.toggle(column);
                    }
                    egui::ScrollArea::vertical()
                        .id_salt("appx_provisioned_list")
                        .auto_shrink([false, false])
                        .max_height(height)
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            for i in visible {
                                let p = &self.provisioned[i];
                                let on = self.selected.contains(&p.package_name);
                                let colour = ui.visuals().text_color();
                                let cells = [
                                    crate::rowlist::Cell { text: &p.version, colour, share: 1.0 },
                                    crate::rowlist::Cell { text: &p.architecture, colour, share: 1.0 },
                                    crate::rowlist::Cell { text: &p.path, colour, share: 1.4 },
                                ];
                                let spec = crate::rowlist::RowSpec {
                                    checkbox: Some(on),
                                    selected: self.focus.as_deref()
                                        == Some(p.package_name.as_str()),
                                    name: &p.title(),
                                    name_colour: colour,
                                    cells: &cells,
                                    enabled: true,
                                    name_share: None,
                                };
                                let resp = crate::rowlist::row(ui, &spec);
                                match crate::rowlist::hit(ui, &resp, true) {
                                    crate::rowlist::RowHit::Select => {
                                        self.focus = Some(p.package_name.clone())
                                    }
                                    crate::rowlist::RowHit::Toggle => {
                                        toggled = Some(p.package_name.clone())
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
                        .id_salt("appx_details_prov")
                        .auto_shrink([false, false])
                        .show(ui, |ui| self.provisioned_details_ui(ui));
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
    }

    /// Right-hand pane for an installed package.
    fn installed_details_ui(&mut self, ui: &mut egui::Ui) {
        use crate::rowlist::{detail, detail_mono, no_selection};
        let Some(name) = self.focus.as_deref() else {
            no_selection(ui, dism_rules::tr!("Выберите пакет слева, чтобы увидеть подробности"));
            return;
        };
        let Some(p) = self.items.iter().find(|p| p.full_name == name) else {
            no_selection(ui, dism_rules::tr!("Пакет пропал из списка — нажмите «Обновить»"));
            return;
        };
        ui.heading(&p.name);
        if let Some(warning) = p.warning() {
            ui.label(
                RichText::new(format!("⚠ {warning}"))
                    .small()
                    .color(crate::theme::current().warn),
            );
        }
        ui.add_space(4.0);
        detail(ui, dism_rules::tr!("версия:"), &p.version);
        detail(ui, dism_rules::tr!("архитектура:"), &p.architecture);
        detail(ui, dism_rules::tr!("зависимость:"), if p.is_framework { dism_rules::tr!("да — нужна приложениям") } else { dism_rules::tr!("нет") });
        if !p.publisher_id.is_empty() {
            detail(ui, dism_rules::tr!("издатель:"), &p.publisher_id);
        }
        if !p.location.is_empty() {
            ui.add_space(4.0);
            detail_mono(ui, dism_rules::tr!("папка:"), &p.location);
        }
        ui.add_space(4.0);
        detail_mono(ui, dism_rules::tr!("полное имя:"), &p.full_name);
        ui.add_space(6.0);
        ui.label(
            RichText::new(dism_rules::tr!("Одинарный щелчок выбирает строку, двойной — ставит галочку."))
                .small()
                .color(crate::theme::muted()),
        );
    }

    /// Right-hand pane for a provisioned package.
    fn provisioned_details_ui(&mut self, ui: &mut egui::Ui) {
        use crate::rowlist::{detail, detail_mono, no_selection};
        let Some(name) = self.focus.as_deref() else {
            no_selection(ui, dism_rules::tr!("Выберите пакет слева, чтобы увидеть подробности"));
            return;
        };
        let Some(p) = self.provisioned.iter().find(|p| p.package_name == name) else {
            no_selection(ui, dism_rules::tr!("Пакет пропал из списка — нажмите «Обновить»"));
            return;
        };
        ui.heading(p.title());
        ui.add_space(4.0);
        detail(ui, dism_rules::tr!("версия:"), &p.version);
        detail(ui, dism_rules::tr!("архитектура:"), &p.architecture);
        ui.add_space(4.0);
        detail_mono(ui, dism_rules::tr!("путь в образе:"), &p.path);
        ui.add_space(4.0);
        detail_mono(ui, dism_rules::tr!("имя пакета:"), &p.package_name);
        ui.add_space(6.0);
        ui.label(
            RichText::new(
                dism_rules::tr!("Такой пакет Windows ставит каждому новому пользователю — удаление убирает его из образа."),
            )
            .small()
            .color(crate::theme::muted()),
        );
    }

    /// Current state as a preset section: ticked packages from both lists.
    ///
    /// An installed package is written under its family name, so a later version
    /// of the same application still matches; a hand-written file may also name
    /// one exact build (`appx!…`), which wins over the family rule.
    pub fn preset_section(&self) -> crate::presets::Section {
        use crate::presets::{KeyedEntry, Section};
        let mut section = Section::new(crate::presets::Tab::Appx);
        for p in &self.items {
            let ticked = self.selected.contains(&p.full_name);
            let family = crate::preset_keys::appx_keys(p)
                .into_iter()
                .find(|key| key.text.starts_with(crate::preset_keys::APPX_FAMILY));
            match family {
                Some(key) => section.keyed.push(KeyedEntry {
                    key: key.text,
                    ticked,
                    label: key.label,
                }),
                None => {
                    if ticked {
                        section.ticks.push(p.full_name.clone());
                    } else {
                        section.keeps.push(p.full_name.clone());
                    }
                }
            }
        }
        for p in &self.provisioned {
            let ticked = self.selected.contains(&p.package_name);
            match crate::preset_keys::provisioned_key(&p.package_name, p.title()) {
                Some(key) => section.keyed.push(KeyedEntry {
                    key: key.text,
                    ticked,
                    label: key.label,
                }),
                None => {
                    if ticked {
                        section.ticks.push(p.package_name.clone());
                    } else {
                        section.keeps.push(p.package_name.clone());
                    }
                }
            }
        }
        section
    }

    /// Apply a preset section: tick matching packages in both lists.
    pub fn apply_section(&mut self, section: &crate::presets::Section) -> String {
        if !self.loaded {
            return dism_rules::tr!("список пакетов ещё не загружен — откройте вкладку и повторите").to_string();
        }
        let mut changed = 0usize;
        {
            let mut set = |set: &mut HashSet<String>, target: &str, decision: Option<bool>| match decision {
                Some(true) => {
                    if set.insert(target.to_string()) {
                        changed += 1;
                    }
                }
                Some(false) => {
                    if set.remove(target) {
                        changed += 1;
                    }
                }
                None => {}
            };
            for p in &self.items {
                // The exact build is asked first: a file that keeps one build must
                // win over the family, which in a white list ticks everything else.
                let keys: Vec<String> = crate::preset_keys::appx_keys(p)
                    .into_iter()
                    .map(|key| key.text)
                    .collect();
                let decision = section
                    .matching_key(&keys)
                    .or_else(|| section.decides(&p.full_name));
                set(&mut self.selected, &p.full_name, decision);
            }
            for p in &self.provisioned {
                let keys: Vec<String> = crate::preset_keys::provisioned_key(
                    &p.package_name,
                    p.title(),
                )
                .into_iter()
                .map(|key| key.text)
                .collect();
                let decision = section
                    .matching_key(&keys)
                    .or_else(|| section.decides(&p.package_name));
                set(&mut self.selected, &p.package_name, decision);
            }
        }
        let mut missed = 0usize;
        for entry in &section.keyed {
            let wanted = entry.key.trim();
            let known = self.items.iter().any(|p| {
                crate::preset_keys::appx_keys(p)
                    .iter()
                    .any(|key| key.text.eq_ignore_ascii_case(wanted))
            }) || self.provisioned.iter().any(|p| {
                crate::preset_keys::provisioned_key(&p.package_name, p.title())
                    .map(|key| key.text.eq_ignore_ascii_case(wanted))
                    .unwrap_or(false)
            });
            if !known {
                missed += 1;
            }
        }
        for name in section.ticks.iter().chain(section.keeps.iter()) {
            let known = self
                .items
                .iter()
                .any(|i| i.full_name.eq_ignore_ascii_case(name.trim()))
                || self
                    .provisioned
                    .iter()
                    .any(|p| p.package_name.eq_ignore_ascii_case(name.trim()));
            if !known {
                missed += 1;
            }
        }
        dism_rules::tf!("набор применён: изменено {0}, не найдено {1} ({2}){3}", format!("{:}", changed), format!("{:}", missed), format!("{:}", section.mode.title()), format!("{:}", if section.has_keys() {
                dism_rules::tr!(", цели по ключам")
            } else {
                ""
            }))
    }

    /// Fixed-height status line, so the list does not jump when it changes.    /// Fixed-height status line, so the list does not jump when it changes.
    fn status_line(&mut self, ui: &mut egui::Ui) {
        let mut text = match self.kind {
            Kind::Installed => {
                let deps = self.items.iter().filter(|i| i.is_framework).count();
                dism_rules::tf!("установлено: {0}   зависимостей: {1}   за {2} мс", format!("{:}", self.items.len()), format!("{:}", deps), format!("{:}", self.elapsed_ms))
            }
            Kind::Provisioned => dism_rules::tf!("предустановлено: {0}   за {1} мс", format!("{:}", self.provisioned.len()), format!("{:}", self.elapsed_ms)),
        };
        if let Some(src) = self.source {
            text.push_str(&dism_rules::tf!("   ·   источник: {0}", format!("{:}", src.label())));
        }
        if let Some(result) = &self.result {
            text.push_str("   ·   ");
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
            RichText::new(dism_rules::tr!("Список приложений AppX недоступен"))
                .color(crate::theme::current().danger)
                .strong(),
        );
        if let Some(err) = &self.error {
            ui.label(RichText::new(err).monospace().small());
        }
        ui.add_space(6.0);
        ui.label(
            RichText::new(
                dism_rules::tr!("Установленные пакеты читаются командлетом Get-AppxPackage (при отказе — из реестра AppModel), предустановленные — Get-AppxProvisionedPackage. Если оба способа недоступны, вкладка показывает причину, остальные работают."),
            )
            .small()
            .color(crate::theme::muted()),
        );
    }

    fn log_panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.show_log, dism_rules::tr!("Журнал выполнения"));
            if self.job.running() {
                let (done, total) = self.job.progress();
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
                    self.job.cancel();
                    crate::logging::warn(dism_rules::tr!("appx: запрошена остановка"));
                }
                if let Some(elapsed) = self.job.elapsed() {
                    ui.label(
                        RichText::new(dism_rules::tf!("{0} с", format!("{:.0}", elapsed.as_secs_f32())))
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
        let mut dialog = crate::confirm_dialog::Dialog::new(
            dism_rules::tr!("Удаление приложений AppX"),
            dism_rules::tf!("Удалить {0} {1} {2}?", format!("{:}", action.full_names.len()), format!("{:}", dism_cli::plural(action.full_names.len(), dism_rules::tr!("пакет"), dism_rules::tr!("пакета"), dism_rules::tr!("пакетов"))), format!("{:}", action.mode.label())),
            if self.dry_run { dism_rules::tr!("Показать") } else { dism_rules::tr!("Удалить") },
        )
        .note(match action.mode {
            RemoveMode::CurrentUser => {
                dism_rules::tr!("Пакет исчезнет из этого профиля; при следующем входе Windows может поставить его заново, если он остался в образе.")
            }
            RemoveMode::AllUsers => {
                dism_rules::tr!("Пакет исчезнет у всех пользователей и не будет ставиться новым.")
            }
            RemoveMode::Provisioned => {
                dism_rules::tr!("Пакет перестанет ставиться новым пользователям; у текущих он останется, пока его не удалить отдельно.")
            }
        });
        // Package names are long; the list scrolls instead of stretching the window.
        let shown = 12usize;
        for name in action.full_names.iter().take(shown) {
            dialog
                .targets
                .push(name.split('_').next().unwrap_or(name).to_string());
        }
        dialog.hidden_targets = action.full_names.len().saturating_sub(shown);
        for warning in &action.warnings {
            dialog.warnings.push(format!("⚠ {warning}"));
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

/// Keeps the compiler honest about the summary type used in the log.
#[allow(dead_code)]
fn _summary_is_used(_s: &Summary) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets::{KeyedEntry, Mode, Section, Tab};

    fn package(full_name: &str) -> AppxPackage {
        AppxPackage {
            name: full_name.split('_').next().unwrap_or(full_name).to_string(),
            full_name: full_name.to_string(),
            version: "1.0.0.0".into(),
            architecture: "x64".into(),
            is_framework: false,
            publisher_id: "kzf8qxf38zg5c".into(),
            location: String::new(),
        }
    }

    fn view(packages: &[&str]) -> AppxView {
        let mut view = AppxView::default();
        view.items = packages.iter().map(|name| package(name)).collect();
        view.loaded = true;
        view
    }

    #[test]
    fn a_saved_appx_list_uses_the_package_family() {
        let mut view = view(&[
            "Microsoft.SkypeApp_15.1.0.0_x64__kzf8qxf38zg5c",
            "Microsoft.WindowsStore_12107.1.0.0_x64__8wekyb3d8bbwe",
        ]);
        view.selected
            .insert("Microsoft.SkypeApp_15.1.0.0_x64__kzf8qxf38zg5c".into());
        let section = view.preset_section();
        assert_eq!(section.keyed.len(), 2);
        assert!(section.keyed[0].key.starts_with(crate::preset_keys::APPX_FAMILY));
        assert_eq!(
            section.keyed[0].key,
            "appx:Microsoft.SkypeApp_kzf8qxf38zg5c",
            "версия в ключ не попадает"
        );
        assert!(section.keyed[0].ticked);
        assert!(!section.keyed[1].ticked);
        assert_eq!(section.keyed[0].label, "Microsoft.SkypeApp (любая версия)");
    }

    #[test]
    fn a_family_key_ticks_the_same_app_after_an_update() {
        // The list was refreshed and the version changed; the intent survives.
        let mut view = view(&["Microsoft.SkypeApp_15.60.0.0_x64__kzf8qxf38zg5c"]);
        let mut section = Section::new(Tab::Appx);
        section.keyed.push(KeyedEntry {
            key: "appx:Microsoft.SkypeApp_kzf8qxf38zg5c".into(),
            ticked: true,
            label: "Skype".into(),
        });
        let report = view.apply_section(&section);
        assert_eq!(view.selected.len(), 1, "{report}");
        assert!(report.contains("цели по ключам"), "{report}");
    }

    #[test]
    fn an_exact_build_key_does_not_match_another_version() {
        let mut view = view(&["Microsoft.SkypeApp_15.60.0.0_x64__kzf8qxf38zg5c"]);
        let mut section = Section::new(Tab::Appx);
        section.keyed.push(KeyedEntry {
            key: "appx!Microsoft.SkypeApp_15.1.0.0_x64__kzf8qxf38zg5c".into(),
            ticked: true,
            label: String::new(),
        });
        let report = view.apply_section(&section);
        assert!(view.selected.is_empty(), "{report}");
        assert!(report.contains("не найдено 1"), "{report}");
    }

    #[test]
    fn an_exact_build_keep_wins_in_a_white_list() {
        // White list ticks everything it does not know; a file that keeps one
        // build must not be overruled by the family default.
        let mut view = view(&["Microsoft.SkypeApp_15.1.0.0_x64__kzf8qxf38zg5c"]);
        let mut section = Section::new(Tab::Appx);
        section.mode = Mode::White;
        section.keyed.push(KeyedEntry {
            key: "appx!Microsoft.SkypeApp_15.1.0.0_x64__kzf8qxf38zg5c".into(),
            ticked: false,
            label: String::new(),
        });
        view.apply_section(&section);
        assert!(view.selected.is_empty(), "точная сборка остаётся на месте");
    }

    #[test]
    fn a_provisioned_package_is_a_separate_target() {
        let mut view = view(&["Microsoft.SkypeApp_15.1.0.0_x64__kzf8qxf38zg5c"]);
        view.provisioned = vec![Provisioned {
            package_name: "Microsoft.SkypeApp".into(),
            display_name: String::new(),
            version: "1.0.0.0".into(),
            architecture: "x64".into(),
            path: String::new(),
        }];
        let section = view.preset_section();
        assert!(
            section
                .keyed
                .iter()
                .any(|entry| entry.key == "appx-prov:Microsoft.SkypeApp"),
            "{:?}",
            section.keyed
        );
        // A key for the installed app must not tick the provisioned copy.
        let mut only_installed = Section::new(Tab::Appx);
        only_installed.keyed.push(KeyedEntry {
            key: "appx:Microsoft.SkypeApp_kzf8qxf38zg5c".into(),
            ticked: true,
            label: String::new(),
        });
        view.selected.clear();
        view.apply_section(&only_installed);
        assert_eq!(
            view.selected,
            ["Microsoft.SkypeApp_15.1.0.0_x64__kzf8qxf38zg5c".to_string()]
                .into_iter()
                .collect(),
        );
    }
}
