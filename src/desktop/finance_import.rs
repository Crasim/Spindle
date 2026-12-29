use super::*;
use crate::finance::sources::{Snapshot, Source, fetch};
use std::sync::mpsc;

#[derive(Default)]
pub(super) struct Panel {
    source: Source,
    secret: String,
    currency: String,
    days: Option<i64>,
    job: Option<mpsc::Receiver<anyhow::Result<Snapshot>>>,
    ready: Option<Snapshot>,
    status: String,
}
impl Panel {
    fn start(&mut self, ctx: egui::Context) {
        let (tx, rx) = mpsc::channel();
        let secret = std::mem::take(&mut self.secret);
        let currency = self.currency.to_ascii_uppercase();
        let source = self.source;
        let days = self.days.unwrap_or(30);
        self.status.clear();
        self.job = Some(rx);
        std::thread::spawn(move || {
            let result = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(anyhow::Error::from)
                .and_then(|rt| rt.block_on(fetch(source, secret, days, currency)));
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    fn poll(&mut self) {
        let Some(job) = &self.job else { return };
        match job.try_recv() {
            Ok(Ok(data)) => {
                self.status = format!("Received {} transactions.", data.rows);
                self.ready = Some(data);
            }
            Ok(Err(e)) => self.status = e.to_string(),
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => self.status = "Import interrupted".into(),
        }
        self.job = None;
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui) {
        self.poll();
        ui.collapsing("Financial data · read only", |ui| self.form(ui));
    }

    fn form(&mut self, ui: &mut egui::Ui) {
        if self.job.is_some() {
            ui.spinner();
            ui.label("Fetching transactions…");
            return;
        }
        if !self.status.is_empty() {
            ui.label(&self.status);
        }
        if let Some(snapshot) = &self.ready {
            let mut discard = false;
            ui.weak("The CSV contains dates and amounts. Attaching it to a chat may share it with your model provider.");
            ui.horizontal_wrapped(|ui| {
                if snapshot.rows > 0 && ui.button("Save CSV…").clicked() {
                    match save(&snapshot.csv) {
                        Ok(Some(path)) => {
                            self.status = format!("Saved to {path}");
                            discard = true;
                        }
                        Ok(None) => {}
                        Err(e) => self.status = format!("Save failed · {e}"),
                    }
                }
                if ui.button("Discard").clicked() {
                    discard = true;
                    self.status.clear()
                }
            });
            if discard {
                self.ready = None
            }
            return;
        }
        ui.label("One-time import. Credentials stay out of chat and aren't saved in settings. Reports omit payees, memos and account names.");
        let old = self.source;
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.source, Source::Ynab, "YNAB");
            ui.selectable_value(&mut self.source, Source::SimpleFin, "SimpleFIN Bridge");
        });
        if old != self.source {
            self.secret.clear();
            self.status.clear();
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("Last");
            for days in [7, 14, 30] {
                ui.selectable_value(self.days.get_or_insert(30), days, format!("{days} days"));
            }
        });
        let ynab = self.source == Source::Ynab;
        let valid = if ynab {
            ui.label("Last-used plan · enter the currency and personal access token.");
            ui.add(
                egui::TextEdit::singleline(&mut self.currency)
                    .char_limit(3)
                    .hint_text("Currency, e.g. USD"),
            );
            self.currency.len() == 3 && self.currency.bytes().all(|c| c.is_ascii_alphabetic())
        } else {
            ui.label("All linked accounts · use an existing Bridge access URL.");
            true
        };
        ui.add(
            egui::TextEdit::singleline(&mut self.secret)
                .id_salt(("financial credential", self.source as u8))
                .password(true)
                .char_limit(4096)
                .hint_text(if ynab {
                    "Personal access token"
                } else {
                    "Access URL"
                }),
        );
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    valid && !self.secret.trim().is_empty(),
                    egui::Button::new("Fetch transactions"),
                )
                .clicked()
            {
                self.start(ui.ctx().clone());
            }
            if ui.button("Clear").clicked() {
                self.secret.clear();
                self.status.clear();
            }
        });
    }
}

#[cfg(test)]
#[test]
fn finance_import_requires_a_save_and_does_not_retain_credentials() {
    let mut panel = Panel {
        secret: "invalid value".into(),
        ..Default::default()
    };
    panel.start(egui::Context::default());
    assert!(panel.secret.is_empty());
    // No request goes out because the token is malformed.
    assert!(
        panel
            .job
            .take()
            .unwrap()
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap()
            .is_err()
    );
    let (tx, rx) = mpsc::channel();
    panel.job = Some(rx);
    tx.send(Ok(Snapshot {
        rows: 2,
        csv: b"synthetic".to_vec(),
    }))
    .unwrap();
    panel.poll();
    assert_eq!(panel.ready.unwrap().csv, b"synthetic");
    assert!(panel.job.is_none());
    assert!(!panel.status.contains("Saved"));
}
fn save(csv: &[u8]) -> anyhow::Result<Option<String>> {
    let name = format!(
        "transactions-{}.csv",
        chrono::Utc::now().format("%Y%m%d-%H%M%S")
    );
    #[cfg(target_os = "android")]
    {
        Ok(Some(crate::android::download_file(&name, csv)?))
    }
    #[cfg(not(target_os = "android"))]
    {
        let Some(path) = super::download_target(&name) else {
            return Ok(None);
        };
        #[cfg(target_os = "linux")]
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?
        }
        crate::tools::write_generated(&path, csv, false)?;
        Ok(Some(crate::projects::display_path(&path).to_string()))
    }
}
