//! Static model inspection. Data only, no engines, scripts or network access.
use super::egui;
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::{
    fs::File,
    io::Read,
    sync::{Arc, mpsc},
};
mod exchange;
mod godot;
mod ply;
mod print;
mod raster;
#[cfg(test)]
mod tests;

type Point = [f32; 3];
type Matrix = [[f32; 4]; 4];
const ID: Matrix = [
    [1., 0., 0., 0.],
    [0., 1., 0., 0.],
    [0., 0., 1., 0.],
    [0., 0., 0., 1.],
];
const MAX_FACES: usize = 600_000;
const MAX_SIZE: u64 = 96 * 1024 * 1024;

struct Texture {
    pixels: Vec<u8>,
    w: usize,
    h: usize,
    channels: usize,
}
impl Texture {
    fn sample(&self, [u, v]: [f32; 2]) -> [u8; 3] {
        let pixel = |v: f32, dim: usize| ((v.rem_euclid(1.) * dim as f32) as usize).min(dim - 1);
        let offset = (pixel(v, self.h) * self.w + pixel(u, self.w)) * self.channels;
        self.pixels[offset..offset + 3].try_into().unwrap()
    }
}
struct Face {
    surface: Option<(usize, [[f32; 2]; 3])>,
    xyz: [Point; 3],
    color: [u8; 3],
}
#[derive(Default)]
pub(super) struct Mesh {
    faces: Vec<Face>,
    textures: Vec<Texture>,
    image_slots: std::collections::HashMap<usize, Option<usize>>,
    title: String,
    dimensions: Point,
    print_unit: Option<&'static str>,
    nodes: usize,
    skipped: usize,
}

