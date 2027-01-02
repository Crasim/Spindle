use crate::generation::{Continuation, Limits};
use crate::generation::capacity;
use crate::generation::quant::Quantization;
use anyhow::{Context, Result, bail, ensure};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Instant,
};

/// The local Ollama server, or the one SPINDLE_OLLAMA names (for example
/// http://192.168.1.42:11434), read once.
static CHOSEN: std::sync::RwLock<String> = std::sync::RwLock::new(String::new());
static ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Use the Ollama settings: whether it's a provider at all, and its address (empty: this
/// computer, or SPINDLE_OLLAMA).
pub(crate) fn configure(on: bool, url: &str) {
    ON.store(on, std::sync::atomic::Ordering::Relaxed);
    set_endpoint(url);
}

pub(crate) fn enabled() -> bool {
    ON.load(std::sync::atomic::Ordering::Relaxed)
}

fn set_endpoint(url: &str) {
    let url = base_url(url);
    if let Ok(mut c) = CHOSEN.write() && *c != url {
        *c = url;
    }
}

fn base_url(url: &str) -> String {
    let url = url.trim().trim_end_matches('/');
    if url.is_empty() || url.starts_with("http://") || url.starts_with("https://") {
        url.to_owned()
    } else {
        format!("http://{url}")
    }
}

pub(crate) fn endpoint() -> String {
    if let Ok(c) = CHOSEN.read()
        && !c.is_empty()
    {
        return c.clone();
    }
    default_endpoint()
}

pub(crate) fn default_endpoint() -> String {
    std::env::var("SPINDLE_OLLAMA")
        .ok()
        .filter(|u| u.starts_with("http"))
        .map(|u| u.trim_end_matches('/').to_owned())
        .unwrap_or_else(|| "http://127.0.0.1:11434".into())
}

static KEYS: std::sync::LazyLock<Mutex<HashMap<String, Option<String>>>> =
    std::sync::LazyLock::new(Default::default);

fn credential(base: &str) -> String {
    let hash = ring::digest::digest(&ring::digest::SHA256, base.as_bytes());
    format!("ollama-{}", crate::sync::core::hex(hash.as_ref()))
}

#[cfg(not(any(windows, target_os = "android")))]
fn key_path(target: &str) -> std::path::PathBuf {
    crate::runtime::data_dir().join("credentials").join(target)
}

pub(crate) fn load_key(target: &str) -> Result<Option<String>> {
    #[cfg(windows)]
    return match keyring::Entry::new("Spindle", target)?.get_password() {
        Ok(key) => Ok(Some(key)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(error) => Err(error).context("Read provider key in Windows Credential Manager"),
    };
    #[cfg(not(windows))]
    {
        #[cfg(target_os = "android")]
        let path = crate::oauth::android_key_path(target)?;
        #[cfg(not(target_os = "android"))]
        let path = key_path(target);
        if !path.try_exists()? {
            return Ok(None);
        }
        #[cfg(target_os = "android")]
        return crate::oauth::android_key(target).map(Some);
        #[cfg(not(target_os = "android"))]
        Ok(Some(String::from_utf8(crate::vault::local(&std::fs::read(path)?, false)?)?))
    }
}

#[cfg(all(windows,not(test)))]
pub(crate) fn forget_local_key(address:&str)->Result<()> {
    let base=base_url(address);
    let default=default_endpoint();
    save_credential(&credential(&default),"")?;
    if !base.is_empty() && base!=default {save_credential(&credential(&base),"")?;}
    Ok(())
}

pub(crate) fn store_key(address: &str, key: &str) -> Result<()> {
    let base = base_url(address);
    let base = if base.is_empty() { default_endpoint() } else { base };
    let url = reqwest::Url::parse(&base).context("Enter an Ollama server address")?;
    ensure!(matches!(url.scheme(), "http" | "https") && url.has_host() && url.username().is_empty()
        && url.password().is_none() && url.query().is_none() && url.fragment().is_none(),
        "Enter a server URL without credentials, a query, or a fragment");
    let target = credential(&base);
    let mut keys = KEYS.lock().unwrap();
    save_credential(&target, key)?;
    keys.insert(base, (!key.is_empty()).then(|| key.to_owned()));
    Ok(())
}

pub(crate) fn save_credential(target: &str, key: &str) -> Result<()> {
    ensure!(key.len() <= 4096 && key.bytes().all(|b| b.is_ascii_graphic()), "Invalid provider API key");
    #[cfg(windows)]
    {
        let entry = keyring::Entry::new("Spindle", target)?;
        if key.is_empty() {
            match entry.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => (),
                Err(error) => return Err(error.into()),
            }
        } else {
            entry.set_password(key).context("Save provider key in Windows Credential Manager")?;
        }
    }
    #[cfg(not(windows))]
    {
        #[cfg(target_os = "android")]
        let path = crate::oauth::android_key_path(target)?;
        #[cfg(not(target_os = "android"))]
        let path = key_path(target);
        if key.is_empty() {
            match std::fs::remove_file(path) {
                Ok(()) => (),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
                Err(error) => return Err(error.into()),
            }
        } else {
            #[cfg(target_os = "android")]
            crate::oauth::store_android_key(target, key)?;
            #[cfg(not(target_os = "android"))]
            {
                std::fs::create_dir_all(path.parent().context("No credential directory")?)?;
                let protected = crate::vault::local(key.as_bytes(), true)?;
                crate::tools::write_generated(&path, &protected, true)?;
            }
        }
    }
    Ok(())
}

pub(crate) fn request(client: &Client, method: reqwest::Method, path: &str) -> Result<reqwest::RequestBuilder> {
    request_for(client, method, &endpoint(), path)
}

pub(crate) fn request_for(client: &Client, method: reqwest::Method, base: &str, path: &str) -> Result<reqwest::RequestBuilder> {
    let request = client.request(method, format!("{base}/api/{path}"));
    let mut keys = KEYS.lock().unwrap();
    let key = match keys.entry(base.to_owned()) {
        std::collections::hash_map::Entry::Occupied(key) => key.into_mut(),
        std::collections::hash_map::Entry::Vacant(key) => {
            let found = load_key(&credential(key.key()))?;
            key.insert(found)
        }
    };
    match key {
        Some(secret) => Ok(request.bearer_auth(secret.as_str())),
        None => Ok(request),
    }
}

