use super::*;

#[test]
fn print_dimensions_and_3mf_instances() -> Result<()> {
    use std::io::{Cursor, Write};
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    archive.start_file("3D/3dmodel.model", zip::write::SimpleFileOptions::default())?;
    archive.write_all(br#"<model unit="millimeter"><resources><object id="1"><mesh>
        <vertices><vertex x="0" y="0" z="0"/><vertex x="8" y="0" z="0"/><vertex x="0" y="5" z="7"/></vertices>
        <triangles><triangle v1="0" v2="1" v3="2"/></triangles></mesh></object>
        <object id="2"><components><component objectid="1" transform="1 0 0 0 1 0 0 0 1 10 0 0"/></components></object>
        </resources><build><item objectid="1"/><item objectid="2"/></build></model>"#)?;
    let mesh = print::parse(&archive.finish()?.into_inner())?;
    assert_eq!(mesh.dimensions, [18., 5., 7.]);
    assert_eq!(mesh.print_unit, Some("mm"));
    let mut bytes = vec![0u8; 84 + 50];
    bytes[80] = 1;
    for (i, value) in [(108, 12f32), (124, 5.), (128, 3.)] {
        bytes[i..i + 4].copy_from_slice(&value.to_le_bytes());
    }
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("print.stl");
    std::fs::write(&path, &bytes)?;
    let model = load(File::open(&path)?, bytes.len() as u64, &path, "stl")?;
    assert_eq!(model.print_unit, Some("file units"));
    assert_eq!(model.dimensions, [12., 5., 3.]);
    assert_eq!(model.faces[0].xyz[2][1], 3. / 24.);
    Ok(())
}

#[test]
fn interchange_meshes_and_godot_bounds() -> Result<()> {
    let obj = b"v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nf 1 2 3 4\n";
    assert_eq!(exchange::scene(obj, true)?.faces.len(), 2);
    let ascii=b"solid model\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid model";
    assert_eq!(exchange::stl(ascii)?.faces.len(), 1);
    for raw in [
        b"RSCC".as_slice(),
        b"RSRC",
        b"RSCC\x02\0\0\0\0\x10\0\0\xff\xff\xff\xff",
    ] {
        assert!(godot::parse(raw).is_err());
    }
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("external.bin"), b"1234")?;
    for uri in [
        "../external.bin",
        "https://example.com/a.bin",
        "/external.bin",
        "temp.exe",
    ] {
        let bad =
            serde_json::json!({"asset":{"version":"2.0"},"buffers":[{"uri":uri,"byteLength":4}]});
        assert!(
            exchange::gltf(
                &serde_json::to_vec(&bad)?,
                &dir.path().join("internal/mesh.gltf")
            )
            .is_err()
        );
    }
    Ok(())
}

