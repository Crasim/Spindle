//! The image editor for chat attachments and saved images.

use super::*;
use crate::comfy::{EditorEdit, Extend, Source, Task};
use anyhow::Context as _;
use base64::Engine as _;

/// The longest side the painter works at; the mask is stretched to the image when it's used.
const PAINT_SIDE: u32 = 1024;

pub(super) struct Dialog {
    pub(super) chat: u64,
    task: Task,
    name: String,
    source: Source,
    prompt: String,
    workflow: Option<String>,
    extend: Extend,
    painter: Painter,
    pub(super) error: String,
}

struct Painter {
    width: usize,
    height: usize,
    picture: egui::TextureHandle,
    mask: Vec<u8>,
    marked: usize,
    overlay: Option<egui::TextureHandle>,
    dirty: bool,
    brush: f32,
    erase: bool,
    undo: Vec<Vec<u8>>,
    last: Option<egui::Pos2>,
}

impl Painter {
    fn open(ctx: &egui::Context, source: &Source) -> anyhow::Result<Self> {
        let image = image::load_from_memory_with_format(&source.bytes, source.format)?;
        let image = if image.width().max(image.height()) > PAINT_SIDE {
            image.resize(
                PAINT_SIDE,
                PAINT_SIDE,
                image::imageops::FilterType::Triangle,
            )
        } else {
            image
        };
        let rgba = image.to_rgba8();
        let (width, height) = (rgba.width() as usize, rgba.height() as usize);
        let picture = ctx.load_texture(
            "image-editor-source",
            egui::ColorImage::from_rgba_unmultiplied([width, height], rgba.as_raw()),
            egui::TextureOptions::LINEAR,
        );
        Ok(Self {
            width,
            height,
            picture,
            mask: vec![0; width * height],
            marked: 0,
            overlay: None,
            dirty: true,
            brush: (width.max(height) as f32 / 24.).clamp(8., 80.),
            erase: false,
            undo: vec![],
            last: None,
        })
    }

    fn stamp(&mut self, at: egui::Pos2) {
        let r = self.brush / 2.;
        let value = if self.erase { 0 } else { 255 };
        let (x0, x1) = (
            (at.x - r).floor().max(0.) as usize,
            ((at.x + r).ceil() as usize).min(self.width),
        );
        let (y0, y1) = (
            (at.y - r).floor().max(0.) as usize,
            ((at.y + r).ceil() as usize).min(self.height),
        );
        for y in y0..y1 {
            for x in x0..x1 {
                let (dx, dy) = (x as f32 + 0.5 - at.x, y as f32 + 0.5 - at.y);
                if dx * dx + dy * dy <= r * r {
                    let pixel = &mut self.mask[y * self.width + x];
                    if *pixel != value {
                        if self.erase {
                            self.marked -= 1;
                        } else {
                            self.marked += 1;
                        }
                        *pixel = value;
                        self.dirty = true;
                    }
                }
            }
        }
    }

    /// Paint along the drag, so a quick stroke has no gaps.
    fn stroke(&mut self, to: egui::Pos2) {
        let from = self.last.unwrap_or(to);
        let steps = ((to - from).length() / (self.brush / 4.).max(1.))
            .ceil()
            .max(1.) as usize;
        for i in 0..=steps {
            self.stamp(from.lerp(to, i as f32 / steps as f32));
        }
        self.last = Some(to);
    }

    fn painted(&self) -> bool {
        self.marked > 0
    }

    fn checkpoint(&mut self) {
        if self.undo.len() == 20 {
            self.undo.remove(0);
        }
        self.undo.push(self.mask.clone());
    }

    fn preview(&self, ui: &mut egui::Ui, size: (u32, u32), [left, top, right, bottom]: [u32; 4]) {
        let original = egui::vec2(size.0 as f32, size.1 as f32);
        let padding = egui::vec2((left + right) as f32, (top + bottom) as f32);
        let canvas = original + padding;
        let fit = (ui.available_width().max(1.) / canvas.x).min(340. / canvas.y);
        let (rect, _) = ui.allocate_exact_size(canvas * fit, egui::Sense::hover());
        ui.painter()
            .rect_filled(rect, 0., accent().gamma_multiply(0.25));
        let origin = rect.min + egui::vec2(left as f32, top as f32) * fit;
        let original = egui::Rect::from_min_size(origin, original * fit);
        ui.painter()
            .image(self.picture.id(), original, texture_rect(), Color::WHITE);
        if padding != egui::Vec2::ZERO {
            ui.painter().rect_stroke(
                original,
                0.,
                egui::Stroke::new(1_f32, accent()),
                egui::StrokeKind::Inside,
            );
        }
    }

