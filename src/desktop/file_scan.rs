use eframe::egui;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

/// One filesystem worker per listing. Navigation invalidates its result without
/// spawning more workers against a disconnected project share.
pub(super) struct Scan<T> {
    generation: u64,
    completed: Option<Instant>,
    pending: Option<(u64, Receiver<T>)>,
}

impl<T> Default for Scan<T> {
    fn default() -> Self { Self { generation: 0, completed: None, pending: None } }
}

impl<T: Send + 'static> Scan<T> {
    pub fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.completed = None;
    }

    pub fn poll<F>(&mut self, ctx: &egui::Context, job: impl FnOnce() -> F) -> Option<T>
    where F: FnOnce() -> T + Send + 'static {
        if let Some((generation, receiver)) = &self.pending {
            match receiver.try_recv() {
                Ok(value) if *generation == self.generation => {
                    self.pending = None;
                    self.completed = Some(Instant::now());
                    return Some(value);
                }
                Err(TryRecvError::Empty) => return None,
                _ => self.pending = None,
            }
        }
        if self.completed.is_none_or(|at| at.elapsed() >= Duration::from_secs(2)) {
            let (tx, rx) = mpsc::channel();
            let ctx = ctx.clone();
            let job = job();
            std::thread::spawn(move || {
                let _time = crate::diagnostics::Timing::start("Background file listing");
                if tx.send(job()).is_ok() { ctx.request_repaint(); }
            });
            self.pending = Some((self.generation, rx));
        }
        None
    }
}
