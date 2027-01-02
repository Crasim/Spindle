//! Model inference over an existing authenticated device link. The caller owns the tool loop.
use super::{adapter::Place, peer};
use crate::{
    automation::Observation,
    engine::Engine,
    ollama::{Message, ReplyPreview},
    providers::{Provider, route},
    state::{State, Tuning},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, watch};

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct SharedModel {
    pub id: String,
    pub label: String,
    pub window: Option<u64>,
    pub reasoning: bool,
    pub vision: bool,
    pub audio: bool,
}

#[derive(Clone, PartialEq)]
pub(crate) struct HostModels {
    pub name: String,
    pub models: Vec<SharedModel>,
}
pub(crate) type Catalog = BTreeMap<String, HostModels>;

// Folder, hosted and direct sync can all introduce a host. Only a device explicitly
// granted a model fetches its catalog. Provider credentials and addresses stay local.
fn record(host: &str) -> String {
    format!("model-service-v1/{host}")
}
fn signed_offer(space: &super::space::Space, host: &str) -> Option<Value> {
    space
        .item(super::core::Kind::Settings, &record(host))
        .into_iter()
        .rev()
        .find(|(_, e, _)| e.device == host)
        .filter(|(_, _, body)| !body.deleted)
        .map(|(_, _, b)| b.value.clone())
}
pub(super) fn publish(
    sync: &super::adapter::SyncState,
    space: &mut super::space::Space,
) -> Result<()> {
    let own = &space.id.device;
    let prev = signed_offer(space, &own.id);
    let mut offers = serde_json::Map::new();
    let mut credentials = serde_json::Map::new();
    let members = space.members();
    if sync.switches.peers && !sync.paused {
        for (id, r) in &sync.device_rules {
            if !r.paused && !r.relay_models.is_empty() && space.is_member(id) {
                let bytes =
                    serde_json::to_vec(&("model-service-v1", id, &r.relay_models, &r.relay_epoch))?;
                let seed = super::model_gateway::seed(sync, id, &r.relay_epoch)?;
                let member = members
                    .iter()
                    .find(|m| m.id == *id && m.removed.is_none())
                    .context("Missing model recipient")?;
                let marker = super::core::hex(&super::core::hkdf32(
                    &seed,
                    member.x25519.as_bytes(),
                    b"wrap revision",
                ));
                let previous = prev.as_ref().and_then(|v| v["_credentials"].get(id));
                let wrapped = match previous
                    .filter(|v| v["revision"] == marker && v["box"].is_string())
                {
                    Some(v) => v.clone(),
                    None => {
                        json!({"revision":marker,"box":super::core::wrap(&member.x25519,&seed)?})
                    }
                };
                credentials.insert(id.clone(), wrapped);
                offers.insert(
                    id.clone(),
                    json!(super::core::hex(&super::core::sha256(&own.sign(&bytes)?))),
                );
            }
        }
    }
    if !credentials.is_empty() {
        if sync.direct_model_api
            && let Some(port) = sync.direct_api_port
        {
            offers.insert("_api_port".into(), json!(port));
        }
        offers.insert("_credentials".into(), Value::Object(credentials));
    }
    if prev.is_none() && offers.is_empty() {
        return Ok(());
    }
    let value = json!(offers);
    if prev.as_ref() != Some(&value) {
        space.put_changes(super::core::Kind::Settings, &record(&own.id), value, vec![])?;
    }
    Ok(())
}
pub(super) fn read_offers(sync: &mut super::adapter::SyncState, space: &super::space::Space) {
    let own = &sync.identity.device.id;
    let mut grants = BTreeMap::new();
    let mut network = BTreeMap::new();
    sync.relay_offers = space
        .members()
        .into_iter()
        .filter(|m| &m.id != own && m.removed.is_none())
        .filter_map(|m| {
            let offer = signed_offer(space, &m.id)?;
            let rev = offer
                .get(own)?
                .as_str()
                .filter(|r| super::core::is_digest_id(r))?;
            if let Some(wrapped) = offer["_credentials"][own]["box"].as_str()
                && let Ok(seed) = sync.identity.device.unwrap(wrapped)
            {
                grants.insert(m.id.clone(), seed);
            }
            let port = offer["_api_port"]
                .as_u64()
                .and_then(|n| u16::try_from(n).ok())
                .filter(|p| *p != 0);
            network.insert(
                m.id.clone(),
                (super::routes::advertised(space, &m.id), port),
            );
            Some((m.id, rev.into()))
        })
        .collect();
    sync.relay_grants = grants;
    sync.model_routes = network;
}

