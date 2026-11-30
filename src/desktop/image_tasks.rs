//! Image tasks from a file card: remove the background, upscale, edit with a description,
//! extend the canvas, or inpaint an area painted on the picture. Each sends the same /image
//! command a person can type, so the result lands in the chat like any other image.

use super::*;
use crate::comfy::Task;

/// The longest side the painter works at; the mask is stretched to the image when it's used.
const PAINT_SIDE: u32 = 1024;

pub(super) struct Dialog {
    task: Task,
    name: String,
    path: PathBuf,
    prompt: String,
    extend: [u32; 4],
    painter: Option<Painter>,
    error: String,
}

struct Painter {
    width: usize,
    height: usize,
    picture: egui::TextureHandle,
    mask: Vec<u8>,
    overlay: Option<egui::TextureHandle>,
    dirty: bool,
    brush: f32,
    erase: bool,
    undo: Vec<Vec<u8>>,
    last: Option<egui::Pos2>,
}

impl Painter {
    fn open(ctx: &egui::Context, path: &Path) -> anyhow::Result<Self> {
        anyhow::ensure!(std::fs::metadata(path)?.len() <= 32 << 20, "The image is too large to paint on");
        let image = image::open(path)?;
        let image = if image.width().max(image.height()) > PAINT_SIDE {
            image.resize(PAINT_SIDE, PAINT_SIDE, image::imageops::FilterType::Triangle)
        } else {
            image
        };
        let rgba = image.to_rgba8();
        let (width, height) = (rgba.width() as usize, rgba.height() as usize);
        let picture = ctx.load_texture(
            format!("mask-picture-{}", path.display()),
            egui::ColorImage::from_rgba_unmultiplied([width, height], rgba.as_raw()),
            egui::TextureOptions::LINEAR,
        );
        Ok(Self {
            width,
            height,
            picture,
            mask: vec![0; width * height],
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
        let (x0, x1) = ((at.x - r).floor().max(0.) as usize, ((at.x + r).ceil() as usize).min(self.width));
        let (y0, y1) = ((at.y - r).floor().max(0.) as usize, ((at.y + r).ceil() as usize).min(self.height));
        for y in y0..y1 {
            for x in x0..x1 {
                let (dx, dy) = (x as f32 + 0.5 - at.x, y as f32 + 0.5 - at.y);
                if dx * dx + dy * dy <= r * r {
                    self.mask[y * self.width + x] = value;
                }
            }
        }
        self.dirty = true;
    }

    /// Paint along the drag, so a quick stroke has no gaps.
    fn stroke(&mut self, to: egui::Pos2) {
        let from = self.last.unwrap_or(to);
        let steps = ((to - from).length() / (self.brush / 4.).max(1.)).ceil().max(1.) as usize;
        for i in 0..=steps {
            self.stamp(from.lerp(to, i as f32 / steps as f32));
        }
        self.last = Some(to);
    }

    fn painted(&self) -> bool {
        self.mask.iter().any(|v| *v > 0)
    }

    fn show(&mut self, ui: &mut egui::Ui) {
        if self.dirty {
            let pixels: Vec<egui::Color32> = self
                .mask
                .iter()
                .map(|v| if *v > 0 { egui::Color32::from_rgba_unmultiplied(255, 60, 60, 130) } else { egui::Color32::TRANSPARENT })
                .collect();
            let image = egui::ColorImage { size: [self.width, self.height], pixels };
            match &mut self.overlay {
                Some(texture) => texture.set(image, egui::TextureOptions::NEAREST),
                None => self.overlay = Some(ui.ctx().load_texture("mask-overlay", image, egui::TextureOptions::NEAREST)),
            }
            self.dirty = false;
        }
        let fit = (ui.available_width().min(760.) / self.width as f32).min(520. / self.height as f32).min(1.5);
        let size = egui::vec2(self.width as f32, self.height as f32) * fit;
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::drag());
        let uv = egui::Rect::from_min_max(egui::pos2(0., 0.), egui::pos2(1., 1.));
        ui.painter().image(self.picture.id(), rect, uv, egui::Color32::WHITE);
        if let Some(overlay) = &self.overlay {
            ui.painter().image(overlay.id(), rect, uv, egui::Color32::WHITE);
        }
        let to_image = |pos: egui::Pos2| ((pos - rect.min) / fit).to_pos2();
        if response.drag_started() {
            self.undo.push(self.mask.clone());
            if self.undo.len() > 20 {
                self.undo.remove(0);
            }
            self.last = None;
        }
        if (response.dragged() || response.drag_started()) && let Some(pos) = response.interact_pointer_pos() {
            self.stroke(to_image(pos));
        }
        if response.drag_stopped() {
            self.last = None;
        }
        if let Some(pos) = response.hover_pos() {
            ui.painter().circle_stroke(pos, self.brush / 2. * fit, egui::Stroke::new(1.5_f32, egui::Color32::WHITE));
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("Brush");
            ui.add(egui::Slider::new(&mut self.brush, 4.0..=200.0).show_value(false));
            ui.toggle_value(&mut self.erase, "Erase");
            if ui.add_enabled(!self.undo.is_empty(), egui::Button::new("Undo")).clicked()
                && let Some(previous) = self.undo.pop()
            {
                self.mask = previous;
                self.dirty = true;
            }
            if ui.button("Clear").clicked() {
                self.undo.push(std::mem::replace(&mut self.mask, vec![0; self.width * self.height]));
                self.dirty = true;
            }
        });
    }

