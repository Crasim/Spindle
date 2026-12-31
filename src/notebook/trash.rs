//! Recoverable moves within a single library. Never follow a link or overwrite a new note.
use super::{Context, Path, PathBuf, Result, ensure, fs, markdown};
use std::time::SystemTime;

pub(crate) type Stamp = (SystemTime, u64);
pub(crate) const DIR: &str = ".spindle-trash";

pub(crate) fn stamp(path: &Path) -> Option<Stamp> {
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    Some((meta.modified().ok()?, meta.len()))
}

fn directory(parent: &Path, name: &std::ffi::OsStr, create: bool) -> Result<PathBuf> {
    let path = parent.join(name);
    if create && !path.try_exists()? {
        fs::create_dir(&path)?;
    }
    ensure!(
        path.symlink_metadata()?.is_dir() && path.canonicalize()? == path,
        "Notes folder changed or contains a link"
    );
    Ok(path)
}

pub(crate) fn list_root(root: &Path, trash: bool) -> Result<Option<PathBuf>> {
    if !trash {
        return Ok(Some(root.to_owned()));
    }
    if !root.join(DIR).try_exists()? {
        return Ok(None);
    }
    directory(root, DIR.as_ref(), false).map(Some)
}

fn checked(root: &Path, relative: &Path, create: bool) -> Result<PathBuf> {
    use std::path::Component;
    ensure!(
        markdown(relative)
            && relative
                .components()
                .all(|p| matches!(p,Component::Normal(n) if !n.to_string_lossy().starts_with('.'))),
        "Invalid Markdown note path"
    );
    let mut parent = root.to_owned();
    for part in relative.parent().context("Missing folder")?.iter() {
        parent = directory(&parent, part, create)?;
    }
    Ok(parent.join(relative.file_name().context("Missing note name")?))
}

pub(crate) fn move_one(
    root: &Path,
    relative: &Path,
    expected: Stamp,
    restore: bool,
    batch: &str,
) -> Result<()> {
    ensure!(root.canonicalize()? == root, "Notes folder has changed");
    let trash = directory(root, DIR.as_ref(), !restore)?;
    let (from, to) = if restore {
        let mut parts = relative.components();
        let prefix = parts
            .next()
            .context("Missing trash batch")?
            .as_os_str()
            .to_string_lossy();
        ensure!(prefix.starts_with("removed-"), "Unknown trash folder");
        (
            checked(&trash, relative, false)?,
            checked(root, parts.as_path(), true)?,
        )
    } else {
        (
            checked(root, relative, false)?,
            checked(&trash, &Path::new(batch).join(relative), true)?,
        )
    };
    ensure!(
        stamp(&from) == Some(expected) && from.canonicalize()? == from,
        "Note changed. Refresh and select it again."
    );
    ensure!(!to.try_exists()?, "A note with this name already exists");
    // Both paths live on the same volume. Preserve content, timestamps, and permissions.
    // A hard link is an atomic no-clobber operation, even if another editor races a restore.
    if let Err(error) = fs::hard_link(&from, &to) {
        // Removable drives and some Android volumes lack hard links. Stage a private
        // copy and publish exclusively. Keep the source if any step fails.
        ensure!(
            error.kind() != std::io::ErrorKind::AlreadyExists,
            "A note with this name already exists"
        );
        let file = fs::File::open(&from)?;
        let meta = file.metadata()?;
        let mut staged = tempfile::NamedTempFile::new_in(to.parent().unwrap())?;
        let copied = std::io::copy(&mut &file, &mut staged)?;
        ensure!(
            copied == expected.1 && stamp(&from) == Some(expected),
            "Note changed during the move"
        );
        staged.as_file().set_modified(meta.modified()?)?;
        staged.as_file().sync_all()?;
        staged
            .persist_noclobber(&to)
            .context("Could not safely move the note on this filesystem")?;
    }
    ensure!(
        stamp(&from) == Some(expected) && stamp(&to) == Some(expected),
        "Note changed during the move. Both copies were kept."
    );
    fs::remove_file(&from)
        .context("Both copies were kept because the source could not be removed")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn trash_is_reversible_scoped_and_excluded_from_lists() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().canonicalize()?;
        let name = Path::new("sub/✨ 東京.md");
        let path = root.join(name);
        fs::create_dir(root.join("sub"))?;
        fs::write(&path, "hello")?;
        let original = stamp(&path).unwrap();
        assert!(
            move_one(
                &root,
                Path::new("../unsafe.md"),
                original,
                false,
                "removed-1"
            )
            .is_err()
        );
        fs::write(&path, "new content")?;
        assert!(move_one(&root, name, original, false, "removed-1").is_err());
        let latest = stamp(&path).unwrap();
        move_one(&root, name, latest, false, "removed-1")?;
        assert!(super::super::list(&root)?.is_empty());
        let removed = Path::new("removed-1").join(name);
        assert_eq!(
            super::super::list(&list_root(&root, true)?.unwrap())?,
            [removed.clone()]
        );
        fs::write(&path, "keep")?;
        assert!(move_one(&root, &removed, latest, true, "").is_err());
        assert_eq!(fs::read_to_string(&path)?, "keep");
        fs::rename(&path, root.join("keep.md"))?;
        move_one(&root, &removed, latest, true, "")?;
        assert_eq!(fs::read_to_string(path)?, "new content");
        Ok(())
    }
}
