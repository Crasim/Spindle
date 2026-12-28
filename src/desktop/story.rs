use crate::story::{self, Action, Story, Workflow};
use anyhow::Result;
use eframe::egui;
use std::{
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};

struct Job {
    folder: PathBuf,
    result: mpsc::Receiver<Result<()>>,
}

#[derive(Default)]
pub(super) struct Studio {
    visible: bool,
    dir: PathBuf,
    current: Option<Story>,
    library: Vec<(String, String)>,
    new_title: String,
    workflow: Workflow,
    adding: bool,
    requested: String,
    jobs: Vec<Job>,
    photo: Option<(PathBuf, Result<egui::TextureHandle>)>,
    message: String,
    dirty: Option<Instant>,
}

impl Studio {
    pub(super) fn open(&mut self, root: &Path, chat: u64, scene: &str) {
        if !self.flush() {
            return;
        }
        self.reset();
        self.visible = true;
        self.dir = story::library(root, chat);
        self.requested = scene.trim().to_owned();
        match story::list(&self.dir) {
            Ok(list) => self.library = list,
            Err(e) => self.message = e.to_string(),
        }
        match story::selected(&self.dir) {
            Ok(Some(story)) => self.current = Some(story),
            Ok(None) => self.adding = true,
            Err(e) => {
                self.message = e.to_string();
                self.adding = true;
            }
        }
        if self.current.is_some() && !self.requested.is_empty() && !self.busy() {
            if let Some(s) = &mut self.current
                && s.pending.is_none()
                && s.draft.scene.is_empty()
            {
                s.draft.scene = std::mem::take(&mut self.requested);
                self.dirty = Some(Instant::now());
            }
        }
    }

    fn reset(&mut self) {
        let jobs = std::mem::take(&mut self.jobs);
        *self = Self::default();
        self.jobs = jobs;
    }

    fn busy(&self) -> bool {
        self.current
            .as_ref()
            .is_some_and(|s| self.jobs.iter().any(|j| j.folder == self.dir.join(&s.key)))
    }

    fn flush(&mut self) -> bool {
        if self.dirty.is_some()
            && let Some(s) = &mut self.current
        {
            if let Err(e) = s.save(&self.dir) {
                self.message = format!("Draft could not be saved. {e}");
                self.dirty = Some(Instant::now());
                return false;
            }
        }
        self.dirty = None;
        true
    }

