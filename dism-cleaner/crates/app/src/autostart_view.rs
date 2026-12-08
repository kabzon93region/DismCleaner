//! "Автозагрузка" page: programs Windows starts by itself, with a reversible
//! «отключить».
//!
//! A row is one entry from [`dism_rules::autostart`]: a value in one of the four
//! `Run` keys or a file in one of the two Startup folders. Nothing is deleted:
//!
//! * a registry value is renamed to `Dism+++ disabled: <name>` in the same key;
//! * a Startup file is moved to `%LOCALAPPDATA%\DismCleaner\disabled-autostart`;
//! * «включить обратно» puts everything back, including entries disabled in an
//!   earlier session — the state is visible from the prefix and the folder, not
//!   from a journal that dies with the window.
//!
//! The page never starts or stops anything and never runs a command from the list:
//! commands are shown as text only. Every write is confirmed with the exact list
//! and passes the support window like every other change.

use std::collections::HashSet;

use eframe::egui;
use egui::{Color32, RichText};

use dism_rules::autostart::{self, AutostartHost, Entry, WindowsAutostartHost};

/// What the user confirmed and what will run after the support window.
#[derive(Clone)]
struct Job {
    kind: Kind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Hide every entry listed below.
    Disable,
    /// Bring every hidden entry back.
    Enable,
}

#[derive(Default)]
pub struct AutostartView {
    rows: Vec<Entry>,
    loaded: bool,
    selected: Option<usize>,
    /// Keys of the rows the user ticked.
    ticks: HashSet<String>,
    status: String,
    confirm: Option<Job>,
    gate: crate::support::Gate,
    pending: Option<Job>,
    result: Option<String>,
}

impl AutostartView {
    /// Is a question or the voluntary support window drawn above this tab?
    pub fn window_open(&self) -> bool {
        self.confirm.is_some() || self.gate.active()
    }

    pub fn ensure_loaded(&mut self) {
        if !self.loaded {
            let host = WindowsAutostartHost;
            self.reload(&host);
        }
    }

    fn reload(&mut self, host: &dyn AutostartHost) {
        self.rows = autostart::entries(host);
        self.ticks.clear();
        self.loaded = true;
    }

    fn disable_items(&self) -> Vec<Entry> {
        self.rows
            .iter()
            .filter(|entry| entry.enabled && self.ticks.contains(&entry.key()))
            .cloned()
            .collect()
    }

    fn enable_items(&self) -> Vec<Entry> {
        self.rows
            .iter()
            .filter(|entry| !entry.enabled)
            .cloned()
            .collect()
    }

    fn disable_job(&self) -> Option<Job> {
        if self.disable_items().is_empty() {
            None
        } else {
            Some(Job {
                kind: Kind::Disable,
            })
        }
    }

    fn enable_job(&self) -> Option<Job> {
        if self.enable_items().is_empty() {
            None
        } else {
            Some(Job {
                kind: Kind::Enable,
            })
        }
    }

    fn items(&self, job: &Job) -> Vec<Entry> {
        match job.kind {
            Kind::Disable => self.disable_items(),
            Kind::Enable => self.enable_items(),
        }
    }

