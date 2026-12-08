//! "Службы" tab: a short curated list of Windows services whose start type can be
//! changed and put back.
//!
//! Every row is one description from [`dism_rules::services`]. Nothing is written
//! until the user ticks rows, presses «Отключить отмеченные» and confirms the exact
//! list; the change then passes the support window like every other change.
//!
//! Three rules make the tab safe:
//!
//! * **Only the curated list.** Security centre, Defender and Windows Update are
//!   not here on purpose: a program that offers to disable them in one click is
//!   worse than one that does not.
//! * **Before is read, not assumed.** The current start type is read right before
//!   the change and kept in a journal, so «Вернуть как было» puts back exactly the
//!   previous type — automatic, manual or anything else.
//! * **After is checked.** Once written, the value is read again; a mismatch is
//!   reported as an error, not as "готово".
//!
//! Only the start type changes: the program does not stop services, does not
//! delete them and does not touch their dependencies.

use std::collections::HashSet;

use eframe::egui;
use egui::{Color32, RichText};

use dism_rules::services::{
    self, ServiceDef, ServiceLookup, ServiceProbe, ServiceState, StartMode, WindowsServiceProbe,
};

/// One row of the list.
struct Row {
    def: ServiceDef,
    state: ServiceState,
}

/// A change that was made and can be put back.
#[derive(Clone)]
struct Change {
    id: &'static str,
    before: StartMode,
    at: String,
}

/// What the user confirmed and what will run after the support window.
#[derive(Clone)]
struct Job {
    kind: Kind,
    /// Row index and the type to put back for `Revert`.
    items: Vec<(usize, StartMode)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Disable,
    Revert,
}

/// Reading and writing start types, behind a trait so the logic can be tested
/// without a service manager.
pub trait ServiceHost {
    fn lookup(&self, service: &str) -> ServiceLookup;
    fn set_start(&mut self, service: &str, mode: StartMode) -> Result<(), String>;
}

/// The real service manager.
pub struct WindowsServiceHost;

impl ServiceHost for WindowsServiceHost {
    fn lookup(&self, service: &str) -> ServiceLookup {
        WindowsServiceProbe.lookup(service)
    }

    fn set_start(&mut self, service: &str, mode: StartMode) -> Result<(), String> {
        if dism_rules::winapi::set_service_start(service, mode.code()) {
            Ok(())
        } else {
            Err(dism_rules::tr!("Windows не дала изменить тип запуска").to_string())
        }
    }
}

#[derive(Default)]
pub struct ServicesView {
    rows: Vec<Row>,
    loaded: bool,
    selected: Option<usize>,
    ticks: HashSet<usize>,
    journal: Vec<Change>,
    status: String,
    /// Waiting for the confirmation window.
    confirm: Option<Job>,
    /// Confirmed; waiting behind the support window.
    gate: crate::support::Gate,
    pending: Option<Job>,
    result: Option<String>,
}

impl ServicesView {
    /// Is a question or the voluntary support window drawn above this tab?
    pub fn window_open(&self) -> bool {
        self.confirm.is_some() || self.gate.active()
    }

    /// Read every row once. Used by the window; tests pass their own host.
    pub fn ensure_loaded(&mut self) {
        if !self.loaded {
            let host = WindowsServiceHost;
            self.reload(&host);
        }
    }

    fn reload(&mut self, host: &dyn ServiceHost) {
        self.rows = services::catalog()
            .into_iter()
            .map(|def| Row {
                state: services::state(host.lookup(def.service)),
                def,
            })
            .collect();
        self.ticks.clear();
        self.loaded = true;
    }

    /// Number of changes that can be put back.
    fn change_count(&self) -> usize {
        self.journal.len()
    }

    fn row_selected(&self, index: usize) -> bool {
        self.selected == Some(index)
    }

    /// Rows that can be disabled right now.
    fn disable_candidates(&self) -> Vec<(usize, StartMode)> {
        self.ticks
            .iter()
            .filter_map(|index| {
                let row = self.rows.get(*index)?;
                match row.state {
                    ServiceState::Enabled(mode) => Some((*index, mode)),
                    _ => None,
                }
            })
            .collect()
    }

