use super::*;
use crate::engine::supervision::{self as guard, Access, Files, Lab, Owner, Preset, Scope, Watch};
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Panel {
    setup: bool,
    monitor: bool,
    popped: bool,
    task: String,
    model: String,
    chat: u64,
    preset: Preset,
    paths: String,
    #[cfg(windows)]
    editors: std::path::PathBuf,
    #[cfg(windows)]
    templates: std::path::PathBuf,
    kit: Option<guard::godot::Kit>,
    save: bool,
    error: String,
    target: usize,
    selected: Option<u64>,
    revoke: bool,
    starting: Option<u64>,
}
impl Panel {
    pub fn open(&mut self, s: &crate::state::State, draft: &str) {
        self.chat = s.chat_id;
        self.model = s.model.clone();
        self.task = draft.into();
        self.preset = guard::profile(s, &s.model).preset.unwrap_or_default();
        self.save = false;
        self.paths.clear();
        self.kit = None;
        #[cfg(windows)]
        if self.templates.as_os_str().is_empty()
            && let Some(dir) = std::env::var_os("APPDATA")
        {
            self.templates = std::path::PathBuf::from(dir).join("Godot/export_templates");
        }
        self.error.clear();
        self.target = 0;
        let mut hub = s.monitor.0.lock().unwrap();
        self.selected = hub
            .labs
            .iter()
            .rev()
            .find(|(_, l)| l.chat == s.chat_id)
            .map(|(id, _)| *id);
        if let Some(id) = self.selected {
            hub.selected = Some(id);
        }
        self.monitor = self.selected.is_some();
        self.setup = !self.monitor;
    }
}

pub(super) fn access_controls(ui: &mut egui::Ui, state: &crate::state::State, model: &str) -> bool {
    let mut p = guard::profile(state, model);
    let before = p.clone();
    ui.label(Text::new("Normal access").strong());
    egui::ComboBox::from_id_salt(("normal-access", model))
        .selected_text(p.normal.label())
        .show_ui(ui, |ui| {
            for entry in Access::ALL {
                ui.selectable_value(&mut p.normal, entry, entry.label());
            }
        });
    ui.weak(match p.normal{
        Access::Configured=>"Use the trust level and existing approval settings.",
        Access::Chat=>"Only the current message and its explicit attachments. All tools blocked.",
        Access::Draft=>"Include attached text. Propose edits in chat. No tools or live writes.",
        Access::Guided=>"Use a private text copy and isolated Python checks. Review the staged result in Activity.",
    });
    ui.checkbox(&mut p.locked, "Lock to normal access")
        .on_hover_text("Disable supervised exceptions for this model.");
    if p.preset.is_some() && ui.small_button("Forget saved supervision preset").clicked() {
        p.preset = None;
    }
    if p != before {
        let mut h = state.monitor.0.lock().unwrap();
        if h.owner.is_none() {
            h.owner = Some(Owner::Profile(model.to_owned(), p));
            return true;
        }
    }
    false
}

