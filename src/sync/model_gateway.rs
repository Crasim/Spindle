//! Outbound model hosting for paired devices behind NAT and OpenAI-compatible clients.
//! Paired Spindle traffic is sealed end to end. Ordinary API clients terminate TLS at the gateway.
use super::{
    adapter::{Place, SyncState},
    core, hosted, model_api,
    model_relay::{self, Event, Origin},
};
use anyhow::{Context, Result, ensure};
use axum::{
    Json, Router,
    body::Body,
    extract::{
        DefaultBodyLimit, Path, State,
        ws::{Message as Ws, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, oneshot, watch};
use tokio_tungstenite::tungstenite::Message as Wire;

type Key = (String, String);
type Sink = mpsc::Sender<Value>;
const LIMIT: usize = 16 << 20;
const CAPACITY: usize = 8;
const IDLE: Duration = Duration::from_secs(75);
const LEASE_MS: u64 = 120_000;

fn random_id() -> Result<String> {
    Ok(core::hex(&crate::vault::random::<16>()?))
}
pub(super) fn seed(s: &SyncState, peer: &str, epoch: &str) -> Result<[u8; 32]> {
    let domain = serde_json::to_vec(&(
        "Spindle model grant v1",
        &s.identity.keys.space,
        peer,
        epoch,
    ))?;
    Ok(core::sha256(&s.identity.device.sign(&domain)?))
}
fn token(key: &[u8; 32], purpose: &[u8]) -> String {
    core::hex(&core::hkdf32(key, b"Spindle model gateway v1", purpose))
}
fn digest(value: &str) -> String {
    core::hex(&core::sha256(value.as_bytes()))
}
pub(crate) fn paired_api_key(s: &SyncState, host: &str) -> Option<String> {
    s.relay_grants
        .get(host)
        .map(|secret| token(secret, b"openai"))
}
pub(crate) fn external_key(s: &SyncState) -> Result<String> {
    Ok(token(
        &seed(
            s,
            "external",
            s.remote_api_salt
                .as_deref()
                .context("Remote model API is off")?,
        )?,
        b"openai",
    ))
}
fn bases(s: &SyncState) -> impl Iterator<Item = &str> {
    s.links.iter().filter_map(|link| {
        let Place::Hosted { url } = &link.place else {
            return None;
        };
        if url.ends_with("/index.php") { return None; }
        let parsed = reqwest::Url::parse(url).ok()?;
        let local = parsed.host_str().is_some_and(|h| {
            h.trim_matches(['[', ']'])
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
        });
        (parsed.username().is_empty()
            && parsed.password().is_none()
            && parsed.query().is_none()
            && parsed.fragment().is_none()
            && (parsed.scheme() == "https" || (parsed.scheme() == "http" && local)))
            .then(|| url.trim_end_matches('/'))
    })
}
fn base_url(server: &str, space: &str, device: &str) -> String {
    format!("{server}/m/{space}/{device}/v1")
}
pub(crate) fn address(s: &SyncState, host: &str) -> Option<String> {
    bases(s)
        .next()
        .map(|url| base_url(url, &s.identity.keys.space, host))
}

/// URLs a standard OpenAI client can use directly, using the API port rather than the sync port.
pub(crate) fn direct_addresses(s: &SyncState, host: &str) -> Vec<String> {
    let (routes, port) = if host == s.identity.device.id {
        (s.status.local_endpoints.clone(), s.direct_api_port)
    } else if let Some((advertised, port)) = s.model_routes.get(host) {
        let mut routes = advertised.clone();
        for link in &s.links {
            if let Place::Peer {
                device: Some(peer),
                addr,
            } = &link.place
                && peer == host
            {
                routes = super::routes::merge(&routes, addr);
            }
        }
        (routes, *port)
    } else {
        return Vec::new();
    };
    let Some(port) = port else { return Vec::new() };
    let mut urls = Vec::new();
    for addr in super::routes::dial_order(&routes) {
        if let Some((name, _)) = addr.rsplit_once(':') {
            let url = format!("http://{name}:{port}/v1");
            if !urls.contains(&url) {
                urls.push(url);
            }
        }
    }
    urls
}

#[derive(Clone, Deserialize, Serialize)]
struct Registration {
    session: String,
    api: BTreeMap<String, String>,
    native: BTreeMap<String, String>,
}
impl Registration {
    fn valid(&self) -> bool {
        self.session.len() == 32
            && self.api.len() + self.native.len() <= 2048
            && self
                .api
                .iter()
                .chain(&self.native)
                .all(|(hash, id)| core::is_digest_id(hash) && core::is_digest_id(id))
    }
    fn new(session: &str, grants: &Grants) -> Self {
        let mut reg = Self {
            session: session.to_owned(),
            api: Default::default(),
            native: Default::default(),
        };
        for (key, g) in grants {
            let recipient = match &g.origin {
                Origin::PairedApi(_, id, _) => id,
                Origin::External((_, host), _) => host,
                _ => continue,
            };
            let map = if g.native {
                &mut reg.native
            } else {
                &mut reg.api
            };
            map.insert(digest(key), recipient.clone());
        }
        reg
    }
}
struct Job {
    token: String,
    request: Value,
    native: bool,
    reply: Sink,
}
struct Route {
    registration: Registration,
    jobs: mpsc::Sender<Job>,
    _stop: oneshot::Sender<()>,
}
#[derive(Default)]
pub(super) struct Hub {
    routes: Mutex<BTreeMap<Key, Route>>,
}
impl Hub {
    pub(super) fn remove(&self, space: &str, device: &str) {
        self.routes.lock().unwrap().retain(|(s, host), r| {
            s != space
                || (host != device
                    && !r
                        .registration
                        .api
                        .values()
                        .chain(r.registration.native.values())
                        .any(|peer| peer == device))
        });
    }
    fn access<T>(
        &self,
        server: &hosted::Server,
        key: &Key,
        headers: &HeaderMap,
        native: bool,
        f: impl FnOnce(&Route, &str) -> Result<T, model_api::Error>,
    ) -> Result<T, model_api::Error> {
        let denied = || {
            model_api::fail(
                StatusCode::UNAUTHORIZED,
                "A valid model API key is required",
            )
        };
        let auth = headers
            .get("authorization")
            .and_then(|h| h.to_str().ok())
            .and_then(|h| h.split_once(' '))
            .filter(|(scheme, key)| scheme.eq_ignore_ascii_case("bearer") && key.len() == 64)
            .map(|(_, key)| key)
            .ok_or_else(denied)?;
        let routes = self.routes.lock().unwrap();
        let route = routes.get(key).ok_or_else(|| {
            model_api::fail(StatusCode::SERVICE_UNAVAILABLE, "The model host is offline")
        })?;
        let hashes = if native {
            &route.registration.native
        } else {
            &route.registration.api
        };
        let recipient = hashes.get(&digest(auth)).ok_or_else(denied)?;
        if !server.has_device(&key.0, &key.1) || !server.has_device(&key.0, recipient) {
            return Err(denied());
        }
        f(route, auth)
    }
    fn submit(
        &self,
        server: &hosted::Server,
        key: &Key,
        h: &HeaderMap,
        native: bool,
        req: Value,
    ) -> Result<mpsc::Receiver<Value>, model_api::Error> {
        self.access(server, key, h, native, |route, auth| {
            let (reply, rx) = mpsc::channel(8);
            route
                .jobs
                .try_send(Job {
                    token: auth.into(),
                    request: req,
                    native,
                    reply,
                })
                .map_err(|_| {
                    model_api::fail(StatusCode::SERVICE_UNAVAILABLE, "The model host is busy")
                })?;
            Ok(rx)
        })
    }
}
pub(super) fn routes() -> Router<Arc<hosted::Server>> {
    Router::new()
        .route("/v1/spaces/{space}/model-host", get(upgrade))
        .route("/m/{space}/{host}/v1/models", get(models))
        .route("/m/{space}/{host}/v1/chat/completions", post(chat))
        .route("/m/{space}/{host}/v1/session", get(session))
        .route("/m/{space}/{host}/v1/spindle", post(native))
        .layer(DefaultBodyLimit::max(LIMIT))
}
async fn models(
    State(s): State<Arc<hosted::Server>>,
    Path(key): Path<Key>,
    h: HeaderMap,
) -> Result<Json<Value>, model_api::Error> {
    model_api::list(
        s.models
            .submit(&s, &key, &h, false, json!({"op":"model-relay-catalog"}))?,
    )
    .await
}
async fn chat(
    State(s): State<Arc<hosted::Server>>,
    Path(key): Path<Key>,
    h: HeaderMap,
    Json(body): Json<model_api::Completion>,
) -> Result<Response, model_api::Error> {
    model_api::complete(body, |req| s.models.submit(&s, &key, &h, false, req)).await
}
async fn session(
    State(s): State<Arc<hosted::Server>>,
    Path(key): Path<Key>,
    h: HeaderMap,
) -> Result<Json<Value>, model_api::Error> {
    s.models.access(&s, &key, &h, true, |r, _| {
        Ok(Json(json!({"session":r.registration.session})))
    })
}
async fn native(
    State(s): State<Arc<hosted::Server>>,
    Path(key): Path<Key>,
    h: HeaderMap,
    Json(req): Json<Value>,
) -> Result<Response, model_api::Error> {
    let rx = s.models.submit(&s, &key, &h, true, req)?;
    let stream = futures_util::stream::unfold(rx, |mut rx| async move {
        let frame = rx.recv().await?;
        Some((Ok::<_, std::convert::Infallible>(format!("{frame}\n")), rx))
    });
    Ok((
        [(axum::http::header::CONTENT_TYPE, "application/x-ndjson")],
        Body::from_stream(stream),
    )
        .into_response())
}
async fn upgrade(
    State(s): State<Arc<hosted::Server>>,
    Path(space): Path<String>,
    method: Method,
    uri: Uri,
    h: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    let device = match s.auth(&space, &method, &uri, &h, b"") {
        Ok(d) => d,
        Err(r) => return r,
    };
    ws.max_message_size(LIMIT)
        .max_frame_size(LIMIT)
        .on_upgrade(move |socket| serve_socket(socket, s, (space, device)))
}
async fn serve_socket(mut ws: WebSocket, s: Arc<hosted::Server>, key: Key) {
    let Ok(Some(Ok(Ws::Text(first)))) =
        tokio::time::timeout(Duration::from_secs(8), ws.recv()).await
    else {
        return;
    };
    if first.len() > 256 * 1024 {
        return;
    }
    let Ok(reg) = serde_json::from_str::<Registration>(&first) else {
        return;
    };
    if !reg.valid() {
        return;
    }
    let (jobs, mut input) = mpsc::channel::<Job>(CAPACITY);
    let (stop, mut stopped) = oneshot::channel();
    let session = reg.session.clone();
    s.models.routes.lock().unwrap().insert(
        key.clone(),
        Route {
            registration: reg,
            jobs,
            _stop: stop,
        },
    );
    if s.has_device(&key.0, &key.1) {
        let mut pending = BTreeMap::<u64, Sink>::new();
        let mut seq = 0u64;
        let mut tick = tokio::time::interval(Duration::from_secs(5));
        let mut last = Instant::now();
        loop {
            let outgoing = tokio::select! {
                _=&mut stopped=>break,
                value=ws.recv()=>match value {
                    Some(Ok(Ws::Text(text)))=>{
                        last=Instant::now();
                        let Ok(msg)=serde_json::from_str::<Value>(&text) else{break};
                        if let Some(update) = msg.get("register") {
                            if text.len()>256*1024 {break}
                            let Ok(reg)=serde_json::from_value::<Registration>(update.clone()) else {break};
                            if reg.session!=session || !reg.valid() {break}
                            let mut routes=s.models.routes.lock().unwrap();
                            let Some(route)=routes.get_mut(&key).filter(|r|r.registration.session==session) else {break};
                            route.registration=reg;
                            continue
                        }
                        let Some(id)=msg["id"].as_u64() else{continue};
                        if msg["end"]==true {
                            if let Some(reply)=pending.remove(&id) { let _=reply.try_send(msg["frame"].clone()); }
                        } else if let Some(reply)=pending.get(&id) && reply.capacity()>1 {
                            let _=reply.try_send(msg["frame"].clone());
                        }
                        continue
                    },
                    Some(Ok(Ws::Pong(_)|Ws::Ping(_)))=>{last=Instant::now();continue},
                    _=>break,
                },
                job=input.recv()=>{
                    let Some(job)=job else {break};
                    if job.reply.is_closed(){continue}
                    if pending.len()>=CAPACITY {
                        let _=job.reply.try_send(json!({"error":"Model host is busy"}));
                        continue
                    }
                    seq+=1;
                    pending.insert(seq,job.reply);
                    Ws::Text(json!({"id":seq,"token":job.token,"native":job.native,"request":job.request}).to_string().into())
                },
                _=tick.tick()=>{
                    if last.elapsed()>IDLE {break}
                    let ids:Vec<_>=pending.iter().filter(|(_,r)|r.is_closed()).map(|(id,_)|*id).collect();
                    for id in &ids {pending.remove(id);}
                    if ids.is_empty(){ Ws::Ping(Default::default()) } else {Ws::Text(json!({"cancel":ids}).to_string().into())}
                }
            };
            if !matches!(
                tokio::time::timeout(Duration::from_secs(10), ws.send(outgoing)).await,
                Ok(Ok(()))
            ) {
                break;
            }
        }
    }
    let mut routes = s.models.routes.lock().unwrap();
    if routes
        .get(&key)
        .is_some_and(|r| r.registration.session == session)
    {
        routes.remove(&key);
    }
}

#[derive(Clone)]
pub(super) struct Grant {
    origin: Origin,
    secret: [u8; 32],
    native: bool,
}
pub(super) type Grants = BTreeMap<String, Grant>;
pub(super) fn openai_origin(grants: &Grants, token: &str) -> Option<Origin> {
    grants
        .get(token)
        .filter(|g| !g.native)
        .map(|g| g.origin.clone())
}
#[derive(PartialEq, Default)]
struct Config {
    key: Option<Key>,
    bases: Vec<String>,
    peers: Vec<(String, String)>,
    external: Option<String>,
}
#[derive(Default)]
pub(super) struct Hosting {
    config: Config,
    direct: super::model_api::NetworkServer,
    credentials: Option<watch::Sender<Arc<Grants>>>,
    tasks: Vec<(tokio::task::JoinHandle<()>, watch::Receiver<&'static str>)>,
}
impl Drop for Hosting {
    fn drop(&mut self) {
        for (t, _) in self.tasks.drain(..) {
            t.abort();
        }
    }
}
impl Hosting {
    pub(super) fn update(
        &mut self,
        s: Option<&mut SyncState>,
        key: Option<&Key>,
        devices: &[(String, String, bool, bool)],
        tx: &mpsc::Sender<Event>,
    ) {
        let mut cfg = Config::default();
        if let (Some(s), Some(key)) = (s.as_deref(), key) {
            cfg.external = s.remote_api_salt.clone();
            for (id, _, own, gone) in devices {
                if !own
                    && !gone
                    && let Some(rule) = s.device_rules.get(id)
                    && !rule.paused
                    && !rule.relay_models.is_empty()
                {
                    cfg.peers.push((id.clone(), rule.relay_epoch.clone()));
                }
            }
            if cfg.external.is_some() || !cfg.peers.is_empty() {
                cfg.key = Some(key.clone());
                cfg.bases = bases(s).map(str::to_owned).collect();
            }
        }
        if cfg != self.config {
            if cfg.key != self.config.key || cfg.bases != self.config.bases {
                for (t, _) in self.tasks.drain(..) {
                    t.abort();
                }
                self.direct.stop();
                self.credentials = None;
            }
            self.config = cfg;
            if let (Some(s), Some(key)) = (s.as_deref(), self.config.key.as_ref()) {
                let mut grants = Grants::new();
                for (id, epoch) in &self.config.peers {
                    if let Ok(secret) = seed(s, id, epoch) {
                        let origin = Origin::PairedApi(key.clone(), id.clone(), epoch.clone());
                        grants.insert(
                            token(&secret, b"native"),
                            Grant {
                                origin: origin.clone(),
                                secret,
                                native: true,
                            },
                        );
                        grants.insert(
                            token(&secret, b"openai"),
                            Grant {
                                origin,
                                secret,
                                native: false,
                            },
                        );
                    }
                }
                if let Some(salt) = &self.config.external
                    && let Ok(secret) = seed(s, "external", salt)
                {
                    grants.insert(
                        token(&secret, b"openai"),
                        Grant {
                            origin: Origin::External(key.clone(), salt.clone()),
                            secret,
                            native: false,
                        },
                    );
                }
                let grants = Arc::new(grants);
                let new_connections = self.credentials.is_none();
                let creds = self
                    .credentials
                    .get_or_insert_with(|| watch::channel(grants.clone()).0);
                creds.send_replace(grants);
                for url in self.config.bases.iter().filter(|_| new_connections) {
                    let Ok(host) = hosted::Client::new(url, &key.0, &s.identity.device) else {
                        continue;
                    };
                    let (status, rx) = watch::channel("Connecting");
                    let (mut grants, tx) = (creds.subscribe(), tx.clone());
                    self.tasks.push((
                        tokio::spawn(async move {
                            let mut delay = 1;
                            loop {
                                let started = Instant::now();
                                let _ = host_session(&host, &mut grants, &tx, &status).await;
                                status.send_replace("Offline · retrying");
                                if started.elapsed() > IDLE {
                                    delay = 1;
                                }
                                tokio::time::sleep(Duration::from_secs(delay)).await;
                                delay = (2 * delay).min(30);
                            }
                        }),
                        rx,
                    ));
                }
            }
        }
        if let Some(s) = s {
            self.direct.update(s, self.credentials.as_ref(), tx);
            let status = self
                .tasks
                .first()
                .map(|(_, v)| *v.borrow())
                .unwrap_or_default();
            if s.gateway_status != status {
                s.gateway_status = status.to_owned();
            }
        }
    }
}

fn aad(direction: &str, session: &str, id: &str, time: u64, sequence: u64) -> Vec<u8> {
    serde_json::to_vec(&(direction, session, id, time, sequence))
        .expect("serializable model packet header")
}
fn pack(secret: &[u8; 32], aad: &[u8], value: &Value) -> Result<String> {
    Ok(core::b64(&crate::vault::seal(
        secret,
        aad,
        serde_json::to_vec(value)?,
    )?))
}
fn unpack(secret: &[u8; 32], aad: &[u8], packet: &Value) -> Result<Value> {
    let bytes = core::unb64(packet.as_str().context("Missing encrypted model packet")?)?;
    Ok(serde_json::from_slice(&crate::vault::open(
        secret, aad, &bytes,
    )?)?)
}
struct RequestCipher {
    key: [u8; 32],
    session: String,
    id: String,
    time: u64,
}
impl RequestCipher {
    fn new(key: [u8; 32], session: String) -> Result<Self> {
        Ok(Self {
            key,
            session,
            id: random_id()?,
            time: core::Hlc::now_ms(),
        })
    }
    fn data(&self, response: bool, seq: u64) -> Vec<u8> {
        aad(
            if response { "reply-v1" } else { "request-v1" },
            &self.session,
            &self.id,
            self.time,
            seq,
        )
    }
    fn request(&self, req: &Value) -> Result<Value> {
        Ok(json!({"id":self.id,"time":self.time,"box":pack(&self.key,&self.data(false,0),req)?}))
    }
    fn reply(&self, v: Value, n: u64) -> Result<Value> {
        Ok(json!({"seq":n,"box":pack(&self.key,&self.data(true,n),&v)?}))
    }
    fn receive(
        key: [u8; 32],
        session: &str,
        wire: &Value,
        seen: &mut BTreeMap<String, Instant>,
    ) -> Result<(Self, Value)> {
        let id = wire["id"]
            .as_str()
            .filter(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
            .context("Invalid request ID")?;
        let time = wire["time"].as_u64().context("Invalid request timestamp")?;
        ensure!(
            core::Hlc::now_ms().abs_diff(time) <= LEASE_MS,
            "Expired model request"
        );
        let cipher = Self {
            key,
            session: session.into(),
            id: id.into(),
            time,
        };
        let req = unpack(&key, &cipher.data(false, 0), &wire["box"])?;
        seen.retain(|_, when| when.elapsed() < Duration::from_millis(2 * LEASE_MS + 1000));
        ensure!(
            seen.len() < 16384 && !seen.contains_key(id),
            "Duplicate or expired model request"
        );
        seen.insert(id.into(), Instant::now());
        Ok((cipher, req))
    }
}

fn start_request(
    msg: &Value,
    grants: &Grants,
    session: &str,
    seen: &mut BTreeMap<String, Instant>,
    events: &mpsc::Sender<Event>,
) -> Result<(Option<RequestCipher>, mpsc::Receiver<Value>)> {
    let grant = msg["token"]
        .as_str()
        .and_then(|token| grants.get(token))
        .context("Access revoked")?;
    ensure!(msg["native"] == grant.native, "Invalid credential type");
    let (cipher, request) = if grant.native {
        let (cipher, req) = RequestCipher::receive(grant.secret, session, &msg["request"], seen)?;
        (Some(cipher), req)
    } else {
        (None, msg["request"].clone())
    };
    let (sink, rx) = mpsc::channel(3);
    events
        .try_send(Event::Incoming(grant.origin.clone(), request, sink))
        .map_err(|_| anyhow::anyhow!("Model host is busy"))?;
    Ok((cipher, rx))
}

async fn forward_frames(
    id: u64,
    cipher: Option<RequestCipher>,
    mut rx: mpsc::Receiver<Value>,
    out: mpsc::Sender<Value>,
) -> u64 {
    let mut sequence = 0;
    loop {
        let value = rx
            .recv()
            .await
            .unwrap_or_else(|| json!({"error":"Model request stopped"}));
        let end = value.get("preview").is_none();
        sequence += 1;
        let frame = match &cipher {
            Some(c) => c
                .reply(value, sequence)
                .unwrap_or_else(|_| json!({"error":"Could not encrypt reply"})),
            None => value,
        };
        if out
            .send(json!({"id":id,"end":end,"frame":frame}))
            .await
            .is_err()
            || end
        {
            break;
        }
    }
    id
}

async fn host_session(
    host: &hosted::Client,
    credentials: &mut watch::Receiver<Arc<Grants>>,
    events: &mpsc::Sender<Event>,
    status: &watch::Sender<&'static str>,
) -> Result<()> {
    let mut socket =
        tokio::time::timeout(Duration::from_secs(10), host.socket("model-host")).await??;
    let session = random_id()?;
    let mut grants = credentials.borrow_and_update().clone();
    let reg = Registration::new(&session, &grants);
    socket
        .send(Wire::Text(serde_json::to_string(&reg)?.into()))
        .await?;
    let (output, mut frames) = mpsc::channel::<Value>(8);
    let mut running = tokio::task::JoinSet::new();
    let mut cancel = BTreeMap::<u64, tokio::task::AbortHandle>::new();
    let mut seen = BTreeMap::new();
    let mut last = Instant::now();
    let mut tick = tokio::time::interval(Duration::from_secs(10));
    loop {
        let frame = tokio::select! {
            changed=credentials.changed()=>{
                changed.context("Model host stopped")?;
                grants=credentials.borrow_and_update().clone();
                Wire::Text(json!({"register":Registration::new(&session,&grants)}).to_string().into())
            },
            value=socket.next()=>match value {
                Some(Ok(Wire::Text(text)))=>{
                    ensure!(text.len()<=LIMIT,"Model packet too large");
                    last=Instant::now();
                    let msg:Value=serde_json::from_str(&text)?;
                    if let Some(ids)=msg["cancel"].as_array(){
                        for id in ids.iter().filter_map(Value::as_u64) {
                            if let Some(handle) = cancel.remove(&id) { handle.abort(); }
                        }
                        continue
                    }
                    let id=msg["id"].as_u64().context("Invalid model gateway request")?;
                    let result = if cancel.len() >= CAPACITY || cancel.contains_key(&id) {
                        Err(anyhow::anyhow!("Model host is busy"))
                    } else {
                        start_request(&msg, &grants, &session, &mut seen, events)
                    };
                    match result {
                        Err(e) => Wire::Text(json!({"id":id,"end":true,"frame":{"error":e.to_string()}}).to_string().into()),
                        Ok((cipher, rx)) => {
                            let job=running.spawn(forward_frames(id, cipher, rx, output.clone()));
                            cancel.insert(id,job);
                            continue
                        }
                    }
                },
                Some(Ok(Wire::Ping(p)))=>{last=Instant::now();status.send_replace("Online");Wire::Pong(p)},
                Some(Ok(Wire::Pong(_)))=>{last=Instant::now();continue},
                _=>break,
            },
            Some(v)=frames.recv()=>Wire::Text(v.to_string().into()),
            Some(result)=running.join_next(),if !running.is_empty()=>{if let Ok(id)=result{cancel.remove(&id);}continue},
            _=tick.tick()=>{ensure!(last.elapsed()<IDLE,"Model gateway disconnected");Wire::Ping(Default::default())}
        };
        tokio::time::timeout(Duration::from_secs(12), socket.send(frame)).await??;
    }
    Ok(())
}

#[derive(Clone)]
pub(crate) struct Client {
    base: String,
    secret: [u8; 32],
}
pub(super) fn clients(s: &SyncState, host: &str) -> Vec<Client> {
    let Some(secret) = s.relay_grants.get(host) else {
        return vec![];
    };
    bases(s)
        .map(|url| Client {
            base: base_url(url, &s.identity.keys.space, host),
            secret: *secret,
        })
        .collect()
}
struct Frames {
    response: reqwest::Response,
    buffer: Vec<u8>,
    cipher: RequestCipher,
    seq: u64,
}
impl Frames {
    async fn next(&mut self) -> Result<Value> {
        loop {
            if let Some(i) = self.buffer.iter().position(|b| *b == b'\n') {
                let wire: Value = serde_json::from_slice(&self.buffer[..i])?;
                self.buffer.drain(..=i);
                let seq = wire["seq"]
                    .as_u64()
                    .context("Model host returned no authenticated reply")?;
                ensure!(seq > self.seq, "Replayed model reply");
                let frame = unpack(&self.cipher.key, &self.cipher.data(true, seq), &wire["box"])?;
                self.seq = seq;
                return Ok(frame);
            }
            let part = self
                .response
                .chunk()
                .await?
                .context("Lost connection to the model host")?;
            ensure!(
                self.buffer.len() + part.len() <= LIMIT,
                "Model reply exceeds frame limit"
            );
            self.buffer.extend_from_slice(&part);
        }
    }
}
impl Client {
    async fn send(&self, request: Value) -> Result<Frames> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .read_timeout(Duration::from_secs(15 * 60))
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        let auth = token(&self.secret, b"native");
        let session: Value = http
            .get(format!("{}/session", self.base))
            .bearer_auth(&auth)
            .timeout(Duration::from_secs(8))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let session = session["session"]
            .as_str()
            .filter(|s| s.len() == 32)
            .context("Invalid host session")?;
        let cipher = RequestCipher::new(self.secret, session.into())?;
        let response = http
            .post(format!("{}/spindle", self.base))
            .bearer_auth(&auth)
            .json(&cipher.request(&request)?)
            .send()
            .await?
            .error_for_status()?;
        Ok(Frames {
            response,
            buffer: Vec::new(),
            cipher,
            seq: 0,
        })
    }
    pub(super) async fn catalog(&self) -> Result<Vec<model_relay::SharedModel>> {
        tokio::time::timeout(Duration::from_secs(8), async {
            let mut stream = self.send(json!({"op":"model-relay-catalog"})).await?;
            Ok(serde_json::from_value(
                stream.next().await?["models"].clone(),
            )?)
        })
        .await?
    }
    pub(super) async fn inference(
        &self,
        api: &crate::ollama::Ollama,
        model: &str,
        msgs: &[crate::ollama::Message],
        obs: &mut crate::automation::Observation,
    ) -> Result<String> {
        let mut stream = self.send(model_relay::request(model, msgs, obs)).await?;
        let prefix = api
            .1
            .as_ref()
            .map(|tx| tx.borrow().text.clone())
            .unwrap_or_default();
        loop {
            let frame = stream.next().await?;
            if let Some(answer) = model_relay::read_reply(frame, api, &prefix, obs)? {
                return Ok(answer);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::space::{Space, tests::joined};
    use super::*;

    #[test]
    fn only_the_grantee_can_import_its_key_and_regranting_issues_a_new_one() -> Result<()> {
        let mut space = Space::create("Phone", None)?;
        let mut desktop = joined(&mut space, "Desktop");
        let mut other = joined(&mut space, "Tablet");
        let mut host = SyncState::new(space.id.clone());
        let mut reader = SyncState::new(desktop.id.clone());
        let mut stranger = SyncState::new(other.id.clone());
        let peer = desktop.id.device.id.clone();
        let host_id = space.id.device.id.clone();
        let which = "relay-model:@example/model";
        host.set_device_rule(&peer, which, true, Default::default())?;
        model_relay::publish(&host, &mut space)?;
        let total = space.store.records.len();
        model_relay::publish(&host, &mut space)?;
        assert_eq!(total, space.store.records.len());
        let records = || {
            space
                .store
                .records
                .values()
                .map(|e| e.bytes())
                .collect::<Result<Vec<_>>>()
        };
        desktop.receive(records()?)?;
        other.receive(records()?)?;
        model_relay::read_offers(&mut reader, &desktop);
        model_relay::read_offers(&mut stranger, &other);
        let old = paired_api_key(&reader, &host_id).context("Desktop grant")?;
        assert!(paired_api_key(&stranger, &host_id).is_none());
        let offer = other
            .value(core::Kind::Settings, &format!("model-service-v1/{host_id}"))
            .unwrap();
        assert!(
            other
                .id
                .device
                .unwrap(offer["_credentials"][&peer]["box"].as_str().unwrap())
                .is_err()
        );
        assert!(!offer.to_string().contains(&old));
        host.set_device_rule(&peer, which, false, Default::default())?;
        host.set_device_rule(&peer, which, true, Default::default())?;
        model_relay::publish(&host, &mut space)?;
        desktop.receive(
            space
                .store
                .records
                .values()
                .map(|e| e.bytes())
                .collect::<Result<_>>()?,
        )?;
        model_relay::read_offers(&mut reader, &desktop);
        assert!(paired_api_key(&reader, &host_id).is_some_and(|new| new != old));
        let secret = reader.relay_grants[&host_id];
        let session = random_id()?;
        let cipher = RequestCipher::new(secret, session.clone())?;
        let wire = cipher.request(&json!({"prompt":"private sample"}))?;
        assert!(!wire.to_string().contains("private sample"));
        let mut seen = BTreeMap::new();
        assert!(RequestCipher::receive(secret, "wrong session", &wire, &mut seen).is_err());
        assert!(RequestCipher::receive([0; 32], &session, &wire, &mut seen).is_err());
        let (_, plain) = RequestCipher::receive(secret, &session, &wire, &mut seen)?;
        assert_eq!(plain["prompt"], "private sample");
        assert!(RequestCipher::receive(secret, &session, &wire, &mut seen).is_err());
        Ok(())
    }

    #[tokio::test]
    async fn direct_api_uses_system_dns_and_honors_key_changes_without_hosted_sync() -> Result<()> {
        let host = Space::create("Phone", None)?;
        let mut sync = SyncState::new(host.id.clone());
        let key = (host.id.keys.space.clone(), host.id.device.id.clone());
        let devices = [(key.1.clone(), "Phone".into(), true, false)];
        sync.direct_model_api = true;
        sync.api_salt = Some(random_id()?);
        sync.remote_api_salt = Some(random_id()?);
        let token = external_key(&sync)?;
        let mut hosting = Hosting::default();
        let (tx, mut events) = mpsc::channel(4);
        hosting.update(Some(&mut sync), Some(&key), &devices, &tx);
        let port = sync.direct_api_port.context("network listener")?;
        let http = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(12))
            .build()?;
        let names =
            std::env::var("SPINDLE_TEST_MODEL_HOSTS").unwrap_or_else(|_| "localhost".into());
        let salt = sync.remote_api_salt.clone().unwrap();
        let responder = tokio::spawn(async move {
            while let Some(Event::Incoming(Origin::DirectApi(origin), req, reply)) =
                events.recv().await
            {
                assert!(matches!(*origin,Origin::External(_,ref s) if s==&salt));
                let frame = if req["op"] == "model-relay-catalog" {
                    json!({"models":[{"id":"phone-model"}]})
                } else {
                    json!({"answer":"hello from the host","input":2,"output":4})
                };
                if reply.send(frame).await.is_err() {
                    break;
                }
            }
        });
        for name in names.split(',') {
            let base = format!("http://{name}:{port}/v1");
            let catalog: Value = http
                .get(format!("{base}/models"))
                .bearer_auth(&token)
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            assert_eq!(catalog["data"][0]["id"], "phone-model");
            let reply: Value = http
                .post(format!("{base}/chat/completions"))
                .bearer_auth(&token)
                .json(
                    &json!({"model":"phone-model","messages":[{"role":"user","content":"hello"}]}),
                )
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            assert_eq!(
                reply["choices"][0]["message"]["content"],
                "hello from the host"
            );
            eprintln!("{name}: model list and chat completion passed");
        }
        let url = format!("http://localhost:{port}/v1/models");
        sync.remote_api_salt = Some(random_id()?);
        hosting.update(Some(&mut sync), Some(&key), &devices, &tx);
        assert_eq!(sync.direct_api_port, Some(port));
        for invalid in [&token, &model_api::credential(&sync)?] {
            assert_eq!(
                http.get(&url).bearer_auth(invalid).send().await?.status(),
                StatusCode::UNAUTHORIZED
            );
        }
        sync.direct_model_api = false;
        hosting.update(Some(&mut sync), Some(&key), &devices, &tx);
        assert!(sync.direct_api_port.is_none());
        assert!(
            http.get(&url)
                .bearer_auth(external_key(&sync)?)
                .send()
                .await
                .map_or(true, |r| !r.status().is_success())
        );
        responder.abort();
        Ok(())
    }

    #[tokio::test]
    async fn remote_app_key_rotates_independently_and_disconnect_cancels_inference() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let (url, server) =
            hosted::tests::start_in(temp.path(), hosted::Mode::Relay, Duration::ZERO).await;
        let host = Space::create("Phone", None)?;
        let mut sync = SyncState::new(host.id.clone());
        sync.links.push(super::super::adapter::Link {
            place: Place::Hosted { url: url.clone() },
            progress: Default::default(),
        });
        hosted::Client::new(&url, &host.id.keys.space, &host.id.device)?
            .create_space("admin-token")
            .await?;
        let key = (host.id.keys.space.clone(), host.id.device.id.clone());
        let devices = [(key.1.clone(), "Phone".into(), true, false)];
        let base = address(&sync, &key.1).unwrap();
        let http = crate::local_servers::client(Duration::from_secs(12))?;
        let mut hosting = Hosting::default();
        let (events, mut requests) = mpsc::channel(4);
        sync.api_salt = Some(random_id()?);
        let local = model_api::credential(&sync)?;
        let mut previous = local.clone();
        for _ in 0..2 {
            sync.remote_api_salt = Some(random_id()?);
            let current = external_key(&sync)?;
            assert!(previous != current && current != local);
            hosting.update(Some(&mut sync), Some(&key), &devices, &events);
            let catalog = async {
                loop {
                    let r = http
                        .get(format!("{base}/models"))
                        .bearer_auth(&current)
                        .send()
                        .await?;
                    if r.status().is_success() {
                        let data: Value = r.json().await?;
                        assert_eq!(data["data"][0]["id"], "phone-model");
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                Ok::<_, anyhow::Error>(())
            };
            let respond = async {
                let Some(Event::Incoming(Origin::External(_, salt), _, reply)) =
                    requests.recv().await
                else {
                    panic!("expected external API request")
                };
                assert_eq!(Some(salt), sync.remote_api_salt);
                reply
                    .send(json!({"models":[{"id":"phone-model"}]}))
                    .await
                    .unwrap();
            };
            tokio::time::timeout(Duration::from_secs(12), async {
                let (r, ()) = tokio::join!(catalog, respond);
                r
            })
            .await??;
            assert_eq!(
                http.get(format!("{base}/models"))
                    .bearer_auth(&previous)
                    .send()
                    .await?
                    .status(),
                StatusCode::UNAUTHORIZED
            );
            previous = current;
        }
        let pending=http.post(format!("{base}/chat/completions")).bearer_auth(&previous)
            .json(&json!({"model":"phone-model","messages":[{"role":"user","content":"test"}],"stream":true}));
        let response = tokio::spawn(async move { pending.send().await?.error_for_status() });
        let Some(Event::Incoming(_, _, sink)) =
            tokio::time::timeout(Duration::from_secs(10), requests.recv()).await?
        else {
            panic!("missing inference")
        };
        sink.send(json!({"preview":"starting"})).await?;
        drop(response.await??);
        tokio::time::timeout(Duration::from_secs(12), sink.closed()).await?;
        sync.remote_api_salt = None;
        hosting.update(Some(&mut sync), Some(&key), &devices, &events);
        assert!(external_key(&sync).is_err());
        assert_eq!(model_api::credential(&sync)?, local);
        server.abort();
        Ok(())
    }
}
