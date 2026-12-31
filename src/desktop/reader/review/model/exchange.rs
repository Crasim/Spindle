//! Interchange formats shared across game engines.
use super::*;
use std::path::Path;

// Decode embedded base color maps once per image. Missing texture files never
// block geometry, and a material path cannot cause an external fetch.
pub(super) fn material<'a>(
    mesh: &mut Mesh,
    doc: &Value,
    data: &'a [u8],
    p: &Value,
) -> Option<(usize, Access<'a>)> {
    let material =
        &doc["materials"][uint(&p["material"]).ok()?]["pbrMetallicRoughness"]["baseColorTexture"];
    let idx = uint(&material["index"]).ok()?;
    let image = uint(&doc["textures"][idx]["source"]).ok()?;
    let key = match offset(&material["texCoord"]).ok()? {
        0 => "TEXCOORD_0",
        1 => "TEXCOORD_1",
        _ => return None,
    };
    let uv = Access::new(doc, data, &p["attributes"][key], "uv").ok()?;
    if let Some(slot) = mesh.image_slots.get(&image) {
        return Some(((*slot)?, uv));
    }
    if mesh.image_slots.len() >= 16 {
        return None;
    }
    mesh.image_slots.insert(image, None);
    let view = &doc["bufferViews"][uint(&doc["images"][image]["bufferView"]).ok()?];
    if uint(&view["buffer"]).ok()? != 0 {
        return None;
    }
    let start = offset(&view["byteOffset"]).ok()?;
    let len = uint(&view["byteLength"]).ok()?;
    if len > 16 * 1024 * 1024 {
        return None;
    }
    let raw = data.get(start..)?.get(..len)?;
    let reader = image::ImageReader::new(std::io::Cursor::new(raw))
        .with_guessed_format()
        .ok()?;
    if !matches!(
        reader.format(),
        Some(image::ImageFormat::Png | image::ImageFormat::Jpeg)
    ) {
        return None;
    }
    let mut reader = reader;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(72 * 1024 * 1024);
    reader.limits(limits);
    let pixels = reader.decode().ok()?.thumbnail(1024, 1024).to_rgb8();
    let (w, h) = (pixels.width() as usize, pixels.height() as usize);
    if w == 0 || h == 0 {
        return None;
    }
    let id = mesh.textures.len();
    mesh.textures.push(Texture {
        pixels: pixels.into_raw(),
        w,
        h,
        channels: 3,
    });
    mesh.image_slots.insert(image, Some(id));
    Some((id, uv))
}

const DEFAULT: [u8; 3] = [183, 205, 218];

pub(super) fn scene(data: &[u8], obj: bool) -> Result<Mesh> {
    let allocator = || ufbx::AllocatorOpts {
        memory_limit: 128 * 1024 * 1024,
        ..Default::default()
    };
    let scene = ufbx::load_memory(
        data,
        ufbx::LoadOpts {
            file_format: if obj {
                ufbx::FileFormat::Obj
            } else {
                ufbx::FileFormat::Fbx
            },
            temp_allocator: allocator(),
            result_allocator: allocator(),
            load_external_files: false,
            ignore_embedded: true,
            ignore_animation: true,
            node_depth_limit: 128,
            target_axes: ufbx::axes_right_handed_y_up(),
            ..Default::default()
        },
    )
    .map_err(|e| anyhow::anyhow!("Invalid or oversized model ({:?})", e.type_))?;
    let mut mesh = Mesh::default();
    let mut ids = Vec::new();
    let mut budget = MAX_FACES * 2;
    for node in &scene.nodes {
        let Some(m) = node.mesh.as_ref() else {
            continue;
        };
        budget = budget.checked_sub(m.num_faces).context("Too many faces")?;
        ensure!(
            m.num_triangles <= MAX_FACES - mesh.faces.len() && m.max_face_triangles <= 8192,
            "Mesh exceeds preview limits"
        );
        for (i, face) in m.faces.iter().enumerate() {
            let n = ufbx::triangulate_face_vec(&mut ids, m, *face) as usize;
            let color = m
                .face_material
                .get(i)
                .and_then(|id| node.materials.get(*id as usize))
                .map(|mat| &mat.pbr.base_color)
                .filter(|m| m.has_value)
                .map(|m| {
                    [m.value_vec4.x, m.value_vec4.y, m.value_vec4.z]
                        .map(|v| (255. * v.clamp(0., 1.).sqrt()) as u8)
                })
                .unwrap_or(DEFAULT);
            for indices in ids[..3 * n].chunks_exact(3) {
                let mut xyz = [[0.; 3]; 3];
                for (k, index) in indices.iter().enumerate() {
                    let v = m
                        .vertex_position
                        .indices
                        .get(*index as usize)
                        .and_then(|j| m.vertex_position.values.get(*j as usize))
                        .context("Missing vertex")?;
                    let p = ufbx::transform_position(&node.geometry_to_world, *v);
                    xyz[k] = [p.x as f32, p.y as f32, p.z as f32];
                }
                mesh.faces.push(Face {
                    xyz,
                    color,
                    surface: None,
                });
            }
        }
    }
    mesh.fit()?;
    Ok(mesh)
}