    fn show_mask(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label("Brush");
            ui.add(egui::Slider::new(&mut self.brush, 4.0..=200.0).show_value(false));
            ui.toggle_value(&mut self.erase, "Erase");
            if ui
                .add_enabled(!self.undo.is_empty(), egui::Button::new("Undo"))
                .clicked()
                && let Some(previous) = self.undo.pop()
            {
                self.marked = previous.iter().filter(|&&pixel| pixel != 0).count();
                self.mask = previous;
                self.dirty = true;
            }
            if ui
                .add_enabled(self.painted(), egui::Button::new("Clear"))
                .clicked()
            {
                self.checkpoint();
                self.mask.fill(0);
                self.marked = 0;
                self.dirty = true;
            }
        });
        if self.dirty {
            let pixels: Vec<egui::Color32> = self
                .mask
                .iter()
                .map(|v| {
                    if *v > 0 {
                        egui::Color32::from_rgba_unmultiplied(255, 60, 60, 130)
                    } else {
                        egui::Color32::TRANSPARENT
                    }
                })
                .collect();
            let image = egui::ColorImage {
                size: [self.width, self.height],
                pixels,
            };
            match &mut self.overlay {
                Some(texture) => texture.set(image, egui::TextureOptions::NEAREST),
                None => {
                    self.overlay = Some(ui.ctx().load_texture(
                        "mask-overlay",
                        image,
                        egui::TextureOptions::NEAREST,
                    ))
                }
            }
            self.dirty = false;
        }
        let fit = (ui.available_width().clamp(1., 760.) / self.width as f32)
            .min(420. / self.height as f32)
            .min(1.5);
        let size = egui::vec2(self.width as f32, self.height as f32) * fit;
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
        ui.painter().image(
            self.picture.id(),
            rect,
            texture_rect(),
            egui::Color32::WHITE,
        );
        if let Some(overlay) = &self.overlay {
            ui.painter()
                .image(overlay.id(), rect, texture_rect(), egui::Color32::WHITE);
        }
        let to_image = |pos: egui::Pos2| ((rect.clamp(pos) - rect.min) / fit).to_pos2();
        if response.drag_started() || response.clicked() {
            self.checkpoint();
            self.last = None;
        }
        if (response.dragged() || response.drag_started() || response.clicked())
            && let Some(pos) = response.interact_pointer_pos()
        {
            self.stroke(to_image(pos));
            ui.ctx().request_repaint();
        }
        if response.drag_stopped() || response.clicked() {
            self.last = None;
        }
        if let Some(pos) = response.hover_pos() {
            ui.painter().circle_stroke(
                pos,
                self.brush / 2. * fit,
                egui::Stroke::new(1.5_f32, egui::Color32::WHITE),
            );
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        }
    }

    /// The mask as a white-on-black PNG.
    fn png(&self) -> anyhow::Result<Vec<u8>> {
        let image =
            image::GrayImage::from_raw(self.width as u32, self.height as u32, self.mask.clone())
                .context("Mask size")?;
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageLuma8(image).write_to(&mut out, image::ImageFormat::Png)?;
        Ok(out.into_inner())
    }
}

fn texture_rect() -> egui::Rect {
    egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.))
}

impl Dialog {
    pub fn new(
        ctx: &egui::Context,
        chat: u64,
        task: Task,
        name: String,
        source: Source,
    ) -> anyhow::Result<Self> {
        let painter = Painter::open(ctx, &source)?;
        Ok(Self {
            chat,
            task,
            name,
            source,
            painter,
            prompt: String::new(),
            workflow: None,
            extend: Extend {
                right: 256,
                ..Default::default()
            },
            error: String::new(),
        })
    }

    fn command(&self) -> anyhow::Result<String> {
        let encode = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
        let edit = EditorEdit {
            task: self.task,
            name: self.name.clone(),
            prompt: self.prompt.trim().to_owned(),
            workflow: self.workflow.clone(),
            extend: (self.task == Task::Outpaint).then(|| self.extend.clone()),
            mask: if self.task == Task::Inpaint {
                Some(encode(&self.painter.png()?))
            } else {
                None
            },
        };
        Ok(format!(
            "/send-images {}",
            serde_json::json!({
                "prompt": "",
                "images": [encode(&self.source.bytes)],
                "edit": edit,
            })
        ))
    }
}

