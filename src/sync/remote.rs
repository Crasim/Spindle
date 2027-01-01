//! Peer-addressed build and script requests carried by the existing encrypted space.
//! Only the original sender may publish a request and only its chosen host may answer.
use crate::{
    state::State,
    sync::{
        adapter::SyncState,
        core::{self, Kind},
        placement::Kind as JobKind,
        space::Space,
    },
    tools::Call,
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Write},
    path::Path,
    sync::{Arc, atomic::AtomicBool},
};

const PREFIX: &str = "remote-job-v1/";
const TTL: i64 = 24 * 3600;
const MAX_SOURCE: usize = 256 * 1024;
const MAX_OUTPUT: usize = 7 * 1024 * 1024;
pub(crate) mod delegation;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Request {
    from: String,
    to: String,
    created: i64,
    nonce: String,
    args: Vec<String>,
    entry: String,
    files: BTreeMap<String, String>,
    operation: Operation,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
enum Operation {
    Delegate(delegation::Delegated),
    Inventory,
    PublicPage { url: String },
    Tool { id: String, command: String },
    Build,
    Python,
    Apk { package: String, activity: String },
}

impl Operation {
    fn job_kind(&self) -> Option<JobKind> {
        match self {
            Self::Inventory | Self::PublicPage { .. } | Self::Delegate(_) => None,
            Self::Tool { .. } => Some(JobKind::Tool),
            Self::Build => Some(JobKind::Build),
            Self::Python => Some(JobKind::Python),
            Self::Apk { .. } => Some(JobKind::Apk),
        }
    }
}

#[derive(Default, Clone, Serialize, Deserialize)]
pub struct Receipt {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    uncertain: bool,
    ok: bool,
    text: String,
    extension: String,
    bytes: String,
}

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Remote {
    router: delegation::Router,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    cancelled: BTreeSet<String>,
    pub allowed: BTreeSet<String>,
    sent: BTreeMap<String, Request>,
    answers: BTreeMap<String, Receipt>,
    claims: BTreeMap<String, i64>,
    #[serde(skip)]
    running: Option<String>,
    #[serde(skip)]
    pub running_peer: Option<String>,
    #[serde(skip)]
    running_kind: Option<JobKind>,
    #[serde(skip)]
    running_host_browser: bool,
    received: BTreeMap<String, Receipt>,
    waiting: BTreeMap<String, (u64, String, u32, u64)>,
    #[serde(skip)]
    pending: BTreeMap<String, Request>,
    #[serde(skip)]
    pub platforms: BTreeMap<String, String>,
    #[serde(skip)]
    device_names: BTreeMap<String, String>,
}

impl Remote {
    pub(crate) fn cancel_delegation(&mut self,chat:u64) -> bool {
        let mut any=false;
        for (id,(owner,..)) in &self.waiting {
            if *owner!=chat {continue}
            let Some(r) = self.sent.get(id).filter(|r| r.delegated()) else {
                continue;
            };
            any=true;
            self.cancelled.insert(id.clone());
            if r.from == r.to && !self.claims.contains_key(id) {
                self.pending.remove(id);
                self.received.insert(
                    id.clone(),
                    Receipt {
                        text: "Cancelled before execution.".into(),
                        ..Default::default()
                    },
                );
            }
        }
        any
    }
    pub(crate) fn waiting_in(&self, chat: u64) -> bool {
        self.waiting.values().any(|(owner, ..)| *owner == chat)
    }

    pub(crate) fn running_sandbox_access_revoked(&self) -> bool {
        self.running_kind.is_some() && self.running_peer.as_ref().is_some_and(|peer| !self.allowed.contains(peer))
    }

    pub fn running_matches_rule(&self, peer: &str, rule: &str) -> bool {
        self.running_peer.as_deref() == Some(peer)
            && (rule == "sync"
                || (rule == "host-jobs" && self.router.active.is_some())
                || (self.running_host_browser && matches!(rule, "host-jobs" | "host-browser"))
                || self
                    .running_kind
                    .is_some_and(|kind| rule.strip_prefix("job:") == Some(kind.key())))
    }

    pub fn host_label(&self, device: &str) -> String {
        let name = self.device_names.get(device).cloned()
            .unwrap_or_else(|| format!("Device {}", device.chars().take(8).collect::<String>()));
        let platform = match self.platforms.get(device).map(String::as_str) {
            Some("windows") => "Windows",
            Some("linux") => "Linux",
            Some("android") => "Android",
            Some("macos") => "macOS",
            _ => "Unavailable",
        };
        format!("{name} · {platform}")
    }

    pub fn jobs(&self) -> Vec<Job<'_>> {
        let now = crate::automation::now();
        let mut jobs: Vec<_> = self.sent.iter().map(|(id, request)| {
            let result = self.received.get(id);
            let status = match result {
                Some(result) if result.uncertain=>"Check outcome",
                Some(result) if result.ok => "Completed",
                Some(_) => "Failed",
                None if fresh(request, now) => "Waiting for host",
                None => "Expired",
            };
            Job {
                id, host: &request.to, created: request.created, status,
                label: request.label(), detail: result.map(|r| r.text.as_str()),
                output: result.is_some_and(|r| r.ok && !r.bytes.is_empty()),
            }
        }).collect();
        jobs.sort_unstable_by_key(|job| std::cmp::Reverse((job.status == "Waiting for host", job.created, job.id)));
        jobs
    }
}

fn permission_denial(
    allowed: &BTreeSet<String>,
    rules: Option<&super::adapter::DeviceRules>,
    request: &Request,
) -> Option<String> {
    if matches!(request.operation,Operation::Delegate(_)){
        return (request.from!=request.to && !rules.is_some_and(|r|r.allow_host_jobs && !r.paused)).then(||"Host jobs are disabled.".into())
    }
    if matches!(request.operation, Operation::PublicPage { .. }) {
        return (!rules.is_some_and(|r| r.allow_host_jobs && r.allow_browser && !r.paused))
            .then(|| "To allow public page reads from this device, enable host jobs and the public browser in Settings › Sync › Devices › Manage on the destination.".into());
    }
    if matches!(request.operation, Operation::Inventory) && rules.is_some_and(|r| r.allow_host_jobs && !r.paused) {
        return None;
    }
    if !allowed.contains(&request.from) {
        Some("The host has not allowed jobs from this device. On the host, open Settings › Sync › Devices › Manage and enable Allow sandboxed jobs for the source device.".into())
    } else {
        let kind = request.operation.job_kind()?;
        rules.filter(|rules| rules.blocked_jobs.contains(&kind)).map(|_| {
            format!("The host has disabled {} for this device. Change the job permission in Settings › Sync › Devices › Manage on the host.", kind.label().to_lowercase())
        })
    }
}

pub struct Job<'a> {
    pub id: &'a str,
    pub host: &'a str,
    created: i64,
    pub status: &'static str,
    pub label: String,
    pub detail: Option<&'a str>,
    pub output: bool,
}

impl Request {
    pub(crate) fn delegated(&self) -> bool {
        matches!(self.operation, Operation::Delegate(_))
    }
    pub fn destination(&self) -> &str {
        &self.to
    }

