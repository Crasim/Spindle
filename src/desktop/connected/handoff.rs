use super::*;
use crate::libraries::handoff::{Origin, Preview, prepare};

pub(super) struct Form {
    source: Origin,
    filter: String,
    target: String,
    full: bool,
    preview: Option<Preview>,
    request: String,
    submitted: Option<u64>,
    error: String,
}

impl Form {
    pub(super) fn pending(&self) -> bool {
        self.submitted.is_some()
    }

    pub(super) fn new(source: Origin) -> Self {
        Self {
            source,
            filter: String::new(),
            target: String::new(),
            full: false,
            preview: None,
            request: String::new(),
            submitted: None,
            error: String::new(),
        }
    }

    fn choose(&mut self, ui: &mut egui::Ui, state: &crate::state::State, tx: &Tx) {
        let lib = &state.libraries;
        let source = match &self.source {
            Origin::Native(k) => lib.index.entries.get(k),
            Origin::Chat(_) => None,
        };
        let project = match source {
            Some(row) => lib.linked_project(row).map(|p| p.path.as_path()),
            None => state.thread.project.as_deref(),
        };
        let folder = source.and_then(Session::folder_key);
        let same = |s: &Session| {
            (folder.is_some() && s.folder_key() == folder)
                || project.is_some_and(|p| lib.linked_project(s).is_some_and(|l| l.path == p))
        };
        ui.weak("Choose an existing local session. Enable Connected send for its app under Local libraries first.");
        ui.add(
            egui::TextEdit::singleline(&mut self.filter)
                .hint_text("Find an app, project or chat")
                .desired_width(f32::INFINITY),
        );
        let q = self.filter.trim().to_lowercase();
        let mut rows = lib
            .index
            .entries
            .values()
            .filter(|s| {
                !s.unavailable
                    && !s.archived
                    && lib.connected_send.contains(&s.kind)
                    && source.is_none_or(|v| v.key != s.key)
                    && (q.is_empty()
                        || [&s.title, &s.folder, &s.project, label(&s.kind)]
                            .iter()
                            .any(|a| a.to_lowercase().contains(&q)))
            })
            .map(|s| (!same(s), s))
            .collect::<Vec<_>>();
        rows.sort_by_key(|(other, row)| (*other, std::cmp::Reverse(row.updated)));
        if rows.is_empty() {
            ui.weak("No eligible conversations found.");
            return;
        }
        let mut last = None;
        egui::ScrollArea::vertical()
            .id_salt("handoff-pick")
            .show(ui, |ui| {
                for (other, row) in rows {
                    if last != Some(other) {
                        ui.separator();
                        ui.strong(if other {
                            "Other conversations"
                        } else {
                            "Same project"
                        });
                        last = Some(other);
                    }
                    ui.push_id(&row.key, |ui| {
                        let title =
                            format!("{} · {} · {}", label(&row.kind), row.project, row.title);
                        if ui
                            .add_sized(
                                [ui.available_width(), 30.],
                                egui::Button::new(title).truncate(),
                            )
                            .on_hover_text(format!(
                                "{}\n{}\n{}",
                                row.title,
                                row.folder,
                                when(row.updated)
                            ))
                            .clicked()
                        {
                            self.target = row.key.clone();
                            self.error.clear();
                            issue(tx, Action::Inspect(Some(row.key.clone())));
                        }
                    });
                }
            });
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui, view: &View, tx: &Tx) -> Option<String> {
        let state = &view.state;
        let lib = &state.libraries;
        if let Some(count) = self.submitted {
            if count != lib.completed {
                self.submitted = None;
                if let Some((key, ok, note)) = &lib.feedback
                    && key == &self.target
                {
                    if *ok {
                        return Some(key.clone());
                    }
                    self.error = note.clone();
                }
                self.preview = None;
                self.target.clear();
            } else if lib.error.is_some() && lib.sending.is_none() {
                self.submitted = None;
                self.preview = None;
            } else {
                ui.spinner();
                ui.label("Waiting for the destination to save its reply…");
                return None;
            }
        }
        ui.heading("Hand off a conversation");
        let origin = match &self.source {
            Origin::Native(key) => lib
                .session(key)
                .map(|s| format!("{} · {}", label(&s.kind), s.title)),
            Origin::Chat(id) if state.chat_id == *id => {
                Some(format!("Spindle · {}", state.thread.label(&state.history)))
            }
            _ => None,
        };
        let mut cancel = false;
        ui.horizontal_wrapped(|ui| {
            cancel = ui.button("Cancel").clicked();
            if !self.target.is_empty() && ui.button("Change destination").clicked() {
                self.target.clear();
                self.preview = None;
                self.error.clear();
                issue(tx, Action::Inspect(None));
            }
        });
        if cancel {
            issue(tx, Action::Inspect(None));
            return Some(match &self.source {
                Origin::Native(k) => k.clone(),
                Origin::Chat(_) => String::new(),
            });
        }
        let Some(origin) = origin else {
            ui.weak("The source conversation is no longer open.");
            return None;
        };
        ui.label(format!("From {origin}"));
        if !self.error.is_empty() {
            ui.colored_label(ui.visuals().warn_fg_color, &self.error);
        }
        if self.target.is_empty() {
            self.choose(ui, state, tx);
            return None;
        }
        let Some(row) = lib.index.entries.get(&self.target) else {
            ui.weak("Destination unavailable.");
            return None;
        };
        let name = label(&row.kind);
        ui.strong(format!("To {name} · {}", row.title));
        ui.weak(&row.folder);
        if !lib.permits_send(&row.key) {
            if lib.scanning {
                ui.spinner();
            } else {
                ui.weak("Waiting for the destination history. Check Connected send or choose another session.");
            }
            return None;
        }
        egui::ScrollArea::vertical()
            .id_salt("handoff-form")
            .show(ui, |ui| {
                self.compose(ui, state, tx, name);
            });
        None
    }