fn load_files(p: &Panel, project: Option<&std::path::Path>) -> anyhow::Result<Files> {
    use anyhow::{Context, ensure};
    use std::io::Read;
    let mut files = Files::new();
    if p.target == 0 {
        return Ok(files);
    }
    let root = project.map(|d| d.canonicalize()).transpose()?;
    for line in p.paths.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let input = std::path::Path::new(line);
        let file = if input.is_absolute() {
            input.to_path_buf()
        } else {
            root.as_ref()
                .context("Select a project or enter an absolute path")?
                .join(input)
        };
        ensure!(
            file.symlink_metadata()?.is_file(),
            "Select regular text files only"
        );
        let file = file.canonicalize()?;
        let name = if p.target == 1 {
            file.strip_prefix(root.as_ref().context("No project selected")?)
                .context("Choose files inside this project")?
                .to_path_buf()
        } else {
            std::path::PathBuf::from(file.file_name().context("Missing name")?)
        };
        let key = name.to_string_lossy().replace('\\', "/");
        let lower = key.to_lowercase();
        ensure!(
            !crate::policy::protected(&file)
                && ![
                    ".pem",
                    ".key",
                    ".kdbx",
                    ".pfx",
                    ".env",
                    "credentials",
                    "id_rsa",
                    "id_ed25519"
                ]
                .iter()
                .any(|s| lower.contains(s)),
            "Protected file omitted. Remove it from the selection."
        );
        let mut body = String::new();
        std::fs::File::open(&file)?
            .take(524289)
            .read_to_string(&mut body)?;
        ensure!(files.insert(key, body).is_none(), "Duplicate file name");
        guard::validate_files(&files)?;
    }
    ensure!(
        !files.is_empty(),
        "Select at least one file or start with an empty lab."
    );
    Ok(files)
}
fn mode(ui: &mut egui::Ui, watch: &mut Watch) {
    ui.horizontal_wrapped(|ui| {
        for w in [Watch::Live, Watch::Changes, Watch::Step] {
            ui.selectable_value(watch, w, w.label());
        }
    });
}
fn setup(ui: &mut egui::Ui, p: &mut Panel, state: &crate::state::State) -> bool {
    let mut post = false;
    ui.label(Text::new(format!("{} · This device", p.model)).strong());
    let prefs = guard::profile(state, &p.model);
    if ui.small_button("View activity").clicked() {
        p.monitor = true;
        p.setup = false;
    }
    ui.collapsing(format!("Normal access · {}", prefs.normal.label()), |ui| {
        post = access_controls(ui, state, &p.model)
    });
    if prefs.locked {
        ui.label("Supervised exceptions are locked in model settings.");
        return post;
    }
    if state.chat_id != p.chat || state.model != p.model {
        ui.label("Conversation or model changed. Reopen Trust to start.");
        return post;
    }
    if cfg!(target_os = "android") {
        ui.weak("Start a supervised task from a desktop.");
        return post;
    }
    ui.separator();
    ui.label("Task");
    ui.add(
        egui::TextEdit::multiline(&mut p.task)
            .desired_width(f32::INFINITY)
            .desired_rows(3)
            .hint_text("Describe this task…"),
    );
    ui.label("Where can it work?");
    ui.horizontal_wrapped(|ui| {
        ui.selectable_value(&mut p.target, 0, "Empty lab");
        if state.thread.project.is_some() {
            ui.selectable_value(&mut p.target, 1, "Project snapshot");
        }
        ui.selectable_value(&mut p.target, 2, "Selected files");
    });
    if p.target != 0 {
        #[cfg(windows)]
        if ui.button("Choose text files…").clicked() {
            let mut dialog = rfd::FileDialog::new();
            if let Some(d) = &state.thread.project {
                dialog = dialog.set_directory(d);
            }
            if let Some(files) = dialog.pick_files() {
                p.paths = files
                    .iter()
                    .map(|path| path.display().to_string())
                    .collect::<Vec<_>>()
                    .join("\n");
            }
        }
        ui.add(
            egui::TextEdit::multiline(&mut p.paths)
                .desired_width(f32::INFINITY)
                .desired_rows(2)
                .hint_text("One file path per line"),
        );
        ui.weak("Selected text may be sent to this model. Replies may sync. Exclude secrets.");
    }
    ui.label("What can it do?");
    ui.horizontal_wrapped(|ui| {
        for scope in [Scope::Read, Scope::Edit, Scope::Checks, Scope::Godot] {
            if scope == Scope::Godot && !cfg!(windows) {
                continue;
            }
            ui.selectable_value(&mut p.preset.scope, scope, scope.label());
        }
    });
    let needs_tools = matches!(p.preset.scope, Scope::Checks | Scope::Godot);
    let unavailable = needs_tools && !crate::execution::ready(state);
    if unavailable {
        ui.colored_label(
            egui::Color32::LIGHT_RED,
            crate::execution::unavailable(state),
        );
    }
    if p.preset.scope == Scope::Checks {
        ui.weak("Only Python unittest discovery runs, in an isolated copy.");
    }
    #[cfg(windows)]
    if p.preset.scope == Scope::Godot {
        ui.weak("Uses selected text only. Imports, repairs, runs the scene and SceneTree scripts in tests/, then exports and smoke-tests a standalone Windows build. All commands run in isolation. The build stays on this PC.");
        if let Some(root) = &state.thread.project
            && ui.button("Select Godot project files").clicked()
        {
            match guard::godot::sources(root) {
                Ok(paths) => {
                    p.paths = paths;
                    p.target = 1;
                    p.error.clear();
                }
                Err(e) => p.error = e.to_string(),
            }
        }
        ui.horizontal_wrapped(|ui| {
            for (label, path) in [
                ("Editor folder…", &mut p.editors),
                ("Export templates…", &mut p.templates),
            ] {
                if ui.button(label).clicked()
                    && let Some(dir) = rfd::FileDialog::new().pick_folder()
                {
                    *path = dir;
                    p.kit = None;
                }
                ui.weak(path.display().to_string());
            }
        });
        if ui.button("Find matching Godot tools").clicked() {
            match guard::godot::discover(&p.editors, &p.templates) {
                Ok(kit) => {
                    p.kit = Some(kit);
                    p.error.clear();
                }
                Err(e) => {
                    p.kit = None;
                    p.error = e.to_string();
                }
            }
        }
        if let Some(kit) = &p.kit {
            ui.label(format!(
                "Approve for this session\n{}\n{}",
                kit.editor.display(),
                kit.template.display()
            ));
        }
    }
    ui.horizontal_wrapped(|ui| {
        ui.label("End after");
        for mins in [15, 30, 60] {
            ui.selectable_value(&mut p.preset.minutes, mins, format!("{mins} min"));
        }
        ui.weak("or task completion");
    });
    mode(ui, &mut p.preset.watch);
    ui.checkbox(&mut p.save, "Remember these options for this model");
    ui.weak("Private copy only. No host commands, connected accounts, desktop input or automatic merge. Closing the monitor pauses access.");
    if !p.error.is_empty() {
        ui.colored_label(egui::Color32::LIGHT_RED, &p.error);
    }
    if ui
        .add_enabled(
            !unavailable
                && !post
                && !p.task.trim().is_empty()
                && (p.preset.scope != Scope::Godot || p.kit.is_some() && p.target == 1),
            egui::Button::new("Start supervised session"),
        )
        .clicked()
    {
        match load_files(p, state.thread.project.as_deref()) {
            Err(e) => p.error = format!("{e:#}"),
            Ok(files) => {
                let mut h = state.monitor.0.lock().unwrap();
                if h.owner.is_none() {
                    h.owner = Some(Owner::Begin {
                        godot: p.kit.clone(),
                        chat: p.chat,
                        model: p.model.clone(),
                        prompt: p.task.clone(),
                        files,
                        preset: p.preset,
                        save: p.save,
                    });
                    p.setup = false;
                    p.monitor = true;
                    p.selected = None;
                    p.starting = Some(state.serial);
                    post = true;
                }
            }
        }
    }
    post
}

