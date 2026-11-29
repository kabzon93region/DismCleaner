//! "Настройки" tab: reversible Windows settings ported from the second project.
//!
//! Every row is one description from [`dism_rules::tweaks`]. Nothing is written
//! until the user ticks rows, presses «Применить отмеченные» and confirms the exact
//! list in the shared confirmation window; the run then passes the support window
//! like every other change.
//!
//! Two rules make the tab safe:
//!
//! * **Before is read, not assumed.** A setting whose current value cannot be read
//!   is refused: without "before" there is nothing to go back to.
//! * **After is checked.** Once written, the value is read again; if it does not
//!   match what was written, the row says "ошибка", not "готово".
//!
//! What was changed is kept in a small journal in memory (and in the log file), so
//! «Вернуть как было» puts back exactly the values that were there.

use std::collections::HashSet;

use eframe::egui;
use egui::{Color32, RichText};

use dism_rules::actions::{self, Ctx, Policy};
use dism_rules::tweaks::{
    self, Lookup, Risk, TweakDef, TweakState, WindowsTweakProbe,
};
use dism_rules::{RuleSet, SysProbe};

/// One row of the list.
struct Row {
    def: TweakDef,
    state: TweakState,
}

/// A change that was made and can be put back.
#[derive(Clone)]
struct Change {
    id: &'static str,
    title: String,
    /// Values as they were before the change, one per target.
    before: Vec<Lookup>,
    /// When it happened, for the journal.
    at: String,
}

/// What the user confirmed and what will run after the support window.
#[derive(Clone)]
struct Job {
    /// `Apply(true)` turns settings on, `Revert` puts the saved values back.
    kind: Kind,
    /// Row index and the values read right before the change.
    items: Vec<(usize, Vec<Lookup>)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Apply(bool),
    Revert,
}

#[derive(Default)]
pub struct TweaksView {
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

impl TweaksView {
    /// Read every setting once.
    fn reload(&mut self) {
        let probe = WindowsTweakProbe;
        self.rows = tweaks::catalog()
            .into_iter()
            .map(|def| Row {
                state: tweaks::detect(&def, &probe),
                def,
            })
            .collect();
        self.ticks.clear();
        self.loaded = true;
    }

    pub fn ensure_loaded(&mut self) {
        if !self.loaded {
            self.reload();
        }
    }

    /// Read the current values again.
    ///
    /// A preset run changes the registry behind this tab's back, so after one the
    /// tab must not keep showing the states it read before.
    pub fn refresh(&mut self) {
        self.reload();
    }

    /// Ticked settings as a preset section.
    ///
    /// Only ticked rows are written: a preset says what to turn on, and everything
    /// else stays exactly as it is now.
    pub fn preset_section(&self) -> crate::presets::Section {
        let mut section = crate::presets::Section::new(crate::presets::Tab::Tweaks);
        for (index, row) in self.rows.iter().enumerate() {
            if self.ticks.contains(&index) {
                section.ticks.push(row.def.id.to_string());
            }
        }
        section
    }

    /// Tick the settings a preset names; returns a line for the report.
    pub fn apply_section(&mut self, section: &crate::presets::Section) -> String {
        self.ensure_loaded();
        // "Tick everything this version knows" would write every setting at once.
        // For cleanup rules that is a useful white list; for Windows settings it
        // is never what a person meant.
        if section.mode == crate::presets::Mode::White {
            return dism_rules::tr!("настройки Windows: белый список для этого раздела не поддерживается")
                .to_string();
        }
        let mut ticked = 0usize;
        for (index, row) in self.rows.iter().enumerate() {
            if section.decides(row.def.id) == Some(true) && self.ticks.insert(index) {
                ticked += 1;
            }
        }
        let mut missed = 0usize;
        for name in section.ticks.iter().chain(section.keeps.iter()) {
            let wanted = name.trim();
            if !self
                .rows
                .iter()
                .any(|row| row.def.id.eq_ignore_ascii_case(wanted))
            {
                missed += 1;
            }
        }
        dism_rules::tf!("настройки Windows: отмечено {0}, не найдено {1}", format!("{:}", ticked), format!("{:}", missed))
    }

    /// Number of settings that were changed and can be put back.
    fn change_count(&self) -> usize {
        self.journal.len()
    }