    fn dialog(&self, job: &Job) -> crate::confirm_dialog::Dialog {
        let items = self.items(job);
        let (title, verb) = match job.kind {
            Kind::Disable => (dism_rules::tr!("Убрать из автозапуска?"), dism_rules::tr!("Убрать")),
            Kind::Enable => (dism_rules::tr!("Вернуть в автозапуск?"), dism_rules::tr!("Вернуть")),
        };
        let mut dialog = crate::confirm_dialog::Dialog::new(dism_rules::tr!("Подтверждение"), title, verb).fact(
            match job.kind {
                Kind::Disable => dism_rules::tf!("Программ будет убрано: {0}", format!("{:}", items.len())),
                Kind::Enable => dism_rules::tf!("Программ будет возвращено: {0}", format!("{:}", items.len())),
            },
        );
        for entry in items.iter().take(12) {
            dialog.targets.push(format!(
                "{}  ·  {}: {}",
                source_text(entry),
                entry.name,
                short_command(&entry.command)
            ));
        }
        if items.len() > 12 {
            dialog.hidden_targets = items.len() - 12;
        }
        dialog.note = Some(match job.kind {
            Kind::Disable => {
                dism_rules::tr!("Ничего не удаляется: значение реестра переименовывается, файл из папки автозапуска переносится в отключённые. Программа перестанет запускаться при входе, запустить её вручную можно как обычно.")
                    .to_string()
            }
            Kind::Enable => {
                dism_rules::tr!("Всё, что было убрано этой программой, вернётся на прежнее место.").to_string()
            }
        });
        dialog
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, host: &mut dyn AutostartHost, allow: bool) {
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
                        .id_salt("autostart_list")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            if self.rows.is_empty() {
                                ui.label(
                                    RichText::new(dism_rules::tr!("Windows не показала ни одной программы в автозапуске"))
                                        .small()
                                        .color(crate::theme::muted()),
                                );
                            }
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
                        .id_salt("autostart_details")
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
                .on_hover_text(dism_rules::tr!("Перечитать списки автозапуска"))
                .clicked()
            {
                let host = WindowsAutostartHost;
                self.reload(&host);
                self.status = dism_rules::tr!("список обновлён").to_string();
            }
            let disable = self.disable_items().len();
            if ui
                .add_enabled(
                    disable > 0,
                    egui::Button::new(dism_rules::tf!("Убрать из автозапуска ({0})", format!("{:}", disable))),
                )
                .clicked()
            {
                self.confirm = self.disable_job();
            }
            let enable = self.enable_items().len();
            if ui
                .add_enabled(
                    enable > 0,
                    egui::Button::new(dism_rules::tf!("Включить обратно ({0})", format!("{:}", enable))),
                )
                .clicked()
            {
                self.confirm = self.enable_job();
            }
            ui.separator();
            let hidden = self.rows.iter().filter(|entry| !entry.enabled).count();
            ui.label(
                RichText::new(dism_rules::tf!("программ: {0}   отключено этой программой: {1}", format!("{:}", self.rows.len()), format!("{:}", hidden)))
                .small()
                .color(crate::theme::muted()),
            );
        });
        if !self.status.is_empty() {
            ui.label(RichText::new(&self.status).small().color(crate::theme::muted()));
        }
    }

    fn row(&mut self, ui: &mut egui::Ui, index: usize) {
        let Some(entry) = self.rows.get(index) else {
            return;
        };
        let name = entry.name.clone();
        let enabled = entry.enabled;
        let source = entry.source.short();
        let key = entry.key();
        let mut ticked = self.ticks.contains(&key);
        let height = 28.0;
        let (rect, response) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), height),
            egui::Sense::click(),
        );
        let pal = crate::theme::current();
        if self.selected == Some(index) {
            ui.painter().rect_filled(rect, 2.0, pal.selected_bg);
        }
        // Only an entry that is currently enabled can be ticked: ticking a hidden
        // one would mean "hide it again", which is not what the button says.
        let selectable = enabled;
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
            ui.painter()
                .add(egui::Shape::line(check, egui::Stroke::new(2.0_f32, Color32::WHITE)));
        } else {
            ui.painter().rect_stroke(
                box_rect,
                2.0,
                egui::Stroke::new(1.0_f32, pal.border),
                egui::StrokeKind::Inside,
            );
        }
        let colour = if !enabled {
            pal.faint
        } else if self.selected == Some(index) {
            pal.selected_text
        } else {
            pal.text
        };
        ui.painter().text(
            egui::pos2(box_rect.right() + 8.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            &name,
            egui::FontId::proportional(crate::app::FONT_MIN),
            colour,
        );
        let state = if enabled { dism_rules::tr!("включена") } else { dism_rules::tr!("отключена") };
        ui.painter().text(
            egui::pos2(rect.right() - 8.0, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            format!("{source} · {state}"),
            egui::FontId::proportional(crate::app::FONT_MIN),
            if enabled { pal.muted } else { pal.warn },
        );
        let box_clicked = response.clicked() && ui.rect_contains_pointer(box_rect);
        if box_clicked && selectable {
            ticked = !ticked;
        } else if response.clicked() {
            self.selected = Some(index);
        }
        if selectable {
            if ticked {
                self.ticks.insert(key);
            } else {
                self.ticks.remove(&key);
            }
        } else {
            self.ticks.remove(&key);
        }
    }

    fn details(&self, ui: &mut egui::Ui) {
        let Some(index) = self.selected else {
            ui.label(
                RichText::new(dism_rules::tr!("Выберите программу слева, чтобы увидеть подробности"))
                    .small()
                    .color(crate::theme::muted()),
            );
            return;
        };
        let Some(entry) = self.rows.get(index) else {
            return;
        };
        ui.label(RichText::new(&entry.name).strong());
        ui.label(RichText::new(source_text(entry)).small().color(crate::theme::muted()));
        ui.add_space(4.0);
        ui.label(
            RichText::new(if entry.enabled {
                dism_rules::tr!("Сейчас включена: запускается при входе в Windows.")
            } else {
                dism_rules::tr!("Сейчас отключена этой программой: при входе не запускается.")
            })
            .small()
            .color(if entry.enabled {
                crate::theme::muted()
            } else {
                crate::theme::current().warn
            }),
        );
        ui.add_space(6.0);
        ui.label(RichText::new(dism_rules::tr!("Что запускается:")).small().color(crate::theme::muted()));
        ui.label(
            RichText::new(&entry.command)
                .small()
                .monospace()
                .color(crate::theme::muted()),
        );
        ui.add_space(6.0);
        ui.label(
            RichText::new(
                dism_rules::tr!("Отключение ничего не удаляет: значение реестра переименовывается, файл из папки автозапуска переносится. «Включить обратно» вернёт всё на место. Программа не запускает команды из этого списка."),
            )
            .small()
            .color(crate::theme::muted()),
        );
    }

    fn dialogs(&mut self, ctx: &egui::Context, allow: bool) {
        let Some(job) = self.confirm.clone() else {
            return;
        };
        let mut dialog = self.dialog(&job);
        dialog.confirm_enabled = allow && !self.items(&job).is_empty();
        if !allow {
            dialog.warnings.push(
                dism_rules::tr!("Изменение системы запрещено: программа запущена из небезопасного места.")
                    .to_string(),
            );
        }
        match crate::confirm_dialog::ask(ctx, &dialog) {
            Some(crate::confirm_dialog::Answer::Confirmed) => {
                self.confirm = None;
                self.pending = Some(job.clone());
                crate::logging::info(dism_rules::tf!(
                    "автозагрузка: подтверждено {0} записей",
                    format!("{:}", self.items(&job).len())
                ));
                self.gate.begin(ctx.input(|input| input.time));
            }
            Some(crate::confirm_dialog::Answer::Cancelled) => self.confirm = None,
            None => {}
        }
    }

    fn gate_window(&mut self, ctx: &egui::Context, host: &mut dyn AutostartHost, allow: bool) {
        match crate::support::step_gate(ctx, &mut self.gate, &mut self.pending) {
            crate::support::GateStep::Allowed(job) => {
                let text = self.execute(&job, host, allow);
                self.result = Some(text.clone());
                self.status = text.replace('\n', "  ·  ");
            }
            crate::support::GateStep::Cancelled => {
                crate::logging::info(dism_rules::tr!("автозагрузка: изменение отменено в окне поддержки").to_string());
                self.status = dism_rules::tr!("изменение отменено").to_string();
            }
            crate::support::GateStep::Pending => {}
        }
    }

    /// Move the entries and read the lists again.
    fn execute(&mut self, job: &Job, host: &mut dyn AutostartHost, allow: bool) -> String {
        let verb = if matches!(job.kind, Kind::Enable) {
            dism_rules::tr!("включить")
        } else {
            dism_rules::tr!("отключить")
        };
        if !allow {
            let message = dism_rules::tr!("Изменение системы запрещено.").to_string();
            crate::logging::warn(dism_rules::tf!(
                "автозагрузка: {0} не выполнено — {1}",
                format!("{:}", verb),
                format!("{:}", message)
            ));
            return message;
        }
        let items = self.items(job);
        if items.is_empty() {
            crate::logging::warn(dism_rules::tf!("автозагрузка: {0} — список пуст, менять нечего", format!("{:}", verb)));
            return dism_rules::tr!("список пуст — менять нечего").to_string();
        }
        let enable = matches!(job.kind, Kind::Enable);
        crate::logging::info(dism_rules::tf!(
            "автозагрузка: начинаю {0}, записей {1}",
            format!("{:}", verb),
            format!("{:}", items.len())
        ));
        let mut done = 0usize;
        let mut failed = 0usize;
        let mut lines: Vec<String> = Vec::new();
        for entry in &items {
            crate::logging::info(dism_rules::tf!(
                "автозагрузка: {0} «{1}» ({2}), было: {3}",
                format!("{:}", entry.source.short()),
                format!("{:}", entry.name),
                format!("{:}", entry.command),
                if entry.enabled { "включено" } else { "отключено" }
            ));
            match autostart::set_enabled(host, entry, enable) {
                Ok(()) => {
                    done += 1;
                    lines.push(format!("{}: {}", entry.name, if enable { dism_rules::tr!("включена") } else { dism_rules::tr!("отключена") }));
                }
                Err(error) => {
                    failed += 1;
                    lines.push(format!("{}: {error}", entry.name));
                    crate::logging::warn(dism_rules::tf!(
                        "автозагрузка: {0} «{1}» не удалось: {2}",
                        format!("{:}", entry.source.short()),
                        format!("{:}", entry.name),
                        format!("{:}", error)
                    ));
                }
            }
        }
        self.reload(host);
        // "Moved" is not "hidden": look at what the lists say now.
        let mut mismatched = 0usize;
        for entry in &items {
            let now = self.rows.iter().find(|row| row.key() == entry.key());
            let ok = match now {
                Some(row) => row.enabled == enable,
                None => false,
            };
            if !ok {
                mismatched += 1;
                let actual = match now {
                    Some(row) => {
                        if row.enabled { dism_rules::tr!("включено").to_string() } else { dism_rules::tr!("отключено").to_string() }
                    }
                    None => dism_rules::tr!("запись не найдена после изменения").to_string(),
                };
                lines.push(dism_rules::tf!("{0}: после изменения состояние не совпало", format!("{:}", entry.name)));
                crate::logging::warn(dism_rules::tf!(
                    "автозагрузка: {0} «{1}»: ожидалось {2}, сейчас {3}",
                    format!("{:}", entry.source.short()),
                    format!("{:}", entry.name),
                    if enable { "включено" } else { "отключено" },
                    format!("{:}", actual)
                ));
            }
        }
        for line in &lines {
            crate::logging::info(dism_rules::tf!("автозагрузка: {0}", format!("{:}", line)));
        }
        let mut text = dism_rules::tf!("выполнено {0}, ошибок {1}", format!("{:}", done), format!("{:}", failed));
        if mismatched > 0 {
            text.push_str(&dism_rules::tf!(", не совпало {0}", format!("{:}", mismatched)));
        }
        if !lines.is_empty() {
            text.push('\n');
            text.push_str(&lines.join("\n"));
        }
        crate::logging::info(dism_rules::tf!(
            "автозагрузка: итог — выполнено {0}, ошибок {1}, не совпало {2}",
            format!("{:}", done),
            format!("{:}", failed),
            format!("{:}", mismatched)
        ));
        text
    }

    pub fn take_fresh(&mut self) -> Option<String> {
        self.result.take()
    }
}

