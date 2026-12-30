use eframe::egui::{
    self, Align2, Color32, FontId, Rect, Response, Sense, Stroke, Ui, Vec2, pos2, vec2,
};

/// A choice list that expands in the current panel.
pub struct InlineChoice {
    id: egui::Id,
    label: Option<egui::WidgetText>,
    selected: egui::WidgetText,
    width: Option<f32>,
}

impl InlineChoice {
    pub fn from_id_salt(salt: impl std::hash::Hash) -> Self {
        Self {
            id: egui::Id::new(salt),
            label: None,
            selected: "".into(),
            width: None,
        }
    }

    pub fn from_label(label: &str) -> Self {
        let mut choice = Self::from_id_salt(label);
        choice.label = Some(label.to_owned().into());
        choice
    }

    pub fn selected_text(mut self, text: impl Into<egui::WidgetText>) -> Self {
        self.selected = text.into();
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    pub fn show_ui<R>(
        self,
        ui: &mut Ui,
        contents: impl FnOnce(&mut Ui) -> R,
    ) -> egui::InnerResponse<Option<R>> {
        let id = ui.make_persistent_id(self.id);
        let width = self.width.unwrap_or(ui.spacing().combo_width)
            .min(ui.available_width()).max(24.);
        ui.vertical(|ui| {
            if let Some(label) = self.label {
                ui.label(label);
            }
            let mut open = ui.data(|data| data.get_temp::<bool>(id)).unwrap_or(false);
            let icon = if open { "-" } else { "+" };
            let response = ui
                .add_sized(
                    [width, 25.],
                    egui::Button::new(format!("{icon}  {}", self.selected.text())).truncate(),
                )
                .on_hover_text(self.selected.text());
            if response.clicked() {
                open = !open;
            }
            let inner = if open {
                let frame = egui::Frame::group(ui.style());
                let content_width = (width - frame.total_margin().sum().x).max(1.);
                frame.show(ui, |ui| {
                    ui.set_width(content_width);
                    if close_button(ui, "Close choices").clicked() {
                        open = false;
                        return None;
                    }
                    // Choices use the list's full width, so long names fit.
                    let choices = egui::ScrollArea::vertical()
                        .id_salt(id)
                        .max_height(220.)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), contents).inner
                        });
                    if ui.input(|input| input.pointer.button_clicked(egui::PointerButton::Primary))
                        && ui.rect_contains_pointer(choices.inner_rect)
                    {
                        open = false;
                    }
                    Some(choices.inner)
                }).inner
            } else {
                None
            };
            ui.data_mut(|data| data.insert_temp(id, open));
            egui::InnerResponse { inner, response }
        }).inner
    }
}

pub fn close_button(ui: &mut Ui, label: &str) -> Response {
    let response = ui.add(
        egui::Button::new(egui::RichText::new("×").size(20.))
            .frame(false)
            .min_size(vec2(30., 30.)),
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label));
    response.on_hover_text(label)
}

pub fn switch(ui: &mut Ui, enabled: &mut bool, label: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(48., 24.), Sense::click());
    switch_at(ui, enabled, label, rect, response)
}

/// Give a labeled switch one hit target and one keyboard focus stop.
pub fn switch_row(ui: &mut Ui, enabled: &mut bool, label: &str) -> Response {
    let size = vec2(ui.available_width().max(48.), 34.);
    let (row, response) = ui.allocate_exact_size(size, Sense::click());
    let rect = Rect::from_center_size(row.right_center() - vec2(24., 0.), vec2(48., 24.));
    let mut text = row;
    text.max.x = rect.left() - 4.;
    ui.painter().with_clip_rect(text).text(row.left_center(), Align2::LEFT_CENTER, label,
        egui::TextStyle::Body.resolve(ui.style()), ui.visuals().text_color());
    switch_at(ui, enabled, label, rect, response)
}

