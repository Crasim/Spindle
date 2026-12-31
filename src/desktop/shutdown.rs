use super::{Desktop, UnboundedSender, egui};
use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::{AtomicBool, Ordering},
    mpsc,
};

struct Problem {
    message: String,
    retry: Option<mpsc::Sender<()>>,
}

#[derive(Default)]
pub(crate) struct DesktopShutdown {
    closing: AtomicBool,
    finished: AtomicBool,
    restarting: AtomicBool,
    reset: Mutex<Option<usize>>,
    detached: AtomicBool,
    problem: Mutex<Option<Problem>>,
    wake_window: OnceLock<Box<dyn Fn(bool) + Send + Sync>>,
}

impl DesktopShutdown {
    // Only the local settings panel can arm a reset. A normal /exit, a
    // dropped UI, or a failed final save must never be interpreted as consent.
    pub(super) fn request_reset(&self,tx:&UnboundedSender<String>,spaces:usize)->anyhow::Result<()> {
        anyhow::ensure!(!self.closing.swap(true,Ordering::AcqRel),"Spindle is already closing");
        *self.reset.lock().unwrap()=Some(spaces);
        if tx.send("/exit".into()).is_err(){
            self.reset.lock().unwrap().take();
            anyhow::bail!("The workspace engine has already stopped");
        }
        Ok(())
    }

    pub(crate) fn apply_reset(&self)->anyhow::Result<()>{
        if let Some(expected)=self.reset.lock().unwrap().take(){
            crate::factory::Device::local()?.reset(expected)?;
            #[cfg(any(windows,target_os="linux"))]
            self.restarting.store(true,Ordering::Release);
        }
        Ok(())
    }

    pub(crate) fn restarting(&self) -> bool {
        self.restarting.load(Ordering::Acquire)
    }

    // Only the engine signals completion. A closed command channel alone says
    // nothing about whether the last session write succeeded.
    pub(super) fn request_exit(&self, tx: &UnboundedSender<String>) {
        if !self.closing.swap(true, Ordering::AcqRel) {
            let _ = tx.send("/exit".into());
        }
    }

    #[cfg(any(windows, target_os = "linux"))]
    pub(super) fn request_update_restart(
        &self,
        tx: &UnboundedSender<String>,
        _verified: crate::updates::VerifiedRestart,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            !self.closing.swap(true, Ordering::AcqRel),
            "Spindle is already closing"
        );
        self.restarting.store(true, Ordering::Release);
        if tx.send("/exit".into()).is_err() {
            self.restarting.store(false, Ordering::Release);
            anyhow::bail!("The workspace engine has already stopped");
        }
        Ok(())
    }

    pub(crate) fn finish(&self) {
        self.finished.store(true, Ordering::Release);
        if let Some(wake) = self.wake_window.get() {
            wake(true);
        }
    }

    fn show_problem(&self, error: &anyhow::Error, retry: Option<mpsc::Sender<()>>) {
        let mut problem = self.problem.lock().unwrap();
        if self.detached.load(Ordering::Acquire) || self.finished.load(Ordering::Acquire) {
            return;
        }
        *problem = Some(Problem {
            message: format!("{error:#}"),
            retry,
        });
        self.closing.store(true, Ordering::Release);
        drop(problem);
        if let Some(wake) = self.wake_window.get() {
            wake(false);
        }
    }

    pub(crate) fn failed(&self, error: &anyhow::Error) {
        self.reset.lock().unwrap().take();
        self.restarting.store(false, Ordering::Release);
        self.show_problem(error, None);
    }

    pub(crate) fn retry_save(&self, error: &anyhow::Error) -> bool {
        let (tx, rx) = mpsc::channel();
        self.show_problem(error, Some(tx));
        rx.recv().is_ok()
    }

    // Native teardown or a failed window creation must release a pending prompt.
    pub(crate) fn detach(&self) {
        self.detached.store(true, Ordering::Release);
        self.problem.lock().unwrap().take();
    }

    fn show(&self, ctx: &egui::Context) {
        let mut problem = self.problem.lock().unwrap();
        egui::CentralPanel::default().show(ctx, |ui| {
            if let Some(issue) = problem.as_ref() {
                let retryable = issue.retry.is_some();
                ui.heading(if retryable {
                    "Spindle couldn’t save your workspace"
                } else {
                    "The workspace engine stopped"
                });
                ui.label(&issue.message);
                ui.label("Recent changes may be lost if you close Spindle.");
                if retryable && ui.button("Retry save").clicked() {
                    if let Some(sender) = problem.take().and_then(|issue| issue.retry) {
                        let _ = sender.send(());
                    }
                } else if ui
                    .button(if retryable {
                        "Exit without saving"
                    } else {
                        "Close Spindle"
                    })
                    .clicked()
                {
                    self.restarting.store(false, Ordering::Release);
                    self.finished.store(true, Ordering::Release);
                    problem.take();
                    ctx.request_repaint();
                }
            } else {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(if self.reset.lock().unwrap().is_some() {
                        "Closing the workspace for a local factory reset…"
                    } else if self.restarting() {
                        "Saving the workspace and restarting Spindle…"
                    } else {
                        "Saving the workspace and closing Spindle…"
                    });
                });
            }
        });
    }
}

