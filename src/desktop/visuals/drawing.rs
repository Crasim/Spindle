//! Small static SVG vocabulary. Unsupported content stays a normal code block.
//! Parsing produces paint primitives only. No resource loader, CSS or script engine.
use super::*;
use roxmltree::Node;

pub(super) struct Drawing {
    pub title: String,
    pub desc: String,
    view: Rect,
    marks: Vec<(Mark, Color, Stroke)>,
}

enum Mark {
    Box(Rect, f32),
    Oval(Pos2, egui::Vec2),
    Points(Vec<Pos2>, bool),
    Text(Pos2, String, f32, Align2),
}

fn number(s: &str) -> Option<f32> {
    let v: f32 = s.trim().trim_end_matches("px").parse().ok()?;
    (v.is_finite() && v.abs() <= 32_768.).then_some(v)
}

fn list(text: &str) -> Option<Vec<f32>> {
    text.split(|c: char| c == ',' || c.is_ascii_whitespace())
        .filter(|s| !s.is_empty())
        .map(number)
        .collect()
}

fn color(name: &str) -> Option<Color> {
    Some(match name.trim() {
        "none" | "transparent" => Color::TRANSPARENT,
        "black" => Color::BLACK,
        "white" => Color::WHITE,
        "red" => Color::RED,
        "blue" => Color::BLUE,
        "green" => Color::from_rgb(0, 128, 0),
        "gray" | "grey" => Color::GRAY,
        "yellow" => Color::YELLOW,
        "orange" => Color::from_rgb(255, 165, 0),
        s => Color::from_hex(s).ok()?,
    })
}

fn inherited<'a>(n: Node<'a, '_>, key: &str, default: &'a str) -> &'a str {
    n.ancestors()
        .find_map(|a| a.attribute(key))
        .unwrap_or(default)
}

impl Drawing {
    pub fn parse(src: &str) -> Option<Self> {
        let doc = roxmltree::Document::parse_with_options(
            src,
            roxmltree::ParsingOptions {
                allow_dtd: false,
                nodes_limit: 900,
                ..Default::default()
            },
        )
        .ok()?;
        let root = doc.root_element();
        if root.tag_name().name() != "svg" {
            return None;
        }
        let view = if let Some(s) = root.attribute("viewBox") {
            let [x, y, w, h]: [f32; 4] = list(s)?.try_into().ok()?;
            Rect::from_min_size(pos2(x, y), vec2(w, h))
        } else {
            Rect::from_min_size(
                Pos2::ZERO,
                vec2(
                    number(root.attribute("width")?)?,
                    number(root.attribute("height")?)?,
                ),
            )
        };
        if view.size().min_elem() < 1. || !(0.25..=5.).contains(&view.aspect_ratio()) {
            return None;
        }
        let mut draw = Self {
            title: String::new(),
            desc: String::new(),
            view,
            marks: vec![],
        };
        for node in root.descendants().filter(Node::is_element) {
            let tag = node.tag_name().name();
            if draw.marks.len() >= 256 || node.ancestors().take(12).count() >= 12 {
                return None;
            }
            if node.attributes().any(|attr| {
                !matches!(
                    attr.name(),
                    "width"
                        | "height"
                        | "viewBox"
                        | "version"
                        | "id"
                        | "fill"
                        | "stroke"
                        | "stroke-width"
                        | "x"
                        | "y"
                        | "x1"
                        | "y1"
                        | "x2"
                        | "y2"
                        | "points"
                        | "cx"
                        | "cy"
                        | "r"
                        | "rx"
                        | "ry"
                        | "font-size"
                        | "text-anchor"
                        | "font-family"
                        | "role"
                        | "aria-label"
                )
            }) {
                return None;
            }
            match tag {
                "svg" if node == root => continue,
                "title" => {
                    draw.title = node.text()?.to_owned();
                    continue;
                }
                "desc" => {
                    draw.desc = node.text()?.to_owned();
                    continue;
                }
                "g" => continue,
                _ => (),
            }
            let num = |key: &str| number(node.attribute(key).unwrap_or("0"));
            let xy = || Some(pos2(num("x")?, num("y")?));
            let mut fill = color(inherited(node, "fill", "black"))?;
            let stroke_color = color(inherited(node, "stroke", "none"))?;
            let thickness = number(inherited(node, "stroke-width", "1"))?;
            if thickness < 0. {
                return None;
            }
            let stroke = if stroke_color == Color::TRANSPARENT {
                Stroke::NONE
            } else {
                Stroke::new(thickness, stroke_color)
            };
            let mark = match tag {
                "rect" => {
                    let size = vec2(num("width")?, num("height")?);
                    if size.min_elem() <= 0. {
                        return None;
                    }
                    Mark::Box(Rect::from_min_size(xy()?, size), num("rx")?.max(0.))
                }
                "circle" | "ellipse" => {
                    let size = if tag == "circle" {
                        egui::Vec2::splat(num("r")?)
                    } else {
                        vec2(num("rx")?, num("ry")?)
                    };
                    if size.min_elem() <= 0. {
                        return None;
                    }
                    Mark::Oval(pos2(num("cx")?, num("cy")?), size)
                }
                "line" => {
                    fill = Color::TRANSPARENT;
                    Mark::Points(
                        vec![pos2(num("x1")?, num("y1")?), pos2(num("x2")?, num("y2")?)],
                        false,
                    )
                }
                "polygon" | "polyline" => {
                    let nums = list(node.attribute("points")?)?;
                    if nums.len() % 2 != 0 || !(4..=512).contains(&nums.len()) {
                        return None;
                    }
                    let pts = nums.chunks_exact(2).map(|v| pos2(v[0], v[1])).collect();
                    Mark::Points(pts, tag == "polygon")
                }
                "text" => {
                    let anchor = match inherited(node, "text-anchor", "start") {
                        "start" => Align2::LEFT_BOTTOM,
                        "middle" => Align2::CENTER_BOTTOM,
                        "end" => Align2::RIGHT_BOTTOM,
                        _ => return None,
                    };
                    let size = number(inherited(node, "font-size", "16"))?;
                    if size <= 0. || node.text()?.len() > 320 {
                        return None;
                    }
                    Mark::Text(xy()?, node.text()?.to_owned(), size, anchor)
                }
                _ => return None,
            };
            draw.marks.push((mark, fill, stroke));
        }
        (!draw.marks.is_empty()).then_some(draw)
    }