pub(crate) fn is_relay(model: &str) -> bool {
    route(model).0.starts_with("relay-")
}
pub(crate) fn spec<'a>(state: &'a State, model: &str) -> Option<&'a SharedModel> {
    let (scope, id) = route(model);
    state
        .space
        .as_ref()?
        .relay_catalog
        .get(scope.strip_prefix("relay-")?)?
        .models
        .iter()
        .find(|m| m.id == id)
}

#[derive(Deserialize)]
struct Inference {
    max_output_tokens: Option<u64>,
    model: String,
    messages: Vec<Message>,
    tuning: Tuning,
    window: Option<u64>,
    focus: Option<String>,
    preparing: bool,
    reviewing: bool,
    routing: bool,
    helpers: usize,
}

pub(crate) fn request(model: &str, messages: &[Message], obs: &Observation) -> Value {
    json!({"op":"model-relay","model":model,"messages":messages,"max_output_tokens":obs.max_output_tokens,"tuning":{
        "thinking":obs.tuning.thinking,"think_value":obs.tuning.think_value,
        "context":obs.tuning.context,"temperature":obs.tuning.temperature
    },"window":obs.window,"focus":messages.first().and_then(|m| m.tool_focus.as_ref()),
    "preparing":obs.preparing_brief,"reviewing":obs.reviewing_step,"routing":obs.routing_follow_up,
    "helpers":obs.helper_references})
}

#[derive(Clone)]
pub(crate) enum Client {
    Direct(peer::Client),
    Hosted(super::model_gateway::Client),
}
impl Client {
    pub(crate) async fn inference(
        &self,
        api: &crate::ollama::Ollama,
        model: &str,
        messages: &[Message],
        obs: &mut Observation,
    ) -> Result<String> {
        match self {
            Self::Direct(c) => c.inference(api, model, messages, obs).await,
            Self::Hosted(c) => c.inference(api, model, messages, obs).await,
        }
    }
}

pub(super) fn read_reply(
    value: Value,
    api: &crate::ollama::Ollama,
    prefix: &str,
    obs: &mut Observation,
) -> Result<Option<String>> {
    if value["code"] == "context_length_exceeded" {
        return Err(crate::providers::PromptTooLong::from_relay().into());
    }
    if let Some(error) = value["error"].as_str() {
        anyhow::bail!("{error}");
    }
    if let Some(text) = value["preview"].as_str() {
        if let Some(tx) = &api.1 {
            tx.send_modify(|p| {
                p.text.clear();
                p.text.push_str(prefix);
                p.text.push_str(text);
            });
        }
        return Ok(None);
    }
    let answer = value["answer"]
        .as_str()
        .context("Invalid reply from the model host")?;
    obs.input = value["input"].as_u64().unwrap_or_default();
    obs.output = value["output"].as_u64().unwrap_or_default();
    obs.cached_input=value["cache_read"].as_u64();
    obs.cache_write=value["cache_write"].as_u64();
    obs.reasoning_tokens=value["reasoning"].as_u64();
    obs.window = value["window"].as_u64().or(obs.window);
    obs.output_budget = value["budget"].as_u64();
    obs.output_limited = value["limited"] == true;
    Ok(Some(answer.into()))
}

type Key = (String, String);
type Devices = [(String, String, bool, bool)];
type Sink = mpsc::Sender<Value>;
type Registry = BTreeMap<Key, mpsc::Sender<Event>>;
static HOSTS: LazyLock<Mutex<Registry>> = LazyLock::new(Default::default);