fn switch_at(ui: &Ui, enabled: &mut bool, label: &str, rect: Rect, mut response: Response) -> Response {
    if response.clicked() {
        *enabled = !*enabled;
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *enabled, label)
    });
    let track = rect.shrink2(vec2(0., 2.));
    let fill = if *enabled { accent() } else { raised() };
    let stroke = if response.has_focus() || response.hovered() { ink() } else { line() };
    ui.painter().rect(track, 10., fill, Stroke::new(1_f32, stroke), egui::StrokeKind::Inside);
    let x = if *enabled { track.right() - 10. } else { track.left() + 10. };
    ui.painter().circle_filled(pos2(x, track.center().y), 7., Color32::WHITE);
    let (text, x, color) = if *enabled {
        ("On", track.left() + 16., Color32::from_rgb(15, 21, 29))
    } else {
        ("Off", track.right() - 16., ink())
    };
    ui.painter().text(pos2(x, track.center().y), Align2::CENTER_CENTER,
        text, FontId::proportional(10.), color);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The accent palette offered in Settings → Preferences.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Accent {
    Red,
    Orange,
    Yellow,
    Green,
    #[default]
    Blue,
    Indigo,
    Violet,
    Magenta,
}
impl Accent {
    pub const ALL: [Accent; 8] = [
        Accent::Red,
        Accent::Orange,
        Accent::Yellow,
        Accent::Green,
        Accent::Blue,
        Accent::Indigo,
        Accent::Violet,
        Accent::Magenta,
    ];
    pub fn color(self) -> Color32 {
        match self {
            Accent::Red => Color32::from_rgb(240, 110, 110),
            Accent::Orange => Color32::from_rgb(245, 160, 95),
            Accent::Yellow => Color32::from_rgb(232, 200, 90),
            Accent::Green => Color32::from_rgb(105, 200, 135),
            Accent::Blue => Color32::from_rgb(100, 160, 245),
            Accent::Indigo => Color32::from_rgb(125, 130, 240),
            Accent::Violet => Color32::from_rgb(175, 130, 240),
            Accent::Magenta => Color32::from_rgb(230, 110, 200),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Accent::Red => "Red",
            Accent::Orange => "Orange",
            Accent::Yellow => "Yellow",
            Accent::Green => "Green",
            Accent::Blue => "Blue",
            Accent::Indigo => "Indigo",
            Accent::Violet => "Violet",
            Accent::Magenta => "Magenta",
        }
    }
}

static ACCENT_RGB: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x64A0F5);

/// The current accent color, chosen in Settings → Preferences.
pub fn accent() -> Color32 {
    let v = ACCENT_RGB.load(std::sync::atomic::Ordering::Relaxed);
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

pub fn set_accent(a: Accent) {
    let [r, g, b, _] = a.color().to_array();
    ACCENT_RGB.store(
        u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b),
        std::sync::atomic::Ordering::Relaxed,
    );
}

/// Appearance chosen in Settings → Preferences.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Theme {
    /// Follow the operating system's light or dark setting.
    #[default]
    System,
    Dark,
    Light,
}

static LIGHT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Switch the palette functions below between their dark and light values.
pub fn set_light(light: bool) {
    LIGHT.store(light, std::sync::atomic::Ordering::Relaxed);
}

pub fn is_light() -> bool {
    LIGHT.load(std::sync::atomic::Ordering::Relaxed)
}

fn pick(dark: [u8; 3], light: [u8; 3]) -> Color32 {
    let [r, g, b] = if is_light() { light } else { dark };
    Color32::from_rgb(r, g, b)
}

pub fn diff_added() -> Color32 { pick([123, 211, 146], [20, 112, 57]) }
pub fn diff_removed() -> Color32 { pick([245, 139, 139], [166, 43, 49]) }

/// Body text.
pub fn ink() -> Color32 {
    pick([240, 237, 230], [30, 30, 32])
}
/// Secondary text and icons.
pub fn muted() -> Color32 {
    pick([170, 167, 163], [104, 101, 98])
}
/// Sidebar, side panel and dialog background.
pub fn panel() -> Color32 {
    pick([28, 28, 30], [243, 242, 240])
}
/// Main conversation background.
pub fn surface() -> Color32 {
    pick([22, 22, 24], [252, 252, 251])
}
/// Fields, cards and buttons.
pub fn raised() -> Color32 {
    pick([39, 38, 40], [233, 232, 229])
}
/// Dividers and outlines.
pub fn line() -> Color32 {
    pick([62, 59, 60], [214, 211, 207])
}
/// Headings and bold text.
pub fn strong() -> Color32 {
    pick([255, 255, 255], [8, 8, 10])
}
/// Selected rows, tabs and text: a quiet charcoal, or a soft gray in light mode.
pub fn highlight() -> Color32 {
    pick([54, 53, 56], [222, 221, 218])
}
/// Hovered controls.
pub fn hover() -> Color32 {
    pick([47, 46, 49], [228, 227, 224])
}