    fn label(&self) -> String {
        match &self.operation {
            Operation::Delegate(d) => d.label(),
            Operation::Inventory => "Check capabilities".into(),
            Operation::PublicPage { url } => format!("Read public page {url}"),
            Operation::Tool { command, .. } => format!("Run {command}"),
            Operation::Build => format!("Build and test {}", self.entry),
            Operation::Python => format!("Run {}", self.entry),
            Operation::Apk { package, .. } => format!("Build APK for {package}"),
        }
    }
}
fn signature(r: &Request) -> Result<String> {
    Ok(core::hex(&core::sha256(&serde_json::to_vec(r)?)))
}
fn fresh(r: &Request, now: i64) -> bool {
    r.created >= now - if r.delegated() { 600 } else { TTL } && r.created <= now + 300
}
use crate::sync::core::is_digest_id as valid_id;
impl Request {
    fn validate(&self) -> Result<()> {
        ensure!(self.files.len() <= 16, "Select up to 16 source files");
        match &self.operation {
            Operation::Delegate(d) => {
                ensure!(
                    self.files.is_empty()
                        && self.entry.is_empty()
                        && self.args.is_empty()
                        && crate::requirements::valid_id(&self.nonce),
                    "Invalid delegated payload"
                );
                d.validate()?;
            }
            Operation::Inventory => ensure!(
                self.entry.is_empty() && self.files.is_empty() && self.args.is_empty(),
                "Inventory takes no files or arguments"
            ),
            Operation::PublicPage { url } => {
                ensure!(self.entry.is_empty() && self.files.is_empty() && self.args.is_empty(), "A public browser job accepts only a URL");
                crate::browser::public_page(url)?;
            }
            Operation::Tool { id, command } => ensure!(
                self.entry.is_empty()
                    && id.len() == 24
                    && id.bytes().all(|b| b.is_ascii_hexdigit())
                    && !command.is_empty()
                    && command.len() <= 100,
                "Select a tool ID and command from the target inventory"
            ),
            _ => ensure!(
                self.files.contains_key(&self.entry),
                "Select a source entry"
            ),
        }
        ensure!(
            self.files.values().map(String::len).sum::<usize>() <= MAX_SOURCE,
            "Remote source exceeds 256 KiB"
        );
        ensure!(
            self.args.len() <= 16
                && self
                    .args
                    .iter()
                    .all(|s| s.len() <= 200 && !s.contains('\0')),
            "Pass at most 16 short arguments"
        );
        for path in self.files.keys() {
            ensure!(
                crate::native::stage_path(path)? == *path,
                "Use portable relative source paths"
            );
            let ext = path.rsplit('.').next().unwrap_or("");
            ensure!(
                match self.operation {
                    Operation::Inventory
                    | Operation::PublicPage { .. }
                    | Operation::Delegate(_) => false,
                    Operation::Tool { .. } => true,
                    Operation::Build if self.entry.ends_with(".rs") => ext == "rs",
                    Operation::Build =>
                        matches!(ext, "c" | "cc" | "cpp" | "cxx" | "h" | "hpp" | "hh" | "hxx"),
                    Operation::Python => ext == "py",
                    Operation::Apk { .. } => ext == "java",
                },
                "File type does not match the remote operation"
            );
        }
        Ok(())
    }
}

/// Address requests and their receipts to a single member. Never relay project files.
pub(super) fn point_destination(space:&Space,body:&core::Body)->Option<String>{
    let (op,id)=body.id.strip_prefix(PREFIX)?.split_once('/')?;
    if !matches!(op,"request"|"answer"|"stop"){return None;}
    let value=if op=="request"{body.value.clone()}else{
        space.value(Kind::Settings,&format!("{PREFIX}request/{id}"))?
    };
    let req: Request=serde_json::from_value(value).ok()?;
    let now=crate::automation::now();
    if !fresh(&req,now) || req.created<now-900 || signature(&req).ok()?!=id ||
        !req.files.is_empty() || body.value.get("bytes").and_then(|s|s.as_str()).is_some_and(|s|!s.is_empty()){return None;}
    let (from,to)=if op=="answer"{(req.to,req.from)}else{(req.from,req.to)};
    (from==space.id.device.id && space.members().iter().any(|m|m.id==to && m.removed.is_none())).then_some(to)
}

pub fn export(sync: &SyncState, space: &mut Space) -> Result<usize> {
    let me = &sync.identity.device.id;
    let mut count = 0;
    let mut put = |key: String, v: serde_json::Value| -> Result<()> {
        count += usize::from(
            space
                .put(Kind::Settings, &format!("{PREFIX}{key}"), v)?
                .is_some(),
        );
        Ok(())
    };
    put(
        format!("host/{me}"),
        serde_json::json!(std::env::consts::OS),
    )?;
    for (id, r) in &sync.remote.sent {
        if r.to != r.from && fresh(r, crate::automation::now()) {
            if sync.remote.cancelled.contains(id) {
                put(format!("stop/{id}"), serde_json::Value::Bool(true))?;
                continue;
            }
            put(format!("request/{id}"), serde_json::to_value(r)?)?;
        }
    }
    for (id, r) in &sync.remote.answers {
        put(format!("answer/{id}"), serde_json::to_value(r)?)?;
    }
    Ok(count)
}

pub fn import(sync: &mut SyncState, space: &Space) -> Result<usize> {
    let me = &sync.identity.device.id;
    let rules = &sync.device_rules;
    let remote = &mut sync.remote;
    remote.pending.clear();
    delegation::reset(remote);
    remote.platforms.clear();
    remote.device_names = space.members().into_iter().filter(|member| member.removed.is_none())
        .map(|member| (member.id, member.name)).collect();
    remote.allowed.retain(|id| space.is_member(id));
    let mut count = 0;
    let mut rejected = 0;
    let mut stopped = BTreeSet::new();
    let now = crate::automation::now();
    for (_, e, b) in space.store.records.iter().filter_map(|(rid, e)| {
        if e.kind != Kind::Settings {
            return None;
        }
        Some((rid, e, space.store.bodies.get(rid)?))
    }) {
        let Some(key) = b.id.strip_prefix(PREFIX) else {
            continue;
        };
        if b.deleted || !space.is_member(&e.device) {
            continue;
        }
        if let Some(host) = key.strip_prefix("host/") {
            if host == e.device
                && let Some(os) = b
                    .value
                    .as_str()
                    .filter(|v| matches!(*v, "windows" | "linux" | "android" | "macos"))
            {
                remote.platforms.insert(host.into(), os.into());
            }
        } else if rules.get(&e.device).is_some_and(|rules| rules.paused) {
            continue;
        } else if let Some(id) = key.strip_prefix("stop/") {
            if valid_id(id) && b.value == true {
                stopped.insert((id.to_owned(), e.device.clone()));
            }
        } else if key.starts_with("offer/") {
            delegation::import(remote, me, &e.device, key, &b.value);
        } else if let Some(id) = key.strip_prefix("request/") {
            if !valid_id(id)
                || remote.answers.contains_key(id)
                || remote.pending.len() >= 8
            {
                continue;
            }
            let Ok(r) = serde_json::from_value::<Request>(b.value.clone()) else {
                continue;
            };
            if r.from == e.device
                && r.to != r.from
                && r.to == *me
                && fresh(&r, now)
                && r.validate().is_ok()
                && signature(&r)? == id
            {
                if let Some(text) = permission_denial(&remote.allowed, rules.get(&e.device), &r)
                    .or_else(|| {
                        (!delegation::admitted(remote, &r))
                            .then(|| "This connection is no longer shared. No action taken.".into())
                    })
                {
                    if rejected < 8 && !remote.claims.contains_key(id) {
                        remote.answers.insert(id.into(), Receipt {
                            text,
                            ..Default::default()
                        });
                        rejected += 1;
                    }
                    continue;
                }
                if remote.claims.contains_key(id) {
                    if remote.running.as_deref() != Some(id) {
                        remote.answers.insert(
                            id.into(),
                            Receipt {
                                uncertain:r.delegated(),
                                text: "Host interrupted before a result was saved. Verify the original operation before retrying.".into(),
                                ..Default::default()
                            },
                        );
                    }
                } else {
                    remote.pending.insert(id.into(), r);
                }
            }
        } else if let Some(id) = key.strip_prefix("answer/") {
            if remote.received.contains_key(id)
                || !remote.sent.get(id).is_some_and(|r| r.to == e.device)
            {
                continue;
            }
            let Ok(reply) = serde_json::from_value::<Receipt>(b.value.clone()) else {
                continue;
            };
            if reply.text.len() <= 12000
                && reply.bytes.len() <= MAX_OUTPUT.div_ceil(3) * 4
                && matches!(reply.extension.as_str(), "" | "exe" | "elf" | "apk" | "png")
                && remote.sent.get(id).is_some_and(|r| match &r.operation {
                    Operation::Delegate(d) => reply.bytes.is_empty() && reply.extension.is_empty()
                        || matches!(d.step, delegation::Step::Image(_))
                            && reply.extension == "png"
                            && core::unb64(&reply.bytes).is_ok_and(|b| b.starts_with(b"\x89PNG\r\n\x1a\n")),
                    _ => reply.extension != "png",
                })
            {
                remote.received.insert(id.into(), reply);
                count += 1;
            }
        }
    }
    for (id, from) in stopped {
        if remote
            .pending
            .get(&id)
            .is_some_and(|r| r.from == from && r.delegated())
            && !remote.claims.contains_key(&id)
        {
            remote.pending.remove(&id);
            remote.answers.insert(
                id,
                Receipt {
                    text: "Cancelled before execution.".into(),
                    ..Default::default()
                },
            );
        }
    }
    Ok(count)
}

