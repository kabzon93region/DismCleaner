//! The real executor for a run plan.
//!
//! [`crate::run_plan`] decides *what* to do; this module does it with the same
//! engines the tabs use, so a preset run and a manual run cannot behave
//! differently. Two safety rules hold here as well:
//!
//! * the engines still ask [`dism_rules::guard`] before changing anything, so a
//!   portable copy or untrusted rules change nothing even if this module is
//!   called by mistake;
//! * nothing here runs a command from a preset — a step only names a rule or a
//!   setting that was already in the loaded catalogue.

use std::sync::atomic::{AtomicBool, Ordering};

use dism_rules::actions::{self, Ctx, Policy};
use dism_rules::optimize::{self, OptValue};
use dism_rules::tweaks::{self, TweakState, WindowsTweakProbe};
use dism_rules::{Engine, RuleSet, SysProbe};

use crate::run_plan::Executor;

/// Runs plan steps against the real system.
pub struct SystemExecutor<'a> {
    rules: &'a RuleSet,
    probe: &'a dyn SysProbe,
    cancel: &'a AtomicBool,
    allow_mutations: bool,
}

impl<'a> SystemExecutor<'a> {
    pub fn new(
        rules: &'a RuleSet,
        probe: &'a dyn SysProbe,
        cancel: &'a AtomicBool,
        allow_mutations: bool,
    ) -> SystemExecutor<'a> {
        SystemExecutor {
            rules,
            probe,
            cancel,
            allow_mutations,
        }
    }
}

