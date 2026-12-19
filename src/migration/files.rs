//! A file inventory is separate from transcript discovery. Only explicitly
//! selected directories can be read. Revalidate each path and digest on copy.
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    time::SystemTime,
};

#[derive(Default)]
pub struct Files {
    pub entries: Vec<Item>,
    pub skipped: usize,
    pub total: u64,
    roots: Vec<PathBuf>,
}

pub struct Item {
    pub relative: PathBuf,
    source: Source,
    hash: [u8; 32],
}
enum Source {
    Disk(PathBuf, u64, SystemTime),
    Text(String),
}

fn linked(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    meta.is_symlink()
}
pub(super) fn regular(p: &Path) -> Result<bool> {
    let m = fs::symlink_metadata(p)?;
    Ok(m.is_file() && !linked(&m))
}

fn excluded(name: &str) -> bool {
    let key = name.to_ascii_lowercase();
    let ext = key.split('.').next().unwrap_or_default();
    name.is_empty()
        || name.ends_with(['.', ' '])
        || name.contains([':', '/', '\\'])
        || name.chars().any(char::is_control)
        || matches!(ext, "nul" | "aux" | "con" | "prn" | "conin$" | "conout$")
        || ((ext.starts_with("com") || ext.starts_with("lpt")) && ext.len() == 4)
        || matches!(
            key.as_str(),
            ".git"
                | ".svn"
                | ".hg"
                | ".spindle"
                | ".ssh"
                | ".aws"
                | ".gnupg"
                | ".kube"
                | ".azure"
                | ".docker"
                | ".npmrc"
                | ".netrc"
                | ".pypirc"
                | ".git-credentials"
                | ".codex"
                | ".claude"
                | ".opencode"
                | ".hermes"
                | ".openclaw"
                | "auth.json"
                | "auth-profiles.json"
                | "credentials.json"
                | "secrets.json"
                | "tokens.json"
                | "cookies.txt"
                | "state.db"
                | "opencode.db"
                | "node_modules"
                | "target"
                | "__pycache__"
                | ".pytest_cache"
                | ".venv"
                | "venv"
        )
        || key.starts_with(".env")
        || key.starts_with("id_rsa")
        || key.starts_with("id_ed25519")
        || key.contains(".kdb")
        || key.contains(".keyx")
        || [
            ".key", ".pem", ".pfx", ".p12", ".ppk", ".keyfile", ".lnk", ".url", ".jks",
        ]
        .iter()
        .any(|x| key.ends_with(x))
}

fn digest(reader: impl Read, limit: u64, mut out: impl Write) -> Result<[u8; 32]> {
    let mut input = reader.take(limit.saturating_add(1));
    let mut hash = ring::digest::Context::new(&ring::digest::SHA256);
    let mut buf = [0u8; 65536];
    let mut size = 0;
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        out.write_all(&buf[..n])?;
        size += n as u64;
    }
    ensure!(size == limit, "Source changed. Review the files again.");
    Ok(hash.finish().as_ref().try_into().unwrap())
}

fn check_tree(root: &Path, relative: &Path, directory: bool) -> Result<PathBuf> {
    let mut at = root.to_owned();
    for p in relative.components() {
        ensure!(matches!(p, Component::Normal(_)), "Invalid file path");
        at.push(p);
        if directory {
            match fs::create_dir(&at) {
                Ok(()) => (),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
                Err(e) => return Err(e.into()),
            }
        }
        ensure!(
            !linked(&fs::symlink_metadata(&at)?) && at.canonicalize()? == at,
            "Linked paths cannot be imported"
        );
    }
    Ok(at)
}

