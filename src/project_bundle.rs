//! A project packed into one ZIP so another Spindle install can open it: the project's name,
//! description and instructions, its chats, and optionally the files in its folder.
//!
//! Layout: `spindle-project.json` (the manifest), `chats.json` (the conversations), and the
//! project's files under `files/`.

use crate::{
    projects::{self, Project},
    state::{Conversation, State},
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{self, Read, Seek, Write},
    path::{Path, PathBuf},
};

const FORMAT: &str = "spindle-project";
const MANIFEST: &str = "spindle-project.json";
const CHATS: &str = "chats.json";
const FILES: &str = "files/";
const MAX_MANIFEST: u64 = 64 * 1024;
const MAX_CHATS: u64 = 512 * 1024 * 1024;
/// Total size of the files an export may carry, before compression.
pub(crate) const MAX_FILES: u64 = 4 * 1024 * 1024 * 1024;
/// Folders that are rebuilt or private to one machine, never exported.
const SKIPPED: [&str; 8] = [".spindle", ".git", "target", "node_modules", ".venv", "venv", "__pycache__", ".pytest_cache"];

#[derive(Serialize, Deserialize)]
pub(crate) struct Manifest {
    format: String,
    version: u8,
    #[serde(default)]
    pub app_version: String,
    #[serde(default)]
    pub exported_at_utc: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub instructions: String,
    #[serde(default,skip_serializing_if="crate::requirements::List::is_empty")]
    pub requirements:crate::requirements::List,
    #[serde(default)]
    pub chats: usize,
    #[serde(default)]
    pub files: usize,
}

pub(crate) mod open_webui;

/// A project's chats as they travel: nothing that only makes sense on this machine.
pub(crate) fn chats(state: &State, project: &Path) -> Vec<Conversation> {
    let mut ids: Vec<u64> = std::iter::once(state.chat_id).chain(state.chats.keys().copied()).collect();
    ids.sort_unstable();
    ids.dedup();
    ids.into_iter()
        .filter_map(|id| {
            let (thread, history) = state.thread_data(id)?;
            if thread.project.as_deref() != Some(project) {
                return None;
            }
            let (goal, plan) = if id == state.chat_id {
                (state.goal.clone(), state.plan.clone())
            } else {
                let chat = &state.chats[&id];
                (chat.goal.clone(), chat.plan.clone())
            };
            let mut thread = thread.clone();
            thread.project = None;
            thread.forked_from = None;
            thread.note = None;
            thread.produced.clear();
            thread.sandbox_changes.clear();
            thread.unchecked.clear();
            thread.pending_steering.clear();
            Some(Conversation { thread, history: history.to_vec().into(), goal, plan })
        })
        .collect()
}

/// The files an export would carry, relative to the project folder, and their total size.
pub(crate) fn project_files(root: &Path) -> Result<(Vec<PathBuf>, u64)> {
    let entries = project_entries(root)?;
    let total = entries.iter().map(|(_, len)| len).sum();
    Ok((entries.into_iter().map(|(path, _)| path).collect(), total))
}

/// Share the walk and size information with local file audits without opening file contents.
pub(crate) fn project_entries(root: &Path) -> Result<Vec<(PathBuf, u64)>> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(PathBuf, u64)>) -> Result<()> {
        let mut entries: Vec<_> = fs::read_dir(dir)?.collect::<io::Result<_>>()?;
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let kind = entry.file_type()?;
            let path = entry.path();
            if kind.is_dir() {
                if !SKIPPED.iter().any(|s| entry.file_name() == *s) {
                    walk(root, &path, out)?;
                }
            } else if kind.is_file() {
                out.push((path.strip_prefix(root)?.to_owned(), entry.metadata()?.len()));
            }
        }
        Ok(())
    }
    let mut files = vec![];
    walk(root, root, &mut files)?;
    Ok(files)
}

fn zip_name(relative: &Path) -> Result<String> {
    let parts: Vec<_> = relative
        .components()
        .map(|c| match c {
            std::path::Component::Normal(s) => s.to_str().context("A file name isn't valid Unicode"),
            _ => bail!("Unexpected path in the project"),
        })
        .collect::<Result<_>>()?;
    Ok(format!("{FILES}{}", parts.join("/")))
}

