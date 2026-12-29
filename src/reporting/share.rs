//! Device-owned daily summaries. Replace revisions, never add copies.
/// Only the executing device publishes. External transcript scans are local.
use super::*;
use crate::sync::{adapter::SyncState, core::Kind, space::Space};
use anyhow::Result;
use serde_json::json;
#[derive(Default, Clone)]
pub struct Summary {
    pub name: String,
    pub rows: Vec<Row>,
    pub accounts: BTreeMap<String, accounts::Snapshot>,
}

fn latest(space: &Space, key: &str, device: &str) -> Option<Value> {
    space
        .item(Kind::Settings, key)
        .into_iter()
        .filter(|(_, e, _)| e.device == device)
        .max_by_key(|(_, e, _)| &e.clock)
        .and_then(|(_, _, b)| (!b.deleted).then(|| b.value.clone()))
}
fn send(space: &mut Space, key: &str, device: &str, v: Value) -> Result<usize> {
    if latest(space, key, device).as_ref() == Some(&v) {
        return Ok(0);
    }
    space.put_changes(Kind::Settings, key, v, vec![])?;
    Ok(1)
}
pub fn publish(r: &Reports, s: &SyncState, space: &mut Space) -> Result<usize> {
    let device = &s.identity.device.id;
    let key = format!("usage-v1/{device}");
    if !r.share {
        if latest(space, &key, device).is_some_and(|v| v["active"] == true) {
            return send(space, &key, device, json!({"active":false}));
        }
        return Ok(0);
    }
    let now = now();
    let mut days: BTreeMap<i64, BTreeMap<(&str, &str), Totals>> = BTreeMap::new();
    for row in r.local.iter().filter(|x| x.hour >= now - RETENTION) {
        // Allow tagged models such as ergo:cloud, never publish filesystem paths.
        let tag = crate::providers::route(&row.model).1;
        if row.model.len() > 256
            || row.source.len() > 128
            || row.model.contains('\\')
            || row.model.contains(":/")
            || tag.starts_with(['/', '~', '.'])
            || tag.split('/').any(|s| s == "..")
        {
            continue;
        }
        let mut t = row.totals.clone();
        if let Some((rate, explicit)) = rate_for_override(r, &row.model) {
            t.price(rate, explicit);
        }
        days.entry(row.hour / DAY * DAY)
            .or_default()
            .entry((&row.source, &row.model))
            .or_default()
            .add(&t);
    }
    let mut n = 0;
    for (day, totals) in &days {
        let rows: Vec<_> = totals
            .iter()
            .map(
                |((source, model), t)| json!({"source":source,"model":model,"hour":day,"totals":t}),
            )
            .collect();
        n += send(space, &format!("{key}/{day}"), device, json!({"rows":rows}))?;
    }
    let mut accounts = r.accounts.clone();
    // Avoid exposing account activity history or an identifier outside this pool.
    for snap in accounts.values_mut() {
        snap.daily.clear();
        snap.lifetime = None;
        if !snap.account.is_empty() {
            snap.account = s
                .identity
                .keys
                .tag(Kind::Settings, &format!("quota/{}", snap.account))?;
        }
        if snap.error.is_some() {
            snap.error = Some("Refresh unavailable on this device".into());
        }
    }
    let manifest =
        json!({"active":true,"days":days.keys().collect::<Vec<_>>(),"accounts":accounts});
    n += send(space, &key, device, manifest)?;
    Ok(n)
}
fn rate_for_override(r: &Reports, model: &str) -> Option<([f64; 4], bool)> {
    r.rates.get(model).map(|v| (*v, true))
}
pub fn receive(r: &mut Reports, s: &SyncState, space: &Space, names: &BTreeMap<String, String>) {
    r.peers.clear();
    if !r.share {
        return;
    }
    let now = now();
    for (device, name) in names {
        if device == &s.identity.device.id || s.source_paused(device) {
            continue;
        }
        let key = format!("usage-v1/{device}");
        let Some(v) = latest(space, &key, device) else {
            continue;
        };
        if v["active"] != true {
            continue;
        }
        let mut peer = Summary {
            name: name.clone(),
            ..Default::default()
        };
        if let Ok(mut a) =
            serde_json::from_value::<BTreeMap<String, accounts::Snapshot>>(v["accounts"].clone())
        {
            a.retain(|k, s| {
                matches!(k.as_str(), "Codex" | "Claude")
                    && s.checked <= now + 120
                    && s.windows.len() <= 16
                    && s.windows.iter().all(|w| (0.0..=100.).contains(&w.used))
            });
            peer.accounts = a;
        }
        let days: BTreeSet<_> = v["days"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_i64)
            .filter(|d| d % DAY == 0 && *d >= now - RETENTION && *d <= now)
            .collect();
        for day in days {
            if let Some(data) = latest(space, &format!("{key}/{day}"), device)
                && let Ok(rows) = serde_json::from_value::<Vec<Row>>(data["rows"].clone())
            {
                peer.rows.extend(rows.into_iter().filter(|row| {
                    row.hour == day
                        && row.chat.is_none()
                        && row.model.len() <= 256
                        && row.source.len() <= 128
                }));
            }
        }
        r.peers.insert(device.clone(), Arc::new(peer));
    }
}
