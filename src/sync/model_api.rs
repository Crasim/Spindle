//! OpenAI-compatible API for local apps and opt-in direct LAN/VPN access.
use super::{
    adapter::SyncState,
    model_relay::{Event, Origin},
};
use anyhow::Result;
use axum::{
    Extension, Json, Router,
    extract::{ConnectInfo, DefaultBodyLimit, Request, State},
    http::{HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response, Sse, sse},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;
use std::{
    net::{IpAddr, SocketAddr},
    sync::{Arc, Weak},
};
use tokio::sync::{mpsc, watch};

#[cfg(not(test))]
const PORT: u16 = 18179;
#[cfg(test)]
const PORT: u16 = 0;
type Key = (String, String);
pub(super) type Error = (StatusCode, Json<Value>);

pub(crate) fn credential(sync: &SyncState) -> Result<String> {
    let salt = sync
        .api_salt
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("Model API is off"))?;
    let signed = sync
        .identity
        .device
        .sign(format!("Spindle loopback inference API v1 {salt}").as_bytes())?;
    Ok(super::core::hex(&super::core::sha256(&signed)))
}

#[derive(Clone)]
enum Access {
    Loopback {
        key: Key,
        salt: String,
        token: String,
    },
    Network {
        grants: watch::Receiver<Arc<super::model_gateway::Grants>>,
        enabled: Weak<()>,
    },
}
#[derive(Clone)]
struct Api {
    access: Access,
    tx: mpsc::Sender<Event>,
}

/// Only the separately enabled network listener accepts LAN API credentials.
#[derive(Default)]
pub(super) struct NetworkServer {
    listener: Option<(tokio::task::JoinHandle<()>, Arc<()>, u16)>,
    retry: Option<std::time::Instant>,
}
impl Drop for NetworkServer {
    fn drop(&mut self) {
        self.stop();
    }
}
impl NetworkServer {
    pub(super) fn stop(&mut self) {
        if let Some((task, _, _)) = self.listener.take() {
            task.abort();
        }
        self.retry = None;
    }
    pub(super) fn update(
        &mut self,
        s: &mut SyncState,
        grants: Option<&watch::Sender<Arc<super::model_gateway::Grants>>>,
        events: &mpsc::Sender<Event>,
    ) {
        if let Some(grants) = grants.filter(|_| s.direct_model_api) {
            if self
                .listener
                .as_ref()
                .is_some_and(|(t, _, _)| t.is_finished())
            {
                self.stop();
            }
            if self.listener.is_none()
                && self
                    .retry
                    .is_none_or(|when| std::time::Instant::now() >= when)
            {
                match network_listener(grants.subscribe(), events.clone()) {
                    Ok(listener) => {
                        self.listener = Some(listener);
                        self.retry = None;
                        s.direct_api_error.clear();
                    }
                    Err(e) => {
                        s.direct_api_error = format!("Could not listen on the network: {e}");
                        self.retry = Some(std::time::Instant::now() + Duration::from_secs(10));
                    }
                }
            }
        } else {
            self.stop();
            s.direct_api_error.clear();
        }
        let port = self.listener.as_ref().map(|(_, _, p)| *p);
        if s.direct_api_port != port {
            s.direct_api_port = port;
            s.wanted = Some(super::adapter::Want::Now);
        }
    }
}

