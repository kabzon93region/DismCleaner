//! Tab «Оптимизация»: the 163 settings from `<SystemOptimization>`.
//!
//! State of every setting is read once (button «Обновить состояние» re-reads it)
//! and kept in `states`, so the tab does not hammer the registry every frame.
//! Ticking a box or choosing a value only records a *pending* change; nothing is
//! written until «Применить» is pressed, and the confirmation lists the count.

use std::collections::HashMap;

use eframe::egui;

use dism_rules::actions::Ctx;
use dism_rules::model::{OptItem, OptKind, RuleSet};
use dism_rules::optimize::{self, OptValue};


use crate::logging;

/// One queued change: (group index, item index) → new value.
type Pending = HashMap<(usize, usize), OptValue>;

pub struct OptimizeView {
    /// Current values read from the system, same shape as `rules.optimizations`.
    states: Vec<Vec<OptValue>>,
    pending: Pending,
    loaded: bool,
    filter: String,
    /// Apply values to the default user profile (`<Default>` block).
    for_new_users: bool,
    /// Result of the last apply, shown above the list.
    status: String,
    /// Detailed failure lines of the last apply, shown in the result window.
    detail: String,
    /// Setting whose description is shown on the right: (group, item).
    focus: Option<(usize, usize)>,
    /// Which group headings are expanded (by group index).
    open_groups: HashMap<usize, bool>,
    fresh: bool,
    /// False when the rules cannot be trusted: changes stay in the list and are
    /// never written to the system.
    allow_mutations: bool,
}

impl Default for OptimizeView {
    fn default() -> Self {
        OptimizeView {
            states: Vec::new(),
            pending: Pending::new(),
            loaded: false,
            filter: String::new(),
            for_new_users: false,
            status: String::new(),
            detail: String::new(),
            open_groups: HashMap::new(),
            focus: None,
            fresh: false,
            allow_mutations: true,
        }
    }
}

impl OptimizeView {
    /// Tell the tab whether writing to the system is allowed at all.
    pub fn set_allow_mutations(&mut self, allow: bool) {
        self.allow_mutations = allow;
    }

    /// Re-read every setting from the system.
    pub fn reload(&mut self, rules: &RuleSet, probe: &dyn dism_rules::SysProbe) {
        self.states = rules
            .optimizations
            .iter()
            .map(|g| g.items.iter().map(|i| optimize::current(i, probe)).collect())
            .collect();
        self.pending.clear();
        self.loaded = true;
        let mut on = 0usize;
        let mut off = 0usize;
        let mut unknown = 0usize;
        for group in &self.states {
            for value in group {
                match value {
                    OptValue::Bool(true) | OptValue::Choice(_) => on += 1,
                    OptValue::Bool(false) => off += 1,
                    OptValue::Unknown => unknown += 1,
                }
            }
        }
        logging::info(dism_rules::tf!("настройки прочитаны: включено {0}, выключено {1}, не определено {2}", format!("{:}", on), format!("{:}", off), format!("{:}", unknown)));
    }

    fn value_of(&self, group: usize, item: usize, fallback: OptValue) -> OptValue {
        self.pending
            .get(&(group, item))
            .copied()
            .unwrap_or(fallback)
    }