fn uint(v: &Value) -> Result<usize> {
    v.as_u64()
        .and_then(|i| usize::try_from(i).ok())
        .context("Invalid GLB index or length")
}
fn offset(v: &Value) -> Result<usize> {
    if v.is_null() { Ok(0) } else { uint(v) }
}
fn vector<const N: usize>(v: &Value, default: [f32; N]) -> Result<[f32; N]> {
    if v.is_null() {
        return Ok(default);
    }
    let a: [f32; N] = v
        .as_array()
        .context("Expected a vector")?
        .iter()
        .map(|n| {
            n.as_f64()
                .map(|v| v as f32)
                .filter(|x| x.is_finite())
                .context("Non-finite coordinate")
        })
        .collect::<Result<Vec<_>>>()?
        .try_into()
        .ok()
        .context("Wrong vector length")?;
    Ok(a)
}
fn transform(node: &Value, parent: Matrix) -> Result<Matrix> {
    let local: Matrix = if !node["matrix"].is_null() {
        let flat = vector(&node["matrix"], [0.; 16])?;
        std::array::from_fn(|i| std::array::from_fn(|j| flat[4 * i + j]))
    } else {
        let [x, y, z, w] = vector(&node["rotation"], [0., 0., 0., 1.])?;
        let [a, b, c] = vector(&node["scale"], [1.; 3])?;
        let [tx, ty, tz] = vector(&node["translation"], [0.; 3])?;
        [
            [
                a * (1. - 2. * (y * y + z * z)),
                a * 2. * (x * y + w * z),
                a * 2. * (x * z - w * y),
                0.,
            ],
            [
                b * 2. * (x * y - w * z),
                b * (1. - 2. * (x * x + z * z)),
                b * 2. * (y * z + w * x),
                0.,
            ],
            [
                c * 2. * (x * z + w * y),
                c * 2. * (y * z - w * x),
                c * (1. - 2. * (x * x + y * y)),
                0.,
            ],
            [tx, ty, tz, 1.],
        ]
    };
    Ok(std::array::from_fn(|i| {
        std::array::from_fn(|j| (0..4).map(|k| parent[k][j] * local[i][k]).sum())
    }))
}
fn word(buf: &[u8]) -> u32 {
    u32::from_le_bytes(buf[..4].try_into().unwrap())
}
struct Access<'a> {
    bytes: &'a [u8],
    count: usize,
    stride: usize,
    width: usize,
}
impl<'a> Access<'a> {
    fn get(&self, i: usize) -> Result<&[u8]> {
        ensure!(i < self.count, "Triangle index out of range");
        Ok(&self.bytes[i * self.stride..][..self.width])
    }
    fn new(doc: &Value, data: &'a [u8], index: &Value, kind: &str) -> Result<Self> {
        let a = &doc["accessors"][uint(index)?];
        ensure!(a["sparse"].is_null(), "Sparse accessors are unsupported");
        let width = match (kind, a["type"].as_str(), a["componentType"].as_u64()) {
            ("position", Some("VEC3"), Some(5126)) => 12,
            ("uv", Some("VEC2"), Some(5126)) => 8,
            ("index", Some("SCALAR"), Some(5121)) => 1,
            ("index", Some("SCALAR"), Some(5123)) => 2,
            ("index", Some("SCALAR"), Some(5125)) => 4,
            _ => bail!("Unsupported or compressed vertex format"),
        };
        let view = &doc["bufferViews"][uint(&a["bufferView"])?];
        ensure!(
            uint(&view["buffer"])? == 0 && view["extensions"]["EXT_meshopt_compression"].is_null(),
            "Only embedded, uncompressed meshes are supported"
        );
        let count = uint(&a["count"])?;
        let stride = if view["byteStride"].is_null() {
            width
        } else {
            uint(&view["byteStride"])?
        };
        ensure!(
            count > 0 && (width..=252).contains(&stride),
            "Invalid accessor"
        );
        let bytes = data
            .get(offset(&view["byteOffset"])?..)
            .and_then(|b| b.get(..uint(&view["byteLength"]).ok()?))
            .and_then(|b| b.get(offset(&a["byteOffset"]).ok()?..))
            .context("Invalid buffer view")?;
        ensure!(
            bytes.len() >= width && (count - 1) <= (bytes.len() - width) / stride,
            "Truncated accessor"
        );
        Ok(Self {
            bytes,
            count,
            stride,
            width,
        })
    }
}
impl Mesh {
    fn visit(
        &mut self,
        doc: &Value,
        data: &[u8],
        n: usize,
        parent: Matrix,
        depth: usize,
    ) -> Result<()> {
        self.nodes += 1;
        ensure!(
            depth <= 64 && self.nodes <= 32768,
            "Node hierarchy too large or cyclic"
        );
        let node = doc["nodes"].get(n).context("Missing node")?;
        let matrix = transform(node, parent)?;
        if !node["mesh"].is_null() {
            let mesh = &doc["meshes"][uint(&node["mesh"])?];
            for p in mesh["primitives"]
                .as_array()
                .context("Missing primitives")?
            {
                if p["mode"].as_u64().unwrap_or(4) != 4
                    || !p["extensions"]["KHR_draco_mesh_compression"].is_null()
                {
                    self.skipped += 1;
                    ensure!(self.skipped <= 32768, "Too many unsupported primitives");
                    continue;
                }
                let pos = Access::new(doc, data, &p["attributes"]["POSITION"], "position")?;
                let indices = if p["indices"].is_null() {
                    None
                } else {
                    Some(Access::new(doc, data, &p["indices"], "index")?)
                };
                let count = indices.as_ref().map_or(pos.count, |a| a.count);
                ensure!(
                    count % 3 == 0 && count / 3 <= MAX_FACES - self.faces.len(),
                    "Invalid triangle count or over 600,000 triangles"
                );
                let base = if p["material"].is_null() {
                    [0.54, 0.74, 0.88, 1.]
                } else {
                    vector(
                        &doc["materials"][uint(&p["material"])?]["pbrMetallicRoughness"]["baseColorFactor"],
                        [0.77, 0.82, 0.87, 1.],
                    )?
                };
                let color = std::array::from_fn(|i| (255. * base[i].clamp(0., 1.).sqrt()) as u8);
                let texture = exchange::material(self, doc, data, p);
                for tri in (0..count).step_by(3) {
                    let mut uv = [[0.; 2]; 3];
                    let mut xyz = [[0.; 3]; 3];
                    for (j, pt) in xyz.iter_mut().enumerate() {
                        let i = if let Some(ref a) = indices {
                            let bytes = a.get(tri + j)?;
                            match a.width {
                                1 => bytes[0] as usize,
                                2 => u16::from_le_bytes(bytes.try_into().unwrap()) as usize,
                                _ => word(bytes) as usize,
                            }
                        } else {
                            tri + j
                        };
                        if let Some((_, coords)) = &texture {
                            let b = coords.get(i)?;
                            uv[j] = [f32::from_bits(word(b)), f32::from_bits(word(&b[4..]))];
                        }
                        let b = pos.get(i)?;
                        let v = [
                            f32::from_bits(word(b)),
                            f32::from_bits(word(&b[4..])),
                            f32::from_bits(word(&b[8..])),
                            1.,
                        ];
                        *pt = std::array::from_fn(|k| (0..4).map(|i| matrix[i][k] * v[i]).sum());
                        ensure!(
                            pt.iter().all(|x| x.is_finite() && x.abs() < 1e25),
                            "Invalid vertex"
                        );
                    }
                    self.faces.push(Face {
                        xyz,
                        color,
                        surface: texture.as_ref().map(|(id, _)| (*id, uv)),
                    });
                }
            }
        }
        if let Some(children) = node["children"].as_array() {
            for c in children {
                self.visit(doc, data, uint(c)?, matrix, depth + 1)?;
            }
        }
        Ok(())
    }
    fn fit(&mut self) -> Result<()> {
        ensure!(!self.faces.is_empty(), "No uncompressed triangles found");
        ensure!(self.faces.len() <= MAX_FACES, "Too many triangles");
        let mut min = [f32::MAX; 3];
        let mut max = [f32::MIN; 3];
        for p in self.faces.iter().flat_map(|f| f.xyz.iter()) {
            for i in 0..3 {
                ensure!(p[i].is_finite() && p[i].abs() < 1e25, "Invalid vertex");
                min[i] = min[i].min(p[i]);
                max[i] = max[i].max(p[i]);
            }
        }
        self.dimensions = std::array::from_fn(|i| max[i] - min[i]);
        let span = (0..3).map(|i| max[i] - min[i]).fold(0.0, f32::max);
        ensure!(span > 0. && span.is_normal(), "Degenerate mesh");
        for p in self.faces.iter_mut().flat_map(|f| f.xyz.iter_mut()) {
            for i in 0..3 {
                p[i] = (p[i] - (max[i] + min[i]) * 0.5) / span;
            }
        }
        Ok(())
    }
}
fn parse(bytes: &[u8]) -> Result<Mesh> {
    ensure!(
        bytes.len() >= 28
            && bytes.starts_with(b"glTF")
            && word(&bytes[4..]) == 2
            && word(&bytes[8..]) as usize == bytes.len(),
        "Expected a complete GLB 2.0 file"
    );
    let chunk = |start: usize, tag: &[u8; 4]| -> Result<&[u8]> {
        let b = bytes.get(start..).context("Missing chunk")?;
        ensure!(b.get(4..8) == Some(tag), "Required embedded chunk missing");
        b[8..].get(..word(b) as usize).context("Truncated chunk")
    };
    let json = chunk(12, b"JSON")?;
    ensure!(json.len() <= 4 * 1024 * 1024, "Mesh description too large");
    let doc: Value = serde_json::from_slice(json)?;
    let buffer = &doc["buffers"][0];
    ensure!(buffer["uri"].is_null(), "External buffers are disabled");
    let data = chunk(20 + json.len(), b"BIN\0")?
        .get(..uint(&buffer["byteLength"])?)
        .context("Invalid embedded buffer length")?;
    geometry(&doc, data)
}
fn geometry(doc: &Value, data: &[u8]) -> Result<Mesh> {
    let mut mesh = Mesh::default();
    let roots = doc["scenes"][offset(&doc["scene"])?]["nodes"]
        .as_array()
        .context("Missing scene nodes")?;
    for node in roots {
        mesh.visit(doc, data, uint(node)?, ID, 0)?;
    }
    mesh.fit()?;
    Ok(mesh)
}
pub(super) fn load(file: File, len: u64, disk: &std::path::Path, ext: &str) -> Result<Mesh> {
    ensure!(len <= MAX_SIZE, "File exceeds the 96 MiB preview limit");
    let mut bytes = Vec::new();
    file.take(MAX_SIZE + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 == len, "File changed during preview");
    let mut mesh = match ext {
        "glb" => parse(&bytes),
        "gltf" => exchange::gltf(&bytes, disk),
        "fbx" | "obj" => exchange::scene(&bytes, ext == "obj"),
        "stl" => exchange::stl(&bytes),
        "3mf" => print::parse(&bytes),
        "ply" => ply::parse(&bytes),
        "scn" | "res" => godot::parse(&bytes),
        _ => bail!("Unsupported model format"),
    }?;
    if ext == "stl" {
        mesh.print_unit = Some("file units");
    }
    if mesh.print_unit.is_some() {
        // Preserve source XYZ measurements, but make Z vertical in the viewport.
        for point in mesh.faces.iter_mut().flat_map(|f| f.xyz.iter_mut()) {
            let [x, y, z] = *point;
            *point = [x, z, -y];
        }
    }
    Ok(mesh)
}

