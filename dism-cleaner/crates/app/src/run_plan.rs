//! One run of a whole-machine preset.
//!
//! A preset says *what* the user wants; this module turns it into an ordered list
//! of typed steps and runs them one after another. Two rules shape it:
//!
//! * **Data, not commands.** A step names a rule or a setting; the executor looks
//!   it up in the loaded catalogue. A preset can never supply a command line.
//! * **Nothing is dropped silently.** Whatever the preset names but this build
//!   cannot do ends up in [`RunPlan::skipped`] with a reason, and the report says
//!   so — a user must never believe a step ran because it was in the file.
//!
//! The run stops taking new steps when cancelled, keeps going when one step
//! fails, and reports what actually happened (done / failed / skipped / cancelled).
//! It does not start a second run and does not reboot anything.

use std::sync::atomic::{AtomicBool, Ordering};


use dism_rules::optimize::{self, OptValue};
use dism_rules::tweaks;
use dism_rules::{RuleSet, SysProbe};

use crate::presets::{Mode, Preset, Tab};

/// One step of the plan.
#[derive(Clone, Debug)]
pub enum Step {
    /// Delete what one cleanup rule points at.
    Cleanup { name: String },
    /// Move one setting to the value the preset recorded.
    Setting { name: String, value: OptValue },
    /// Turn one ported Windows setting on, by its stable identifier.
    Tweak { id: String, on: bool },
    /// Remove one installed Appx package named by a preset key.
    AppxRemove { key: String, label: String },
}

impl Step {
    /// What the plan preview calls this step.
    pub fn title(&self) -> String {
        match self {
            Step::Cleanup { name } => dism_rules::tf!("очистка: {0}", format!("{:}", name)),
            Step::Setting { name, value } => {
                let text = match value {
                    OptValue::Bool(true) => dism_rules::tr!("включить").to_string(),
                    OptValue::Bool(false) => dism_rules::tr!("выключить").to_string(),
                    OptValue::Choice(index) => dism_rules::tf!("вариант {0}", format!("{:}", index)),
                    OptValue::Unknown => dism_rules::tr!("не определено").to_string(),
                };
                dism_rules::tf!("настройка: {0} — {1}", format!("{:}", name), format!("{:}", text))
            }
            Step::AppxRemove { key, label } => {
                let name = if label.trim().is_empty() { key } else { label };
                dism_rules::tf!("приложение Appx: удалить {0} (текущая версия)", format!("{:}", name))
            }
            Step::Tweak { id, on } => {
                let def = tweaks::catalog().into_iter().find(|def| def.id == id);
                let (title, verified) = match def {
                    Some(def) => (def.title.to_string(), def.checked),
                    None => (id.clone(), false),
                };
                let text = if *on { dism_rules::tr!("включить") } else { dism_rules::tr!("вернуть как было") };
                let note = if verified { "" } else { dism_rules::tr!(" (не проверено на Windows 10 и 11)") };
                dism_rules::tf!("настройка Windows: {0} — {1}{2}", format!("{:}", title), format!("{:}", text), format!("{:}", note))
            }
        }
    }
}

/// A plan built from a preset and the rules known to this build.
#[derive(Clone, Debug, Default)]
pub struct RunPlan {
    /// Where the plan came from, for the log («набор …»).
    pub source: String,
    pub steps: Vec<Step>,
    /// Named by the preset, not run here, with the reason.
    pub skipped: Vec<(String, String)>,
}

