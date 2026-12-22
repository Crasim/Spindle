use super::*;

#[derive(Deserialize)]
#[serde(untagged)]
pub(super) enum Stage {
    Single(Node),
    Parallel(Vec<Node>),
}

#[derive(Deserialize)]
#[serde(untagged)]
pub(super) enum Node {
    Label(String),
    Step(Step),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Step {
    title: String,
    #[serde(default)]
    detail: String,
    #[serde(default)]
    via: String,
    #[serde(default)]
    icon: String,
}

impl Stage {
    fn nodes(&self) -> &[Node] {
        match self {
            Self::Single(node) => std::slice::from_ref(node),
            Self::Parallel(nodes) => nodes,
        }
    }

    pub(super) fn valid(&self) -> bool {
        (1..=4).contains(&self.nodes().len())
            && self.nodes().iter().all(|n| {
                let title = match n {
                    Node::Label(s) => s,
                    Node::Step(s) => &s.title,
                };
                !title.trim().is_empty() && title.len() <= 128
            })
    }
}

fn icon(key: &str) -> Option<Icon> {
    Some(match key {
        "power" => Icon::Plug,
        "source" => Icon::Globe,
        "storage" => Icon::Archive,
        "build" => Icon::Tool,
        "process" => Icon::Settings,
        "compute" => Icon::Chip,
        "check" => Icon::Check,
        "branch" => Icon::Branch,
        "time" => Icon::Clock,
        "file" => Icon::Document,
        _ => return None,
    })
}

fn node(ui: &mut Ui, item: &Node, tint: Color) {
    let (title, detail, icon, via) = match item {
        Node::Label(name) => (name, "", None, ""),
        Node::Step(s) => (&s.title, s.detail.as_str(), icon(&s.icon), s.via.as_str()),
    };
    if !via.is_empty() {
        ui.vertical_centered(|ui| {
            ui.add(egui::Label::new(Text::new(via).size(12.).color(muted())).wrap());
        });
    }
    egui::Frame::new()
        .fill(raised())
        .stroke(Stroke::new(1_f32, line()))
        .corner_radius(9)
        .inner_margin(8)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical_centered(|ui| {
                ui.spacing_mut().item_spacing.y = 3.;
                if let Some(icon) = icon {
                    let (rect, _) = ui.allocate_exact_size(vec2(20., 20.), Sense::hover());
                    crate::widgets::draw(ui, icon, rect, tint);
                }
                ui.add(
                    egui::Label::new(Text::new(title).strong().size(14.).color(strong())).wrap(),
                );
                if !detail.is_empty() {
                    ui.add(egui::Label::new(Text::new(detail).size(13.).color(muted())).wrap());
                }
            });
        });
}

// Each row is one stage. A row of several nodes means all its branches run
// in parallel and the next row rejoins them.
pub(super) fn show(ui: &mut Ui, stages: &[Stage]) {
    let mut previous = 1;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 3.;
        for (index, stage) in stages.iter().enumerate() {
            let nodes = stage.nodes();
            let width = ui.available_width().max(1.);
            let columns = nodes.len().min(((width / 106.).floor() as usize).max(1));
            let gap = ui.spacing().item_spacing.x;
            if index > 0 {
                let (area, _) = ui.allocate_exact_size(vec2(width, 30.), Sense::hover());
                let mid = area.center();
                let p = ui.painter();
                let stroke = Stroke::new(1.4_f32, muted());
                let center = |i: usize, count: usize| {
                    area.left() + (width + gap) * (i as f32 + 0.5) / count as f32 - gap * 0.5
                };
                for i in 0..previous {
                    let x = center(i, previous);
                    p.line_segment([pos2(x, area.top()), pos2(x, mid.y)], stroke);
                    p.line_segment([pos2(x, mid.y), mid], stroke);
                }
                for i in 0..columns {
                    let x = center(i, columns);
                    let tip = pos2(x, area.bottom() - 2.);
                    p.line_segment([mid, pos2(x, mid.y)], stroke);
                    p.line_segment([pos2(x, mid.y), tip], stroke);
                    p.add(egui::Shape::line(
                        vec![tip - vec2(4., 4.), tip, tip + vec2(4., -4.)],
                        stroke,
                    ));
                }
            }
            if nodes.len() > columns {
                ui.weak("In parallel");
            }
            for chunk in nodes.chunks(columns) {
                ui.columns(columns, |cols| {
                    for (col, n) in cols.iter_mut().zip(chunk) {
                        node(col, n, palette(index));
                    }
                });
            }
            previous = columns;
        }
    });
}