impl Desktop {
    pub(crate) fn attach_shutdown(
        &mut self,
        cc: &eframe::CreationContext<'_>,
        shutdown: Arc<DesktopShutdown>,
    ) {
        let ctx = cc.egui_ctx.clone();
        #[cfg(windows)]
        let hwnd = super::window_handle(cc);
        let _ = shutdown.wake_window.set(Box::new(move |finished| {
            #[cfg(windows)]
            if let Some(hwnd) = hwnd {
                use windows_sys::Win32::UI::WindowsAndMessaging::{
                    GetWindowThreadProcessId, IsIconic, IsWindowVisible, PostMessageW,
                    SW_SHOWNOACTIVATE, ShowWindowAsync, WM_CLOSE,
                };
                let hwnd = hwnd as _;
                unsafe {
                    let mut owner = 0;
                    GetWindowThreadProcessId(hwnd, &mut owner);
                    if owner == std::process::id() {
                        // A window minimized *before* hiding can stay iconic forever.
                        // Restore without taking focus so winit processes the final frame.
                        if IsIconic(hwnd) != 0 || IsWindowVisible(hwnd) == 0 {
                            ShowWindowAsync(hwnd, SW_SHOWNOACTIVATE);
                        }
                        if finished {
                            PostMessageW(hwnd, WM_CLOSE, 0, 0);
                        }
                    }
                }
            }
            if !finished {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            }
            ctx.request_repaint();
        }));
        self.shutdown = shutdown;
    }

    pub(super) fn closing(&mut self, ctx: &egui::Context) -> bool {
        if self.shutdown.finished.load(Ordering::Acquire) {
            self.tray = None;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return true;
        }
        if !cfg!(target_os = "android")
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Q))
        {
            self.shutdown.request_exit(&self.tx);
        }
        if !self.shutdown.closing.load(Ordering::Acquire) {
            return false;
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        self.shutdown.show(ctx);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::transcript_tests::{fixture, visible_text};
    use egui::{Event, Modifiers, PointerButton, RawInput};
    use std::time::Duration;

    #[test]
    fn shutdown_shortcut_is_idempotent_and_does_not_hide_to_tray() {
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut app) = fixture(dir.path(), 0);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        app.tx = tx;
        app.view.state.preferences.background = true;
        let key = Event::Key {
            key: egui::Key::Q,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::COMMAND,
        };
        let ui = ctx.run(
            RawInput {
                events: vec![key],
                ..Default::default()
            },
            |ctx| {
                assert!(app.closing(ctx));
            },
        );
        assert!(visible_text(&ui, "Saving the workspace and closing Spindle…").is_some());
        for _ in 0..8 {
            app.shutdown.request_exit(&app.tx);
        }
        assert_eq!(rx.try_recv().unwrap(), "/exit");
        assert!(rx.try_recv().is_err());
        assert!(!app.shutdown.finished.load(Ordering::Acquire));
        app.shutdown.finish();
        let ui = ctx.run(RawInput::default(), |ctx| assert!(app.closing(ctx)));
        assert!(
            ui.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .iter()
                .any(|cmd| matches!(cmd, egui::ViewportCommand::Close))
        );
    }

    #[test]
    fn shutdown_save_error_can_retry_or_explicitly_discard() {
        for retry in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let (ctx, mut app) = fixture(dir.path(), 0);
            app.shutdown.restarting.store(true, Ordering::Release);
            let (tx, rx) = mpsc::channel();
            app.shutdown
                .show_problem(&anyhow::anyhow!("File is locked"), Some(tx));
            let mut frame = |events| {
                ctx.run(
                    RawInput {
                        events,
                        ..Default::default()
                    },
                    |ctx| assert!(app.closing(ctx)),
                )
            };
            let ui = frame(vec![]);
            assert!(visible_text(&ui, "File is locked").is_some());
            let pos = visible_text(
                &ui,
                if retry {
                    "Retry save"
                } else {
                    "Exit without saving"
                },
            )
            .unwrap();
            let click = |pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::default(),
            };
            frame(vec![Event::PointerMoved(pos), click(true)]);
            frame(vec![click(false)]);
            assert_eq!(
                rx.try_recv(),
                if retry {
                    Ok(())
                } else {
                    Err(mpsc::TryRecvError::Disconnected)
                }
            );
            assert_eq!(app.shutdown.restarting(), retry);
            assert_eq!(app.shutdown.finished.load(Ordering::Acquire), !retry);
        }
    }

    #[test]
    fn shutdown_native_teardown_releases_waiting_writer() {
        let shutdown = Arc::new(DesktopShutdown::default());
        let (wake, woke) = mpsc::channel();
        assert!(
            shutdown
                .wake_window
                .set(Box::new(move |done| wake.send(done).unwrap()))
                .is_ok()
        );
        let worker = shutdown.clone();
        let pending = std::thread::spawn(move || worker.retry_save(&anyhow::anyhow!("Disk full")));
        assert!(!woke.recv_timeout(Duration::from_secs(2)).unwrap());
        shutdown.detach();
        assert!(!pending.join().unwrap());
        assert!(!shutdown.retry_save(&anyhow::anyhow!("Disk full")));
    }

    #[test]
    fn shutdown_does_not_wait_indefinitely_for_a_blocked_worker() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .build()
            .unwrap();
        let (ready, running) = mpsc::channel();
        let (release, gate) = mpsc::channel::<()>();
        let (done, finished) = mpsc::channel();
        runtime.spawn_blocking(move || {
            ready.send(()).unwrap();
            let _ = gate.recv_timeout(Duration::from_secs(10));
            let _ = done.send(());
        });
        running.recv_timeout(Duration::from_secs(2)).unwrap();
        crate::shutdown_workers(runtime);
        assert!(
            finished.try_recv().is_err(),
            "waited for the blocked worker"
        );
        release.send(()).unwrap();
        finished.recv_timeout(Duration::from_secs(2)).unwrap();
    }
}