    fn compose(&mut self, ui: &mut egui::Ui, state: &crate::state::State, tx: &Tx, name: &str) {
        let lib = &state.libraries;
        ui.weak("Check the text for private information. A saved summary can include tool details. The destination uses its own account and tool permissions and may sync its messages.");
        if ui
            .checkbox(
                &mut self.full,
                "Include earlier messages instead of using the last handoff or summary",
            )
            .changed()
        {
            self.preview = None;
            self.error.clear();
        }
        if (self.preview.is_none() && self.error.is_empty())
            || ui.small_button("Refresh preview").clicked()
        {
            match prepare(state, self.source.clone(), &self.target, self.full) {
                Ok((p, _)) => {
                    self.preview = Some(p);
                    self.error.clear();
                }
                Err(e) => {
                    self.error = e.to_string();
                    self.preview = None;
                }
            }
        }
        let Some(p) = self.preview.as_ref() else {
            return;
        };
        ui.strong(&p.coverage);
        if p.context.is_empty() {
            ui.weak("No new messages since the last verified handoff.");
            return;
        }
        ui.label("What should the next model do?");
        ui.add(
            egui::TextEdit::multiline(&mut self.request)
                .desired_rows(3)
                .desired_width(f32::INFINITY)
                .hint_text("Continue with…"),
        );
        let payload = p.payload(&self.request);
        let shown = payload.as_deref().unwrap_or(&p.context);
        ui.weak(format!("Outgoing text · {} bytes", shown.len()));
        egui::ScrollArea::vertical()
            .id_salt("handoff-preview")
            .max_height(250.)
            .show(ui, |ui| {
                ui.add(egui::Label::new(shown).wrap().selectable(true));
            });
        if let Err(e) = &payload
            && !self.request.trim().is_empty()
        {
            ui.weak(e.to_string());
        }
        if ui
            .add_enabled(
                payload.is_ok() && lib.sending.is_none(),
                egui::Button::new(format!("Send handoff via {name}")),
            )
            .clicked()
        {
            self.submitted = Some(lib.completed);
            issue(tx, Action::Handoff(p.clone(), self.request.clone()));
        }
    }
}
