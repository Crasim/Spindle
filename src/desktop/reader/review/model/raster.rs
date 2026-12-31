use super::{Mesh, Point, egui};

const SIDE: usize = 520;
fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn cross(a: Point, b: Point) -> Point {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
pub(super) fn render(mesh: &Mesh, [yaw, pitch, zoom]: [f32; 3]) -> (egui::ColorImage, bool) {
    let mut image = egui::ColorImage::new([SIDE, SIDE], egui::Color32::TRANSPARENT);
    let mut depth = vec![f32::NEG_INFINITY; SIDE * SIDE];
    let (sy, cy) = yaw.sin_cos();
    let (sp, cp) = pitch.sin_cos();
    let center = SIDE as f32 * 0.5;
    let scale = center * 1.52 * zoom;
    let project = |[x, y, z]: Point| {
        let a = cy * x + sy * z;
        let b = cy * z - sy * x;
        [
            center + scale * a,
            center - scale * (cp * y - sp * b),
            scale * (sp * y + cp * b),
        ]
    };
    let mut work = 0usize;
    for f in &mesh.faces {
        let [a, b, c] = f.xyz.map(project);
        let u = sub(b, a);
        let v = sub(c, a);
        let [nx, ny, nz] = cross(u, v);
        if nz.abs() < 0.00001 {
            continue;
        }
        let bounds = |i: usize| {
            let lo = a[i].min(b[i]).min(c[i]).ceil() as usize;
            let hi = (a[i].max(b[i]).max(c[i]).floor() + 1.) as usize;
            lo.min(SIDE)..hi.min(SIDE)
        };
        let xs = bounds(0);
        let ys = bounds(1);
        work += xs.len() * ys.len();
        if work > 50_000_000 {
            return (image, true);
        }
        let len = (nx * nx + ny * ny + nz * nz).sqrt();
        let light =
            0.32 + 0.68 * ((-0.37 * nx - 0.60 * ny + 0.71 * nz) * nz.signum() / len).max(0.);
        let [r, g, b] = f.color.map(|k| (k as f32 * light) as u8);
        let rgb = egui::Color32::from_rgb(r, g, b);
        for y in ys {
            for x in xs.clone() {
                let index = y * SIDE + x;
                let dx = x as f32 - a[0];
                let dy = y as f32 - a[1];
                let s = (dx * v[1] - dy * v[0]) / nz;
                let t = (dy * u[0] - dx * u[1]) / nz;
                if s >= 0. && t >= 0. && s + t <= 1. {
                    let z = a[2] + s * u[2] + t * v[2];
                    if z > depth[index] {
                        depth[index] = z;
                        image.pixels[index] = if let Some((id, uv)) = &f.surface {
                            let coord = std::array::from_fn(|i| {
                                uv[0][i] * (1. - s - t) + uv[1][i] * s + uv[2][i] * t
                            });
                            let [r, g, b] = mesh.textures[*id]
                                .sample(coord)
                                .map(|k| (k as f32 * light) as u8);
                            egui::Color32::from_rgb(r, g, b)
                        } else {
                            rgb
                        };
                    }
                }
            }
        }
    }
    (image, false)
}
