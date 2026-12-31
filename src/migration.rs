//! Migration boundary. A foreign path, model or instruction is never executable.
//! Only an in-memory, reviewed ticket can attach the imported conversations.
use crate::{
    conversation_import,
    project_usage::Imported,
    projects,
    state::{Conversation, State},
};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::{Read, Write},
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Arc, Mutex},
};

mod files;
#[cfg(test)]
mod tests;
pub(crate) use files::Files;

pub const SOURCES: &[(&str, &str)] = &[
    ("codex", "Codex"),
    ("claude-code", "Claude Code"),
    ("claude", "Claude export"),
    ("openai", "OpenAI / ChatGPT"),
    ("openclaw", "OpenClaw"),
    ("hermes", "Hermes"),
    ("opencode", "OpenCode"),
    ("open-webui", "Open WebUI"),
    ("transfer", "Spindle transfer"),
];

const LIMIT: u64 = 256 * 1024 * 1024;
#[derive(Deserialize)]
pub struct Inventory {
    format: String,
    version: u32,
    pub groups: Vec<Group>,
    #[serde(default)]
    pub notes: Vec<Reference>,
    #[serde(default)]
    pub skipped: BTreeMap<String, usize>,
}
#[derive(Deserialize)]
pub struct Group {
    pub name: String,
    #[serde(default)]
    pub folder: String,
    pub chats: Vec<Chat>,
}
#[derive(Deserialize)]
pub struct Reference {
    pub name: String,
    pub text: String,
}
#[derive(Deserialize)]
pub struct Chat {
    #[serde(skip)]
    native: Option<crate::state::ThreadInfo>,
    pub origin: String,
    pub title: String,
    #[serde(default)]
    pub archived: bool,
    pub messages: Vec<Line>,
    #[serde(default)]
    usage: Imported,
    #[serde(default)]
    pub model: String,
}
#[derive(Deserialize)]
pub struct Line {
    pub role: String,
    pub content: String,
}

fn valid_label(value: &str, limit: usize) -> bool {
    value.len() <= limit && !value.chars().any(char::is_control)
}
fn parse(data: &[u8]) -> Result<Inventory> {
    ensure!(
        data.len() as u64 <= LIMIT,
        "Split this transfer into smaller projects (256 MiB maximum)"
    );
    let book: Inventory = serde_json::from_slice(data).context("Invalid harness transfer")?;
    ensure!(
        book.format == "spindle-harness" && book.version == 1,
        "Unsupported harness transfer"
    );
    ensure!(
        !book.groups.is_empty(),
        "No conversations found. Check the selected harness and its export format."
    );
    for g in &book.groups {
        ensure!(
            valid_label(&g.name, 512) && valid_label(&g.folder, 4096) && !g.chats.is_empty(),
            "Invalid project"
        );
        for chat in &g.chats {
            let (kind, id) = chat
                .origin
                .split_once(':')
                .context("Missing conversation source")?;
            ensure!(
                SOURCES
                    .iter()
                    .any(|(k, _)| *k == kind && kind != "transfer")
                    && !id.is_empty()
                    && valid_label(id, 150)
                    && chat.origin.len() <= 150
                    && valid_label(&chat.title, 512)
                    && valid_label(&chat.model, 1024),
                "Invalid source identity"
            );
            ensure!(
                chat.messages
                    .iter()
                    .all(|m| matches!(m.role.as_str(), "user" | "assistant"))
                    && chat
                        .messages
                        .iter()
                        .any(|m| m.role == "user" && !m.content.trim().is_empty()),
                "Invalid conversation roles"
            );
        }
    }
    ensure!(
        book.notes
            .iter()
            .all(|n| valid_label(&n.name, 1024) && n.text.len() <= 1024 * 1024),
        "Invalid reference"
    );
    Ok(book)
}

pub(crate) fn interpreter() -> Option<PathBuf> {
    // Don't search the current folder, PATH or project-configured Python environments.
    let home = crate::runtime::folder().join("python");
    let python = home.join(if cfg!(windows) {
        "python.exe"
    } else {
        "bin/python3"
    });
    if python.is_absolute() && python.is_file() && home.join(".spindle-verified").is_file() {
        return Some(python);
    }
    #[cfg(windows)]
    {
        let programs = PathBuf::from(std::env::var_os("ProgramFiles")?);
        (11..=15)
            .rev()
            .map(|minor| programs.join(format!("Python3{minor}")).join("python.exe"))
            .find(|p| p.is_absolute() && p.is_file())
    }
    #[cfg(not(windows))]
    {
        let path = PathBuf::from("/usr/bin/python3");
        path.is_file().then_some(path)
    }
}