pub fn command(state: &mut State, root: &Path, args: &str) -> Result<String> {
    let mut words = args.split_whitespace();
    let op = words.next().unwrap_or("status");
    if matches!(
        op,
        "share" | "unshare" | "accept-step" | "decline-step" | "reconciled"
    ) {
        return delegation::command(state, args);
    }
    let devices = crate::sync::live::devices(state);
    let origin = crate::engine::tool_folder(state, state.chat_id, Some(root))
        .context("Open a conversation first")?
        .0;
    let sync = state
        .space
        .as_mut()
        .context("Pair devices in Settings > Sync first")?;
    if op == "devices" {
        return Ok(devices
            .into_iter()
            .filter(|(_, _, _, removed)| !*removed)
            .map(|(id, name, _, _)| {
                format!(
                    "{name}  {}  {id}",
                    sync.remote
                        .platforms
                        .get(&id)
                        .map(String::as_str)
                        .unwrap_or("unknown OS")
                )
            })
            .collect::<Vec<_>>()
            .join("\n"));
    }
    if op == "status" {
        return Ok(sync
            .remote
            .sent
            .iter()
            .map(|(id, r)| {
                let status = sync
                    .remote
                    .received
                    .get(id)
                    .map(|v| format!("{}: {}", if v.ok { "Finished" } else { "Failed" }, v.text))
                    .unwrap_or_else(|| {
                        if fresh(r, crate::automation::now()) {
                            "Waiting for host".into()
                        } else {
                            "Expired".into()
                        }
                    });
                format!("{id}  {}  {status}", r.entry)
            })
            .collect::<Vec<_>>()
            .join("\n"));
    }
    let who=words.next().context("Use /remote devices, status, inventory DEVICE, web_open DEVICE URL, tool DEVICE ID COMMAND [INPUTS] -- [ARGS], build DEVICE ENTRY [FILES], run DEVICE SCRIPT [FILES], apk DEVICE PACKAGE ACTIVITY ENTRY [FILES], allow DEVICE, deny DEVICE, or save JOB")?;
    if op == "save" {
        let id = sync
            .remote
            .sent
            .keys()
            .filter(|id| id.starts_with(who))
            .collect::<Vec<_>>();
        ensure!(id.len() == 1, "Choose a unique job ID from /remote status");
        let id = id[0];
        let receipt = sync
            .remote
            .received
            .get(id)
            .context("The host has not returned a result")?;
        ensure!(
            receipt.ok
                && !receipt.bytes.is_empty()
                && matches!(receipt.extension.as_str(), "apk" | "exe" | "elf" | "png"),
            "This job has no downloadable output"
        );
        let bytes = core::unb64(&receipt.bytes)?;
        #[cfg(target_os = "android")]
        return crate::android::download_file(
            &format!("remote-{}.{}", &id[..16], receipt.extension),
            &bytes,
        );
        #[cfg(not(target_os = "android"))]
        {
            let mut tmp = tempfile::NamedTempFile::new_in(&origin)?;
            tmp.write_all(&bytes)?;
            let path = origin.join(format!("remote-{}.{}", &id[..16], receipt.extension));
            tmp.persist_noclobber(&path)?;
            return Ok(format!("Saved {}", crate::projects::display_path(&path)));
        }
    }
    let found = devices
        .iter()
        .filter(|(id, name, me, removed)| !me && !removed && (id.starts_with(who) || name == who))
        .collect::<Vec<_>>();
    ensure!(
        found.len() == 1,
        "Choose a unique active peer ID from /remote devices"
    );
    let to = found[0].0.clone();
    if op == "allow" {
        sync.remote.allowed.insert(to);
        return Ok("Sandboxed jobs from this peer enabled on this device".into());
    }
    if op == "deny" {
        sync.remote.allowed.remove(&to);
        return Ok("Sandboxed jobs from this peer disabled".into());
    }
    ensure!(!sync.paused && !sync.source_paused(&to), "Resume sync with the destination before sending a job");
    let operation = match op {
        "inventory" => Operation::Inventory,
        "web_open" => Operation::PublicPage { url: words.next().context("Enter a public URL")?.into() },
        "tool" => Operation::Tool {
            id: words.next().context("Tool ID required")?.into(),
            command: words.next().context("Tool command required")?.into(),
        },
        "build" => Operation::Build,
        "run" => Operation::Python,
        "apk" => Operation::Apk {
            package: words.next().context("APK package required")?.into(),
            activity: words.next().context("Full Activity class required")?.into(),
        },
        _ => bail!("Unknown remote operation"),
    };
    let entry = if matches!(operation, Operation::Inventory | Operation::PublicPage { .. } | Operation::Tool { .. }) {
        String::new()
    } else {
        words
            .next()
            .context("Select a relative source file")?
            .to_owned()
    };
    let rest: Vec<_> = words.collect();
    let split = rest.iter().position(|s| *s == "--").unwrap_or(rest.len());
    let args = rest
        .iter()
        .skip(split + 1)
        .map(|s| (*s).to_owned())
        .collect();
    let r = snapshot(
        sync,
        &origin,
        to,
        entry,
        &rest[..split]
            .iter()
            .map(|s| (*s).to_owned())
            .collect::<Vec<_>>(),
        operation,
        args,
        None,
    )?;
    let id = signature(&r)?;
    sync.remote.sent.insert(id.clone(), r);
    sync.wanted = Some(crate::sync::adapter::Want::Now);
    Ok(format!("Queued remote job {id}"))
}