fn source_text(entry: &Entry) -> &'static str {
    entry.source.label()
}

/// Commands can be long; the dialog shows the beginning and the full text is in
/// the details pane.
fn short_command(command: &str) -> String {
    let command = command.trim();
    if command.chars().count() <= 70 {
        command.to_string()
    } else {
        let mut out: String = command.chars().take(67).collect();
        out.push('…');
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    #[derive(Default)]
    struct Fake {
        runs: RefCell<BTreeMap<&'static str, BTreeMap<String, String>>>,
        files: RefCell<BTreeMap<&'static str, Vec<String>>>,
        hidden: RefCell<Vec<String>>,
    }

    impl Fake {
        fn with_run(self, source: dism_rules::autostart::RunSource, name: &str) -> Fake {
            self.runs
                .borrow_mut()
                .entry(source_tag(source))
                .or_default()
                .insert(name.to_string(), format!(r"C:\Apps\{name}.exe"));
            self
        }

        fn with_file(self, source: dism_rules::autostart::FolderSource, name: &str) -> Fake {
            self.files
                .borrow_mut()
                .entry(folder_tag(source))
                .or_default()
                .push(name.to_string());
            self
        }
    }

    fn source_tag(source: dism_rules::autostart::RunSource) -> &'static str {
        use dism_rules::autostart::RunSource::*;
        match source {
            User => "user",
            Machine => "machine",
            User32 => "user32",
            Machine32 => "machine32",
        }
    }

    fn folder_tag(source: dism_rules::autostart::FolderSource) -> &'static str {
        use dism_rules::autostart::FolderSource::*;
        match source {
            User => "startup-user",
            Common => "startup-common",
        }
    }

    impl AutostartHost for Fake {
        fn run_values(&self, source: dism_rules::autostart::RunSource) -> Vec<(String, String)> {
            self.runs
                .borrow()
                .get(source_tag(source))
                .map(|values| values.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
                .unwrap_or_default()
        }

        fn run_value(
            &self,
            source: dism_rules::autostart::RunSource,
            name: &str,
        ) -> Option<String> {
            self.runs
                .borrow()
                .get(source_tag(source))
                .and_then(|values| values.get(name).cloned())
        }

        fn move_run_value(
            &mut self,
            source: dism_rules::autostart::RunSource,
            from: &str,
            to: &str,
        ) -> Result<(), String> {
            let mut runs = self.runs.borrow_mut();
            let values = runs.entry(source_tag(source)).or_default();
            let command = values.remove(from).ok_or("нет значения")?;
            values.insert(to.to_string(), command);
            Ok(())
        }

        fn folder_files(&self, source: dism_rules::autostart::FolderSource) -> Vec<String> {
            self.files
                .borrow()
                .get(folder_tag(source))
                .cloned()
                .unwrap_or_default()
        }

        fn disabled_folder_files(
            &self,
            source: dism_rules::autostart::FolderSource,
        ) -> Vec<String> {
            self.hidden
                .borrow()
                .iter()
                .filter(|name| {
                    dism_rules::autostart::restore_file_name(source, name).is_some()
                })
                .cloned()
                .collect()
        }

        fn move_folder_file(
            &mut self,
            source: dism_rules::autostart::FolderSource,
            name: &str,
            hide: bool,
        ) -> Result<(), String> {
            let hidden = dism_rules::autostart::hidden_file_name(source, name);
            let mut files = self.files.borrow_mut();
            let visible = files.entry(folder_tag(source)).or_default();
            if hide {
                visible.retain(|item| item != name);
                self.hidden.borrow_mut().push(hidden);
            } else {
                self.hidden.borrow_mut().retain(|item| item != &hidden);
                visible.push(name.to_string());
            }
            Ok(())
        }
    }

    fn view(fake: &Fake) -> AutostartView {
        let mut view = AutostartView::default();
        view.reload(fake);
        view
    }

    #[test]
    fn the_list_shows_registry_and_folder_entries() {
        let fake = Fake::default()
            .with_run(dism_rules::autostart::RunSource::User, "Steam")
            .with_file(dism_rules::autostart::FolderSource::Common, "Ярлык.lnk");
        let view = view(&fake);
        assert_eq!(view.rows.len(), 2);
        assert!(view.rows.iter().all(|row| row.enabled));
        assert!(view.rows.iter().any(|row| row.name == "Steam"));
        assert!(view.rows.iter().any(|row| row.name == "Ярлык.lnk"));
    }

    #[test]
    fn ticking_an_entry_builds_the_exact_job() {
        let fake = Fake::default()
            .with_run(dism_rules::autostart::RunSource::User, "Steam")
            .with_run(dism_rules::autostart::RunSource::Machine, "Other");
        let mut view = view(&fake);
        let steam = view.rows.iter().position(|row| row.name == "Steam").unwrap();
        view.ticks.insert(view.rows[steam].key());
        let job = view.disable_job().expect("работа");
        assert_eq!(view.items(&job).len(), 1);
        let dialog = view.dialog(&job);
        assert!(dialog.headline.contains("Убрать"), "{}", dialog.headline);
        assert!(dialog.targets[0].contains("Steam"), "{:?}", dialog.targets);
    }

    #[test]
    fn disabling_and_enabling_through_the_view_round_trips() {
        let fake = Fake::default().with_run(dism_rules::autostart::RunSource::User, "Steam");
        let mut fake = fake;
        let mut view = view(&fake);
        let steam = view.rows.iter().position(|row| row.name == "Steam").unwrap();
        view.ticks.insert(view.rows[steam].key());
        let job = view.disable_job().expect("работа");
        let text = view.execute(&job, &mut fake, true);
        assert!(text.contains("выполнено 1"), "{text}");
        assert!(view.rows.iter().all(|row| !row.enabled));
        let back = view.enable_job().expect("возврат");
        let text = view.execute(&back, &mut fake, true);
        assert!(text.contains("выполнено 1"), "{text}");
        assert!(view.rows.iter().all(|row| row.enabled));
    }

    #[test]
    fn a_forbidden_run_changes_nothing() {
        let mut fake = Fake::default().with_run(dism_rules::autostart::RunSource::User, "Steam");
        let mut view = view(&fake);
        let steam = view.rows.iter().position(|row| row.name == "Steam").unwrap();
        view.ticks.insert(view.rows[steam].key());
        let job = view.disable_job().expect("работа");
        let text = view.execute(&job, &mut fake, false);
        assert!(text.contains("запрещено"), "{text}");
        assert!(view.rows.iter().all(|row| row.enabled));
    }

    #[test]
    fn an_empty_list_offers_nothing() {
        let fake = Fake::default();
        let view = view(&fake);
        assert!(view.rows.is_empty());
        assert!(view.disable_job().is_none());
        assert!(view.enable_job().is_none());
    }

    #[test]
    fn long_commands_are_cut_in_the_dialog_but_kept_in_details() {
        let long = format!(r"C:\Apps\{}.exe --very-long-argument", "x".repeat(80));
        assert!(short_command(&long).chars().count() <= 70);
        assert!(short_command(&long).ends_with('…'));
        assert!(short_command("short").eq("short"));
    }
}
