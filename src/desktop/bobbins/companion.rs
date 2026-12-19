//! Original avatar keyframes. The run owns the pose. Time only selects a
//! gesture within that pose, so reduced motion preserves the same information.
use super::*;
use crate::bobbins::Form;

macro_rules! sheets {
    ($name:literal) => {
        [
            include_bytes!(concat!("../../../assets/bobbins/", $name, ".png")) as &[u8],
            include_bytes!(concat!("../../../assets/bobbins/", $name, "-action.png")) as &[u8],
        ]
    };
}

pub(super) const COLLECTIONS: [(&str, [Form; 3]); 5] = [
    ("Originals", [Form::Pip, Form::Tuft, Form::Reed]),
    ("Ridge", [Form::Flint, Form::Rook, Form::Cairn]),
    ("Foundry", [Form::Forge, Form::Orbit, Form::Bastion]),
    ("Meadow", [Form::Purl, Form::Crumb, Form::Kelp]),
    ("Night", [Form::Luma, Form::Inky, Form::Sprig]),
];
const SHEETS: [[&[u8]; 2]; COLLECTIONS.len()] = [
    sheets!("companions"),
    sheets!("ridge"),
    sheets!("foundry"),
    sheets!("meadow"),
    sheets!("night"),
];

pub(super) fn collection(form: Form) -> usize {
    COLLECTIONS
        .iter()
        .position(|(_, forms)| forms.contains(&form))
        .expect("registered Bobbin")
}

fn frame(activity: Activity, time: f64, hover: bool, motion: bool) -> (usize, usize, f64) {
    // Seconds until the next keyframe. No continuous repaint while resting.
    let (column, period, hold) = match activity {
        Activity::Ready if hover && motion => return (1, 0, 0.),
        Activity::Ready => (0, 5.1, 0.13),
        Activity::Queued => (0, 2.6, 0.65),
        Activity::Working => (2, 2.1, 0.35),
        Activity::UsingTools => (2, 1.3, 0.43),
        Activity::NeedsApproval | Activity::NeedsAnswer => (3, 2.4, 0.4),
        Activity::Complete => (4, 3.5, 0.8),
        Activity::Failed => return (0, 3, 0.),
        Activity::Paused | Activity::Unavailable | Activity::Sleeping => (5, 4.2, 1.6),
    };
    if !motion {
        return (0, column, 0.);
    }
    let phase = time.rem_euclid(period);
    if phase < period - hold {
        (0, column, period - hold - phase)
    } else if activity == Activity::Ready {
        (0, 1, period - phase)
    } else {
        (1, column, period - phase)
    }
}

pub(super) fn draw(
    ui: &egui::Ui,
    rect: egui::Rect,
    art: &mut Artwork,
    draft: &Draft,
    activity: Activity,
    blink: bool,
) {
    let custom = if draft.picture == Picture::Sheet {
        let Some(key) = draft.avatar.as_ref() else {
            return;
        };
        if art.sheets.len() >= 12 && !art.sheets.contains_key(key) {
            art.sheets.clear();
        }
        let image = art.sheets.entry(key.clone()).or_insert_with(|| {
            let img = crate::bobbins::pack::load_sheet(key).ok()?;
            Some(texture(ui, format!("Bobbin sheet {key}"), &img))
        });
        let Some(image) = image.as_ref() else {
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                initials(&draft.name),
                egui::FontId::proportional(rect.width() * 0.32),
                accent(),
            );
            return;
        };
        Some(image)
    } else {
        None
    };
    let single = custom.is_some_and(|t| t.size()[0] == 6 * t.size()[1]);
    let offset = (draft.sigil.seed % 3000) as f64 * 0.001;
    let (sheet, col, delay) = if blink {
        (0, 1, 0.)
    } else {
        frame(
            activity,
            ui.input(|i| i.time) + offset,
            !single && ui.rect_contains_pointer(rect),
            draft.sigil.motion && (!single || activity == Activity::Ready),
        )
    };
    if delay > 0. {
        ui.ctx()
            .request_repaint_after(Duration::from_secs_f64(delay.max(0.016)));
    }
    let (texture, row, rows) = if let Some(image) = custom {
        (image, sheet, if single { 1 } else { 2 })
    } else {
        let index = collection(draft.form);
        let (name, forms) = COLLECTIONS[index];
        let row = forms.iter().position(|f| *f == draft.form).unwrap();
        let image = art.companions[index][sheet].get_or_insert_with(|| {
            let img = image::load_from_memory(SHEETS[index][sheet])
                .expect("bundled Bobbin keyframes")
                .into_rgba8();
            texture(ui, format!("Bobbin {name} {sheet}"), &img)
        });
        (&*image, row, 3)
    };
    let [w, h] = texture.size();
    let pad = egui::vec2(0.5 / w as f32, 0.5 / h as f32);
    let uv = egui::Rect::from_min_max(
        egui::pos2(col as f32 / 6., row as f32 / rows as f32) + pad,
        egui::pos2((col + 1) as f32 / 6., (row + 1) as f32 / rows as f32) - pad,
    );
    ui.painter_at(rect)
        .image(texture.id(), rect, uv, Color::WHITE);
}

fn texture(ui: &egui::Ui, name: String, img: &image::RgbaImage) -> egui::TextureHandle {
    ui.ctx().load_texture(
        name,
        egui::ColorImage::from_rgba_unmultiplied(
            [img.width() as usize, img.height() as usize],
            img.as_raw(),
        ),
        egui::TextureOptions::LINEAR,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shipped_keyframes_have_alpha_and_no_empty_cells() {
        for bytes in SHEETS.into_iter().flatten() {
            let image = image::load_from_memory(bytes).unwrap().into_rgba8();
            let (w, h) = image.dimensions();
            assert_eq!(w, 2 * h);
            for y in 0..3 {
                for x in 0..6 {
                    assert!(image.get_pixel((2 * x + 1) * w / 12, (2 * y + 1) * h / 6)[3] > 180);
                    assert!(
                        image.get_pixel(x * w / 6, y * h / 3)[3] < 96,
                        "sprite boundary {x}/{y}"
                    );
                }
            }
        }
    }
    #[test]
    fn still_and_animated_poses_represent_the_same_event() {
        use Activity::*;
        for (activity, col) in [
            (Working, 2),
            (UsingTools, 2),
            (NeedsAnswer, 3),
            (NeedsApproval, 3),
            (Complete, 4),
            (Paused, 5),
            (Unavailable, 5),
        ] {
            assert_eq!(frame(activity, 10., true, false), (0, col, 0.));
            assert_eq!(frame(activity, 5., false, true).1, col);
        }
        assert_eq!(frame(Ready, 0., true, true).0, 1);
        assert_eq!(frame(Ready, 5., false, true).1, 1);
    }
}