impl RunPlan {
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// Text for the confirmation window: what will happen, and what will not.
    pub fn preview(&self, limit: usize) -> String {
        let mut text = dism_rules::tf!("Шагов в запуске: {0}", format!("{:}", self.steps.len()));
        for step in self.steps.iter().take(limit) {
            text.push_str("\n• ");
            text.push_str(&step.title());
        }
        if self.steps.len() > limit {
            text.push_str(&dism_rules::tf!("\n…и ещё {0}", format!("{:}", self.steps.len() - limit)));
        }
        if !self.skipped.is_empty() {
            text.push_str(&dism_rules::tf!("\n\nНе войдёт в запуск: {0}", format!("{:}", self.skipped.len())));
            for (what, why) in self.skipped.iter().take(limit) {
                text.push_str(&format!("\n• {what} — {why}"));
            }
            if self.skipped.len() > limit {
                text.push_str(&dism_rules::tf!("\n…и ещё {0}", format!("{:}", self.skipped.len() - limit)));
            }
        }
        text
    }
}

/// Performs one step. Implemented by the real engine and, in tests, by a fake.
pub trait Executor {
    /// Run one cleanup rule; `Ok` carries a short result line, `Err` a reason.
    fn cleanup(&mut self, name: &str) -> Result<String, String>;
    /// Apply one setting value.
    fn setting(&mut self, name: &str, value: OptValue) -> Result<String, String>;
    /// Turn one ported Windows setting on or back to its Windows default.
    fn tweak(&mut self, id: &str, on: bool) -> Result<String, String>;
    /// Remove the installed package a preset key names.
    fn appx(&mut self, key: &str) -> Result<String, String>;
}

/// What the run did.
#[derive(Clone, Debug, Default)]
pub struct RunReport {
    pub done: usize,
    pub failed: usize,
    /// Steps that were never started because the user cancelled.
    pub not_started: usize,
    pub cancelled: bool,
    /// One line per step, in order: what happened and why.
    pub lines: Vec<String>,
}

impl RunReport {
    /// Short summary for the log and the status bar.
    pub fn summary(&self) -> String {
        let mut text = dism_rules::tf!("выполнено {0}, ошибок {1}", format!("{:}", self.done), format!("{:}", self.failed));
        if self.not_started > 0 {
            text.push_str(&dism_rules::tf!(", не начато {0}", format!("{:}", self.not_started)));
        }
        if self.cancelled {
            text.push_str(dism_rules::tr!(", отменено"));
        }
        text
    }
}

