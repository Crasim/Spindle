//! Recovery from a user prompt boundary. A confirmation identifies the exact
//! transcript, source checkpoints, working copy and project bytes previewed.
#[cfg(test)]
mod tests;
use crate::{file_history, state::State, tools, workcopy};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Mode {
    Conversation,
    Files,
    Both,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Ticket {
    pub chat: u64,
    pub row: usize,
    pub mode: Mode,
    stamp: String,
}
pub(crate) struct Preview {
    pub ticket: Ticket,
    pub summary: String,
    pub diffs: Vec<String>,
    writes: Vec<Write>,
    applied: Vec<usize>,
}
struct Write {
    path: PathBuf,
    old: Option<Vec<u8>>,
    new: Option<Vec<u8>>,
}

fn fingerprint(b: &[u8]) -> String {
    crate::sync::core::hex(&crate::sync::core::sha256(b))
}
fn read(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::symlink_metadata(path) {
        Ok(m) => {
            ensure!(
                m.is_file() && !m.file_type().is_symlink() && m.len() <= 32 * 1024 * 1024,
                "Unsupported or oversized file: {}",
                path.display()
            );
            Ok(Some(fs::read(path)?))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}
fn target(root: &Path, rel: &str) -> Result<PathBuf> {
    ensure!(
        !rel.is_empty()
            && !rel.contains(':')
            && !rel.contains('\\')
            && rel.split('/').all(|s| !matches!(s, "" | "." | "..")),
        "Invalid checkpoint path"
    );
    let (p, inside) = tools::resolve(root, rel)?;
    ensure!(
        inside && p == root.canonicalize()?.join(rel) && !crate::policy::protected(&p),
        "Cannot restore {rel} outside its project"
    );
    Ok(p)
}
fn bytes_at(keep: &Path, file: &Path, saved: &str) -> Result<Vec<u8>> {
    if let Some(id) = saved.strip_prefix("history:") {
        return file_history::History::for_path(file)?.saved(id);
    }
    ensure!(
        Path::new(saved).file_name().and_then(|p| p.to_str()) == Some(saved),
        "Invalid snapshot name"
    );
    read(&target(keep, saved)?)?.context("Snapshot is missing")
}

pub(crate) fn preview(s: &State, row: usize, mode: Mode) -> Result<Preview> {
    build(s, row, mode, &crate::runtime::data_dir())
}
fn build(s: &State, row: usize, mode: Mode, data: &Path) -> Result<Preview> {
    let chat = s.chat_id;
    let h = &s.history;
    let t = &s.thread;
    ensure!(
        row < h.len() && row % 2 == 0 && h[row].is_user() && !t.tool_results.contains(&row),
        "Choose a user message"
    );
    ensure!(
        s.placement.host(chat).is_none(),
        "Open recovery on the device running this conversation."
    );
    ensure!(
        !s.bobbins.runs.contains_key(&chat),
        "Bobbin run records cannot be rewound."
    );
    let mut sig = ring::digest::Context::new(&ring::digest::SHA256);
    let mut sign = |v: serde_json::Value| -> Result<()> {
        sig.update(&serde_json::to_vec(&v)?);
        Ok(())
    };
    sign(serde_json::json!([
        chat,
        row,
        mode,
        t.title,
        t.project,
        t.forked_from,
        h.len(),
        s.serial
    ]))?;
    let mut examples = Vec::new();
    let mut prompts = 0;
    for i in row..h.len() {
        let m = &h[i];
        m.check_page()?;
        sign(serde_json::json!([
            i,
            fingerprint(&serde_json::to_vec(m)?),
            t.tool_results.contains(&i)
        ]))?;
        if m.is_user() && !t.tool_results.contains(&i) {
            prompts += 1;
            if examples.len() < 5 {
                examples.push(format!(
                    "• {}",
                    m.content
                        .split_whitespace()
                        .take(24)
                        .collect::<Vec<_>>()
                        .join(" ")
                        .chars()
                        .take(160)
                        .collect::<String>()
                ));
            }
        }
    }
    let mut out = Preview {
        ticket: Ticket {
            chat,
            row,
            mode,
            stamp: String::new(),
        },
        summary: format!(
            "{} messages before this point. The original chat keeps all {prompts} later requests.\n{}",
            row,
            examples.join("\n")
        ),
        diffs: vec![],
        writes: vec![],
        applied: vec![],
    };
    if mode != Mode::Conversation {
        let project = t
            .project
            .as_deref()
            .context("No project checkpoint here. Choose Conversation only.")?;
        let copy = workcopy::folder(data, chat, project);
        ensure!(
            copy.canonicalize()?.parent() == Some(data.join("work").canonicalize()?.as_path()),
            "Invalid sandbox folder"
        );
        workcopy::check_project(&copy, project)?;
        let manifest = copy.join(workcopy::MANIFEST);
        let original = read(&manifest)?.context("Missing sandbox manifest")?;
        let mut base: workcopy::Base = serde_json::from_slice(&original)?;
        let mut paths: BTreeMap<String, (PathBuf, PathBuf, Option<Vec<u8>>, Option<Vec<u8>>)> =
            BTreeMap::new();
        let mut total = 0usize;
        for (&at, turn) in t.turns.range(row..).rev() {
            let Some(a) = turn.applied.as_ref().filter(|a| a.undone.is_none()) else {
                continue;
            };
            ensure!(
                !a.keep.as_os_str().is_empty(),
                "No saved snapshot for message {}. Choose Conversation only.",
                at + 1
            );
            let keep = a
                .keep
                .canonicalize()
                .context("A checkpoint folder is missing. Choose Conversation only.")?;
            ensure!(
                keep.parent() == Some(data.join("checkpoints").canonicalize()?.as_path())
                    && keep.file_name().and_then(|n| n.to_str()).is_some_and(|n| n
                        .split_once('-')
                        .is_some_and(
                            |(c, id)| c.parse::<u64>() == Ok(chat) && id.parse::<u64>().is_ok()
                        )),
                "The checkpoint belongs to another branch"
            );
            let raw = read(&keep.join("checkpoint.json"))?.context("A checkpoint is missing")?;
            let cp: workcopy::Checkpoint = serde_json::from_slice(&raw)?;
            sign(serde_json::json!([at, keep, fingerprint(&raw)]))?;
            ensure!(!cp.files.is_empty(), "Empty checkpoint");
            for (rel, before, wrote) in cp.files {
                if !paths.contains_key(&rel) {
                    let file = target(project, &rel)?;
                    let sandbox = target(&copy, &rel)?;
                    let now = read(&file)?;
                    ensure!(
                        read(&sandbox)? == now && base.files.get(&rel) == wrote.as_ref(),
                        "{rel} changed in the project or sandbox. Review that change first."
                    );
                    total = total.saturating_add(now.as_ref().map_or(0, Vec::len));
                    paths.insert(rel.clone(), (file, sandbox, now.clone(), now));
                }
                let (file, _, _, next) = paths.get_mut(&rel).unwrap();
                ensure!(
                    next.as_deref().map(tools::hash) == wrote,
                    "{rel} changed outside this checkpoint. No files restored."
                );
                *next = before
                    .as_deref()
                    .map(|id| bytes_at(&keep, file, id))
                    .transpose()
                    .with_context(|| format!("Missing saved version of {rel}"))?;
                total = total.saturating_add(next.as_ref().map_or(0, Vec::len));
                ensure!(
                    total <= 64 * 1024 * 1024,
                    "Choose a smaller recovery range (64 MB maximum)"
                );
            }
            out.applied.push(at);
        }
        ensure!(
            !paths.is_empty(),
            "No applied project checkpoints after this point. Choose Conversation only."
        );
        for (rel, (file, sandbox, old, new)) in paths {
            let kind = match (&old, &new) {
                (None, Some(_)) => "Recreate",
                (_, None) => "Remove",
                _ => "Restore",
            };
            sign(serde_json::json!([
                file,
                sandbox,
                old.as_deref().map(fingerprint),
                new.as_deref().map(fingerprint)
            ]))?;
            if old == new {
                continue;
            }
            let diff = crate::edit_summary::Edit::between(
                &rel,
                old.as_deref().unwrap_or_default(),
                new.as_deref().unwrap_or_default(),
            );
            out.diffs.push(format!(
                "{kind} {rel}\n{}",
                diff.patch
                    .unwrap_or_else(|| "Binary or large file. Text preview unavailable.".into())
            ));
            if let Some(bytes) = &new {
                base.files.insert(rel, tools::hash(bytes));
            } else {
                base.files.remove(&rel);
            }
            out.writes.push(Write {
                path: file,
                old: old.clone(),
                new: new.clone(),
            });
            out.writes.push(Write {
                path: sandbox,
                old,
                new,
            });
        }
        sign(serde_json::json!(fingerprint(&original)))?;
        out.writes.push(Write {
            path: manifest,
            old: Some(original),
            new: Some(serde_json::to_vec(&base)?),
        });
    }
    s.storage_error.check()?;
    out.ticket.stamp = crate::sync::core::hex(sig.finish().as_ref());
    Ok(out)
}
impl Write {
    fn apply(&self, reverse: bool) -> Result<()> {
        let (from, to) = if reverse {
            (&self.new, &self.old)
        } else {
            (&self.old, &self.new)
        };
        ensure!(
            &read(&self.path)? == from,
            "File changed during recovery: {}",
            self.path.display()
        );
        match to {
            Some(bytes) => {
                fs::create_dir_all(self.path.parent().context("Invalid file path")?)?;
                file_history::write(&self.path, bytes, from.is_some())?;
            }
            None => file_history::remove(&self.path)?,
        }
        Ok(())
    }
}

pub(crate) fn apply(s: &mut State, root: &Path, ticket: Ticket) -> Result<String> {
    apply_at(s, root, ticket, &crate::runtime::data_dir())
}
fn apply_at(s: &mut State, root: &Path, ticket: Ticket, data: &Path) -> Result<String> {
    let Ticket {
        chat,
        row,
        mode,
        stamp,
    } = ticket;
    ensure!(
        chat == s.chat_id,
        "The selected branch changed. Preview recovery again."
    );
    let plan = build(s, row, mode, data)?;
    ensure!(
        plan.ticket.stamp == stamp,
        "This recovery preview is stale. Review the changes again."
    );
    let branch = if mode != Mode::Files {
        let mut c = s.conversation(chat)?;
        crate::threads::make_branch(&mut c);
        c.history.truncate(row);
        c.goal.clear();
        c.plan = None;
        let t = &mut c.thread;
        t.title = format!(
            "{} (recovered)",
            s.thread
                .label(&s.history)
                .chars()
                .take(80)
                .collect::<String>()
        );
        t.forked_from = Some((chat, row));
        t.turns.retain(|i, _| *i < row);
        for turn in t.turns.values_mut() {
            turn.applied = None;
        }
        t.tool_results.retain(|i| *i < row);
        t.edited_messages.retain(|i| *i < row);
        t.compactions.retain(|i, _| *i <= row);
        t.plan_notes.retain(|i, _| *i <= row);
        t.helper_runs.retain(|r| r.history_row < row);
        t.steps.clear();
        t.plan_changes.clear();
        t.questions.clear();
        t.waiting_swarms.clear();
        t.chat_permits.clear();
        t.trust_bump = None;
        t.summary = None;
        t.goal_done = false;
        t.goal_runs = 0;
        t.produced.clear();
        t.sandbox_changes.clear();
        t.unchecked.clear();
        let id = s
            .serial
            .checked_add(1)
            .context("No conversation IDs available")?;
        ensure!(
            !s.chats.contains_key(&id) && id != chat,
            "Conversation ID collision"
        );
        crate::artifacts::inherit_files(&s.files_root(root, chat), chat, id, t)?;
        Some((id, c))
    } else {
        None
    };
    for (i, w) in plan.writes.iter().enumerate() {
        if let Err(error) = w.apply(false) {
            let mut problems = vec![];
            for done in plan.writes[..i].iter().rev() {
                if let Err(e) = done.apply(true) {
                    problems.push(format!("{}: {e}", done.path.display()));
                }
            }
            ensure!(
                problems.is_empty(),
                "Recovery stopped: {error}. Check these files after incomplete rollback: {}",
                problems.join(", ")
            );
            anyhow::bail!("Recovery stopped with no project changes retained: {error}");
        }
    }
    for i in plan.applied {
        if let Some(a) = s.thread.turns.get_mut(&i).and_then(|t| t.applied.as_mut()) {
            a.undone = Some("Restored through recovery".into());
        }
    }
    let n = plan.diffs.len();
    if mode != Mode::Conversation {
        crate::engine::refresh_changes(s, chat);
    }
    if let Some((id, c)) = branch {
        s.serial = id;
        s.chats.insert(id, c);
        s.switch_chat(Some(id))?;
        return Ok(format!(
            "Opened recovered branch. Original chat retained. Restored {n} project files."
        ));
    }
    Ok(format!(
        "Restored {n} project files. Conversation retained."
    ))
}
