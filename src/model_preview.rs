//! Workspace-relative model presentation. Only paths are recorded in chat.
use anyhow::{Context, Result, ensure};
use std::path::Path;
pub(crate) fn supported(ext: &str) -> bool {
    matches!(
        ext,
        "glb" | "gltf" | "fbx" | "obj" | "stl" | "3mf" | "ply" | "scn" | "res"
    )
}

pub(crate) fn is_model(path: &Path) -> bool {
    supported(&crate::documents::extension(path))
}
/// Only inert reader formats. HTML previews execute in a different surface
/// and must continue through their own checks.
pub(crate) fn reader_file(path: &Path) -> bool {
    matches!(
        crate::documents::extension(path).as_str(),
        "png"
            | "jpeg"
            | "jpg"
            | "gif"
            | "webp"
            | "svg"
            | "pdf"
            | "docx"
            | "xlsx"
            | "diagram"
            | "csv"
            | "txt"
            | "md"
            | "markdown"
            | "rtf"
            | "json"
            | "log"
            | "cfg"
            | "toml"
            | "yaml"
            | "yml"
            | "xml"
    )
}

pub(crate) fn visible(name: &str) -> bool {
    crate::bobbins::visible_file(name)
        && !name.chars().any(char::is_control)
        && !matches!(
            crate::documents::extension(Path::new(name)).as_str(),
            "kdbx" | "p12" | "env" | "keychain" | "keystore"
        )
        && !name.eq_ignore_ascii_case(crate::workcopy::MANIFEST)
}

pub(crate) fn present_file(root: &Path, raw: &str, expected: &Path) -> Result<String> {
    let path = validate(root, raw)?;
    ensure!(
        path == expected && reader_file(&path) && path.is_file(),
        "Choose an existing image, diagram or document in this working folder"
    );
    Ok(path
        .strip_prefix(root.canonicalize()?)?
        .to_str()
        .context("Expected a UTF-8 path")?
        .replace('\\', "/"))
}

/// Summarize direct children by folder. Only names, sizes and directory
/// entries are inspected, even when the model has full access.
pub(crate) fn discover(
    root: &Path,
    raw: &str,
    expected: &Path,
    allowed: fn(&str) -> bool,
) -> Result<String> {
    let start = validate(root, raw)?;
    ensure!(
        start == expected && start.is_dir(),
        "Choose a project folder"
    );
    let root = root.canonicalize()?;
    let mut pending = vec![start];
    let mut groups = std::collections::BTreeMap::new();
    let mut visited = 0;
    let mut partial = false;
    let timer = std::time::Instant::now();
    'walk: while let Some(folder) = pending.pop() {
        if folder.canonicalize().ok().as_ref() != Some(&folder) {
            partial = true;
            continue;
        }
        let Ok(entries) = folder.read_dir() else {
            partial = true;
            continue;
        };
        for item in entries {
            visited += 1;
            if visited > 100_000 || timer.elapsed().as_secs() >= 8 {
                partial = true;
                break 'walk;
            }
            let Ok(entry) = item else {
                partial = true;
                continue;
            };
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if !visible(&name) || !allowed(&name) {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                partial = true;
                continue;
            };
            if kind.is_symlink() {
                continue;
            }
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if !entry
                    .metadata()
                    .is_ok_and(|m| m.file_attributes() & 0x400 == 0)
                {
                    continue;
                }
            }
            if kind.is_dir() {
                if !matches!(name.as_str(), "node_modules" | "__pycache__") {
                    pending.push(entry.path());
                }
            } else if kind.is_file() && is_model(&entry.path()) {
                let relative = folder
                    .strip_prefix(&root)?
                    .to_string_lossy()
                    .replace('\\', "/");
                let key = if relative.is_empty() {
                    ".".into()
                } else {
                    relative
                };
                let count = groups.entry(key).or_insert(0usize);
                *count += 1;
                if groups.len() > 128 {
                    partial = true;
                    break 'walk;
                }
            }
        }
    }
    let mut result = format!(
        "{} supported 3D filenames{}. Direct counts by folder (use present_3d once per folder with up to 128 files).",
        groups.values().sum::<usize>(),
        if partial {
            " (partial scan, narrow the folder)"
        } else {
            ""
        }
    );
    for (folder, count) in groups {
        result.push_str(&format!("\n{}: {count}", serde_json::to_string(&folder)?));
    }
    Ok(result)
}
pub(crate) fn source_hint(ext: &str) -> Option<&'static str> {
    match ext {
        "uasset" | "umap" => {
            Some("Unreal package. Export a static mesh as GLB or FBX in Unreal Editor.")
        }
        "prefab" | "unity" => {
            Some("Unity scene or prefab. Choose its source mesh or export an FBX.")
        }
        "blend" => Some("Blender project. Export the selected objects as GLB or FBX."),
        "tscn" | "tres" => Some(
            "Godot source. For a 3D view, save an embedded binary scene or mesh, or export GLB.",
        ),
        _ => None,
    }
}

