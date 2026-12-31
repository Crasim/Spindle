//! Source-owned, read-only mirrors in the paired pool. A page is visible
//! only together with its complete signed manifest. Never sync resume IDs.
use super::*;
use crate::sync::{
    adapter::SyncState,
    core::{Kind, hex, sha256},
    space::Space,
};
use serde_json::{Value, json};
pub(super) const MAX_BYTES: usize = 32 * 1024 * 1024;

fn latest<'a>(space: &'a Space, id: &str, owner: &str) -> Option<&'a Value> {
    space
        .item(Kind::Settings, id)
        .into_iter()
        .filter(|(_, e, _)| e.device == owner)
        .max_by_key(|(_, e, _)| &e.clock)
        .and_then(|(_, _, b)| (!b.deleted).then_some(&b.value))
}
fn valid(s: &str) -> bool {
    (32..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())
}
pub fn publish(lib: &Library, sync: &SyncState, space: &mut Space) -> Result<usize> {
    let owner = &sync.identity.device.id;
    let root = format!("libraries-v1/{owner}");
    let before = latest(space, &root, owner)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut next = serde_json::Map::new();
    let mut changed = 0;
    let mut selected = BTreeMap::<&str, &str>::new();
    for (selection, device) in &lib.shares {
        if device != owner {
            continue;
        }
        let Some((kind, key)) = selection.split_once(':') else {
            continue;
        };
        if !lib.enabled.contains(kind) || !valid(key) {
            continue;
        }
        selected.insert(key, kind);
    }
    let scope = sync_scope(sync);
    if !lib.sync_all.is_empty() {
        // Include the previous set so a cold start or failed read cannot
        // temporarily withdraw the entire library from other devices.
        for (key, header) in &before {
            if let Some(kind) = header["kind"].as_str()
                && lib.syncs_all(kind, &scope)
                && valid(key)
            {
                selected.insert(key, kind);
            }
        }
        for (key, row) in &lib.index.entries {
            if row.host.is_empty() && lib.syncs_all(&row.kind, &scope) && valid(key) {
                selected.insert(key, &row.kind);
            }
        }
    }
    for (key, kind) in selected {
        let old = before.get(key);
        let Some(row) = lib.index.entries.get(key).filter(|r| {
            r.kind == kind
                && r.host.is_empty()
                && !r.unavailable
                && !r.revision.is_empty()
                && (!r.lines.is_empty() || old.is_some_and(|v| v["revision"] == r.revision))
        }) else {
            // Hold the last complete mirror through startup and a partial write.
            // A successful rescan which no longer finds the source withdraws it.
            if let Some(previous) = old
                && (lib.checked == 0
                    || lib.index.errors.contains_key(kind)
                    || lib.index.entries.contains_key(key)
                    || lib.index.skipped != 0)
            {
                next.insert(key.to_owned(), previous.clone());
            }
            continue;
        };
        let mut header = json!({"kind":kind,"project":row.project,"title":row.title,"updated":row.updated,
            "model":row.model,"revision":row.revision,"archived":row.archived});
        if kind=="claude-code" && valid(&row.family) {
            header["family"]=json!(row.family);
        }
        if let Some(previous) = old.filter(|v| v["revision"] == row.revision) {
            header["pages"] = previous["pages"].clone();
        } else {
            let bytes = serde_json::to_vec(&*row.lines)?;
            if bytes.len() > MAX_BYTES {
                if let Some(previous) = old {
                    next.insert(key.to_owned(), previous.clone());
                }
                continue;
            }
            // Split the canonical text at UTF-8 boundaries. Appends replace
            // only the final partial page and the small manifest.
            let mut text = std::str::from_utf8(&bytes)?;
            let mut pages = Vec::new();
            while !text.is_empty() {
                let n = text.floor_char_boundary(256 * 1024);
                let (page, rest) = text.split_at(n);
                let id = hex(&sha256(page.as_bytes()));
                let item = format!("{root}/{key}/{id}");
                if latest(space, &item, owner).is_none() {
                    space.put_changes(Kind::Settings, &item, json!({"text":page}), vec![])?;
                    changed += 1;
                }
                pages.push(id);
                text = rest;
            }
            header["pages"] = json!(pages);
        }
        next.insert(key.to_owned(), header);
    }
    if before != next {
        space.put_changes(Kind::Settings, &root, Value::Object(next), vec![])?;
        changed += 1;
    }
    Ok(changed)
}
fn read_pages(
    space: &Space,
    root: &str,
    key: &str,
    owner: &str,
    header: &Value,
) -> Option<Arc<Vec<Line>>> {
    let pages = header["pages"].as_array()?;
    if pages.len() > 130 {
        return None;
    }
    let mut data = String::new();
    for id in pages {
        let id = id.as_str().filter(|s| valid(s))?;
        let part = latest(space, &format!("{root}/{key}/{id}"), owner)?["text"].as_str()?;
        if part.len() > 256 * 1024
            || data.len() + part.len() > MAX_BYTES
            || hex(&sha256(part.as_bytes())) != id
        {
            return None;
        }
        data.push_str(part);
    }
    let lines: Vec<Line> = serde_json::from_str(&data).ok()?;
    if lines.is_empty()
        || lines
            .iter()
            .any(|l| !matches!(l.role.as_str(), "user" | "assistant"))
    {
        return None;
    }
    Some(Arc::new(lines))
}
pub fn receive(
    lib: &mut Library,
    sync: &SyncState,
    space: &Space,
    names: &BTreeMap<String, String>,
) {
    // Background-only transcripts can leave the source's reader cache as soon
    // as their pages have reached its sync store. Opening a chat reloads it.
    let owner = &sync.identity.device.id;
    let mut published = BTreeMap::new();
    if !lib.sync_all.is_empty()
        && let Some(manifest) =
            latest(space, &format!("libraries-v1/{owner}"), owner).and_then(Value::as_object)
    {
        for (key, header) in manifest {
            if let Some(rev) = header["revision"].as_str() {
                published.insert(key.clone(), rev.to_owned());
            }
        }
    }
    lib.published = Arc::new(published);
    let mut peers = BTreeMap::new();
    for (device, name) in names {
        if device == &sync.identity.device.id || sync.source_paused(device) {
            continue;
        }
        let root = format!("libraries-v1/{device}");
        let Some(manifest) = latest(space, &root, device).and_then(Value::as_object) else {
            continue;
        };
        for (key, header) in manifest {
            if !valid(key) {
                continue;
            }
            let Some(kind) = header["kind"].as_str().filter(|v| label(v) != "Unknown") else {
                continue;
            };
            let Some(rev) = header["revision"].as_str().filter(|v| valid(v)) else {
                continue;
            };
            let local_key = format!("{device}/{key}");
            let cached = lib.peers.get(&local_key);
            let lines = cached
                .filter(|s| s.revision == rev)
                .map(|s| s.lines.clone())
                .or_else(|| read_pages(space, &root, key, device, header));
            let Some(lines) = lines else {
                if let Some(prev) = cached {
                    peers.insert(local_key, prev.clone());
                }
                continue;
            };
            let field = |n: &str| {
                header[n]
                    .as_str()
                    .unwrap_or_default()
                    .chars()
                    .take(240)
                    .collect()
            };
            peers.insert(
                local_key.clone(),
                Session {
                    key: local_key,
                    kind: kind.into(),
                    title: field("title"),
                    project: field("project"),
                    family: if kind=="claude-code" && header["family"].as_str().is_some_and(valid) {
                        field("family")
                    } else {String::new()},
                    model: field("model"),
                    revision: rev.into(),
                    host: if name.is_empty() {
                        device.clone()
                    } else {
                        name.clone()
                    },
                    updated: header["updated"].as_i64().unwrap_or_default(),
                    archived: header["archived"] == true,
                    lines,
                    ..Default::default()
                },
            );
        }
    }
    lib.peers = Arc::new(peers);
}