/// Write the project to `out`. Returns the number of chats and files written.
pub(crate) fn export(
    project: &Project,
    chats: &[Conversation],
    with_files: bool,
    out: impl Write + Seek,
) -> Result<(usize, usize)> {
    let files = if with_files {
        let (files, total) = project_files(&project.path)?;
        ensure!(
            total <= MAX_FILES,
            "The project's files come to {} GB, over the 4 GB export limit. Export without files.",
            total / (1024 * 1024 * 1024)
        );
        files
    } else {
        vec![]
    };
    let mut zip = zip::ZipWriter::new(out);
    let deflate = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(true);
    let manifest = Manifest {
        format: FORMAT.into(),
        version: 1,
        app_version: crate::version().to_string(),
        exported_at_utc: chrono::Utc::now().to_rfc3339(),
        name: project.name.clone(),
        description: project.description.clone(),
        instructions: project.instructions.clone(),
        requirements: project.requirements.clone(),
        chats: chats.len(),
        files: files.len(),
    };
    zip.start_file(MANIFEST, deflate)?;
    serde_json::to_writer_pretty(&mut zip, &manifest)?;
    zip.start_file(CHATS, deflate)?;
    serde_json::to_writer(&mut zip, chats)?;
    for relative in &files {
        zip.start_file(zip_name(relative)?, deflate)?;
        let mut file = File::open(project.path.join(relative))
            .with_context(|| format!("Read {}", relative.display()))?;
        io::copy(&mut file, &mut zip)?;
    }
    zip.finish()?.flush()?;
    Ok((chats.len(), files.len()))
}

/// Export to a file next to where the user chose, written in full before it appears.
pub(crate) fn export_to(project: &Project, chats: &[Conversation], with_files: bool, path: &Path) -> Result<(usize, usize)> {
    let dir = path.parent().context("Choose a folder for the export")?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    let counts = export(project, chats, with_files, io::BufWriter::new(tmp.as_file_mut()))?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(counts)
}

/// A file name for the export: the project's name, kept safe for any file system.
pub(crate) fn file_name(project: &str) -> String {
    let clean: String = project
        .chars()
        .map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '-' } else { c })
        .collect();
    format!("{} - Spindle project.zip", clean.trim().trim_end_matches(['.', ' ']))
}

fn entry(zip: &mut zip::ZipArchive<File>, name: &str, max: u64) -> Result<Vec<u8>> {
    let mut file = zip.by_name(name).with_context(|| format!("This isn't a Spindle project export (no {name})"))?;
    ensure!(file.size() <= max, "{name} is too large");
    let mut bytes = vec![];
    file.by_ref().take(max + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= max, "{name} is too large");
    Ok(bytes)
}

fn open(archive: &Path) -> Result<zip::ZipArchive<File>> {
    zip::ZipArchive::new(File::open(archive).context("Could not open the project export")?)
        .context("This file isn't a ZIP project export")
}

/// What an export holds, read without unpacking it.
pub(crate) fn manifest(archive: &Path) -> Result<Manifest> {
    let manifest: Manifest = serde_json::from_slice(&entry(&mut open(archive)?, MANIFEST, MAX_MANIFEST)?)
        .context("This project export's manifest is damaged")?;
    ensure!(manifest.format == FORMAT, "This isn't a Spindle project export");
    ensure!(manifest.version == 1, "This project export is from a newer Spindle. Update Spindle to open it.");
    Ok(manifest)
}

/// The chats in an export, ready to be added to this install.
pub(crate) fn read_chats(archive: &Path) -> Result<Vec<Conversation>> {
    manifest(archive)?;
    serde_json::from_slice(&entry(&mut open(archive)?, CHATS, MAX_CHATS)?)
        .context("The chats in this project export are damaged")
}

/// Create the project in `folder` and copy in the export's files. Existing files are kept;
/// returns the project, the files written and the files left as they were.
pub(crate) fn unpack(archive: &Path, folder: &Path) -> Result<(Project, usize, usize)> {
    let manifest = manifest(archive)?;
    fs::create_dir_all(folder).context("Create the project folder")?;
    ensure!(
        projects::existing(folder)?.is_none(),
        "{} already holds a Spindle project. Choose another folder.",
        projects::display_path(folder)
    );
    let mut zip = open(archive)?;
    let (mut written, mut kept, mut total) = (0, 0, 0u64);
    for index in 0..zip.len() {
        let mut file = zip.by_index(index)?;
        let Some(relative) = file.name().strip_prefix(FILES).map(str::to_owned) else { continue };
        if file.is_dir() || relative.is_empty() {
            continue;
        }
        ensure!(!file.is_symlink(), "The export holds a link, which Spindle won't unpack");
        let safe = Path::new(&relative);
        ensure!(
            safe.components().all(|c| matches!(c, std::path::Component::Normal(_)))
                && !safe.components().next().is_some_and(|c| c.as_os_str() == ".spindle"),
            "The export holds a file outside the project: {relative}"
        );
        let size = file.size();
        total += size;
        ensure!(total <= MAX_FILES, "The export's files are larger than 4 GB");
        let target = folder.join(safe);
        if fs::symlink_metadata(&target).is_ok() {
            kept += 1;
            continue;
        }
        fs::create_dir_all(target.parent().context("Missing folder")?)?;
        let mut tmp = tempfile::NamedTempFile::new_in(target.parent().unwrap())?;
        let copied = io::copy(&mut file.by_ref().take(size + 1), tmp.as_file_mut())?;
        ensure!(copied == size, "{relative} is damaged in the export");
        tmp.persist_noclobber(&target).with_context(|| format!("Write {relative}"))?;
        written += 1;
    }
    let project = projects::create(folder, &manifest.name)?;
    let project = projects::update_with_tools(&project.path, &manifest.name, &manifest.description, &manifest.instructions,&manifest.requirements)?;
    projects::library(Some(&project))?;
    Ok((project, written, kept))
}

