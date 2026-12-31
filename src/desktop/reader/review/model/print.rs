//! Static 3MF build items. The archive stays in memory. Only the model XML is read.
use super::*;
use roxmltree::Node;
use std::collections::HashMap;

pub(super) fn parse(bytes: &[u8]) -> Result<Mesh> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))?;
    let i = zip
        .file_names()
        .position(|n| n.eq_ignore_ascii_case("3D/3dmodel.model"))
        .context("Expected a 3D/3dmodel.model part. Try exporting as STL.")?;
    let mut xml = String::new();
    let limit = 32 * 1024 * 1024;
    zip.by_index(i)?.take(limit + 1).read_to_string(&mut xml)?;
    ensure!(xml.len() <= limit as usize, "3MF model XML over 32 MiB");
    let doc = roxmltree::Document::parse_with_options(
        &xml,
        roxmltree::ParsingOptions {
            nodes_limit: 1_500_000,
            ..Default::default()
        },
    )?;
    let root = doc.root_element();
    ensure!(root.tag_name().name() == "model", "Invalid 3MF model part");
    let mut objects = HashMap::new();
    for object in root
        .descendants()
        .filter(|n| n.tag_name().name() == "object")
    {
        let id = object.attribute("id").context("Missing 3MF id")?;
        objects.insert(id, object);
    }
    let mut mesh = Mesh::default();
    let mut budget = 2_000_000usize;
    for node in root.descendants().filter(|n| n.tag_name().name() == "item") {
        visit(node, ID, 0, &objects, &mut mesh, &mut budget)?;
    }
    mesh.fit()?;
    mesh.print_unit = Some(match root.attribute("unit").unwrap_or("millimeter") {
        "millimeter" => "mm",
        "inch" => "in",
        "meter" => "m",
        "micron" => "µm",
        "centimeter" => "cm",
        "foot" => "ft",
        _ => "file units",
    });
    Ok(mesh)
}

fn visit<'a, 'b>(
    item: Node<'a, 'b>,
    parent: Matrix,
    depth: usize,
    objects: &HashMap<&str, Node<'a, 'b>>,
    mesh: &mut Mesh,
    budget: &mut usize,
) -> Result<()> {
    mesh.nodes += 1;
    ensure!(mesh.nodes <= 16384 && depth < 32, "3MF hierarchy too large");
    ensure!(
        !item.attributes().any(|a| a.name() == "path"),
        "External 3MF parts are not supported. Export as STL."
    );
    let object = objects
        .get(item.attribute("objectid").context("Missing 3MF item")?)
        .context("Missing 3MF object")?;
    let mut matrix = parent;
    if let Some(text) = item.attribute("transform") {
        let mut local = ID;
        let mut values = text.split_whitespace();
        for axis in &mut local {
            for x in &mut axis[..3] {
                *x = values.next().context("Short 3MF transform")?.parse()?;
            }
        }
        matrix = std::array::from_fn(|i| {
            std::array::from_fn(|j| (0..4).map(|k| parent[k][j] * local[i][k]).sum())
        });
    }
    let mut points = vec![];
    for n in object.descendants() {
        *budget = budget
            .checked_sub(1)
            .context("3MF instance budget exceeded")?;
        match n.tag_name().name() {
            "component" => visit(n, matrix, depth + 1, objects, mesh, budget)?,
            "vertex" => {
                let coord = |name| -> Result<f32> {
                    Ok(n.attribute(name).context("Missing coordinate")?.parse()?)
                };
                let p = [coord("x")?, coord("y")?, coord("z")?, 1.];
                points.push(std::array::from_fn(|j| {
                    (0..4).map(|i| matrix[i][j] * p[i]).sum::<f32>()
                }));
            }
            "triangle" => {
                ensure!(mesh.faces.len() < MAX_FACES, "Too many triangles");
                let point = |name| -> Result<Point> {
                    let index = n
                        .attribute(name)
                        .context("Missing vertex")?
                        .parse::<usize>()?;
                    points.get(index).copied().context("Invalid vertex")
                };
                mesh.faces.push(Face {
                    xyz: [point("v1")?, point("v2")?, point("v3")?],
                    color: [183, 205, 218],
                    surface: None,
                });
            }
            _ => {}
        }
    }
    Ok(())
}
