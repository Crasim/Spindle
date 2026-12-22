use super::*;
use std::f32::consts::{FRAC_PI_2, TAU};

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub(super) enum Kind {
    Bar,
    Line,
    Scatter,
    Pie,
    Donut,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Series {
    name: String,
    values: Vec<f64>,
}

impl Kind {
    fn radial(self) -> bool {
        matches!(self, Self::Pie | Self::Donut)
    }
}

pub(super) fn valid(c: &Card, kind: Kind) -> bool {
    let n = c.labels.len();
    let good = (1..=128).contains(&n)
        && c.unit.len() <= 32
        && c.labels.iter().all(|l| !l.is_empty() && l.len() <= 128)
        && (1..=6).contains(&c.series.len())
        && c.series.iter().all(|s| {
            s.name.len() <= 100
                && s.values.len() == n
                && s.values.iter().all(|v| v.is_finite() && v.abs() <= 1e15)
        });
    if !good {
        return false;
    }
    match kind {
        Kind::Pie | Kind::Donut => {
            n <= 6
                && c.series.len() == 1
                && c.series[0].values.iter().all(|v| *v >= 0.)
                && c.series[0].values.iter().sum::<f64>() > 0.
        }
        Kind::Bar => n * c.series.len() <= 96,
        Kind::Line => n >= 2,
        Kind::Scatter => c.labels.iter().all(|s| {
            s.parse::<f64>()
                .is_ok_and(|x| x.is_finite() && x.abs() <= 1e15)
        }),
    }
}

fn short(v: f64) -> String {
    if v == 0. {
        return "0".into();
    }
    if v.abs() < 0.01 || v.abs() >= 1e12 {
        return format!("{v:.1e}");
    }
    let (factor, suffix) = if v.abs() >= 1e9 {
        (1e9, "B")
    } else if v.abs() >= 1e6 {
        (1e6, "M")
    } else if v.abs() >= 1e4 {
        (1e3, "k")
    } else {
        (1., "")
    };
    let s = format!("{:.2}", v / factor);
    format!("{}{suffix}", s.trim_end_matches('0').trim_end_matches('.'))
}

fn label(ui: &Ui, pos: Pos2, align: Align2, s: &str, width: f32, color: Color) {
    let galley = egui::WidgetText::from(Text::new(s).size(12.).color(color)).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        width.max(1.),
        egui::TextStyle::Body,
    );
    let origin = align.anchor_size(pos, galley.size()).min;
    ui.painter().galley(origin, galley, color);
}

fn extent(values: impl Iterator<Item = f64>, zero: bool) -> (f64, f64) {
    let (mut min, mut max) = if zero {
        (0., 0.)
    } else {
        (f64::INFINITY, f64::NEG_INFINITY)
    };
    for v in values {
        min = min.min(v);
        max = max.max(v);
    }
    if min == max {
        let pad = (min.abs() * 0.1).max(1.);
        if !zero {
            min -= pad;
        }
        max += pad;
    }
    (min, max)
}

pub(super) fn show(ui: &mut Ui, c: &Card, kind: Kind) {
    let key = ui.make_persistent_id("chart-index");
    let last = c.labels.len() - 1;
    let mut active = ui
        .data(|d| d.get_temp::<usize>(key))
        .unwrap_or(last)
        .min(last);
    if kind.radial() {
        radial(ui, c, kind, &mut active);
    } else {
        axes(ui, c, kind, &mut active);
        let max_width = ui.available_width();
        ui.horizontal_wrapped(|ui| {
            ui.strong(&c.labels[active]);
            for (i, s) in c.series.iter().enumerate() {
                let value = format!("{}  {}{}", s.name, s.values[active], c.unit);
                let galley = egui::WidgetText::from(Text::new(&value).size(14.).color(palette(i)))
                    .into_galley(
                        ui,
                        Some(egui::TextWrapMode::Truncate),
                        max_width,
                        egui::TextStyle::Body,
                    );
                ui.add(egui::Label::new(galley)).on_hover_text(value);
            }
        });
    }
    ui.data_mut(|d| d.insert_temp(key, active));
    if !kind.radial() {
        ui.collapsing("View data", |ui| {
            egui::ScrollArea::both().max_height(245.).show(ui, |ui| {
                egui::Grid::new("chart-data")
                    .striped(true)
                    .spacing([16., 6.])
                    .show(ui, |ui| {
                        ui.weak(&c.unit);
                        for (i, s) in c.series.iter().enumerate() {
                            ui.colored_label(palette(i), &s.name);
                        }
                        ui.end_row();
                        for (i, name) in c.labels.iter().enumerate() {
                            ui.label(name);
                            for s in &c.series {
                                ui.label(s.values[i].to_string());
                            }
                            ui.end_row();
                        }
                    });
            });
        });
    }
}