/// Build a plan from a preset.
///
/// Reading the catalogue is read-only; nothing is written here, which is why the
/// preview can be built on any machine.
pub fn build(preset: &Preset, rules: &RuleSet, probe: &dyn SysProbe, source: &str) -> RunPlan {
    let mut plan = RunPlan {
        source: source.to_string(),
        ..RunPlan::default()
    };

    if let Some(section) = preset.section(Tab::Cleanup) {
        // A white list ticks everything it does not name, so the decision is
        // asked rule by rule instead of reading the `+` lines.
        for item in &rules.cleanup {
            if section.decides(&item.name) != Some(true) {
                continue;
            }
            if !item.is_supported() {
                plan.skipped.push((
                    item.name.clone(),
                    dism_rules::tr!("эта версия не умеет чистить это правило").to_string(),
                ));
                continue;
            }
            plan.steps.push(Step::Cleanup {
                name: item.name.clone(),
            });
        }
        // A name in the file that this build does not know must be reported, not
        // silently ignored: otherwise "5 steps" could quietly mean 4.
        let known = |name: &str| {
            rules
                .cleanup
                .iter()
                .any(|item| item.name.eq_ignore_ascii_case(name.trim()))
        };
        let mut reported: Vec<String> = Vec::new();
        for name in section.ticks.iter().chain(section.keeps.iter()) {
            if known(name) || reported.iter().any(|seen| seen.eq_ignore_ascii_case(name)) {
                continue;
            }
            reported.push(name.clone());
            plan.skipped.push((
                name.clone(),
                dism_rules::tr!("такого правила нет в этой версии программы").to_string(),
            ));
        }
    }

    if let Some(section) = preset.section(Tab::Optimization) {
        for (name, text) in &section.values {
            let found = rules
                .optimizations
                .iter()
                .flat_map(|group| group.items.iter())
                .find(|item| item.name.eq_ignore_ascii_case(name.trim()));
            let Some(item) = found else {
                plan.skipped
                    .push((name.clone(), dism_rules::tr!("такой настройки нет на этом ПК").to_string()));
                continue;
            };
            if !optimize::available(item, probe) {
                plan.skipped
                    .push((name.clone(), dism_rules::tr!("настройка недоступна на этом ПК").to_string()));
                continue;
            }
            match optimize::value_from_text(item, text) {
                Some(value) => plan.steps.push(Step::Setting {
                    name: item.name.clone(),
                    value,
                }),
                None => plan
                    .skipped
                    .push((format!("{name} = {text}"), dism_rules::tr!("непонятное значение").to_string())),
            }
        }
    }

    if let Some(section) = preset.section(Tab::Tweaks) {
        let catalog = tweaks::catalog();
        if section.mode == Mode::White {
            // A white list would mean "turn on every setting this build knows",
            // writing dozens of registry values nobody asked for. Refuse instead
            // of pretending: the user sees why in the report.
            plan.skipped.push((
                dism_rules::tf!("{0}: белый список", format!("{:}", Tab::Tweaks.title())),
                dism_rules::tr!("для настроек Windows такой режим не поддерживается").to_string(),
            ));
        } else {
            let mut reported: Vec<String> = Vec::new();
            for name in section.ticks.iter().chain(section.keeps.iter()) {
                let id = name.trim();
                if catalog.iter().any(|def| def.id.eq_ignore_ascii_case(id)) {
                    continue;
                }
                if reported.iter().any(|seen| seen.eq_ignore_ascii_case(id)) {
                    continue;
                }
                reported.push(id.to_string());
                plan.skipped.push((
                    id.to_string(),
                    dism_rules::tr!("такой настройки нет в этой версии программы").to_string(),
                ));
            }
            for name in &section.ticks {
                let id = name.trim();
                let Some(def) = catalog
                    .iter()
                    .find(|def| def.id.eq_ignore_ascii_case(id))
                else {
                    continue;
                };
                let already = plan.steps.iter().any(
                    |step| matches!(step, Step::Tweak { id, .. } if id == def.id),
                );
                if already {
                    continue;
                }
                plan.steps.push(Step::Tweak {
                    id: def.id.to_string(),
                    on: true,
                });
            }
        }
    }

    if let Some(section) = preset.section(Tab::Appx) {
        if section.mode == Mode::White {
            plan.skipped.push((
                dism_rules::tf!("{0}: белый список", format!("{:}", Tab::Appx.title())),
                dism_rules::tr!("для приложений Appx такой режим не поддерживается").to_string(),
            ));
        } else {
            for entry in &section.keyed {
                if !entry.ticked {
                    continue;
                }
                let key = entry.key.trim();
                if key.starts_with("appx-prov:") {
                    plan.skipped.push((
                        key.to_string(),
                        dism_rules::tr!("предустановленный пакет образа из набора не удаляется").to_string(),
                    ));
                    continue;
                }
                match dism_rules::appx::PackageKey::parse(key) {
                    Some(_) => plan.steps.push(Step::AppxRemove {
                        key: key.to_string(),
                        label: entry.label.clone(),
                    }),
                    None => plan.skipped.push((
                        key.to_string(),
                        dism_rules::tr!("непонятный ключ приложения Appx").to_string(),
                    )),
                }
            }
            // Old files name packages by title; a title is not an identity, and the
            // program does not guess which package was meant.
            let mut reported: Vec<String> = Vec::new();
            for name in section.ticks.iter().chain(section.keeps.iter()) {
                if reported.iter().any(|seen| seen.eq_ignore_ascii_case(name)) {
                    continue;
                }
                reported.push(name.clone());
                plan.skipped.push((
                    name.clone(),
                    dism_rules::tr!("по названию из набора приложения не удаляются: нужен ключ appx:").to_string(),
                ));
            }
        }
    }

    // Sections this build can only prepare, not run in one queue: say it plainly
    // instead of dropping them.
    for (tab, reason) in [
        (Tab::Programs, dism_rules::tr!("удаление программ запускается отдельно, на вкладке")),
        (Tab::Features, dism_rules::tr!("компоненты Windows меняются отдельно, на вкладке")),
        (Tab::Updates, dism_rules::tr!("обновления удаляются отдельно, на вкладке")),
    ] {
        if let Some(section) = preset.section(tab) {
            let count = section.ticks.len() + section.keyed.iter().filter(|k| k.ticked).count();
            if count > 0 {
                plan.skipped.push((
                    dism_rules::tf!("{0}: {1} цел.", format!("{:}", tab.title()), format!("{:}", count)),
                    reason.to_string(),
                ));
            }
        }
    }

    plan
}