/// The instruction builder already lowercases the current request. Match names
/// as words so "community" and "object" don't offer a modeling tool.
pub(crate) fn requested(text: &str) -> bool {
    text.split(|c: char| !c.is_alphanumeric()).any(|word| {
        matches!(
            word,
            "3d" | "3mf"
                | "mesh"
                | "meshes"
                | "godot"
                | "unreal"
                | "unity"
                | "blender"
                | "stls"
                | "gltf"
                | "fbx"
                | "glb"
                | "obj"
                | "ply"
                | "stl"
                | "scn"
                | "res"
                | "uasset"
                | "prefab"
                | "umap"
                | "blend"
        )
    }) || [
        "3-d",
        "show the models",
        "show me the models",
        "show me those models",
        "view the models",
        "model viewer",
        "show the assets",
        "show me the assets",
        "printable model",
        "print file",
    ]
    .iter()
    .any(|term| text.contains(term))
}
pub(crate) fn validate(root: &Path, raw: &str) -> Result<std::path::PathBuf> {
    ensure!(
        raw.len() <= 1024
            && !raw.chars().any(char::is_control)
            && !raw.contains(':')
            && !raw
                .split(['\\', '/'])
                .any(|s| s != "." && (s.is_empty() || !visible(s))),
        "Use a relative model path inside the workspace"
    );
    let (path, inside) = crate::tools::resolve(root, raw)?;
    ensure!(
        inside
            && root.canonicalize()?.join(raw) == path
            && !crate::policy::protected(&path)
            && !crate::policy::protected(Path::new(raw)),
        "The model must be inside this workspace"
    );
    Ok(path)
}
pub(crate) fn present(root: &Path, raw: &str, expected: &Path) -> Result<Vec<String>> {
    let path = validate(root, raw)?;
    ensure!(path == expected, "The selected path changed");
    let root = root.canonicalize()?;
    let mut names = vec![];
    let mut add = |p: &Path| -> Result<()> {
        let name = p
            .strip_prefix(&root)?
            .to_str()
            .context("Expected a UTF-8 path")?
            .replace('\\', "/");
        ensure!(
            is_model(p),
            "Export a GLB, glTF, FBX, OBJ, PLY, 3MF or STL, or select a Godot mesh or scene"
        );
        ensure!(
            validate(&root, &name)? == p && p.is_file(),
            "Model unavailable"
        );
        ensure!(
            p.metadata()?.len() <= 96 * 1024 * 1024,
            "Each file must be at most 96 MiB"
        );
        names.push(name);
        ensure!(
            names.len() <= 128,
            "Choose a folder with up to 128 models or present one file"
        );
        Ok(())
    };
    if path.is_dir() {
        for (i, entry) in path.read_dir()?.enumerate() {
            ensure!(i < 4096, "Choose a smaller folder or one model");
            let entry = entry?;
            if entry.file_type()?.is_file()
                && is_model(&entry.path())
                && visible(&entry.file_name().to_string_lossy())
            {
                add(&entry.path())?;
            }
        }
    } else {
        if let Some(hint) = source_hint(&crate::documents::extension(&path)) {
            anyhow::bail!("{hint}");
        }
        add(&path)?;
    }
    ensure!(
        !names.is_empty(),
        "No supported models in this folder. Choose a subfolder containing exported files"
    );
    names.sort();
    Ok(names)
}

#[cfg(test)]
mod tests {
    #[test]
    fn observer_links_stay_in_visible_folders_and_do_not_launch_code() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        for raw in [
            ".ssh/secret.png",
            "../x",
            ".spindle/a",
            ".git/config",
            "C:/outside",
            "/tmp/out.glb",
            "dir/.hidden/x",
            "key.pem",
        ] {
            assert!(super::validate(&root, raw).is_err(), "{raw}");
        }
        for name in [
            "script.ps1",
            "page.html",
            "tool.exe",
            "db.kdbx",
            "shortcut.lnk",
        ] {
            let path = root.join(name);
            std::fs::write(&path, b"test")?;
            assert!(super::present_file(&root, name, &path).is_err());
        }
        let path = root.join("example.svg");
        std::fs::write(&path, "<svg/>")?;
        assert_eq!(crate::documents::read(&path)?.kind, "Diagram");
        assert!(super::present_file(&root, "example.svg", &root.join("different.svg")).is_err());
        Ok(())
    }

    #[test]
    fn offers_model_presentations_for_natural_requests() {
        for text in [
            "show me the stl",
            "open the fbx",
            "show me those models",
            "inspect kit.uasset",
            "game.prefab",
            "show the 3mf",
        ] {
            assert!(super::requested(text), "{text}");
        }
        assert!(!super::requested("community objects in the responses"));
    }
}