impl Files {
    pub fn inspect(roots: &[PathBuf]) -> Result<Self> {
        let mut files = Self::default();
        for path in roots {
            let meta = fs::symlink_metadata(path)?;
            ensure!(
                path.is_absolute() && meta.is_dir() && !linked(&meta),
                "Choose a regular folder"
            );
            let root = path.canonicalize()?;
            ensure!(
                root.parent().is_some()
                    && !excluded(&root.file_name().unwrap_or_default().to_string_lossy()),
                "Choose a project folder"
            );
            if files.roots.contains(&root) {
                continue;
            }
            files.walk(&root, &root, 0)?;
            files.roots.push(root);
        }
        Ok(files)
    }
    fn reserve(&mut self, bytes: u64) -> Result<()> {
        ensure!(
            self.entries.len() < 100000 && bytes <= crate::project_bundle::MAX_FILES - self.total,
            "Choose fewer folders. Import supports 100,000 files and 4 GiB at once."
        );
        self.total += bytes;
        Ok(())
    }
    fn walk(&mut self, root: &Path, dir: &Path, depth: u32) -> Result<()> {
        ensure!(depth < 100, "The project folder tree is too deep");
        let mut entries = fs::read_dir(dir)?.collect::<io::Result<Vec<_>>>()?;
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let path = e.path();
            let meta = fs::symlink_metadata(&path)?;
            if linked(&meta)
                || excluded(&e.file_name().to_string_lossy())
                || !(meta.is_file() || meta.is_dir())
            {
                self.skipped += 1;
            } else if meta.is_dir() {
                self.walk(root, &path, depth + 1)?;
            } else {
                self.reserve(meta.len())?;
                let relative = path.strip_prefix(root)?.to_owned();
                let hash = digest(fs::File::open(&path)?, meta.len(), io::sink())?;
                self.entries.push(Item {
                    relative,
                    source: Source::Disk(root.into(), meta.len(), meta.modified()?),
                    hash,
                });
            }
        }
        Ok(())
    }
    pub fn reference(&mut self, name: &str, text: &str) -> Result<()> {
        self.reserve(text.len() as u64)?;
        let stem: String = name
            .chars()
            .take(100)
            .map(|c| {
                if c.is_alphanumeric() || "-_.".contains(c) {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        let relative = PathBuf::from("Imported references").join(format!("Note - {stem}.txt"));
        self.entries.push(Item {
            relative,
            source: Source::Text(text.into()),
            hash: crate::sync::core::sha256(text.as_bytes()),
        });
        Ok(())
    }
    pub fn check_destination(&self, dest: &Path) -> Result<()> {
        let ancestor = dest
            .ancestors()
            .find(|p| p.exists())
            .context("Missing destination parent")?;
        ensure!(
            !linked(&fs::symlink_metadata(ancestor)?),
            "Choose a destination without a link"
        );
        let actual = ancestor.canonicalize()?.join(dest.strip_prefix(ancestor)?);
        for src in &self.roots {
            ensure!(
                !actual.starts_with(src) && !src.starts_with(&actual),
                "Keep original and destination folders separate"
            );
        }
        Ok(())
    }
    pub fn copy_into(&self, root: &Path) -> Result<(usize, usize)> {
        let mut added = 0;
        for item in &self.entries {
            let dir = check_tree(root, item.relative.parent().unwrap(), true)?;
            let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
            let hash = match &item.source {
                Source::Text(text) => digest(text.as_bytes(), text.len() as u64, &mut tmp)?,
                Source::Disk(base, size, modified) => {
                    ensure!(base.canonicalize()? == *base, "Source folder moved");
                    let path = check_tree(base, &item.relative, false)?;
                    let meta = fs::symlink_metadata(&path)?;
                    ensure!(
                        meta.is_file() && meta.modified()? == *modified && meta.len() == *size,
                        "Source changed. Review files again."
                    );
                    digest(fs::File::open(path)?, *size, &mut tmp)?
                }
            };
            ensure!(
                hash == item.hash,
                "File changed since preview. Review files again."
            );
            let len = tmp.as_file().metadata()?.len();
            let original = root.join(&item.relative);
            let mut target = original.clone();
            let mut suffix = 1;
            while let Ok(meta) = fs::symlink_metadata(&target) {
                if meta.is_file()
                    && !linked(&meta)
                    && meta.len() == len
                    && digest(fs::File::open(&target)?, len, io::sink())? == hash
                {
                    break;
                }
                suffix += 1;
                if suffix > 10000 {
                    bail!("Too many files with the same name")
                }
                let ext = original
                    .extension()
                    .map(|e| format!(".{}", e.to_string_lossy()))
                    .unwrap_or_default();
                target = dir.join(format!(
                    "{} (import {suffix}){ext}",
                    original.file_stem().unwrap().to_string_lossy()
                ));
            }
            if !target.try_exists()? {
                tmp.as_file().sync_all()?;
                tmp.persist_noclobber(&target)?;
                added += 1;
            }
        }
        Ok((added, self.entries.len() - added))
    }
}