#[derive(Clone, Copy)]
pub enum Icon {
    Focus,
    Copy,
    Stop,
    Steer,
    Rename,
    More,
    Archive,
    Trash,
    Sidebar,
    Reader,
    New,
    Chat,
    Queue,
    Skill,
    Settings,
    Folder,
    Plan,
    Swarm,
    Attach,
    Import,
    Chip,
    Arrow,
    Back,
    Undo,
    Diff,
    Star,
    Pin,
    Plug,
    Check,
    Search,
    Clock,
    Chevron,
    Eye,
    Wave,
    Brain,
    Cycle,
    Memory,
    Branch,
    Tool,
    Terminal,
    Shield,
    Mic,
    Speaker,
    /// A page with a folded corner: the document viewer.
    Document,
    /// A globe: the web browser.
    Globe,
    /// The mirror of Back.
    Forward,
    /// An open circle with an arrowhead: reload.
    Reload,
    /// Two stacked server units: model providers.
    Server,
    /// A hub with linked nodes: connectors to other apps.
    Hub,
    /// A screen with a pointer: controlling this computer.
    Screen,
}

pub fn draw(ui: &Ui, icon: Icon, rect: Rect, color: Color32) {
    draw_with(ui.painter(), icon, rect, color);
}

pub fn draw_with(painter: &egui::Painter, icon: Icon, rect: Rect, color: Color32) {
    let pt = |x: f32, y: f32| {
        pos2(
            rect.left() + x * rect.width() / 24.,
            rect.top() + y * rect.height() / 24.,
        )
    };
    let stroke = Stroke::new(1.65_f32, color);
    let path = |points: &[(f32, f32)]| {
        painter.add(egui::Shape::line(
            points.iter().map(|&(x, y)| pt(x, y)).collect(),
            stroke,
        ));
    };
    let circle = |x, y, r| {
        painter.circle_stroke(pt(x, y), r * rect.width() / 24., stroke);
    };
    let box_at = |x, y, a, b| {
        painter.rect_stroke(
            Rect::from_min_max(pt(x, y), pt(a, b)),
            3,
            stroke,
            egui::StrokeKind::Inside,
        );
    };
    match icon {
        Icon::Import => {
            path(&[(5., 14.), (5., 20.), (19., 20.), (19., 14.)]);
            path(&[(12., 4.), (12., 15.)]);
            path(&[(8., 11.), (12., 15.), (16., 11.)]);
        }
        Icon::Mic => {
            painter.rect_stroke(
                Rect::from_min_max(pt(9., 3.), pt(15., 15.)),
                3. * rect.width() / 24.,
                stroke,
                egui::StrokeKind::Inside,
            );
            let arc: Vec<(f32, f32)> = (0..=12)
                .map(|i| {
                    let a = (180. * i as f32 / 12.).to_radians();
                    (12. - 6. * a.cos(), 11. + 6. * a.sin())
                })
                .collect();
            path(&arc);
            path(&[(12., 17.), (12., 21.)]);
            path(&[(8.5, 21.), (15.5, 21.)]);
        }
        Icon::Speaker => {
            path(&[
                (3., 9.),
                (7., 9.),
                (12., 5.),
                (12., 19.),
                (7., 15.),
                (3., 15.),
                (3., 9.),
            ]);
            for (r, n) in [(3.5_f32, 6), (7.0, 10)] {
                let arc: Vec<(f32, f32)> = (0..=n)
                    .map(|i| {
                        let a = (-50. + 100. * i as f32 / n as f32).to_radians();
                        (12. + r * a.cos(), 12. + r * a.sin())
                    })
                    .collect();
                path(&arc);
            }
        }
        Icon::Cycle => {
            // Three quarters of a circle with an arrowhead: a renewing plan.
            let points: Vec<(f32, f32)> = (0..=18)
                .map(|i| {
                    let a = (-60. + 270. * i as f32 / 18.).to_radians();
                    (12. + 7. * a.cos(), 12. + 7. * a.sin())
                })
                .collect();
            path(&points);
            let (x, y) = points[0];
            path(&[(x - 4., y - 1.), (x, y), (x + 1., y - 4.)]);
        }
        Icon::Eye => {
            path(&[
                (2., 12.),
                (5., 8.),
                (9., 6.),
                (12., 5.5),
                (15., 6.),
                (19., 8.),
                (22., 12.),
                (19., 16.),
                (15., 18.),
                (12., 18.5),
                (9., 18.),
                (5., 16.),
                (2., 12.),
            ]);
            circle(12., 12., 3.2);
            painter.circle_filled(pt(12., 12.), 1.2 * rect.width() / 24., color);
        }
        Icon::Wave => {
            for (x, half) in [(4., 2.), (8., 5.), (12., 8.), (16., 4.), (20., 1.5)] {
                path(&[(x, 12. - half), (x, 12. + half)]);
            }
        }
        Icon::Brain => {
            let left = [
                (12., 4.5),
                (9.5, 3.5),
                (7., 4.5),
                (5.8, 6.8),
                (4., 8.5),
                (3.5, 11.5),
                (4.5, 14.),
                (4., 16.5),
                (5.8, 19.),
                (8.8, 20.5),
                (12., 19.5),
            ];
            path(&left);
            path(&left.map(|(x, y)| (24. - x, y)));
            path(&[(12., 4.5), (12., 19.5)]);
            for (a, b) in [((7.5, 9.), (10., 10.5)), ((6.8, 14.5), (9.5, 13.5))] {
                path(&[a, b]);
                path(&[(24. - a.0, a.1), (24. - b.0, b.1)]);
            }
        }
        Icon::Copy => {
            path(&[(7., 16.), (4., 16.), (4., 4.), (15., 4.), (15., 7.)]);
            box_at(8., 8., 21., 21.);
        }
        Icon::Stop => {
            painter.rect_filled(Rect::from_min_max(pt(5., 5.), pt(19., 19.)), 2, color);
        }
        Icon::Steer => {
            path(&[
                (5., 20.),
                (5., 16.),
                (6., 13.),
                (9., 10.),
                (12., 9.),
                (20., 9.),
            ]);
            path(&[(15., 4.), (20., 9.), (15., 14.)]);
        }
        Icon::Rename => {
            path(&[
                (4., 20.),
                (5., 15.),
                (16., 4.),
                (20., 8.),
                (9., 19.),
                (4., 20.),
            ]);
            path(&[(14., 6.), (18., 10.)]);
        }
        Icon::Focus => {
            path(&[(4., 10.), (4., 4.), (10., 4.)]);
            path(&[(14., 4.), (20., 4.), (20., 10.)]);
            path(&[(20., 14.), (20., 20.), (14., 20.)]);
            path(&[(10., 20.), (4., 20.), (4., 14.)]);
        }
        Icon::More => {
            for x in [5., 12., 19.] {
                painter.circle_filled(pt(x, 12.), 1.5 * rect.width() / 24., color);
            }
        }
        Icon::Archive => {
            box_at(3., 4., 21., 9.);
            box_at(5., 9., 19., 20.);
            path(&[(10., 13.), (14., 13.)]);
        }
        Icon::Trash => {
            path(&[(3., 6.), (21., 6.)]);
            box_at(6., 6., 18., 21.);
            path(&[(9., 6.), (9., 3.), (15., 3.), (15., 6.)]);
        }
        Icon::Sidebar | Icon::Reader => {
            box_at(2., 4., 22., 20.);
            let x = if matches!(icon, Icon::Sidebar) {
                9.
            } else {
                15.
            };
            path(&[(x, 5.), (x, 19.)]);
        }
        Icon::New => {
            path(&[(5., 12.), (19., 12.)]);
            path(&[(12., 5.), (12., 19.)]);
        }
        Icon::Chat => path(&[
            (4., 4.),
            (20., 4.),
            (20., 16.),
            (11., 16.),
            (5., 20.),
            (5., 16.),
            (4., 16.),
            (4., 4.),
        ]),
        Icon::Queue => {
            for y in [6., 12., 18.] {
                circle(4., y, 0.8);
                path(&[(8., y), (20., y)]);
            }
        }
        Icon::Skill => {
            path(&[(12., 3.), (21., 8.), (12., 13.), (3., 8.), (12., 3.)]);
            for y in [12., 16.] {
                path(&[(3., y), (12., y + 5.), (21., y)]);
            }
        }
        Icon::Settings => {
            for (y, x) in [(5., 8.), (12., 16.), (19., 10.)] {
                path(&[(3., y), (x - 2., y)]);
                circle(x, y, 2.2);
                path(&[(x + 2., y), (21., y)]);
            }
        }
        Icon::Folder => path(&[
            (3., 6.),
            (9., 6.),
            (11., 9.),
            (21., 9.),
            (21., 18.),
            (3., 18.),
            (3., 6.),
        ]),
        Icon::Plan => {
            box_at(3., 3., 8., 8.);
            box_at(3., 10., 8., 15.);
            path(&[(11., 5.), (21., 5.)]);
            path(&[(11., 12.), (21., 12.)]);
            path(&[(4., 19.), (7., 21.), (11., 17.)]);
        }
        Icon::Swarm => {
            circle(6., 12., 3.);
            circle(18., 5., 3.);
            circle(18., 19., 3.);
            path(&[(9., 11.), (15., 6.)]);
            path(&[(9., 13.), (15., 18.)]);
        }
        Icon::Attach => path(&[
            (8., 14.),
            (15., 7.),
            (17., 9.),
            (9., 17.),
            (6., 17.),
            (4., 15.),
            (4., 12.),
            (14., 2.),
            (18., 2.),
            (21., 5.),
            (21., 9.),
            (10., 20.),
            (6., 21.),
            (3., 19.),
        ]),
        Icon::Server => {
            box_at(4., 4., 20., 11.);
            box_at(4., 13., 20., 20.);
            for y in [7.5, 16.5] {
                painter.circle_filled(pt(8., y), rect.width() / 18., color);
                path(&[(12., y), (16., y)]);
            }
        }
        Icon::Hub => {
            circle(12., 12., 3.);
            for (x, y, ex, ey) in [(5., 5., 9.9, 9.9), (19., 5., 14.1, 9.9), (12., 21., 12., 15.)] {
                circle(x, y, 2.2);
                path(&[(x + (ex - x) * 0.35, y + (ey - y) * 0.35), (ex, ey)]);
            }
        }
        Icon::Screen => {
            box_at(3., 4., 21., 16.);
            path(&[(12., 16.), (12., 20.)]);
            path(&[(8., 20.), (16., 20.)]);
            path(&[(10., 7.), (10., 13.5), (11.8, 11.8), (14.5, 11.5), (10., 7.)]);
        }
        Icon::Chip => {
            box_at(5., 5., 19., 19.);
            box_at(9., 9., 15., 15.);
            for i in [8., 15.] {
                path(&[(i, 2.), (i, 5.)]);
                path(&[(i, 19.), (i, 22.)]);
                path(&[(2., i), (5., i)]);
                path(&[(19., i), (22., i)]);
            }
        }
        Icon::Arrow => {
            path(&[(12., 20.), (12., 4.)]);
            path(&[(5., 11.), (12., 4.), (19., 11.)]);
        }
        Icon::Pin => {
            path(&[(13., 3.), (21., 11.), (18., 11.), (14., 15.), (14., 20.),
                (4., 10.), (9., 10.), (13., 6.), (13., 3.)]);
            path(&[(9., 15.), (3., 21.)]);
        }
        Icon::Star => path(&[
            (12., 2.),
            (15., 8.),
            (22., 10.),
            (17., 15.),
            (18., 22.),
            (12., 18.),
            (6., 22.),
            (7., 15.),
            (2., 10.),
            (9., 8.),
            (12., 2.),
        ]),
        Icon::Plug => {
            path(&[(8., 3.), (8., 9.)]);
            path(&[(16., 3.), (16., 9.)]);
            path(&[
                (5., 9.),
                (19., 9.),
                (18., 14.),
                (15., 17.),
                (9., 17.),
                (6., 14.),
                (5., 9.),
            ]);
            path(&[(12., 17.), (12., 22.)]);
        }
        Icon::Check => path(&[(3., 12.), (9., 18.), (21., 5.)]),
        Icon::Search => {
            circle(10., 10., 6.);
            path(&[(15., 15.), (21., 21.)]);
        }
        Icon::Clock => {
            circle(12., 12., 9.);
            path(&[(12., 6.), (12., 12.), (16., 15.)]);
        }
        Icon::Back => {
            path(&[(12., 5.), (5., 12.), (12., 19.)]);
            path(&[(5., 12.), (19., 12.)]);
        }
        Icon::Forward => {
            path(&[(12., 5.), (19., 12.), (12., 19.)]);
            path(&[(19., 12.), (5., 12.)]);
        }
        Icon::Reload => {
            let points: Vec<(f32, f32)> = (0..=18)
                .map(|i| {
                    let a = (-80. + 300. * i as f32 / 18.).to_radians();
                    (12. + 7.5 * a.cos(), 12. + 7.5 * a.sin())
                })
                .collect();
            path(&points);
            // The arrowhead at the open end (top right).
            path(&[(13.8, 2.6), (14.3, 5.2), (11.6, 6.4)]);
        }
        Icon::Document => {
            path(&[(6., 3.), (14., 3.), (19., 8.), (19., 21.), (6., 21.), (6., 3.)]);
            path(&[(14., 3.), (14., 8.), (19., 8.)]);
            path(&[(9., 12.), (16., 12.)]);
            path(&[(9., 16.), (16., 16.)]);
        }
        Icon::Globe => {
            circle(12., 12., 9.);
            path(&[(3., 12.), (21., 12.)]);
            let meridian = |w: f32| -> Vec<(f32, f32)> {
                (0..=12)
                    .map(|i| {
                        let a = (-90. + 180. * i as f32 / 12.).to_radians();
                        (12. + w * a.cos(), 12. + 9. * a.sin())
                    })
                    .collect()
            };
            path(&meridian(4.));
            path(&meridian(-4.));
        }
        Icon::Undo => {
            path(&[(9., 5.), (4., 10.), (9., 15.)]);
            path(&[(4., 10.), (14., 10.), (17., 10.6), (19., 12.3), (20., 14.8), (19., 17.3), (17., 19.), (14., 19.6)]);
        }
        Icon::Diff => {
            box_at(4., 3., 20., 21.);
            path(&[(7., 9.), (12., 9.)]);
            path(&[(9.5, 6.5), (9.5, 11.5)]);
            path(&[(15., 9.), (17., 9.)]);
            path(&[(7., 15.), (12., 15.)]);
            path(&[(15., 15.), (17., 15.)]);
        }
        Icon::Chevron => path(&[(7., 10.), (12., 15.), (17., 10.)]),
        Icon::Memory => path(&[
            (6., 3.),
            (18., 3.),
            (18., 21.),
            (12., 16.),
            (6., 21.),
            (6., 3.),
        ]),
        Icon::Terminal => {
            box_at(3., 5., 21., 19.);
            path(&[(7., 9.), (10., 12.), (7., 15.)]);
            path(&[(13., 15.), (17., 15.)]);
        }
        Icon::Tool => {
            circle(16., 8., 4.5);
            path(&[(13., 11.), (4., 20.)]);
            path(&[(6., 16.), (8., 18.)]);
        }
        Icon::Shield => path(&[
            (12., 2.),
            (20., 5.),
            (20., 11.),
            (16., 18.),
            (12., 22.),
            (8., 18.),
            (4., 11.),
            (4., 5.),
            (12., 2.),
        ]),
        Icon::Branch => {
            circle(6., 5., 2.5);
            circle(6., 19., 2.5);
            circle(18., 7., 2.5);
            path(&[(6., 7.5), (6., 16.5)]);
            path(&[(18., 9.5), (18., 11.), (13., 14.), (6., 15.)]);
        }
    }
}

