use crate::{
    edit_summary::Edit,
    state::{State, ThreadInfo},
};
use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

#[derive(Clone)]
pub(super) struct Patch {
    pub title: String,
    pub text: String,
}

fn visit(state: &State, mut accept: impl FnMut(&Path, i64, u64, usize, &Edit)) {
    let project = &state.thread.project;
    let mut chat = |id: u64, thread: &ThreadInfo| {
        for (row, turn) in &thread.turns {
            let applied = turn
                .applied
                .iter()
                .flat_map(|a| &a.edits)
                .filter(|edit| !turn.edits.contains(edit));
            for edit in turn.edits.iter().chain(applied) {
                if edit.patch.as_deref().is_none_or(str::is_empty) {
                    continue;
                }
                let path = Path::new(&edit.path);
                if path
                    .components()
                    .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
                {
                    accept(
                        path,
                        turn.reply_at.or(turn.request_at).unwrap_or(0),
                        id,
                        *row,
                        edit,
                    );
                }
            }
        }
    };
    chat(state.chat_id, &state.thread);
    if project.is_some() {
        for (&id, other) in &state.chats {
            if id != state.chat_id && other.thread.project == *project {
                chat(id, &other.thread);
            }
        }
    }
}

pub(in crate::desktop) fn paths(state: &State) -> HashSet<PathBuf> {
    let mut paths = HashSet::new();
    visit(state, |path, _, _, _, _| {
        paths.insert(path.to_owned());
    });
    paths
}

pub(super) fn patches(state: &State, root: &Path, file: &Path) -> Vec<Patch> {
    let mut result = Vec::new();
    // Compare the complete workspace-relative path, including its parent directories.
    let canonical;
    let relative = match file.strip_prefix(root) {
        Ok(path) => path,
        Err(_) => {
            let (Ok(file), Ok(root)) = (file.canonicalize(), root.canonicalize()) else {
                return result;
            };
            canonical = file;
            let Ok(path) = canonical.strip_prefix(root) else {
                return result;
            };
            path
        }
    };
    let mut edits = Vec::new();
    visit(state, |path, at, chat, row, edit| {
        if path == relative {
            let title = format!("Chat #{chat} · message {}", row + 1);
            edits.push((
                (at, chat, row),
                Patch {
                    title,
                    text: edit.patch.clone().unwrap(),
                },
            ));
        }
    });
    edits.sort_by_key(|(order, _)| *order);
    result.extend(edits.into_iter().rev().map(|(_, patch)| patch));
    result
}