/// Run a plan.
///
/// `on_step` is called before each step with `(номер, всего, шаг)`. Cancellation
/// stops the *next* step; a step already running is not interrupted by this
/// function.
pub fn run(
    plan: &RunPlan,
    executor: &mut dyn Executor,
    cancel: &AtomicBool,
    on_step: &mut dyn FnMut(usize, usize, &Step),
) -> RunReport {
    let total = plan.steps.len();
    let mut report = RunReport::default();
    for (index, step) in plan.steps.iter().enumerate() {
        if cancel.load(Ordering::SeqCst) {
            report.cancelled = true;
            report.not_started = total - index;
            break;
        }
        on_step(index, total, step);
        let result = match step {
            Step::Cleanup { name } => executor.cleanup(name),
            Step::Setting { name, value } => executor.setting(name, *value),
            Step::Tweak { id, on } => executor.tweak(id, *on),
            Step::AppxRemove { key, .. } => executor.appx(key),
        };
        match result {
            Ok(line) => {
                report.done += 1;
                report.lines.push(format!("✓ {}", if line.is_empty() {
                    step.title()
                } else {
                    line
                }));
            }
            Err(reason) => {
                report.failed += 1;
                report
                    .lines
                    .push(format!("✗ {}: {reason}", step.title()));
            }
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use dism_rules::cond::MockProbe;
    use dism_rules::model::{Action, CleanItem, Scan};
    use dism_rules::parse::parse_ruleset;
    use dism_rules::Lang;

    /// A rule this build can run (one plain delete) and one it cannot (unknown
    /// native engine).
    fn runnable_rule(name: &str) -> CleanItem {
        CleanItem {
            name_key: name.to_string(),
            name: name.to_string(),
            level: 3,
            description: None,
            group_key: "g".to_string(),
            group: "Группа".to_string(),
            scans: vec![Scan {
                work: 1,
                name: None,
                description: None,
                warning: None,
                applicable: None,
                rescan: false,
                restart: None,
                actions: vec![Action::RegDelete {
                    key: "HKEY_CURRENT_USER\\SOFTWARE\\Test".to_string(),
                    value: None,
                    wow64: false,
                }],
                group_raw: None,
            }],
        }
    }

    fn unsupported_rule(name: &str) -> CleanItem {
        let mut item = runnable_rule(name);
        item.scans[0].actions = vec![Action::Custom {
            proc_name: "NoSuchEngine".to_string(),
            flags: None,
        }];
        item
    }

    const OPT_XML: &str = r##"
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
    </Group>
  </SystemOptimization>
</Data>
"##;

    fn rules_with(items: Vec<CleanItem>) -> RuleSet {
        let mut rules = parse_ruleset(OPT_XML, &Lang::default()).expect("правила");
        rules.cleanup = items;
        rules
    }

    fn preset(cleanup: &[&str], settings: &[(&str, &str)]) -> Preset {
        let mut preset = Preset::default();
        {
            let section = preset.section_mut(Tab::Cleanup);
            for name in cleanup {
                section.ticks.push(name.to_string());
            }
        }
        {
            let section = preset.section_mut(Tab::Optimization);
            for (name, value) in settings {
                section.values.push((name.to_string(), value.to_string()));
            }
        }
        preset
    }

    #[test]
    fn a_runnable_rule_becomes_a_step_and_an_unrunnable_one_is_reported() {
        let rules = rules_with(vec![runnable_rule("Кэш"), unsupported_rule("Драйверы")]);
        let plan = build(&preset(&["Кэш", "Драйверы"], &[]), &rules, &MockProbe::default(), "тест");
        assert_eq!(plan.steps.len(), 1, "{:?}", plan.steps);
        assert_eq!(plan.steps[0].title(), "очистка: Кэш");
        assert_eq!(plan.skipped.len(), 1);
        assert_eq!(plan.skipped[0].0, "Драйверы");
        assert!(plan.skipped[0].1.contains("не умеет"), "{:?}", plan.skipped);
    }

    #[test]
    fn an_unknown_cleanup_name_is_reported_not_ignored() {
        // Otherwise "2 steps" could quietly mean 1: the file named something this
        // version does not have.
        let rules = rules_with(vec![runnable_rule("Кэш")]);
        let plan = build(
            &preset(&["Кэш", "Такого правила нет"], &[]),
            &rules,
            &MockProbe::default(),
            "тест",
        );
        assert_eq!(plan.steps.len(), 1);
        assert!(
            plan.skipped
                .iter()
                .any(|(what, why)| what == "Такого правила нет"
                    && why.contains("нет в этой версии")),
            "{:?}",
            plan.skipped
        );
    }

    #[test]
    fn only_ticked_rules_enter_the_plan() {
        let rules = rules_with(vec![runnable_rule("Кэш"), runnable_rule("Логи")]);
        let plan = build(&preset(&["Кэш"], &[]), &rules, &MockProbe::default(), "тест");
        assert_eq!(plan.steps.len(), 1);
        assert_eq!(plan.steps[0].title(), "очистка: Кэш");
    }

    #[test]
    fn a_white_list_ticks_every_supported_rule_it_does_not_name() {
        let rules = rules_with(vec![runnable_rule("Кэш"), runnable_rule("Логи")]);
        let mut preset = Preset::default();
        {
            let section = preset.section_mut(Tab::Cleanup);
            section.mode = crate::presets::Mode::White;
            section.keeps.push("Кэш".to_string());
        }
        let plan = build(&preset, &rules, &MockProbe::default(), "тест");
        assert_eq!(plan.steps.len(), 1);
        assert_eq!(plan.steps[0].title(), "очистка: Логи");
    }

    #[test]
    fn settings_are_parsed_and_unknown_ones_are_reported() {
        let rules = rules_with(vec![]);
        let plan = build(
            &preset(&[], &[("Скрыть кнопку", "включено"), ("Нет такой", "включено")]),
            &rules,
            &MockProbe::default(),
            "тест",
        );
        assert_eq!(plan.steps.len(), 1);
        matches!(plan.steps[0], Step::Setting { .. });
        assert_eq!(plan.skipped.len(), 1);
        assert!(plan.skipped[0].1.contains("нет на этом ПК"), "{:?}", plan.skipped);
    }

    #[test]
    fn a_bad_value_is_reported_instead_of_guessed() {
        let rules = rules_with(vec![]);
        let plan = build(
            &preset(&[], &[("Скрыть кнопку", "может быть")]),
            &rules,
            &MockProbe::default(),
            "тест",
        );
        assert!(plan.steps.is_empty(), "{:?}", plan.steps);
        assert!(plan.skipped[0].1.contains("непонятное значение"));
    }

    fn preset_with_tweaks(ticked: &[&str], kept: &[&str]) -> Preset {
        let mut preset = Preset::default();
        let section = preset.section_mut(Tab::Tweaks);
        section.ticks = ticked.iter().map(|name| name.to_string()).collect();
        section.keeps = kept.iter().map(|name| name.to_string()).collect();
        preset
    }

    #[test]
    fn ticked_windows_settings_become_steps_with_canonical_ids() {
        let rules = rules_with(vec![]);
        let mut preset = preset_with_tweaks(&["PRIV-01", "ui-08"], &["UI-11"]);
        // Twice in one file is still one change.
        preset.section_mut(Tab::Tweaks).ticks.push("priv-01".to_string());
        let plan = build(&preset, &rules, &MockProbe::default(), "тест");
        let ids: Vec<&str> = plan
            .steps
            .iter()
            .filter_map(|step| match step {
                Step::Tweak { id, .. } => Some(id.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(ids, vec!["PRIV-01", "UI-08"], "{:?}", plan.steps);
        assert!(
            plan.steps[0].title().contains("рекламный"),
            "{}",
            plan.steps[0].title()
        );
        // A setting nobody has applied and reverted yet says so in the preview.
        assert!(
            plan.steps[0].title().contains("не проверено"),
            "{}",
            plan.steps[0].title()
        );
    }

    #[test]
    fn an_unknown_windows_setting_is_reported_not_ignored() {
        let rules = rules_with(vec![]);
        let plan = build(
            &preset_with_tweaks(&["PRIV-01", "PRIV-99"], &[]),
            &rules,
            &MockProbe::default(),
            "тест",
        );
        assert_eq!(plan.steps.len(), 1);
        assert!(
            plan.skipped
                .iter()
                .any(|(what, why)| what == "PRIV-99" && why.contains("нет в этой версии")),
            "{:?}",
            plan.skipped
        );
    }

    #[test]
    fn a_white_list_of_windows_settings_is_refused() {
        // "Tick everything this build knows" would write every setting at once.
        let rules = rules_with(vec![]);
        let mut preset = Preset::default();
        preset.section_mut(Tab::Tweaks).mode = Mode::White;
        let plan = build(&preset, &rules, &MockProbe::default(), "тест");
        assert!(plan.steps.is_empty(), "{:?}", plan.steps);
        assert!(
            plan.skipped
                .iter()
                .any(|(what, why)| what.contains("белый список")
                    && why.contains("не поддерживается")),
            "{:?}",
            plan.skipped
        );
    }

    #[test]
    fn a_window_setting_step_runs_through_the_executor() {
        let plan = RunPlan {
            source: "тест".to_string(),
            steps: vec![Step::Tweak {
                id: "UI-08".to_string(),
                on: true,
            }],
            skipped: Vec::new(),
        };
        let mut fake = Fake::new();
        let cancel = AtomicBool::new(false);
        let report = run(&plan, &mut fake, &cancel, &mut |_, _, _| {});
        assert_eq!(fake.calls, vec!["tweak:UI-08=true"]);
        assert_eq!(report.done, 1);
    }

    fn preset_with_appx(entries: &[(&str, bool, &str)]) -> Preset {
        let mut preset = Preset::default();
        let section = preset.section_mut(Tab::Appx);
        for (key, ticked, label) in entries {
            section.keyed.push(crate::presets::KeyedEntry {
                key: (*key).to_string(),
                ticked: *ticked,
                label: (*label).to_string(),
            });
        }
        preset
    }

    #[test]
    fn ticked_appx_keys_become_steps_and_others_are_reported() {
        let rules = rules_with(vec![]);
        let plan = build(
            &preset_with_appx(&[
                ("appx:Microsoft.SkypeApp_kzf8qxf38zg5c", true, "Skype"),
                ("appx!Microsoft.SkypeApp_15.1.0.0_x64__kzf8qxf38zg5c", false, "Skype точно"),
                ("appx-prov:Microsoft.SkypeApp", true, "Skype в образе"),
                ("appx:broken", true, "кривой ключ"),
                ("Skype по имени", true, ""),
            ]),
            &rules,
            &MockProbe::default(),
            "тест",
        );
        let steps: Vec<String> = plan
            .steps
            .iter()
            .filter_map(|step| match step {
                Step::AppxRemove { key, .. } => Some(key.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(
            steps,
            vec!["appx:Microsoft.SkypeApp_kzf8qxf38zg5c".to_string()],
            "{:?}",
            plan.steps
        );
        assert!(
            plan.steps[0].title().contains("приложение Appx"),
            "{}",
            plan.steps[0].title()
        );
        let skipped: Vec<&str> = plan.skipped.iter().map(|(what, _)| what.as_str()).collect();
        assert!(skipped.iter().any(|what| what.contains("appx-prov")), "{skipped:?}");
        assert!(skipped.iter().any(|what| what.contains("broken")), "{skipped:?}");
        assert!(
            skipped.iter().any(|what| what.contains("Skype по имени")),
            "{skipped:?}"
        );
    }

    #[test]
    fn a_white_list_of_appx_is_refused() {
        let rules = rules_with(vec![]);
        let mut preset = Preset::default();
        preset.section_mut(Tab::Appx).mode = Mode::White;
        let plan = build(&preset, &rules, &MockProbe::default(), "тест");
        assert!(plan.steps.is_empty(), "{:?}", plan.steps);
        assert!(
            plan.skipped.iter().any(|(what, why)| what.contains("белый список")
                && why.contains("не поддерживается")),
            "{:?}",
            plan.skipped
        );
    }

    #[test]
    fn an_appx_step_runs_through_the_executor() {
        let plan = RunPlan {
            source: "тест".to_string(),
            steps: vec![Step::AppxRemove {
                key: "appx:Microsoft.SkypeApp_kzf8qxf38zg5c".to_string(),
                label: "Skype".to_string(),
            }],
            skipped: Vec::new(),
        };
        let mut fake = Fake::new();
        let cancel = AtomicBool::new(false);
        let report = run(&plan, &mut fake, &cancel, &mut |_, _, _| {});
        assert_eq!(
            fake.calls,
            vec!["appx:appx:Microsoft.SkypeApp_kzf8qxf38zg5c"]
        );
        assert_eq!(report.done, 1);
    }

    #[test]
    fn other_tabs_are_named_in_the_preview_not_silently_dropped() {
        let rules = rules_with(vec![]);
        let mut preset = Preset::default();
        preset.section_mut(Tab::Programs).ticks.push("7-Zip".to_string());
        let plan = build(&preset, &rules, &MockProbe::default(), "тест");
        assert!(plan.steps.is_empty());
        assert_eq!(plan.skipped.len(), 1);
        assert!(plan.skipped[0].0.contains("программы"), "{:?}", plan.skipped);
        let preview = plan.preview(5);
        assert!(preview.contains("Не войдёт в запуск"), "{preview}");
    }

    /// Fake executor: records calls, can fail chosen steps.
    struct Fake {
        calls: Vec<String>,
        fail_on: Vec<String>,
        cancel_after: Option<usize>,
        cancel: Option<AtomicBool>,
    }

    impl Fake {
        fn new() -> Fake {
            Fake {
                calls: Vec::new(),
                fail_on: Vec::new(),
                cancel_after: None,
                cancel: None,
            }
        }
    }

    impl Executor for Fake {
        fn cleanup(&mut self, name: &str) -> Result<String, String> {
            self.calls.push(format!("cleanup:{name}"));
            self.maybe_cancel();
            if self.fail_on.iter().any(|f| f == name) {
                return Err("отказано в доступе".to_string());
            }
            Ok(format!("очищено: {name}"))
        }

        fn setting(&mut self, name: &str, value: OptValue) -> Result<String, String> {
            self.calls.push(format!("setting:{name}={value:?}"));
            self.maybe_cancel();
            Ok(format!("настройка: {name}"))
        }

        fn tweak(&mut self, id: &str, on: bool) -> Result<String, String> {
            self.calls.push(format!("tweak:{id}={on}"));
            self.maybe_cancel();
            if self.fail_on.iter().any(|f| f == id) {
                return Err("прежнее значение не прочитано".to_string());
            }
            Ok(format!("настройка Windows: {id}"))
        }

        fn appx(&mut self, key: &str) -> Result<String, String> {
            self.calls.push(format!("appx:{key}"));
            self.maybe_cancel();
            if self.fail_on.iter().any(|f| f == key) {
                return Err("пакет не найден".to_string());
            }
            Ok(format!("приложение Appx: {key}"))
        }
    }

    impl Fake {
        fn maybe_cancel(&self) {
            if let (Some(after), Some(flag)) = (self.cancel_after, self.cancel.as_ref()) {
                if self.calls.len() >= after {
                    flag.store(true, Ordering::SeqCst);
                }
            }
        }
    }

    fn plan_of(titles: &[&str]) -> RunPlan {
        RunPlan {
            source: "тест".to_string(),
            steps: titles
                .iter()
                .map(|name| Step::Cleanup {
                    name: (*name).to_string(),
                })
                .collect(),
            skipped: Vec::new(),
        }
    }

    #[test]
    fn steps_run_in_plan_order() {
        let plan = plan_of(&["А", "Б", "В"]);
        let mut fake = Fake::new();
        let cancel = AtomicBool::new(false);
        let mut seen = Vec::new();
        let report = run(&plan, &mut fake, &cancel, &mut |index, total, step| {
            seen.push(format!("{index}/{total} {}", step.title()));
        });
        assert_eq!(fake.calls, vec!["cleanup:А", "cleanup:Б", "cleanup:В"]);
        assert_eq!(report.done, 3);
        assert_eq!(report.failed, 0);
        assert_eq!(seen.len(), 3);
    }

    #[test]
    fn a_failed_step_does_not_stop_the_rest() {
        let plan = plan_of(&["А", "Б", "В"]);
        let mut fake = Fake::new();
        fake.fail_on.push("Б".to_string());
        let cancel = AtomicBool::new(false);
        let report = run(&plan, &mut fake, &cancel, &mut |_, _, _| {});
        assert_eq!(report.done, 2);
        assert_eq!(report.failed, 1);
        assert_eq!(fake.calls.len(), 3, "все шаги попробованы");
        assert!(report.lines.iter().any(|line| line.contains("отказано")));
    }

    #[test]
    fn cancelling_stops_the_next_step_and_reports_what_is_left() {
        let plan = plan_of(&["А", "Б", "В", "Г"]);
        let mut fake = Fake::new();
        let flag = std::sync::Arc::new(AtomicBool::new(false));
        fake.cancel = Some(AtomicBool::new(false));
        // Cancel after the first step by flipping the real flag in the callback.
        let cancel = flag.clone();
        let report = run(&plan, &mut fake, &flag, &mut |index, _, _| {
            if index == 0 {
                cancel.store(true, Ordering::SeqCst);
            }
        });
        assert_eq!(fake.calls, vec!["cleanup:А"]);
        assert!(report.cancelled);
        assert_eq!(report.done, 1);
        assert_eq!(report.not_started, 3);
        assert!(report.summary().contains("не начато 3"), "{}", report.summary());
    }

    #[test]
    fn a_cancelled_plan_never_starts_its_first_step() {
        let plan = plan_of(&["А"]);
        let mut fake = Fake::new();
        let cancel = AtomicBool::new(true);
        let report = run(&plan, &mut fake, &cancel, &mut |_, _, _| {});
        assert!(fake.calls.is_empty());
        assert!(report.cancelled);
        assert_eq!(report.not_started, 1);
    }
}