pub fn inspect(sources: &[(String, PathBuf)], notes: bool) -> Result<Inventory> {
    ensure!(!sources.is_empty(), "Choose a source");
    if sources.iter().any(|(k, _)| k == "transfer") {
        ensure!(sources.len() == 1, "Open a transfer on its own");
        let path = &sources[0].1;
        ensure!(
            path.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
                && files::regular(path)?,
            "Choose a .json transfer"
        );
        let mut bytes = Vec::new();
        fs::File::open(path)?
            .take(LIMIT + 1)
            .read_to_end(&mut bytes)?;
        return parse(&bytes);
    }
    if sources.iter().any(|(kind, _)| kind == "open-webui") {
        let other: Vec<_> = sources
            .iter()
            .filter(|(kind, _)| kind != "open-webui")
            .cloned()
            .collect();
        let mut book = if other.is_empty() {
            Inventory {
                format: "spindle-harness".into(),
                version: 1,
                groups: vec![],
                notes: vec![],
                skipped: Default::default(),
            }
        } else {
            inspect(&other, notes)?
        };
        for (_, path) in sources.iter().filter(|(kind, _)| kind == "open-webui") {
            ensure!(
                path.is_absolute()
                    && files::regular(path)?
                    && path
                        .extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("json")
                            || cfg!(target_os = "android") && e == "tmp"),
                "Choose an Open WebUI JSON export"
            );
            let batch = conversation_import::load_batch(path)?;
            ensure!(
                batch.chats.iter().all(|c| c
                    .thread
                    .imported_from
                    .as_deref()
                    .is_some_and(|s| s.starts_with("open-webui:"))),
                "Choose an Open WebUI export"
            );
            if batch.skipped > 0 {
                *book
                    .skipped
                    .entry("Unreadable or empty".into())
                    .or_default() += batch.skipped;
            }
            if !batch.notes.is_empty() {
                *book
                    .skipped
                    .entry("Notes · use Import a file to add these to Spindle notes".into())
                    .or_default() += batch.notes.len();
            }
            // Folder IDs are local to a server. Never combine separate exports by ID alone.
            let mut groups = BTreeMap::new();
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            let label: String = if cfg!(target_os = "android") {
                "Open WebUI".into()
            } else {
                stem.chars().filter(|c| !c.is_control()).take(80).collect()
            };
            for (index, chat) in batch.chats.into_iter().enumerate() {
                let t = chat.thread;
                let usage = t.imported_usage.clone().unwrap_or_default();
                let row = Chat {
                    origin: t.imported_from.clone().unwrap(),
                    title: t.title.clone(),
                    archived: t.archived,
                    model: usage.model.clone(),
                    usage,
                    native: Some(t),
                    messages: chat
                        .history
                        .iter()
                        .map(|m| Line {
                            role: m.role.clone(),
                            content: m.content.clone(),
                        })
                        .collect(),
                };
                if let Some((id, name)) = batch.folders.get(&index) {
                    let ordinal = groups.len() + 1;
                    let target = *groups.entry(id).or_insert_with(|| {
                        let name = name.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| {
                            if ordinal == 1 {
                                label.clone()
                            } else {
                                format!("{label} · Folder {ordinal}")
                            }
                        });
                        book.groups.push(Group {
                            name,
                            folder: String::new(),
                            chats: vec![],
                        });
                        book.groups.len() - 1
                    });
                    book.groups[target].chats.push(row);
                } else {
                    book.groups.push(Group {
                        name: row.title.clone(),
                        folder: String::new(),
                        chats: vec![row],
                    });
                }
            }
        }
        ensure!(
            !book.groups.is_empty(),
            "No chats found. For Open WebUI notes choose Import a file."
        );
        return Ok(book);
    }
    let python = interpreter().context(
        "Install Spindle’s Python runtime or open a Spindle transfer made with spindle_migrate.py",
    )?;
    let mut cmd = Command::new(&python);
    cmd.current_dir(python.parent().unwrap())
        .args(["-I", "-S", "-X", "utf8", "-", "--pipe"]);
    for (kind, path) in sources {
        ensure!(
            SOURCES.iter().any(|(k, _)| k == kind),
            "Select a supported harness"
        );
        ensure!(path.is_absolute(), "Choose an absolute source path");
        cmd.arg("--source").arg(kind).arg(path);
    }
    if notes {
        cmd.arg("--notes");
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    child
        .stdin
        .take()
        .context("Missing input pipe")?
        .write_all(include_bytes!("pylib/spindle_migrate.py"))?;
    let out = child.wait_with_output()?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        let reason = why
            .trim()
            .lines()
            .last()
            .unwrap_or("Check the selected snapshot");
        bail!(
            "Preview failed. {}",
            reason.chars().take(180).collect::<String>()
        );
    }
    parse(&out.stdout)
}

pub struct Plan {
    pub book: Arc<Inventory>,
    pub groups: Vec<usize>,
    pub notes: Vec<usize>,
    pub name: String,
    pub folder: PathBuf,
    pub existing: bool,
    pub files: Files,
}

