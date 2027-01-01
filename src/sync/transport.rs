//! Ways to move records between devices, and the protocol that uses them.
//!
//! Every transport offers the same three things: list the record IDs it has (after a cursor),
//! get records by ID, and put records. Sync then fetches what this device lacks and sends
//! what the transport lacks. Records are already encrypted and signed, so a transport never
//! needs to read them.

use super::core::{Envelope, MAX_RECORD};
use super::space::Space;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::PathBuf;
#[cfg(test)]
use std::sync::{Arc, Mutex};

/// IDs a transport has after a cursor, and the cursor to use next time.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Listing {
    pub ids: Vec<String>,
    pub cursor: String,
    #[serde(default)]
    pub byte_pages: bool,
}

// One MiB of envelopes fits hosted servers' original 2 MiB JSON body limit
// after base64 and record IDs. An individual existing record may be larger.
pub(super) const PAGE_BYTES: usize = 1 << 20;
const ROUND_BYTES: usize = 8 << 20;
const PAGE_RECORDS: usize = 100;
const ROUND_RECORDS: usize = 400;

pub(super) struct Page {
    pub records: Vec<Vec<u8>>,
    pub advanced: usize,
}

impl Page {
    pub(super) fn load(
        ids: &[String],
        limit: usize,
        mut read: impl FnMut(&str) -> Result<Option<Vec<u8>>>,
    ) -> Result<Self> {
        let mut page = Self {
            records: Vec::new(),
            advanced: 0,
        };
        let mut bytes = 0;
        for id in ids {
            if valid_id(id)
                && let Some(record) = read(id)?
            {
                if !page.records.is_empty() && bytes + record.len() > limit {
                    break;
                }
                bytes += record.len();
                page.records.push(record);
            }
            page.advanced += 1;
        }
        Ok(page)
    }

    pub(super) fn into_wire(self) -> serde_json::Value {
        serde_json::json!({
            "records": self.records.iter().map(|r| super::core::b64(r)).collect::<Vec<_>>(),
            "advanced": self.advanced,
        })
    }

    pub(super) fn from_wire(
        value: &serde_json::Value,
        requested: usize,
        paged: bool,
    ) -> Result<Self> {
        let advanced = if paged {
            value["advanced"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .filter(|n| (1..=requested).contains(n))
                .context("Invalid sync page")?
        } else {
            requested
        };
        let records = value["records"]
            .as_array()
            .context("Missing sync records")?
            .iter()
            .map(|r| super::core::unb64(r.as_str().context("Invalid sync record")?))
            .collect::<Result<_>>()?;
        Ok(Self { records, advanced })
    }
}

pub fn valid_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

/// Records shared in memory for transport tests.
#[cfg(test)]
#[derive(Clone, Default)]
pub struct Hub(Arc<Mutex<Vec<(String, Vec<u8>)>>>);

#[derive(Clone)]
pub enum Transport {
    /// In-memory (tests).
    #[cfg(test)]
    Memory(Hub),
    /// A shared folder: OneDrive, Syncthing, a network share…
    Folder(PathBuf),
    Hosted(super::hosted::Client),
    /// Another device on the local network.
    Peer(super::peer::Client),
}

impl Transport {
    pub fn label(&self) -> String {
        match self {
            #[cfg(test)]
            Transport::Memory(_) => "memory".into(),
            Transport::Folder(p) => format!("folder {}", p.display()),
            Transport::Hosted(c) => format!("server {}", c.base),
            Transport::Peer(c) => format!("device at {}", c.addr),
        }
    }

    fn folder(root: &std::path::Path, space: &str) -> PathBuf {
        root.join("spindle-sync").join(space).join("records")
    }