    fn disable_job(&self) -> Option<Job> {
        let items = self.disable_candidates();
        if items.is_empty() {
            None
        } else {
            Some(Job {
                kind: Kind::Disable,
                items,
            })
        }
    }

    fn revert_job(&self) -> Option<Job> {
        let mut items = Vec::new();
        for change in &self.journal {
            if let Some((index, _)) = self
                .rows
                .iter()
                .enumerate()
                .find(|(_, row)| row.def.id == change.id)
            {
                items.push((index, change.before));
            }
        }
        if items.is_empty() {
            None
        } else {
            Some(Job {
                kind: Kind::Revert,
                items,
            })
        }
    }

    /// Build the confirmation dialog for a job.
    fn dialog(&self, job: &Job) -> crate::confirm_dialog::Dialog {
        let (title, verb) = match job.kind {
            Kind::Disable => (dism_rules::tr!("Отключить службы?"), dism_rules::tr!("Отключить")),
            Kind::Revert => (dism_rules::tr!("Вернуть тип запуска?"), dism_rules::tr!("Вернуть")),
        };
        let mut dialog = crate::confirm_dialog::Dialog::new(dism_rules::tr!("Подтверждение"), title, verb).fact(
            match job.kind {
                Kind::Disable => dism_rules::tf!("Служб будет отключено: {0}", format!("{:}", job.items.len())),
                Kind::Revert => dism_rules::tf!("Служб будет возвращено: {0}", format!("{:}", job.items.len())),
            },
        );
        for (index, before) in &job.items {
            let Some(row) = self.rows.get(*index) else {
                continue;
            };
            let (from, to) = match job.kind {
                Kind::Disable => (row.state.label().to_string(), dism_rules::tr!("отключена").to_string()),
                Kind::Revert => (row.state.label().to_string(), before.label().to_string()),
            };
            dialog.targets.push(dism_rules::tf!("{0}  ·  {1}: было «{2}», станет «{3}»", format!("{:}", row.def.title), format!("{:}", row.def.service), format!("{:}", from), format!("{:}", to)));
        }
        dialog.note = Some(if matches!(job.kind, Kind::Disable) {
            dism_rules::tr!("Служба остановится после перезагрузки. Применить сейчас можно только изменение типа запуска; остановка идёт отдельно, средствами Windows.")
                .to_string()
        } else {
            dism_rules::tr!("Вернётся ровно тот тип запуска, который был до изменения.").to_string()
        });
        dialog
    }