/// SPINDLE_SAMPLING=default leaves small models at their own sampling settings, for comparing.
fn plain_sampling() -> bool {
    std::env::var("SPINDLE_SAMPLING").is_ok_and(|v| v == "default")
}

/// Model sizes in billions of parameters, as Ollama reported them.
static SIZES: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, f64>>> =
    std::sync::LazyLock::new(Default::default);

/// A model's size in billions of parameters, once Spindle has asked Ollama about it.
pub fn known_size(model: &str) -> Option<f64> {
    let sizes = SIZES.lock().ok()?;
    let (scope, tag) = crate::providers::route(model);
    sizes.get(model).copied().or_else(|| {
        if matches!(scope, "ollama" | "ollama-cloud") { sizes.get(tag).copied() } else { None }
    })
}

/// "2.6B", "360M" from /api/show details, or the parameter count from model_info.
fn parameter_size(v: &Value) -> Option<f64> {
    if let Some(s) = v["details"]["parameter_size"].as_str() {
        let s = s.trim().to_ascii_uppercase();
        let (num, scale) = match s.chars().last()? {
            'B' => (&s[..s.len() - 1], 1.0),
            'M' => (&s[..s.len() - 1], 0.001),
            'T' => (&s[..s.len() - 1], 1000.0),
            _ => (s.as_str(), 1e-9),
        };
        if let Ok(n) = num.parse::<f64>() {
            return Some(n * scale);
        }
    }
    v["model_info"]["general.parameter_count"]
        .as_f64()
        .map(|n| n / 1e9)
}

/// For troubleshooting: when SPINDLE_TRACE names a folder, every request to Ollama and the
/// whole reply (with any native tool calls) is appended there, one JSON line per request, in
/// trace-YYYY-MM-DD.jsonl. Off unless the variable is set.
fn trace(body: &Value, answer: &str, native: &[Value], outcome: &dyn std::fmt::Debug) {
    let Some(dir) = std::env::var_os("SPINDLE_TRACE").map(std::path::PathBuf::from) else {
        return;
    };
    let _ = std::fs::create_dir_all(&dir);
    let now = chrono::Local::now();
    let line = json!({
        "time": now.to_rfc3339(),
        "request": body,
        "answer": answer,
        "native_tool_calls": native,
        "outcome": format!("{outcome:?}"),
    });
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(format!("trace-{}.jsonl", now.format("%Y-%m-%d"))))
    {
        use std::io::Write;
        let _ = writeln!(f, "{line}");
    }
}

/// Appending to a shared history copies handles, including for image-heavy prompts.
pub type Message = crate::state::pages::Record<MessageData>;

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct MessageData {
    pub role: String,
    pub content: String,
    /// An optional, one-reply subset of the tools already available in this system prompt.
    #[serde(skip)]
    pub(crate) tool_focus: Option<String>,
    /// Base64 images for vision models. Ollama reads this field as is; other providers
    /// get it converted by `providers::wire_messages`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<String>,
}

impl Message {
    pub fn new(role: &str, content: impl Into<String>) -> Self {
        MessageData {
            role: role.into(),
            content: content.into(),
            images: vec![],
            tool_focus: None,
        }.into()
    }

    pub fn with_images(mut self, images: Vec<String>) -> Self {
        self.images = images;
        self
    }

    pub(crate) fn offered_tools(&self) -> Vec<serde_json::Value> {
        let mut tools = crate::tools::offered(&self.content);
        if let Some(name) = &self.tool_focus {
            tools.retain(|tool| tool["function"]["name"].as_str() == Some(name.as_str()));
        }
        tools
    }
}

/// The MIME type of base64 image data, from its first bytes.
pub fn image_type(data: &str) -> &'static str {
    if data.starts_with("/9j/") {
        "image/jpeg"
    } else if data.starts_with("R0lGOD") {
        "image/gif"
    } else if data.starts_with("UklGR") {
        "image/webp"
    } else {
        "image/png"
    }
}

#[derive(Deserialize)]
struct Tag {
    name: String,
    #[serde(flatten)]
    metadata: serde_json::Map<String, Value>,
    remote_model: Option<String>,
    remote_host: Option<String>,
    capabilities: Option<Vec<String>>,
}

impl Tag {
    fn remote(&self) -> bool {
        self.remote_model.as_deref().is_some_and(|s| !s.is_empty())
            || self.remote_host.as_deref().is_some_and(|s| !s.is_empty())
            || self.name.ends_with(":cloud") || self.name.ends_with("-cloud")
    }

    fn catalog_id(&self, provider: Option<&str>) -> Option<(String, bool)> {
        if self
            .capabilities
            .as_ref()
            .is_some_and(|c| !c.iter().any(|s| s == "completion"))
        {
            return None;
        }
        let remote = self.remote();
        let id = if let Some(provider) = provider {
            format!("@{provider}/{}", self.name)
        } else if remote {
            format!("@ollama-cloud/{}", self.name)
        } else {
            self.name.clone()
        };
        Some((id, remote))
    }
}

/// Recheck the current catalog, including remote aliases with a local-looking tag.
/// Choose a smaller local reviewer first to limit contention with the renderer.
pub(crate) async fn local_review_models(client: &Client, base: &str) -> Result<Vec<String>> {
    #[derive(Deserialize)]
    struct Catalog { models: Vec<Tag> }
    let mut tags = request_for(client, reqwest::Method::GET, base, "tags")?
        .send().await?.error_for_status()?.json::<Catalog>().await?.models;
    tags.sort_by_key(|t| t.metadata.get("size").and_then(Value::as_u64).unwrap_or(u64::MAX));
    Ok(tags.into_iter().filter(|t| !t.remote() && !t.name.starts_with('@'))
        .map(|t| t.name).collect())
}

struct Binding {
    provider: String,
    base: String,
    key: String,
}

#[derive(Default)]
pub(crate) struct ReplyPreview {
    pub owner: Option<(u64, u64)>,
    pub text: String,
}