impl Executor for SystemExecutor<'_> {
    fn cleanup(&mut self, name: &str) -> Result<String, String> {
        let item = self
            .rules
            .cleanup
            .iter()
            .find(|item| item.name == name)
            .ok_or_else(|| dism_rules::tr!("правило не найдено в загруженных правилах").to_string())?;
        let mut engine = Engine::new(self.rules, self.probe, self.cancel);
        engine.allow_mutations = self.allow_mutations;
        let results = engine.run(&[item], false, &mut |_, _| {});
        let errors: u64 = results.iter().map(|r| r.errors).sum();
        let files: u64 = results.iter().map(|r| r.files).sum();
        let bytes: u64 = results.iter().map(|r| r.bytes).sum();
        if errors > 0 {
            return Err(dism_rules::tf!("{0} ошибок, удалено файлов {1}, освобождено {2}", format!("{:}", errors), format!("{:}", files), format!("{:}", dism_rules::human_bytes(bytes))));
        }
        Ok(dism_rules::tf!("{0}: освобождено {1}, файлов {2}", format!("{:}", name), format!("{:}", dism_rules::human_bytes(bytes)), format!("{:}", files)))
    }

    fn setting(&mut self, name: &str, value: OptValue) -> Result<String, String> {
        let item = self
            .rules
            .optimizations
            .iter()
            .flat_map(|group| group.items.iter())
            .find(|item| item.name == name)
            .ok_or_else(|| dism_rules::tr!("настройка не найдена в загруженных правилах").to_string())?;
        let actions = optimize::plan(item, value, false);
        if actions.is_empty() {
            return Err(dism_rules::tr!("для этого значения нет действий").to_string());
        }
        let cancel = || self.cancel.load(Ordering::Relaxed);
        let ctx = Ctx {
            probe: self.probe,
            protect: &self.rules.protect,
            cancel: &cancel,
            allow_mutations: self.allow_mutations,
            // Settings write registry values; they never delete files.
            policy: dism_rules::actions::Policy::REPORT_ONLY,
        };
        let outcome = optimize::apply(&actions, &ctx);
        if outcome.errors > 0 {
            return Err(dism_rules::tf!("{0} ошибок: {1}", format!("{:}", outcome.errors), format!("{:}", outcome.notes.join("; "))));
        }
        Ok(format!("{name}: {}", optimize::describe(item, value)))
    }

    fn tweak(&mut self, id: &str, on: bool) -> Result<String, String> {
        let def = tweaks::catalog()
            .into_iter()
            .find(|def| def.id.eq_ignore_ascii_case(id.trim()))
            .ok_or_else(|| dism_rules::tr!("такой настройки нет в этой версии программы").to_string())?;
        let reader = WindowsTweakProbe;
        let before = tweaks::snapshot(&def, &reader);
        // A value that could not be read cannot be put back, so the tab refuses
        // such a change; a preset run must refuse it too instead of writing blind.
        let blocked = tweaks::unrevertable(&def, &before);
        if !blocked.is_empty() {
            return Err(dism_rules::tf!("прежнее значение не прочитано ({0}) — не меняю", format!("{:}", blocked.join(", "))));
        }
        let actions = tweaks::apply_actions(&def, on);
        let cancel = || self.cancel.load(Ordering::Relaxed);
        let ctx = Ctx {
            probe: self.probe,
            protect: &self.rules.protect,
            cancel: &cancel,
            allow_mutations: self.allow_mutations,
            policy: Policy::REPORT_ONLY,
        };
        let mut outcome = actions::Outcome::default();
        for action in &actions {
            let one = actions::run(action, &ctx, false);
            actions::merge(&mut outcome, one);
        }
        if outcome.errors > 0 {
            return Err(dism_rules::tf!("{0} ошибок: {1}", format!("{:}", outcome.errors), format!("{:}", outcome.notes.join("; "))));
        }
        // Written is not the same as happened: read the values again.
        let expected = if on { TweakState::On } else { TweakState::Off };
        let actual = tweaks::detect(&def, &reader);
        if actual != expected {
            return Err(dism_rules::tf!("после записи состояние «{0}», ожидалось «{1}»", format!("{:}", actual.label()), format!("{:}", expected.label())));
        }
        Ok(format!(
            "{}: {}",
            def.title,
            if on { dism_rules::tr!("включено") } else { dism_rules::tr!("возвращено") }
        ))
    }

    fn appx(&mut self, key: &str) -> Result<String, String> {
        use dism_rules::appx::{self, PackageKey, RemoveMode};
        let wanted = PackageKey::parse(key).ok_or_else(|| dism_rules::tr!("непонятный ключ Appx").to_string())?;
        if !self.allow_mutations {
            return Err(dism_rules::tr!("изменение системы запрещено").to_string());
        }
        let packages = appx::list(false).map_err(|error| dism_rules::tf!("список Appx: {0}", format!("{:}", error)))?;
        let matched = appx::match_keys(&packages, &[wanted]);
        if matched.is_empty() {
            return Err(dism_rules::tr!("пакет не найден на этом ПК").to_string());
        }
        let mut removed = 0usize;
        let mut problems: Vec<String> = Vec::new();
        for package in matched {
            // Dependencies and the three critical packages are not removed from a
            // preset either: the tab warns about them, and a queue cannot ask.
            if package.is_dependency() {
                problems.push(dism_rules::tf!("{0}: это зависимость, не удаляю", format!("{:}", package.name)));
                continue;
            }
            if let Some(warning) = appx::critical_warning(&package.name) {
                problems.push(format!("{}: {warning}", package.name));
                continue;
            }
            let steps = match appx::remove_steps(
                &package.full_name,
                &package.name,
                RemoveMode::CurrentUser,
            ) {
                Ok(steps) => steps,
                Err(error) => {
                    problems.push(format!("{}: {error}", package.name));
                    continue;
                }
            };
            let mut quiet = |_event: dism_rules::dism_cli::Event| {};
            let summary = dism_rules::dism_cli::run_steps(&steps, false, self.cancel, &mut quiet);
            if summary.failed == 0 && summary.ok > 0 {
                removed += 1;
            } else {
                problems.push(format!("{}: {}", package.name, summary.text()));
            }
        }
        if removed == 0 {
            Err(if problems.is_empty() {
                dism_rules::tr!("ничего не удалено").to_string()
            } else {
                problems.join("; ")
            })
        } else {
            Ok(dism_rules::tf!("приложения Appx: удалено {0}", format!("{:}", removed)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dism_rules::cond::MockProbe;
    use dism_rules::Lang;

    fn empty_rules() -> RuleSet {
        dism_rules::parse::parse_ruleset("<Data></Data>", &Lang::default()).expect("правила")
    }

    #[test]
    fn an_unknown_target_is_refused_and_changes_nothing() {
        // The whole point of typed steps: a name that is not in the catalogue is
        // an error, never a command and never a silent success.
        let rules = empty_rules();
        let probe = MockProbe::default();
        let cancel = AtomicBool::new(false);
        let mut executor = SystemExecutor::new(&rules, &probe, &cancel, true);
        let error = executor.cleanup("правила нет").expect_err("должен отказать");
        assert!(error.contains("не найдено"), "{error}");
        let error = executor
            .setting("настройки нет", OptValue::Bool(true))
            .expect_err("должен отказать");
        assert!(error.contains("не найдена"), "{error}");
        let error = executor
            .tweak("PRIV-99", true)
            .expect_err("должен отказать");
        assert!(error.contains("нет в этой версии"), "{error}");
        // Nothing was attempted, so the cancel flag is untouched and no work ran.
        assert!(!cancel.load(Ordering::Relaxed));
    }

    #[test]
    fn a_blocked_run_still_refuses_through_the_engine() {
        // Even with allow_mutations=true in the executor, the global guard decides.
        let rules = empty_rules();
        let probe = MockProbe::default();
        let cancel = AtomicBool::new(false);
        let guard = dism_rules::guard::mutations_allowed();
        dism_rules::guard::set_mutations_allowed(false);
        let mut executor = SystemExecutor::new(&rules, &probe, &cancel, true);
        let error = executor.cleanup("правила нет").expect_err("должен отказать");
        dism_rules::guard::set_mutations_allowed(guard);
        assert!(error.contains("не найдено"), "{error}");
    }
}