pub(crate) enum Event {
    Incoming(Origin, Value, Sink),
    Discovery(Key, String, String, Client, Vec<SharedModel>),
    Usage(String, Observation),
}
#[derive(Clone)]
pub(crate) enum Origin {
    DirectApi(Box<Origin>),
    PairedApi(Key, String, String),
    External(Key, String),
    Device(Key, String),
    Local(Key, String),
}

pub(super) fn incoming(
    space: &str,
    host: &str,
    peer: &str,
    req: Value,
) -> Result<mpsc::Receiver<Value>> {
    let (tx, rx) = mpsc::channel(3);
    HOSTS
        .lock()
        .unwrap()
        .get(&(space.into(), host.into()))
        .context("Model sharing is offline")?
        .try_send(Event::Incoming(
            Origin::Device((space.into(), host.into()), peer.into()),
            req,
            tx,
        ))
        .map_err(|_| anyhow::anyhow!("Model host is busy"))?;
    Ok(rx)
}

struct Job {
    origin: Origin,
    model: String,
    task: tokio::task::JoinHandle<()>,
}
pub(crate) struct Service {
    key: Option<Key>,
    tx: mpsc::Sender<Event>,
    pub rx: mpsc::Receiver<Event>,
    jobs: Vec<Job>,
    next: Instant,
    api: super::model_api::Server,
    gateway: super::model_gateway::Hosting,
    offers: BTreeMap<String, String>,
}

impl Drop for Service {
    fn drop(&mut self) {
        self.unregister();
        for job in &self.jobs {
            job.task.abort();
        }
    }
}

fn rules<'a>(
    e: &'a Engine,
    devices: &Devices,
    id: &str,
) -> Option<&'a super::adapter::DeviceRules> {
    let sync = e.state.space.as_ref()?;
    if sync.paused
        || !sync.switches.peers
        || !devices
            .iter()
            .any(|(d, _, me, removed)| d == id && !me && !removed)
    {
        return None;
    }
    sync.device_rules.get(id).filter(|r| !r.paused)
}

fn discoverable(e: &Engine, devices: &Devices, id: &str) -> bool {
    devices
        .iter()
        .any(|(d, _, me, removed)| d == id && !me && !removed)
        && e.state.space.as_ref().is_some_and(|s| {
            !s.paused
                && s.switches.peers
                && s.relay_offers.contains_key(id)
                && s.device_rules
                    .get(id)
                    .is_none_or(|r| !r.paused && !r.hide_shared_models)
        })
}