    pub async fn list(&self, space: &str, since: &str) -> Result<Listing> {
        match self {
            #[cfg(test)]
            Transport::Memory(h) => {
                let all = h.0.lock().unwrap();
                let from: usize = since.parse().unwrap_or(0);
                Ok(Listing {
                    ids: all.iter().skip(from).map(|(id, _)| id.clone()).collect(),
                    cursor: all.len().to_string(),
                    byte_pages: true,
                })
            }
            Transport::Folder(root) => {
                let dir = Self::folder(root, space);
                let mut ids = vec![];
                if let Ok(shards) = std::fs::read_dir(&dir) {
                    for shard in shards.flatten() {
                        for f in std::fs::read_dir(shard.path())?.flatten() {
                            let name = f.file_name().to_string_lossy().into_owned();
                            if let Some(id) = name.strip_suffix(".json")
                                && valid_id(id)
                            {
                                ids.push(id.to_owned());
                            }
                        }
                    }
                }
                // A folder has no order to resume from: list everything, cheaply.
                Ok(Listing {
                    ids,
                    cursor: String::new(),
                    byte_pages: true,
                })
            }
            Transport::Hosted(c) => c.list(since).await,
            Transport::Peer(c) => c.list().await,
        }
    }

    async fn get_page(&self, space: &str, ids: &[String], paged: bool) -> Result<Page> {
        match self {
            #[cfg(test)]
            Transport::Memory(h) => {
                let all = h.0.lock().unwrap();
                Page::load(ids, PAGE_BYTES, |id| {
                    Ok(all
                        .iter()
                        .find(|(key, _)| key == id)
                        .map(|(_, b)| b.clone()))
                })
            }
            Transport::Folder(root) => {
                let dir = Self::folder(root, space);
                Page::load(ids, PAGE_BYTES, |id| {
                    let path = dir.join(&id[..2]).join(format!("{id}.json"));
                    if let Ok(meta) = std::fs::metadata(&path)
                        && meta.len() as usize <= MAX_RECORD
                    {
                        return Ok(Some(std::fs::read(&path)?));
                    }
                    Ok(None)
                })
            }
            Transport::Hosted(c) => c.get_page(ids, paged).await,
            Transport::Peer(c) => c.get_page(ids, paged).await,
        }
    }

    pub async fn put(&self, space: &str, records: &[(String, Vec<u8>)]) -> Result<()> {
        match self {
            #[cfg(test)]
            Transport::Memory(h) => {
                let mut all = h.0.lock().unwrap();
                for (id, b) in records {
                    if !all.iter().any(|(x, _)| x == id) {
                        all.push((id.clone(), b.clone()));
                    }
                }
                Ok(())
            }
            Transport::Folder(root) => {
                let dir = Self::folder(root, space);
                for (id, b) in records {
                    ensure!(valid_id(id), "Invalid record ID");
                    let shard = super::sync_write_dir(dir.join(&id[..2]))?;
                    let path = shard.join(format!("{id}.json"));
                    if path.exists() {
                        continue;
                    }
                    let mut tmp = tempfile::NamedTempFile::new_in(&shard)?;
                    std::io::Write::write_all(&mut tmp, b)?;
                    tmp.persist_noclobber(&path)
                        .or_else(|e| {
                            if path.exists() {
                                Ok(std::fs::File::open(&path)?)
                            } else {
                                Err(e.error)
                            }
                        })
                        .context("Writing a record to the sync folder")?;
                }
                Ok(())
            }
            Transport::Hosted(c) => c.put(records).await,
            Transport::Peer(c) => c.put(records).await,
        }
    }
}

/// How far this device has got with one transport.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Progress {
    #[serde(default)]
    pub schedule: super::checkins::Schedule,
    pub cursor: String,
    /// Records the transport is known to have.
    pub pushed: BTreeSet<String>,
    // Remember the peer's ordering of outstanding IDs when subsequent conditional
    // lists omit unchanged groups. Never use this cache to establish membership.
    #[serde(skip)]
    backlog: std::sync::Arc<Vec<String>>,
    #[serde(skip)]
    backlog_focus: Option<String>,
}

/// What one sync did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub received: usize,
    pub sent: usize,
    pub more: bool,
}

/// One round with a transport: fetch what's missing here, send what's missing there.
pub async fn sync(space: &mut Space, t: &Transport, p: &mut Progress) -> Result<Outcome> {
    sync_selected(space,t,p,None).await
}