pub struct Ready {
    path: PathBuf,
    chats: Vec<Conversation>,
    written: usize,
    kept: usize,
    omitted: usize,
}

impl Plan {
    #[cfg(test)]
    pub fn prepare(self) -> Result<Ready> { self.prepare_new(&Default::default()) }

    pub fn prepare_new(self, known: &std::collections::BTreeSet<String>) -> Result<Ready> {
        ensure!(!self.groups.is_empty(), "Choose at least one group");
        let mut chats = Vec::new();
        for i in self.groups {
            for row in &self.book.groups[i].chats {
                if known.contains(&row.origin) {continue;}
                let messages = row
                    .messages
                    .iter()
                    .filter_map(|m| conversation_import::message(&m.role, m.content.clone()))
                    .collect();
                let mut chat = conversation_import::conversation(Some(&row.title), messages)
                    .context("Missing visible conversation")?;
                if let Some(original)=&row.native { chat.thread=original.clone(); }
                chat.thread.imported_from = Some(row.origin.clone());
                chat.thread.archived = row.archived;
                chat.thread.imported_usage = Some(Imported {
                    model: row.model.clone(),
                    ..row.usage.clone()
                });
                chats.push(chat);
            }
        }
        let target = &self.folder;
        ensure!(
            target.is_absolute()
                && target.file_name().is_some()
                && !target
                    .components()
                    .any(|p| matches!(p, std::path::Component::ParentDir)),
            "Choose an absolute project folder"
        );
        self.files.check_destination(target)?;
        let mut files = self.files;
        for i in self.notes {
            let note = &self.book.notes[i];
            files.reference(&note.name, &note.text)?;
        }
        let (project, (written, kept)) = if self.existing {
            let project = projects::existing(target)?
                .context("Choose an existing Spindle project to merge into")?;
            let counts = files.copy_into(&project.path)
                .context("Could not finish the merge. Files already added are safe to retry after previewing again")?;
            (project, counts)
        } else {
            ensure!(
                !self.name.trim().is_empty()
                    && self.name.chars().count() <= 100
                    && valid_label(&self.name, 400),
                "Enter a project name up to 100 characters"
            );
            ensure!(
                !target.try_exists()?,
                "Choose a new folder or explicitly merge into an existing Spindle project"
            );
            let parent = target.parent().context("Choose a project folder")?;
            fs::create_dir_all(parent)?;
            let stage = tempfile::tempdir_in(parent)?;
            let counts = files.copy_into(&stage.path().canonicalize()?)?;
            let mut project = projects::create(stage.path(), &self.name)?;
            ensure!(!target.try_exists()?, "The destination already exists");
            fs::rename(stage.path(), target).context("Publish the imported project folder")?;
            let _ = stage.keep();
            project.path = target.canonicalize()?;
            (project, counts)
        };
        projects::library(Some(&project))?;
        Ok(Ready {
            path: project.path,
            chats,
            written,
            kept,
            omitted: files.skipped,
        })
    }
}

// Chat contents, local paths and reference material never travel through command
// strings. A ticket is single-use and only the desktop can issue it.
static READY: Mutex<Option<(String, Ready)>> = Mutex::new(None);
pub fn issue(ready: Ready) -> Result<String> {
    let ticket = crate::providers::Provider::new_id()?;
    *READY.lock().unwrap() = Some((ticket.clone(), ready));
    Ok(format!("/import-harness {ticket}"))
}
pub fn receive(state: &mut State, ticket: &str) -> Result<String> {
    let ready = {
        let mut slot = READY.lock().unwrap();
        ensure!(
            slot.as_ref().is_some_and(|(key, _)| key == ticket),
            "Preview and confirm the project in Settings › Imports"
        );
        slot.take().unwrap().1
    };
    attach(state, ready)
}

fn attach(state: &mut State, ready: Ready) -> Result<String> {
    let mut seen: HashSet<_> = std::iter::once(&state.thread)
        .chain(state.chats.values().map(|c| &c.thread))
        .filter_map(|t| t.imported_from.clone())
        .collect();
    let mut count = 0;
    let total = ready.chats.len();
    let mut serial = state
        .serial
        .max(state.chat_id)
        .max(state.chats.keys().copied().max().unwrap_or(0));
    serial
        .checked_add(total as u64)
        .context("Conversation counter exhausted")?;
    for mut chat in ready.chats {
        if !seen.insert(
            chat.thread
                .imported_from
                .clone()
                .context("Missing source ID")?,
        ) {
            continue;
        }
        chat.thread.project = Some(ready.path.clone());
        chat.thread.model.clone_from(&state.model);
        serial += 1;
        state.insert_import(serial, chat);
        count += 1;
    }
    state.serial = serial;
    Ok(format!(
        "Imported {count} conversations into {} · {} already present · {} files added · {} identical · {} excluded",
        projects::display_path(&ready.path),
        total - count,
        ready.written,
        ready.kept,
        ready.omitted
    ))
}