impl Service {
    #[cfg(target_os = "android")]
    pub fn busy(&self) -> bool {
        self.jobs.iter().any(|job| !job.task.is_finished())
    }
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel(16);
        Self {
            key: None,
            tx,
            rx,
            jobs: vec![],
            next: Instant::now(),
            api: Default::default(),
            gateway: Default::default(),
            offers: Default::default(),
        }
    }
    fn unregister(&self) {
        if let Some(key) = &self.key {
            let mut registry = HOSTS.lock().unwrap();
            if registry
                .get(key)
                .is_some_and(|tx| tx.same_channel(&self.tx))
            {
                registry.remove(key);
            }
        }
    }

    pub fn tick(&mut self, e: &mut Engine, devices: &Devices, enabled: bool) {
        let sync = e
            .state
            .space
            .as_ref()
            .filter(|s| enabled && !s.paused && s.switches.peers);
        let key = sync.map(|s| (s.identity.keys.space.clone(), s.identity.device.id.clone()));
        if key != self.key {
            self.unregister();
            if let Some(key) = &key {
                HOSTS.lock().unwrap().insert(key.clone(), self.tx.clone());
            }
            for job in self.jobs.drain(..) {
                job.task.abort();
            }
            e.api.7.lock().unwrap().clear();
            if let Some(s) = &mut e.state.space {
                s.relay_catalog.clear();
            }
            e.sync_catalog();
            self.key = key;
            self.next = Instant::now();
        }
        self.api
            .update(e.state.space.as_mut(), self.key.as_ref(), &self.tx);
        self.gateway
            .update(e.state.space.as_mut(), self.key.as_ref(), devices, &self.tx);
        self.jobs.retain(|j| {
            if !Self::allowed(&self.key, e, devices, &j.origin, &j.model) {
                j.task.abort();
                return false;
            }
            !j.task.is_finished()
        });
        let Some(key) = &self.key else {
            return;
        };
        let sync = e.state.space.as_ref().unwrap();
        let revoke: Vec<_> = sync
            .relay_catalog
            .keys()
            .filter(|id| !discoverable(e, devices, id))
            .cloned()
            .collect();
        for id in &revoke {
            e.api.7.lock().unwrap().remove(id);
            e.state.space.as_mut().unwrap().relay_catalog.remove(id);
        }
        if !revoke.is_empty() {
            e.sync_catalog();
        }
        let offers = &e.state.space.as_ref().unwrap().relay_offers;
        if offers != &self.offers {
            self.offers.clone_from(offers);
            self.next = Instant::now();
        }
        if Instant::now() < self.next {
            return;
        }
        self.next = Instant::now() + Duration::from_secs(10);
        let sync = e.state.space.as_ref().unwrap();
        let wants: Vec<_> = devices
            .iter()
            .filter(|(id, _, _, _)| discoverable(e, devices, id))
            .collect();
        if wants.is_empty() {
            return;
        }
        let seen = peer::discovered();
        let me = peer::Me {
            identity: sync.identity.clone(),
            members: devices
                .iter()
                .filter(|m| !m.3)
                .map(|m| m.0.clone())
                .collect(),
            port: peer::port().unwrap_or(0),
        };
        for (id, _, _, _) in wants {
            let mut route = sync
                .model_routes
                .get(id)
                .map(|(r, _)| r.clone())
                .unwrap_or_default();
            for link in &sync.links {
                if let Place::Peer {
                    device: Some(d),
                    addr,
                } = &link.place
                    && d == id
                {
                    route = super::routes::merge(&route, addr);
                }
            }
            for (d, addr) in &seen {
                if d == id {
                    route = super::routes::merge(&route, addr);
                }
            }
            let client = e
                .api
                .7
                .lock()
                .unwrap()
                .get(id)
                .and_then(|c| match c {
                    Client::Direct(c) if c.addr == route => Some(c.clone()),
                    _ => None,
                })
                .unwrap_or_else(|| peer::Client::new(me.clone(), &route, Some(id)));
            let gateways = super::model_gateway::clients(sync, id);
            let revision = sync.relay_offers[id].clone();
            let (tx, id, key) = (self.tx.clone(), id.clone(), key.clone());
            tokio::spawn(async move {
                let direct = async {
                    if route.is_empty() {
                        return None;
                    }
                    let models = client.relay_catalog().await.ok()?;
                    Some((Client::Direct(client.clone()), models))
                };
                let hosted = async {
                    if !route.is_empty() && !gateways.is_empty() {
                        // A stale LAN address should not stall discovery after switching networks.
                        tokio::time::sleep(Duration::from_millis(300)).await;
                    }
                    for remote in gateways {
                        if let Ok(models) = remote.catalog().await {
                            return Some((Client::Hosted(remote), models));
                        }
                    }
                    None
                };
                let probe = async {
                    tokio::select! {
                        biased;
                        Some(result) = direct => Some(result),
                        Some(result) = hosted => Some(result),
                        else => None,
                    }
                };
                let (client, catalog) = tokio::time::timeout(Duration::from_secs(9), probe)
                    .await
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| (Client::Direct(client), Vec::new()));
                let _ = tx
                    .send(Event::Discovery(key, id, revision, client, catalog))
                    .await;
            });
        }
    }

    pub fn handle(&mut self, e: &mut Engine, devices: &Devices, event: Event) {
        match event {
            Event::Usage(model, obs) => {
                crate::engine::record_inference_usage(&mut e.state, &model, &obs)
            }
            Event::Discovery(key, id, revision, client, models) => {
                if self.key.as_ref() != Some(&key)
                    || !discoverable(e, devices, &id)
                    || e.state.space.as_ref().and_then(|s| s.relay_offers.get(&id))
                        != Some(&revision)
                {
                    return;
                }
                let models: Vec<_> = models
                    .into_iter()
                    .filter(|m| {
                        !m.id.is_empty()
                            && !is_relay(&m.id)
                            && m.id.len() <= 512
                            && m.label.len() <= 512
                    })
                    .take(4096)
                    .collect();
                let catalog = &mut e.state.space.as_mut().unwrap().relay_catalog;
                if models.is_empty() {
                    e.api.7.lock().unwrap().remove(&id);
                    if catalog.remove(&id).is_none() {
                        return;
                    }
                } else {
                    let name = format!("{} · relay", devices.iter().find(|m| m.0 == id).unwrap().1);
                    e.api.7.lock().unwrap().insert(id.clone(), client);
                    let host = HostModels { name, models };
                    if catalog.get(&id) == Some(&host) {
                        return;
                    }
                    catalog.insert(id, host);
                }
                e.sync_catalog();
            }
            Event::Incoming(peer, req, sink) => {
                if let Err(error) = self.accept(e, devices, peer, req, &sink) {
                    let _ = sink.try_send(json!({"error":error.to_string()}));
                }
            }
        }
    }

    fn allowed(
        key: &Option<Key>,
        e: &Engine,
        devices: &Devices,
        origin: &Origin,
        model: &str,
    ) -> bool {
        Self::granted(key, e, devices, origin, model) && e.models.iter().any(|id| id == model)
    }

    fn granted(
        key: &Option<Key>,
        e: &Engine,
        devices: &Devices,
        origin: &Origin,
        model: &str,
    ) -> bool {
        match origin {
            Origin::DirectApi(grant) => {
                e.state.space.as_ref().is_some_and(|s| s.direct_model_api)
                    && Self::granted(key, e, devices, grant, model)
            }
            Origin::PairedApi(k, id, epoch) => {
                Some(k) == key.as_ref()
                    && !is_relay(model)
                    && rules(e, devices, id)
                        .is_some_and(|r| &r.relay_epoch == epoch && r.relay_models.contains(model))
            }
            Origin::External(k, salt) => {
                Some(k) == key.as_ref()
                    && !is_relay(model)
                    && e.state
                        .space
                        .as_ref()
                        .and_then(|s| s.remote_api_salt.as_ref())
                        == Some(salt)
            }
            Origin::Local(k, salt) => {
                Some(k) == key.as_ref()
                    && e.state.space.as_ref().and_then(|s| s.api_salt.as_ref()) == Some(salt)
            }
            Origin::Device(k, id) => {
                Some(k) == key.as_ref()
                    && !is_relay(model)
                    && rules(e, devices, id).is_some_and(|r| r.relay_models.contains(model))
            }
        }
    }

    fn accept(
        &mut self,
        e: &mut Engine,
        devices: &Devices,
        origin: Origin,
        req: Value,
        sink: &Sink,
    ) -> Result<()> {
        ensure!(self.key.is_some(), "Model sharing is offline");
        if req["op"] == "model-relay-catalog" {
            let mut models = Vec::new();
            let allowed: Vec<_> = e
                .models
                .iter()
                .filter(|id| Self::granted(&self.key, e, devices, &origin, id))
                .collect();
            if !allowed.is_empty() {
                let reasoning = e.reasoning_models();
                let vision = e.models_with("vision", Provider::sees, crate::providers::vision_name);
                let audio = e.models_with("audio", Provider::hears, crate::providers::audio_name);
                for id in allowed {
                    let (scope, tag) = route(id);
                    let window = e
                        .state
                        .providers
                        .iter()
                        .find(|p| p.id == scope)
                        .and_then(|p| p.catalog_window(tag))
                        .or_else(|| spec(&e.state, id).and_then(|m| m.window));
                    models.push(SharedModel {
                        id: id.clone(),
                        label: e.state.model_label(id),
                        window: crate::generation::effective_window(
                            window,
                            e.state.tuning.get(id).and_then(|t| t.context),
                        ),
                        vision: vision.contains(id),
                        audio: audio.contains(id),
                        reasoning: reasoning.contains(id),
                    });
                }
            }
            let _ = sink.try_send(json!({"models":models}));
            return Ok(());
        }
        let model = req["model"].as_str().unwrap_or("");
        ensure!(
            Self::allowed(&self.key, e, devices, &origin, model),
            "This model is unavailable or is no longer shared with this device"
        );
        self.jobs.retain(|job| !job.task.is_finished());
        ensure!(
            self.jobs.len() < 2,
            "Both model relay slots on this device are busy"
        );
        let mut input: Inference = serde_json::from_value(req).context("Invalid model request")?;
        ensure!(
            !input.messages.is_empty()
                && input
                    .messages
                    .iter()
                    .all(|m| matches!(m.role.as_str(), "user" | "assistant" | "system" | "tool")),
            "Invalid messages"
        );
        input.tuning.validate()?;
        input.messages[0].tool_focus = input.focus;
        let (scope, _) = route(&input.model);
        let provider = e.state.providers.iter().find(|p| p.id == scope).cloned();
        let local = matches!(scope, "ollama" | "ollama-cloud");
        ensure!(
            local || provider.is_some() || is_relay(&input.model),
            "The model provider is disconnected on this device"
        );
        let model = input.model.clone();
        ensure!(
            e.state
                .automation
                .select(&model, &[], &[], crate::automation::now())
                .is_ok(),
            "A usage limit on the model host has been reached"
        );
        let host_cap = e.state.tuning.get(&model).and_then(|t| t.context);
        input.tuning.context = crate::generation::effective_window(host_cap, input.tuning.context);
        let obs = Observation {
            privacy: e.state.preferences.privacy.scoped(None,None,Some(crate::providers::route(&model).0)),
            window: crate::generation::effective_window(input.tuning.context, input.window),
            tuning: input.tuning,
            max_output_tokens: input.max_output_tokens,
            preparing_brief: input.preparing,
            reviewing_step: input.reviewing,
            routing_follow_up: input.routing,
            helper_references: input.helpers,
            ..Default::default()
        };
        let (mut api, sink, tx) = (e.api.clone(), sink.clone(), self.tx.clone());
        let (preview, mut stream) = watch::channel(ReplyPreview::default());
        api.1 = Some(preview);
        let threshold = e.state.automation.reported_percent;
        e.state.automation.debit(&model);
        let task = tokio::spawn(async move {
            let (obs, result) = {
                let inference = crate::engine::model_reply(
                    &api,
                    &input.model,
                    provider.as_ref(),
                    &input.messages,
                    threshold,
                    obs,
                );
                tokio::pin!(inference);
                loop {
                    tokio::select! {
                        biased;
                        _ = sink.closed() => return,
                        result = &mut inference => break result,
                        Ok(()) = stream.changed() => { let _ = sink.try_send(json!({"preview":stream.borrow_and_update().text})); }
                    }
                }
            };
            let reply = match result {
                Ok(answer) => json!({"answer":answer,"input":obs.input,"output":obs.output,
                    "cache_read":obs.cached_input,"cache_write":obs.cache_write,"reasoning":obs.reasoning_tokens,
                    "window":obs.window,"limited":obs.output_limited,"budget":obs.output_budget}),
                Err(error) if error.is::<crate::providers::PromptTooLong>() => json!({
                    "code":"context_length_exceeded","error":"The prompt exceeds the shared model's context window"
                }),
                Err(error) => {
                    crate::sync::peer::note(format!("Shared model request failed: {error}"));
                    json!({"error":"The shared model did not complete the request. Check its provider on the host."})
                }
            };
            let _ = sink.send(reply).await;
            let _ = tx.send(Event::Usage(input.model, obs)).await;
        });
        self.jobs.push(Job {
            origin,
            model,
            task,
        });
        Ok(())
    }
}
