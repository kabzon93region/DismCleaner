//! "Программы" tab: installed programs from the registry, with uninstall.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{channel, Receiver, TryRecvError};

use eframe::egui;
use egui::{Color32, RichText};

use dism_rules::apps::{self, InstalledApp};

/// What the confirmation dialog is about.
#[derive(Clone, Debug)]
enum Confirm {
    /// One program, opened by its «Удалить» button or a double click.
    ///
    /// The program itself is stored, not its position in the list: refreshing
    /// the list between opening the question and answering it renumbers the
    /// rows, and an index would then point at a different program.
    One(InstalledApp),
    /// Everything ticked with the checkboxes, copied at the same moment.
    Many(Vec<InstalledApp>),
}

/// One step of a batch uninstall.
enum BatchEvent {
    Started(String),
    Done { name: String, result: apps::UninstallOutcome },
    Finished,
}

pub struct AppsView {
    items: Vec<InstalledApp>,
    filter: String,
    loaded: bool,
    selected: Option<usize>,
    /// Programs ticked for removal, by index in `items`.
    checked: HashSet<usize>,
    confirm: Option<Confirm>,
    /// Programs whose removal was confirmed, waiting behind the support window.
    pending_start: Option<Vec<InstalledApp>>,
    gate: crate::support::Gate,
    /// Batch uninstall in progress: programs run one after another.
    batch: Option<Receiver<BatchEvent>>,
    batch_total: usize,
    batch_done: usize,
    batch_failed: usize,
    /// One line per program: what actually happened to it.
    batch_log: Vec<String>,
    /// Full result of the last removal, shown once in the result window.
    fresh_text: Option<String>,
    pending_name: String,
    status: String,
    /// Which column the list is sorted by.
    sort: crate::rowlist::Sort,
    fresh: bool,
}

impl Default for AppsView {
    fn default() -> Self {
        AppsView {
            items: Vec::new(),
            filter: String::new(),
            loaded: false,
            selected: None,
            checked: HashSet::new(),
            confirm: None,
            pending_start: None,
            gate: crate::support::Gate::default(),
            batch: None,
            batch_total: 0,
            batch_done: 0,
            batch_failed: 0,
            batch_log: Vec::new(),
            fresh_text: None,
            pending_name: String::new(),
            status: String::new(),
            sort: crate::rowlist::Sort::default(),
            fresh: false,
        }
    }
}

impl AppsView {
    /// Is a batch removal running right now?
    pub fn is_busy(&self) -> bool {
        self.batch.is_some()
    }

    /// Is a question or the voluntary support window drawn above this tab?
    pub fn window_open(&self) -> bool {
        self.confirm.is_some() || self.gate.active()
    }

    pub fn ensure_loaded(&mut self) {
        if !self.loaded {
            self.reload();
        }
    }

    pub fn reload(&mut self) {
        let started = std::time::Instant::now();
        self.items = apps::enumerate();
        self.loaded = true;
        self.selected = None;
        self.checked.clear();
        let broken = self.items.iter().filter(|a| a.broken).count();
        self.status = dism_rules::tf!("загружено {0} программ (битых: {1}) за {2} мс", format!("{:}", self.items.len()), format!("{:}", broken), format!("{:}", started.elapsed().as_millis()));
        crate::logging::info(&self.status);
    }