#[derive(Clone)]
pub struct Ollama(
    pub(crate) Client,
    pub(crate) Option<tokio::sync::watch::Sender<ReplyPreview>>,
    Arc<Mutex<ModelMetadata>>,
    /// Catalog IDs whose Ollama capabilities include "thinking".
    Arc<Mutex<std::collections::BTreeSet<String>>>,
    /// Thinking levels reported by /api/show, by catalog ID.
    Arc<Mutex<HashMap<String, ThinkInfo>>>,
    /// Capabilities reported by /api/tags or /api/show ("vision", "audio", …), by catalog ID.
    Arc<Mutex<HashMap<String, Vec<String>>>>,
    Option<Arc<Binding>>,
    pub(crate) Arc<Mutex<std::collections::BTreeMap<String, crate::sync::model_relay::Client>>>,
    pub(crate) Arc<Mutex<capacity::History>>,
    /// Inference with a queue, cold weights or large prefill can pause before output.
    /// Metadata calls and warm local turns keep the shorter idle timeout.
    Client,
);

#[derive(Default)]
struct ModelMetadata {
    limits: HashMap<String, (Instant, Limits, Option<Quantization>)>,
    catalog: Arc<HashMap<String,Quantization>>,
}

#[derive(Clone, Copy, Default)]
struct Allocation {
    quant: Quantization,
    context: Option<u64>,
    size: Option<u64>,
    vram: Option<u64>,
}

impl Allocation {
    fn window(self, reported: Option<u64>, configured: Option<u64>) -> Option<u64> {
        use crate::generation::effective_window;
        effective_window(effective_window(reported, configured), self.context)
    }

    fn describe(self, remote: bool, reported: Option<u64>) -> String {
        let model = reported.map_or_else(|| "unreported".to_owned(), |n| n.to_string());
        if remote { return format!("Ollama Cloud · model context {model}"); }
        let mut source = format!("Ollama · model context {model}");
        if let Some(n) = self.context {
            source.push_str(&format!(" · loaded context {n}"));
        } else {
            source.push_str(" · allocation unreported");
        }
        if let (Some(size), Some(vram)) = (self.size, self.vram) {
            source.push_str(&format!(" · {} of {} MiB in VRAM", vram >> 20, size >> 20));
        }
        source
    }
}

/// A model's thinking levels from /api/show: exact values `think` accepts, in order.
/// `true` and `false` appear as "true" and "false".
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThinkInfo {
    pub values: Vec<String>,
    pub default: Option<String>,
}

impl ThinkInfo {
    pub fn supported(&self) -> bool {
        self.values.iter().any(|v| v != "false")
    }
    pub fn label(value: &str) -> String {
        match value {
            "false" | "none" => "Off".into(),
            "xhigh" => "Extra high".into(),
            "true" => "On".into(),
            v => {
                let mut c = v.chars();
                c.next()
                    .map(|f| f.to_uppercase().chain(c).collect())
                    .unwrap_or_default()
            }
        }
    }
}

