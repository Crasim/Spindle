//! Display-only reply blocks. No scripting, file opening, network or model calls.
//! The transcript supplies textures only for known images from this conversation.
use super::*;
use egui::{Align2, FontId, Pos2, Rect, Sense, Stroke, Ui, pos2, vec2};
use serde::Deserialize;
use std::collections::{BTreeSet, HashMap};

mod chart;
mod drawing;
mod flow;
#[cfg(test)]
mod tests;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Card {
    title: String,
    note: String,
    meters: Vec<Meter>,
    stats: Vec<Field>,
    rows: Vec<Field>,
    flow: Vec<flow::Stage>,
    gallery: Vec<Photo>,
    profiles: Vec<Photo>,
    #[serde(alias = "type")]
    chart: Option<chart::Kind>,
    labels: Vec<String>,
    series: Vec<chart::Series>,
    unit: String,
}

#[derive(Deserialize)]
struct Field(String, serde_json::Value, #[serde(default)] Tone);

#[derive(Deserialize)]
struct Meter(String, f64, #[serde(default)] Tone);

#[derive(Deserialize, Default)]
#[serde(rename_all = "lowercase")]
enum Tone {
    #[default]
    Plain,
    Good,
    Warn,
    Bad,
}

impl Tone {
    fn color(&self) -> Color {
        match self {
            Self::Plain => strong(),
            Self::Good => crate::widgets::diff_added(),
            Self::Warn => palette(1),
            Self::Bad => crate::widgets::diff_removed(),
        }
    }
}

impl Field {
    fn value(&self) -> String {
        self.1
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| self.1.to_string())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Photo {
    #[serde(alias = "src")]
    image: String,
    #[serde(default)]
    title: String,
    #[serde(default, alias = "caption")]
    detail: String,
}

pub(super) struct Visual {
    card: Card,
    drawing: Option<drawing::Drawing>,
    source: String,
    standalone: bool,
}

pub(super) type Textures = HashMap<String, Option<egui::TextureHandle>>;

fn palette(index: usize) -> Color {
    let colors = if crate::widgets::is_light() {
        [
            [0, 121, 113],
            [165, 89, 7],
            [67, 92, 187],
            [185, 56, 107],
            [125, 69, 182],
            [68, 121, 43],
        ]
    } else {
        [
            [95, 213, 191],
            [255, 187, 96],
            [126, 169, 255],
            [251, 139, 162],
            [191, 158, 255],
            [172, 211, 110],
        ]
    };
    let [r, g, b] = colors[index % colors.len()];
    Color::from_rgb(r, g, b)
}

fn image_name(src: &str) -> Option<String> {
    if matches!(
        src,
        "attachment:1" | "attachment:2" | "attachment:3" | "attachment:4"
    ) {
        return Some(src.to_owned());
    }
    let decoded = crate::html_preview::decode(src).unwrap_or_else(|| src.to_string());
    let name = decoded.strip_prefix("./").unwrap_or(&decoded);
    let name = name.strip_prefix("artifacts/").unwrap_or(name);
    (name.len() <= 255
        && !name.starts_with(['.', '-'])
        && !name.contains(['/', '\\', ':'])
        && !name.chars().any(char::is_control)
        && image_artifact(name))
    .then(|| name.to_owned())
}

impl Visual {
    pub(super) fn bind_attachments(&mut self, state: &crate::state::State, index: usize) {
        let mut user = None;
        for photo in self.card.gallery.iter_mut().chain(&mut self.card.profiles) {
            let Some(n) = photo
                .image
                .strip_prefix("attachment:")
                .and_then(|n| n.parse::<usize>().ok())
            else {
                continue;
            };
            // Bind only to the prompt being answered, skipping tool results.
            let current = user.get_or_insert_with(|| {
                (0..index.min(state.history.len())).rev().find(|&at| {
                    state.history[at].role == "user" && !state.thread.tool_results.contains(&at)
                })
            });
            if let Some(at) = *current
                && n > 0
                && n <= state.history[at].images.len()
            {
                photo.image = format!("attachment:{at}:{}", n - 1);
            }
        }
    }

    pub(super) fn picture(src: &str, alt: String) -> Option<Self> {
        let image = image_name(src)?;
        let photo = Photo {
            image,
            title: String::new(),
            detail: alt,
        };
        Some(Self {
            card: Card {
                gallery: vec![photo],
                ..Default::default()
            },
            drawing: None,
            source: String::new(),
            standalone: true,
        })
    }

    pub(super) fn parse(info: &str, body: &str) -> Option<Self> {
        if body.len() > 48 * 1024 {
            return None;
        }
        let (mut card, drawing) = match info.trim() {
            "spindle-visual" | "chart" | "spindle-chart" | "diagram" => {
                (serde_json::from_str::<Card>(body).ok()?, None)
            }
            "svg" | "spindle-svg" => {
                let drawing = drawing::Drawing::parse(body)?;
                (
                    Card {
                        title: drawing.title.clone(),
                        note: drawing.desc.clone(),
                        ..Default::default()
                    },
                    Some(drawing),
                )
            }
            _ => return None,
        };
        if drawing.is_none() && !card.valid() {
            return None;
        }
        for photo in card.gallery.iter_mut().chain(&mut card.profiles) {
            photo.image = image_name(&photo.image)?;
        }
        Some(Self {
            card,
            drawing,
            source: body.to_owned(),
            standalone: false,
        })
    }

    pub(super) fn names(&self) -> impl Iterator<Item = &str> {
        self.card
            .gallery
            .iter()
            .chain(&self.card.profiles)
            .map(|p| p.image.as_str())
    }

    pub(super) fn estimate(&self, width: f32) -> f32 {
        let c = &self.card;
        let columns = if width >= 420. { 2 } else { 1 };
        54. + if c.chart.is_some() { 270. } else { 0. }
            + self.drawing.as_ref().map_or(0., |d| d.height(width))
            + (c.rows.len() + c.meters.len()) as f32 * 34.
            + c.stats.len().div_ceil(2) as f32 * 60.
            + c.flow.len() as f32 * 96.
            + c.profiles.len() as f32 * 120.
            + c.gallery.len().div_ceil(columns) as f32 * 220.
    }

    pub(super) fn show(
        &self,
        ui: &mut Ui,
        textures: Option<&Textures>,
        allowed: &BTreeSet<String>,
    ) -> Option<String> {
        let mut open = None;
        let c = &self.card;
        if self.standalone {
            return c.gallery[0].show(ui, textures, allowed, false);
        }
        egui::Frame::new()
            .fill(panel())
            .stroke(Stroke::new(1_f32, line()))
            .inner_margin(12)
            .corner_radius(13)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 8.;
                let source_id = ui.make_persistent_id("show-source");
                let mut source = ui.data(|d| d.get_temp::<bool>(source_id).unwrap_or(false));
                ui.horizontal_top(|ui| {
                    let width = (ui.available_width() - ui.spacing().item_spacing.x - 36.).max(12.);
                    let title = if c.title.is_empty() {
                        "Illustration"
                    } else {
                        &c.title
                    };
                    ui.allocate_ui(vec2(width, 20.), |ui| {
                        ui.set_width(width);
                        ui.add(
                            egui::Label::new(Text::new(title).strong().color(strong()).size(16.))
                                .wrap(),
                        );
                    });
                    if ui
                        .add_sized(
                            [36., 22.],
                            egui::Button::new(Text::new("</>").size(12.).color(muted()))
                                .frame(false),
                        )
                        .on_hover_text("Show or hide visual source")
                        .clicked()
                    {
                        source = !source;
                        ui.data_mut(|d| d.insert_temp(source_id, source));
                    }
                });
                if source {
                    if ui.small_button("Copy source").clicked() {
                        ui.ctx().copy_text(self.source.clone());
                    }
                    ui.add(
                        egui::Label::new(Text::new(&self.source).monospace().size(12.))
                            .wrap()
                            .selectable(true),
                    );
                    return;
                }
                if let Some(drawing) = &self.drawing {
                    drawing.show(ui);
                }
                if let Some(kind) = c.chart {
                    chart::show(ui, c, kind);
                }
                if !c.flow.is_empty() {
                    flow::show(ui, &c.flow);
                }
                for (i, photo) in c.profiles.iter().enumerate() {
                    if i > 0 {
                        ui.separator();
                    }
                    open = photo.show(ui, textures, allowed, true).or(open.take());
                }
                let count = if ui.available_width() >= 396. && c.gallery.len() > 1 {
                    2
                } else {
                    1
                };
                for row in c.gallery.chunks(count) {
                    ui.columns(count, |cols| {
                        for (photo, col) in row.iter().zip(cols) {
                            open = photo.show(col, textures, allowed, false).or(open.take());
                        }
                    });
                }
                c.indicators(ui);
                if !c.note.is_empty() {
                    ui.add(egui::Label::new(Text::new(&c.note).size(13.).color(muted())).wrap());
                }
            });
        open
    }
}

impl Card {
    fn valid(&self) -> bool {
        let count = self.rows.len() + self.stats.len() + self.meters.len();
        !self.title.trim().is_empty()
            && self.title.len() <= 240
            && self.note.len() <= 1400
            && count <= 40
            && self.flow.len() <= 18
            && self.flow.iter().all(flow::Stage::valid)
            && self.gallery.len() + self.profiles.len() <= 12
            && self
                .rows
                .iter()
                .chain(&self.stats)
                .all(|Field(label, value, _)| {
                    !label.trim().is_empty()
                        && label.len() <= 180
                        && (value.is_number() || value.as_str().is_some_and(|s| s.len() <= 256))
                })
            && self.meters.iter().all(|Meter(name, v, _)| {
                !name.is_empty() && name.len() <= 180 && (0.0..=100.0).contains(v)
            })
            && match self.chart {
                Some(kind) => chart::valid(self, kind),
                None => {
                    self.labels.is_empty()
                        && self.series.is_empty()
                        && (count > 0
                            || !self.flow.is_empty()
                            || !self.gallery.is_empty()
                            || !self.profiles.is_empty())
                }
            }
    }

    fn indicators(&self, ui: &mut Ui) {
        for Meter(name, percent, tone) in &self.meters {
            ui.horizontal_wrapped(|ui| {
                ui.label(Text::new(name).size(14.));
                ui.strong(format!("{percent}%"));
            });
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 7.), Sense::hover());
            ui.painter().rect_filled(rect, 4., line());
            if *percent > 0. {
                let filled = Rect::from_min_size(
                    rect.min,
                    vec2(rect.width() * *percent as f32 / 100., rect.height()),
                );
                let color = if matches!(tone, Tone::Plain) {
                    palette(0)
                } else {
                    tone.color()
                };
                ui.painter().rect_filled(filled, 4., color);
            }
        }
        for field in &self.rows {
            ui.columns(2, |cols| {
                cols[0].add(egui::Label::new(Text::new(&field.0).size(14.)).wrap());
                cols[1].with_layout(egui::Layout::top_down(egui::Align::RIGHT), |ui| {
                    ui.add(
                        egui::Label::new(
                            Text::new(field.value())
                                .strong()
                                .size(14.)
                                .color(field.2.color()),
                        )
                        .wrap(),
                    );
                });
            });
        }
        if !self.stats.is_empty()
            && (!self.rows.is_empty() || !self.flow.is_empty() || self.chart.is_some())
        {
            ui.separator();
        }
        let count = if ui.available_width() >= 224. && self.stats.len() > 1 {
            2
        } else {
            1
        };
        for row in self.stats.chunks(count) {
            ui.columns(count, |cols| {
                for (field, col) in row.iter().zip(cols) {
                    col.spacing_mut().item_spacing.y = 2.;
                    col.add(egui::Label::new(Text::new(&field.0).size(13.).color(muted())).wrap());
                    col.add(
                        egui::Label::new(
                            Text::new(field.value())
                                .strong()
                                .size(19.)
                                .color(field.2.color()),
                        )
                        .wrap(),
                    );
                }
            });
        }
    }
}