    /// Right-hand pane: everything known about the picked program.
    fn details_ui(&mut self, ui: &mut egui::Ui) {
        use crate::rowlist::{detail, detail_mono, no_selection};
        let Some(index) = self.selected else {
            no_selection(ui, dism_rules::tr!("Выберите программу слева, чтобы увидеть подробности"));
            return;
        };
        let Some(app) = self.items.get(index) else {
            no_selection(ui, dism_rules::tr!("Запись исчезла из списка — нажмите «Обновить список»"));
            return;
        };
        ui.heading(&app.name);
        if app.broken {
            ui.label(
                RichText::new(dism_rules::tr!("⚠ запись битая: файла удаления нет"))
                    .small()
                    .color(crate::theme::current().warn),
            );
        }
        ui.add_space(4.0);
        detail(ui, dism_rules::tr!("версия:"), app.version.as_deref().unwrap_or("—"));
        detail(ui, dism_rules::tr!("издатель:"), app.publisher.as_deref().unwrap_or("—"));
        detail(ui, dism_rules::tr!("размер:"), &app.size_text());
        detail(ui, dism_rules::tr!("установлена:"), app.install_date.as_deref().unwrap_or("—"));
        detail(
            ui,
            dism_rules::tr!("тип:"),
            if app.is_msi { "MSI (Windows Installer)" } else { dism_rules::tr!("обычная программа") },
        );
        detail(ui, dism_rules::tr!("запись:"), app.origin().label());
        if let Some(location) = app.install_location.as_deref() {
            ui.add_space(4.0);
            detail_mono(ui, dism_rules::tr!("папка:"), location);
        }
        if let Some((exe, args)) = app.uninstall_argv() {
            ui.add_space(4.0);
            detail_mono(ui, dism_rules::tr!("удаление:"), &format!("{} {}", exe.display(), args.join(" ")));
            // Say up front when the program will refuse to start this command,
            // instead of letting the user press a button that cannot work.
            if let Err(why) = apps::resolve_launch(app) {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(dism_rules::tf!("запустить нельзя: {0}", format!("{:}", why)))
                        .small()
                        .color(crate::theme::current().warn),
                );
            }
        } else {
            ui.add_space(4.0);
            ui.label(
                RichText::new(dism_rules::tr!("Команда удаления не найдена — снять такую программу отсюда нельзя."))
                    .small()
                    .color(crate::theme::current().warn),
            );
        }
        ui.add_space(6.0);
        if self.checked.contains(&index) {
            ui.label(
                RichText::new(dism_rules::tr!("Отмечена для удаления — кнопка «Удалить отмеченные» сверху."))
                    .small()
                    .color(crate::theme::current().info),
            );
        }
        ui.label(
            RichText::new(
                dism_rules::tr!("Одинарный щелчок выбирает строку, двойной или квадратик — ставит галочку. Кнопка «Удалить» в строке удаляет только эту программу."),
            )
            .small()
            .color(crate::theme::muted()),
        );
    }

    /// Start removal of the given programs, one after another in one thread.
    ///
    /// Uninstallers are separate programs that may show their own windows, so
    /// they must not all run at once: the queue keeps the order the user sees.
    fn start_many(&mut self, queue: Vec<InstalledApp>) {
        if queue.is_empty() {
            return;
        }
        let (tx, rx) = channel();
        self.batch = Some(rx);
        self.batch_total = queue.len();
        self.batch_done = 0;
        self.batch_failed = 0;
        self.pending_name = queue[0].name.clone();
        crate::logging::info(dism_rules::tf!("удаление: {0} программ(ы) — {1}", format!("{:}", queue.len()), format!("{:}", queue
                .iter()
                .map(|a| a.name.as_str())
                .collect::<Vec<_>>()
                .join("; "))));
        std::thread::spawn(move || {
            for app in queue {
                let _ = tx.send(BatchEvent::Started(app.name.clone()));
                let result = apps::uninstall(&app, 1800);
                let _ = tx.send(BatchEvent::Done {
                    name: app.name,
                    result,
                });
            }
            let _ = tx.send(BatchEvent::Finished);
        });
    }

    /// Current state as a preset section: ticked programs and the rest.
    ///
    /// Each program is written under its registry key, so a renamed or re-sorted
    /// list still points at the same program. Only an entry with no registry path
    /// falls back to its name.
    pub fn preset_section(&self) -> crate::presets::Section {
        use crate::presets::{KeyedEntry, Section};
        let mut section = Section::new(crate::presets::Tab::Programs);
        for (index, app) in self.items.iter().enumerate() {
            let ticked = self.checked.contains(&index);
            match crate::preset_keys::program_key(app) {
                Some(key) => section.keyed.push(KeyedEntry {
                    key: key.text,
                    ticked,
                    label: key.label,
                }),
                None => {
                    if ticked {
                        section.ticks.push(app.name.clone());
                    } else {
                        section.keeps.push(app.name.clone());
                    }
                }
            }
        }
        section
    }

    /// Apply a preset section to the tick marks.
    pub fn apply_section(&mut self, section: &crate::presets::Section) -> String {
        if !self.loaded {
            return dism_rules::tr!("список программ ещё не загружен — повторите").to_string();
        }
        // How many programs carry each display name. A name shared by several
        // records cannot say *which* one an old file meant, so a `+` line with
        // that name ticks none of them and says so (plan 33, task 10).
        let mut copies: HashMap<String, usize> = HashMap::new();
        for app in &self.items {
            *copies.entry(app.name.to_lowercase()).or_insert(0) += 1;
        }
        let mut changed = 0usize;
        let mut ambiguous: Vec<String> = Vec::new();
        for (index, app) in self.items.iter().enumerate() {
            let decision = crate::preset_keys::program_key(app)
                .and_then(|key| section.decides_key(&key.text))
                .or_else(|| legacy_decision(section, &app.name, &copies, &mut ambiguous));
            match decision {
                Some(true) => {
                    if app.uninstall_argv().is_some() && !app.broken && self.checked.insert(index) {
                        changed += 1;
                    }
                }
                Some(false) => {
                    if self.checked.remove(&index) {
                        changed += 1;
                    }
                }
                None => {}
            }
        }
        // Targets named by the file that are not on this machine.
        let mut missed = 0usize;
        for entry in &section.keyed {
            let known = self.items.iter().any(|app| {
                crate::preset_keys::program_key(app)
                    .map(|key| key.text.trim().eq_ignore_ascii_case(entry.key.trim()))
                    .unwrap_or(false)
            });
            if !known {
                missed += 1;
            }
        }
        for name in section.ticks.iter().chain(section.keeps.iter()) {
            if !self
                .items
                .iter()
                .any(|a| a.name.eq_ignore_ascii_case(name.trim()))
            {
                missed += 1;
            }
        }
        let mut text = dism_rules::tf!("набор применён: изменено {0}, не найдено {1} ({2}){3}", format!("{:}", changed), format!("{:}", missed), format!("{:}", section.mode.title()), format!("{:}", if section.has_keys() {
                dism_rules::tr!(", цели по ключам")
            } else {
                ""
            }));
        if !ambiguous.is_empty() {
            text.push_str(&dism_rules::tf!("; одноимённые не отмечены: {0}", format!("{:}", ambiguous.join(", "))));
        }
        text
    }

    /// Result text produced by the last finished operation, once.
    pub fn take_fresh(&mut self) -> Option<String> {
        if !self.fresh {
            return None;
        }
        self.fresh = false;
        Some(self.fresh_text.take().unwrap_or_else(|| self.status.clone()))
    }

    /// Draw the support window for a confirmed removal; start it on «ОК».
    pub fn support_window(&mut self, ctx: &egui::Context) {
        if let crate::support::GateStep::Allowed(apps) =
            crate::support::step_gate(ctx, &mut self.gate, &mut self.pending_start)
        {
            self.start_many(apps);
        }
    }

    /// Collect the batch results without drawing anything (see
    /// `FeaturesView::poll_background`: the window polls every tab).
    pub fn poll_background(&mut self, ctx: &egui::Context) {
        self.drain_batch(ctx);
    }

    /// Drain the batch thread: one result per program, counters, summary.
    fn drain_batch(&mut self, ctx: &egui::Context) {
        // Drain the batch thread.
        let mut finished = false;
        if let Some(rx) = &self.batch {
            loop {
                match rx.try_recv() {
                    Ok(BatchEvent::Started(name)) => {
                        self.pending_name = name;
                        ctx.request_repaint_after(std::time::Duration::from_millis(200));
                    }
                    Ok(BatchEvent::Done { name, result }) => {
                        self.batch_done += 1;
                        if result.ok() {
                            crate::logging::info(format!("{name}: {}", result.text()));
                        } else {
                            self.batch_failed += 1;
                            crate::logging::warn(format!("{name}: {}", result.text()));
                        }
                        self.batch_log.push(format!("{name}: {}", result.text()));
                    }
                    Ok(BatchEvent::Finished) => {
                        finished = true;
                        break;
                    }
                    Err(TryRecvError::Empty) => {
                        ctx.request_repaint_after(std::time::Duration::from_millis(200));
                        break;
                    }
                    Err(TryRecvError::Disconnected) => {
                        if self.batch_done < self.batch_total {
                            self.batch_failed += 1;
                            self.status =
                                dism_rules::tr!("поток удаления завершился неожиданно").to_string();
                        }
                        finished = true;
                        break;
                    }
                }
            }
        }
        if finished {
            self.batch = None;
            if self.status.starts_with(dism_rules::tr!("поток удаления")) {
                self.status = dism_rules::tf!("ошибка: {0}", format!("{:}", self.status));
            } else {
                let reboot = self.batch_log.iter().any(|l| l.contains(dism_rules::tr!("нужен перезапуск")));
                self.status = if self.batch_failed == 0 {
                    dism_rules::tf!("удалено программ: {0} — готово", format!("{:}", self.batch_done))
                } else {
                    dism_rules::tf!("удалено: {0}, с ошибкой: {1}", format!("{:}", self.batch_done - self.batch_failed), format!("{:}", self.batch_failed))
                };
                if reboot {
                    self.status.push_str(dism_rules::tr!(" · для части программ нужен перезапуск"));
                }
            }
            // The detailed per-program result is what the result window shows:
            // "готово" alone hides which program refused and why.
            let mut text = self.status.clone();
            for line in &self.batch_log {
                text.push('\n');
                text.push_str(line);
            }
            self.batch_log.clear();
            crate::logging::info(&self.status);
            self.fresh_text = Some(text);
            self.fresh = true;
            self.reload();
        }

    }

    pub fn ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        self.ensure_loaded();
        self.poll_background(ctx);

        ui.horizontal(|ui| {
            if ui
                .add_enabled(self.batch.is_none(), egui::Button::new(dism_rules::tr!("Обновить список")))
                .clicked()
            {
                self.reload();
            }
            ui.add(
                egui::TextEdit::singleline(&mut self.filter)
                    .hint_text(dism_rules::tr!("поиск по названию или издателю"))
                    .desired_width(260.0),
            );
            ui.separator();
            let broken = self.items.iter().filter(|a| a.broken).count();
            ui.label(
                RichText::new(dism_rules::tf!("программ: {0}   битых записей: {1}", format!("{:}", self.items.len()), format!("{:}", broken)))
                .small(),
            );
        });
        ui.horizontal(|ui| {
            let busy = self.batch.is_some();
            let count = self.checked.len();
            let label = if count > 0 {
                dism_rules::tf!("Удалить отмеченные ({0})", format!("{:}", count))
            } else {
                dism_rules::tr!("Удалить отмеченные").to_string()
            };
            if ui
                .add_enabled(!busy && count > 0, egui::Button::new(label))
                .clicked()
            {
                let mut list: Vec<usize> = self.checked.iter().copied().collect();
                list.sort();
                let chosen: Vec<InstalledApp> = list
                    .iter()
                    .filter_map(|i| self.items.get(*i).cloned())
                    .collect();
                self.confirm = Some(Confirm::Many(chosen));
            }
            if ui
                .add_enabled(!busy, egui::Button::new(dism_rules::tr!("Отметить всё")))
                .clicked()
            {
                self.checked = self
                    .items
                    .iter()
                    .enumerate()
                    .filter(|(_, a)| a.uninstall_argv().is_some() && !a.broken)
                    .map(|(i, _)| i)
                    .collect();
            }
            if ui
                .add_enabled(!busy && count > 0, egui::Button::new(dism_rules::tr!("Снять всё")))
                .clicked()
            {
                self.checked.clear();
            }
            ui.separator();
            if let Some(action) =
                crate::presets::menu_button(ui, crate::presets::Tab::Programs)
            {
                match crate::presets::resolve(
                    action,
                    crate::presets::Tab::Programs,
                    self.preset_section(),
                ) {
                    crate::presets::Resolved::Apply(section) => {
                        self.status = self.apply_section(&section);
                        crate::logging::info(self.status.clone());
                    }
                    crate::presets::Resolved::Say(text) => {
                        crate::logging::info(text.clone());
                        self.status = text;
                    }
                }
            }
            if busy {
                ui.separator();
                ui.spinner();
                ui.label(
                    RichText::new(dism_rules::tf!("удаляется {0}/{1}: {2}", format!("{:}", (self.batch_done + 1).min(self.batch_total)), format!("{:}", self.batch_total), format!("{:}", self.pending_name)))
                    .small(),
                );
            }
        });

        if !self.status.is_empty() {
            ui.label(RichText::new(&self.status).small().color(crate::theme::muted()));
        }
        ui.separator();

        let needle = self.filter.trim().to_lowercase();
        let mut visible: Vec<usize> = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, a)| {
                needle.is_empty()
                    || a.name.to_lowercase().contains(&needle)
                    || a.publisher
                        .as_deref()
                        .map(|p| p.to_lowercase().contains(&needle))
                        .unwrap_or(false)
            })
            .map(|(i, _)| i)
            .collect();

        // Header clicks sort the list; the click is handled inside the layout
        // below, where the header is actually drawn.
        if let Some(column) = self.sort.column() {
            let items = &self.items;
            let order = self.sort.order();
            visible.sort_by(|&a, &b| {
                let (x, y) = (&items[a], &items[b]);
                match column {
                    1 => order.opt_text(x.version.as_deref(), y.version.as_deref()),
                    2 => order.opt_text(x.publisher.as_deref(), y.publisher.as_deref()),
                    3 => order.opt_num(x.size_kb, y.size_kb),
                    _ => order.text(&x.name, &y.name),
                }
            });
        }

        let shares = [1.0_f32, 1.6, 0.9, 0.62];
        let list_h = ui.available_height() - 8.0;
        ui.horizontal_top(|ui| {
            let list_w = (ui.available_width() * 0.64).max(420.0);
            ui.allocate_ui_with_layout(
                egui::vec2(list_w, list_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    if let Some(column) = crate::rowlist::header_sorted(
                        ui,
                        &[dism_rules::tr!("Название"), dism_rules::tr!("Версия"), dism_rules::tr!("Издатель"), dism_rules::tr!("Размер"), ""],
                        &shares,
                        true,
                        4,
                        &self.sort,
                    ) {
                        self.sort.toggle(column);
                    }
                    egui::ScrollArea::vertical()
                        .id_salt("apps_list")
                        .auto_shrink([false, false])
                        .max_height(list_h - 34.0)
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            for i in visible {
                                let a = &self.items[i];
                                let colour = if a.broken {
                                    crate::theme::current().warn
                                } else {
                                    ui.visuals().text_color()
                                };
                                let version = a.version.clone().unwrap_or_else(|| "—".into());
                                let publisher = a
                                    .publisher
                                    .clone()
                                    .unwrap_or_else(|| "—".into())
                                    .chars()
                                    .take(34)
                                    .collect::<String>();
                                let size = a.size_text();
                                let cells = [
                                    crate::rowlist::Cell { text: &version, colour, share: 1.0 },
                                    crate::rowlist::Cell { text: &publisher, colour, share: 1.6 },
                                    crate::rowlist::Cell { text: &size, colour, share: 0.9 },
                                    crate::rowlist::Cell { text: "", colour, share: 0.62 },
                                ];
                                let can_remove = a.uninstall_argv().is_some() && !a.broken;
                                let spec = crate::rowlist::RowSpec {
                                    checkbox: Some(self.checked.contains(&i)),
                                    selected: self.selected == Some(i),
                                    name: &a.name,
                                    name_colour: colour,
                                    cells: &cells,
                                    enabled: can_remove,
                                    name_share: None,
                                };
                                let response = crate::rowlist::row(ui, &spec);

                                // The remove button lives inside the last reserved column.
                                let enabled = can_remove && self.batch.is_none();
                                let label = if a.broken { dism_rules::tr!("битая") } else { dism_rules::tr!("Удалить") };
                                let hint = if a.broken {
                                    dism_rules::tr!("Файл удаления не найден — запись осталась от удалённой программы")
                                } else {
                                    dism_rules::tr!("Запустить деинсталлятор")
                                };
                                let button_hit = crate::rowlist::cell_rect(
                                    response.rect,
                                    true,
                                    &shares,
                                    3,
                                )
                                .map(|slot| {
                                    crate::rowlist::inline_button(
                                        ui,
                                        slot.shrink2(egui::vec2(6.0, 3.0)),
                                        label,
                                        enabled,
                                        ui.id().with(("apps_remove", i)),
                                    )
                                })
                                .unwrap_or(false);
                                response.clone().on_hover_text(hint);
                                // A single click only selects the row: the
                                // details on the right explain what it is.
                                if button_hit {
                                    if let Some(app) = self.items.get(i).cloned() {
                    self.confirm = Some(Confirm::One(app));
                }
                                } else {
                                    match crate::rowlist::hit(ui, &response, true) {
                                        crate::rowlist::RowHit::Select => {
                                            self.selected = Some(i)
                                        }
                                        crate::rowlist::RowHit::Toggle => {
                                            if can_remove && !self.batch.is_some() {
                                                if !self.checked.remove(&i) {
                                                    self.checked.insert(i);
                                                }
                                            }
                                        }
                                        crate::rowlist::RowHit::None => {}
                                    }
                                }
                            }
                        });
                },
            );
            ui.separator();
            let details_w = ui.available_width();
            ui.allocate_ui_with_layout(
                egui::vec2(details_w, list_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("apps_details")
                        .auto_shrink([false, false])
                        .show(ui, |ui| self.details_ui(ui));
                },
            );
        });


        // Confirmation dialog: one program or the whole ticked batch.
        if let Some(confirm) = self.confirm.clone() {
            let apps: Vec<InstalledApp> = match &confirm {
                Confirm::One(app) => vec![app.clone()],
                Confirm::Many(list) => list.clone(),
            };
            let many = matches!(confirm, Confirm::Many(_));
            if apps.is_empty() {
                // The list was refreshed and the records are gone: say so and
                // leave only «Отмена», so nothing is started by accident.
                let dialog = crate::confirm_dialog::Dialog::new(
                    dism_rules::tr!("Удаление программы"),
                    dism_rules::tr!("Записи исчезли из списка."),
                    dism_rules::tr!("Удалить"),
                )
                .enabled(false);
                if crate::confirm_dialog::ask(ctx, &dialog).is_some() {
                    self.confirm = None;
                }
            } else {
                let shown = 12usize;
                let mut dialog = crate::confirm_dialog::Dialog::new(
                    if many {
                        dism_rules::tr!("Удаление программ")
                    } else {
                        dism_rules::tr!("Удаление программы")
                    },
                    if many {
                        dism_rules::tf!("Удалить {0} программ(ы)?", format!("{:}", apps.len()))
                    } else {
                        dism_rules::tf!("Удалить «{0}» ?", format!("{:}", apps[0].name))
                    },
                    if many {
                        dism_rules::tf!("Удалить ({0})", format!("{:}", apps.len()))
                    } else {
                        dism_rules::tr!("Удалить").to_string()
                    },
                )
                .note(
                    dism_rules::tr!("Деинсталляторы запускаются по одному и могут показывать свои окна и вопросы — дождитесь окончания."),
                );
                for app in apps.iter().take(shown) {
                    match app.uninstall_argv() {
                        Some((exe, args)) => {
                            dialog.targets.push(format!("• {}", app.name));
                            dialog
                                .targets
                                .push(format!("  {} {}", exe.display(), args.join(" ")));
                        }
                        None => dialog
                            .warnings
                            .push(dism_rules::tf!("⚠ {0} — нет команды удаления", format!("{:}", app.name))),
                    }
                }
                dialog.hidden_targets = apps.len().saturating_sub(shown);
                match crate::confirm_dialog::ask(ctx, &dialog) {
                    Some(crate::confirm_dialog::Answer::Confirmed) => {
                        self.confirm = None;
                        // The list is agreed; the support window comes first.
                        self.pending_start = Some(apps);
                        self.gate.begin(ctx.input(|input| input.time));
                    }
                    Some(crate::confirm_dialog::Answer::Cancelled) => self.confirm = None,
                    None => {}
                }
            }
        }
    }
}