#[test]
#[ignore = "Read local model fixtures and optionally save diagnostic renders"]
fn local_model_renders() -> Result<()> {
    use std::path::PathBuf;
    let root = PathBuf::from(std::env::var("SPINDLE_MODEL_ROOT")?);
    let output = std::env::var_os("SPINDLE_MODEL_RENDERS").map(PathBuf::from);
    let library = crate::desktop::side_tabs::Library::fixture(&root)?;
    let all = library.review_paths(&root, true);
    let mut totals = std::collections::BTreeMap::new();
    let mut textured = 0;
    let mut triangles = 0usize;
    for p in all.iter().filter(|p| crate::model_preview::is_model(p)) {
        let ext = crate::documents::extension(p);
        let mesh = load(File::open(p)?, p.metadata()?.len(), p, &ext)
            .with_context(|| format!("Opening {p:?}"))?;
        triangles += mesh.faces.len();
        if !mesh.textures.is_empty() {
            textured += 1;
        }
        let (img, partial) = raster::render(&mesh, INITIAL);
        let filled = img.pixels.iter().filter(|p| p.a() > 0).count();
        ensure!(
            !partial && filled > 25,
            "Empty or incomplete preview of {p:?}"
        );
        *totals.entry(ext.clone()).or_insert(0) += 1;
        if let Some(out) = &output {
            let raw: Vec<u8> = img.pixels.iter().flat_map(|px| px.to_array()).collect();
            let mut name = p.file_name().unwrap().to_owned();
            name.push(".png");
            image::save_buffer(
                out.join(name),
                &raw,
                img.size[0] as u32,
                img.size[1] as u32,
                image::ColorType::Rgba8,
            )?;
        }
    }
    ensure!(!totals.is_empty(), "No test models");
    println!("{totals:?} · {triangles} triangles · {textured} textured models");
    Ok(())
}
fn triangle(index: u16) -> Vec<u8> {
    let mut json=serde_json::to_vec(&serde_json::json!({
        "asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],
        "nodes":[{"translation":[4,8,3],"children":[1]},{"mesh":0,"scale":[2,1,1]}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":0},"indices":1,"material":0}]}],
        "materials":[{"pbrMetallicRoughness":{"baseColorFactor":[1,0,0,1]}}],
        "buffers":[{"byteLength":54}],
        "bufferViews":[{"buffer":0,"byteLength":48,"byteStride":16},{"buffer":0,"byteOffset":48,"byteLength":6}],
        "accessors":[{"bufferView":0,"count":3,"type":"VEC3","componentType":5126},
            {"bufferView":1,"count":3,"type":"SCALAR","componentType":5123}]
    })).unwrap();
    while json.len() % 4 != 0 {
        json.push(b' ');
    }
    let mut data = Vec::new();
    for v in [0f32, 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0.] {
        data.extend_from_slice(&v.to_le_bytes());
    }
    for v in [0u16, 1, index, 0] {
        data.extend_from_slice(&v.to_le_bytes());
    }
    let mut bytes = b"glTF".to_vec();
    for n in [
        2u32,
        (28 + json.len() + data.len()) as u32,
        json.len() as u32,
    ] {
        bytes.extend_from_slice(&n.to_le_bytes());
    }
    bytes.extend_from_slice(b"JSON");
    bytes.extend(json);
    bytes.extend_from_slice(&(data.len() as u32).to_le_bytes());
    bytes.extend_from_slice(b"BIN\0");
    bytes.extend(data);
    bytes
}

#[test]
fn decodes_transformed_interleaved_triangle_and_renders_visible_pixels() {
    let bytes = triangle(2);
    let mesh = parse(&bytes).unwrap();
    assert_eq!(mesh.faces.len(), 1);
    assert_eq!(mesh.faces[0].xyz[0], [-0.5, -0.25, 0.]);
    let (front, partial) = raster::render(&mesh, [0., 0., 1.]);
    assert!(!partial);
    assert!(
        front
            .pixels
            .iter()
            .filter(|p| p.r() > 0 && p.g() == 0)
            .count()
            > 5000
    );
    let (rotated, _) = raster::render(&mesh, [1.25, 0., 1.]);
    assert_ne!(front.pixels, rotated.pixels);
    assert!(parse(&triangle(7)).is_err());
    assert!(parse(&bytes[..bytes.len() - 1]).is_err());
    assert!(parse(b"glTF").is_err());
}
#[test]
fn model_cycle_recovers_after_a_bad_file() -> Result<()> {
    use super::super::{Content, Review, read};
    let temp = tempfile::tempdir()?;
    let files = [
        "item.glb",
        "debug.log",
        "model.GLB",
        "model.cfg",
        "third.glb",
    ]
    .map(|name| temp.path().join(name));
    std::fs::write(&files[0], triangle(2))?;
    std::fs::write(&files[2], triangle(99))?;
    std::fs::write(&files[4], triangle(2))?;
    let mut deck = Review::default();
    deck.select(files.to_vec(), &files[0], None);
    assert_eq!(deck.position(), (0, 3));
    for good in [true, false, true, true] {
        let path = deck.current().unwrap();
        assert_eq!(
            matches!(
                read(path, Some(path), None, Some(temp.path())),
                Ok(Content::Model(_))
            ),
            good
        );
        deck.step(true);
    }
    Ok(())
}