impl Photo {
    fn show(
        &self,
        ui: &mut Ui,
        textures: Option<&Textures>,
        allowed: &BTreeSet<String>,
        profile: bool,
    ) -> Option<String> {
        let texture = allowed
            .contains(&self.image)
            .then(|| textures?.get(&self.image)?.as_ref())
            .flatten();
        let display =
            attachments::slot(&self.image).map(|(_, i)| format!("Attached image {}", i + 1));
        let label = display.as_deref().unwrap_or(&self.image);
        let mut clicked = false;
        let image = |ui: &mut Ui, width: f32, square: bool| {
            if let Some(texture) = texture {
                let original = texture.size_vec2();
                let scale = (width / original.x).min(440. / original.y);
                let mut size = original * scale;
                let mut uv = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));
                if square {
                    size = vec2(width, width);
                    uv = Rect::from_center_size(
                        pos2(0.5, 0.5),
                        vec2(original.min_elem(), original.min_elem()) / original,
                    );
                }
                let alt = if self.title.is_empty() {
                    label
                } else {
                    &self.title
                };
                return ui
                    .add(
                        egui::Image::new((texture.id(), size))
                            .uv(uv)
                            .corner_radius(10)
                            .alt_text(alt)
                            .sense(Sense::click()),
                    )
                    .on_hover_cursor(egui::CursorIcon::ZoomIn)
                    .on_hover_text(format!("Open {label}"))
                    .clicked();
            }
            let (rect, _) = ui.allocate_exact_size(
                vec2(width, if square { width } else { 80. }),
                Sense::hover(),
            );
            ui.painter().rect_filled(rect, 9., raised());
            let loading = allowed.contains(&self.image)
                && textures.is_some_and(|images| !images.contains_key(&self.image));
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                if loading { "Loading…" } else { "Unavailable" },
                FontId::proportional(12.),
                muted(),
            );
            false
        };
        let caption = |ui: &mut Ui| {
            ui.spacing_mut().item_spacing.y = 3.;
            if !self.title.is_empty() {
                ui.add(egui::Label::new(Text::new(&self.title).strong().color(strong())).wrap());
            }
            if !self.detail.is_empty() {
                ui.add(egui::Label::new(Text::new(&self.detail).size(14.).color(ink())).wrap());
            }
            if texture.is_none() {
                ui.add(egui::Label::new(Text::new(label).weak().size(12.)).truncate());
            }
        };
        let width = ui.available_width().max(1.);
        if profile && width >= 222. {
            let side = (width * 0.32).clamp(78., 124.);
            ui.horizontal_top(|ui| {
                clicked = image(ui, side, true);
                ui.vertical(caption);
            });
        } else {
            clicked = image(ui, width, false);
            caption(ui);
        }
        clicked.then(|| self.image.clone())
    }
}