/// A tab: icon and label, or only the icon when `compact` (the label then shows on hover and
/// stays the button's accessible name).
pub fn tab(ui: &mut Ui, icon: Icon, label: &str, width: f32, selected: bool, compact: bool) -> Response {
    if !compact {
        return control(ui, icon, label, vec2(width, 35.), selected);
    }
    let response = control(ui, icon, "", vec2(42., 35.), selected);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    response.on_hover_text(label)
}

pub fn control(ui: &mut Ui, icon: Icon, label: &str, size: Vec2, selected: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label)
    });
    if selected || response.hovered() || response.has_focus() {
        ui.painter()
            .rect_filled(rect, 8, if selected { highlight() } else { hover() });
    }
    let x = if label.is_empty() {
        rect.center().x
    } else {
        rect.left() + 17.
    };
    draw(
        ui,
        icon,
        Rect::from_center_size(pos2(x, rect.center().y), vec2(18., 18.)),
        if selected { accent() } else { muted() },
    );
    if !label.is_empty() {
        ui.painter().text(
            pos2(x + 19., rect.center().y),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(14.),
            if selected { accent() } else { ink() },
        );
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn starter(ui: &mut Ui, icon: Icon, title: &str, detail: &str, width: f32) -> Response {
    let (r, res) = ui.allocate_exact_size(vec2(width, 101.), Sense::click());
    ui.painter().rect(
        r,
        12,
        if res.hovered() { raised() } else { panel() },
        Stroke::new(1.0_f32, if res.hovered() { accent() } else { line() }),
        egui::StrokeKind::Inside,
    );
    draw(
        ui,
        icon,
        Rect::from_min_size(r.min + vec2(15., 13.), vec2(20., 20.)),
        accent(),
    );
    ui.painter().text(
        r.min + vec2(15., 43.),
        Align2::LEFT_TOP,
        title,
        FontId::proportional(16.),
        ink(),
    );
    ui.painter().text(
        r.min + vec2(15., 68.),
        Align2::LEFT_TOP,
        detail,
        FontId::proportional(12.),
        muted(),
    );
    res.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, title));
    res.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn small_control(ui: &mut Ui, icon: Icon, label: &str, selected: bool) -> Response {
    small_control_sized(ui, icon, label, selected, vec2(32., 30.))
}