/// Decision for an old name-based line, refusing ambiguous names.
///
/// One display name may belong to several records (two editions, a leftover
/// entry). An old file only knows the name, so a `+` line that matches more than
/// one program ticks none of them; the report lists such names. Unticking by an
/// ambiguous `-` line stays allowed — it can only remove ticks, not add.
fn legacy_decision(
    section: &crate::presets::Section,
    name: &str,
    copies: &HashMap<String, usize>,
    ambiguous: &mut Vec<String>,
) -> Option<bool> {
    let decision = section.decides(name);
    if decision == Some(true) && copies.get(&name.to_lowercase()).copied().unwrap_or(0) > 1 {
        if !ambiguous.iter().any(|seen| seen.eq_ignore_ascii_case(name)) {
            ambiguous.push(name.to_string());
        }
        return Some(false);
    }
    decision
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets::{Mode, Section, Tab};

    fn copies(names: &[&str]) -> HashMap<String, usize> {
        let mut map: HashMap<String, usize> = HashMap::new();
        for name in names {
            *map.entry(name.to_lowercase()).or_insert(0) += 1;
        }
        map
    }

    #[test]
    fn an_ambiguous_old_name_is_not_ticked() {
        // Two records share the display name; an old file cannot say which one it
        // meant, so neither is ticked and the report names the problem.
        let mut section = Section::new(Tab::Programs);
        section.ticks.push("Adobe X".into());
        let counts = copies(&["Adobe X", "Adobe X", "Другая"]);
        let mut ambiguous = Vec::new();
        assert_eq!(
            legacy_decision(&section, "Adobe X", &counts, &mut ambiguous),
            Some(false)
        );
        assert_eq!(ambiguous, vec!["Adobe X".to_string()]);
        // A unique name in the same file is still ticked.
        assert_eq!(
            legacy_decision(&section, "Другая", &counts, &mut ambiguous),
            None,
            "чёрный список молчит о том, чего в нём нет"
        );
        section.ticks.push("Другая".into());
        assert_eq!(
            legacy_decision(&section, "Другая", &counts, &mut ambiguous),
            Some(true)
        );
        assert_eq!(ambiguous.len(), 1, "одно имя сообщается один раз");
    }

    #[test]
    fn an_ambiguous_allowlist_never_removes_candidates() {
        // White list: everything not named is ticked for removal. An ambiguous
        // name must keep every candidate — guessing would remove the wrong one.
        let mut section = Section::new(Tab::Programs);
        section.mode = Mode::White;
        section.keeps.push("Adobe X".into());
        let counts = copies(&["Adobe X", "Adobe X"]);
        let mut ambiguous = Vec::new();
        assert_eq!(
            legacy_decision(&section, "Adobe X", &counts, &mut ambiguous),
            Some(false),
            "белый список: неоднозначное имя оставляет все записи"
        );
        assert!(ambiguous.is_empty(), "тут догадываться не о чем");
        // An unrelated program is still ticked by the white list.
        assert_eq!(
            legacy_decision(&section, "Другая", &counts, &mut ambiguous),
            Some(true)
        );
    }

    #[test]
    fn a_v3_key_wins_over_a_stale_name() {
        // The key is the identity: a name that now belongs to another program
        // must not change what the file asks for.
        let mut section = Section::new(Tab::Programs);
        section.keyed.push(crate::presets::KeyedEntry {
            key: r"program:HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{A}".into(),
            ticked: true,
            label: "Старое имя".into(),
        });
        let key = r"PROGRAM:hklm\software\microsoft\windows\currentversion\uninstall\{a}";
        assert_eq!(section.decides_key(key), Some(true));
        assert_eq!(section.decides_key(r"program:HKLM\OTHER"), None);
    }

    fn app(name: &str, key: &str) -> InstalledApp {
        InstalledApp {
            name: name.into(),
            version: Some("1.0".into()),
            publisher: Some("Vendor".into()),
            install_date: None,
            size_kb: Some(1024),
            install_location: None,
            uninstall_command: Some(r"C:\Program Files\App\unins000.exe".into()),
            quiet_uninstall: None,
            is_msi: false,
            product_code: None,
            key_path: key.into(),
            broken: false,
        }
    }

    #[test]
    fn a_saved_program_list_uses_registry_keys() {
        let mut view = AppsView::default();
        view.items = vec![
            app("7-Zip", r"HKLM\SOFTWARE\Uninstall\{A}"),
            app("Arduino", r"HKLM\SOFTWARE\Uninstall\{B}"),
        ];
        view.loaded = true;
        view.checked.insert(0);
        let section = view.preset_section();
        assert!(section.has_keys(), "программы пишутся ключами");
        assert!(section.ticks.is_empty(), "по именам ничего не пишем: {:?}", section.ticks);
        assert_eq!(section.keyed.len(), 2);
        assert!(section.keyed[0].ticked);
        assert!(!section.keyed[1].ticked);
        assert_eq!(section.keyed[0].label, "7-Zip");
        assert!(section.keyed[0].key.starts_with("program:"));
    }

    #[test]
    fn a_saved_program_list_loads_back_onto_the_same_rows() {
        let mut view = AppsView::default();
        view.items = vec![
            app("7-Zip", r"HKLM\SOFTWARE\Uninstall\{A}"),
            app("Arduino", r"HKLM\SOFTWARE\Uninstall\{B}"),
        ];
        view.loaded = true;
        view.checked.insert(1);
        let section = view.preset_section();
        // The saved text is what a file would contain.
        let mut preset = crate::presets::Preset::default();
        *preset.section_mut(Tab::Programs) = section;
        let text = crate::presets::render(&preset);
        let back = crate::presets::parse(&text);
        let section = back.section(Tab::Programs).expect("программы");
        view.checked.clear();
        let report = view.apply_section(section);
        assert_eq!(view.checked.iter().copied().collect::<Vec<_>>(), vec![1]);
        assert!(report.contains("не найдено 0"), "{report}");
        assert!(report.contains("цели по ключам"), "{report}");
    }
}