const INITIAL: [f32; 3] = [-0.45, 0.24, 1.];
pub(super) struct View {
    mesh: Arc<Mesh>,
    pose: [f32; 3],
    requested: Option<[f32; 3]>,
    pending: Option<mpsc::Receiver<(egui::ColorImage, bool)>>,
    partial: bool,
    texture: Option<egui::TextureHandle>,
}
impl View {
    pub(super) fn new(mesh: Mesh) -> Self {
        Self {
            mesh: Arc::new(mesh),
            pose: INITIAL,
            requested: None,
            pending: None,
            partial: false,
            texture: None,
        }
    }
    pub(super) fn show(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            if !self.mesh.title.is_empty() {
                ui.strong(&self.mesh.title);
            }
            ui.weak(format!("{} triangles · static", self.mesh.faces.len()))
                .on_hover_text(
                    "Drag to rotate and scroll to zoom. Texture support varies by format.",
                );
            if self.mesh.skipped > 0 {
                ui.weak(format!("{} parts skipped", self.mesh.skipped));
            }
            if ui.small_button("−").clicked() {
                self.pose[2] = (self.pose[2] / 1.2).max(0.25);
            }
            if ui.small_button("+").clicked() {
                self.pose[2] = (self.pose[2] * 1.2).min(6.);
            }
            if ui.small_button("Reset").clicked() {
                self.pose = INITIAL;
            }
            ui.menu_button("View", |ui| {
                let right = std::f32::consts::FRAC_PI_2;
                for (name, yaw, pitch) in [
                    ("Front", 0., 0.),
                    ("Back", 2. * right, 0.),
                    ("Side", -right, 0.),
                    ("Top", 0., right),
                    ("Bottom", 0., -right),
                ] {
                    if ui.button(name).clicked() {
                        self.pose = [yaw, pitch, 1.];
                        ui.close_menu();
                    }
                }
            });
        });
        if let Some(unit) = self.mesh.print_unit {
            let [x, y, z] = self.mesh.dimensions;
            ui.small(format!("X {x:.2}  ×  Y {y:.2}  ×  Z {z:.2} {unit}"))
                .on_hover_text("Bounding box before rotation. STL has no built-in unit. Check the scale in your slicer.");
        }
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok((img, partial)) => {
                    self.partial = partial;
                    if let Some(t) = &mut self.texture {
                        t.set(img, egui::TextureOptions::LINEAR);
                    } else {
                        self.texture = Some(ui.ctx().load_texture(
                            "model-review",
                            img,
                            egui::TextureOptions::LINEAR,
                        ));
                    }
                    self.pending = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.pending = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if self.partial {
            ui.weak("Partial preview · zoom out to reduce overlapping triangles.");
        }
        let rect = ui.available_rect_before_wrap();
        let side = rect.width().min(rect.height()).max(1.);
        let area = egui::Rect::from_center_size(rect.center(), egui::vec2(side, side));
        let response = ui
            .allocate_rect(area, egui::Sense::click_and_drag())
            .on_hover_cursor(egui::CursorIcon::Grab)
            .on_hover_text("Drag to rotate · double-click to reset");
        if response.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0. {
                self.pose[2] = (self.pose[2] * (scroll * 0.004).exp()).clamp(0.25, 6.);
                ui.input_mut(|i| i.smooth_scroll_delta.y = 0.);
            }
        }
        if response.dragged() {
            let d = response.drag_delta();
            self.pose[0] += d.x * 0.012;
            self.pose[1] = (self.pose[1] + d.y * 0.012).clamp(-1.57, 1.57);
        }
        if response.double_clicked() {
            self.pose = INITIAL;
        }
        if self.pending.is_none() && self.requested != Some(self.pose) {
            let (tx, rx) = mpsc::channel();
            let pose = self.pose;
            let mesh = self.mesh.clone();
            let ctx = ui.ctx().clone();
            self.requested = Some(pose);
            self.pending = Some(rx);
            std::thread::spawn(move || {
                if tx.send(raster::render(&mesh, pose)).is_ok() {
                    ctx.request_repaint();
                }
            });
        }
        if let Some(texture) = &self.texture {
            ui.painter().image(
                texture.id(),
                area,
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                egui::Color32::WHITE,
            );
        } else {
            egui::Spinner::new().paint_at(
                ui,
                egui::Rect::from_center_size(area.center(), egui::vec2(22., 22.)),
            );
        }
    }
}
