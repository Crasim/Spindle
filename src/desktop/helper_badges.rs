use crate::state::HelperBadge;
use eframe::egui;
use egui::{Color32, Rect, Response, Sense, Ui, Vec2, pos2};

// Seven-pixel silhouettes stay readable beside a single line of text. Dots are
// transparent, # is the chosen ink, and + is its highlight.
const SHAPES: [(&str, &str); HelperBadge::SHAPES] = [
    (
        "Fox",
        "#.....#/##...##/#######/#+###+#/.##.##./..###../...#...",
    ),
    (
        "Rocket",
        "...#.../..###../..#+#../..###../.#####./##...##/...+...",
    ),
    (
        "Frog",
        ".##.##./.+#.#+./#######/##+++##/.#...#./..###../##...##",
    ),
    (
        "Jellyfish",
        "..###../.#####+/#######/#.###.#/#######/.#.#.#./#..#..#",
    ),
    (
        "Bee",
        ".++..++/..++.++/.#####./##.##.#/##.##.#/.#####./....#..",
    ),
    (
        "Saturn",
        "......./...###./..####+/..##++#/##++##./++###../.......",
    ),
    (
        "Owl",
        "#.....#/##...##/#######/#+#.#+#/.##+##./.#####./..#.#..",
    ),
    (
        "Mushroom",
        "..###../.##+##./#+####+/#######/...++../..+++../..###..",
    ),
    (
        "Whale",
        ".....#./.###.##/#####.#/#+#####/#######/.++++#./.......",
    ),
    (
        "Comet",
        ".....+#/....+#./..#++##/.###++./##+##../.###.../..#....",
    ),
    (
        "Cat",
        ".#...#./.##.##./.#####./##.#.##/.#.+.#./##+++##/..###..",
    ),
    (
        "Sprout",
        ".....##/##..###/###.##./.##+#../...#.../...#.../..###..",
    ),
    (
        "Bat",
        "#.....#/##...##/###.###/##+#+##/.#####./..#.#../.......",
    ),
    (
        "Crystal",
        "...+.../..+##../.+####./.+##.#./..##.#./..###../...#...",
    ),
    (
        "Crab",
        "#.#.#.#/###.###/.#...#./.#####+/#+###+#/.#####./##...##",
    ),
    (
        "Teacup",
        "..+.+../.+.+.../#######/#####.#/#######/.###.../#######",
    ),
    (
        "Ghost",
        "..###../.#####./##.##.#/##.##.#/#######/##+++##/#.#.#.#",
    ),
    (
        "Leaf",
        "....###/..#####/.####+#/####+#./###+#../.++#.../#......",
    ),
    (
        "Robot",
        "...+.../...#.../.#####./##+#+##/#######/.#+++#./.#####.",
    ),
    (
        "Bolt",
        "...###./..###../.###.../######./...##../..##.../.#.....",
    ),
    (
        "Fish",
        "......./..###.#/.####+#/##.####/.####+#/..###.#/.......",
    ),
    (
        "Lantern",
        "..###../..#.#../.#####./.#+++#./.#+++#./.#####./..###..",
    ),
    (
        "Heart",
        ".##.##./###+###/######+/#######/.#####./..###../...#...",
    ),
    (
        "Butterfly",
        "##...##/###.###/##+#+##/.#####./..###../.##.##./.#...#.",
    ),
];

// Separate inks for light and dark surfaces keep pale colors legible.
const COLORS: [(&str, u32, u32); HelperBadge::COLORS] = [
    ("Coral", 0xff8884, 0xa73735),
    ("Amber", 0xffba62, 0x945400),
    ("Mint", 0x74deac, 0x197451),
    ("Sky", 0x7acaff, 0x1e678e),
    ("Orchid", 0xe4a0f5, 0x88429d),
    ("Lemon", 0xefda70, 0x786408),
    ("Turquoise", 0x60ded8, 0x0d7376),
    ("Rose", 0xff9cc6, 0xa63870),
    ("Periwinkle", 0xa6b5ff, 0x5359a4),
    ("Lime", 0xb0df74, 0x53781f),
    ("Apricot", 0xffac87, 0xa54e27),
    ("Silver", 0xc9d4df, 0x536171),
];