pub fn small_control_sized(ui: &mut Ui, icon: Icon, label: &str, selected: bool, size: Vec2) -> Response {
    let response = control(ui, icon, "", size, selected);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label)
    });
    response.on_hover_text(label)
}

pub fn small(ui: &mut Ui, icon: Icon, label: &str) -> bool {
    small_control(ui, icon, label, false).clicked()
}

pub fn symbol(ui: &mut Ui, icon: Icon, color: Color32) {
    let (r, _) = ui.allocate_exact_size(vec2(18., 18.), Sense::hover());
    draw(ui, icon, r, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_inline_choice_fits_and_accepts_selection_at_phone_and_desktop_widths() {
        for screen_width in [270., 800.] {
            let ctx = egui::Context::default();
            let mut selected = false;
            let mut draw = |events| {
                let mut trigger = Rect::NOTHING;
                let mut option = None;
                let _ = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(screen_width, 400.))),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            let response = InlineChoice::from_id_salt("model")
                                .width(520.)
                                .selected_text("OpenAI / current model")
                                .show_ui(ui, |ui| {
                                    assert!(ui.available_width() >= screen_width.min(520.) - 35.);
                                    let row = ui.selectable_label(
                                        selected,
                                        "Ollama Cloud / deepseek-v4-flash:cloud",
                                    );
                                    selected |= row.clicked();
                                    option = Some(row.rect);
                                });
                            trigger = response.response.rect;
                        });
                    },
                );
                (trigger, option)
            };
            let (trigger, _) = draw(vec![]);
            assert!(trigger.width() >= screen_width.min(520.) - 20.);
            assert!(trigger.right() <= screen_width);
            let click = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let pos = trigger.center();
            draw(vec![egui::Event::PointerMoved(pos), click(pos, true)]);
            draw(vec![click(pos, false)]);
            let row = draw(vec![]).1.expect("open picker");
            assert!(row.height() <= 48. && row.right() <= screen_width);
            let pos = row.center();
            draw(vec![egui::Event::PointerMoved(pos), click(pos, true)]);
            draw(vec![click(pos, false)]);
            assert!(selected);
        }
    }
}