    /// The mask as a white-on-black PNG.
    fn png(&self) -> anyhow::Result<Vec<u8>> {
        let image = image::GrayImage::from_raw(self.width as u32, self.height as u32, self.mask.clone())
            .context("Mask size")?;
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageLuma8(image).write_to(&mut out, image::ImageFormat::Png)?;
        Ok(out.into_inner())
    }
}

use anyhow::Context as _;

impl Dialog {
    pub fn new(ctx: &egui::Context, task: Task, name: String, path: PathBuf) -> Self {
        let mut error = String::new();
        let painter = (task == Task::Inpaint).then(|| Painter::open(ctx, &path)).and_then(|p| {
            p.map_err(|e| error = format!("Couldn't open the image to paint on: {e:#}")).ok()
        });
        Self { task, name, path, prompt: String::new(), extend: [0, 0, 256, 0], painter, error }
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
    pub(super) fn image_task_panel(&mut self, ui: &mut egui::Ui) {
        let Some(dialog) = &mut self.image_task else { return };
        let mut open = true;
        let mut send = None;
        let title = match dialog.task {
            Task::Inpaint => "Inpaint",
            Task::Outpaint => "Extend the image",
            _ => "Edit the image",
        };
        detail_panel(ui, title, "Cancel", &mut open, |ui| {
            ui.label(Text::new(&dialog.name).strong());
            match dialog.task {
                Task::Inpaint => {
                    ui.weak("Paint over the area to change, then describe what should be there. Everything else stays as it is.");
                    if let Some(painter) = &mut dialog.painter {
                        painter.show(ui);
                    }
                }
                Task::Outpaint => {
                    ui.weak("Pixels to add on each side. The new area is painted to match, guided by the description.");
                    ui.horizontal_wrapped(|ui| {
                        for (label, value) in ["Left", "Top", "Right", "Bottom"].into_iter().zip(dialog.extend.iter_mut()) {
                            ui.label(label);
                            ui.add(egui::DragValue::new(value).range(0..=2048).speed(8.).suffix(" px"));
                        }
                    });
                }
                _ => {
                    ui.weak("Describe the change. The new image is saved beside the original.");
                }
            }
            ui.add_space(6.);
            ui.add(
                egui::TextEdit::multiline(&mut dialog.prompt)
                    .hint_text(match dialog.task {
                        Task::Inpaint => "What goes in the painted area",
                        Task::Outpaint => "What the wider scene shows",
                        _ => "What to change",
                    })
                    .desired_rows(2)
                    .desired_width(f32::INFINITY),
            );
            if !dialog.error.is_empty() {
                ui.colored_label(egui::Color32::LIGHT_RED, &dialog.error);
            }
            let ready = !dialog.prompt.trim().is_empty()
                && match dialog.task {
                    Task::Inpaint => dialog.painter.as_ref().is_some_and(Painter::painted),
                    Task::Outpaint => dialog.extend.iter().any(|n| *n > 0),
                    _ => true,
                };
            if ui.add_enabled(ready, egui::Button::new("Make it")).clicked() {
                send = Some(());
            }
        });
        if send.is_some() {
            let prompt = dialog.prompt.trim().replace('\n', " ");
            let command = match dialog.task {
                Task::Inpaint => {
                    let state = &self.view.state;
                    let saved = (|| -> anyhow::Result<String> {
                        let painter = dialog.painter.as_ref().context("Nothing painted")?;
                        let folder = crate::artifacts::folder(&state.files_root(&self.root, state.chat_id), state.chat_id)?;
                        let stem = dialog.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "image".into());
                        let mut mask = folder.join(format!("{stem}-mask.png"));
                        let mut n = 2;
                        while mask.exists() {
                            mask = folder.join(format!("{stem}-mask-{n}.png"));
                            n += 1;
                        }
                        crate::tools::write_generated(&mask, &painter.png()?, false)?;
                        Ok(mask.file_name().unwrap().to_string_lossy().into_owned())
                    })();
                    match saved {
                        Ok(mask) => Some(format!("/image inpaint \"{}\" --mask \"{mask}\" -- {prompt}", dialog.name)),
                        Err(error) => {
                            dialog.error = format!("Couldn't save the mask: {error:#}");
                            None
                        }
                    }
                }
                Task::Outpaint => {
                    let [l, t, r, b] = dialog.extend;
                    Some(format!("/image outpaint \"{}\" --extend left={l},top={t},right={r},bottom={b} -- {prompt}", dialog.name))
                }
                _ => Some(format!("/image edit \"{}\" -- {prompt}", dialog.name)),
            };
            if let Some(command) = command {
                self.send(command);
                self.image_task = None;
                self.page = Page::Chat;
            }
        } else if !open {
            self.image_task = None;
        }
    }
}