fn network_listener(
    grants: watch::Receiver<Arc<super::model_gateway::Grants>>,
    tx: mpsc::Sender<Event>,
) -> Result<(tokio::task::JoinHandle<()>, Arc<()>, u16)> {
    let port = if cfg!(test) { 0 } else { 18180 };
    let listener = tokio::net::TcpListener::from_std(super::routes::listen(port)?)?;
    let port = listener.local_addr()?.port();
    let enabled = Arc::new(());
    let app = router(Api {
        access: Access::Network {
            grants,
            enabled: Arc::downgrade(&enabled),
        },
        tx,
    });
    let task = tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await;
    });
    Ok((task, enabled, port))
}
fn lan_or_vpn(ip: IpAddr) -> bool {
    let ip = ip.to_canonical();
    let private = match ip {
        IpAddr::V4(ip) => {
            ip.is_loopback()
                || ip.is_private()
                || ip.is_link_local()
                || (ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1]))
        }
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
    };
    private
        || if_addrs::get_if_addrs()
            .unwrap_or_default()
            .into_iter()
            .any(|nic| match (ip, nic.addr) {
                (IpAddr::V4(peer), if_addrs::IfAddr::V4(local)) => {
                    let mask = u32::from(local.netmask);
                    mask != 0 && (u32::from(peer) ^ u32::from(local.ip)) & mask == 0
                }
                (IpAddr::V6(peer), if_addrs::IfAddr::V6(local)) => {
                    let mask = u128::from(local.netmask);
                    mask != 0 && (u128::from(peer) ^ u128::from(local.ip)) & mask == 0
                }
                _ => false,
            })
}
#[derive(Default)]
pub(super) struct Server {
    bound: Option<(Key, String)>,
    server: Option<tokio::task::JoinHandle<()>>,
}
impl Drop for Server {
    fn drop(&mut self) {
        if let Some(handle) = self.server.take() {
            handle.abort();
        }
    }
}
impl Server {
    pub(super) fn update(
        &mut self,
        sync: Option<&mut SyncState>,
        key: Option<&Key>,
        tx: &mpsc::Sender<Event>,
    ) {
        let desired = key
            .cloned()
            .zip(sync.as_ref().and_then(|s| s.api_salt.clone()));
        if self.bound == desired {
            return;
        }
        if let Some(handle) = self.server.take() {
            handle.abort();
        }
        self.bound = desired.clone();
        let Some(s) = sync else {
            return;
        };
        s.api_status.clear();
        let Some((key, salt)) = desired else {
            return;
        };
        let result = (|| -> Result<_> {
            let tcp = std::net::TcpListener::bind(("127.0.0.1", PORT))?;
            let base = format!("http://{}/v1", tcp.local_addr()?);
            tcp.set_nonblocking(true)?;
            let tcp = tokio::net::TcpListener::from_std(tcp)?;
            let router = router(Api {
                access: Access::Loopback {
                    key,
                    salt,
                    token: credential(s)?,
                },
                tx: tx.clone(),
            });
            Ok((
                base,
                tokio::spawn(async move {
                    let _ = axum::serve(tcp, router).await;
                }),
            ))
        })();
        match result {
            Ok((base, handle)) => {
                self.server = Some(handle);
                s.api_status = base;
            }
            Err(err) => {
                s.api_status =
                    format!("Could not start the model API: {err}. Toggle it off and on to retry.")
            }
        }
    }
}

pub(super) fn fail(code: StatusCode, msg: &str) -> Error {
    (code, Json(json!({"error":{"message":msg}})))
}
async fn authenticate(
    State(api): State<Api>,
    headers: HeaderMap,
    mut req: Request,
    next: Next,
) -> Response {
    let token = headers
        .get("authorization")
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.split_once(' '))
        .filter(|(scheme, token)| scheme.eq_ignore_ascii_case("bearer") && token.len() == 64)
        .map(|(_, token)| token);
    let origin = token.and_then(|token| match &api.access {
        Access::Loopback {
            key,
            salt,
            token: expected,
        } => (super::core::sha256(token.as_bytes()) == super::core::sha256(expected.as_bytes()))
            .then(|| Origin::Local(key.clone(), salt.clone())),
        Access::Network { grants, enabled } => {
            let from = req.extensions().get::<ConnectInfo<SocketAddr>>()?;
            if enabled.upgrade().is_none() || grants.has_changed().is_err() {
                return None;
            }
            let origin = super::model_gateway::openai_origin(&grants.borrow(), token)?;
            lan_or_vpn(from.0.ip()).then(|| Origin::DirectApi(Box::new(origin)))
        }
    });
    let Some(origin) = origin else {
        return fail(
            StatusCode::UNAUTHORIZED,
            "A Spindle model API key is required",
        )
        .into_response();
    };
    req.extensions_mut().insert(origin);
    next.run(req).await
}

fn router(api: Api) -> Router {
    Router::new()
        .route("/v1/models", get(models))
        .route("/v1/chat/completions", post(chat))
        .layer(DefaultBodyLimit::max(8 * 1024 * 1024))
        .layer(middleware::from_fn_with_state(api.clone(), authenticate))
        .with_state(api)
}

