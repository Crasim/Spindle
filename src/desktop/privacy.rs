use crate::{
    net_request::credential::{self, Kind},
    privacy::{Settings, Ssn},
};
use eframe::egui;
use zeroize::Zeroize;
mod rules;

#[derive(Default)]
pub(super) struct Form {
    url: String,
    kind: Kind,
    username: String,
    secret: zeroize::Zeroizing<String>,
    message: String,
    identity: Option<(u64, String)>,
    visible: bool,
    fields: Option<String>,
    rules: rules::Editor,
}

impl Form {
    pub(super) fn tick(&mut self) {
        if !self.visible && self.identity.is_some() {
            self.clear();
        }
        self.visible = false;
        credential::expire();
    }

    fn clear(&mut self) {
        self.username.zeroize();
        self.secret.zeroize();
        self.url.clear();
        self.identity = None;
        self.message.clear();
    }

    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        p: &mut Settings,
        chat: u64,
        model: &str,
        project: Option<&std::path::Path>,
    ) -> bool {
        let before = p.clone();
        ui.add_space(8.);
        egui::CollapsingHeader::new(egui::RichText::new("Model privacy").strong())
            .id_salt("privacy-controls").show(ui, |ui| {
            ui.weak("Applies on this device, including trusted models. Local messages, imported history and device sync retain the originals.");
            ui.checkbox(&mut p.outbound, "Filter text before sending to models and MCP clients");
            ui.checkbox(&mut p.replies, "Check replies before displaying or running tools");
            if p.replies {
                ui.checkbox(&mut p.stream, "Stream checked lines and longer passages");
                ui.weak("Incomplete text and structured output are held back. A flagged tool call stops without running.");
            }
            ui.checkbox(&mut p.images_blocked, "Block images in model prompts and binary files over MCP");
            ui.separator();
            ui.strong("What to redact");
            ui.checkbox(&mut p.secrets, "Passwords, tokens and private keys");
            ui.label("US Social Security numbers");
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut p.ssn, Ssn::Hide, "Hide all");
                ui.selectable_value(&mut p.ssn, Ssn::LastTwo, "Keep last two");
                ui.selectable_value(&mut p.ssn, Ssn::Off, "Off");
            });
            ui.checkbox(&mut p.contact, "Email, US phone, card numbers and labeled personal details");
            ui.checkbox(&mut p.health, "Labeled health details, patient names and record numbers");
            ui.checkbox(&mut p.devices, "Device identifiers, IPv4 addresses and home folder names");
            ui.checkbox(&mut p.local, "Detect names and addresses in prose with the built-in model");
            if p.local {
                ui.weak("PII Nano runs on this CPU without a server. It also checks enabled contact and secret categories. It can miss details, hide ordinary names and slow long chats.");
            }
            ui.collapsing("On-device model license and credits", |ui| {
                ui.label(include_str!("../../assets/privacy/NOTICE"));
                ui.label(include_str!("../../assets/privacy/LICENSE"));
            });
            ui.label("Other field names, separated by commas");
            let fields = self.fields.get_or_insert_with(|| p.fields.clone());
            ui.add(egui::TextEdit::singleline(fields).char_limit(512).hint_text("Case ID, Customer code"));
            if fields.len() > 512 {
                ui.label("Keep the list under 512 bytes.");
            } else if ui.add_enabled(*fields != p.fields, egui::Button::new("Save field names")).clicked() {
                p.fields = fields.clone();
            }
            ui.weak("Enter labels only. Never store a password here. Text patterns can miss sensitive information and can change code. Images are not scanned.");
            self.rules.show(ui,p,chat,project,crate::providers::route(model).0);
            ui.collapsing("Preview with sample data", |ui| {
                let example = "SSN 999-12-3456\nPassword: example only\nEmail: user@example.invalid\nPatient: Example Person\nHostname: demo-pc\nCase ID: 1234";
                ui.monospace(p.scoped(Some(chat),project,Some(crate::providers::route(model).0)).clean(example).as_ref());
                if !p.outbound && !p.replies { ui.weak("Both text filters are off."); }
            });
            ui.separator();
            ui.strong("Conversation access");
            ui.checkbox(&mut p.titles, "Share chat titles in project recall and MCP, and project names and paths in MCP");
            ui.weak("Off uses chat numbers. Excerpts and file contents may still include names you wrote. Trust controls which project chats a model can search.");
            ui.checkbox(&mut p.mcp_history, "Allow MCP clients to browse chats, check status, resume chats and retrieve files");
            ui.weak("External apps control their own transcripts and telemetry.");
            ui.separator();
            ui.collapsing("One-use HTTPS credential", |ui| self.credential(ui, chat, model));
        });
        before != *p
    }

    fn credential(&mut self, ui: &mut egui::Ui, chat: u64, model: &str) {
        if self
            .identity
            .as_ref()
            .is_none_or(|(id, m)| *id != chat || m != model)
        {
            self.clear();
            self.identity = Some((chat, model.to_owned()));
        }
        self.visible = true;
        if let Some(status) = credential::active() {
            ui.label(status);
            if ui.button("Revoke credential").clicked() {
                credential::revoke();
            }
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs(1));
        }
        ui.label(format!("Chat #{chat} · {model}"));
        ui.weak("For the next matching http_request on this device within five minutes. The server receives the credential. The model gets only the status code. Normal network permissions apply.");
        ui.label("Exact HTTPS GET URL without credentials or query");
        ui.add(egui::TextEdit::singleline(&mut self.url).hint_text("https://example.org/status"));
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.kind, Kind::Bearer, "Bearer token");
            ui.selectable_value(&mut self.kind, Kind::Basic, "Basic auth");
            ui.selectable_value(&mut self.kind, Kind::ApiKey, "API key");
        });
        if self.kind == Kind::Basic {
            ui.add(egui::TextEdit::singleline(&mut self.username).hint_text("Username"));
        }
        ui.add(
            egui::TextEdit::singleline(&mut *self.secret)
                .password(true)
                .hint_text("Password or token"),
        );
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(!self.secret.is_empty(), egui::Button::new("Arm once"))
                .clicked()
            {
                let result = credential::arm(
                    chat,
                    model,
                    &self.url,
                    self.kind,
                    &self.username,
                    &self.secret,
                );
                self.secret.zeroize();
                self.username.zeroize();
                self.message = result.err().map(|e| e.to_string()).unwrap_or_default();
            }
            if ui.button("Clear fields").clicked() {
                self.clear();
            }
        });
        if !self.message.is_empty() {
            ui.label(&self.message);
        }
        ui.weak("Tell the model the URL and ask it to use the one-use credential. Its only header should be X-Spindle-Credential set to once. Never paste the secret in chat.");
    }
}