/// The command for a task that needs nothing more than the file.
pub(super) fn quick_command(task: Task, name: &str) -> Option<String> {
    match task {
        Task::RemoveBackground => Some(format!("/image remove-background \"{name}\"")),
        Task::Upscale => Some(format!("/image upscale \"{name}\" --scale 2")),
        _ => None,
    }
}

impl Desktop {
    pub(super) fn open_attached_image_editor(&mut self, ctx: &egui::Context) {
        let [(name, bytes, _)] = self.image_drafts.as_slice() else {
            return;
        };
        self.open_image_editor(ctx, Task::Edit, name.clone(), Source::new(bytes.clone()));
        if !self.draft.trim_start().starts_with('/')
            && let Some(dialog) = &mut self.image_task
        {
            dialog.prompt.clone_from(&self.draft);
        }
    }

    pub(super) fn open_image_editor(
        &mut self,
        ctx: &egui::Context,
        task: Task,
        name: String,
        source: anyhow::Result<Source>,
    ) {
        if self.awaiting_submission() {
            return;
        }
        let chat = self.view.state.chat_id;
        match source.and_then(|source| Dialog::new(ctx, chat, task, name, source)) {
            Ok(dialog) => self.image_task = Some(dialog),
            Err(error) => self.notice = format!("Couldn't open the image editor: {error:#}"),
        }
    }