fn axes(ui: &mut Ui, c: &Card, kind: Kind, active: &mut usize) {
    let width = ui.available_width().max(1.);
    let (outer, response) = ui.allocate_exact_size(
        vec2(width, (width * 0.52).clamp(185., 278.)),
        Sense::click(),
    );
    if width < 96. {
        return;
    }
    let (low, high) = extent(
        c.series.iter().flat_map(|s| s.values.iter().copied()),
        kind == Kind::Bar,
    );
    // Round outward to legible ticks without changing the positions of values
    // or cropping the zero baseline of a bar chart.
    let raw = (high - low) / 4.;
    let step_size = 10_f64.powf(raw.log10().floor());
    let tick = [1., 2., 2.5, 5., 10.]
        .into_iter()
        .map(|n| n * step_size)
        .find(|&v| v >= raw)
        .unwrap_or(raw);
    let (low, high, divisions) = if tick > 0. && tick > low.abs().max(high.abs()) * 1e-12 {
        let a = (low / tick).floor();
        let b = (high / tick).ceil();
        (a * tick, b * tick, (b - a).round().clamp(1., 8.) as usize)
    } else {
        (low, high, 4)
    };
    let rect = Rect::from_min_max(
        outer.left_top() + vec2(54., 12.),
        outer.right_bottom() - vec2(22., 26.),
    );
    let n = c.labels.len();
    let y = |v: f64| rect.bottom() - ((v - low) / (high - low)) as f32 * rect.height();
    let xs: Vec<f64> = if kind == Kind::Scatter {
        c.labels.iter().map(|s| s.parse().unwrap()).collect()
    } else {
        (0..n).map(|i| i as f64).collect()
    };
    let (x0, x1) = extent(xs.iter().copied(), false);
    let step = rect.width() / n as f32;
    let x = |i: usize| {
        if kind == Kind::Bar {
            rect.left() + step * (i as f32 + 0.5)
        } else {
            rect.left() + ((xs[i] - x0) / (x1 - x0)) as f32 * rect.width()
        }
    };
    if let Some(pointer) = response
        .hover_pos()
        .or_else(|| response.interact_pointer_pos())
    {
        let distance = |i: usize| {
            let dx = x(i) - pointer.x;
            if kind != Kind::Scatter {
                return dx.abs();
            }
            c.series
                .iter()
                .map(|s| dx.hypot(y(s.values[i]) - pointer.y))
                .fold(f32::INFINITY, f32::min)
        };
        *active = (0..n)
            .min_by(|a, b| distance(*a).total_cmp(&distance(*b)))
            .unwrap_or(0);
    }
    let p = ui.painter();
    for i in 0..=divisions {
        let t = i as f64 / divisions as f64;
        let v = low + (high - low) * t;
        let yy = y(v);
        p.hline(rect.x_range(), yy, Stroke::new(1_f32, line()));
        label(
            ui,
            pos2(rect.left() - 7., yy),
            Align2::RIGHT_CENTER,
            &short(v),
            47.,
            muted(),
        );
    }
    if low < 0. && high > 0. {
        p.hline(rect.x_range(), y(0.), Stroke::new(1_f32, muted()));
    }
    let ticks = ((rect.width() / 70.).floor() as usize + 1).max(2);
    let ticks = if kind == Kind::Scatter {
        ticks
    } else {
        ticks.min(n)
    };
    for k in 0..ticks {
        let t = k as f64 / ticks.saturating_sub(1).max(1) as f64;
        let index = (t * (n - 1) as f64).round() as usize;
        let (pos, text) = if kind == Kind::Scatter {
            (
                rect.left() + rect.width() * t as f32,
                short(x0 + (x1 - x0) * t),
            )
        } else {
            (x(index), c.labels[index].clone())
        };
        let span = (rect.width() / ticks as f32 - 4.).max(1.);
        let span = span.min(2. * (outer.right() - pos));
        label(
            ui,
            pos2(pos, rect.bottom() + 7.),
            Align2::CENTER_TOP,
            &text,
            span,
            muted(),
        );
    }
    p.vline(
        x(*active),
        rect.y_range(),
        Stroke::new(1_f32, muted().gamma_multiply(0.6)),
    );
    for (j, s) in c.series.iter().enumerate() {
        let color = palette(j);
        let pts: Vec<_> = s
            .values
            .iter()
            .enumerate()
            .map(|(i, &v)| pos2(x(i), y(v)))
            .collect();
        if kind == Kind::Line {
            p.add(egui::Shape::line(pts.clone(), Stroke::new(2.3_f32, color)));
        }
        for (i, pt) in pts.into_iter().enumerate() {
            let chosen = *active == i;
            if kind == Kind::Bar {
                let group = (step * 0.78).min(92.);
                let w = group / c.series.len() as f32;
                let start = pt.x - group / 2. + j as f32 * w;
                let end = start + (w * 0.9).max(w - 3.);
                p.rect_filled(
                    Rect::from_two_pos(pos2(start, pt.y), pos2(end, y(0.))),
                    if w >= 9. { 2. } else { 0. },
                    if chosen {
                        color
                    } else {
                        color.gamma_multiply(0.75)
                    },
                );
            } else if chosen || n <= 30 || kind == Kind::Scatter {
                if chosen {
                    p.circle_filled(pt, 6., panel());
                }
                p.circle_filled(pt, if chosen { 4.3 } else { 3. }, color);
            }
        }
    }
}