/// Read the `thinking` object from /api/show, or infer on/off from capabilities.
pub fn think_info(show: &Value) -> Option<ThinkInfo> {
    let text = |v: &Value| match v {
        Value::Bool(b) => Some(b.to_string()),
        Value::String(s) if !s.is_empty() && s.len() <= 40 => Some(s.clone()),
        _ => None,
    };
    if let Some(t) = show.get("thinking").filter(|t| t.is_object()) {
        let values: Vec<String> = t["values"]
            .as_array()
            .map(|a| a.iter().filter_map(text).take(12).collect())
            .unwrap_or_default();
        return Some(ThinkInfo {
            values,
            default: text(&t["default"]),
        });
    }
    show["capabilities"]
        .as_array()
        .is_some_and(|c| c.iter().any(|s| s == "thinking"))
        .then(|| ThinkInfo {
            values: vec!["false".into(), "true".into()],
            default: None,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inference_wait_does_not_change_general_requests() {
        assert!(!Ollama::slow_prefill(false, false, 512));
        assert!(Ollama::slow_prefill(true, false, 512));
        assert!(Ollama::slow_prefill(false, true, 512));
        assert!(Ollama::slow_prefill(false, false, 128 * 1024));
    }


    #[tokio::test]
    async fn empty_reply_stream_preserves_counts_and_tool_only_results() -> Result<()> {
        use axum::{Json, Router, routing::{get, post}};
        for (case, msg, reason) in [
            ("reasoning", json!({"thinking":"private test fragment"}), "stop"),
            ("blank", json!({"content":"   "}), "stop"),
            ("refusal", json!({"refusal":"declined"}), "stop"),
            ("limited", json!({}), "length"),
            ("tool", json!({"tool_calls":[{"function":{"name":"list","arguments":{"path":"."}}}]}), "stop"),
        ] {
            let mut first = json!({"role":"assistant","content":""});
            first.as_object_mut().unwrap().extend(msg.as_object().unwrap().clone());
            let count = (case != "blank").then_some(791);
            let wire = format!("{}\n{}\n", json!({"message":first,"done":false}),
                json!({"done":true,"done_reason":reason,"prompt_eval_count":6530,"eval_count":count}));
            let router = Router::new()
                .route("/api/tags", get(|| async { Json(json!({"models":[{"name":"example:cloud"}]})) }))
                .route("/api/show", post(|| async { Json(json!({"context_length":131072})) }))
                .route("/api/chat", post(move || {let wire=wire.clone(); async move {wire}}));
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
            let base = format!("http://{}",listener.local_addr()?);
            let server = tokio::spawn(async move { axum::serve(listener,router).await.unwrap() });
            let api = Ollama::new()?.scoped("qa",&base,String::new());
            let mut obs = crate::automation::Observation::default();
            let result = api.chat_metered("@qa/example:cloud",&[Message::new("user","Fixture")],100,&mut obs).await;
            server.abort();
            assert_eq!(obs.input,6530);
            match case {
                "limited" => assert!(result?.is_empty() && obs.output_limited),
                "tool" => assert!(result?.contains("spindle-tool")),
                _ => {
                    let err = result.unwrap_err().downcast::<crate::generation::EmptyReply>()?;
                    assert_eq!(err.retryable,case != "refusal");
                    assert_eq!(err.detail.contains("reasoning only"),case == "reasoning");
                    assert!(!err.detail.contains("private test fragment"));
                    assert!(err.detail.contains(if count.is_some() {"output 791"} else {"output unreported"}));
                }
            }
        }
        Ok(())
    }

    #[tokio::test]
    async fn quantized_alias_changes_invalidate_metadata_and_learning() -> Result<()> {
        use axum::{Json, Router, routing::{get, post}};
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let index = Arc::new(AtomicUsize::new(0));
        let tags = index.clone();
        let show = index.clone();
        let app = Router::new()
            .route("/api/tags", get(move || {
                let variant = tags.load(SeqCst);
                async move { Json(json!({"models":[{
                    "name":"alias:cloud", "digest":if variant == 0 {"first"} else {"second"},
                    "details":{"quantization_level":if variant <= 1 {"Q4_K_M"} else {"Q8_0"}}
                }]})) }
            }))
            .route("/api/show",post(move || {
                let variant = show.load(SeqCst);
                async move { Json(json!({"context_length":131072,
                    "max_output_tokens":if variant == 2 {Some(4096)} else {None}})) }
            }))
            .route("/api/chat", post(|Json(body):Json<Value>| async move {
                Json(json!({"done":true,"done_reason":"length","message":{"role":"assistant","content":"partial"},
                    "prompt_eval_count":100,"eval_count":body["options"]["num_predict"]}))
            }));
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let base=format!("http://{}",listener.local_addr()?);
        let server=tokio::spawn(async move { axum::serve(listener,app).await.unwrap() });
        let api=Ollama::new()?.scoped("qa",&base,String::new());
        for (variant,expected) in [(0,16384),(0,32768),(1,16384),(2,4096)] {
            index.store(variant,SeqCst);
            let mut obs=crate::automation::Observation::default();
            api.chat_metered("@qa/alias:cloud",&[Message::new("user","Test")],100,&mut obs).await?;
            assert_eq!(obs.output_budget,Some(expected));
            let label=if variant==2 {"Weights Q8_0"} else {"Weights Q4_K_M"};
            assert!(obs.prompt_resources.iter().any(|s|s.contains(label)));
        }
        server.abort();
        Ok(())
    }

    #[tokio::test]
    #[ignore = "reads metadata from locally installed Ollama models without loading or generating"]
    async fn quant_live_catalog() -> Result<()> {
        let api=Ollama::new()?.scoped("qa","http://127.0.0.1:11434",String::new());
        let mut count=0;
        for (id,remote,variant) in api.catalog().await? {
            if remote {continue;}
            let model=crate::providers::route(&id).1;
            let limits=api.limits_for(&id,Some(variant)).await;
            let quant=variant.fallback(limits.quant).with_name(model);
            println!("{model} · {}", quant.summary());
            count+=1;
            if count==12 {break;}
        }
        assert!(count>0);
        Ok(())
    }

    #[tokio::test]
    async fn capacity_follows_live_allocations_and_cold_start_is_server_managed() -> Result<()> {
        use axum::{Json, Router, routing::{get, post}};
        use std::sync::atomic::{AtomicU64, Ordering};
        let active = Arc::new(AtomicU64::new(0));
        let server_size = active.clone();
        let preload = active.clone();
        let (tx, mut requests) = tokio::sync::mpsc::unbounded_channel();
        let app = Router::new()
            .route("/api/generate", post(move |Json(body): Json<Value>| {
                assert_eq!(body,json!({"model":"fixture:latest","stream":false}));
                preload.store(98304, Ordering::Relaxed);
                async { Json(json!({"done":true,"done_reason":"load"})) }
            }))
            .route("/api/tags", get(|| async { Json(json!({"models":[{"name":"fixture:latest"}]})) }))
            .route("/api/show", post(|| async { Json(json!({"context_length":131072, "max_output_tokens":65536})) }))
            .route("/api/ps", get(move || {
                let n = server_size.load(Ordering::Relaxed);
                async move { Json(json!({"models":[{"name":"unrelated","context_length":1024},
                    {"name":"fixture:latest","context_length":n,"size":8388608,"size_vram":4194304}]})) }
            }))
            .route("/api/chat", post({
                let active = active.clone();
                move |Json(body): Json<Value>| {
                    tx.send(body).unwrap();
                    if active.load(Ordering::Relaxed)==0 { active.store(98304,Ordering::Relaxed); }
                    async { Json(json!({"message":{"role":"assistant","content":"Ready"},"done":true,"eval_count":1})) }
                }
            }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let origin = format!("http://{}",listener.local_addr()?);
        let server = tokio::spawn(async move { axum::serve(listener,app).await.unwrap() });
        let api = Ollama::new()?.scoped("gpu",&origin,String::new());
        let id = "@gpu/fixture:latest";
        let messages=[Message::new("user","Hello")];
        let mut obs = crate::automation::Observation::default();
        assert_eq!(api.context_window(id,None).await,Some(Ollama::DEFAULT_CONTEXT));
        assert_eq!(active.load(Ordering::Relaxed),0);
        assert_eq!(api.probe_window(id,None,true).await,Some(98304));
        assert!(requests.try_recv().is_err());
        active.store(0,Ordering::Relaxed);
        api.chat_metered(id,&messages,100,&mut obs).await?;
        assert!(requests.try_recv()?["options"].get("num_ctx").is_none());
        assert_eq!(obs.window,Some(98304));
        assert!(obs.prompt_resources.iter().any(|s| s.contains("4 of 8 MiB") && s.contains("98304")));
        for (size, allowed) in [(98304,65536),(8192,8192-78),(131072,65536)] {
            active.store(size,Ordering::Relaxed);
            api.chat_metered(id,&messages,100,&mut obs).await?;
            let body=requests.try_recv()?;
            assert_eq!(body["options"]["num_predict"],allowed);
            assert_eq!(obs.window,Some(size));
        }
        server.abort();
        Ok(())
    }

    #[tokio::test]
    #[ignore = "requires a running Ollama with the selected model, makes one short model request"]
    async fn capacity_live_ollama() -> Result<()> {
        let tag=std::env::var("SPINDLE_CAPACITY_MODEL")?;
        let api = Ollama::new()?.scoped("qa","http://127.0.0.1:11434",String::new());
        let id=format!("@qa/{tag}");
        let mut obs = crate::automation::Observation::default();
        obs.tuning.thinking=crate::state::Thinking::Off;
        let messages=[Message::new("user","Reply with exactly the single word READY.")];
        let before=api.context_window(&id,None).await;
        obs.window=api.probe_window(&id,None,true).await;
        let result=api.chat_metered(&id,&messages,100,&mut obs).await?;
        println!("{id} window before {before:?}, after {:?}, input {}, output {}, length stop {}, {:?}",
            obs.window,obs.input,obs.output,obs.output_limited,obs.prompt_resources);
        assert!(!result.trim().is_empty() && !obs.output_limited && !obs.rejected);
        assert!(obs.output_budget.is_some_and(|n| n>0));
        Ok(())
    }

    #[test]
    fn ollama_key_applies_only_to_its_server() {
        let first = "http://127.0.0.1:61001";
        let second = "http://127.0.0.1:61002";
        KEYS.lock().unwrap().extend([(first.to_owned(), Some("test-key".into())), (second.to_owned(), None)]);
        let client = Client::new();
        for (base, expected) in [(first, Some("Bearer test-key")), (second, None)] {
            let req = request_for(&client, reqwest::Method::GET, base, "tags").unwrap().build().unwrap();
            assert_eq!(req.headers().get(reqwest::header::AUTHORIZATION).and_then(|value| value.to_str().ok()), expected);
        }
        let mut keys = KEYS.lock().unwrap();
        keys.remove(first);
        keys.remove(second);
    }
    #[test]
    fn thinking_levels_come_from_show() {
        let gpt =
            think_info(&json!({"thinking":{"values":["low","medium","high"],"default":"medium"}}))
                .unwrap();
        assert_eq!(gpt.values, ["low", "medium", "high"]);
        assert_eq!(gpt.default.as_deref(), Some("medium"));
        assert!(gpt.supported());
        let none = think_info(&json!({"thinking":{"values":[false]}})).unwrap();
        assert!(!none.supported());
        let toggle = think_info(&json!({"capabilities":["completion","thinking"]})).unwrap();
        assert_eq!(toggle.values, ["false", "true"]);
        assert!(think_info(&json!({"capabilities":["completion"]})).is_none());
        assert_eq!(ThinkInfo::label("false"), "Off");
        assert_eq!(ThinkInfo::label("medium"), "Medium");
    }
    #[test]
    fn remote_alias_with_local_looking_name_has_cloud_scope() {
        let remote: Tag =
            serde_json::from_value(json!({"name":"alias:latest","remote_model":"private-cloud"}))
                .unwrap();
        assert_eq!(
            remote.catalog_id(None).map(|(id, _)| id).as_deref(),
            Some("@ollama-cloud/alias:latest")
        );
        let local: Tag =
            serde_json::from_value(json!({"name":"model:latest","capabilities":["completion"]}))
                .unwrap();
        assert_eq!(local.catalog_id(None).map(|(id, _)| id).as_deref(), Some("model:latest"));
    }
}

impl Ollama {
    pub(crate) fn clear_model_metadata(&self) {
        *self.2.lock().unwrap() = ModelMetadata::default();
        self.3.lock().unwrap().clear();
        self.4.lock().unwrap().clear();
        self.5.lock().unwrap().clear();
        self.8.lock().unwrap().clear();
    }

    // For packing only, never a request to allocate memory on a cold server.
    pub(crate) const DEFAULT_CONTEXT: u64 = crate::compaction::UNKNOWN_WINDOW;

    pub fn new() -> Result<Self> {
        let client = |idle| Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .read_timeout(Duration::from_secs(idle))
            .timeout(Duration::from_secs(300))
            .build();
        let mut api = Self::with_client(client(180)?);
        api.9 = client(420)?;
        Ok(api)
    }

    pub(crate) fn with_client(client: Client) -> Self {
        Self(
            client.clone(),
            None,
            Default::default(),
            Default::default(),
            Default::default(),
            Default::default(),
            None,
            Default::default(),
            Default::default(),
            client,
        )
    }

    pub(crate) fn scoped(&self, provider: &str, base: &str, key: String) -> Self {
        let mut api = self.clone();
        api.6 = Some(Arc::new(Binding { provider: provider.into(), base: base.into(), key }));
        api
    }

    fn request(&self, method: reqwest::Method, path: &str) -> Result<reqwest::RequestBuilder> {
        self.request_with(&self.0, method, path)
    }

    fn slow_prefill(remote: bool, cold: bool, input_bytes: usize) -> bool {
        remote || cold || input_bytes >= 128 * 1024
    }

    fn request_with(&self, client: &Client, method: reqwest::Method, path: &str) -> Result<reqwest::RequestBuilder> {
        let Some(binding) = &self.6 else { return request(client, method, path); };
        let request = client.request(method, format!("{}/api/{path}", binding.base));
        Ok(if binding.key.is_empty() { request } else { request.bearer_auth(&binding.key) })
    }

    pub async fn models(&self) -> Result<Vec<String>> {
        Ok(self.catalog().await?.into_iter().map(|(model, _, _)| model).collect())
    }

    pub(crate) fn model_quants(&self) -> Arc<HashMap<String,Quantization>> {
        self.2.lock().unwrap().catalog.clone()
    }

    async fn catalog(&self) -> Result<Vec<(String, bool, Quantization)>> {
        if self.6.is_none() && !enabled() {
            return Ok(vec![]);
        }
        #[derive(Deserialize)]
        struct Tags {
            models: Vec<Tag>,
        }
        let tags: Tags = self.request(reqwest::Method::GET, "tags")?
            .send()
            .await
            .with_context(|| {
                let base = self.6.as_ref().map_or_else(endpoint, |binding| binding.base.clone());
                format!("Cannot reach Ollama at {base}")
            })?
            .error_for_status()?
            .json()
            .await?;
        let mut thinking = std::collections::BTreeSet::new();
        let mut reported = HashMap::new();
        let mut models: Vec<_> = tags
            .models
            .into_iter()
            .filter_map(|t| {
                let (id, remote) = t.catalog_id(self.6.as_ref().map(|binding| binding.provider.as_str()))?;
                if let Some(c) = &t.capabilities {
                    reported.insert(id.clone(), c.clone());
                }
                if t.capabilities
                    .as_ref()
                    .is_some_and(|c| c.iter().any(|s| s == "thinking"))
                {
                    thinking.insert(id.clone());
                }
                Some((id, remote, Quantization::read(&Value::Object(t.metadata))))
            })
            .collect();
        {
            let mut known = self.3.lock().unwrap();
            known.retain(|model| {
                let scope = crate::providers::route(model).0;
                self.6.as_ref().map_or(!matches!(scope, "ollama" | "ollama-cloud"), |binding| scope != binding.provider)
            });
            known.extend(thinking);
        }
        self.5.lock().unwrap().extend(reported);
        {
            let mut metadata = self.2.lock().unwrap();
            for (id,_,quant) in &models {
                if metadata.catalog.get(id) != Some(quant) {
                    Arc::make_mut(&mut metadata.catalog).insert(id.clone(),*quant);
                }
            }
        }
        models.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(models)
    }

    /// Capabilities Ollama has reported per model.
    pub fn capabilities(&self) -> HashMap<String, Vec<String>> {
        self.5.lock().unwrap().clone()
    }

    /// Query one capability during prompt dispatch without cloning the catalog.
    pub(crate) fn capability(&self, model: &str, name: &str) -> Option<bool> {
        self.5.lock().unwrap().get(model).map(|caps| caps.iter().any(|c| c == name))
    }

    /// Thinking levels learned from /api/show so far.
    pub fn think_levels(&self) -> HashMap<String, ThinkInfo> {
        self.4.lock().unwrap().clone()
    }

    /// Models Ollama reported as thinking-capable in the last catalog refresh.
    pub fn thinking(&self) -> std::collections::BTreeSet<String> {
        self.3.lock().unwrap().clone()
    }

    async fn allocation(&self, tag: &str) -> Option<Allocation> {
        let data: Value = self.request(reqwest::Method::GET, "ps").ok()?
            .timeout(Duration::from_secs(2)).send().await.ok()?
            .error_for_status().ok()?.json().await.ok()?;
        // Distinguish an idle server from a server without a working /ps.
        let Some(m) = data["models"].as_array()?.iter()
            .find(|m| m["name"] == tag || m["model"] == tag) else {
            return Some(Allocation::default());
        };
        Some(Allocation {
            quant: Quantization::read(m),
            context: capacity::positive(&m["context_length"]),
            size: capacity::positive(&m["size"]),
            vram: m["size_vram"].as_u64(),
        })
    }

    async fn planned_window(&self, tag: &str, remote: bool, reported: Option<u64>, configured: Option<u64>, sending: bool) -> Option<u64> {
        if remote { return crate::generation::effective_window(reported, configured); }
        let slot = self.allocation(tag).await;
        let mut loaded = slot.unwrap_or_default();
        if sending && configured.is_none() && slot.is_some() && loaded.context.is_none()
            && let Ok(request) = self.request(reqwest::Method::POST, "generate")
        {
            // The empty load request lets the *server* size the KV cache. Never
            // send a prompt, pre-load a cloud alias, or load on picker changes.
            if request.timeout(Duration::from_secs(90)).json(&json!({"model":tag,"stream":false}))
                .send().await.is_ok_and(|r| r.status().is_success()) {
                loaded = self.allocation(tag).await.unwrap_or_default();
            }
        }
        loaded.window(reported, configured.or_else(|| loaded.context.is_none().then_some(Self::DEFAULT_CONTEXT)))
    }

    #[cfg(test)]
    pub(crate) async fn context_window(&self, id: &str, configured: Option<u64>) -> Option<u64> {
        self.probe_window(id, configured, false).await
    }

    pub(crate) async fn probe_window(&self, id: &str, configured: Option<u64>, sending: bool) -> Option<u64> {
        if self.6.is_none() && (!sending || crate::providers::route(id).0 == "ollama-cloud") {
            let (scope, tag) = crate::providers::route(id);
            let reported = self.limits(id).await.context;
            return self.planned_window(tag, scope == "ollama-cloud", reported, configured, false).await;
        }
        // Named Ollama connections can serve local models and remote aliases together.
        let remote = tokio::time::timeout(Duration::from_secs(2), self.catalog()).await.ok()
            .and_then(Result::ok)
            .and_then(|models| models.into_iter().find(|(model, _, _)| model == id));
        match remote {
            Some((_, remote, quant)) => {
                let reported = self.limits_for(id, Some(quant)).await.context;
                self.planned_window(crate::providers::route(id).1, remote, reported, configured, sending).await
            }
            None => crate::generation::effective_window(self.limits(id).await.context, configured.or(Some(Self::DEFAULT_CONTEXT))),
        }
    }

    pub(crate) async fn limits(&self, id: &str) -> Limits {
        let variant = self.2.lock().unwrap().catalog.get(id).copied();
        self.limits_for(id, variant).await
    }

    async fn limits_for(&self, id: &str, variant: Option<Quantization>) -> Limits {
        let server = self.6.as_ref().map_or_else(endpoint, |b| b.base.clone());
        let cache_key = format!("{server}\n{id}");
        if let Some((_, limits, _)) = self
            .2
            .lock()
            .unwrap()
            .limits
            .get(&cache_key)
            // The picker may finish /show before /tags. An empty tag adds
            // no identity information, so it must not trigger a second probe.
            .filter(|(at, _, cached)| at.elapsed() < Duration::from_secs(300)
                && cached.unwrap_or_default() == variant.unwrap_or_default())
        {
            return *limits;
        }
        let tag = crate::providers::route(id).1;
        let result = async {
            self.request(reqwest::Method::POST, "show").ok()?
                .timeout(Duration::from_secs(2))
                .json(&json!({"model": tag}))
                .send()
                .await
                .ok()?
                .error_for_status()
                .ok()?
                .json::<Value>()
                .await
                .ok()
        }
        .await;
        let limits = result
            .as_ref()
            .map(|v| Limits::from_metadata(v, false))
            .unwrap_or_default();
        if let Some(size) = result.as_ref().and_then(parameter_size) {
            SIZES.lock().unwrap().insert(id.to_owned(), size);
            if self.6.is_none() {
                SIZES.lock().unwrap().insert(crate::providers::route(id).1.to_owned(), size);
            }
        }
        if let Some(info) = result.as_ref().and_then(think_info) {
            self.4.lock().unwrap().insert(id.to_owned(), info);
        }
        if let Some(caps) = result.as_ref().and_then(|v| v["capabilities"].as_array()) {
            self.5.lock().unwrap().insert(
                id.to_owned(),
                caps.iter()
                    .filter_map(|c| c.as_str().map(str::to_owned))
                    .collect(),
            );
        }
        if result.is_some() {
            self.2.lock().unwrap().limits.insert(cache_key, (Instant::now(), limits, variant));
        }
        limits
    }

    #[cfg(test)]
    pub async fn chat(&self, model: &str, messages: &[Message]) -> Result<String> {
        self.chat_filtered(model, messages, &Default::default()).await
    }

    pub(crate) async fn chat_filtered(&self, model: &str, messages: &[Message], privacy: &crate::privacy::Settings) -> Result<String> {
        let catalog = self.models().await?;
        let id = catalog
            .iter()
            .find(|m| m.as_str() == model || crate::providers::route(m).1 == model)
            .context("Model unavailable in Ollama")?;
        let mut draft = Continuation::default();
        loop {
            let mut request = messages.to_vec();
            request.extend(draft.messages(usize::MAX));
            let mut obs = crate::automation::Observation {
                retry_output: draft.retry_output,
                privacy: privacy.clone(),
                ..Default::default()
            };
            let request = privacy.messages(&request)?;
            let answer = privacy.reply(self.chat_metered(id, &request, 100, &mut obs).await)?;
            if obs.output_limited {
                draft.note_limit(obs.output_budget, obs.output);
            }
            if let Some(complete) = draft.accept(answer, obs.output_limited, obs.output)? {
                return privacy.reply(Ok(complete));
            }
        }
    }
    pub async fn chat_metered(
        &self,
        id: &str,
        messages: &[Message],
        threshold: u32,
        obs: &mut crate::automation::Observation,
    ) -> Result<String> {
        let (_, remote, variant) = self.catalog().await?.into_iter().find(|(model, _, _)| model == id)
            .with_context(|| format!("Model changed or is unavailable in this Ollama catalog: {id}"))?;
        let model = crate::providers::route(id).1;
        let limits = self.limits_for(id, Some(variant)).await;
        let server = self.6.as_ref().map_or_else(endpoint, |b| b.base.clone());
        let loaded = if remote { Allocation::default() } else { self.allocation(model).await.unwrap_or_default() };
        let listed = variant.fallback(limits.quant);
        obs.quant = loaded.quant.fallback(listed).with_name(model);
        let requested = obs.tuning.context.or(loaded.context);
        let local_context = if remote { None } else {
            requested.and_then(|n| crate::generation::effective_window(limits.context, Some(n)))
        };
        // A live allocation supersedes a stale packing estimate, in both directions.
        let cold = !remote && requested.is_none();
        let configured = if cold { Some(Self::DEFAULT_CONTEXT) } else { obs.tuning.context };
        obs.window = loaded.window(limits.context, configured).or(obs.window);
        let mut options = json!({});
        if let Some(n) = local_context {
            options["num_ctx"] = json!(n);
        }
        if let Some(t) = obs.tuning.temperature {
            options["temperature"] = json!(t);
        } else if crate::policy::small(id) && !plain_sampling() {
            // Small models call tools more reliably a little cooler than their defaults.
            options["temperature"] = json!(0.3);
        }
        if crate::policy::small(id) && !plain_sampling() {
            // And repeat themselves less with a light penalty (Liquid suggests about 1.05).
            options["repeat_penalty"] = json!(1.05);
        }
        let mut body = json!({
            "model": model, "messages": messages, "stream": true,
            "options": options
        });
        if obs.routing_follow_up && !remote {
            body["format"] = json!({"type":"object","properties":{"route":{"type":"string",
                "enum":["now","later","parallel"]}},"required":["route"],"additionalProperties":false});
        } else if obs.preparing_brief && !remote {
            body["format"] = json!({
                "type": "object", "properties": {"brief": {"type": "string"},
                    "workers": {"type": "array", "maxItems": 3, "items": {"type": "string"}}},
                "required": ["brief", "workers"], "additionalProperties": false
            });
            if obs.reviewing_step {
                body["format"]["properties"]["next_tool"] = json!({"type":"string"});
                body["format"]["required"] = json!(["brief", "workers", "next_tool"]);
            } else if obs.helper_references > 0 {
                body["format"]["properties"]["keep"] = json!({"type":"array","maxItems":obs.helper_references,
                    "items":{"type":"integer", "enum":(1..=obs.helper_references).collect::<Vec<_>>()}});
                body["format"]["required"] = json!(["brief", "keep", "workers"]);
            }
        }
        // Models with built-in tool calling get real tool definitions, so they call tools by
        // name instead of imitating the written format.
        let native_tools = self
            .capabilities()
            .get(id)
            .is_some_and(|c| c.iter().any(|s| s == "tools"));
        if native_tools && let Some(system) = messages.first().filter(|message| message.role == "system") {
            // Only the tools the instructions offer, so a small model's list stays short.
            let offered = system.offered_tools();
            if !offered.is_empty() {
                body["tools"] = json!(offered);
            }
        }
        let schema = body["tools"].as_array().map_or(0, |tools| crate::providers::schema_tokens(tools));
        let plan = limits.prepare(&self.8.lock().unwrap(), &server, id, obs, messages, schema)?;
        let allowance = plan.allowance()?;
        obs.output_budget = Some(allowance);
        let mut source = loaded.describe(remote, limits.context);
        if cold { source.push_str(" · cold start estimate"); }
        plan.describe(obs, &source);
        body["options"]["num_predict"] = json!(allowance);
        match obs.tuning.thinking {
            // A level the model itself reported, sent exactly as given.
            _ if obs.tuning.think_value.is_some() => {
                body["think"] = match obs.tuning.think_value.as_deref() {
                    Some("true") => json!(true),
                    Some("false") => json!(false),
                    other => json!(other),
                }
            }
            crate::state::Thinking::Default => {}
            crate::state::Thinking::Off => body["think"] = json!(false),
            // gpt-oss and Inkling take an effort level; other thinking models take true or false.
            level if ["gpt-oss", "inkling"].iter().any(|m| model.contains(m)) => {
                body["think"] = json!(level.effort())
            }
            _ => body["think"] = json!(true),
        }
        // Models whose tool calls Ollama failed to parse this session: their calls are read
        // from the text instead.
        static UNPARSED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
        if UNPARSED.lock().is_ok_and(|m| m.iter().any(|m| m == id)) {
            if let Some(b) = body.as_object_mut() {
                b.remove("tools");
            }
        }
        #[derive(Deserialize)]
        struct Reply {
            #[serde(default)]
            message: Option<Message>,
            #[serde(default)]
            error: Option<String>,
            #[serde(default)]
            done: bool,
            done_reason: Option<String>,
            prompt_eval_count: Option<u64>,
            eval_count: Option<u64>,
            eval_duration: Option<u64>,
        }
        let preview_start = self.1.as_ref().map_or(0, |p| p.borrow().text.len());
        let bytes = messages.iter().map(|m| m.content.len()).sum();
        let http = if Self::slow_prefill(remote, cold, bytes) { &self.9 } else { &self.0 };
        'attempt: loop {
            let mut response = self.request_with(http, reqwest::Method::POST, "chat")?
                .timeout(Duration::from_secs(3600))
                .json(&body)
                .send()
                .await?;
            let status = response.status();
            obs.http(&response, threshold);
            if !status.is_success() {
                if obs.rejected {
                    obs.read_limit_error(response).await;
                    bail!("Ollama returned {status}");
                }
                bail!(
                    "Ollama returned {status}: {}",
                    response.text().await?.chars().take(500).collect::<String>()
                );
            }
            let mut buffer = Vec::new();
            let mut answer = String::new();
            // Calls a model made in its own tool format: Ollama moves them out of the text.
            let mut native_calls: Vec<serde_json::Value> = vec![];
            let mut reasoning = false;
            let mut refused = false;
            loop {
                let chunk = response.chunk().await?;
                let eof = chunk.is_none();
                if let Some(chunk) = chunk {
                    buffer.extend_from_slice(&chunk);
                } else if !buffer.is_empty() {
                    buffer.push(b'\n');
                }
                ensure!(buffer.len() <= 512 * 1024, "Oversized Ollama stream record");
                while let Some(end) = buffer.iter().position(|&b| b == b'\n') {
                    let record: Vec<_> = buffer.drain(..=end).collect();
                    if record.iter().all(u8::is_ascii_whitespace) {
                        continue;
                    }
                    let reply: Reply = serde_json::from_slice(&record).with_context(|| {
                        format!(
                            "Invalid Ollama stream record: {}",
                            String::from_utf8_lossy(&record)
                                .chars()
                                .take(200)
                                .collect::<String>()
                        )
                    })?;
                    if let Some(error) = reply.error {
                        // Ollama couldn't parse the model's tool call (Qwen 3.5's XML form, say):
                        // ask again without Ollama's tool parsing and read the call from the text.
                        if body.get("tools").is_some() {
                            if let Ok(mut m) = UNPARSED.lock() {
                                m.push(id.to_owned());
                            }
                            if let Some(b) = body.as_object_mut() {
                                b.remove("tools");
                            }
                            if let Some(preview) = &self.1 {
                                preview.send_modify(|p| p.text.truncate(preview_start.min(p.text.len())));
                            }
                            continue 'attempt;
                        }
                        if !obs.privacy.replies { trace(&body, &answer, &native_calls, &format!("error: {error}")); }
                        bail!("Ollama stopped with an error: {error}");
                    }
                    let reply_message = reply
                        .message
                        .unwrap_or_else(|| Message::new("assistant", ""));
                    if let Ok(raw) = serde_json::from_slice::<serde_json::Value>(&record) {
                        let msg = &raw["message"];
                        reasoning |= ["thinking", "reasoning", "reasoning_content"].iter()
                            .any(|k| msg[*k].as_str().is_some_and(|s| !s.trim().is_empty()));
                        refused |= !msg["refusal"].is_null() || !raw["refusal"].is_null();
                        if let Some(calls) = msg["tool_calls"].as_array() {
                            native_calls.extend(calls.iter().cloned());
                        }
                    }
                    if !reply_message.content.is_empty() {
                        answer.push_str(&reply_message.content);
                        // A reply stuck repeating one line won't stop on its own: end it here
                        // and tell the model (see engine::LOOPED).
                        if reply_message.content.contains('\n')
                            && let Some(line) = crate::generation::looping(&answer)
                        {
                            if !obs.privacy.replies { trace(&body, &answer, &native_calls, &"stopped: repeating"); }
                            return Ok(format!("{}{line}", crate::generation::LOOPED));
                        }
                        ensure!(answer.len() <= crate::generation::MAX_REPLY_BYTES, "Model answer exceeds capacity");
                        if let Some(preview) = &self.1 {
                            preview.send_modify(|p| p.text.push_str(&reply_message.content));
                        }
                    }
                    if reply.done {
                        obs.input = reply.prompt_eval_count.unwrap_or(0);
                        obs.output = reply.eval_count.unwrap_or(0);
                        obs.rate = reply
                            .eval_duration
                            .filter(|n| *n > 0 && obs.output > 0)
                            .map(|n| obs.output as f64 * 1e9 / n as f64);
                        let mut stable = true;
                        if !remote && let Some(actual) = self.allocation(model).await {
                            if actual.context.is_some() {
                                obs.window = actual.window(limits.context, obs.tuning.context);
                            }
                            let observed = actual.quant.fallback(listed).with_name(model);
                            stable = observed == obs.quant;
                            if actual.context != loaded.context || !stable {
                                obs.quant = observed;
                                plan.describe(obs, &format!("{source} · after load {}", actual.describe(false, limits.context)));
                            }
                        }
                        obs.output_limited = reply.done_reason.as_deref() == Some("length");
                        // Do not assign a cutoff to either variant during a model swap.
                        if stable { self.8.lock().unwrap().record(&server, id, obs); }
                        // Only when the reply text doesn't already carry the call.
                        if crate::tools::extract(&answer).1.is_none()
                            && let Some(block) = crate::tools::from_native(&native_calls)
                        {
                            answer = format!("{}\n\n{block}", answer.trim_end());
                        }
                        if !obs.output_limited && answer.trim().is_empty() {
                            let reason = if refused { Some("refusal") } else { reply.done_reason.as_deref() };
                            return Err(crate::generation::EmptyReply::new(reason, reasoning,
                                reply.prompt_eval_count, reply.eval_count, obs.output_budget, status.as_u16()).into());
                        }
                        if !obs.privacy.replies { trace(&body, &answer, &native_calls, &obs.output); }
                        return Ok(answer);
                    }
                }
                if eof {
                    return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "Ollama stream ended before completion").into());
                }
            }
        }
    }
}