    /// Build the confirmation dialog for a job.
    fn dialog(&self, job: &Job) -> crate::confirm_dialog::Dialog {
        let (title, verb) = match job.kind {
            Kind::Apply(_) => (dism_rules::tr!("Включить настройки?"), dism_rules::tr!("Включить")),
            Kind::Revert => (dism_rules::tr!("Вернуть как было?"), dism_rules::tr!("Вернуть")),
        };
        let mut dialog = crate::confirm_dialog::Dialog::new(dism_rules::tr!("Подтверждение"), title, verb).fact(dism_rules::tf!("Настроек: {0}", format!("{:}", job.items.len())));
        for (index, before) in &job.items {
            let Some(row) = self.rows.get(*index) else {
                continue;
            };
            let was = before
                .first()
                .map(describe_lookup)
                .unwrap_or_else(|| dism_rules::tr!("неизвестно").to_string());
            let will = match job.kind {
                Kind::Apply(_) => row
                    .def
                    .targets
                    .first()
                    .map(|target| describe_data(&target.on))
                    .unwrap_or_default(),
                Kind::Revert => was.clone(),
            };
            dialog
                .facts
                .push(dism_rules::tf!("{0}: было «{1}», станет «{2}»", format!("{:}", row.def.title), format!("{:}", was), format!("{:}", will)));
        }
        dialog.note = Some(
            dism_rules::tr!("Изменения обратимы: «Вернуть как было» восстановит прежние значения. Перезагрузка обычно не нужна.")
                .to_string(),
        );
        dialog
    }

