//! One background run of a whole-machine preset.
//!
//! The plan is built on the interface thread (it only reads the catalogue), then
//! handed to this runner: a thread, a cancel flag and a stream of step events, so
//! the window keeps drawing while files are deleted. The runner never starts a
//! second run and never reboots anything — it reports what happened and stops.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;

use dism_rules::{RuleSet, WinProbe};

use crate::executor::SystemExecutor;
use crate::run_plan::{self, RunPlan, RunReport};

/// What the runner reports to the window.
#[derive(Debug)]
pub enum Event {
    /// A step is about to run.
    Step {
        index: usize,
        total: usize,
        title: String,
    },
    /// The run is over.
    Finished(Box<RunReport>),
}

/// A preset run in progress or just finished.
pub struct PresetRun {
    rx: Option<Receiver<Event>>,
    cancel: Arc<AtomicBool>,
    started: std::time::Instant,
    /// Preset title, for the log and the result window.
    pub source: String,
    /// `(шаг, всего)` for the progress bar.
    pub progress: (usize, usize),
    /// Step titles as they started, for the live log.
    pub lines: Vec<String>,
    /// Filled once the run has finished.
    pub finished: Option<RunReport>,
}

impl PresetRun {
    /// Start a plan. `allow_mutations` is the same switch the tabs use.
    pub fn start(
        plan: RunPlan,
        rules: Arc<RuleSet>,
        probe: Arc<WinProbe>,
        allow_mutations: bool,
    ) -> PresetRun {
        let (tx, rx) = channel::<Event>();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancel);
        let source = plan.source.clone();
        let total = plan.steps.len();
        let sender = tx.clone();
        let spawned = std::thread::Builder::new()
            .name("preset-run".into())
            .spawn(move || {
                let mut executor =
                    SystemExecutor::new(&rules, probe.as_ref(), &flag, allow_mutations);
                let report = run_plan::run(&plan, &mut executor, &flag, &mut |index, total, step| {
                    let _ = sender.send(Event::Step {
                        index,
                        total,
                        title: step.title(),
                    });
                });
                let _ = sender.send(Event::Finished(Box::new(report)));
            });
        if spawned.is_err() {
            return PresetRun {
                rx: None,
                cancel,
                started: std::time::Instant::now(),
                source,
                progress: (0, total),
                lines: Vec::new(),
                finished: Some(RunReport {
                    not_started: total,
                    cancelled: true,
                    lines: vec!["не удалось запустить рабочий поток".to_string()],
                    ..RunReport::default()
                }),
            };
        }
        PresetRun {
            rx: Some(rx),
            cancel,
            started: std::time::Instant::now(),
            source,
            progress: (0, total),
            lines: Vec::new(),
            finished: None,
        }
    }

    /// Is the thread still working?
    pub fn running(&self) -> bool {
        self.finished.is_none()
    }

    /// Ask the run to stop before its next step.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    /// Has cancellation been requested?
    pub fn cancelling(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    pub fn elapsed(&self) -> std::time::Duration {
        self.started.elapsed()
    }

    /// Collect what happened since the last frame. Returns true when the run just
    /// finished (the report is then in [`PresetRun::finished`]).
    pub fn poll(&mut self) -> bool {
        let Some(rx) = self.rx.take() else {
            return false;
        };
        loop {
            match rx.try_recv() {
                Ok(Event::Step {
                    index,
                    total,
                    title,
                }) => {
                    self.progress = (index + 1, total);
                    self.lines.push(title);
                }
                Ok(Event::Finished(report)) => {
                    self.finished = Some(*report);
                    return true;
                }
                Err(TryRecvError::Empty) => {
                    self.rx = Some(rx);
                    return false;
                }
                Err(TryRecvError::Disconnected) => {
                    // The thread died without reporting: say so instead of
                    // pretending the run completed.
                    self.finished = Some(RunReport {
                        cancelled: true,
                        not_started: self.progress.1.saturating_sub(self.progress.0),
                        lines: vec!["рабочий поток завершился неожиданно".to_string()],
                        ..RunReport::default()
                    });
                    return true;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::run_plan::Step;

    fn plan_of(names: &[&str]) -> RunPlan {
        RunPlan {
            source: "тест".to_string(),
            steps: names
                .iter()
                .map(|name| Step::Cleanup {
                    name: (*name).to_string(),
                })
                .collect(),
            skipped: Vec::new(),
        }
    }

    fn rules() -> Arc<RuleSet> {
        Arc::new(
            dism_rules::parse::parse_ruleset("<Data></Data>", &dism_rules::Lang::default())
                .expect("правила"),
        )
    }

    /// Wait for the thread with a hard limit, so a broken runner fails a test
    /// instead of hanging the suite.
    fn wait(run: &mut PresetRun) {
        let start = std::time::Instant::now();
        loop {
            if run.poll() {
                return;
            }
            if start.elapsed() > std::time::Duration::from_secs(10) {
                panic!("прогон не закончился за 10 с");
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    #[test]
    fn unknown_names_fail_without_touching_the_system() {
        // The catalogue is empty, so both steps are refused by the executor. This
        // exercises the real thread without any system change.
        let run = PresetRun::start(
            plan_of(&["нет такого правила", "и такого тоже"]),
            rules(),
            Arc::new(WinProbe::new(std::path::PathBuf::from("."))),
            true,
        );
        let mut run = run;
        wait(&mut run);
        let report = run.finished.as_ref().expect("итог");
        assert_eq!(report.done, 0);
        assert_eq!(report.failed, 2, "{report:?}");
        assert!(!run.running());
        assert!(report.summary().contains("ошибок 2"), "{}", report.summary());
    }

    #[test]
    fn an_empty_plan_finishes_immediately() {
        let mut run = PresetRun::start(
            plan_of(&[]),
            rules(),
            Arc::new(WinProbe::new(std::path::PathBuf::from("."))),
            false,
        );
        wait(&mut run);
        let report = run.finished.as_ref().expect("итог");
        assert_eq!(report.done, 0);
        assert_eq!(report.failed, 0);
        assert!(!report.cancelled);
    }

    #[test]
    fn cancelling_before_the_first_step_keeps_everything_not_started() {
        let flag = Arc::new(AtomicBool::new(true));
        let plan = plan_of(&["а", "б"]);
        let mut executor_rules = rules();
        let _ = &mut executor_rules;
        let cancel = Arc::clone(&flag);
        let report = run_plan::run(&plan, &mut FakeExecutor, &cancel, &mut |_, _, _| {});
        assert!(report.cancelled);
        assert_eq!(report.not_started, 2);
        assert!(cancel.load(Ordering::SeqCst));
    }

    struct FakeExecutor;
    impl crate::run_plan::Executor for FakeExecutor {
        fn cleanup(&mut self, _name: &str) -> Result<String, String> {
            Ok(String::new())
        }
        fn setting(
            &mut self,
            _name: &str,
            _value: dism_rules::optimize::OptValue,
        ) -> Result<String, String> {
            Ok(String::new())
        }
        fn tweak(&mut self, _id: &str, _on: bool) -> Result<String, String> {
            Ok(String::new())
        }
        fn appx(&mut self, _key: &str) -> Result<String, String> {
            Ok(String::new())
        }
    }
}