    /// Result text produced by the last finished operation, once.
    pub fn take_fresh(&mut self) -> Option<String> {
        if !self.fresh {
            return None;
        }
        self.fresh = false;
        let mut text = self.status.clone();
        if !self.detail.is_empty() {
            text.push_str("\n\n");
            text.push_str(&self.detail);
            self.detail.clear();
        }
        Some(text)
    }

    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        rules: &RuleSet,
        probe: &dyn dism_rules::SysProbe,
        ctx: &egui::Context,
    ) -> Vec<String> {
        let mut messages = Vec::new();
        if !self.loaded {
            self.reload(rules, probe);
        }

        ui.horizontal(|ui| {
            if ui
                .button(dism_rules::tr!("Обновить состояние"))
                .on_hover_text(dism_rules::tr!("Перечитать все настройки из системы"))
                .clicked()
            {
                self.reload(rules, probe);
                self.status = dism_rules::tr!("состояние перечитано").to_string();
            }
            let pending = self.pending.len();
            let can_apply = pending > 0 && self.allow_mutations;
            let apply = ui.add_enabled(
                can_apply,
                egui::Button::new(if pending > 0 {
                    dism_rules::tf!("Применить ({0})", format!("{:}", pending))
                } else {
                    dism_rules::tr!("Применить").to_string()
                }),
            );
            let apply = if self.allow_mutations {
                apply.on_hover_text(dism_rules::tr!("Записать отмеченные изменения в систему"))
            } else {
                apply.on_disabled_hover_text(dism_rules::tr!(
                    "Изменение системы запрещено: программа запущена из небезопасного места"
                ))
            };
            if apply.clicked() {
                match self.apply(rules, probe) {
                    Ok(msg) => messages.push(msg),
                    Err(e) => messages.push(e),
                }
            }
            if ui
                .add_enabled(pending > 0, egui::Button::new(dism_rules::tr!("Отменить изменения")))
                .clicked()
            {
                self.pending.clear();
                self.status = dism_rules::tr!("отмеченные изменения отменены").to_string();
                // The counter above was painted before the click, so the frame
                // that shows the cleared state must be requested explicitly.
                ui.ctx().request_repaint();
            }
            ui.separator();
            // Switching the profile throws away the draft: a change prepared for
            // this account must not be written into the default profile of new
            // accounts just because the switch is still on.
            let mut for_new = self.for_new_users;
            let switched = ui
                .checkbox(&mut for_new, dism_rules::tr!("Для новых пользователей"))
                .on_hover_text(
                    dism_rules::tr!("Читать и записывать значения профиля по умолчанию. Отмеченные, но не применённые изменения сбрасываются при переключении."),
                )
                .changed();
            if switched && for_new != self.for_new_users {
                self.for_new_users = for_new;
                let dropped = self.pending.len();
                self.pending.clear();
                self.status = if dropped > 0 {
                    dism_rules::tf!("область изменена: отменено {0} отмеченных", format!("{:}", dropped))
                } else {
                    dism_rules::tr!("область изменена").to_string()
                };
                self.reload(rules, probe);
            }
            ui.separator();
            if let Some(action) =
                crate::presets::menu_button(ui, crate::presets::Tab::Optimization)
            {
                match crate::presets::resolve(
                    action,
                    crate::presets::Tab::Optimization,
                    self.preset_section(rules),
                ) {
                    crate::presets::Resolved::Apply(section) => {
                        let (hit, unknown) = self.apply_section(rules, probe, &section);
                        self.status = if unknown.is_empty() {
                            dism_rules::tf!("набор применён: настроек {0}", format!("{:}", hit))
                        } else {
                            dism_rules::tf!("набор применён: настроек {0}, не найдено {1}", format!("{:}", hit), format!("{:}", unknown.len()))
                        };
                        crate::logging::info(self.status.clone());
                    }
                    crate::presets::Resolved::Say(text) => {
                        crate::logging::info(text.clone());
                        self.status = text;
                        self.fresh = true;
                    }
                }
                ui.ctx().request_repaint();
            }
            ui.separator();
            ui.label(dism_rules::tr!("фильтр:"));
            ui.add(
                egui::TextEdit::singleline(&mut self.filter)
                    .hint_text(dism_rules::tr!("часть названия"))
                    .desired_width(220.0),
            );
            if !self.filter.is_empty() && ui.button("×").clicked() {
                self.filter.clear();
            }
        });

        // Fixed-height line: a message appearing here must not push the list
        // down, otherwise click positions move between frames.
        let level = dism_rules::winapi::integrity_level();
        let mut note = self.status.clone();
        let mut warn = false;
        if level != 0 && level < 0x2000 {
            // A sandboxed (low integrity) process cannot write HKCU at all.
            if !note.is_empty() {
                note.push_str("  ·  ");
            }
            note.push_str(dism_rules::tr!("программа запущена из небезопасного места: запись настроек запрещена"));
            warn = true;
        }
        ui.allocate_ui(egui::vec2(ui.available_width(), 18.0), |ui| {
            if !note.is_empty() {
                let mut text = egui::RichText::new(note).small();
                text = if warn {
                    text.color(crate::theme::current().warn)
                } else {
                    text.color(crate::theme::muted())
                };
                ui.label(text);
            }
        });
        ui.separator();

        let filter = self.filter.trim().to_lowercase();
        let mut visible = 0usize;
        let height = ui.available_height().max(120.0);
        ui.horizontal_top(|ui| {
        let list_w = (ui.available_width() * 0.62).max(440.0);
        ui.allocate_ui_with_layout(
            egui::vec2(list_w, height),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
        egui::ScrollArea::vertical()
            .id_salt("optimize_list")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (gi, group) in rules.optimizations.iter().enumerate() {
                    // Count matches first, so empty groups are not drawn at all.
                    let matches: Vec<usize> = group
                        .items
                        .iter()
                        .enumerate()
                        .filter(|(_, item)| {
                            filter.is_empty() || item.name.to_lowercase().contains(&filter)
                        })
                        .filter(|(_, item)| optimize::available(item, probe))
                        .map(|(ii, _)| ii)
                        .collect();
                    if matches.is_empty() {
                        continue;
                    }
                    visible += matches.len();
                    let open_key = gi;
                    let mut open = self
                        .open_groups
                        .get(&open_key)
                        .copied()
                        .unwrap_or(!filter.is_empty() || gi < 3);
                    let meta = format!("{}", matches.len());
                    if crate::rowlist::group_header(ui, &group.name, &meta, open).clicked() {
                        open = !open;
                        self.open_groups.insert(open_key, open);
                    }
                    if !open {
                        continue;
                    }
                    for ii in matches {
                        let item = &group.items[ii];
                        self.item_ui(ui, item, gi, ii, probe);
                    }
                }
                if visible == 0 {
                    ui.label(
                        egui::RichText::new(dism_rules::tr!("ничего не найдено по фильтру")).color(crate::theme::muted()),
                    );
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
                    .id_salt("optimize_details")
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.details_ui(ui, rules, probe));
            },
        );
        });

        let _ = ctx;
        messages
    }

    fn item_ui(
        &mut self,
        ui: &mut egui::Ui,
        item: &OptItem,
        gi: usize,
        ii: usize,
        probe: &dyn dism_rules::SysProbe,
    ) {
        let read = if self.for_new_users {
            optimize::current_default(item, probe)
        } else {
            Some(optimize::current(item, probe))
        };
        let base = read.unwrap_or(OptValue::Unknown);
        let value = self.value_of(gi, ii, base);

        match item.kind {
            OptKind::CheckBox => {
                let mut on = matches!(value, OptValue::Bool(true));
                let focused = self.focus == Some((gi, ii));
                let (response, _) = crate::rowlist::option_row_focused(
                    ui,
                    &item.name,
                    Some(on),
                    if on { dism_rules::tr!("включено") } else { dism_rules::tr!("выключено") },
                    focused,
                );
                match crate::rowlist::hit(ui, &response, true) {
                    crate::rowlist::RowHit::Select => self.focus = Some((gi, ii)),
                    crate::rowlist::RowHit::Toggle => {
                        on = !on;
                        self.pending.insert((gi, ii), OptValue::Bool(on));
                        ui.ctx().request_repaint();
                    }
                    crate::rowlist::RowHit::None => {}
                }
            }
            OptKind::Combo => {
                let current_text = match value {
                    OptValue::Choice(i) => item
                        .current
                        .options
                        .get(i)
                        .map(|o| o.name.clone())
                        .unwrap_or_else(|| "—".to_string()),
                    _ => "—".to_string(),
                };
                let (response, slot) = crate::rowlist::option_row_focused(
                    ui,
                    &item.name,
                    None,
                    "",
                    self.focus == Some((gi, ii)),
                );
                if crate::rowlist::hit(ui, &response, false) == crate::rowlist::RowHit::Select {
                    self.focus = Some((gi, ii));
                }
                let mut chosen: Option<usize> = match value {
                    OptValue::Choice(i) => Some(i),
                    _ => None,
                };
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(slot)
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                child.spacing_mut().interact_size.y = 18.0;
                egui::ComboBox::from_id_salt(("opt-combo", gi, ii))
                    .selected_text(egui::RichText::new(current_text).small())
                    .width((slot.width() - 12.0).min(300.0))
                    .show_ui(&mut child, |ui| {
                        for (oi, option) in item.current.options.iter().enumerate() {
                            if ui
                                .selectable_value(&mut chosen, Some(oi), &option.name)
                                .changed()
                            {
                                self.pending
                                    .insert((gi, ii), OptValue::Choice(oi));
                                ui.ctx().request_repaint();
                            }
                        }
                    });
            }
        }
    }

    /// Right-hand pane: what this setting is, what it is now and what will be
    /// applied once «Применить» is pressed.
    fn details_ui(
        &mut self,
        ui: &mut egui::Ui,
        rules: &RuleSet,
        probe: &dyn dism_rules::SysProbe,
    ) {
        use crate::rowlist::{detail, no_selection};
        let Some((gi, ii)) = self.focus else {
            no_selection(ui, dism_rules::tr!("Выберите настройку слева, чтобы увидеть подробности"));
            return;
        };
        let Some(group) = rules.optimizations.get(gi) else {
            no_selection(ui, dism_rules::tr!("Настройка исчезла — нажмите «Обновить состояние»"));
            return;
        };
        let Some(item) = group.items.get(ii) else {
            no_selection(ui, dism_rules::tr!("Настройка исчезла — нажмите «Обновить состояние»"));
            return;
        };
        ui.heading(&item.name);
        ui.add_space(4.0);
        detail(ui, dism_rules::tr!("группа:"), &group.name);
        detail(
            ui,
            dism_rules::tr!("вид:"),
            match item.kind {
                OptKind::CheckBox => dism_rules::tr!("включено / выключено"),
                OptKind::Combo => dism_rules::tr!("выбор из списка"),
            },
        );
        let base = if self.for_new_users {
            optimize::current_default(item, probe).unwrap_or(OptValue::Unknown)
        } else {
            optimize::current(item, probe)
        };
        detail(ui, dism_rules::tr!("сейчас:"), &optimize::describe(item, base));
        if let Some(value) = self.pending.get(&(gi, ii)).copied() {
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(dism_rules::tr!("будет применено:"))
                    .small()
                    .color(crate::theme::current().info),
            );
            ui.label(
                egui::RichText::new(optimize::describe(item, value))
                    .color(crate::theme::current().info),
            );
        }
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new(
                dism_rules::tr!("Одинарный щелчок выбирает настройку, двойной — меняет значение. Ничего не записывается, пока не нажата кнопка «Применить»."),
            )
            .small()
            .color(crate::theme::muted()),
        );
    }
    /// Write every pending change to the system.
    ///
    /// Every action is logged by its exact target (registry value, service,
    /// command), and the written value is read back afterwards. A setting that
    /// Windows accepted but did not apply is reported as a failure with the
    /// expected and the actual value: without the read-back the tab used to say
    /// «применено», while the list still showed the old state.
    fn apply(&mut self, rules: &RuleSet, probe: &dyn dism_rules::SysProbe) -> Result<String, String> {
        if self.pending.is_empty() {
            return Err(dism_rules::tr!("нет отмеченных изменений").to_string());
        }
        if !self.allow_mutations {
            let message = dism_rules::tr!("изменение системы запрещено: программа запущена из небезопасного места").to_string();
            logging::warn(message.clone());
            return Err(message);
        }
        let cancel = || false;
        let ctx = Ctx {
            probe,
            protect: &rules.protect,
            cancel: &cancel,
            allow_mutations: self.allow_mutations,
            // Optimization writes registry values and service start types; it
            // never deletes files, so ownership and reboot tricks do not apply.
            policy: dism_rules::actions::Policy::REPORT_ONLY,
        };
        let mut failed = 0usize;
        let mut unverified = 0usize;
        let mut actions_total = 0usize;
        let mut details: Vec<String> = Vec::new();
        // (group, item, expected value), checked again after the write.
        let mut applied: Vec<(usize, usize, OptValue)> = Vec::new();
        // Stable order, so the log is reproducible.
        let mut keys: Vec<(usize, usize)> = self.pending.keys().copied().collect();
        keys.sort();
        for (gi, ii) in keys {
            let Some(group) = rules.optimizations.get(gi) else {
                continue;
            };
            let Some(item) = group.items.get(ii) else {
                continue;
            };
            let value = self.pending[&(gi, ii)];
            let shown = optimize::describe(item, value);
            let actions = optimize::plan(item, value, self.for_new_users);
            if actions.is_empty() {
                failed += 1;
                let line = dism_rules::tf!(
                    "«{0}»: нет действий для значения «{1}»",
                    format!("{:}", item.name),
                    format!("{:}", shown)
                );
                logging::warn(dism_rules::tf!("оптимизация {0}", format!("{:}", line)));
                details.push(line);
                continue;
            }
            actions_total += actions.len();
            let mut item_errors = 0u64;
            let mut item_notes: Vec<String> = Vec::new();
            for (number, action) in actions.iter().enumerate() {
                let summary = dism_rules::actions::describe(action);
                let outcome = optimize::apply(std::slice::from_ref(action), &ctx);
                if outcome.errors > 0 {
                    item_errors += outcome.errors;
                    item_notes.extend(outcome.notes.iter().cloned());
                    logging::warn(dism_rules::tf!(
                        "оптимизация «{0}» [{1}/{2}]: {3} → ошибка: {4}",
                        format!("{:}", item.name),
                        format!("{:}", number + 1),
                        format!("{:}", actions.len()),
                        format!("{:}", summary),
                        format!("{:}", outcome.notes.join("; "))
                    ));
                } else {
                    logging::info(dism_rules::tf!(
                        "оптимизация «{0}» [{1}/{2}]: {3}",
                        format!("{:}", item.name),
                        format!("{:}", number + 1),
                        format!("{:}", actions.len()),
                        format!("{:}", summary)
                    ));
                }
            }
            if item_errors > 0 {
                failed += 1;
                let line = dism_rules::tf!(
                    "«{0}» → «{1}»: ошибок {2}{3}",
                    format!("{:}", item.name),
                    format!("{:}", shown),
                    format!("{:}", item_errors),
                    if item_notes.is_empty() {
                        String::new()
                    } else {
                        format!(": {}", item_notes.join("; "))
                    }
                );
                logging::warn(dism_rules::tf!("оптимизация {0}", format!("{:}", line)));
                details.push(line);
            } else {
                applied.push((gi, ii, value));
            }
        }
        self.pending.clear();
        self.reload(rules, probe);
        let mut done = 0usize;
        for (gi, ii, expected) in applied {
            let Some(item) = rules
                .optimizations
                .get(gi)
                .and_then(|group| group.items.get(ii))
            else {
                continue;
            };
            let actual = if self.for_new_users {
                optimize::current_default(item, probe).unwrap_or(OptValue::Unknown)
            } else {
                self.states
                    .get(gi)
                    .and_then(|group| group.get(ii))
                    .copied()
                    .unwrap_or(OptValue::Unknown)
            };
            if actual == expected {
                done += 1;
                logging::info(dism_rules::tf!(
                    "оптимизация «{0}»: состояние после записи совпало — {1}",
                    format!("{:}", item.name),
                    format!("{:}", optimize::describe(item, actual))
                ));
            } else if actual == OptValue::Unknown {
                unverified += 1;
                let line = dism_rules::tf!(
                    "«{0}»: записано, но прочитать состояние не удалось (не определено); ожидалось «{1}»",
                    format!("{:}", item.name),
                    format!("{:}", optimize::describe(item, expected))
                );
                logging::warn(dism_rules::tf!("оптимизация {0}", format!("{:}", line)));
                details.push(line);
            } else {
                failed += 1;
                let line = dism_rules::tf!(
                    "«{0}»: после записи состояние «{1}», ожидалось «{2}»",
                    format!("{:}", item.name),
                    format!("{:}", optimize::describe(item, actual)),
                    format!("{:}", optimize::describe(item, expected))
                );
                logging::warn(dism_rules::tf!("оптимизация {0}", format!("{:}", line)));
                details.push(line);
            }
        }
        if details.len() > 40 {
            details.truncate(40);
            details.push(dism_rules::tr!("…и ещё причины в журнале программы").to_string());
        }
        let message = dism_rules::tf!(
            "применено настроек: {0}, действий: {1}, ошибок: {2}",
            format!("{:}", done),
            format!("{:}", actions_total),
            format!("{:}", failed)
        );
        let message = if unverified > 0 {
            dism_rules::tf!(
                "{0}, не проверено: {1}",
                format!("{:}", message),
                format!("{:}", unverified)
            )
        } else {
            message
        };
        logging::info(message.clone());
        self.status = message.clone();
        self.detail = details.join("\n");
        self.fresh = true;
        Ok(message)
    }

    /// How many changes are waiting.
    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }

    /// Settings worth saving into a preset: ticked boxes and chosen options.
    ///
    /// Marked (pending) changes win over the current system state, so the preset
    /// records what the user sees in the list right now.
    /// Current state of every available setting, ready to be saved.
    pub fn preset_section(&self, rules: &RuleSet) -> crate::presets::Section {
        use crate::presets::Section;
        let mut section = Section::new(crate::presets::Tab::Optimization);
        for (gi, group) in rules.optimizations.iter().enumerate() {
            for (ii, item) in group.items.iter().enumerate() {
                let value = self
                    .pending
                    .get(&(gi, ii))
                    .copied()
                    .or_else(|| self.states.get(gi).and_then(|s| s.get(ii)).copied());
                let Some(value) = value else { continue };
                if matches!(value, OptValue::Unknown) {
                    continue;
                }
                section.ticks.push(item.name.clone());
                section
                    .values
                    .push((item.name.clone(), optimize::describe(item, value)));
            }
        }
        section
    }

    /// Apply settings from a preset section as pending changes.
    ///
    /// Returns how many settings were recognised and the names that no longer
    /// exist on this system.
    pub fn apply_section(
        &mut self,
        rules: &RuleSet,
        probe: &dyn dism_rules::SysProbe,
        section: &crate::presets::Section,
    ) -> (usize, Vec<String>) {
        if !self.loaded {
            self.reload(rules, probe);
        }
        let mut hit = 0usize;
        let mut unknown = Vec::new();
        for (name, text) in &section.values {
            let mut found = false;
            for (gi, group) in rules.optimizations.iter().enumerate() {
                for (ii, item) in group.items.iter().enumerate() {
                    if !item.name.eq_ignore_ascii_case(name) {
                        continue;
                    }
                    if !optimize::available(item, probe) {
                        continue;
                    }
                    found = true;
                    if let Some(value) = optimize::value_from_text(item, text) {
                        self.pending.insert((gi, ii), value);
                        hit += 1;
                    } else {
                        unknown.push(format!("{name} = {text}"));
                    }
                }
            }
            if !found {
                unknown.push(name.clone());
            }
        }
        (hit, unknown)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dism_rules::cond::MockProbe;
    use dism_rules::parse::parse_ruleset;

    /// Minimal rule set with one checkbox setting and one combo setting.
    const XML: &str = r##"
<Data>
  <SystemOptimization>
    <Group Name="#Настройки панели задач">
      <Item Type="CheckBox" Name="#Скрыть кнопку">
        <Applicable><OSVersion Compare="&gt;=">10.0</OSVersion></Applicable>
        <Current>
          <State><Applicable>
            <RegExist Key="HKEY_CURRENT_USER\SOFTWARE\Test" Value="Flag" Type="REG_DWORD" Data="0"/>
          </Applicable></State>
          <True><Activate>
            <RegWrite Key="HKEY_CURRENT_USER\SOFTWARE\Test" Value="Flag" Type="REG_DWORD" Data="0"/>
          </Activate></True>
          <False><Activate>
            <RegWrite Key="HKEY_CURRENT_USER\SOFTWARE\Test" Value="Flag" Type="REG_DWORD" Data="1"/>
          </Activate></False>
        </Current>
      </Item>
      <Item Type="Combo" Name="#Группировка">
        <Current>
          <Dropdown Name="#При заполнении">
            <Applicable>
              <RegExist Key="HKEY_CURRENT_USER\SOFTWARE\Test" Value="Glom" Type="REG_DWORD" Data="1"/>
            </Applicable>
            <Activate>
              <RegWrite Key="HKEY_CURRENT_USER\SOFTWARE\Test" Value="Glom" Type="REG_DWORD" Data="1"/>
            </Activate>
          </Dropdown>
          <Dropdown Name="#Всегда">
            <Applicable>
              <RegExist Key="HKEY_CURRENT_USER\SOFTWARE\Test" Value="Glom" Type="REG_DWORD" Data="2"/>
            </Applicable>
            <Activate>
              <RegWrite Key="HKEY_CURRENT_USER\SOFTWARE\Test" Value="Glom" Type="REG_DWORD" Data="2"/>
            </Activate>
          </Dropdown>
        </Current>
      </Item>
    </Group>
  </SystemOptimization>
</Data>
"##;

    fn sample() -> (RuleSet, MockProbe) {
        let lang = dism_rules::Lang::default();
        let rules = parse_ruleset(XML, &lang).expect("правила должны разобраться");
        let mut probe = MockProbe::default();
        probe.version = dism_rules::model::Ver([10, 0, 19045, 0]);
        (rules, probe)
    }

    #[test]
    fn preset_marks_boxes_and_choices() {
        let (rules, probe) = sample();
        let mut view = OptimizeView::default();
        view.reload(&rules, &probe);
        // Names come from the language file; the fallback keeps the raw key.
        let names: Vec<String> = rules
            .optimizations
            .iter()
            .flat_map(|g| g.items.iter())
            .map(|i| i.name.clone())
            .collect();
        assert_eq!(names.len(), 2, "ожидались две настройки: {names:?}");
        let choice = rules.optimizations[0].items[1].current.options[0].name.clone();
        let mut section = crate::presets::Section::new(crate::presets::Tab::Optimization);
        section
            .values
            .push((names[0].clone(), "включено".to_string()));
        section.values.push((names[1].clone(), choice));
        let (hit, unknown) = view.apply_section(&rules, &probe, &section);
        assert_eq!(hit, 2, "неизвестные: {unknown:?}");
        assert!(unknown.is_empty());
        assert_eq!(view.pending.len(), 2);
        assert!(view.pending.values().any(|v| *v == OptValue::Bool(true)));
        assert!(view
            .pending
            .values()
            .any(|v| *v == OptValue::Choice(0)));
    }

    #[test]
    fn preset_reports_names_it_does_not_know() {
        let (rules, probe) = sample();
        let mut view = OptimizeView::default();
        view.reload(&rules, &probe);
        let mut section = crate::presets::Section::new(crate::presets::Tab::Optimization);
        section
            .values
            .push(("нет такой настройки".to_string(), "включено".to_string()));
        let (hit, unknown) = view.apply_section(&rules, &probe, &section);
        assert_eq!(hit, 0);
        assert_eq!(unknown, vec!["нет такой настройки".to_string()]);
        assert!(view.pending.is_empty());
    }

    #[test]
    fn preset_section_saves_current_and_pending_values() {
        let (rules, probe) = sample();
        let mut view = OptimizeView::default();
        view.reload(&rules, &probe);
        // Каждое прочитанное значение попадает в набор: без этого «набор по
        // умолчанию» не восстановил бы выключенные настройки.
        let saved = view.preset_section(&rules);
        let known = view
            .states
            .iter()
            .flatten()
            .filter(|v| **v != OptValue::Unknown)
            .count();
        assert_eq!(saved.values.len(), known, "сохраняются все известные значения");
        // Неприменённое изменение перекрывает текущее значение.
        view.pending.insert((0, 0), OptValue::Bool(true));
        let saved = view.preset_section(&rules);
        assert!(
            saved
                .values
                .iter()
                .any(|(_, v)| v == "включено"),
            "ожидалось «включено» в наборе: {:?}",
            saved.values
        );
    }

    #[test]
    fn preset_section_reads_back_through_apply() {
        let (rules, probe) = sample();
        let mut view = OptimizeView::default();
        view.reload(&rules, &probe);
        let section = view.preset_section(&rules);
        let mut other = OptimizeView::default();
        other.reload(&rules, &probe);
        let (hit, unknown) = other.apply_section(&rules, &probe, &section);
        assert_eq!(unknown.len(), 0, "неизвестные: {unknown:?}");
        assert_eq!(hit, section.values.len());
        assert_eq!(other.pending.len(), section.values.len());
    }
}