    fn poll(&mut self) {
        self.jobs.retain(|job| {
            let result = match job.result.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => return true,
                Err(_) => Err(anyhow::anyhow!(
                    "Rendering stopped. Reopen this story to check the job."
                )),
            };
            if let Some(s) = &self.current
                && self.dir.join(&s.key) == job.folder
            {
                match Story::open(&self.dir, &s.key) {
                    Ok(saved) => {
                        self.current = Some(saved);
                        self.message = result.err().map_or(String::new(), |e| format!("{e:#}"));
                    }
                    Err(e) => self.message = e.to_string(),
                }
            }
            false
        });
    }

    fn start(&mut self, ctx: &egui::Context, server: &str) {
        if self.busy() || !self.flush() {
            return;
        }
        let Some(mut story) = self.current.clone() else {
            return;
        };
        self.message.clear();
        let ctx = ctx.clone();
        let dir = self.dir.clone();
        let server = server.to_owned();
        let folder = dir.join(&story.key);
        let resume = story.pending.is_some();
        let (tx, result) = mpsc::channel();
        std::thread::spawn(move || {
            let run = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(anyhow::Error::from)
                .and_then(|rt| rt.block_on(story.run(&dir, &server, resume)));
            let _ = tx.send(run);
            ctx.request_repaint();
        });
        self.jobs.push(Job { folder, result });
    }

    pub(super) fn show(&mut self, ctx: &egui::Context, root: &Path, chat: u64, server: &str) {
        self.poll();
        if !self.visible {
            return;
        }
        if self.dir != story::library(root, chat) {
            self.flush();
            self.reset();
            return;
        }
        let mut open = true;
        egui::Window::new("Story scenes")
            .open(&mut open)
            .default_width(480.)
            .vscroll(true)
            .show(ctx, |ui| {
                self.picker(ui, server);
                if !self.adding && self.current.is_some() {
                    self.editor(ui, server);
                }
                if !self.message.is_empty() {
                    ui.colored_label(ui.visuals().warn_fg_color, &self.message);
                } else if let Some(error) = self.current.as_ref().and_then(|s| s.failure.as_ref())
                    && !self.busy()
                {
                    ui.colored_label(ui.visuals().warn_fg_color, error);
                }
            });
        if !open {
            if self.flush() {
                self.reset();
            }
        } else if let Some(t) = self.dirty {
            if t.elapsed() >= Duration::from_millis(600) {
                self.flush();
            }
            ctx.request_repaint_after(Duration::from_millis(650));
        }
    }

    fn picker(&mut self, ui: &mut egui::Ui, server: &str) {
        ui.horizontal_wrapped(|ui| {
            let mut pick = None;
            let current = self.current.as_ref();
            egui::ComboBox::from_id_salt("story-picker")
                .selected_text(current.map_or("This conversation", |s| s.title.as_str()))
                .show_ui(ui, |ui| {
                    for (key, title) in &self.library {
                        if ui
                            .selectable_label(
                                current.is_some_and(|s| s.key == *key),
                                format!("{title} · {}", &key[key.len() - 5..]),
                            )
                            .clicked()
                        {
                            pick = Some(key.clone());
                        }
                    }
                });
            if let Some(key) = pick
                && self.flush()
            {
                match Story::open(&self.dir, &key).and_then(|s| {
                    s.select(&self.dir)?;
                    Ok(s)
                }) {
                    Ok(s) => {
                        self.current = Some(s);
                        self.adding = false;
                        self.message.clear();
                        self.photo = None;
                    }
                    Err(e) => self.message = e.to_string(),
                }
            }
            if !self.adding && ui.button("+ New story").clicked() && self.flush() {
                self.adding = true;
                self.message.clear();
            }
        });
        ui.separator();
        if !self.adding {
            return;
        }
        ui.label("Story title");
        ui.add(egui::TextEdit::singleline(&mut self.new_title).hint_text("The lantern keeper"));
        ui.horizontal_wrapped(|ui| {
            for w in [Workflow::Sdxl, Workflow::Flux3] {
                ui.selectable_value(&mut self.workflow, w, w.title());
            }
        });
        ui.weak("Each story keeps its own illustrations on this device and its references on the selected ComfyUI server.");
        ui.horizontal_wrapped(|ui| {
            if ui.button("Create story").clicked() {
                match Story::new(&self.dir, &self.new_title, server, self.workflow) {
                    Ok(mut s) => {
                        self.library.push((s.key.clone(), s.title.clone()));
                        s.draft.scene = std::mem::take(&mut self.requested);
                        self.dirty = Some(Instant::now());
                        self.current = Some(s);
                        self.adding = false;
                        self.new_title.clear();
                        self.message.clear();
                        self.photo = None;
                    }
                    Err(e) => self.message = e.to_string(),
                }
            }
            if self.current.is_some() && ui.button("Cancel").clicked() {
                self.adding = false;
            }
        });
    }

    fn editor(&mut self, ui: &mut egui::Ui, server: &str) {
        let busy = self.busy();
        let s = self.current.as_mut().unwrap();
        ui.weak(format!("{} · {}", s.workflow.title(), s.backend));
        let before = s.current;
        if !s.takes.is_empty() {
            egui::ScrollArea::horizontal().show(ui, |ui| {
                ui.horizontal(|ui| {
                    for t in &s.takes {
                        let resp =
                            ui.selectable_value(&mut s.current, t.n, format!("Take {}", t.n));
                        if s.current == t.n && self.photo.is_none() {
                            resp.scroll_to_me(None);
                        }
                        resp.on_hover_text(&t.prompt.scene);
                    }
                });
            });
        }
        if let Some(t) = s.takes.iter().find(|t| t.n == s.current) {
            let path = s.image_path(&self.dir, t.n);
            if self.photo.as_ref().is_none_or(|(prev, _)| *prev != path) {
                let pic = load(ui.ctx(), &path);
                self.photo = Some((path, pic));
            }
            match &self.photo.as_ref().unwrap().1 {
                Ok(tex) => {
                    let size = tex.size_vec2();
                    let scale = (ui.available_width() / size.x).min(360. / size.y).min(1.);
                    ui.vertical_centered(|ui| {
                        ui.image((tex.id(), size * scale));
                    });
                }
                Err(e) => {
                    ui.label(format!("Saved image unavailable. {e}"));
                }
            }
            ui.label(&t.prompt.scene);
            if t.prompt.parent != 0 {
                ui.weak(format!(
                    "From take {} · Opening {}",
                    t.prompt.parent, t.prompt.first
                ));
            }
        }
        if busy {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Checking ComfyUI and rendering…");
            });
            return;
        }
        if before != s.current {
            self.dirty = Some(Instant::now());
        }
        if let Some(p) = &s.pending {
            ui.label(format!("Awaiting saved scene · {}", p.scene));
            if ui.button("Check saved job").clicked() {
                self.start(ui.ctx(), server);
            }
            return;
        }
        let mut changed = false;
        if let Some(last) = s.takes.last() {
            ui.horizontal_wrapped(|ui| {
                changed |= ui
                    .selectable_value(
                        &mut s.draft.action,
                        Action::Continue,
                        format!("Continue from {}", last.n),
                    )
                    .changed();
                changed |= ui
                    .selectable_value(&mut s.draft.action, Action::Retry, "Retry latest")
                    .changed();
                if let Action::Branch(n) = s.draft.action
                    && n != s.current
                {
                    s.draft.action = Action::Branch(s.current);
                    changed = true;
                }
                changed |= ui
                    .selectable_value(
                        &mut s.draft.action,
                        Action::Branch(s.current),
                        format!("Branch from {}", s.current),
                    )
                    .changed();
            });
        }
        ui.label("Characters and art direction");
        changed |= ui
            .add(
                egui::TextEdit::multiline(&mut s.draft.notes)
                    .desired_rows(2)
                    .desired_width(f32::INFINITY)
                    .hint_text("Mara wears a red scarf. Teal and amber gouache."),
            )
            .changed();
        ui.label("Next scene");
        let hint = if s.draft.action == Action::Retry {
            "Leave blank to repeat the latest scene"
        } else {
            "What happens next? Describe a change of action or viewpoint."
        };
        changed |= ui
            .add(
                egui::TextEdit::multiline(&mut s.draft.scene)
                    .desired_width(f32::INFINITY)
                    .desired_rows(3)
                    .hint_text(hint),
            )
            .changed();
        if !self.requested.is_empty() && ui.button("Replace draft with /story prompt").clicked() {
            s.draft.scene = std::mem::take(&mut self.requested);
            changed = true;
        }
        if changed {
            self.dirty = Some(Instant::now());
        }
        ui.weak("Only these notes and the scene go into the illustration prompt.");
        let ready = s.draft.action == Action::Retry || !s.draft.scene.trim().is_empty();
        if ui
            .add_enabled(ready, egui::Button::new("Illustrate scene"))
            .clicked()
        {
            self.start(ui.ctx(), server);
        }
    }
}

impl Drop for Studio {
    fn drop(&mut self) {
        self.flush();
    }
}

fn load(ctx: &egui::Context, path: &Path) -> Result<egui::TextureHandle> {
    let image = story::decode(&std::fs::read(path)?)?
        .thumbnail(960, 960)
        .to_rgba8();
    let pixels = egui::ColorImage::from_rgba_unmultiplied(
        [image.width() as usize, image.height() as usize],
        image.as_raw(),
    );
    Ok(ctx.load_texture("story-take", pixels, egui::TextureOptions::LINEAR))
}