    /// Draw the tab and handle its windows.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        host: &mut dyn ServiceHost,
        allow: bool,
    ) {
        self.ensure_loaded();
        self.dialogs(ctx, allow);
        self.gate_window(ctx, host, allow);
        self.status_bar(ui);
        ui.add_space(4.0);
        let full = ui.available_size();
        let details_w = 340.0_f32.min(full.x * 0.4);
        let list_w = (full.x - details_w - 12.0).max(320.0);
        let list_h = full.y.max(120.0);
        ui.horizontal(|ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(list_w, list_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("services_list")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for index in 0..self.rows.len() {
                                self.row(ui, index);
                            }
                        });
                },
            );
            ui.separator();
            ui.allocate_ui_with_layout(
                egui::vec2(details_w, list_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("services_details")
                        .auto_shrink([false, false])
                        .show(ui, |ui| self.details(ui));
                },
            );
        });
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui
                .button(dism_rules::tr!("Обновить"))
                .on_hover_text(dism_rules::tr!("Перечитать типы запуска у служб"))
                .clicked()
            {
                let host = WindowsServiceHost;
                self.reload(&host);
                self.status = dism_rules::tr!("список обновлён").to_string();
            }
            let candidates = self.ticks.iter().filter(|index| {
                self.rows
                    .get(**index)
                    .map(|row| row.state.can_change() && !row.state.is_disabled())
                    .unwrap_or(false)
            }).count();
            if ui
                .add_enabled(
                    candidates > 0,
                    egui::Button::new(dism_rules::tf!("Отключить отмеченные ({0})", format!("{:}", candidates))),
                )
                .clicked()
            {
                self.confirm = self.disable_job();
            }
            if ui
                .add_enabled(self.change_count() > 0, egui::Button::new(dism_rules::tf!("Вернуть как было ({0})", format!("{:}", self.change_count()))))
                .clicked()
            {
                self.confirm = self.revert_job();
            }
            ui.separator();
            ui.label(
                RichText::new(dism_rules::tf!("служб: {0}   изменено: {1}", format!("{:}", self.rows.len()), format!("{:}", self.journal.len())))
                .small()
                .color(crate::theme::muted()),
            );
        });
        if !self.status.is_empty() {
            ui.label(RichText::new(&self.status).small().color(crate::theme::muted()));
        }
    }

    fn row(&mut self, ui: &mut egui::Ui, index: usize) {
        let Some(row) = self.rows.get(index) else {
            return;
        };
        let title = row.def.title;
        let state = row.state;
        let selectable = state.can_change();
        let mut ticked = self.ticks.contains(&index);
        let height = 28.0;
        let (rect, response) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), height),
            egui::Sense::click(),
        );
        let selected = self.row_selected(index);
        let pal = crate::theme::current();
        if selected {
            ui.painter().rect_filled(rect, 2.0, pal.selected_bg);
        }
        let box_rect = egui::Rect::from_min_size(
            egui::pos2(rect.left() + 6.0, rect.center().y - 8.0),
            egui::vec2(16.0, 16.0),
        );
        if ticked {
            ui.painter()
                .rect_filled(box_rect, 2.0, pal.accent_fill);
            ui.painter().rect_stroke(
                box_rect,
                2.0,
                egui::Stroke::new(1.0_f32, pal.accent_fill.gamma_multiply(0.65)),
                egui::StrokeKind::Inside,
            );
            let check = vec![
                egui::pos2(box_rect.left() + 3.0, box_rect.center().y),
                egui::pos2(box_rect.left() + 6.5, box_rect.bottom() - 4.0),
                egui::pos2(box_rect.right() - 3.0, box_rect.top() + 4.0),
            ];
            ui.painter().add(egui::Shape::line(
                check,
                egui::Stroke::new(2.0_f32, Color32::WHITE),
            ));
        } else {
            ui.painter().rect_stroke(
                box_rect,
                2.0,
                egui::Stroke::new(1.0_f32, pal.border),
                egui::StrokeKind::Inside,
            );
        }
        let colour = if !selectable {
            pal.faint
        } else if selected {
            pal.selected_text
        } else {
            pal.text
        };
        let text = egui::pos2(box_rect.right() + 8.0, rect.center().y);
        ui.painter().text(
            text,
            egui::Align2::LEFT_CENTER,
            title,
            egui::FontId::proportional(crate::app::FONT_MIN),
            colour,
        );
        ui.painter().text(
            egui::pos2(rect.right() - 8.0, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            state.label(),
            egui::FontId::proportional(crate::app::FONT_MIN),
            state_colour(state, ui.visuals()),
        );
        let box_clicked = response.clicked() && ui.rect_contains_pointer(box_rect);
        if box_clicked && selectable {
            ticked = !ticked;
        } else if response.clicked() {
            self.selected = Some(index);
        }
        if selectable {
            if ticked {
                self.ticks.insert(index);
            } else {
                self.ticks.remove(&index);
            }
        } else {
            self.ticks.remove(&index);
        }
    }

    fn details(&self, ui: &mut egui::Ui) {
        let Some(index) = self.selected else {
            ui.label(
                RichText::new(dism_rules::tr!("Выберите службу слева, чтобы увидеть подробности"))
                    .small()
                    .color(crate::theme::muted()),
            );
            return;
        };
        let Some(row) = self.rows.get(index) else {
            return;
        };
        ui.label(RichText::new(row.def.title).strong());
        ui.label(
            RichText::new(dism_rules::tf!("{0}  ·  риск: {1}", format!("{:}", row.def.id), format!("{:}", row.def.risk.label())))
            .small()
            .color(crate::theme::muted()),
        );
        ui.label(
            RichText::new(dism_rules::tf!("Служба: {0}", format!("{:}", row.def.service)))
                .small()
                .monospace()
                .color(crate::theme::muted()),
        );
        ui.add_space(4.0);
        ui.label(RichText::new(row.def.description));
        ui.add_space(6.0);
        ui.label(
            RichText::new(dism_rules::tf!("Сейчас: {0}", format!("{:}", row.state.label())))
                .small()
                .color(state_colour(row.state, ui.visuals())),
        );
        if !row.def.checked {
            ui.label(
                RichText::new(
                    dism_rules::tr!("Не проверено на Windows 10 и 11: описание сверено с документацией Windows, но изменение типа запуска ещё не прогонялось."),
                )
                .small()
                .color(crate::theme::muted()),
            );
        }
        if let Some(change) = self.journal.iter().find(|change| change.id == row.def.id) {
            ui.label(
                RichText::new(dism_rules::tf!("Изменено в этой сессии: было «{0}», сейчас «{1}»", format!("{:}", change.before.label()), format!("{:}", row.state.label())))
                .small()
                .color(crate::theme::muted()),
            );
            ui.label(RichText::new(dism_rules::tf!("Когда: {0}", format!("{:}", change.at))).small().color(crate::theme::muted()));
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context, allow: bool) {
        let Some(job) = self.confirm.clone() else {
            return;
        };
        let mut dialog = self.dialog(&job);
        dialog.confirm_enabled = allow && !job.items.is_empty();
        if !allow {
            dialog.warnings.push(
                dism_rules::tr!("Изменение системы запрещено: программа запущена из небезопасного места.")
                    .to_string(),
            );
        }
        match crate::confirm_dialog::ask(ctx, &dialog) {
            Some(crate::confirm_dialog::Answer::Confirmed) => {
                self.confirm = None;
                self.pending = Some(job);
                self.gate.begin(ctx.input(|input| input.time));
            }
            Some(crate::confirm_dialog::Answer::Cancelled) => self.confirm = None,
            None => {}
        }
    }

    fn gate_window(&mut self, ctx: &egui::Context, host: &mut dyn ServiceHost, allow: bool) {
        match crate::support::step_gate(ctx, &mut self.gate, &mut self.pending) {
            crate::support::GateStep::Allowed(job) => {
                let text = self.execute(&job, host, allow);
                self.result = Some(text.clone());
                self.status = text.replace('\n', "  ·  ");
            }
            crate::support::GateStep::Cancelled => {
                self.status = dism_rules::tr!("изменение отменено").to_string();
            }
            crate::support::GateStep::Pending => {}
        }
    }

    /// Write the start types and check them by reading back.
    fn execute(&mut self, job: &Job, host: &mut dyn ServiceHost, allow: bool) -> String {
        if !allow {
            return dism_rules::tr!("Изменение системы запрещено.").to_string();
        }
        let mut done = 0usize;
        let mut failed = 0usize;
        let mut lines: Vec<String> = Vec::new();
        for (index, before) in &job.items {
            let Some(row) = self.rows.get(*index) else {
                continue;
            };
            let service = row.def.service;
            let title = row.def.title;
            let target = match job.kind {
                Kind::Disable => StartMode::Disabled,
                Kind::Revert => *before,
            };
            if let Err(error) = host.set_start(service, target) {
                failed += 1;
                lines.push(format!("{title}: {error}"));
                continue;
            }
            // Written is not the same as happened: read the type again.
            let actual = services::state(host.lookup(service));
            let matches = match (job.kind, actual) {
                (Kind::Disable, ServiceState::Disabled) => true,
                (Kind::Revert, ServiceState::Enabled(mode)) => mode == target,
                (Kind::Revert, ServiceState::Disabled) => target.is_disabled(),
                _ => false,
            };
            if !matches {
                failed += 1;
                lines.push(dism_rules::tf!("{0}: после записи состояние «{1}»", format!("{:}", title), format!("{:}", actual.label())));
                continue;
            }
            done += 1;
            match job.kind {
                Kind::Disable => self.journal.push(Change {
                    id: row.def.id,
                    before: *before,
                    at: dism_rules::winapi::local_time_text(),
                }),
                Kind::Revert => {
                    if let Some(position) = self.journal.iter().position(|c| c.id == row.def.id) {
                        self.journal.remove(position);
                    }
                }
            }
            lines.push(dism_rules::tf!("{0}: записано", format!("{:}", title)));
        }
        self.reload(host);
        for line in &lines {
            crate::logging::info(dism_rules::tf!("службы: {0}", format!("{:}", line)));
        }
        let mut text = dism_rules::tf!("выполнено {0}, ошибок {1}", format!("{:}", done), format!("{:}", failed));
        if !lines.is_empty() {
            text.push('\n');
            text.push_str(&lines.join("\n"));
        }
        text
    }

    pub fn take_fresh(&mut self) -> Option<String> {
        self.result.take()
    }
}