fn remaining(lab: &Lab) -> String {
    let secs = lab
        .until
        .saturating_duration_since(Instant::now())
        .as_secs();
    format!("{}m {:02}s", secs / 60, secs % 60)
}
fn controls(ui: &mut egui::Ui, lab: &mut Lab) {
    if lab.ended {
        return;
    }
    if lab.paused {
        if ui
            .add_enabled(lab.running.is_none(), egui::Button::new("Resume"))
            .clicked()
        {
            lab.resume();
        }
    } else if ui.button("Pause").clicked() {
        lab.pause("Paused by you");
    }
    if ui.button("End access").clicked() {
        lab.end("Access ended by you");
    }
}

fn display(ui: &mut egui::Ui, text: &str) {
    let safe = text
        .lines()
        .map(|line| {
            let s = line.to_lowercase();
            if [
                "authorization",
                "bearer ",
                "password",
                "api_key",
                "api-key",
                "token=",
                "secret",
                "private key",
                "sk-",
            ]
            .iter()
            .any(|key| s.contains(key))
            {
                "[sensitive line hidden]"
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    ui.add(
        egui::Label::new(Text::new(safe).monospace().size(12.))
            .wrap()
            .selectable(true),
    );
}
fn activity(ui: &mut egui::Ui, p: &mut Panel, state: &crate::state::State) {
    let mut h = state.monitor.0.lock().unwrap();
    let id = p.selected.or(h.selected);
    if let Some(l) = id.and_then(|k| h.labs.get_mut(&k)) {
        let visible = ui.ctx().input(|i| {
            i.viewport().minimized != Some(true)
                && i.viewport().inner_rect.is_none_or(|r| r.is_positive())
        });
        if visible && l.pulse.elapsed() < Duration::from_secs(3) {
            l.pulse = Instant::now();
        }
        if !visible && l.supervised {
            l.pause("Monitor minimized");
        }
        ui.horizontal_wrapped(|ui| {
            ui.strong(&l.model);
            ui.label(l.preset.scope.label());
            if !l.ended {
                ui.label(remaining(l));
            }
            controls(ui, l);
        });
        ui.horizontal_wrapped(|ui| {
            let color = if l.paused {
                ui.visuals().warn_fg_color
            } else if l.ended {
                ui.visuals().weak_text_color()
            } else {
                ui.visuals().hyperlink_color
            };
            ui.colored_label(color, &l.status);
            ui.weak(format!("This device · {} files", l.files.len()));
        });
        ui.collapsing("Workflow", |ui| {
            ui.label(l.plan());
        });
        if let Some(flow) = &l.workflow {
            if let Some(path) = &flow.build {
                ui.strong("Windows build · review before running outside isolation");
                ui.label(path.display().to_string());
                if ui.button("Copy build path").clicked() {
                    ui.ctx().copy_text(path.display().to_string());
                }
            }
        }
        ui.collapsing("Task and boundaries",|ui|{
            display(ui,&l.prompt);
            ui.weak("Private text copy. No host commands, desktop control, accounts or automatic merge.");
        });
        if !l.ended {
            let before = l.preset.watch;
            mode(ui, &mut l.preset.watch);
            if l.preset.watch != before {
                l.released = None;
            }
        }
        if let Some(next) = &l.next {
            ui.separator();
            ui.strong("Next action");
            if l.needs_review() && !l.paused && ui.button("Run this action").clicked() {
                l.released = Some(next.ticket);
            }
            if l.needs_review() && !l.paused && ui.button("Decline and end").clicked() {
                l.end("Action declined by you");
                return;
            }
            let next = l.next.as_ref().unwrap();
            egui::ScrollArea::vertical()
                .id_salt("next-action")
                .max_height(145.)
                .show(ui, |ui| display(ui, &next.detail));
        }
        if let Some(running) = &l.running {
            ui.strong(if l.ended || l.paused {
                "Stopping · awaiting confirmation"
            } else {
                "Running"
            });
            display(ui, running);
        }
        let changed = l
            .files
            .iter()
            .filter(|(name, text)| l.original.get(*name) != Some(text))
            .count();
        if changed > 0 {
            ui.collapsing(format!("{changed} staged files · Review"), |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("files")
                    .max_height(212.)
                    .show(ui, |ui| {
                        for (name, text) in &l.files {
                            if l.original.get(name) == Some(text) {
                                continue;
                            }
                            ui.collapsing(name, |ui| {
                                if let Some(old) = l.original.get(name) {
                                    ui.weak("Changes");
                                    display(ui, &crate::diff::unified(old, text, 3));
                                } else {
                                    ui.weak("New file");
                                    display(ui, text);
                                }
                                if ui.button("Copy staged text").clicked() {
                                    ui.ctx().copy_text(text.clone());
                                }
                            });
                        }
                    });
            });
        }
        ui.separator();
        ui.strong(format!(
            "Activity · {} failed · {} blocked",
            l.failures, l.blocked
        ));
        egui::ScrollArea::vertical()
            .id_salt("lab-log")
            .show(ui, |ui| {
                for (at, kind, detail) in l.events.iter().rev() {
                    let time = chrono::DateTime::from_timestamp(*at, 0)
                        .map(|d| {
                            d.with_timezone(&chrono::Local)
                                .format("%H:%M:%S")
                                .to_string()
                        })
                        .unwrap_or_default();
                    ui.horizontal(|ui| {
                        ui.weak(time);
                        if matches!(kind.as_str(), "Blocked" | "Failed") {
                            ui.colored_label(ui.visuals().error_fg_color, kind);
                        } else {
                            ui.strong(kind);
                        }
                    });
                    display(ui, detail);
                    ui.separator();
                }
            });
    } else {
        ui.strong("Conversation activity");
        let count = state
            .task_choices
            .iter()
            .filter(|c| c.chat == p.chat && c.allow)
            .count();
        if count > 0
            && p.chat == state.chat_id
            && ui
                .button(format!("Revoke task permissions ({count})"))
                .clicked()
        {
            p.revoke = true;
        }
        egui::ScrollArea::vertical().show(ui, |ui| {
            for req in state.requests.iter().filter(|a| a.chat == p.chat) {
                ui.strong(if req.approved {
                    "Next"
                } else {
                    "Needs approval"
                });
                display(ui, &req.preview);
            }
            for action in state
                .actions
                .iter()
                .rev()
                .filter(|a| a.chat == p.chat)
                .take(80)
            {
                ui.strong(format!(
                    "{} · {}",
                    if action.outcome.is_empty() {
                        "Started"
                    } else if action.ok {
                        "Finished"
                    } else {
                        "Failed"
                    },
                    action.summary
                ));
                display(ui, &action.outcome);
            }
        });
    }
}
impl Desktop {
    pub(super) fn supervision(&mut self, ctx: &egui::Context) {
        let state = &self.view.state;
        let p = &mut self.supervisor;
        let mut send = false;
        let active = {
            let mut h = state.monitor.0.lock().unwrap();
            if let Some(previous) = p.starting
                && let Some((&id, _)) = h.labs.iter().rev().find(|(id, l)| {
                    **id > previous && l.supervised && l.chat == p.chat && l.prompt == p.task
                })
            {
                p.selected = Some(id);
                if state.chat_id == p.chat && self.draft == p.task {
                    self.draft.clear();
                }
                p.starting = None;
            }
            if let Some((&id, l)) = h
                .labs
                .iter_mut()
                .find(|(_, l)| l.supervised && (!l.ended || l.running.is_some()))
            {
                p.selected = Some(id);
                egui::TopBottomPanel::top("supervised-task").show(ctx, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Activity").clicked() {
                            p.monitor = true;
                        }
                        ui.label(format!(
                            "{} · {} · {}",
                            l.model,
                            l.preset.scope.label(),
                            remaining(l)
                        ));
                        ui.weak(&l.status);
                        controls(ui, l);
                    });
                });
                true
            } else {
                false
            }
        };
        if p.setup {
            let mut open = true;
            egui::Window::new("Supervise this task")
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .default_width(460.)
                .vscroll(true)
                .show(ctx, |ui| send = setup(ui, p, state));
            p.setup &= open;
        }
        if active || p.monitor {
            ctx.request_repaint_after(Duration::from_millis(300));
        }
        if p.monitor {
            let mut open = true;
            if p.popped && !ctx.embed_viewports() {
                ctx.show_viewport_immediate(
                    egui::ViewportId::from_hash_of("spindle-supervision"),
                    egui::ViewportBuilder::default()
                        .with_title("Spindle · Activity")
                        .with_inner_size([510., 575.])
                        .with_min_inner_size([320., 300.]),
                    |child, _| {
                        if child.input(|i| i.viewport().close_requested()) {
                            open = false;
                            return;
                        }
                        child.request_repaint_after(Duration::from_millis(300));
                        egui::CentralPanel::default().show(child, |ui| {
                            if ui.small_button("Dock in Spindle").clicked() {
                                p.popped = false;
                            }
                            activity(ui, p, state);
                        });
                    },
                );
            } else {
                egui::Window::new("Activity monitor")
                    .open(&mut open)
                    .default_width(475.)
                    .default_height(485.)
                    .collapsible(false)
                    .show(ctx, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            if !ctx.embed_viewports() && ui.small_button("Pop out").clicked() {
                                p.popped = true;
                            }
                            if !active && ui.small_button("Supervise this task").clicked() {
                                p.open(state, &self.draft);
                                p.setup = true;
                                p.monitor = false;
                            }
                            if !active && ui.small_button("Conversation activity").clicked() {
                                p.selected = None;
                                state.monitor.0.lock().unwrap().selected = None;
                            }
                        });
                        activity(ui, p, state);
                    });
            }
            if !open {
                p.monitor = false;
                p.popped = false;
                for lab in state
                    .monitor
                    .0
                    .lock()
                    .unwrap()
                    .labs
                    .values_mut()
                    .filter(|l| l.supervised)
                {
                    lab.pause("Monitor closed");
                }
            }
        }
        if send {
            self.send("/supervision");
        }
        if std::mem::take(&mut self.supervisor.revoke) {
            self.send("/revoke-task");
        }
    }
}

