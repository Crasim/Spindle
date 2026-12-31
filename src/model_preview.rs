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
                .any(|s| s.is_empty() || s == ".." || s.starts_with('.') && s != "."),
        "Use a relative model path inside the workspace"
    );
    let (path, inside) = crate::tools::resolve(root, raw)?;
    ensure!(
        inside && !crate::policy::protected(&path) && !crate::policy::protected(Path::new(raw)),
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
                && !entry.file_name().to_string_lossy().starts_with('.')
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