    pub fn height(&self, width: f32) -> f32 {
        (width / self.view.aspect_ratio()).min(600.)
    }

    pub fn show(&self, ui: &mut Ui) {
        let width = ui.available_width().clamp(1., 1600.);
        let (area, _) = ui.allocate_exact_size(vec2(width, self.height(width)), Sense::hover());
        let scale = area.height() / self.view.height();
        let target = Rect::from_center_size(area.center(), self.view.size() * scale);
        let p = ui.painter_at(target);
        let at = |v: Pos2| target.min + (v - self.view.min) * scale;
        for (mark, fill, line) in &self.marks {
            let stroke = Stroke::new((line.width * scale).min(96.), line.color);
            match mark {
                Mark::Box(r, corner) => {
                    p.rect(
                        Rect::from_min_max(at(r.min), at(r.max)),
                        (*corner * scale).min(255.),
                        *fill,
                        stroke,
                        egui::StrokeKind::Middle,
                    );
                }
                Mark::Oval(c, size) => {
                    let radius = (*size * scale).min(egui::Vec2::splat(4096.));
                    if radius.x == radius.y {
                        p.circle(at(*c), radius.x, *fill, stroke);
                        continue;
                    }
                    if *fill != Color::TRANSPARENT {
                        p.add(egui::Shape::ellipse_filled(at(*c), radius, *fill));
                    }
                    if !stroke.is_empty() {
                        p.add(egui::Shape::ellipse_stroke(at(*c), radius, stroke));
                    }
                }
                Mark::Points(pts, closed) => {
                    let points: Vec<_> = pts.iter().copied().map(at).collect();
                    if *fill != Color::TRANSPARENT && points.len() >= 3 {
                        p.add(egui::Shape::convex_polygon(
                            points.clone(),
                            *fill,
                            Stroke::NONE,
                        ));
                    }
                    if !stroke.is_empty() {
                        p.add(if *closed {
                            egui::Shape::closed_line(points, stroke)
                        } else {
                            egui::Shape::line(points, stroke)
                        });
                    }
                }
                Mark::Text(pos, text, size, align) => {
                    let font = (size * scale).clamp(1., 72.);
                    p.text(
                        at(*pos) + vec2(0., font * 0.2),
                        *align,
                        text,
                        FontId::proportional(font),
                        *fill,
                    );
                }
            }
        }
    }
}