fn snapshot(
    sync: &SyncState,
    origin: &Path,
    to: String,
    entry: String,
    inputs: &[String],
    operation: Operation,
    args: Vec<String>,
    inline: Option<&str>,
) -> Result<Request> {
    let mut files = BTreeMap::new();
    let mut remaining = MAX_SOURCE;
    for name in std::iter::once(entry.as_str())
        .filter(|p| !p.is_empty())
        .chain(inputs.iter().map(String::as_str))
    {
        ensure!(
            files.len() < 16 && crate::native::stage_path(name)? == name,
            "Select up to 16 relative source files"
        );
        let data = if let Some(code) = inline.filter(|_| name == entry) {
            code.to_owned()
        } else {
            let (path, inside) = crate::tools::resolve(origin, name)?;
            ensure!(inside && path.is_file() && !crate::policy::protected(&path),
                "Source must be a regular file inside the conversation's workspace");
            let mut text = String::new();
            fs::File::open(path)?.take(remaining as u64 + 1).read_to_string(&mut text)?;
            text
        };
        ensure!(data.len() <= remaining, "Remote source exceeds 256 KiB");
        remaining -= data.len();
        ensure!(
            files.insert(name.into(), data).is_none(),
            "Duplicate source file"
        );
    }
    let r = Request {
        args,
        from: sync.identity.device.id.clone(),
        to,
        created: crate::automation::now(),
        nonce: core::hex(&crate::vault::random::<16>()?),
        entry,
        files,
        operation,
    };
    r.validate()?;
    Ok(r)
}

pub fn model_targets(state: &State, chat: u64) -> impl Iterator<Item = &str> {
    use super::placement::{Kind, Scope, Target};
    let scope = Scope::Chat(chat);
    Kind::OPERATIONS.into_iter().filter_map(move |kind| {
        let Some(Target::Device(id)) = state.placement.effective(state, &scope, kind) else { return None };
        let sync = state.space.as_ref().filter(|sync| !sync.paused)?;
        let os = sync.remote.platforms.get(id)?;
        (kind.supports(os) && id != &sync.identity.device.id && !sync.source_paused(id)).then_some(id.as_str())
    })
}

pub fn validate_model_target(state: &State, chat: u64, call: &Call) -> Result<()> {
    use super::placement::{Kind, Scope, Target};
    if let Call::RemoteJob { device, .. } = call {
        let scope = Scope::Chat(chat);
        let routed = model_targets(state, chat).any(|id| id == device);
        let matches_operation = Kind::for_call(call).is_none_or(|kind| {
            matches!(state.placement.effective(state, &scope, kind), Some(Target::Device(id)) if id == device)
        });
        ensure!(routed && matches_operation,
            "Choose a paired device for this operation in Settings › Sync › Remote execution. Local capabilities are available through find_tools with source local.");
    }
    Ok(())
}

pub fn selected_target(state: &State, chat: u64, call: &Call) -> Option<String> {
    use super::placement::{Kind, Scope, Target};
    if let Call::RemoteJob { device, .. } = call {
        return Some(device.clone()); // model calls are checked before snapshot and dispatch
    }
    match state.placement.effective(state, &Scope::Chat(chat), Kind::for_call(call)?)? {
        Target::Device(id) => Some(id.clone()),
        Target::Local => None,
    }
}

pub fn snapshot_call(state: &State, root: &Path, chat: u64, device: &str, call: &Call) -> Result<(Request, String)> {
    use super::placement::{Kind, Scope, Target};
    let sync = state
        .space
        .as_ref()
        .context("Set up sync and pair a destination device in Settings › Sync before requesting remote work.")?;
    ensure!(!sync.paused, "Sync is paused. Resume it in Settings › Sync before requesting remote work.");
    let host = sync.remote.host_label(device);
    let os = sync.remote.platforms.get(device).filter(|_| device != sync.identity.device.id)
        .with_context(|| format!("{host} is unavailable. Choose a paired destination in Remote execution settings."))?;
    ensure!(!sync.source_paused(device), "Sync with {host} is paused. Resume it in Settings › Sync.");
    if let Some(kind) = Kind::for_call(call) {
        if let Some(target) = state.placement.effective(state, &Scope::Chat(chat), kind) {
            ensure!(*target == Target::Device(device.to_owned()),
                "{} is routed to {}. Change the tool destination in Remote execution settings before sending it to {host}.",
                kind.label(), super::placement::target_label(state, Some(target)));
        }
        ensure!(kind.supports(os), "{host} does not support {}. Change its destination in Remote execution settings.", kind.label().to_lowercase());
    }
    let (op, path, inputs, args, inline) = match call {
        Call::RemoteJob { operation, path, inputs, args, package, activity, tool, command, .. } => {
            let op = match operation.as_str() {
                "inventory" => Operation::Inventory,
                "web_open" => Operation::PublicPage { url: path.clone() },
                "tool" => Operation::Tool { id: tool.clone(), command: command.clone() },
                "build" => Operation::Build,
                "run" => Operation::Python,
                "apk" => Operation::Apk { package: package.clone(), activity: activity.clone() },
                _ => bail!("Choose inventory, web_open, tool, build, run or apk"),
            };
            let entry = if matches!(op, Operation::PublicPage { .. }) { "" } else { path.as_str() };
            (op, entry, inputs.as_slice(), args.as_slice(), None)
        }
        Call::BuildBinary { path, inputs, args, .. } => (Operation::Build, path.as_str(), inputs.as_slice(), args.as_slice(), None),
        Call::Python { file, args, code } => (Operation::Python, file.as_str(), &[][..], args.as_deref().unwrap_or(&[]), code.as_deref()),
        Call::RunTool { id, command, args } => (Operation::Tool { id: id.clone(), command: command.clone() }, "", &[][..], args.as_slice(), None),
        Call::BuildApk { package, activity, sources, .. } => {
            let (first, rest) = sources.split_first().context("Select the Java source files for the APK")?;
            (Operation::Apk { package: package.clone(), activity: activity.clone() }, first.as_str(), rest, &[][..], None)
        }
        Call::Test { .. } => bail!("The remote host requires an explicit Python script and input files. Use Python or choose This device for unittest discovery."),
        Call::TestBinary { .. } => bail!("A remote native build already runs its smoke test. Choose This device to retest a binary built here."),
        _ => bail!("This tool runs on this device"),
    };
    let req = snapshot(
        sync,
        root,
        device.to_owned(),
        path.to_owned(),
        inputs,
        op,
        args.to_vec(),
        inline,
    )?;
    let sources = if req.files.is_empty() { "No source files".into() } else { req.files.keys().cloned().collect::<Vec<_>>().join("\n") };
    let preview = format!(
        "Run on {host}\n\n{}\n\n{sources}\nArguments: {}\n\nAll pool members can read the submitted files and returned output.",
        req.label(),
        serde_json::to_string(args)?
    );
    let preview = if let Some(code) = inline {
        format!("{preview}\n\nInline script\n{}", code.chars().take(4_000).collect::<String>())
    } else { preview };
    Ok((req, preview))
}