pub(super) fn stl(bytes: &[u8]) -> Result<Mesh> {
    let mut mesh = Mesh::default();
    let mut add = |xyz| -> Result<()> {
        ensure!(mesh.faces.len() < MAX_FACES, "Too many STL triangles");
        mesh.faces.push(Face {
            xyz,
            color: DEFAULT,
            surface: None,
        });
        Ok(())
    };
    if bytes.len() >= 84 && (bytes.len() - 84) as u64 == 50 * u64::from(word(&bytes[80..])) {
        for record in bytes[84..].chunks_exact(50) {
            add(std::array::from_fn(|i| {
                std::array::from_fn(|j| f32::from_bits(word(&record[12 + i * 12 + j * 4..])))
            }))?;
        }
    } else {
        let mut xyz = [[0.; 3]; 3];
        let mut n = 0;
        for line in std::str::from_utf8(bytes)
            .context("Invalid binary STL")?
            .lines()
        {
            let mut fields = line.split_whitespace();
            if !fields
                .next()
                .is_some_and(|s| s.eq_ignore_ascii_case("vertex"))
            {
                continue;
            }
            for a in &mut xyz[n] {
                *a = fields.next().context("Invalid vertex")?.parse()?;
            }
            n += 1;
            if n == 3 {
                add(xyz)?;
                n = 0;
            }
        }
        ensure!(n == 0, "Incomplete STL face");
    }
    mesh.fit()?;
    Ok(mesh)
}

// A JSON glTF may keep geometry in a base64 data URI or in a companion
// file. Accept only an adjacent regular .bin, never URLs or directory traversal.
pub(super) fn gltf(bytes: &[u8], path: &Path) -> Result<Mesh> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let mut doc: Value = serde_json::from_slice(bytes)?;
    ensure!(doc["asset"]["version"] == "2.0", "Expected glTF 2.0");
    let mut data = vec![];
    let mut bases = vec![];
    for buffer in doc["buffers"].as_array().context("Missing buffers")? {
        let n = uint(&buffer["byteLength"])?;
        ensure!(
            n > 0 && n <= MAX_SIZE as usize - data.len() && bases.len() < 32,
            "Buffers exceed preview limit"
        );
        let uri = buffer["uri"].as_str().context("Missing buffer URI")?;
        bases.push((data.len(), n));
        if let Some(enc) = uri
            .strip_prefix("data:application/octet-stream;base64,")
            .or_else(|| uri.strip_prefix("data:application/gltf-buffer;base64,"))
        {
            ensure!(enc.len() <= n.div_ceil(3) * 4, "Oversized data URI");
            STANDARD.decode_vec(enc, &mut data)?;
        } else {
            ensure!(
                !uri.starts_with('.')
                    && !uri.contains(['/', '\\', ':', '?', '#', '%'])
                    && uri.to_ascii_lowercase().ends_with(".bin")
                    && !uri.chars().any(char::is_control),
                "Only adjacent .bin buffers are supported"
            );
            let bin = path.with_file_name(uri);
            let meta = bin
                .symlink_metadata()
                .context("Missing .bin file beside the glTF")?;
            ensure!(
                meta.is_file()
                    && meta.len() == n as u64
                    && !crate::policy::protected(&bin)
                    && bin.canonicalize()?.parent() == path.canonicalize()?.parent(),
                "Invalid glTF companion file"
            );
            File::open(bin)?.take(n as u64).read_to_end(&mut data)?;
        }
        ensure!(
            data.len() == bases.last().unwrap().0 + n,
            "Truncated buffer"
        );
    }
    for v in doc["bufferViews"].as_array_mut().context("Missing views")? {
        let &(start, size) = bases
            .get(uint(&v["buffer"])?)
            .context("Missing glTF buffer")?;
        let begin = offset(&v["byteOffset"])?;
        ensure!(
            begin <= size && uint(&v["byteLength"])? <= size - begin,
            "Invalid buffer view"
        );
        v["buffer"] = 0.into();
        v["byteOffset"] = (begin + start).into();
    }
    geometry(&doc, &data)
}
