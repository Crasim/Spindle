//! Godot ArrayMesh and PackedScene inspection. Follow embedded references only.
use super::*;
mod binary;
use binary::{Resource, Val};

fn float(data: &[u8], i: usize) -> f32 {
    f32::from_bits(word(&data[4 * i..]))
}

pub(super) fn parse(data: &[u8]) -> Result<Mesh> {
    let decompressed;
    let (raw, base) = if let Some(d) = data.strip_prefix(b"RSCC") {
        decompressed = binary::decompress(d)?;
        (decompressed.as_slice(), 0)
    } else {
        (
            data.strip_prefix(b"RSRC")
                .context("Expected a Godot binary resource")?,
            4,
        )
    };
    let resources = binary::resources(raw, base)?;
    let root = resources.last().context("Empty Godot resource")?;
    let mut mesh = Mesh::default();
    let mut textures = std::collections::HashMap::new();
    let mut label = String::new();
    let mut append = |resource: &Resource, world| -> Result<()> {
        for surf in resource.props.field("_surfaces").list() {
            if surf.field("primitive").num() != 3 {
                mesh.skipped += 1;
                continue;
            }
            let material = surf.field("material").link(&resources);
            let mut texture = None;
            let mut base = [198, 213, 229];
            if let Some(mat) = material {
                let rgb = mat.props.field("albedo_color").data();
                if rgb.len() == 16 {
                    base = std::array::from_fn(|i| (255. * float(rgb, i).clamp(0., 1.)) as u8);
                }
                if let Some(image) = mat
                    .props
                    .field("albedo_texture")
                    .link(&resources)
                    .and_then(|t| t.props.field("image").link(&resources))
                {
                    let data = image.props.field("data");
                    let w = data.field("width").num();
                    let h = data.field("height").num();
                    let channels = match data.field("format").name() {
                        "RGB8" => 3,
                        "RGBA8" => 4,
                        _ => 0,
                    };
                    let bytes = data.field("data").data();
                    if channels > 0
                        && w > 0
                        && h > 0
                        && w <= 8192
                        && h <= 8192
                        && bytes.len() >= w * h * channels
                    {
                        texture = Some(*textures.entry(bytes.as_ptr()).or_insert_with(|| {
                            let id = mesh.textures.len();
                            mesh.textures.push(Texture {
                                pixels: bytes[..w * h * channels].to_vec(),
                                w,
                                h,
                                channels,
                            });
                            id
                        }));
                    }
                }
            }
            surface(&mut mesh, surf, world, base, texture)?;
        }
        Ok(())
    };
    if root.kind == "ArrayMesh" {
        append(root, ID)?;
    } else {
        let b = root.props.field("_bundled");
        let names = b.field("names").list();
        let values = b.field("variants").list();
        let mut nodes = b.field("nodes").data().chunks_exact(4);
        let mut next = || {
            nodes
                .next()
                .map(|x| word(x) as usize)
                .context("Incomplete scene hierarchy")
        };
        let mut parents = Vec::<(Matrix, bool)>::new();
        for _ in 0..b.field("node_count").num().min(32768) {
            let parent = next()?;
            next()?;
            next()?;
            let name = next()? & 0x3ffff;
            if parents.is_empty() {
                if let Some(v) = names.get(name) {
                    label = v.name().chars().take(72).collect();
                }
            }
            next()?;
            let (mut world, mut visible) = parents.get(parent).copied().unwrap_or((ID, true));
            let mut geometry = None;
            for _ in 0..next()? {
                let k = next()? & 0x3fff_ffff;
                let v = values.get(next()?).context("Invalid node value")?;
                match names.get(k).map(Val::name).unwrap_or_default() {
                    "mesh" => geometry = v.link(&resources),
                    "visible" if v.num() == 0 => visible = false,
                    // Exclude lower-detail replacements on top of the near mesh.
                    "visibility_range_begin" if matches!(v,Val::Float(x) if *x>0.) => {
                        visible = false
                    }
                    "transform" if v.data().len() == 48 => {
                        let mut local = ID;
                        for i in 0..3 {
                            for j in 0..3 {
                                local[j][i] = float(v.data(), 3 * i + j);
                            }
                            local[3][i] = float(v.data(), 9 + i);
                        }
                        world = std::array::from_fn(|i| {
                            std::array::from_fn(|j| (0..4).map(|k| world[k][j] * local[i][k]).sum())
                        });
                    }
                    _ => {}
                }
            }
            for _ in 0..next()? {
                next()?;
            }
            parents.push((world, visible));
            if visible && let Some(geo) = geometry {
                append(geo, world)?;
            }
        }
    }
    mesh.title = label;
    mesh.fit()?;
    Ok(mesh)
}

fn surface(
    mesh: &mut Mesh,
    surf: &Val,
    world: Matrix,
    base: [u8; 3],
    texture: Option<usize>,
) -> Result<()> {
    let count = surf.field("vertex_count").num();
    let flags = surf.field("format").num();
    let vertices = surf.field("vertex_data").data();
    ensure!(
        count > 0
            && count <= vertices.len() / 12
            && flags & 1 != 0
            && flags & ((1 << 25) | (1 << 29)) == 0,
        "Unsupported or compressed vertex layout"
    );
    let attr = surf.field("attribute_data").data();
    let stride = attr.len() / count;
    let colors = flags & 8 != 0 && stride >= 4;
    let uv_offset = if colors { 4 } else { 0 };
    let texture = texture.filter(|_| flags & 16 != 0 && stride >= uv_offset + 8);
    let indices = surf.field("index_data").data();
    let width = if count > 65536 { 4 } else { 2 };
    let n = if indices.is_empty() {
        count
    } else {
        surf.field("index_count").num()
    };
    ensure!(
        n % 3 == 0
            && n / 3 <= MAX_FACES - mesh.faces.len()
            && (indices.is_empty() || n <= indices.len() / width),
        "Invalid triangle count or mesh over limit"
    );
    for tri in (0..n).step_by(3) {
        let mut xyz = [[0.; 3]; 3];
        let mut uv = [[0.; 2]; 3];
        let mut rgb = [0u16; 3];
        for j in 0..3 {
            let at = tri + j;
            let i = if indices.is_empty() {
                at
            } else if width == 4 {
                word(&indices[at * 4..]) as usize
            } else {
                u16::from_le_bytes(indices[at * 2..at * 2 + 2].try_into()?) as usize
            };
            ensure!(i < count, "Invalid vertex index");
            xyz[j] = std::array::from_fn(|k| {
                world[3][k]
                    + (0..3)
                        .map(|a| world[a][k] * float(vertices, 3 * i + a))
                        .sum::<f32>()
            });
            let props = &attr[i * stride..];
            if colors {
                for k in 0..3 {
                    rgb[k] += props[k] as u16;
                }
            }
            if texture.is_some() {
                uv[j] = [float(&props[uv_offset..], 0), float(&props[uv_offset..], 1)];
            }
        }
        let color = if colors {
            rgb.map(|k| (k / 3) as u8)
        } else {
            base
        };
        mesh.faces.push(Face {
            xyz,
            color,
            surface: texture.map(|id| (id, uv)),
        });
    }
    Ok(())
}