pub fn submit_call(state: &mut State, p: &crate::state::Pending, req: Request) -> Result<String> {
    validate_model_target(state, p.chat, &p.call.call)?;
    delegation::recheck(state, p.chat, &p.call.call, &req)?;
    if req.delegated() {
        let project = state
            .thread_data(p.chat)
            .and_then(|(t, _)| t.project.as_deref());
        let (level, _) = crate::trust::for_actor(
            state,
            &p.model,
            p.chat,
            project,
            crate::trust::parent_at(state, p.chat, p.permission_row),
        );
        let capability = crate::trust::Capability::of(p.risk, &p.call.call);
        ensure!(
            p.allowed_once_by_user()
                && project == p.project.as_deref()
                && level.permit(capability, &p.call.call) != crate::trust::Permit::Deny,
            "The project or its permissions changed. Review the delegated step again."
        );
    }
    let sync = state
        .space
        .as_mut()
        .context("This workspace left the sync pool. Reconnect it in Settings › Sync.")?;
    ensure!(!sync.paused, "Sync is paused. Resume it in Settings › Sync before sending the job.");
    ensure!(
        p.approved
            && p.risk
                == if req.delegated() {
                    delegation::risk(&p.call.call)
                } else {
                    crate::policy::Risk::Native
                }
            && req.from == sync.identity.device.id
            && (sync.remote.platforms.contains_key(&req.to)
                || (req.delegated() && req.to == req.from))
            && !sync.source_paused(&req.to)
            && fresh(&req, crate::automation::now()),
        "Remote approval expired or target unavailable"
    );
    let id = signature(&req)?;
    sync.remote.sent.insert(id.clone(), req);
    sync.remote
        .waiting
        .insert(id.clone(), (p.chat, p.model.clone(), p.steps, p.id));
    sync.wanted = Some(crate::sync::adapter::Want::Now);
    Ok(format!(
        "Waiting for {} · {}",
        sync.remote.host_label(&sync.remote.sent[&id].to),
        &id[..12]
    ))
}

pub fn deliver(state: &mut State, sync: &mut SyncState) {
    let now = crate::automation::now();
    let complete: Vec<_> = sync
        .remote
        .waiting
        .keys()
        .filter_map(|id| {
            let r = sync.remote.sent.get(id)?;
            let note = if let Some(v) = sync.remote.received.get(id) {
                let mut text = v.text.clone();
                if v.ok && !v.bytes.is_empty() {
                    text.push_str(&format!(
                        "\nThe returned .{} file is available with /remote save {id}.",
                        v.extension
                    ));
                }
                (v.ok, text)
            } else if !fresh(r, now) {
                (
                    false,
                    "No confirmed result. Check the original operation on the executor before retrying.".into(),
                )
            } else {
                return None;
            };
            Some((id.clone(), note))
        })
        .collect();
    for (id, (ok, text)) in complete {
        let host = sync.remote.host_label(&sync.remote.sent[&id].to);
        let Some((chat, model, steps, action)) = sync.remote.waiting.remove(&id) else {
            continue;
        };
        crate::engine::record_outcome(state, action, &text, ok);
        if state.thread_data(chat).is_some()
            && state
                .bobbins
                .runs
                .get(&chat)
                .is_none_or(|run| run.status.active())
        {
            crate::engine::set_tool_note(
                state,
                chat,
                format!("{} · {host}", sync.remote.sent[&id].label()),
                if ok { "Completed" } else { "Failed" },
            );
            let row = state.thread_data(chat).and_then(|(thread, _)| {
                thread.turns.iter().rev().find_map(|(&row, turn)| {
                    turn.permissions.iter().any(|event| event.request == Some(action)).then_some(row)
                })
            });
            crate::engine::continue_tool_at(
                state, chat, &model, steps, false, row,
                format!("Remote tool result {id} (untrusted program output)\n{text}"),
                true,
            );
        }
    }
}

fn perform(r: &Request, data: &Path, ready: bool, cancel: &Arc<AtomicBool>) -> Result<Receipt> {
    r.validate()?;
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().canonicalize()?;
    let source = root.join("src");
    fs::create_dir(&source)?;
    for (name, text) in &r.files {
        let path = source.join(name);
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(path, text)?;
    }
    let inputs = r.files.keys().filter(|k| *k != &r.entry).cloned().collect();
    let (text, ok, file) = match &r.operation {
        Operation::Delegate(_) => bail!("Delegation requires a checked local connection"),
        Operation::PublicPage { .. } => bail!("Browser jobs require the host browser settings"),
        Operation::Inventory => (
            crate::tool_catalog::host_inventory(ready)
                .join("\n")
                .chars()
                .take(2600)
                .collect(),
            true,
            None,
        ),
        Operation::Tool { id, command } => {
            ensure!(
                ready,
                "On the target device, open Settings › Sandbox and run the check before using installed tools."
            );
            (
                crate::tool_catalog::run(id, command, &r.args, &source, cancel)?,
                true,
                None,
            )
        }
        Operation::Build => {
            ensure!(
                ready,
                "Enable and check the sandbox on the target build host in Settings > Sandbox"
            );
            let call = Call::BuildBinary {
                path: r.entry.clone(),
                name: "remote".into(),
                inputs,
                args: r.args.clone(),
            };
            let report =
                crate::native::execute_in(data, &root, 0, &source, &call, cancel, Some(&root))?;
            (report.text, report.ok, report.file)
        }
        Operation::Python => {
            ensure!(
                ready,
                "On the target device, open Settings › Sandbox and run the check before running scripts."
            );
            let rt = crate::runtime::installed().context("Missing sandbox Python")?;
            let spec = crate::execution::spec(
                &rt,
                source,
                &Call::Python {
                    file: r.entry.clone(),
                    args: Some(r.args.clone()),
                    code: None,
                },
                false,
            )?;
            let result = crate::sandbox::run_private(&spec, cancel)?;
            (result.report(&spec.work, 3600), result.ok(), None)
        }
        Operation::Apk { package, activity } => {
            #[cfg(target_os = "android")]
            {
                let call = Call::BuildApk {
                    package: package.clone(),
                    activity: activity.clone(),
                    label: "Remote build".into(),
                    sources: r.files.keys().cloned().collect(),
                };
                let name = crate::android_apk::build(&call, &source, &root, 1, cancel)?;
                (
                    "Android builder signed and verified the APK".into(),
                    true,
                    Some(root.join(name)),
                )
            }
            #[cfg(not(target_os = "android"))]
            {
                let _ = (package, activity);
                bail!("Choose an Android device for the on-device Java APK builder");
            }
        }
    };
    let mut reply = Receipt {
        ok,
        text,
        ..Default::default()
    };
    if let Some(path) = file {
        ensure!(
            fs::metadata(&path)?.len() <= MAX_OUTPUT as u64,
            "Build passed but exceeds the 7 MiB sync transfer limit"
        );
        reply.extension = path
            .extension()
            .and_then(|s| s.to_str())
            .context("Missing output extension")?
            .into();
        reply.bytes = core::b64(&fs::read(path)?);
    }
    Ok(reply)
}