fn state_colour(state: ServiceState, visuals: &egui::Visuals) -> Color32 {
    let p = crate::theme::of(visuals);
    match state {
        ServiceState::Disabled => p.warn,
        ServiceState::Enabled(_) => p.muted,
        ServiceState::Missing | ServiceState::Unavailable => p.faint,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::rc::Rc;

    /// A service manager substituted by a table.
    #[derive(Clone, Default)]
    struct FakeHost {
        values: Rc<RefCell<HashMap<String, u32>>>,
        fail: Rc<RefCell<HashSet<String>>>,
    }

    impl FakeHost {
        fn with(service: &str, code: u32) -> FakeHost {
            let host = FakeHost::default();
            host.values.borrow_mut().insert(service.to_string(), code);
            host
        }

        fn failing(self, service: &str) -> FakeHost {
            self.fail.borrow_mut().insert(service.to_string());
            self
        }

        fn code(&self, service: &str) -> Option<u32> {
            self.values.borrow().get(service).copied()
        }
    }

    impl ServiceHost for FakeHost {
        fn lookup(&self, service: &str) -> ServiceLookup {
            match self.values.borrow().get(service) {
                Some(code) => ServiceLookup::Start(*code),
                None => ServiceLookup::Missing,
            }
        }

        fn set_start(&mut self, service: &str, mode: StartMode) -> Result<(), String> {
            if self.fail.borrow().contains(service) {
                return Err("отказано в доступе".to_string());
            }
            self.values
                .borrow_mut()
                .insert(service.to_string(), mode.code());
            Ok(())
        }
    }

    fn loaded(host: &FakeHost) -> ServicesView {
        let mut view = ServicesView::default();
        view.reload(host);
        view
    }

    fn index_of(view: &ServicesView, id: &str) -> usize {
        view.rows
            .iter()
            .position(|row| row.def.id == id)
            .unwrap_or_else(|| panic!("{id} в списке"))
    }

    #[test]
    fn rows_show_what_the_service_manager_says() {
        let host = FakeHost::with("WSearch", 2);
        let view = loaded(&host);
        let index = index_of(&view, "SVC-19");
        assert_eq!(
            view.rows[index].state,
            ServiceState::Enabled(StartMode::Automatic)
        );
        // A service nobody installed is not offered for a change.
        let other = index_of(&view, "SVC-20");
        assert_eq!(view.rows[other].state, ServiceState::Missing);
        assert!(!view.rows[other].state.can_change());
    }

    #[test]
    fn only_ticked_and_changeable_rows_enter_the_job() {
        let host = FakeHost::with("WSearch", 2);
        let mut view = loaded(&host);
        let search = index_of(&view, "SVC-19");
        let missing = index_of(&view, "SVC-20");
        view.ticks.insert(search);
        view.ticks.insert(missing);
        let job = view.disable_job().expect("работа");
        assert_eq!(job.items, vec![(search, StartMode::Automatic)]);
    }

    #[test]
    fn the_dialog_shows_the_exact_change() {
        let host = FakeHost::with("WSearch", 2);
        let mut view = loaded(&host);
        let search = index_of(&view, "SVC-19");
        view.ticks.insert(search);
        let job = view.disable_job().expect("работа");
        let dialog = view.dialog(&job);
        assert!(dialog.headline.contains("Отключить"), "{}", dialog.headline);
        assert!(
            dialog.targets[0].contains("было «автоматически», станет «отключена»"),
            "{:?}",
            dialog.targets
        );
        assert!(
            dialog.note.as_deref().unwrap_or("").contains("перезагрузки"),
            "{:?}",
            dialog.note
        );
    }

    #[test]
    fn a_disabled_service_is_reported_and_removed_from_the_job() {
        let host = FakeHost::with("WSearch", 4);
        let mut view = loaded(&host);
        let search = index_of(&view, "SVC-19");
        assert_eq!(view.rows[search].state, ServiceState::Disabled);
        view.ticks.insert(search);
        assert!(view.disable_job().is_none(), "отключать нечего");
    }

    #[test]
    fn disabling_writes_the_type_and_keeps_a_journal() {
        let host = FakeHost::with("WSearch", 2);
        let mut view = loaded(&host);
        let search = index_of(&view, "SVC-19");
        view.ticks.insert(search);
        let job = view.disable_job().expect("работа");
        let mut host = host;
        let text = view.execute(&job, &mut host, true);
        assert!(text.contains("выполнено 1"), "{text}");
        assert_eq!(host.code("WSearch"), Some(4));
        assert_eq!(view.journal.len(), 1);
        assert_eq!(view.journal[0].before, StartMode::Automatic);
        assert_eq!(view.rows[search].state, ServiceState::Disabled);
    }

    #[test]
    fn reverting_puts_back_the_previous_type() {
        let host = FakeHost::with("WSearch", 3);
        let mut view = loaded(&host);
        let search = index_of(&view, "SVC-19");
        view.ticks.insert(search);
        let job = view.disable_job().expect("работа");
        let mut host = host;
        assert!(view.execute(&job, &mut host, true).contains("выполнено 1"));
        let back = view.revert_job().expect("откат");
        assert_eq!(back.items, vec![(search, StartMode::Manual)]);
        let text = view.execute(&back, &mut host, true);
        assert!(text.contains("выполнено 1"), "{text}");
        assert_eq!(host.code("WSearch"), Some(3));
        assert!(view.journal.is_empty());
    }

    #[test]
    fn a_refused_write_is_an_error_not_a_success() {
        let host = FakeHost::with("WSearch", 2).failing("WSearch");
        let mut view = loaded(&host);
        let search = index_of(&view, "SVC-19");
        view.ticks.insert(search);
        let job = view.disable_job().expect("работа");
        let mut host = host;
        let text = view.execute(&job, &mut host, true);
        assert!(text.contains("ошибок 1"), "{text}");
        assert!(text.contains("отказано в доступе"), "{text}");
        assert!(view.journal.is_empty(), "неудачное изменение не попадает в журнал");
        assert_eq!(host.code("WSearch"), Some(2));
    }

    #[test]
    fn a_forbidden_run_changes_nothing() {
        let host = FakeHost::with("WSearch", 2);
        let mut view = loaded(&host);
        let search = index_of(&view, "SVC-19");
        view.ticks.insert(search);
        let job = view.disable_job().expect("работа");
        let mut host = host;
        let text = view.execute(&job, &mut host, false);
        assert!(text.contains("запрещено"), "{text}");
        assert_eq!(host.code("WSearch"), Some(2));
        assert!(view.journal.is_empty());
    }

    #[test]
    fn a_written_but_unread_type_is_reported() {
        // The manager accepted the write and then reports a different type.
        // Pretending "готово" here would be a lie.
        let host = FakeHost::with("WSearch", 2);
        let mut view = loaded(&host);
        let search = index_of(&view, "SVC-19");
        view.ticks.insert(search);
        let job = view.disable_job().expect("работа");
        let mut stubborn = StubbornHost;
        let text = view.execute(&job, &mut stubborn, true);
        assert!(text.contains("ошибок 1"), "{text}");
        assert!(text.contains("после записи"), "{text}");
    }

    /// Accepts writes but keeps reporting "automatic".
    struct StubbornHost;

    impl ServiceHost for StubbornHost {
        fn lookup(&self, _service: &str) -> ServiceLookup {
            ServiceLookup::Start(2)
        }
        fn set_start(&mut self, _service: &str, _mode: StartMode) -> Result<(), String> {
            Ok(())
        }
    }

}