impl Api {
    fn submit(
        &self,
        origin: Origin,
        req: Value,
    ) -> std::result::Result<mpsc::Receiver<Value>, Error> {
        let (tx, rx) = mpsc::channel(3);
        let event = Event::Incoming(origin, req, tx);
        self.tx
            .try_send(event)
            .map_err(|_| fail(StatusCode::SERVICE_UNAVAILABLE, "Model service is busy"))?;
        Ok(rx)
    }
}
async fn frame(rx: &mut mpsc::Receiver<Value>) -> std::result::Result<Value, Error> {
    let v = rx
        .recv()
        .await
        .ok_or_else(|| fail(StatusCode::SERVICE_UNAVAILABLE, "The model request stopped"))?;
    if let Some(error) = v["error"].as_str() {
        return Err(fail(StatusCode::BAD_GATEWAY, error));
    }
    Ok(v)
}
async fn models(
    State(api): State<Api>,
    Extension(origin): Extension<Origin>,
) -> std::result::Result<Json<Value>, Error> {
    list(api.submit(origin, json!({"op":"model-relay-catalog"}))?).await
}
pub(super) async fn list(mut rx: mpsc::Receiver<Value>) -> std::result::Result<Json<Value>, Error> {
    let result = frame(&mut rx).await?;
    let data: Vec<_> = result["models"].as_array().into_iter().flatten().map(|m|
        json!({"id":m["id"],"object":"model","created":0,"owned_by":"spindle","name":m["label"],"context_length":m["window"]})).collect();
    Ok(Json(json!({"object":"list","data":data})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Completion {
    model: String,
    messages: Vec<TextMessage>,
    #[serde(default)]
    stream: bool,
    temperature: Option<f32>,
    #[serde(alias = "max_tokens")]
    max_completion_tokens: Option<u64>,
    stream_options: Option<StreamOptions>,
}
#[derive(Deserialize)]
struct StreamOptions {
    #[serde(default)]
    include_usage: bool,
}
#[derive(Deserialize)]
struct TextMessage {
    role: String,
    content: String,
}

fn usage_counts(v: &Value) -> Value {
    let input = v["input"].as_u64().unwrap_or_default();
    let output = v["output"].as_u64().unwrap_or_default();
    json!({"prompt_tokens":input,"completion_tokens":output,"total_tokens":input.saturating_add(output)})
}

async fn chat(
    State(api): State<Api>,
    Extension(origin): Extension<Origin>,
    Json(body): Json<Completion>,
) -> std::result::Result<Response, Error> {
    complete(body, |req| api.submit(origin, req)).await
}
pub(super) async fn complete(
    body: Completion,
    submit: impl FnOnce(Value) -> std::result::Result<mpsc::Receiver<Value>, Error>,
) -> std::result::Result<Response, Error> {
    if body.messages.is_empty()
        || body.messages.iter().any(|m| {
            !matches!(
                m.role.as_str(),
                "system" | "developer" | "assistant" | "user"
            )
        })
    {
        return Err(fail(
            StatusCode::BAD_REQUEST,
            "Send at least one text message with role system, user, or assistant",
        ));
    }
    let mut obs = crate::automation::Observation::default();
    if body.max_completion_tokens == Some(0) {
        return Err(fail(
            StatusCode::BAD_REQUEST,
            "The output limit must be positive",
        ));
    }
    let include_usage = body.stream_options.is_some_and(|v| v.include_usage);
    obs.tuning.temperature = body.temperature;
    obs.max_output_tokens = body.max_completion_tokens;
    obs.tuning
        .validate()
        .map_err(|_| fail(StatusCode::BAD_REQUEST, "Invalid temperature"))?;
    let msgs: Vec<_> = body
        .messages
        .into_iter()
        .map(|m| {
            crate::ollama::Message::new(
                if m.role == "developer" {
                    "system"
                } else {
                    &m.role
                },
                m.content,
            )
        })
        .collect();
    let mut rx = submit(super::model_relay::request(&body.model, &msgs, &obs))?;
    let id = format!(
        "chatcmpl-{}",
        super::core::hex(
            &crate::vault::random::<16>()
                .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "Could not start request"))?
        )
    );
    let created = crate::automation::now();
    let model = body.model;
    if !body.stream {
        loop {
            let v = frame(&mut rx).await?;
            if let Some(answer) = v["answer"].as_str() {
                return Ok(Json(json!({"id":id,"object":"chat.completion","created":created,"model":model,"choices":[{
                    "index":0,"message":{"role":"assistant","content":answer},"finish_reason":if v["limited"] == true {"length"} else {"stop"}
                }],"usage":usage_counts(&v)})).into_response());
            }
        }
    }
    let first = frame(&mut rx).await?;
    let stream = futures_util::stream::unfold(
        (rx, Some(first), String::new(), false, false, None::<Value>),
        move |(mut rx, first, previous, done, closed, mut usage)| {
            let (model, id) = (model.clone(), id.clone());
            async move {
                if closed {
                    return None;
                }
                if done && let Some(usage) = usage.take() {
                    let data = json!({"id":id,"object":"chat.completion.chunk","created":created,"model":model,"choices":[],"usage":usage});
                    return Some((
                        Ok(sse::Event::default().data(data.to_string())),
                        (rx, None, previous, true, false, None),
                    ));
                }
                let (data, text, done_next) = if done {
                    ("[DONE]".to_owned(), previous, true)
                } else {
                    let v = match first {
                        Some(v) => v,
                        None => rx
                            .recv()
                            .await
                            .unwrap_or_else(|| json!({"error":"The model request stopped"})),
                    };
                    let final_chunk = v.get("answer").is_some();
                    if final_chunk && include_usage {
                        usage = Some(usage_counts(&v));
                    }
                    let text = v["answer"].as_str().or(v["preview"].as_str()).unwrap_or("");
                    match (v["error"].as_str(),text.strip_prefix(&previous)) {
                    (None,Some(delta)) => (json!({"id":id,"object":"chat.completion.chunk","created":created,"model":model,
                        "choices":[{"index":0,"delta":{"role":"assistant","content":delta},"finish_reason":
                            if final_chunk {Some(if v["limited"] == true {"length"} else {"stop"})} else {None}}]}).to_string(),text.to_owned(),final_chunk),
                    (error,_) => (json!({"error":{"message":error.unwrap_or("The provider restarted its reply")}}).to_string(),previous,true),
                }
                };
                Some((
                    Ok::<_, std::convert::Infallible>(sse::Event::default().data(data)),
                    (rx, None, text, done_next, done, usage),
                ))
            }
        },
    );
    Ok(Sse::new(stream)
        .keep_alive(sse::KeepAlive::new().interval(Duration::from_secs(10)))
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn local_apps_use_one_authenticated_catalog_for_both_reply_formats() -> Result<()> {
        let space = crate::sync::space::Space::create("Phone", None)?;
        let mut sync = SyncState::new(space.id);
        sync.api_salt = Some("first".into());
        let old = credential(&sync)?;
        sync.api_salt = Some("second".into());
        let token = credential(&sync)?;
        assert_ne!(old, token);
        let (tx, mut rx) = mpsc::channel(4);
        let key = (
            sync.identity.keys.space.clone(),
            sync.identity.device.id.clone(),
        );
        let socket = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let base = format!("http://{}/v1", socket.local_addr()?);
        let app = router(Api {
            access: Access::Loopback {
                key,
                salt: "second".into(),
                token: token.clone(),
            },
            tx,
        });
        let server = tokio::spawn(async { axum::serve(socket, app).await.unwrap() });
        let http = crate::local_servers::client(Duration::from_secs(5))?;
        assert_eq!(
            http.get(format!("{base}/models")).send().await?.status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            http.get(format!("{base}/models"))
                .bearer_auth(old)
                .send()
                .await?
                .status(),
            StatusCode::UNAUTHORIZED
        );
        assert!(rx.try_recv().is_err());
        let available = "@relay-desktop/@gpu/inkling";
        let worker = tokio::spawn(async move {
            for index in 0..3 {
                let Some(Event::Incoming(Origin::Local(_, salt), req, sink)) = rx.recv().await
                else {
                    panic!("Missing request");
                };
                assert_eq!(salt, "second");
                if index == 0 {
                    assert_eq!(req["op"], "model-relay-catalog");
                    sink.send(json!({"models":[{"id":available,"label":"Inkling","window":32768},{"id":"local"}]})).await.unwrap();
                } else {
                    assert_eq!(req["model"], available);
                    assert_eq!(req["messages"][0]["content"], "Hello");
                    sink.send(json!({"preview":"Hi"})).await.unwrap();
                    sink.send(json!({"answer":"Hi there","input":4,"output":2}))
                        .await
                        .unwrap();
                }
            }
        });
        let r: Value = http
            .get(format!("{base}/models"))
            .bearer_auth(&token)
            .send()
            .await?
            .json()
            .await?;
        assert_eq!(r["data"][0]["id"], available);
        assert_eq!(r["data"][1]["id"], "local");
        for stream in [false, true] {
            let body = json!({"model":available,"messages":[{"role":"user","content":"Hello"}],"stream":stream});
            let r = http
                .post(format!("{base}/chat/completions"))
                .bearer_auth(&token)
                .json(&body)
                .send()
                .await?
                .error_for_status()?;
            if stream {
                let text = r.text().await?;
                assert!(
                    text.contains(r#""content":"Hi""#)
                        && text.contains(r#""content":" there""#)
                        && text.contains("[DONE]")
                );
            } else {
                let v: Value = r.json().await?;
                assert_eq!(v["choices"][0]["message"]["content"], "Hi there");
                assert_eq!(v["usage"]["total_tokens"], 6);
            }
        }
        worker.await?;
        server.abort();
        Ok(())
    }
}
