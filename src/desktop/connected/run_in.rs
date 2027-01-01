//! Pick an existing local session without dispatching the draft.
use super::*;
use crate::desktop::settings::ComposerMenu;

const APPS: [&str; 3] = ["codex", "claude-code", "opencode"];

#[derive(Clone, Default)]
struct Picker {
    app: Option<&'static str>,
    search: String,
}

impl Desktop {
    pub(in crate::desktop) fn run_in_picker(&mut self, ui: &mut egui::Ui) {
        let menu = ComposerMenu::RunIn;
        let width = ui.available_width();
        let button = if width >= 116. {
            let title = if width >= 365. {
                "Run in · Spindle"
            } else {
                "Run in"
            };
            ui.add(
                egui::Button::new(title)
                    .min_size(egui::vec2(0., 32.))
                    .corner_radius(9),
            )
        } else {
            small_control(ui, Icon::Terminal, "Run in", false)
        }
        .on_hover_text("Run in Spindle or open a local Codex, Claude Code or OpenCode session");
        let id = ui.make_persistent_id(("run-in", self.view.state.chat_id));
        if button.clicked() {
            ui.data_mut(|d| d.remove::<Picker>(id));
        }
        let mut chosen = None;
        menu.show(ui, &button, 360., |ui, height| {
            let mut picker = ui.data(|d| d.get_temp::<Picker>(id)).unwrap_or_default();
            ui.vertical(|ui| {
                // Switching from the short app list to session search can grow
                // the popup. Do not inherit the last frame's scroll viewport.
                ui.set_max_height(height);
                egui::ScrollArea::vertical()
                    .id_salt(("run-in-list", picker.app))
                    .max_height(height)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        chosen = picker.show(ui, self);
                    });
            });
            ui.data_mut(|d| d.insert_temp(id, picker));
        });
        if let Some(key) = chosen {
            ComposerMenu::dismiss(ui.ctx());
            self.open_run_in(&key);
        }
    }

    fn local_session_available(&self) -> bool {
        let state = &self.view.state;
        !self.view.remote_threads.contains_key(&state.chat_id)
            && state.chat_host(state.chat_id).is_none()
    }

    fn open_run_in(&mut self, key: &str) {
        let state = &self.view.state;
        let lib = &state.libraries;
        let Some(row) = lib.index.entries.get(key) else {
            return;
        };
        if !self.local_session_available()
            || !eligible(state, row, &row.kind)
            || lib.sending.is_some()
            || lib.branching
            || self.connected.pending.is_some()
            || self.awaiting_submission()
        {
            return;
        }
        // Keep the original draft intact. The native composer has its own
        // revision check and requires an explicit Send via <app> action.
        let chat = state.chat_id;
        if !self.draft.trim().is_empty()
            && !self.draft.trim_start().starts_with('/')
            && !self.helper_quotes.contains_key(&chat)
        {
            let draft = self.connected.drafts.entry(key.to_owned()).or_default();
            if draft.1.is_empty() {
                *draft = (row.revision.clone(), self.draft.clone());
            }
        }
        self.navigate_to(Page::Connected);
        self.connected.select(key.to_owned(), &self.tx);
        self.connected.copy = Some(chat);
        self.connected.compose = true;
    }
}

fn eligible(state: &crate::state::State, row: &Session, app: &str) -> bool {
    APPS.contains(&app)
        && row.kind == app
        && !row.archived
        && !row.unavailable
        && row.host.is_empty()
        && state.libraries.enabled.contains(app)
        && state.libraries.connected_send.contains(app)
        && !(app == "codex" && (state.development_only || state.household_reserve > 0))
}

impl Picker {
    fn show(&mut self, ui: &mut egui::Ui, desktop: &Desktop) -> Option<String> {
        let state = &desktop.view.state;
        let lib = &state.libraries;
        if !desktop.local_session_available() {
            ui.weak("Native sessions are local. Choose This computer in Run on first.");
            return None;
        }
        if lib.sending.is_some()
            || lib.branching
            || desktop.connected.pending.is_some()
            || desktop.awaiting_submission()
        {
            ui.weak("Wait for the current submission to finish.");
            return None;
        }
        let Some(app) = self.app else {
            if ui.selectable_label(true, "Spindle").clicked() {
                ComposerMenu::dismiss(ui.ctx());
            }
            for kind in APPS {
                if ui.selectable_label(false, label(kind)).clicked() {
                    self.app = Some(kind);
                }
            }
            ui.separator();
            ui.weak("Open a session on this computer. Review the draft there before sending.");
            return None;
        };
        let name = label(app);
        if ui
            .link(format!("← {name}"))
            .on_hover_text("Choose another app")
            .clicked()
        {
            *self = Self::default();
            return None;
        }
        if app == "codex" && (state.development_only || state.household_reserve > 0) {
            ui.weak("Your account protections block sending through Codex.");
            return None;
        }
        if !lib.enabled.contains(app) {
            ui.weak("Connect the read-only local library to find sessions. This leaves sharing and sending off.");
            if ui.button(format!("Connect {name}")).clicked() {
                issue(&desktop.tx, Action::Source(app.into(), true));
            }
            return None;
        }
        let mut enabled = lib.connected_send.contains(app);
        if ui
            .checkbox(
                &mut enabled,
                format!("Connected send for {name} · Experimental"),
            )
            .changed()
        {
            issue(&desktop.tx, Action::ConnectedSend(app.into(), enabled));
            return None;
        }
        if !enabled {
            ui.weak("Allow explicit replies through this app’s account and permissions on this computer. You can turn this off in Local libraries.");
            return None;
        }
        ui.weak("Only plain draft text carries over. Use Hand off for chat history.");
        if let Some(error) = lib.error.as_ref().or_else(|| lib.index.errors.get(app)) {
            ui.colored_label(ui.visuals().warn_fg_color, error);
        }
        ui.add(
            egui::TextEdit::singleline(&mut self.search)
                .desired_width(f32::INFINITY)
                .hint_text("Find a session or project"),
        );
        let filter = self.search.trim().to_lowercase();
        let mut rows: Vec<_> = lib
            .index
            .entries
            .values()
            .filter(|s| {
                eligible(state, s, app)
                    && (filter.is_empty()
                        || [&s.title, &s.project, &s.folder]
                            .iter()
                            .any(|s| s.to_lowercase().contains(&filter)))
            })
            .collect();
        rows.sort_by_cached_key(|row| {
            let original = lib
                .branches
                .get(&row.key)
                .is_some_and(|(id, _)| *id == state.chat_id)
                || state
                    .thread
                    .imported_from
                    .as_deref()
                    .and_then(|v| v.split_once(':'))
                    == Some((app, row.sid.as_str()));
            let linked = state.thread.project.as_ref().is_some_and(|path| {
                lib.linked_project(row)
                    .is_some_and(|link| link.path == *path)
            });
            (!original, !linked, std::cmp::Reverse(row.updated))
        });
        if rows.is_empty() {
            if lib.scanning {
                ui.spinner();
            } else {
                ui.weak("No matching local sessions.");
            }
        }
        for row in rows {
            let title = format!("{} · {}", row.title, row.project);
            if ui
                .push_id(&row.key, |ui| {
                    ui.add_sized(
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
                })
                .inner
            {
                return Some(row.key.clone());
            }
        }
        None
    }
}