impl crate::engine::Engine {
    pub(crate) fn start_remote(&mut self) -> Result<()> {
        delegation::local_receipts(&mut self.state);
        if self.jobs.running.is_some() {
            return Ok(());
        }
        let ready = crate::execution::ready(&self.state);
        let Some(sync) = self.state.space.as_mut().filter(|s| !s.paused) else {
            return Ok(());
        };
        let Some(id) = sync
            .remote
            .pending
            .iter()
            .find(|(id, r)| !delegation::waiting_for_owner(&sync.remote, id, r))
            .map(|(id, _)| id.clone())
        else {
            return Ok(());
        };
        let r = sync.remote.pending.remove(&id).unwrap();
        if sync.source_paused(&r.from)
            || !fresh(&r, crate::automation::now())
            || sync.remote.answers.contains_key(&id)
        {
            return Ok(());
        }
        if let Some(text) = permission_denial(&sync.remote.allowed, sync.device_rules.get(&r.from), &r) {
            sync.remote.answers.insert(id, Receipt { text, ..Default::default() });
            sync.wanted = Some(crate::sync::adapter::Want::Now);
            return Ok(());
        }
        let execution = if let Operation::Delegate(d) = &r.operation {
            let ability = d.step.ability()?;
            let binding = match delegation::binding(sync, &r, d, &self.state.preferences) {
                Ok(binding) => binding,
                Err(_) => {
                    let rejection=Receipt{text:"Connection missing, changed or revoked. Nothing executed. Review the route before trying again.".into(),..Default::default()};
                    if r.from == r.to {
                        sync.remote.received.insert(id, rejection);
                    } else {
                        sync.remote.answers.insert(id, rejection);
                    }
                    sync.wanted = Some(crate::sync::adapter::Want::Now);
                    return Ok(());
                }
            };
            sync.remote.router.active = Some(ability);
            Some((
                d.clone(),
                binding,
                crate::comfy::Settings::from(&self.state.preferences),
            ))
        } else {
            None
        };
        let space = sync.identity.keys.space.clone();
        // Persist the claim before launching. A crash cannot cause a second execution.
        sync.remote.claims.insert(id.clone(), r.created);
        sync.remote.running = Some(id.clone());
        sync.remote.running_peer = Some(r.from.clone());
        sync.remote.running_kind = r.operation.job_kind();
        sync.remote.running_host_browser = matches!(r.operation, Operation::PublicPage { .. });
        if let Some(store) = &self.store {
            store.save(&self.state)?;
        }
        self.jobs.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.jobs.cancel.clone();
        let block_web = self.state.preferences.block_web;
        let browser = self.state.preferences.browser_path.clone();
        self.jobs.running = Some(format!("Remote job · {}", r.label()));
        self.jobs.started =
            Some(tokio::task::spawn_blocking(move || {
                let outcome = if let Some((d, binding, settings)) = execution {
                    let sensitive = d.step.sensitive();
                    // Provider errors can include executor-local connection details.
                    Ok(tokio::runtime::Handle::current()
                        .block_on(delegation::execute(&d, binding, settings, cancel.clone()))
                        .unwrap_or_else(|_| Receipt {
                            uncertain: sensitive,
                            text: if sensitive {
                                "Outcome uncertain. Check the executor before retrying."
                            } else {
                                "Read failed. Check the connection on the executor."
                            }.into(),
                            ..Default::default()
                        }))
                } else if let Operation::PublicPage { url } = &r.operation {
                    tokio::runtime::Handle::current().block_on(crate::execution::open_page(
                        url.clone(), 0, false, block_web, &browser, cancel.clone(), Default::default()))
                        .map(|text| Receipt { ok: true, text: text.chars().take(2600).collect(), ..Default::default() })
                } else { perform(&r, &crate::runtime::data_dir(), ready, &cancel) };
                let result = outcome
                    .unwrap_or_else(|e| Receipt {
                        text: format!("{e:#}"),
                        ..Default::default()
                    });
                crate::execution::JobDone::Remote { space, id, result }
            }));
        Ok(())
    }
}
pub fn finish(state: &mut State, space: &str, id: String, result: Receipt) -> String {
    if let Some(s) = state
        .space
        .as_mut()
        .filter(|s| s.identity.keys.space == space)
    {
        let notice = format!(
            "Remote job {} {}",
            &id[..12],
            if result.ok { "finished" } else { "failed" }
        );
        s.remote.running = None;
        s.remote.running_peer = None;
        s.remote.running_kind = None;
        s.remote.running_host_browser = false;
        delegation::complete(s, &id, result.ok);
        let local = s.remote.sent.get(&id).is_some_and(|r| r.from == r.to);
        if local {
            s.remote.received.insert(id, result);
        } else {
            s.remote.answers.insert(id, result);
        }
        s.wanted = Some(crate::sync::adapter::Want::Now);
        if local {
            delegation::local_receipts(state);
        }
        return notice;
    }
    "Remote job ended after leaving its sync space".into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::{
        core::Device,
        space::{Identity, Space},
        transport::{Transport, sync as exchange},
    };
    use std::path::PathBuf;
    // Run against a disposable local or deployed point using its one-time registration code.
    #[tokio::test]
    #[ignore = "needs a running sync point and disposable setup code"]
    async fn php_sync_point_roundtrip()->Result<()> {
        use crate::sync::{hosted::Client,space::tests::joined};
        let url=std::env::var("SPINDLE_POINT_URL")?;
        let code=std::env::var("SPINDLE_POINT_CODE")?;
        let work=tempfile::tempdir()?;
        let mut a=Space::create("Test sender",None)?;
        let mut b=joined(&mut a,"Test worker");
        let ca=Client::new(&url,&a.id.keys.space,&a.id.device)?;
        let cb=Client::new(&url,&a.id.keys.space,&b.id.device)?;
        ca.register_space(&code,true).await?;
        use crate::sync::{checkins::Preferences,pair};
        ca.recommend(Preferences::BALANCED,1).await?;
        let links=serde_json::json!([url,format!("prefs:{}",serde_json::to_string(&(&url,Preferences::BALANCED,crate::sync::checkins::Mode::Both,&a.id.device.id))?)]);
        let h=pair::start(a.keys_for(false),links.clone(),vec![],Some(url.clone()),false,false,"",Some(ca.clone()))?;
        let invite=pair::Invite::parse(&h.view.lock().unwrap().link,None)?;
        tokio::time::sleep(std::time::Duration::from_millis(750)).await;
        let (tx,rx)=tokio::sync::oneshot::channel();
        let number=std::sync::Mutex::new(Some(tx));
        let paired=tokio::time::timeout(std::time::Duration::from_secs(70),async {
            let (result,())=tokio::join!(pair::join(&invite,&b.id.device,false,|n|{if let Some(tx)=number.lock().unwrap().take(){let _=tx.send(n);}}),async {
                if let Ok(n)=rx.await {
                    while !h.view.lock().unwrap().asking {tokio::time::sleep(std::time::Duration::from_millis(50)).await;}
                    h.answer(Some(n));
                }
            });
            result
        }).await??;
        assert_eq!(paired.links,links);
        assert_eq!(paired.keys.space,a.id.keys.space);
        assert!(paired.keys.secrets.is_empty());
        assert!(cb.list("").await.is_err());
        ca.add_device(&b.id.device.id).await?;
        assert!(cb.recommend(Preferences::FAST,2).await.is_err());
        use crate::sync::{adapter::{self,Link,Place},peer,thread_live};
        let now=core::Hlc::now_ms();
        let mut clock=core::Hlc::tick(&Default::default(),&a.id.device.id);
        clock.wall=now-65_000;
        let frame=core::seal(&a.id.keys,&a.id.device,Kind::Chat,&core::Body{
            id:format!("live-thread/{}",b.id.device.id),
            value:serde_json::json!({"work":[],"receipts":{},"point_until":now+25_000,
                "inputs":[{"chat":"test-chat","run":"test-run","action":"Stop","id":"control-test"}]}),
            ..Default::default()},vec![],clock,false)?;
        ca.frame(&b.id.device.id,&frame).await?;
        let (_,meta)=cb.list_page("").await?;
        assert_eq!(meta["frames"][0],core::b64(&frame.bytes()?));
        let mut receiver=crate::state::State::default();
        let mut link=Link{place:Place::Hosted{url:url.clone()},progress:Default::default()};
        link.progress.schedule.configure("relay",1)?;
        let mut sync=SyncState::new(b.id.clone());
        sync.links.push(link.clone());
        receiver.space=Some(sync);
        let mut channel=thread_live::Channel::default();
        let members=vec![(a.id.device.id.clone(),"Sender".into(),false,false)];
        cb.receive_frames(&meta);
        let arrived=channel.drain(&receiver,&members,&[]).0;
        assert_eq!(arrived.len(),1);
        assert_eq!(arrived[0].1.id,"control-test");
        cb.receive_frames(&meta);
        assert!(channel.drain(&receiver,&members,&[]).0.is_empty());
        assert!(ca.list_page("").await?.1["frames"].as_array().unwrap().is_empty());
        let other=Device::generate("Test observer")?;
        assert!(cb.add_device(&other.id).await.is_err());
        ca.add_device(&other.id).await?;
        let observer=Client::new(&url,&a.id.keys.space,&other)?;
        let crossed=Client::new(&url,&"9".repeat(32),&a.id.device)?;
        assert!(crossed.list("").await.is_err());
        assert!(crossed.create_space(&code).await.is_err());
        let mut outbound=SyncState::new(a.id.clone());
        let mut inbound=SyncState::new(b.id.clone());
        inbound.device_rules.entry(a.id.device.id.clone()).or_default().allow_host_jobs=true;
        let job=snapshot(&outbound,work.path(),b.id.device.id.clone(),String::new(),&[],Operation::Inventory,vec![],None)?;
        let id=signature(&job)?;
        outbound.remote.sent.insert(id.clone(),job);
        a.put(Kind::Chat,"test-chat",serde_json::json!({"title":"Point test 你好"}))?;
        a.put(Kind::Settings,"private",serde_json::json!("local only"))?;
        a.put(Kind::Chat,"with-file",serde_json::json!({"turns":[{"images":["excluded"]}]}))?;
        export(&outbound,&mut a)?;
        let ta=Transport::Hosted(ca.clone());
        let tb=Transport::Hosted(cb.clone());
        let mut pb=crate::sync::transport::Progress::default();
        // A relay-only sender must never enqueue its chat, even when the
        // website allows storage and the receiving peer asks for all history.
        // The transport runner must fall through to the point on its own.
        // Use an unavailable local listener and an offline recipient.
        let addr=std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?.to_string();
        let direct=peer::Client::new(peer::Me{identity:a.id.clone(),
            members:a.members().iter().map(|m|m.id.clone()).collect(),port:0},&addr,Some(&b.id.device.id));
        let mut sender=crate::state::State::default();
        let mut group=SyncState::new(a.id.clone());
        group.links.push(Link{place:Place::Peer{device:Some(b.id.device.id.clone()),addr},progress:Default::default()});
        group.links.push(link);
        sender.space=Some(group);
        let transports=[(0,Transport::Peer(direct)),(1,ta.clone())];
        let (_,sent,errors,away,_)=adapter::pass(&mut sender,&mut a,&transports,None).await;
        assert!(sent>0 && errors.is_empty() && away.len()==1,"{sent}, {errors:?}, {away:?}");
        let mut pa=sender.space.unwrap().links.pop().unwrap().progress;
        assert!(!pa.schedule.group_relay_only);
        assert!(pa.schedule.point_contact>0);
        assert_eq!(cb.list("").await?.ids.len(),observer.list("").await?.ids.len()+1);
        // A lost cursor and repeat upload must still yield one inventory job.
        let mut retry=crate::sync::transport::Progress::default();
        retry.schedule.configure("relay",1)?;
        exchange(&mut a,&ta,&mut retry).await?;
        exchange(&mut b,&tb,&mut pb).await?;
        assert!(b.value(Kind::Chat,"test-chat").is_none());
        import(&mut inbound,&b)?;
        assert!(inbound.remote.pending.contains_key(&id));
        assert_eq!(inbound.remote.pending.len(),1);
        pa.schedule.configure("both",2)?;
        exchange(&mut a,&ta,&mut pa).await?;
        exchange(&mut b,&tb,&mut pb).await?;
        assert_eq!(pb.schedule.suggested,Some(Preferences::BALANCED));
        assert_eq!(pb.schedule.prefs,Preferences::LOW);
        assert_eq!(b.value(Kind::Chat,"test-chat").context("No conversation")?["title"],"Point test 你好");
        assert!(b.value(Kind::Settings,"private").is_none());
        assert!(b.value(Kind::Chat,"with-file").is_none());
        import(&mut inbound,&b)?;
        let request=inbound.remote.pending.remove(&id).context("Missing inventory")?;
        let receipt=perform(&request,work.path(),false,&Arc::new(AtomicBool::new(false)))?;
        assert!(receipt.ok);
        inbound.remote.answers.insert(id.clone(),receipt);
        export(&inbound,&mut b)?;
        exchange(&mut b,&tb,&mut pb).await?;
        exchange(&mut a,&ta,&mut pa).await?;
        import(&mut outbound,&a)?;
        assert!(outbound.remote.received.get(&id).is_some_and(|r|r.ok));
        pb.cursor.clear();
        exchange(&mut b,&tb,&mut pb).await?;
        import(&mut inbound,&b)?;
        assert!(inbound.remote.pending.is_empty());
        ca.remove_device(&other.id).await?;
        assert!(observer.list("").await.is_err());
        Ok(())
    }
    #[tokio::test]
    async fn an_unapproved_host_explains_its_decision_without_running_the_job() -> Result<()> {
        use crate::sync::transport::Hub;
        let work = tempfile::tempdir()?;
        let mut sender = Space::create("Sender", None)?;
        let mut host = Space::open(Identity {
            keys: sender.keys_for(false), device: Device::generate("Receiver")?, secrets: false,
        }, None)?;
        sender.add_member(host.member_entry()?)?;
        let mut outbound = SyncState::new(sender.id.clone());
        let mut inbound = SyncState::new(host.id.clone());
        let job = snapshot(&outbound, work.path(), host.id.device.id.clone(), String::new(), &[], Operation::Inventory, vec![], None)?;
        let id = signature(&job)?;
        outbound.remote.sent.insert(id.clone(), job);
        let relay = Transport::Memory(Hub::default());
        export(&outbound, &mut sender)?;
        exchange(&mut sender, &relay, &mut Default::default()).await?;
        exchange(&mut host, &relay, &mut Default::default()).await?;
        import(&mut inbound, &host)?;
        assert!(inbound.remote.pending.is_empty());
        assert!(inbound.remote.answers[&id].text.contains("Allow sandboxed jobs"));
        export(&inbound, &mut host)?;
        exchange(&mut host, &relay, &mut Default::default()).await?;
        exchange(&mut sender, &relay, &mut Default::default()).await?;
        assert_eq!(import(&mut outbound, &sender)?, 1);
        assert_eq!(outbound.remote.jobs()[0].status, "Failed");
        Ok(())
    }

    #[tokio::test]
    async fn a_blocked_job_type_is_rejected_without_blocking_inventory() -> Result<()> {
        use crate::sync::transport::Hub;
        let work = tempfile::tempdir()?;
        let mut sender = Space::create("Sender", None)?;
        let mut host = Space::open(Identity {
            keys: sender.keys_for(false), device: Device::generate("Receiver")?, secrets: false,
        }, None)?;
        sender.add_member(host.member_entry()?)?;
        let mut outbound = SyncState::new(sender.id.clone());
        let mut inbound = SyncState::new(host.id.clone());
        let requester = &sender.id.device.id;
        inbound.remote.allowed.insert(requester.clone());
        inbound.set_device_rule(requester, "job:python", false, Default::default())?;
        let python = snapshot(&outbound, work.path(), host.id.device.id.clone(), "test.py".into(),
            &[], Operation::Python, vec![], Some("print('test')"))?;
        let check = snapshot(&outbound, work.path(), host.id.device.id.clone(), String::new(),
            &[], Operation::Inventory, vec![], None)?;
        let denied = signature(&python)?;
        let allowed = signature(&check)?;
        outbound.remote.sent.extend([(denied.clone(), python), (allowed.clone(), check)]);
        let relay = Transport::Memory(Hub::default());
        export(&outbound, &mut sender)?;
        exchange(&mut sender, &relay, &mut Default::default()).await?;
        exchange(&mut host, &relay, &mut Default::default()).await?;
        import(&mut inbound, &host)?;
        assert_eq!(inbound.remote.pending.keys().collect::<Vec<_>>(), vec![&allowed]);
        assert!(inbound.remote.answers[&denied].text.contains("disabled python scripts"));
        Ok(())
    }

    #[test]
    fn a_remote_public_read_needs_both_live_host_permissions() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let sync = SyncState::new(Space::create("sender", None)?.id);
        let request = snapshot(&sync, dir.path(), "host".into(), String::new(), &[],
            Operation::PublicPage { url: "https://example.com/".into() }, vec![], None)?;
        assert!(request.files.is_empty());
        let sandbox = BTreeSet::from([request.from.clone()]);
        let mut rules = super::super::adapter::DeviceRules::default();
        for (host, browser, paused, allowed) in [
            (false,false,false,false), (true,false,false,false), (false,true,false,false),
            (true,true,false,true), (true,true,true,false),
        ] {
            rules.allow_host_jobs = host;
            rules.allow_browser = browser;
            rules.paused = paused;
            assert_eq!(permission_denial(&sandbox, Some(&rules), &request).is_none(), allowed);
        }
        Ok(())
    }

    #[test]
    fn remote_inventory_and_installed_commands_need_no_entry_file() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let local = Space::create("requester", None)?;
        let sync = SyncState::new(local.id);
        let request = snapshot(
            &sync,
            dir.path(),
            "host".into(),
            String::new(),
            &[],
            Operation::Inventory,
            vec![],
            None,
        )?;
        let receipt = perform(&request, dir.path(), false, &Default::default())?;
        assert!(receipt.ok && receipt.text.contains(std::env::consts::OS));
        let mut invocation = request;
        invocation.operation = Operation::Tool {
            id: "a".repeat(24),
            command: "check".into(),
        };
        invocation.validate()?;
        assert!(perform(&invocation, dir.path(), false, &Default::default()).is_err());
        Ok(())
    }
    #[tokio::test]
    #[ignore = "separate Windows and Linux processes share a disposable encrypted test pool"]
    async fn cross_platform_remote_build() -> Result<()> {
        let base = PathBuf::from(
            std::env::var_os("SPINDLE_POOL_QA").context("private test root required")?,
        );
        let phase = std::env::var("SPINDLE_POOL_PHASE")?;
        let relay = Transport::Folder(base.join("relay"));
        if phase == "send" {
            fs::create_dir_all(&base)?;
            let mut local = Space::create("sender", None)?;
            let target = Space::open(
                Identity {
                    keys: local.keys_for(false),
                    device: Device::generate("builder")?,
                    secrets: false,
                },
                None,
            )?;
            local.add_member(target.member_entry()?)?;
            let mut state = SyncState::new(local.id.clone());
            let work = tempfile::tempdir()?;
            fs::write(
                work.path().join("main.rs"),
                r#"fn main(){println!("remote sandbox {}",std::env::consts::OS);}"#,
            )?;
            let req = snapshot(
                &state,
                work.path(),
                target.id.device.id.clone(),
                "main.rs".into(),
                &[],
                Operation::Build,
                vec![],
                None,
            )?;
            state.remote.sent.insert(signature(&req)?, req);
            export(&state, &mut local)?;
            exchange(&mut local, &relay, &mut Default::default()).await?;
            fs::write(base.join("sender.fixture"), serde_json::to_vec(&state)?)?;
            fs::write(base.join("target.fixture"), serde_json::to_vec(&target.id)?)?;
        } else if phase == "build" {
            let id: Identity = serde_json::from_slice(&fs::read(base.join("target.fixture"))?)?;
            let sender: SyncState =
                serde_json::from_slice(&fs::read(base.join("sender.fixture"))?)?;
            let mut local = Space::open(id.clone(), None)?;
            let mut state = SyncState::new(id);
            exchange(&mut local, &relay, &mut Default::default()).await?;
            import(&mut state, &local)?;
            assert!(state.remote.pending.is_empty());
            state.remote.allowed.insert(sender.identity.device.id);
            import(&mut state, &local)?;
            let (id, r) = state
                .remote
                .pending
                .pop_first()
                .context("Target did not receive job")?;
            let cancel = Arc::new(AtomicBool::new(false));
            assert!(perform(&r, &base.join("data"), false, &cancel).is_err());
            let out = perform(&r, &base.join("data"), true, &cancel)?;
            assert!(
                out.ok && out.text.contains("remote sandbox"),
                "{}",
                out.text
            );
            println!("{}", out.text);
            state.remote.answers.insert(id, out);
            export(&state, &mut local)?;
            exchange(&mut local, &relay, &mut Default::default()).await?;
            import(&mut state, &local)?;
            assert!(state.remote.pending.is_empty());
        } else {
            let mut state: SyncState =
                serde_json::from_slice(&fs::read(base.join("sender.fixture"))?)?;
            let mut local = Space::open(state.identity.clone(), None)?;
            exchange(&mut local, &relay, &mut Default::default()).await?;
            import(&mut state, &local)?;
            let r = state
                .remote
                .received
                .values()
                .next()
                .context("Sender received no authenticated reply")?;
            let data = core::unb64(&r.bytes)?;
            assert!(
                r.ok && ((r.extension == "elf" && data.starts_with(b"\x7fELF"))
                    || (r.extension == "exe" && data.starts_with(b"MZ")))
            );
            println!(
                "Sender received {} bytes of tested .{} output",
                data.len(),
                r.extension
            );
        }
        Ok(())
    }
}