fn radial(ui: &mut Ui, c: &Card, kind: Kind, active: &mut usize) {
    let data = &c.series[0];
    let total = data.values.iter().sum::<f64>();
    let side = ui.available_width().clamp(1., 208.);
    let (bounds, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), side), Sense::click());
    let center = bounds.center();
    let r = (side * 0.5 - 6.).max(1.);
    let inner = if kind == Kind::Donut { r * 0.62 } else { 0. };
    let angle = response
        .hover_pos()
        .or_else(|| response.interact_pointer_pos())
        .and_then(|pointer| {
            let diff = pointer - center;
            (diff.length() <= r && diff.length() >= inner)
                .then(|| (diff.angle() + FRAC_PI_2).rem_euclid(TAU))
        });
    let mut start = 0.;
    for (i, v) in data.values.iter().enumerate() {
        let sweep = (v / total) as f32 * TAU;
        if sweep <= 0. {
            continue;
        }
        if angle.is_some_and(|a| a >= start && a < start + sweep) {
            *active = i;
        }
        let radius = if i == *active { r + 3. } else { r };
        let color = palette(i);
        let sections = (sweep * 22.).ceil().max(1.) as u32;
        let mut mesh = egui::Mesh::default();
        for k in 0..=sections {
            let ray = egui::Vec2::angled(start + sweep * k as f32 / sections as f32 - FRAC_PI_2);
            mesh.colored_vertex(center + ray * inner, color);
            mesh.colored_vertex(center + ray * radius, color);
            if k > 0 {
                let j = 2 * k;
                mesh.add_triangle(j - 2, j - 1, j);
                mesh.add_triangle(j, j - 1, j + 1);
            }
        }
        ui.painter().add(mesh);
        start += sweep;
    }
    if inner > 0. {
        label(
            ui,
            center - vec2(0., 11.),
            Align2::CENTER_CENTER,
            &c.labels[*active],
            inner * 1.75,
            muted(),
        );
        ui.painter().text(
            center + vec2(0., 9.),
            Align2::CENTER_CENTER,
            format!("{}%", short(data.values[*active] / total * 100.)),
            FontId::proportional(17.),
            strong(),
        );
    }
    for (i, name) in c.labels.iter().enumerate() {
        let text = format!(
            "{name}    {}{}   ·   {}%",
            data.values[i],
            c.unit,
            short(data.values[i] / total * 100.)
        );
        if ui
            .selectable_label(*active == i, Text::new(text).size(14.).color(palette(i)))
            .clicked()
        {
            *active = i;
        }
    }
}
