//! One background job: a worker thread, a cancel flag and a stream of events.
//!
//! Every tab that changes the system (обновления, компоненты, Appx) needs the same
//! plumbing: start the work away from the UI thread, show what the tool prints,
//! let the user stop it, report the result. This module holds that plumbing once.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;

use dism_rules::dism_cli::{Event, Summary};

enum Message {
    Event(Event),
    Done(Result<Summary, String>),
}

#[derive(Default)]
pub struct Job {
    rx: Option<Receiver<Message>>,
    cancel: Arc<AtomicBool>,
    started: Option<std::time::Instant>,
    progress: (usize, usize),
}

impl Job {
    pub fn running(&self) -> bool {
        self.rx.is_some()
    }

    /// Ask the worker to stop. The child process is killed by the runner.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn progress(&self) -> (usize, usize) {
        self.progress
    }

    pub fn elapsed(&self) -> Option<std::time::Duration> {
        self.started.map(|s| s.elapsed())
    }

    /// Start `work` on a thread. The closure receives the cancel flag and a sink
    /// for events; whatever it returns becomes the result of the job.
    pub fn start<F>(&mut self, work: F)
    where
        F: FnOnce(&AtomicBool, &mut dyn FnMut(Event)) -> Summary + Send + 'static,
    {
        if self.running() {
            return;
        }
        let (tx, rx) = channel::<Message>();
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = Arc::clone(&self.cancel);
        self.started = Some(std::time::Instant::now());
        self.progress = (0, 0);
        self.rx = Some(rx);
        let spawned = std::thread::Builder::new()
            .name("dism-job".into())
            .spawn(move || {
                let sender = tx.clone();
                let mut log = move |event: Event| {
                    let _ = sender.send(Message::Event(event));
                };
                let summary = work(&cancel, &mut log);
                let _ = tx.send(Message::Done(Ok(summary)));
            });
        if spawned.is_err() {
            self.rx = None;
            self.started = None;
        }
    }

    /// Drain pending messages. Returns `Some(result)` once the job has finished.
    /// Events are handed to `on_event` in order.
    pub fn poll(
        &mut self,
        on_event: &mut dyn FnMut(Event),
    ) -> Option<Result<Summary, String>> {
        let rx = self.rx.take()?;
        let mut result: Option<Result<Summary, String>> = None;
        loop {
            match rx.try_recv() {
                Ok(Message::Event(event)) => {
                    if let Event::Progress { done, total } = &event {
                        self.progress = (*done, *total);
                    }
                    on_event(event);
                }
                Ok(Message::Done(done)) => {
                    result = Some(done);
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    result = Some(Err(dism_rules::tr!("рабочий поток завершился неожиданно").to_string()));
                    break;
                }
            }
        }
        if result.is_none() {
            self.rx = Some(rx);
        } else {
            self.started = None;
        }
        result
    }
}
