use crate::{
    keepass::Binding,
    providers::{Connection, Protocol, Provider},
};
use anyhow::Result;
use eframe::egui;
use std::sync::mpsc;

#[cfg(test)]
mod integration;

#[derive(Default)]
pub(super) struct Form {
    pub enabled: bool,
    database: String,
    entry: String,
    password: String,
    selected: Option<String>,
    pending: Option<mpsc::Receiver<Result<Option<Connection>>>>,
    message: String,
}

impl Form {
    pub fn fields(&mut self, ui: &mut egui::Ui, connection: &mut Connection) -> bool {
        if !matches!(
            connection.protocol,
            Protocol::ChatCompletions | Protocol::Responses | Protocol::Messages
        ) {
            return false;
        }
        if ui
            .checkbox(&mut self.enabled, "Use a KeePass entry on this device")
            .changed()
        {
            connection.key.clear();
            self.password.clear();
            self.message.clear();
        }
        if !self.enabled {
            return false;
        }
        ui.label("KeePass database");
        ui.horizontal_wrapped(|ui| {
            ui.text_edit_singleline(&mut self.database);
            #[cfg(windows)]
            if ui.button("Browse…").clicked()
                && let Some(p) = rfd::FileDialog::new()
                    .add_filter("KeePass database", &["kdbx"])
                    .pick_file()
            {
                self.database = crate::projects::display_path(&p);
            }
        });
        ui.label("Entry path");
        ui.add(egui::TextEdit::singleline(&mut self.entry).hint_text("Development/Provider"));
        self.prompt(ui);
        ui.weak("Use the Password field as this provider’s API key. The key stays on this device for 30 minutes or until locked. Unlock again after restart.");
        true
    }
    fn prompt(&mut self, ui: &mut egui::Ui) {
        super::optional_tools::keepass_help(ui);
        ui.label("Database password");
        ui.add(egui::TextEdit::singleline(&mut self.password).password(true));
    }
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }
    pub fn connect(&mut self, connection: Connection) {
        match Binding::new(
            &self.database,
            &self.entry,
            &connection.base,
            connection.protocol,
        ) {
            Ok(binding) => self.start(binding, Some(connection)),
            Err(e) => self.message = e.to_string(),
        }
    }
    fn start(&mut self, binding: Binding, new: Option<Connection>) {
        let password = std::mem::take(&mut self.password);
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        self.message.clear();
        std::thread::spawn(move || {
            let result = binding.unlock(password, new.is_some()).map(|grant| {
                new.map(|mut c| {
                    c.key = grant;
                    c
                })
            });
            if tx.send(result).is_err() {
                binding.lock();
            }
        });
    }
    pub fn poll(&mut self, ui: &mut egui::Ui) -> Option<Connection> {
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Unlocking KeePass entry…");
                    });
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(100));
                    return None;
                }
                Ok(Ok(c)) => {
                    self.pending = None;
                    self.selected = None;
                    self.message.clear();
                    return c;
                }
                Ok(Err(e)) => self.message = e.to_string(),
                Err(_) => self.message = "KeePass unlock stopped".into(),
            }
            self.pending = None;
        }
        if !self.message.is_empty() {
            ui.label(&self.message);
        }
        None
    }
    pub fn row(&mut self, ui: &mut egui::Ui, p: &Provider) {
        let Some(reference) = p.keepass() else { return };
        let Ok(binding) = Binding::parse(reference) else {
            ui.label("Invalid KeePass binding");
            return;
        };
        if binding.base != p.base || binding.protocol != p.protocol {
            ui.label("Provider changed. Reconnect KeePass to this endpoint.");
            return;
        }
        if binding.unlocked() {
            ui.horizontal(|ui| {
                ui.label("KeePass · Unlocked on this device");
                if ui.small_button("Lock").clicked() {
                    binding.lock();
                }
            });
        } else if self.selected.as_deref() == Some(&p.id) {
            ui.label(format!("{} · {}", binding.database, binding.entry));
            self.prompt(ui);
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(!self.busy(), egui::Button::new("Unlock for 30 minutes"))
                    .clicked()
                {
                    self.start(binding, None);
                }
                if ui.small_button("Cancel").clicked() {
                    *self = Self::default();
                }
            });
        } else if ui
            .add_enabled(!self.busy(), egui::Button::new("Unlock KeePass…"))
            .clicked()
        {
            self.selected = Some(p.id.clone());
            self.password.clear();
        }
    }
}