impl crate::engine::Engine {
    /// Add the chats from an unpacked export to the project in `folder`.
    pub(crate) fn import_project_chats(&mut self, archive: &Path, folder: &Path) -> Result<String> {
        let project = projects::existing(folder)?.context("The imported project's folder is missing")?;
        let chats = read_chats(archive)?;
        let count = chats.len();
        for mut chat in chats {
            chat.thread.project = Some(project.path.clone());
            // Imported archives cannot opt a project into automatic delegation.
            chat.thread.project_lead = false;
            chat.thread.model.clone_from(&self.state.model);
            self.state.serial += 1;
            self.state.insert_import(self.state.serial, chat);
        }
        Ok(format!(
            "Imported {} with {count} chat{}",
            project.name,
            if count == 1 { "" } else { "s" }
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ollama::Message;

    fn message(role: &str, content: &str) -> Message {
        serde_json::from_value(serde_json::json!({"role": role, "content": content})).unwrap()
    }

    #[test]
    fn a_project_travels_with_its_chats_and_files() {
        let home = tempfile::tempdir().unwrap();
        let source = home.path().join("source");
        fs::create_dir_all(source.join("docs")).unwrap();
        fs::create_dir_all(source.join("target/release")).unwrap();
        fs::write(source.join("docs/plan.md"), "the plan").unwrap();
        fs::write(source.join("target/release/big.bin"), "build output").unwrap();
        let project = projects::create(&source, "Garden").unwrap();
        let project = projects::update_with_tools(&project.path, "Garden", "Grow things", "Be brief",&[crate::requirements::Tool::Git].into()).unwrap();

        let mut state = State::default();
        let mut chat = Conversation::default();
        chat.thread.title = "Tomatoes".into();
        chat.thread.project = Some(project.path.clone());
        chat.thread.produced = vec!["local.png".into()];
        chat.history = vec![message("user", "When to plant?"), message("assistant", "Spring.")].into();
        state.chats.insert(7, chat);
        let helper = state.start_helper(7, 1, "fixture-model", "Check planting date").unwrap();
        state.finish_helper(&helper, crate::state::HelperStatus::Completed, "The ground should be warm".into(), crate::automation::now());
        let mut other = Conversation::default();
        other.thread.title = "Elsewhere".into();
        state.chats.insert(8, other);

        let chats = chats(&state, &project.path);
        assert_eq!(chats.len(), 1);
        assert!(chats[0].thread.project.is_none() && chats[0].thread.produced.is_empty());

        let archive = home.path().join(file_name("Garden"));
        assert_eq!(export_to(&project, &chats, true, &archive).unwrap(), (1, 1));
        let manifest = manifest(&archive).unwrap();
        assert_eq!((manifest.name.as_str(), manifest.instructions.as_str()), ("Garden", "Be brief"));
        assert_eq!(manifest.requirements,project.requirements);

        let dest = home.path().join("elsewhere");
        fs::create_dir_all(&dest).unwrap();
        fs::write(dest.join("keep.txt"), "mine").unwrap();
        let (imported, written, kept) = unpack(&archive, &dest).unwrap();
        assert_eq!((written, kept), (1, 0));
        assert_eq!(imported.description, "Grow things");
        assert_eq!(fs::read_to_string(dest.join("docs/plan.md")).unwrap(), "the plan");
        assert!(!dest.join("target").exists());
        assert_eq!(fs::read_to_string(dest.join("keep.txt")).unwrap(), "mine");
        assert!(unpack(&archive, &dest).is_err_and(|e| e.to_string().contains("already holds")));

        let read = read_chats(&archive).unwrap();
        assert_eq!(read[0].thread.title, "Tomatoes");
        assert_eq!(read[0].history.len(), 2);
        assert_eq!(read[0].thread.helper_runs, state.chats[&7].thread.helper_runs);
    }

    #[test]
    fn an_export_cannot_write_outside_its_project() {
        let home = tempfile::tempdir().unwrap();
        let archive = home.path().join("bad.zip");
        let mut zip = zip::ZipWriter::new(File::create(&archive).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file(MANIFEST, options).unwrap();
        zip.write_all(br#"{"format":"spindle-project","version":1,"name":"Bad"}"#).unwrap();
        zip.start_file(CHATS, options).unwrap();
        zip.write_all(b"[]").unwrap();
        zip.start_file("files/../escape.txt", options).unwrap();
        zip.write_all(b"x").unwrap();
        zip.finish().unwrap();
        let dest = home.path().join("dest");
        assert!(unpack(&archive, &dest).is_err());
        assert!(!home.path().join("escape.txt").exists());
        assert!(projects::existing(&dest).unwrap().is_none());
    }
}
