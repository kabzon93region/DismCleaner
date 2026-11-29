//! Background worker: owns the rule engine and reports progress through a channel.
//!
//! Only one operation runs at a time — the same restriction the original has,
//! because two concurrent modifications of the same machine are a recipe for
//! corrupted state.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;

use dism_rules::actions::Failure;
use dism_rules::{CleanItem, Engine, ItemResult, RuleSet, WinProbe};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Scan,
    Clean,
}

pub enum Command {
    Scan(Vec<usize>),
    Clean(Vec<usize>),
    Shutdown,
}

#[derive(Debug)]
pub enum Event {
    Started {
        mode: Mode,
        total_work: u32,
    },
    Item {
        index: usize,
        result: ItemResult,
    },
    Progress {
        done_work: u32,
        total_work: u32,
        name: String,
    },
    Finished {
        mode: Mode,
        bytes: u64,
        files: u64,
        errors: u64,
        /// Locked entries queued for the next reboot (not errors).
        deferred: u64,
        /// Bytes per drive letter: the results screen says *where* space came back.
        drives: Vec<(char, u64)>,
        /// Entries that could not be removed; the UI offers "delete at reboot".
        failures: Vec<Failure>,
        cancelled: bool,
    },
    #[allow(dead_code)]
    Failed(String),
}

pub struct Worker {
    tx: Sender<Command>,
    rx: Receiver<Event>,
    cancel: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl Worker {
    pub fn spawn(rules: Arc<RuleSet>, probe: Arc<WinProbe>, allow_mutations: bool) -> Worker {
        let (tx_cmd, rx_cmd) = channel::<Command>();
        let (tx_ev, rx_ev) = channel::<Event>();
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_thread = Arc::clone(&cancel);

        let handle = std::thread::Builder::new()
            .name("dism-worker".into())
            .spawn(move || {
                while let Ok(cmd) = rx_cmd.recv() {
                    match cmd {
                        Command::Shutdown => break,
                        Command::Scan(indices) => {
                            run(&rules, &probe, &cancel_thread, &tx_ev, indices, Mode::Scan, allow_mutations);
                            cancel_thread.store(false, Ordering::Relaxed);
                        }
                        Command::Clean(indices) => {
                            run(&rules, &probe, &cancel_thread, &tx_ev, indices, Mode::Clean, allow_mutations);
                            cancel_thread.store(false, Ordering::Relaxed);
                        }
                    }
                }
            })
            .expect(dism_rules::tr!("не удалось запустить рабочий поток"));

        Worker {
            tx: tx_cmd,
            rx: rx_ev,
            cancel,
            handle: Some(handle),
        }
    }

    pub fn send(&self, cmd: Command) {
        let _ = self.tx.send(cmd);
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn try_recv(&self) -> Option<Event> {
        self.rx.try_recv().ok()
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Shutdown);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn run(
    rules: &RuleSet,
    probe: &WinProbe,
    cancel: &AtomicBool,
    tx: &Sender<Event>,
    indices: Vec<usize>,
    mode: Mode,
    allow_mutations: bool,
) {
    let items: Vec<(usize, &CleanItem)> = indices
        .iter()
        .filter_map(|i| rules.cleanup.get(*i).map(|it| (*i, it)))
        .collect();
    let mut engine = Engine::new(rules, probe, cancel);
    engine.allow_mutations = allow_mutations;
    let plain: Vec<&CleanItem> = items.iter().map(|(_, i)| *i).collect();
    let total_work = engine.total_work(&plain).max(1);
    let _ = tx.send(Event::Started { mode, total_work });

    let dry_run = mode == Mode::Scan;
    let mut done_work = 0u32;
    let (mut bytes, mut files, mut errors, mut deferred) = (0u64, 0u64, 0u64, 0u64);
    let mut drives: Vec<(char, u64)> = Vec::new();
    let mut failures: Vec<Failure> = Vec::new();

    for (idx, item) in &items {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let _ = tx.send(Event::Progress {
            done_work,
            total_work,
            name: item.name.clone(),
        });
        let results = engine.run(&[item], dry_run, &mut |_, _| {});
        for r in results {
            bytes += r.bytes;
            files += r.files;
            errors += r.errors;
            deferred += r.deferred;
            for (drive, size) in &r.drives {
                match drives.binary_search_by_key(drive, |(d, _)| *d) {
                    Ok(i) => drives[i].1 += *size,
                    Err(i) => drives.insert(i, (*drive, *size)),
                }
            }
            failures.extend(r.failures.iter().cloned());
            let _ = tx.send(Event::Item {
                index: *idx,
                result: r,
            });
        }
        done_work += item.max_work();
    }

    let _ = tx.send(Event::Finished {
        mode,
        bytes,
        files,
        errors,
        deferred,
        drives,
        failures,
        cancelled: cancel.load(Ordering::Relaxed),
    });
}