fn ink(ui: &Ui, index: usize) -> Color32 {
    let (_, dark, light) = COLORS[index];
    let [_, r, g, b] = if ui.visuals().dark_mode { dark } else { light }.to_be_bytes();
    Color32::from_rgb(r, g, b)
}

fn paint(ui: &Ui, rect: Rect, badge: HelperBadge) {
    let color = ink(ui, badge.color as usize);
    let highlight = color.lerp_to_gamma(
        if ui.visuals().dark_mode {
            Color32::WHITE
        } else {
            Color32::BLACK
        },
        0.38,
    );
    let step = (rect.width().min(rect.height()) / 7.).floor().max(1.);
    let start = rect.center() - Vec2::splat(step * 3.5);
    for (y, row) in SHAPES[badge.shape as usize].1.split('/').enumerate() {
        for (x, pixel) in row.bytes().enumerate().filter(|(_, p)| *p != b'.') {
            let from = pos2(start.x + x as f32 * step, start.y + y as f32 * step);
            ui.painter().rect_filled(
                Rect::from_min_size(from, Vec2::splat(step)),
                0,
                if pixel == b'+' { highlight } else { color },
            );
        }
    }
}

pub(super) fn symbol(ui: &mut Ui, badge: HelperBadge) {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(19.), Sense::hover());
    paint(ui, rect, badge);
    response.on_hover_text(format!(
        "{} {}",
        COLORS[badge.color as usize].0, SHAPES[badge.shape as usize].0
    ));
}

fn tile(ui: &mut Ui, label: &str, selected: bool) -> (Rect, Response) {
    let (rect, r) = ui.allocate_exact_size(Vec2::splat(30.), Sense::click());
    if selected || r.hovered() || r.has_focus() {
        ui.painter()
            .rect_filled(rect, 5, ui.visuals().widgets.hovered.bg_fill);
        if selected {
            ui.painter().rect_stroke(
                rect,
                5,
                ui.visuals().selection.stroke,
                egui::StrokeKind::Inside,
            );
        }
    }
    r.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, selected, label));
    (rect.shrink(4.), r.on_hover_text(label))
}

pub(super) fn picker(ui: &mut Ui, badge: &mut HelperBadge) -> bool {
    let old = *badge;
    let (rect, r) = tile(ui, "Choose helper glyph and color", false);
    paint(ui, rect, *badge);
    let id = r.id.with("helper-glyphs");
    if r.clicked() {
        ui.memory_mut(|m| m.toggle_popup(id));
    }
    let side = if r.rect.bottom() + 300. > ui.ctx().screen_rect().bottom() && r.rect.top() > 300. {
        egui::AboveOrBelow::Above
    } else {
        egui::AboveOrBelow::Below
    };
    egui::popup::popup_above_or_below_widget(
        ui,
        id,
        &r,
        side,
        egui::PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.set_width(210.);
            ui.strong("Glyph");
            ui.horizontal_wrapped(|ui| {
                for (i, (name, _)) in SHAPES.iter().enumerate() {
                    let (rect, r) = tile(ui, name, i == badge.shape as usize);
                    paint(
                        ui,
                        rect,
                        HelperBadge {
                            shape: i as u8,
                            ..*badge
                        },
                    );
                    if r.clicked() {
                        badge.shape = i as u8;
                    }
                }
            });
            ui.separator();
            ui.strong("Color");
            ui.horizontal_wrapped(|ui| {
                for (i, (name, ..)) in COLORS.iter().enumerate() {
                    let (rect, r) = tile(ui, name, i == badge.color as usize);
                    ui.painter().circle_filled(rect.center(), 7., ink(ui, i));
                    if r.clicked() {
                        badge.color = i as u8;
                    }
                }
            });
        },
    );
    old != *badge
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn glyphs_have_distinct_seven_by_seven_silhouettes_and_full_palette() {
        let mut masks = std::collections::HashSet::new();
        for (name, mask) in SHAPES {
            assert_eq!(mask.split('/').count(), 7, "{name}");
            assert!(
                mask.split('/')
                    .all(|r| r.len() == 7 && r.bytes().all(|b| b".+#".contains(&b))),
                "{name}"
            );
            assert!(masks.insert(mask.replace('+', "#")));
        }
        let badges: std::collections::BTreeSet<_> = (0..SHAPES.len() * COLORS.len())
            .map(HelperBadge::numbered)
            .collect();
        assert_eq!(badges.len(), 288);
    }
}