    /// Draw the tab.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        rules: &RuleSet,
        probe: &dyn SysProbe,
        allow_mutations: bool,
    ) {
        self.ensure_loaded();
        self.toolbar(ui);
        self.status_line(ui);
        ui.separator();
        self.list(ui);
        self.dialogs(ctx, rules, probe, allow_mutations);
        self.gate_window(ctx, rules, probe, allow_mutations);
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui
                .button(dism_rules::tr!("Обновить"))
                .on_hover_text(dism_rules::tr!("Прочитать текущие значения заново"))
                .clicked()
            {
                self.reload();
            }
            let ticks = self.ticks.len();
            let changes = self.change_count();
            if ui
                .add_enabled(ticks > 0, egui::Button::new(
                    RichText::new(dism_rules::tf!("Включить отмеченные ({0})", format!("{:}", ticks))).strong(),
                ))
                .on_hover_text(dism_rules::tr!("Записать выбранные значения; сначала будет подтверждение"))
                .clicked()
            {
                self.confirm = Some(self.apply_job());
            }
            if ui
                .add_enabled(changes > 0, egui::Button::new(dism_rules::tf!("Вернуть как было ({0})", format!("{:}", changes))))
                .on_hover_text(dism_rules::tr!("Восстановить значения, которые были до изменений"))
                .clicked()
            {
                self.confirm = Some(self.revert_job());
            }
        });
    }

    fn apply_job(&self) -> Job {
        let probe = WindowsTweakProbe;
        let mut items = Vec::new();
        let mut indexes: Vec<usize> = self.ticks.iter().copied().collect();
        indexes.sort();
        for index in indexes {
            let Some(row) = self.rows.get(index) else {
                continue;
            };
            items.push((index, tweaks::snapshot(&row.def, &probe)));
        }
        Job {
            kind: Kind::Apply(true),
            items,
        }
    }

    fn revert_job(&self) -> Job {
        let mut items = Vec::new();
        for (index, row) in self.rows.iter().enumerate() {
            for change in self.journal.iter().rev() {
                if change.id == row.def.id {
                    items.push((index, change.before.clone()));
                    break;
                }
            }
        }
        Job {
            kind: Kind::Revert,
            items,
        }
    }

    fn status_line(&mut self, ui: &mut egui::Ui) {
        let mut text = self.status.clone();
        if text.is_empty() {
            let verified = self.rows.iter().filter(|row| row.def.checked).count();
            text = dism_rules::tf!("настроек: {0}   проверено на Windows 10/11: {1}   изменено: {2}", format!("{:}", self.rows.len()), format!("{:}", verified), format!("{:}", self.journal.len()));
        }
        ui.allocate_ui(egui::vec2(ui.available_width(), 18.0), |ui| {
            if !text.is_empty() {
                ui.label(RichText::new(text).small().weak());
            }
        });
    }

    fn list(&mut self, ui: &mut egui::Ui) {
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
                        .id_salt("tweaks_list")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for index in 0..self.rows.len() {
                                let title = self.rows[index].def.title;
                                let state = self.rows[index].state;
                                self.row(ui, index, title, state);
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
                        .id_salt("tweaks_details")
                        .auto_shrink([false, false])
                        .show(ui, |ui| self.details(ui));
                },
            );
        });
    }

    fn row(&mut self, ui: &mut egui::Ui, index: usize, title: &'static str, state: TweakState) {
        let mut ticked = self.ticks.contains(&index);
        let height = 28.0;
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), height), egui::Sense::click());
        let box_rect = egui::Rect::from_center_size(
            egui::pos2(rect.left() + 16.0, rect.center().y),
            egui::vec2(14.0, 14.0),
        );
        if ui.is_rect_visible(rect) {
            if self.selected == Some(index) {
                ui.painter()
                    .rect_filled(rect, 3.0, ui.visuals().selection.bg_fill);
            } else if response.hovered() {
                ui.painter()
                    .rect_filled(rect, 3.0, ui.visuals().widgets.hovered.bg_fill);
            }
            let colour = ui.visuals().text_color();
            if ticked {
                ui.painter()
                    .rect_filled(box_rect, 2.0, egui::Color32::from_rgb(70, 130, 180));
                ui.painter().rect_stroke(
                    box_rect,
                    2.0,
                    egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(40, 90, 130)),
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
                    egui::Stroke::new(1.0, ui.visuals().widgets.inactive.fg_stroke.color),
                    egui::StrokeKind::Inside,
                );
            }
            let text = egui::pos2(box_rect.right() + 8.0, rect.center().y);
            ui.painter().text(
                text,
                egui::Align2::LEFT_CENTER,
                title,
                egui::FontId::proportional(crate::app::FONT_MIN),
                colour,
            );
            let state_text = state.label();
            let state_colour = state_colour(state);
            ui.painter().text(
                egui::pos2(rect.right() - 8.0, rect.center().y),
                egui::Align2::RIGHT_CENTER,
                state_text,
                egui::FontId::proportional(crate::app::FONT_MIN),
                state_colour,
            );
        }
        let box_clicked = response.clicked() && ui.rect_contains_pointer(box_rect);
        if box_clicked {
            ticked = !ticked;
        } else if response.clicked() {
            self.selected = Some(index);
        }
        if ticked {
            self.ticks.insert(index);
        } else {
            self.ticks.remove(&index);
        }
    }

    fn details(&self, ui: &mut egui::Ui) {
        let Some(index) = self.selected else {
            ui.label(
                RichText::new(dism_rules::tr!("Выберите настройку слева, чтобы увидеть подробности"))
                    .small()
                    .weak(),
            );
            return;
        };
        let Some(row) = self.rows.get(index) else {
            return;
        };
        ui.label(RichText::new(row.def.title).strong());
        ui.label(
            RichText::new(dism_rules::tf!("{0}  ·  риск: {1}", format!("{:}", row.def.group), format!("{:}", row.def.risk.label())))
                .small()
                .weak(),
        );
        ui.label(RichText::new(dism_rules::tf!("Область: {0}", format!("{:}", row.def.scope.label()))).small().weak());
        ui.add_space(4.0);
        ui.label(RichText::new(row.def.description));
        ui.add_space(6.0);
        ui.label(
            RichText::new(dism_rules::tf!("Сейчас: {0}", format!("{:}", row.state.label())))
                .small()
                .color(state_colour(row.state)),
        );
        if !row.def.checked {
            ui.label(
                RichText::new(
                    dism_rules::tr!("Не проверено на Windows 10 и 11: значение описано по документации Windows, но эффект ещё не подтверждён."),
                )
                .small()
                .weak(),
            );
        }
        if row.def.risk == Risk::Critical {
            ui.label(
                RichText::new(dism_rules::tr!("Критический риск: переносить только отдельной задачей."))
                    .small()
                    .color(Color32::LIGHT_RED),
            );
        }
        ui.add_space(6.0);
        for target in &row.def.targets {
            ui.label(RichText::new(&target.key).small().monospace().weak());
            let name = target.name.clone().unwrap_or_else(|| dism_rules::tr!("(по умолчанию)").to_string());
            ui.label(RichText::new(format!("{name} = {}", describe_data(&target.on))).small().weak());
        }
    }

    /// Show the confirmation window and start waiting for the support window.
    fn dialogs(&mut self, ctx: &egui::Context, _rules: &RuleSet, _probe: &dyn SysProbe, allow: bool) {
        let Some(job) = self.confirm.clone() else {
            return;
        };
        let mut dialog = self.dialog(&job);
        if !allow {
            dialog = dialog.enabled(false);
            dialog
                .warnings
                .push(dism_rules::tr!("Изменение системы запрещено: программа не установлена или правила не проверены.").to_string());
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

    fn gate_window(
        &mut self,
        ctx: &egui::Context,
        rules: &RuleSet,
        probe: &dyn SysProbe,
        allow: bool,
    ) {
        match crate::support::step_gate(ctx, &mut self.gate, &mut self.pending) {
            crate::support::GateStep::Allowed(job) => {
                let text = self.execute(job, rules, probe, allow);
                self.result = Some(text.clone());
                self.status = text.replace('\n', "  ·  ");
            }
            crate::support::GateStep::Cancelled => {
                self.status = dism_rules::tr!("изменение отменено").to_string();
            }
            crate::support::GateStep::Pending => {}
        }
    }

    /// Write the values and check them by reading back.
    fn execute(&mut self, job: Job, rules: &RuleSet, probe: &dyn SysProbe, allow: bool) -> String {
        if !allow {
            return dism_rules::tr!("Изменение системы запрещено.").to_string();
        }
        let cancel = || false;
        let ctx = Ctx {
            probe,
            protect: &rules.protect,
            cancel: &cancel,
            allow_mutations: allow,
            policy: Policy::REPORT_ONLY,
        };
        let mut done = 0usize;
        let mut failed = 0usize;
        let mut lines: Vec<String> = Vec::new();
        for (index, before) in &job.items {
            let Some(row) = self.rows.get(*index) else {
                continue;
            };
            // A setting whose "before" could not be read cannot be put back, so it
            // is not changed at all.
            if matches!(job.kind, Kind::Apply(_)) && !tweaks::unrevertable(&row.def, before).is_empty()
            {
                failed += 1;
                lines.push(dism_rules::tf!("{0}: прежнее значение не прочитано — пропущено", format!("{:}", row.def.title)));
                continue;
            }
            let actions = match job.kind {
                Kind::Apply(on) => tweaks::apply_actions(&row.def, on),
                Kind::Revert => tweaks::revert_actions(&row.def, before),
            };
            let mut outcome = actions::Outcome::default();
            for action in &actions {
                let one = actions::run(action, &ctx, false);
                actions::merge(&mut outcome, one);
            }
            if outcome.errors > 0 {
                failed += 1;
                lines.push(dism_rules::tf!("{0}: {1} ошибок ({2})", format!("{:}", row.def.title), format!("{:}", outcome.errors), format!("{:}", outcome.notes.join("; "))));
                continue;
            }
            done += 1;
            match job.kind {
                Kind::Apply(_) => self.journal.push(Change {
                    id: row.def.id,
                    title: row.def.title.to_string(),
                    before: before.clone(),
                    at: dism_rules::winapi::local_time_text(),
                }),
                Kind::Revert => {
                    if let Some(position) = self.journal.iter().position(|c| c.id == row.def.id) {
                        self.journal.remove(position);
                    }
                }
            }
            lines.push(dism_rules::tf!("{0}: записано", format!("{:}", row.def.title)));
        }
        // Read everything again: "записано" is not the same as "получилось".
        self.reload();
        let mut mismatched = 0usize;
        if matches!(job.kind, Kind::Apply(true)) {
            for (index, _) in &job.items {
                if let Some(row) = self.rows.get(*index) {
                    if row.state != TweakState::On {
                        mismatched += 1;
                        lines.push(dism_rules::tf!("{0}: после записи состояние «{1}», ожидалось «включено»", format!("{:}", row.def.title), format!("{:}", row.state.label())));
                    }
                }
            }
        }
        for line in &lines {
            crate::logging::info(dism_rules::tf!("настройки: {0}", format!("{:}", line)));
        }
        let mut text = dism_rules::tf!("выполнено {0}, ошибок {1}", format!("{:}", done), format!("{:}", failed));
        if mismatched > 0 {
            text.push_str(&dism_rules::tf!(", не совпало после записи {0}", format!("{:}", mismatched)));
        }
        if !lines.is_empty() {
            text.push('\n');
            text.push_str(&lines.join("\n"));
        }
        text
    }

    /// Text of the last finished change, once.
    pub fn take_fresh(&mut self) -> Option<String> {
        self.result.take().map(|text| {
            dism_rules::tf!("Настройки Windows\n\n{0}", format!("{:}", text))
        })
    }

    pub fn is_busy(&self) -> bool {
        false
    }

    pub fn poll_background(&mut self, _ctx: &egui::Context) {}
}

fn describe_lookup(lookup: &Lookup) -> String {
    match lookup {
        Lookup::Dword(value) => value.to_string(),
        Lookup::Text(text) => text.clone(),
        Lookup::Missing => dism_rules::tr!("не задано").to_string(),
        Lookup::Unknown => dism_rules::tr!("неизвестно").to_string(),
    }
}

fn describe_data(data: &tweaks::RegData) -> String {
    data.as_text()
}

fn state_colour(state: TweakState) -> Color32 {
    match state {
        TweakState::On => Color32::from_rgb(140, 200, 140),
        TweakState::Off => Color32::GRAY,
        TweakState::Mixed => Color32::from_rgb(230, 190, 120),
        TweakState::Unavailable => Color32::LIGHT_RED,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_confirmation_lists_every_setting_with_before_and_after() {
        let mut view = TweaksView::default();
        view.ensure_loaded();
        let index = view
            .rows
            .iter()
            .position(|row| row.def.id == "CTX-14")
            .expect("CTX-14 в каталоге");
        view.ticks.insert(index);
        view.selected = Some(index);
        let probe = WindowsTweakProbe;
        let before = tweaks::snapshot(&view.rows[index].def, &probe);
        let job = Job {
            kind: Kind::Apply(true),
            items: vec![(index, before)],
        };
        let dialog = view.dialog(&job);
        assert!(dialog.headline.contains("Включить"), "{}", dialog.headline);
        assert_eq!(dialog.facts.len(), 2, "{:?}", dialog.facts);
        assert!(
            dialog.facts[1].contains(view.rows[index].def.title),
            "{:?}",
            dialog.facts
        );
        assert!(
            dialog.facts[1].contains("станет"),
            "{:?}",
            dialog.facts
        );
    }

    #[test]
    fn reverting_asks_to_restore_the_saved_values() {
        let mut view = TweaksView::default();
        view.ensure_loaded();
        let index = view
            .rows
            .iter()
            .position(|row| row.def.id == "UI-11")
            .expect("UI-11 в каталоге");
        view.journal.push(Change {
            id: view.rows[index].def.id,
            title: view.rows[index].def.title.to_string(),
            before: vec![Lookup::Dword(1)],
            at: "тест".to_string(),
        });
        let job = view.revert_job();
        assert_eq!(job.items.len(), 1);
        assert!(matches!(job.kind, Kind::Revert));
        let dialog = view.dialog(&job);
        assert!(dialog.headline.contains("Вернуть"), "{}", dialog.headline);
        assert!(
            dialog.facts[1].contains("было «1», станет «1»"),
            "{:?}",
            dialog.facts
        );
    }

    #[test]
    fn every_row_has_a_state_after_loading() {
        let mut view = TweaksView::default();
        view.ensure_loaded();
        assert!(!view.rows.is_empty());
        assert!(view.rows.iter().all(|row| row.state != TweakState::Unavailable
            || row.def.checked == false));
    }

    #[test]
    fn ticked_rows_become_a_preset_section_and_come_back() {
        let mut view = TweaksView::default();
        view.ensure_loaded();
        let index = view
            .rows
            .iter()
            .position(|row| row.def.id == "PRIV-01")
            .expect("PRIV-01");
        view.ticks.insert(index);
        let section = view.preset_section();
        assert_eq!(section.ticks, vec!["PRIV-01".to_string()]);
        assert_eq!(section.mode, crate::presets::Mode::Black);

        let mut fresh = TweaksView::default();
        let report = fresh.apply_section(&section);
        assert!(report.contains("отмечено 1"), "{report}");
        let back = fresh
            .rows
            .iter()
            .position(|row| row.def.id == "PRIV-01")
            .expect("PRIV-01");
        assert!(fresh.ticks.contains(&back));
    }

    #[test]
    fn an_unknown_setting_in_a_preset_is_counted_not_ticked() {
        let mut view = TweaksView::default();
        view.ensure_loaded();
        let mut section = crate::presets::Section::new(crate::presets::Tab::Tweaks);
        section.ticks.push("PRIV-01".to_string());
        section.ticks.push("PRIV-99".to_string());
        let report = view.apply_section(&section);
        assert!(report.contains("отмечено 1"), "{report}");
        assert!(report.contains("не найдено 1"), "{report}");
        assert_eq!(view.ticks.len(), 1);
    }

    #[test]
    fn a_white_list_of_windows_settings_is_refused_and_ticks_nothing() {
        let mut view = TweaksView::default();
        view.ensure_loaded();
        let mut section = crate::presets::Section::new(crate::presets::Tab::Tweaks);
        section.mode = crate::presets::Mode::White;
        let report = view.apply_section(&section);
        assert!(report.contains("белый список"), "{report}");
        assert!(view.ticks.is_empty(), "{:?}", view.ticks);
    }
}