    pub(super) fn image_task_panel(&mut self, ui: &mut egui::Ui) {
        let chat = self.view.state.chat_id;
        let waiting = self.awaiting_submission();
        let busy = self.view.job.is_some() || self.view.searches.contains_key(&chat);
        let prefs = &self.view.state.preferences;
        let Some(dialog) = &mut self.image_task else {
            return;
        };
        if dialog.chat != chat {
            self.image_task = None;
            return;
        }
        let mut open = true;
        let mut send = false;
        detail_panel(ui, "Edit image", "Cancel", &mut open, |ui| {
            ui.add(egui::Label::new(Text::new(&dialog.name).strong()).truncate());
            ui.horizontal_wrapped(|ui| {
                for (label, task) in [
                    ("Edit", Task::Edit),
                    ("Inpaint", Task::Inpaint),
                    ("Outpaint", Task::Outpaint),
                ] {
                    if ui.selectable_value(&mut dialog.task, task, label).changed() {
                        dialog.workflow = None;
                        dialog.error.clear();
                    }
                }
            });
            let compatible =
                prefs.image_backend == crate::comfy::Backend::ComfyUi || dialog.task == Task::Edit;
            if !compatible {
                ui.weak("Inpaint and Outpaint require ComfyUI. Choose it in Image settings.");
            }
            let workflows = prefs
                .comfy_profiles
                .iter()
                .filter(|profile| profile.task() == dialog.task);
            if prefs.image_backend == crate::comfy::Backend::ComfyUi
                && workflows.clone().next().is_some()
            {
                ui.horizontal_wrapped(|ui| {
                    ui.label("Workflow");
                    let selected = dialog.workflow.as_deref().unwrap_or("Automatic");
                    egui::ComboBox::from_id_salt("image-editor-workflow")
                        .selected_text(selected)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut dialog.workflow, None, "Automatic");
                            for workflow in workflows {
                                ui.selectable_value(
                                    &mut dialog.workflow,
                                    Some(workflow.name.clone()),
                                    &workflow.name,
                                );
                            }
                        });
                });
            }
            let (width, height) = dialog.source.dimensions();
            match dialog.task {
                Task::Inpaint => {
                    ui.weak("Paint the entire area the change should occupy. Describe what to add and how it should fit the image.");
                    dialog.painter.show_mask(ui);
                }
                Task::Outpaint => {
                    ui.weak(
                        "Choose how far to extend each side. The shaded area shows the new canvas.",
                    );
                    ui.horizontal_wrapped(|ui| {
                        for (label, value) in [
                            ("Left", &mut dialog.extend.left),
                            ("Top", &mut dialog.extend.top),
                            ("Right", &mut dialog.extend.right),
                            ("Bottom", &mut dialog.extend.bottom),
                        ] {
                            ui.label(label);
                            ui.add(
                                egui::DragValue::new(value)
                                    .range(0..=2048)
                                    .speed(8.)
                                    .suffix(" px"),
                            );
                        }
                    });
                    let padding = dialog.extend.padding().unwrap_or_default();
                    let [left, top, right, bottom] = padding;
                    ui.weak(format!(
                        "{width} × {height} → {} × {}",
                        width + left + right,
                        height + top + bottom
                    ));
                    dialog.painter.preview(ui, (width, height), padding);
                }
                _ => dialog.painter.preview(ui, (width, height), [0; 4]),
            }
            ui.add_space(8.);
            let hint = match dialog.task {
                Task::Inpaint => "What goes in the painted area",
                Task::Outpaint => "What the wider scene shows",
                _ => "What to change",
            };
            let id = ui.make_persistent_id(("image-editor-prompt", chat));
            #[cfg(target_os = "android")]
            self.android_ime.edit(ui, id, id, &mut dialog.prompt, hint, 2);
            #[cfg(not(target_os = "android"))]
            ui.add(
                egui::TextEdit::multiline(&mut dialog.prompt)
                    .id(id)
                    .hint_text(hint)
                    .desired_rows(2)
                    .desired_width(f32::INFINITY),
            );
            if !dialog.error.is_empty() {
                ui.colored_label(egui::Color32::LIGHT_RED, &dialog.error);
            }
            let ready = compatible
                && !waiting
                && !busy
                && !dialog.prompt.trim().is_empty()
                && match dialog.task {
                    Task::Inpaint => dialog.painter.painted(),
                    Task::Outpaint => dialog
                        .extend
                        .padding()
                        .is_ok_and(|sides| sides.iter().any(|n| *n > 0)),
                    _ => true,
                };
            send = ui
                .add_enabled(
                    ready,
                    egui::Button::new(match dialog.task {
                        Task::Inpaint => "Inpaint",
                        Task::Outpaint => "Outpaint",
                        _ => "Generate edit",
                    }),
                )
                .clicked();
        });
        if !open {
            self.image_task = None;
        } else if send {
            match dialog.command() {
                Ok(command) => self.submit_image_edit(command),
                Err(error) => dialog.error = format!("Couldn't prepare the edit: {error:#}"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_editor_serializes_the_painted_mask_and_canvas_extension() -> anyhow::Result<()> {
        let mut original = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(120, 80).write_to(&mut original, image::ImageFormat::Png)?;
        let source = Source::new(original.into_inner())?;
        let original = source.bytes.clone();
        let ctx = egui::Context::default();
        let mut dialog = Dialog::new(&ctx, 4, Task::Edit, "source.png".into(), source)?;
        dialog.prompt = "Add flowers".into();
        dialog.painter.checkpoint();
        dialog.painter.stroke(egui::pos2(20., 20.));
        dialog.painter.stroke(egui::pos2(50., 20.));

        for task in [Task::Edit, Task::Inpaint, Task::Outpaint] {
            dialog.task = task;
            dialog.extend = Extend {
                left: 17,
                bottom: 64,
                ..Default::default()
            };
            let command = dialog.command()?;
            let envelope: serde_json::Value =
                serde_json::from_str(command.strip_prefix("/send-images ").unwrap())?;
            let source = Source::from_base64(envelope["images"][0].as_str().unwrap())?;
            assert_eq!(source.bytes, original);
            let edit: EditorEdit = serde_json::from_value(envelope["edit"].clone())?;
            assert_eq!(edit.task, task);
            assert_eq!(edit.prompt, "Add flowers");
            assert_eq!(edit.mask.is_some(), task == Task::Inpaint);
            assert_eq!(edit.extend.is_some(), task == Task::Outpaint);
            if let Some(mask) = edit.mask {
                let mask = Source::from_base64(&mask)?;
                let pixels = image::load_from_memory(&mask.bytes)?.to_luma8();
                assert_eq!(pixels.dimensions(), (120, 80));
                assert_eq!(pixels[(35, 20)].0, [255]);
                assert_eq!(pixels[(0, 0)].0, [0]);
            }
            if let Some(extend) = edit.extend {
                assert_eq!(extend.padding()?, [24, 0, 0, 64]);
            }
        }
        Ok(())
    }
}