#[cfg(test)]
#[test]
fn supervision_popout_close_pauses_access() -> anyhow::Result<()> {
    use std::{cell::Cell, rc::Rc};
    let dir = tempfile::tempdir()?;
    let (ctx, mut app) = super::transcript_tests::fixture(dir.path(), 0);
    let s = &app.view.state;
    let lab = Lab::new(
        s,
        s.chat_id,
        &s.model,
        "Check".into(),
        Files::new(),
        Preset::default(),
        true,
    );
    let hub = s.monitor.clone();
    hub.0.lock().unwrap().labs.insert(1, lab);
    app.supervisor.monitor = true;
    app.supervisor.popped = true;
    ctx.set_embed_viewports(false);
    let close = Rc::new(Cell::new(false));
    let flag = close.clone();
    let painted = Rc::new(Cell::new(false));
    let marker = painted.clone();
    egui::Context::set_immediate_viewport_renderer(move |_, mut vp| {
        let child = egui::Context::default();
        let mut input = egui::RawInput::default();
        if flag.get() {
            input
                .viewports
                .entry(egui::ViewportId::ROOT)
                .or_default()
                .events
                .push(egui::ViewportEvent::Close);
        }
        let _ = child.run(input, |c| (vp.viewport_ui_cb)(c));
        marker.set(true);
    });
    let _ = ctx.run(Default::default(), |c| app.supervision(c));
    assert!(painted.get() && !hub.0.lock().unwrap().labs[&1].paused);
    close.set(true);
    let _ = ctx.run(Default::default(), |c| app.supervision(c));
    assert!(!app.supervisor.monitor && hub.0.lock().unwrap().labs[&1].paused);
    Ok(())
}
