//! A conditional list, always over the existing authenticated connection.
//! Old peers ignore the hints and return their complete inventory as before.
use super::super::core::{Body, Kind};
use super::*;
use std::collections::{BTreeSet, HashMap};

const GROUPS: usize = 32;
fn group(id: &str) -> usize {
    // Use five bits of an already uniformly distributed record ID.
    usize::from_str_radix(id.get(..2).unwrap_or(""), 16).unwrap_or(0) % GROUPS
}
fn signatures<'a>(ids: impl Iterator<Item = &'a String>) -> Vec<u8> {
    let mut groups: [Vec<u8>; GROUPS] = Default::default();
    for id in ids {
        groups[group(id)].extend_from_slice(id.as_bytes());
    }
    groups.iter().flat_map(|bytes| sha256(bytes)).collect()
}

#[test]
fn conditional_inventory_survives_same_length_restore_and_old_clients() {
    let known: BTreeSet<_> = (0u32..1500)
        .map(|i| hex(&sha256(&i.to_be_bytes())))
        .collect();
    let mut restored = known.clone();
    restored.pop_first();
    restored.insert(hex(&sha256(b"replacement")));
    let ids: Vec<_> = restored.iter().cloned().collect();
    let request = json!({"groups":b64(&signatures(known.iter()))});
    let same = list(known.iter().cloned().collect(), &request);
    assert!(same["ids"].as_array().unwrap().is_empty());
    assert_eq!(same["matched"], u32::MAX);
    let reply = list(ids.clone(), &request);
    let mut rebuilt: BTreeSet<String> = serde_json::from_value(reply["ids"].clone()).unwrap();
    assert!(rebuilt.len() < known.len() / 4);
    let matched = reply["matched"].as_u64().unwrap();
    rebuilt.extend(
        known
            .iter()
            .filter(|id| matched & (1 << group(id)) != 0)
            .cloned(),
    );
    assert_eq!(rebuilt, restored);
    assert_eq!(
        list(ids.clone(), &json!({"op":"list"}))["ids"]
            .as_array()
            .unwrap()
            .len(),
        ids.len()
    );
}

// Only scheduling hints, never authority to include, exclude or open a record.
// A cold / evicted index degrades to ordinary inventory order.
struct Hint {
    kind: Kind,
    tag: String,
    header: bool,
    wall: u64,
    sequence: u64,
}
static HINTS: std::sync::LazyLock<Mutex<HashMap<String, Hint>>> =
    std::sync::LazyLock::new(Default::default);
pub(in crate::sync) fn remember(id: &str, e: &Envelope, body: Option<&Body>) {
    let mut cache = HINTS.lock().unwrap();
    if cache.len() >= 100_000 {
        cache.clear();
    }
    cache.insert(
        id.into(),
        Hint {
            kind: e.kind,
            tag: e.item.clone(),
            header: body.is_some_and(|b| b.deleted || b.value.get("title").is_some()),
            wall: e.clock.wall,
            sequence: e.clock.count as u64,
        },
    );
}

pub(in crate::sync) fn rank(kind: Kind, tag: &str, header: bool, focus: Option<&str>) -> u8 {
    match kind {
        Kind::Devices | Kind::Keys => 0,
        Kind::Project => 1,
        Kind::Chat if Some(tag) == focus => 2,
        Kind::Chat if header => 3,
        _ => 4,
    }
}

pub(super) fn list(mut ids: Vec<String>, request: &Value) -> Value {
    ids.sort_unstable();
    ids.dedup();
    let focus = request["focus"].as_str();
    let promote = focus.is_some() && request["promote"] == true;
    let mut matched = 0u32;
    if let Some(groups) = request["groups"].as_str().filter(|s| s.len() <= 1500)
        && let Ok(bytes) = unb64(groups)
        && bytes.len() == GROUPS * 32
    {
        let actual = signatures(ids.iter());
        for (i, (a, b)) in bytes
            .chunks_exact(32)
            .zip(actual.chunks_exact(32))
            .enumerate()
        {
            if a == b {
                matched |= 1 << i;
            }
        }
    }
    let cache = HINTS.lock().unwrap();
    // A change of selection mid-transfer can refer to a record the peer
    // listed earlier but hasn't fetched. Include just those hints again.
    ids.retain(|id| {
        matched & (1 << group(id)) == 0
            || (promote
                && cache
                    .get(id)
                    .is_some_and(|h| h.kind == Kind::Chat && Some(h.tag.as_str()) == focus))
    });
    ids.sort_by_cached_key(|id| {
        cache.get(id).map_or((4, 0, 0), |h| {
            (rank(h.kind, &h.tag, h.header, focus), h.wall, h.sequence)
        })
    });
    drop(cache);
    json!({"ids":ids,"matched":matched,"byte_pages":true})
}

impl Client {
    pub(in crate::sync) async fn inventory(
        &self,
        known: &BTreeSet<String>,
        focus: Option<&str>,
        promote: bool,
    ) -> Result<Listing> {
        let mut request = json!({"op":"list"});
        if let Some(tag) = focus {
            request["focus"] = json!(tag);
            if promote {
                request["promote"] = json!(true);
            }
        }
        if known.len() >= 128 {
            request["groups"] = json!(b64(&signatures(known.iter())));
        }
        let mut r = self.ask(request).await?;
        let mut ids: Vec<String> = serde_json::from_value(r["ids"].take())?;
        if known.len() >= 128
            && let Some(mask) = r["matched"].as_u64()
        {
            let repeated: BTreeSet<_> = ids
                .iter()
                .filter(|id| mask & (1u64 << group(id)) != 0)
                .cloned()
                .collect();
            ids.extend(
                known
                    .iter()
                    .filter(|id| mask & (1u64 << group(id)) != 0 && !repeated.contains(*id))
                    .cloned(),
            );
        }
        Ok(Listing {
            ids,
            cursor: String::new(),
            byte_pages: r["byte_pages"] == true,
        })
    }
}