// A signed record can't be redacted in transit. Keep attachment-bearing
// revisions on the direct route, where missing predecessors are recovered.
fn contains_media(v:&serde_json::Value)->bool{
    match v{
        serde_json::Value::Array(items)=>items.iter().any(contains_media),
        serde_json::Value::Object(fields)=>fields.iter().any(|(k,value)| {
            (matches!(k.as_str(),"images"|"attachments"|"files"|"attachment") &&
                match value{
                    serde_json::Value::Array(a)=>!a.is_empty(),
                    serde_json::Value::Object(m)=>!m.is_empty(),
                    serde_json::Value::String(s)=>!s.is_empty(),
                    _=>false
                }) || contains_media(value)
        }),
        _=>false,
    }
}

pub(super) async fn sync_selected(space:&mut Space,t:&Transport,p:&mut Progress,chat:Option<&str>)->Result<Outcome> {
    let sid = space.id.keys.space.clone();
    let focus=chat.map(|id| space.id.keys.tag(super::core::Kind::Chat,id)).transpose()?;
    let promote = focus.is_some() && focus != p.backlog_focus
        && (!p.backlog.is_empty() || p.pushed.iter().any(|id| !space.store.records.contains_key(id)));
    let mut point_more=false;
    let listing = match t {
        Transport::Hosted(c) if c.is_point() => {
            let (page,meta)=c.list_filtered(&p.cursor,p.schedule.mode==super::checkins::Mode::Relay).await?;
            point_more=meta["more"].as_bool().unwrap_or(false);
            let owner=meta["owner"].as_str().context("Missing group owner")?;
            ensure!(p.schedule.owner.is_empty() || owner==p.schedule.owner, "Sync point owner changed");
            ensure!(space.members().is_empty() || space.is_member(owner),"Unknown group owner");
            p.schedule.owner=owner.to_owned();
            // The group can narrow the local policy. Never widen the local choice.
            p.schedule.group_relay_only=meta["relay_only"].as_bool().unwrap_or(true);
            p.schedule.point_contact=crate::automation::now() as u64;
            c.suggestion(&meta,&mut p.schedule);
            if p.schedule.mode!=super::checkins::Mode::Store {c.receive_frames(&meta);}
            page
        }
        Transport::Peer(client) => client.inventory(&p.pushed,focus.as_deref(),promote).await?,
        _ => t.list(&sid, &p.cursor).await?,
    };
    let mut missing: Vec<String> = listing
        .ids
        .iter()
        .filter(|id| valid_id(id) && !space.store.records.contains_key(*id))
        .cloned()
        .collect();
    if matches!(t,Transport::Peer(_)) && !promote && !p.backlog.is_empty() {
        let order:std::collections::BTreeMap<_,_>=p.backlog.iter().enumerate().map(|(i,id)|(id,i)).collect();
        // Keep the peer's order across rounds until the user changes selection.
        missing.sort_by_key(|id|order.get(id).map_or(0,|i|i+1));
    }
    // An incremental server cursor may already be past a missing predecessor.
    let wanted: BTreeSet<_> = missing.iter().cloned().collect();
    missing.extend(
        space
            .missing_chat_records()
            .into_iter()
            .filter(|id| !wanted.contains(id))
            .take(PAGE_RECORDS),
    );
    // Peers and folders report their entire inventory. If a device restored an older
    // backup, it needs those missing records again even if it accepted them last week.
    // Hosted transports can return only changes since the cursor.
    if matches!(t, Transport::Peer(_) | Transport::Folder(_)) {
        p.pushed.clear();
    }
    p.pushed.extend(listing.ids.iter().cloned());
    let mut outcome = Outcome::default();
    outcome.more=point_more;
    let mut fetched = 0;
    let mut bytes = 0;
    let page_records = if listing.byte_pages { PAGE_RECORDS } else { 2 };
    while fetched < missing.len() && fetched < ROUND_RECORDS && bytes < ROUND_BYTES {
        let end = missing.len().min(fetched + page_records);
        let page = match t {
            Transport::Hosted(c) if c.is_point() && !p.schedule.history_allowed() =>
                c.get_filtered(&missing[fetched..end],listing.byte_pages,true).await?,
            _=>t.get_page(&sid, &missing[fetched..end], listing.byte_pages).await?,
        };
        let batch = &missing[fetched..fetched + page.advanced];
        fetched += page.advanced;
        bytes += page.records.iter().map(Vec::len).sum::<usize>();
        // Keep only records whose content matches the ID asked for.
        let good: Vec<Vec<u8>> = page
            .records
            .into_iter()
            .filter(|b| {
                Envelope::parse(b)
                    .and_then(|e| {
                        if matches!(t,Transport::Hosted(c) if c.is_point()) {
                            use super::{checkins::Mode,core::Kind};
                            ensure!(match e.kind {
                                Kind::Devices|Kind::Keys=>true,
                                Kind::Settings=>p.schedule.mode!=Mode::Store && super::core::open(&space.id.keys,&e)
                                    .is_ok_and(|body|body.id.starts_with("remote-job-v1/")),
                                Kind::Project|Kind::Chat=>p.schedule.history_allowed(),
                                _=>false,
                            },"Unsupported sync point record");
                        }
                        Ok(e)
                    })
                    .and_then(|e| e.id())
                    .is_ok_and(|id| batch.contains(&id))
            })
            .collect();
        outcome.received += space.receive(good)?;
    }
    if matches!(t,Transport::Peer(_)) {
        p.backlog=std::sync::Arc::new(missing[fetched..].to_vec());
        p.backlog_focus=focus.clone();
    }
    if fetched == missing.len() {
        p.cursor = listing.cursor;
    } else {
        outcome.more = true;
    }
    let mut targets=std::collections::BTreeMap::new();
    let mut to_send: Vec<_> = space
        .store
        .records
        .iter()
        .filter(|(id, _)| !p.pushed.contains(*id))
        .filter(|(id,e)| {
            if !matches!(t,Transport::Hosted(c) if c.is_point()) { return true; }
            let Some(body)=space.store.bodies.get(*id) else{return false};
            if e.body.len()>PAGE_BYTES-2048 || e.device!=space.id.device.id {return false;}
            use super::{core::Kind,checkins::Mode};
            match e.kind {
                Kind::Chat|Kind::Project=>p.schedule.history_allowed() && !contains_media(&body.value),
                Kind::Devices|Kind::Keys=>true,
                Kind::Settings if p.schedule.mode!=Mode::Store=>{
                    if let Some(to)=super::remote::point_destination(space,body) {
                        targets.insert((*id).clone(),to);
                        true
                    } else {false}
                }
                _=>false,
            }
        })
        .collect();
    // Schedule within existing pages. No second per-thread transport call.
    to_send.sort_by_cached_key(|(id,e)| {
        let header=space.store.bodies.get(*id).is_some_and(|b|b.deleted || b.value.get("title").is_some());
        (super::peer::inventory::rank(e.kind,&e.item,header,focus.as_deref()),&e.clock,*id)
    });
    let mut batch = Vec::new();
    let mut bytes = 0;
    let mut sent_bytes = 0;
    for (id, e) in to_send {
        let data = e.bytes()?;
        if matches!(t,Transport::Hosted(c) if c.is_point()) && data.len()>PAGE_BYTES {continue;}
        if !batch.is_empty() && (bytes + data.len() > PAGE_BYTES || batch.len() == PAGE_RECORDS) {
            match t {
                Transport::Hosted(c) if c.is_point()=>c.put_addressed(&batch,&targets).await?,
                _=>t.put(&sid, &batch).await?,
            }
            sent_bytes += bytes;
            outcome.sent += batch.len();
            p.pushed.extend(batch.drain(..).map(|(id, _)| id));
            bytes = 0;
        }
        if sent_bytes >= ROUND_BYTES || outcome.sent >= ROUND_RECORDS {
            outcome.more = true;
            break;
        }
        bytes += data.len();
        batch.push((id.clone(), data));
    }
    if !batch.is_empty() {
        match t {
            Transport::Hosted(c) if c.is_point()=>c.put_addressed(&batch,&targets).await?,
            _=>t.put(&sid, &batch).await?,
        }
        outcome.sent += batch.len();
        p.pushed.extend(batch.into_iter().map(|(id, _)| id));
    }
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::super::core::Kind;
    use super::super::space::*;
    use super::*;
    use serde_json::json;

    fn joined(founder: &mut Space, name: &str) -> Space {
        let s = Space::open(
            Identity {
                keys: founder.keys_for(true),
                device: super::super::core::Device::generate(name).unwrap(),
                secrets: true,
            },
            None,
        )
        .unwrap();
        let m = s.member_entry().unwrap();
        founder.add_member(m).unwrap();
        s
    }

    #[tokio::test]
    async fn a_corrupt_chat_predecessor_is_refetched_behind_the_cursor() -> Result<()> {
        let server = Transport::Memory(Hub::default());
        let dir = tempfile::tempdir()?;
        let mut a = Space::create("A", None)?;
        let mut b = joined(&mut a, "B");
        b.dir = Some(dir.path().to_owned());
        let first = a.put_chat(
            "chat",
            json!({"title": "Fixture", "turns": []}),
            vec![],
            false,
        )?;
        let second = a.put_chat(
            "chat",
            json!({"title": "Renamed"}),
            vec!["title".into()],
            false,
        )?;
        sync(&mut a, &server, &mut Progress::default()).await?;
        let mut cursor = Progress::default();
        sync(&mut b, &server, &mut cursor).await?;
        let path = dir
            .path()
            .join("records")
            .join(&first[..2])
            .join(format!("{first}.json"));
        std::fs::write(&path, b"damaged")?;
        let mut b = Space::open(b.id, b.dir)?;
        assert!(b.store.records.contains_key(&second));
        assert!(b.missing_chat_records().contains(&first));
        assert!(!cursor.cursor.is_empty());
        sync(&mut b, &server, &mut cursor).await?;
        assert!(b.missing_chat_records().is_empty());
        assert_eq!(std::fs::read(path)?, a.store.records[&first].bytes()?);
        Ok(())
    }

    async fn converge(t: &Transport, spaces: &mut [(&mut Space, &mut Progress)]) {
        for _ in 0..2 {
            for (s, p) in spaces.iter_mut() {
                sync(s, t, p).await.unwrap();
            }
        }
    }

    #[tokio::test]
    async fn three_devices_converge_through_memory_and_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        for t in [
            Transport::Memory(Hub::default()),
            Transport::Folder(dir.path().into()),
        ] {
            let mut a = Space::create("A", None).unwrap();
            let mut b = joined(&mut a, "B");
            let mut c = joined(&mut a, "C");
            let (mut pa, mut pb, mut pc) = Default::default();
            a.put(Kind::Settings, "prefs", json!({"theme":"dark","zoom":100}))
                .unwrap();
            converge(
                &t,
                &mut [(&mut a, &mut pa), (&mut b, &mut pb), (&mut c, &mut pc)],
            )
            .await;
            // Concurrent edits to different fields both survive.
            b.put(Kind::Settings, "prefs", json!({"theme":"light","zoom":100}))
                .unwrap();
            c.put(Kind::Settings, "prefs", json!({"theme":"dark","zoom":125}))
                .unwrap();
            converge(
                &t,
                &mut [(&mut a, &mut pa), (&mut b, &mut pb), (&mut c, &mut pc)],
            )
            .await;
            for s in [&a, &b, &c] {
                assert_eq!(
                    s.value(Kind::Settings, "prefs").unwrap(),
                    json!({"theme":"light","zoom":125}),
                    "{}",
                    t.label()
                );
            }
            assert_eq!(a.store.records.len(), c.store.records.len());
            // Nothing new: nothing moves.
            let o = sync(&mut a, &t, &mut pa).await.unwrap();
            assert_eq!(o, Outcome::default());
        }
    }
}
