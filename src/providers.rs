use crate::{generation::Limits, ollama::{Message, Ollama}};
use crate::generation::quant::Quantization;
use anyhow::{Context, Result, bail, ensure};
use reqwest::{Client, RequestBuilder, Url};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::Duration;
pub(crate) mod household;

// The desktop and background runner host one workspace per process. Existing
// clones of a connection must also observe a newly enabled workspace guard.
static DEVELOPMENT_ONLY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub(crate) fn set_development_only(value: bool) {
    DEVELOPMENT_ONLY.store(value, std::sync::atomic::Ordering::Release);
}
fn check_plan(protocol: Protocol) -> Result<()> {
    check_plan_for(protocol, DEVELOPMENT_ONLY.load(std::sync::atomic::Ordering::Acquire))
}
fn check_plan_for(protocol: Protocol, protected: bool) -> Result<()> {
    ensure!(protocol != Protocol::ChatGpt || !protected,
        "This development workspace blocks ChatGPT sign-in. Choose a local model or a separately billed API provider.");
    Ok(())
}

#[test]
fn household_guard_allows_separately_configured_apis() {
    assert!(check_plan_for(Protocol::ChatGpt, true).is_err());
    assert!(check_plan_for(Protocol::ChatGpt, false).is_ok());
    for p in [Protocol::Responses, Protocol::ChatCompletions, Protocol::Ollama, Protocol::Messages] {
        assert!(check_plan_for(p, true).is_ok());
    }
}

#[derive(Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub enum Protocol {
    #[default]
    ChatCompletions,
    Messages,
    Responses,
    ChatGpt,
    ClaudeConsole,
    Ollama,
    PolyStrata,
}

pub(crate) fn schema_tokens(tools: &[Value]) -> u64 {
    if tools.is_empty() { return 0; }
    let bytes = serde_json::to_vec(tools).expect("JSON values serialize").len() as u64;
    bytes.div_ceil(crate::generation::TEXT_BYTES_PER_TOKEN)
}

#[derive(Debug)]
pub(crate) struct PromptTooLong(String);

impl PromptTooLong {
    pub(crate) fn no_room() -> Self {
        Self("The prompt and its tools leave no usable reply space in the current token budget".into())
    }

    pub(crate) fn from_relay() -> Self {
        Self("The shared model rejected a prompt larger than its available context".into())
    }
}

impl std::fmt::Display for PromptTooLong {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PromptTooLong {}

async fn polystrata_rejection(mut response: reqwest::Response) -> anyhow::Error {
    let status = response.status();
    let mut body = Vec::new();
    while let Ok(Some(bytes)) = response.chunk().await {
        if body.len() + bytes.len() > 16 * 1024 { break; }
        body.extend_from_slice(&bytes);
    }
    let value = serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null);
    let error = &value["error"];
    let message = error["message"].as_str().unwrap_or(status.canonical_reason().unwrap_or("Request rejected"));
    let detail = format!("PolyStrata returned {status}: {}", message.chars().take(750).collect::<String>());
    let lower = message.to_ascii_lowercase();
    if error["code"] == "context_length_exceeded" || lower.contains("request exceeds the context window")
        || lower.contains("prompt is too long") {
        PromptTooLong(detail).into()
    } else { anyhow::anyhow!(detail) }
}

impl Protocol {
    pub(crate) fn tool_prompt_tokens(self, system: &Message) -> u64 {
        match self {
            Self::PolyStrata => schema_tokens(&system.offered_tools()),
            Self::Responses | Self::ChatGpt => schema_tokens(&response_tools(system)),
            _ => 0,
        }
    }

    pub fn oauth(self) -> bool {
        matches!(self, Self::ChatGpt | Self::ClaudeConsole)
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::ChatCompletions => "OpenAI-compatible",
            Self::Messages => "Claude API",
            Self::Responses => "OpenAI API",
            Self::ChatGpt => "OpenAI · Sign in with ChatGPT",
            Self::ClaudeConsole => "Claude · Console OAuth",
            Self::Ollama => "Ollama",
            Self::PolyStrata => "PolyStrata",
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Connection {
    pub name: String,
    pub base: String,
    pub protocol: Protocol,
    pub key: String,
}

impl Connection {
    pub(crate) fn uses_remote_http(&self) -> bool {
        match self.protocol {
            Protocol::ChatGpt | Protocol::ClaudeConsole => false,
            Protocol::Ollama => uses_remote_http(&ollama_address(&self.base)),
            _ => uses_remote_http(&self.base),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Provider {
    #[serde(skip)]
    pub catalog_warning: Option<String>,
    #[cfg(any(windows, target_os = "android"))]
    #[serde(default)]
    pub registration: Option<crate::oauth::Registration>,
    #[cfg(any(windows, target_os = "linux"))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude_login: Option<crate::claude_console::Login>,
    pub id: String,
    pub name: String,
    pub base: String,
    pub protocol: Protocol,
    pub models: Vec<String>,
    #[serde(default)]
    model_limits: BTreeMap<String, Limits>,
    credential: Option<String>,
    /// A synced API profile can require a key before one has been installed here.
    #[serde(default)]
    pub(crate) needs_auth: bool,
}

/// Known reasoning model families, for providers whose catalogs don't say.
pub fn reasoning_name(id: &str) -> bool {
    let tag = route(id).1.to_ascii_lowercase();
    let base = tag.rsplit('/').next().unwrap_or(&tag);
    [
        "inkling",
        "gpt-oss",
        "deepseek-r1",
        "deepseek-reasoner",
        "qwen3",
        "qwq",
        "magistral",
        "gpt-5",
        "claude-3-7",
        "claude-sonnet-4",
        "claude-opus-4",
        "claude-sonnet-5",
        "claude-opus-5",
        "claude-haiku-4",
        "claude-haiku-5",
        "grok-3-mini",
        "grok-4",
        "gemini-2.5",
        "gemini-3",
        "exaone-deep",
        "phi4-reasoning",
        "-thinking",
        "kimi-k2",
        "glm-4.5",
        "glm-4.6",
        "cogito",
        "smallthinker",
        "openthinker",
        "r1-distill",
    ]
    .iter()
    .any(|k| base.contains(k))
        || gpt_major(base).is_some_and(|major| major >= 6)
        || ["o1", "o3", "o4"]
            .iter()
            .any(|k| base == *k || base.starts_with(&format!("{k}-")))
}

fn base_name(id: &str) -> String {
    let tag = route(id).1.to_ascii_lowercase();
    tag.rsplit('/').next().unwrap_or(&tag).to_owned()
}

fn gpt_major(tag: &str) -> Option<u32> {
    tag.strip_prefix("gpt-")?.split(['.', '-']).next()?.parse().ok()
}

pub(crate) fn openai_efforts(protocol: Protocol, model: &str) -> Option<crate::ollama::ThinkInfo> {
    if !matches!(protocol, Protocol::ChatGpt | Protocol::Responses) {
        return None;
    }
    let tag = base_name(model);
    let major = gpt_major(&tag)?;
    if major < 6 {
        return None;
    }
    let matches_family = |family: &str| {
        tag == family || tag.strip_prefix(family).is_some_and(|rest| rest.starts_with('-'))
    };
    let off = ["gpt-6-sol", "gpt-6-luna", "gpt-6.1-terra"].into_iter().any(matches_family);
    let mut values = Vec::new();
    if off { values.push("none".into()); }
    values.extend(["low", "medium", "high"].map(String::from));
    if off || ["gpt-6-astra", "gpt-6.1-sol", "gpt-6.2-astra", "gpt-6.2-sol"]
        .into_iter().any(matches_family) {
        values.extend(["xhigh", "max"].map(String::from));
    }
    Some(crate::ollama::ThinkInfo { values, default: None })
}

/// Known image-capable model families, for providers whose catalogs don't say.
pub fn vision_name(id: &str) -> bool {
    let base = base_name(id);
    [
        "llava",
        "vision",
        "-vl",
        "vl:",
        "minicpm-v",
        "moondream",
        "gemma3:",
        "gemma3-",
        "gemma-3",
        "llama4",
        "pixtral",
        "gpt-4o",
        "gpt-4.1",
        "gpt-5",
        "claude-3",
        "claude-sonnet",
        "claude-opus",
        "claude-haiku",
        "gemini",
        "grok-4",
        "mistral-small3",
        "qwen2.5vl",
        "qwen3-vl",
        "granite3.2-vision",
    ]
    .iter()
    .any(|k| base.contains(k))
        && !base.contains("gemma3:1b")
        && !base.contains("gemma3:270m")
}

/// Known audio-capable model families, for providers whose catalogs don't say.
pub fn audio_name(id: &str) -> bool {
    let base = base_name(id);
    ["audio", "whisper", "voxtral", "gemma3n", "omni", "realtime"]
        .iter()
        .any(|k| base.contains(k))
}

pub fn route(model: &str) -> (&str, &str) {
    model
        .strip_prefix('@')
        .and_then(|s| s.split_once('/'))
        .unwrap_or(("ollama", model))
}

fn reported_cache_read(event:&Value)->Option<u64> {
    ["/response/usage/input_tokens_details/cached_tokens",
     "/usage/prompt_tokens_details/cached_tokens",
     "/message/usage/cache_read_input_tokens",
     "/usage/cache_read_input_tokens"].iter()
        .find_map(|path|event.pointer(path).and_then(Value::as_u64))
}

#[test]
fn cache_read_is_reported_only_and_never_inferred_from_totals() {
    for event in [
        json!({"response":{"usage":{"input_tokens_details":{"cached_tokens":24}}}}),
        json!({"usage":{"prompt_tokens_details":{"cached_tokens":24}}}),
        json!({"message":{"usage":{"cache_read_input_tokens":24}}})
    ] {assert_eq!(reported_cache_read(&event), Some(24));}
    assert_eq!(reported_cache_read(&json!({"usage":{"prompt_tokens":24}})),None);
    assert_eq!(reported_cache_read(&json!({"usage":{"cache_read_input_tokens":0}})),Some(0));
}

pub(crate) const PLAIN_HTTP_WARNING: &str =
    "Unencrypted HTTP. Prompts, replies, and any API key travel in plain text.";

pub(crate) fn polystrata_chat_model(entry: &Value) -> bool {
    entry.pointer("/architecture/output_modalities").and_then(Value::as_array)
        .is_none_or(|outputs| outputs.iter().any(|mode| mode == "text"))
}

pub(crate) fn uses_remote_http(input: &str) -> bool {
    Url::parse(input.trim()).is_ok_and(|url| {
        url.scheme() == "http"
            && url.host_str().is_some_and(|host| {
                let host = host.trim_matches(['[', ']']);
                host.trim_end_matches('.') != "localhost"
                    && !host
                        .parse::<std::net::IpAddr>()
                        .is_ok_and(|ip| ip.to_canonical().is_loopback())
            })
    })
}

fn ollama_address(input: &str) -> String {
    let input = input.trim();
    if input.is_empty() {
        crate::ollama::default_endpoint()
    } else if input.contains("://") {
        input.to_owned()
    } else {
        format!("http://{input}")
    }
}

impl Provider {
    pub(crate) fn new_id() -> Result<String> {
        Ok(format!("p-{}", crate::sync::core::hex(&crate::vault::random::<16>()?)))
    }

    pub(crate) fn same_connection(&self, other: &Self) -> bool {
        self.base == other.base && self.protocol == other.protocol && self.name == other.name
    }

    pub(crate) fn merge_catalog(&mut self, other: Self) {
        if !other.models.is_empty() {
            self.models = other.models;
            self.model_limits = other.model_limits;
        }
    }

    pub(crate) fn has_saved_key(&self) -> bool {
        self.credential.is_some()
    }

    pub(crate) fn keepass(&self) -> Option<&str> {
        self.credential.as_deref().filter(|target| target.starts_with(crate::keepass::PREFIX))
    }

    pub fn catalog_window(&self, tag: &str) -> Option<u64> {
        self.model_limits.get(tag).and_then(|m| m.context)
    }

    pub(crate) fn catalog_quant(&self, tag: &str) -> Quantization {
        self.model_limits.get(tag).map(|m|m.quant).unwrap_or_default().with_name(tag)
    }

    pub(crate) fn input_limit(&self, tag: &str) -> Option<u64> {
        self.model_limits.get(tag).and_then(|m| m.input)
    }

    pub async fn connect(
        form: Connection,
        id: String,
        vault: String,
        client: &Client,
    ) -> Result<Self> {
        check_plan(form.protocol)?;
        ensure!(
            !form.name.trim().is_empty() && form.name.chars().count() <= 64
                && !form.name.chars().any(char::is_control),
            "Choose a provider name (up to 64 characters)"
        );
        let mut provider = Self {
            catalog_warning: None,
            #[cfg(any(windows, target_os = "android"))]
            registration: None,
            #[cfg(any(windows, target_os = "linux"))]
            claude_login: None,
            id,
            name: form.name.trim().into(),
            base: match form.protocol {
                Protocol::ClaudeConsole => "https://api.anthropic.com/v1".into(),
                Protocol::Ollama => crate::local_servers::address(&ollama_address(&form.base))?,
                _ => crate::local_servers::address(&form.base)?,
            },
            protocol: form.protocol,
            models: vec![],
            model_limits: Default::default(),
            credential: None,
            needs_auth: form.protocol.oauth() || !form.key.is_empty(),
        };
        if form.key.starts_with(crate::keepass::PREFIX) {
            let (reference, key) = crate::keepass::redeem(&form.key, &provider.base, provider.protocol)?;
            provider.credential = Some(reference);
            if let Err(error) = provider.refresh_catalog(client, &key).await {
                provider.forget_key()?;
                return Err(error);
            }
            return Ok(provider);
        }
        if form.protocol == Protocol::ChatGpt {
            #[cfg(any(windows, target_os = "android"))]
            {
                ensure!(
                    provider.base == crate::oauth::API && form.key.is_empty(),
                    "ChatGPT sign-in requires the official OpenAI endpoint"
                );
                let (reg, access) = crate::oauth::sign_in(client, vault, None).await?;
                provider.registration = Some(reg);
                provider.refresh_authorized(client, &access).await;
                return Ok(provider);
            }
            #[cfg(not(any(windows, target_os = "android")))]
            bail!("ChatGPT sign-in is available in Spindle on Windows and Android");
        }
        if form.protocol == Protocol::ClaudeConsole {
            #[cfg(any(windows, target_os = "linux"))]
            {
                ensure!(form.key.is_empty(), "Claude Console uses a browser sign-in");
                let login = crate::claude_console::Login::new(&form.base, vault)?;
                login.sign_in().await?;
                let access = login.access().await?;
                provider.claude_login = Some(login);
                provider.refresh_authorized(client, &access).await;
                return Ok(provider);
            }
            #[cfg(not(any(windows, target_os = "linux")))]
            bail!("Claude Console sign-in requires the Anthropic CLI on a computer");
        }
        if form.protocol == Protocol::Ollama {
            ensure!(form.key.len() <= 4096 && form.key.bytes().all(|b| b.is_ascii_graphic()), "Invalid Ollama API key");
        }
        provider.refresh_catalog(client, &form.key).await?;
        if !form.key.is_empty() {
            if matches!(form.protocol, Protocol::Ollama | Protocol::PolyStrata) {
                crate::ollama::save_credential(&vault, &form.key)?;
                provider.credential = Some(vault);
                return Ok(provider);
            }
            #[cfg(windows)]
            {
                keyring::Entry::new("Spindle", &vault)?
                    .set_password(&form.key)
                    .context("Saving the API key in Windows Credential Manager")?;
                provider.credential = Some(vault);
            }
            #[cfg(target_os = "android")]
            {
                crate::oauth::store_android_key(&vault, &form.key)?;
                provider.credential = Some(vault);
            }
            #[cfg(not(any(windows, target_os = "android")))]
            bail!("Saved provider keys are available on Windows and Android");
        }
        Ok(provider)
    }

    pub fn key(&self) -> Result<String> {
        ensure!(self.keepass().is_none(), "KeePass credentials require a local provider request");
        if matches!(self.protocol, Protocol::Ollama | Protocol::PolyStrata) && let Some(target) = &self.credential {
            return crate::ollama::load_key(target)?.context("Save the API key for this connection");
        }
        if let Some(_target) = &self.credential {
            #[cfg(windows)]
            return keyring::Entry::new("Spindle", _target)?
                .get_password()
                .context("Read provider key in Windows Credential Manager");
            #[cfg(target_os = "android")]
            return crate::oauth::android_key(_target);
            #[cfg(not(any(windows, target_os = "android")))]
            bail!("Windows credential unavailable");
        }
        Ok(String::new())
    }
    pub async fn access(&self, client: &Client) -> Result<String> {
        check_plan(self.protocol)?;
        if let Some(reference) = self.keepass() {
            return crate::keepass::access(reference, &self.base, self.protocol);
        }
        if self.protocol == Protocol::ChatGpt {
            #[cfg(any(windows, target_os = "android"))]
            if let Some(r) = &self.registration {
                ensure!(self.base == crate::oauth::API, "Invalid ChatGPT connection endpoint");
                return crate::oauth::access(client, r).await;
            }
            bail!("Sign in to this ChatGPT connection in Settings › Providers");
        }
        if self.protocol == Protocol::ClaudeConsole {
            #[cfg(any(windows, target_os = "linux"))]
            if let Some(login) = &self.claude_login {
                ensure!(self.base == crate::claude_console::API, "Invalid Claude Console connection endpoint");
                return login.access().await;
            }
            bail!("Connect to Claude Console on a computer with the official Anthropic CLI");
        }
        let _ = client;
        self.key()
    }

    /// Store an API key that arrived by sync, the way keys typed here are stored.
    pub fn store_key(&mut self, key: &str) -> Result<()> {
        ensure!(self.keepass().is_none(), "KeePass credentials are local to this device");
        ensure!(!self.protocol.oauth(), "This provider uses browser sign-in");
        if matches!(self.protocol, Protocol::Ollama | Protocol::PolyStrata) {
            let target = self.credential.clone().unwrap_or_else(|| format!("provider-{}", self.id));
            crate::ollama::save_credential(&target, key)?;
            self.credential = Some(target);
            self.needs_auth = true;
            return Ok(());
        }
        #[cfg(windows)]
        {
            let target = self
                .credential
                .clone()
                .unwrap_or_else(|| format!("Spindle provider {}", self.id));
            keyring::Entry::new("Spindle", &target)?
                .set_password(key)
                .context("Saving the API key in Windows Credential Manager")?;
            self.credential = Some(target);
            self.needs_auth = true;
            Ok(())
        }
        #[cfg(target_os = "android")]
        {
            let target = self.credential.clone().unwrap_or_else(|| format!("Spindle provider {}", self.id));
            crate::oauth::store_android_key(&target, key)?;
            self.credential = Some(target);
            self.needs_auth = true;
            Ok(())
        }
        #[cfg(not(any(windows, target_os = "android")))]
        {
            let _ = key;
            bail!("Storing API keys needs Windows Credential Manager")
        }
    }

    pub fn forget_key(&self) -> Result<()> {
        if let Some(reference) = self.keepass() {
            crate::keepass::Binding::parse(reference)?.lock();
            return Ok(());
        }
        if matches!(self.protocol, Protocol::Ollama | Protocol::PolyStrata) && let Some(target) = &self.credential {
            return crate::ollama::save_credential(target, "");
        }
        #[cfg(windows)]
        if let Some(target) = &self.credential {
            match keyring::Entry::new("Spindle", target)?.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => (),
                Err(e) => return Err(e.into()),
            }
        }
        #[cfg(target_os = "android")]
        if let Some(target) = &self.credential {
            match std::fs::remove_file(crate::oauth::android_key_path(target)?) {
                Ok(()) => (),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => (),
                Err(err) => return Err(err.into()),
            }
        }
        Ok(())
    }

    fn authorize(&self, req: RequestBuilder, key: &str) -> RequestBuilder {
        match self.protocol {
            Protocol::ChatCompletions | Protocol::PolyStrata | Protocol::Responses | Protocol::ChatGpt
                if !key.is_empty() =>
            {
                req.bearer_auth(key)
            }
            Protocol::Messages => {
                let req = req.header("anthropic-version", "2023-06-01");
                if key.is_empty() {
                    req
                } else {
                    req.header("x-api-key", key)
                }
            }
            Protocol::ClaudeConsole => req.header("anthropic-version", "2026-10-21").bearer_auth(key),
            _ => req,
        }
    }

    /// Dollars per input and output token from the provider's catalog.
    pub fn price(&self, tag: &str) -> Option<(f64, f64)> {
        self.model_limits.get(tag).and_then(|l| l.price)
    }

    /// Billed per use: a hosted API rather than a plan sign-in or a local server.
    pub fn metered(&self) -> bool {
        if matches!(self.protocol, Protocol::Ollama | Protocol::PolyStrata) { return false; }
        let local = Url::parse(&self.base)
            .ok()
            .is_some_and(|u| matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "[::1]")));
        self.protocol != Protocol::ChatGpt && !local
    }

    /// Credits left, for providers that report them (OpenRouter with a management key).
    pub async fn credits(&self, client: &Client) -> Option<f64> {
        if !self.base.contains("openrouter.ai") {
            return None;
        }
        let key = self.access(client).await.ok()?;
        let v: Value = self
            .authorize(client.get(format!("{}/credits", self.base)), &key)
            .timeout(Duration::from_secs(10))
            .send()
            .await
            .ok()?
            .error_for_status()
            .ok()?
            .json()
            .await
            .ok()?;
        Some(v["data"]["total_credits"].as_f64()? - v["data"]["total_usage"].as_f64()?)
    }

    /// The provider's catalog says this model accepts images.
    pub fn sees(&self, tag: &str) -> bool {
        self.model_limits.get(tag).is_some_and(|l| l.vision)
    }

    /// The provider's catalog says this model accepts audio.
    pub fn hears(&self, tag: &str) -> bool {
        self.model_limits.get(tag).is_some_and(|l| l.audio)
    }

    /// The provider's catalog says this model reasons.
    pub fn reasons(&self, tag: &str) -> bool {
        self.model_limits.get(tag).is_some_and(|l| l.reasoning)
    }

    pub async fn refresh_catalog(&mut self, client: &Client, key: &str) -> Result<()> {
        self.model_limits = self.catalog(client, key).await?;
        self.models = self.model_limits.keys().cloned().collect();
        Ok(())
    }

    pub async fn refresh_authorized(&mut self, client: &Client, key: &str) {
        if let Err(err) = self.refresh_catalog(client, key).await {
            self.catalog_warning = Some(format!("Account authorized. Refresh the catalog to retry: {err:#}"));
        }
    }

    pub async fn sign_in_again(mut self, client: &Client, vault: String) -> Result<Self> {
        check_plan(self.protocol)?;
        #[cfg(any(windows, target_os = "android"))]
        if self.protocol == Protocol::ChatGpt {
            ensure!(self.base == crate::oauth::API, "Invalid ChatGPT connection endpoint");
            let old = self.registration.as_ref();
            let vault = old.map(|r| r.vault.clone()).unwrap_or(vault);
            let (registration, key) = crate::oauth::sign_in(client, vault, old).await?;
            self.registration = Some(registration);
            self.refresh_authorized(client, &key).await;
            return Ok(self);
        }
        #[cfg(any(windows, target_os = "linux"))]
        if let Some(login) = &self.claude_login {
            ensure!(self.protocol == Protocol::ClaudeConsole && self.base == crate::claude_console::API, "Invalid Claude Console connection endpoint");
            login.sign_in().await?;
            let key = login.access().await?;
            self.refresh_authorized(client, &key).await;
            return Ok(self);
        }
        let _ = (client, vault);
        bail!("Choose a sign-in method available on this device in Settings › Providers")
    }

    pub async fn sign_out(&self, client: &Client) -> Result<()> {
        #[cfg(any(windows, target_os = "android"))]
        if self.protocol == Protocol::ChatGpt && let Some(registration) = &self.registration {
            crate::oauth::revoke(client, registration).await?;
        }
        #[cfg(any(windows, target_os = "linux"))]
        if self.protocol == Protocol::ClaudeConsole && let Some(login) = &self.claude_login {
            login.sign_out().await?;
        }
        let _ = client;
        Ok(())
    }

    async fn catalog(&self, client: &Client, key: &str) -> Result<BTreeMap<String, Limits>> {
        if self.protocol == Protocol::Ollama {
            let base = crate::local_servers::address(&self.base)?;
            let api = Ollama::with_client(client.clone()).scoped(&self.id, &base, key.into());
            let models = api.models().await?;
            let reported = api.capabilities();
            let quants = api.model_quants();
            return Ok(models.into_iter().map(|id| {
                let supports = |name| reported.get(&id).is_some_and(|values| values.iter().any(|cap| cap == name));
                let limits = Limits {
                    quant: quants.get(&id).copied().unwrap_or_default(),
                    vision: supports("vision"), audio: supports("audio"), reasoning: supports("thinking"),
                    ..Default::default()
                };
                (route(&id).1.into(), limits)
            }).collect());
        }
        let req = self.authorize(client.get(format!("{}/models", self.base)), key);
        let response = req
            .timeout(Duration::from_secs(12))
            .send()
            .await?;
        self.observe_plan(&response);
        let data: Value = response.error_for_status()?.json().await?;
        let plan = self.protocol == Protocol::ChatGpt;
        let entries = data[if plan { "models" } else { "data" }]
            .as_array()
            .context("Expected a provider model list")?;
        let names: BTreeMap<_, _> = entries
            .iter()
            .filter(|v| !plan || v["visibility"] == "list")
            .filter(|v| self.protocol != Protocol::PolyStrata || polystrata_chat_model(v))
            .filter_map(|v| {
                let id = v[if plan { "slug" } else { "id" }].as_str()?;
                if id.is_empty() || id.len() >= 256 || id.contains(char::is_whitespace) {
                    return None;
                }
                Some((
                    id.to_owned(),
                    Limits::from_metadata(v, matches!(self.protocol, Protocol::Messages | Protocol::ClaudeConsole)),
                ))
            })
            .collect();
        ensure!(!names.is_empty(), "Provider returned no models");
        Ok(names)
    }

    pub async fn chat(
        &self,
        api: &Ollama,
        model: &str,
        messages: &[Message],
        threshold: u32,
        obs: &mut crate::automation::Observation,
    ) -> Result<String> {
        let result = self.chat_inner(api, model, messages, threshold, obs).await;
        if result.is_ok() && self.protocol != Protocol::Ollama {
            api.8.lock().unwrap().record(&self.base, &format!("@{}/{model}", self.id), obs);
        }
        result
    }

    async fn chat_inner(
        &self,
        api: &Ollama,
        model: &str,
        messages: &[Message],
        threshold: u32,
        obs: &mut crate::automation::Observation,
    ) -> Result<String> {
        ensure!(
            self.models.iter().any(|s| s == model),
            "Model is missing from the provider catalog"
        );
        let client = &api.0;
        let preview = api.1.as_ref();
        let key = self.access(client).await?;
        if self.protocol == Protocol::Ollama {
            let base = crate::local_servers::address(&self.base)?;
            return api.scoped(&self.id, &base, key)
                .chat_metered(&format!("@{}/{model}", self.id), messages, threshold, obs).await;
        }
        let local = self.protocol == Protocol::PolyStrata || matches!(
            Url::parse(&self.base)?.host_str(),
            Some("127.0.0.1" | "localhost" | "[::1]")
        );
        let chat_completions = matches!(self.protocol, Protocol::ChatCompletions | Protocol::PolyStrata);
        let limits = if local && chat_completions {
            *self
                .catalog(client, &key)
                .await.with_context(|| format!("Could not read the model catalog from {} at {}. Check that the local model server is running", self.name, self.base))?
                .get(model)
                .context("Local server changed its loaded model. Refresh its catalog.")?
        } else if matches!(self.protocol, Protocol::Messages | Protocol::ClaudeConsole) && !self.model_limits.contains_key(model) {
            // Profiles saved by older versions have model IDs without capability metadata.
            self.catalog(client, &key)
                .await
                .ok()
                .and_then(|models| models.get(model).copied())
                .unwrap_or_default()
        } else {
            self.model_limits.get(model).copied().unwrap_or_default()
        };
        // The queue normally probes before packing history. Direct callers
        // (including shared inference) need the same runtime constraint.
        let route_id = format!("@{}/{model}",self.id);
        let runtime = if self.protocol == Protocol::ChatCompletions && local_host(Url::parse(&self.base)?.host_str().unwrap_or("")) {
            let cached = api.8.lock().unwrap().runtime_quant(&self.base,&route_id);
            let window = if obs.window.is_none() || cached.is_none() {
                context_window(api, &route_id, Some(self)).await.or(obs.window)
            } else { obs.window };
            let live = api.8.lock().unwrap().runtime_quant(&self.base,&route_id).unwrap_or_default();
            obs.quant = live.fallback(limits.quant).with_name(model);
            window
        } else {
            obs.quant = limits.quant.with_name(model);
            obs.window
        };
        let available = crate::generation::effective_window(limits.context, runtime);
        obs.window = crate::generation::effective_window(available, obs.tuning.context);
        let native_tools = if self.protocol == Protocol::PolyStrata {
            messages.first().filter(|m| m.role == "system").map(Message::offered_tools).unwrap_or_default()
        } else { Vec::new() };
        ensure!(self.protocol != Protocol::ChatGpt || obs.max_output_tokens.is_none(), "This sign-in provider does not support a caller-specified output limit");
        let (path, mut body) = match self.protocol {
            Protocol::Responses | Protocol::ChatGpt => (
                "responses",
                json!({"model":model,"instructions":messages.iter().filter(|m|m.role=="system").map(|m|m.content.as_str()).collect::<Vec<_>>().join("\n"),"input":wire_messages(self.protocol,messages.iter().filter(|m|m.role!="system")),"stream":true,"store":false}),
            ),
            Protocol::ChatCompletions | Protocol::PolyStrata => (
                "chat/completions",
                json!({"model":model,"messages":wire_messages(self.protocol,messages.iter()),"stream":true,"stream_options":{"include_usage":true}}),
            ),
            Protocol::Messages | Protocol::ClaudeConsole => (
                "messages",
                json!({"model":model,"system":messages.iter().filter(|m|m.role=="system").map(|m|m.content.as_str()).collect::<Vec<_>>().join("\n"),"messages":wire_messages(self.protocol,messages.iter().filter(|m|m.role!="system")),"stream":true}),
            ),
            Protocol::Ollama => unreachable!("native Ollama requests are sent above"),
        };
        if !native_tools.is_empty() {
            body["tools"] = Value::Array(native_tools);
            body["parallel_tool_calls"] = json!(false);
        }
        let inkling = (local || self.name.eq_ignore_ascii_case("Maya")) && self.protocol == Protocol::ChatCompletions
            && model.to_ascii_lowercase().contains("inkling");
        if inkling && obs.tuning.thinking == crate::state::Thinking::Off {
            body["chat_template_kwargs"] = json!({"reasoning_effort":"none"});
        }
        // Maya's Inkling template expects the browser call in its native tool channel.
        let browser_tool = inkling
            && messages.first().is_some_and(|m| {
                m.role == "system" && m.tool_focus.as_deref().is_none_or(|tool| tool == "browser_tab")
                    && m.content.contains(crate::engine::BROWSER_TOOL_EXAMPLE)
            });
        if browser_tool
            && let Some(definition) = crate::tools::definitions().as_array()
                .and_then(|tools| tools.iter().find(|t| t["function"]["name"] == "browser_tab"))
        {
            body["tools"] = json!([definition]);
        }
        if matches!(self.protocol, Protocol::Responses | Protocol::ChatGpt)
            && let Some(system) = messages.first().filter(|m| m.role == "system")
        {
            let offered = response_tools(system);
            if !offered.is_empty() {
                body["tools"] = json!(offered);
                body["parallel_tool_calls"] = json!(false);
            }
        }
        let schema = body["tools"].as_array().map_or(0, |tools| schema_tokens(tools));
        let plan = limits.prepare(&api.8.lock().unwrap(), &self.base,
            &format!("@{}/{model}",self.id),obs,messages,schema)?;
        let allowance = plan.allowance()?;
        obs.output_budget = None;
        if matches!(self.protocol, Protocol::Messages | Protocol::ClaudeConsole) {
            body["max_tokens"] = json!(allowance);
            obs.output_budget = Some(allowance);
        }
        if self.protocol == Protocol::Responses && (limits.output.is_some() || obs.max_output_tokens.is_some()) {
            obs.output_budget = Some(allowance);
            body["max_output_tokens"] = json!(allowance);
        }
        if chat_completions && (local || limits.output.is_some() || obs.max_output_tokens.is_some()) {
            obs.output_budget = Some(allowance);
            if local {
                body["max_tokens"] = json!(allowance);
            } else {
                body["max_completion_tokens"] = json!(allowance);
            }
        }
        apply_tuning(self.protocol, &obs.tuning, &mut body, allowance);
        if let Some(cap) = obs.max_output_tokens && body["max_tokens"].as_u64().is_some_and(|n|n>cap) {
            anyhow::bail!("The requested output limit is too low for this model's thinking setting");
        }
        let mut source = if let Some(n) = limits.context {
            format!("provider context {n}")
        } else { "provider context unreported".to_owned() };
        if let Some(n) = limits.input { source.push_str(&format!(" · input maximum {n}")); }
        plan.describe(obs, &source);
        let mut tool_name = String::new();
        let mut tool_arguments = String::new();
        let mut reasoning = false;
        let mut finish_reason = String::new();
        let mut refused = false;
        let mut reported_input = None;
        let mut reported_output = None;
        let mut request = self
            .authorize(client.post(format!("{}/{path}", self.base)), &key)
            .json(&body);
        if local {
            request = request.timeout(Duration::from_secs(3600));
        }
        let _permit = self.plan_gate().await;
        self.before_generation(client, &key).await?;
        let mut response = request.send().await?;
        self.observe_plan(&response);
        if matches!(self.protocol, Protocol::Responses | Protocol::ChatGpt)
            && body.get("tools").is_some() && matches!(response.status().as_u16(), 400 | 422)
        {
            // Some Responses-compatible servers only support the text protocol.
            body.as_object_mut().unwrap().remove("tools");
            body.as_object_mut().unwrap().remove("parallel_tool_calls");
            self.before_generation(client, &key).await?;
            obs.protocol_retries+=1;
            response = self.authorize(client.post(format!("{}/{path}", self.base)), &key)
                .json(&body).send().await?;
            self.observe_plan(&response);
        }
        obs.http(&response, threshold);
        if self.protocol == Protocol::PolyStrata && matches!(response.status().as_u16(), 400 | 422) {
            return Err(polystrata_rejection(response).await);
        }
        if let Err(error) = response.error_for_status_ref() {
            obs.read_limit_error(response).await;
            return Err(error.into());
        }
        let mut buffer = Vec::new();
        let mut answer = String::new();
        while let Some(chunk) = response.chunk().await? {
            buffer.extend_from_slice(&chunk);
            ensure!(
                buffer.len() < 1024 * 1024,
                "Provider stream record exceeds limit"
            );
            while let Some(i) = buffer.iter().position(|b| *b == b'\n') {
                let line: Vec<_> = buffer.drain(..=i).collect();
                let Some(data) = std::str::from_utf8(&line)?.trim().strip_prefix("data:") else {
                    continue;
                };
                let data = data.trim();
                if data == "[DONE]" && chat_completions {
                    if browser_tool && !obs.output_limited && tool_name == "browser_tab"
                        && let Ok(action) = serde_json::from_str::<crate::browser_link::Action>(&tool_arguments)
                        && crate::tools::extract(&answer).1.is_none()
                    {
                        let call = crate::tools::taught(&crate::tools::Call::BrowserTab(action));
                        answer = format!("{}\n\n```spindle-tool\n{call}\n```", answer.trim());
                    } else if !tool_name.is_empty() && !obs.output_limited
                        && crate::tools::extract(&answer).1.is_none()
                        && messages.first().is_some_and(|m| m.role == "system"
                            && m.content.contains(&format!("\"name\":\"{tool_name}\"")))
                        && let Ok(args) = serde_json::from_str::<Value>(if tool_arguments.trim().is_empty() { "{}" } else { &tool_arguments })
                    {
                        let call = json!({"name": tool_name, "args": args});
                        answer = format!("{}\n\n```spindle-tool\n{call}\n```", answer.trim());
                    }
                    if answer.trim().is_empty() {
                        if inkling && !refused && messages.iter().all(|m| m.images.is_empty())
                            && matches!(finish_reason.as_str(), "stop" | "length" | "")
                            && !obs.rejected && obs.limit.is_none() {
                            return self.inkling_final(client, &key, &body, allowance, obs, preview).await;
                        }
                        // A length stop is recoverable even when all generated tokens
                        // went to reasoning. The chat owns bounded continuation.
                        if !obs.output_limited {
                            let finish = if refused { "refusal" } else if !tool_name.is_empty() || !tool_arguments.is_empty() {
                                "tool_calls"
                            } else { &finish_reason };
                            return Err(crate::generation::EmptyReply::new(Some(finish), reasoning, reported_input,
                                reported_output, obs.output_budget, response.status().as_u16()).into());
                        }
                        answer.clear();
                    }
                    return complete(answer, obs.output_limited);
                }
                let event: Value =
                    serde_json::from_str(data).context("Invalid provider stream event")?;
                if (event.get("error").is_some() || matches!(event["type"].as_str(), Some("response.failed" | "response.incomplete" | "error")))
                    && obs.limit_error(&event, crate::automation::now())
                {
                    bail!("Provider usage limit reached");
                }
                if let Some(rate) = event
                    .pointer("/timings/predicted_per_second")
                    .and_then(Value::as_f64)
                    .filter(|n| *n > 0.)
                {
                    obs.rate = Some(rate);
                }
                let anthropic=matches!(self.protocol, Protocol::Messages|Protocol::ClaudeConsole);
                for v in [event.pointer("/message/usage"),event.get("usage"),event.pointer("/response/usage")].into_iter().flatten(){
                    crate::reporting::counts(obs,v,anthropic);
                }
                if let Some(cached) = reported_cache_read(&event) {
                    obs.cached_input=Some(cached);
                }
                if let Some(n) = event
                    .pointer("/message/usage/input_tokens")
                    .or_else(|| event.pointer("/usage/prompt_tokens"))
                    .and_then(Value::as_u64)
                {
                    if !anthropic {obs.input=n;}
                    reported_input = Some(obs.input);
                }
                if let Some(n) = event
                    .pointer("/usage/output_tokens")
                    .or_else(|| event.pointer("/usage/completion_tokens"))
                    .and_then(Value::as_u64)
                {
                    obs.output = n;
                    reported_output = Some(n);
                }
                ensure!(
                    event.get("error").is_none(),
                    "Provider reported an inference error"
                );
                refused |= !event.pointer("/choices/0/delta/refusal").unwrap_or(&Value::Null).is_null()
                    || matches!(event["type"].as_str(), Some("response.refusal.delta" | "response.refusal.done"));
                let delta = match self.protocol {
                    Protocol::Responses | Protocol::ChatGpt => match event["type"].as_str() {
                        Some("response.completed" | "response.incomplete")
                            if event["type"] == "response.completed"
                                || event
                                    .pointer("/response/incomplete_details/reason")
                                    .and_then(Value::as_str)
                                    == Some("max_output_tokens") =>
                        {
                            obs.output_limited = event["type"] == "response.incomplete";
                            obs.input = event
                                .pointer("/response/usage/input_tokens")
                                .and_then(Value::as_u64)
                                .unwrap_or(0);
                            obs.output = event
                                .pointer("/response/usage/output_tokens")
                                .and_then(Value::as_u64)
                                .unwrap_or(0);
                            if !obs.output_limited && body.get("tools").is_some()
                                && let Some(block) = response_tool_call(&event["response"])
                            {
                                return complete(block, false);
                            }
                            if !obs.output_limited && answer.trim().is_empty() {
                                let output = &event["response"]["output"];
                                let safe = output.as_array().is_some_and(|items| items.iter().all(|item|
                                    item["type"] == "reasoning" || (item["type"] == "message"
                                    && item["content"].as_array().is_some_and(|parts| parts.iter().all(|p| p["type"] == "output_text")))));
                                let reason = if refused { "refusal" } else if safe { "completed" } else { "other" };
                                return Err(crate::generation::EmptyReply::new(Some(reason),
                                    output.as_array().is_some_and(|items| items.iter().any(|v| v["type"]=="reasoning")),
                                    event.pointer("/response/usage/input_tokens").and_then(Value::as_u64),
                                    event.pointer("/response/usage/output_tokens").and_then(Value::as_u64),
                                    obs.output_budget, response.status().as_u16()).into());
                            }
                            return complete(answer, obs.output_limited);
                        }
                        Some("response.failed" | "response.incomplete" | "error") => {
                            let code = event
                                .pointer("/response/error/code")
                                .or_else(|| event.get("code"))
                                .and_then(Value::as_str)
                                .unwrap_or("incomplete");
                            bail!("OpenAI response stopped: {code}");
                        }
                        Some("response.output_text.delta") => event["delta"].as_str(),
                        _ => None,
                    },
                    Protocol::ChatCompletions | Protocol::PolyStrata => {
                        let choice = &event["choices"][0];
                        if let Some(reason) = choice["finish_reason"].as_str() {
                            finish_reason = reason.to_owned();
                        }
                        reasoning |= choice["delta"]["reasoning_content"].as_str().is_some_and(|s| !s.is_empty());
                        obs.output_limited |= choice["finish_reason"] == "length";
                        // A native call (a server may parse the model's call syntax into one even
                        // when no tools were sent): keep the first, to read as a taught call.
                        if let Some(calls) = choice["delta"]["tool_calls"].as_array() {
                            for call in calls.iter().filter(|call| call["index"].as_u64().unwrap_or(0) == 0) {
                                let function = &call["function"];
                                tool_name.push_str(function["name"].as_str().unwrap_or_default());
                                match &function["arguments"] {
                                    Value::String(s) => tool_arguments.push_str(s),
                                    Value::Null => {}
                                    other => tool_arguments.push_str(&other.to_string()),
                                }
                                ensure!(tool_name.len() + tool_arguments.len() <= 1024 * 1024, "Tool call exceeds limit");
                            }
                        }
                        choice["delta"]["content"].as_str()
                    }
                    Protocol::Messages | Protocol::ClaudeConsole => {
                        if let Some(reason) = event["delta"]["stop_reason"].as_str() {
                            finish_reason = reason.to_owned();
                        }
                        reasoning |= event["delta"]["type"] == "thinking_delta";
                        if event["type"] == "message_stop" {
                            if !obs.output_limited && answer.trim().is_empty() {
                                return Err(crate::generation::EmptyReply::new(Some(&finish_reason), reasoning,
                                    reported_input, reported_output, obs.output_budget, response.status().as_u16()).into());
                            }
                            return complete(answer, obs.output_limited);
                        }
                        obs.output_limited |= matches!(
                            event["delta"]["stop_reason"].as_str(),
                            Some("max_tokens" | "model_context_window_exceeded")
                        );
                        event["delta"]["text"].as_str()
                    }
                    Protocol::Ollama => unreachable!("native Ollama responses are handled separately"),
                };
                if let Some(text) = delta {
                    answer.push_str(text);
                    ensure!(answer.len() <= crate::generation::MAX_REPLY_BYTES, "Response exceeds limit");
                    if let Some(tx) = preview {
                        tx.send_modify(|p| p.text.push_str(text));
                    }
                }
            }
        }
        Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "Provider stream closed before completion").into())
    }

    /// Ask the loaded Inkling template to render the same text conversation, then start
    /// generation inside its public text block. A thinking-only stop gets one retry.
    async fn inkling_final(&self, client: &Client, key: &str, body: &Value, allowance: u64,
        obs: &mut crate::automation::Observation,
        preview: Option<&tokio::sync::watch::Sender<crate::ollama::ReplyPreview>>) -> Result<String> {
        let root = self.base.trim_end_matches('/').strip_suffix("/v1")
            .context("Inkling ended without a final answer; no local template endpoint")?;
        let template: Value = self.authorize(client.post(format!("{root}/apply-template")), key)
            .json(&json!({"messages":body["messages"],"chat_template_kwargs":{"reasoning_effort":"none"}}))
            .send().await?.error_for_status()?.json().await?;
        let prompt = template["prompt"].as_str().filter(|s| s.contains("<|message_user|>"))
            .context("Inkling ended without a final answer; the server did not return its chat template")?;
        let mut request = json!({
            "model": body["model"],
            "prompt": format!("{prompt}<|message_model|><|content_text|>"),
            "n_predict": allowance, "stream": true,
            "stop": ["<|end_message|>", "<|message_model|>", "<|content_thinking|>", "<|content_model_end_sampling|>"]
        });
        if let Some(t) = body.get("temperature") { request["temperature"] = t.clone(); }
        let interrupted = || format!("{} disconnected while generating the final answer for {}. Check the model server at {root} before retrying", self.name, body["model"].as_str().unwrap_or("Inkling"));
        let mut response = self.authorize(client.post(format!("{root}/completion")), key)
            .timeout(Duration::from_secs(3600)).json(&request).send().await
            .with_context(interrupted)?.error_for_status()?;
        let mut buffer = Vec::new();
        let mut answer = String::new();
        while let Some(chunk) = response.chunk().await.with_context(interrupted)? {
            buffer.extend_from_slice(&chunk);
            ensure!(buffer.len() < 1024 * 1024, "Provider stream record exceeds limit");
            while let Some(end) = buffer.iter().position(|b| *b == b'\n') {
                let line: Vec<_> = buffer.drain(..=end).collect();
                let Some(data) = std::str::from_utf8(&line)?.trim().strip_prefix("data:") else { continue };
                if data.trim() == "[DONE]" { return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, interrupted()).into()); }
                let event: Value = serde_json::from_str(data).context("Invalid Inkling completion event")?;
                if let Some(error) = event.get("error") { bail!("Inkling generation failed: {error}"); }
                if let Some(text) = event["content"].as_str() {
                    ensure!(answer.len() + text.len() <= crate::generation::MAX_REPLY_BYTES, "Response exceeds limit");
                    answer.push_str(text);
                    if let Some(tx) = preview { tx.send_modify(|p| p.text.push_str(text)); }
                }
                if event["stop"] == true {
                    obs.input += event["tokens_evaluated"].as_u64().unwrap_or(0);
                    obs.output += event["tokens_predicted"].as_u64().unwrap_or(0);
                    obs.output_limited = event["stop_type"] == "limit" || event["stopped_limit"] == true;
                    obs.rate = event.pointer("/timings/predicted_per_second").and_then(Value::as_f64).or(obs.rate);
                    return complete(answer, obs.output_limited).context("Inkling ended without a final answer after a text-channel retry");
                }
            }
        }
        Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, interrupted()).into())
    }
}
/// Messages in each protocol's format. Text-only messages stay plain strings; images
/// become the protocol's content parts.
fn response_tools(system: &Message) -> Vec<Value> {
    system.offered_tools().into_iter().map(|definition| {
        let mut function = definition["function"].clone();
        function["type"] = json!("function");
        function["strict"] = json!(false);
        function
    }).collect()
}

fn response_tool_call(response: &Value) -> Option<String> {
    let call = response["output"].as_array()?.iter().find(|item| item["type"] == "function_call")?;
    crate::tools::from_native(std::slice::from_ref(call))
}

fn wire_messages<'a>(
    protocol: Protocol,
    messages: impl Iterator<Item = &'a Message>,
) -> Vec<Value> {
    messages
        .map(|m| {
            if m.images.is_empty() {
                return json!({"role": m.role, "content": m.content});
            }
            let url = |data: &String| format!("data:{};base64,{data}", crate::ollama::image_type(data));
            let parts: Vec<Value> = match protocol {
                Protocol::Messages | Protocol::ClaudeConsole => m
                    .images
                    .iter()
                    .map(|d| json!({"type": "image", "source": {"type": "base64", "media_type": crate::ollama::image_type(d), "data": d}}))
                    .chain(std::iter::once(json!({"type": "text", "text": m.content})))
                    .collect(),
                Protocol::Responses | Protocol::ChatGpt => std::iter::once(json!({"type": "input_text", "text": m.content}))
                    .chain(m.images.iter().map(|d| json!({"type": "input_image", "image_url": url(d)})))
                    .collect(),
                Protocol::ChatCompletions | Protocol::PolyStrata => std::iter::once(json!({"type": "text", "text": m.content}))
                    .chain(m.images.iter().map(|d| json!({"type": "image_url", "image_url": {"url": url(d)}})))
                    .collect(),
                Protocol::Ollama => unreachable!("native Ollama messages are sent directly"),
            };
            json!({"role": m.role, "content": parts})
        })
        .collect()
}

/// Add advanced model settings to a request body in the provider's own terms.
fn apply_tuning(
    protocol: Protocol,
    tuning: &crate::state::Tuning,
    body: &mut serde_json::Value,
    allowance: u64,
) {
    use crate::state::Thinking;
    let thinking = tuning.thinking;
    match protocol {
        Protocol::Messages | Protocol::ClaudeConsole => {
            if let Some(effort) = thinking.effort().filter(|_| allowance >= 2048) {
                let wanted: u64 = match effort {
                    "low" => 2_048,
                    "medium" => 8_192,
                    _ => 24_576,
                };
                // The thinking budget must leave room for the answer inside max_tokens.
                let budget = wanted.min(allowance.saturating_sub(1_024)).max(1_024);
                body["max_tokens"] = json!(allowance);
                body["thinking"] = json!({"type": "enabled", "budget_tokens": budget});
            } else if let Some(t) = tuning.temperature {
                // Anthropic requires the default temperature while thinking.
                body["temperature"] = json!(t.min(1.0));
            }
        }
        Protocol::Responses | Protocol::ChatGpt if let Some(profile) =
            body["model"].as_str().and_then(|model| openai_efforts(protocol, model)) =>
        {
            let effort = tuning.think_value.as_deref()
                .or_else(|| if thinking == Thinking::Off { Some("none") } else { thinking.effort() });
            if let Some(effort) = effort {
                let effort = if profile.values.iter().any(|value| value == effort) {
                    effort
                } else if matches!(effort, "none" | "minimal") {
                    "low"
                } else {
                    "high"
                };
                body["reasoning"] = json!({ "effort": effort });
                if effort == "none" && let Some(t) = tuning.temperature {
                    body["temperature"] = json!(t);
                }
            }
        }
        Protocol::Responses | Protocol::ChatGpt => {
            match thinking {
                Thinking::Off => body["reasoning"] = json!({"effort": "minimal"}),
                t => {
                    if let Some(effort) = t.effort() {
                        body["reasoning"] = json!({ "effort": effort });
                    }
                }
            }
            if let Some(t) = tuning.temperature {
                body["temperature"] = json!(t);
            }
        }
        Protocol::ChatCompletions | Protocol::PolyStrata => {
            if protocol == Protocol::PolyStrata && thinking == Thinking::Off {
                body["reasoning_effort"] = json!("none");
            } else if let Some(effort) = thinking.effort() {
                body["reasoning_effort"] = json!(effort);
            }
            if let Some(t) = tuning.temperature {
                body["temperature"] = json!(t);
            }
        }
        Protocol::Ollama => unreachable!("native Ollama tuning is sent with its chat request"),
    }
}

pub async fn context_window(api: &Ollama, id: &str, provider: Option<&Provider>) -> Option<u64> {
    let client = &api.0;
    let (_, tag) = route(id);
    let provider = provider?;
    if provider.protocol == Protocol::PolyStrata {
        // /props describes the currently loaded model, which can differ from the selected model.
        return provider.catalog_window(tag);
    }
    let url = Url::parse(&provider.base).ok()?;
    // Ask servers on this computer or the local network what they are running with now
    // (their context can change after Spindle first read their catalog). Hosted APIs are
    // known from their catalogs.
    if !local_host(url.host_str().unwrap_or("")) {
        return None;
    }
    let get = |u: Url| async move {
        client
            .get(u)
            .timeout(std::time::Duration::from_secs(2))
            .send()
            .await
            .ok()?
            .error_for_status()
            .ok()?
            .json::<Value>()
            .await
            .ok()
    };
    // Use the actual slot for llama.cpp and the loaded instance for LM Studio.
    // Never forward credentials to optional discovery routes.
    let base = provider.base.trim_end_matches('/');
    let (props, native, catalog) = tokio::join!(
        get(url.join("/props").ok()?),
        get(url.join("/api/v1/models").ok()?),
        get(Url::parse(&format!("{base}/models")).ok()?)
    );
    let live = native.as_ref().and_then(|list| loaded_context(list,tag));
    let listed = catalog.as_ref().and_then(|list| model_context(list,tag));
    let matching = props.as_ref().filter(|p| {
        if let Some(alias) = p["model_alias"].as_str().filter(|s| !s.is_empty()) {
            return alias == tag;
        }
        catalog.as_ref().and_then(|l| l["data"].as_array()).is_some_and(|items|
            items.len()==1 && ["id","name","model"].iter().any(|&field|items[0][field]==tag))
    });
    let slot = matching.and_then(|p| {
        crate::generation::capacity::positive(p.pointer("/default_generation_settings/n_ctx")?)
    });
    let quant = native.as_ref().and_then(|v|loaded_quant(v,tag))
        .or_else(||matching.map(Quantization::read))
        .unwrap_or_default();
    api.8.lock().unwrap().note_runtime(&provider.base,id,quant);
    crate::generation::effective_window(live.or(slot), listed)
}

fn loaded_quant(list: &Value, tag: &str) -> Option<Quantization> {
    let mut matched = Vec::new();
    for model in list["models"].as_array()? {
        let Some(instances) = model["loaded_instances"].as_array() else { continue };
        for instance in instances {
            let exact = instance["id"] == tag;
            if !exact && model["key"] != tag && model["id"] != tag { continue; }
            let precision = Quantization::read(instance).fallback(Quantization::read(model));
            if exact { return Some(precision); }
            matched.push(precision);
        }
    }
    // An alias may route to several instances. Never pick a variant arbitrarily.
    let first = *matched.first()?;
    matched.iter().all(|m| *m==first).then_some(first)
}

fn loaded_context(list: &Value, tag: &str) -> Option<u64> {
    let items = list["models"].as_array()?;
    let mut matched = None;
    for model in items {
        let Some(instances) = model["loaded_instances"].as_array() else { continue };
        for instance in instances {
            let Some(n) = crate::generation::capacity::positive(&instance["config"]["context_length"]) else { continue };
            let bounded = crate::generation::effective_window(Some(n), Limits::context_from_metadata(model));
            if instance["id"] == tag { return bounded; }
            if model["key"] == tag || model["id"] == tag {
                // When a model key can route to several instances, fit all of them.
                matched = crate::generation::effective_window(matched,bounded);
            }
        }
    }
    matched
}

/// The context a model list reports for one model.
fn model_context(list: &Value, tag: &str) -> Option<u64> {
    if let Some(n) = loaded_context(list,tag) { return Some(n); }
    let items = list["data"].as_array().or(list["models"].as_array())?;
    let item = items
        .iter()
        .find(|m| m["id"] == tag || m["name"] == tag || m["model"] == tag || m["key"] == tag)
        .or_else(|| (items.len() == 1 && list["data"].is_array()).then(|| &items[0]))?;
    Limits::context_from_metadata(item)
}

/// This computer or the local network: loopback, private addresses, .local and .lan names.
fn local_host(host: &str) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if matches!(host, "localhost" | "::1") || host.ends_with(".local") || host.ends_with(".lan") {
        return true;
    }
    host.parse::<std::net::Ipv4Addr>()
        .is_ok_and(|ip| ip.is_loopback() || ip.is_private() || ip.is_link_local())
}

fn complete(answer: String, limited: bool) -> Result<String> {
    ensure!(
        limited || !answer.trim().is_empty(),
        "Provider returned an empty answer"
    );
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_urls_accept_http_and_https_and_warn_for_remote_http() {
        for base in [
            "http://192.168.1.50:8080/v1/",
            "http://10.0.0.2:8080",
            "http://172.16.0.2:8080",
            "http://model-host.local/v1",
            "http://api.example.com/v1",
            "http://100.64.0.1/v1",
            "http://203.0.113.5/v1",
            "http://[fd12::1]:8080",
            "http://[2001:db8::5]/v1",
        ] {
            assert!(crate::local_servers::address(base).is_ok(), "rejected {base}");
            assert!(uses_remote_http(base), "missing warning for {base}");
        }
        for base in [
            "http://127.0.0.2:8080",
            "http://localhost:8080",
            "http://[::1]:8080",
            "http://[::ffff:127.0.0.1]",
            "https://api.example.com/v1",
        ] {
            assert!(crate::local_servers::address(base).is_ok(), "rejected {base}");
            assert!(!uses_remote_http(base), "unexpected warning for {base}");
        }
        assert_eq!(
            crate::local_servers::address(" http://model-host.local:8080/v1/ ").unwrap(),
            "http://model-host.local:8080/v1"
        );
        for base in [
            "ftp://model-host.local/v1",
            "file:///v1",
            "http://user:secret@model-host.local/v1",
            "http://model-host.local/v1?key=secret",
            "http://model-host.local/v1#fragment",
        ] {
            assert!(crate::local_servers::address(base).is_err(), "accepted {base}");
        }
        assert!(
            Connection {
                base: "model-host.local:11434".into(),
                protocol: Protocol::Ollama,
                ..Default::default()
            }
            .uses_remote_http()
        );
    }

    #[tokio::test]
    async fn connects_to_a_remote_http_model_hostname() -> Result<()> {
        use axum::{Json, Router, routing::get};
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let addr = listener.local_addr()?;
        let server = tokio::spawn(async move {
            let api = Router::new().route(
                "/v1/models",
                get(|| async { Json(json!({"data":[{"id":"fixture-model"}]})) }),
            );
            axum::serve(listener, api).await.unwrap();
        });
        let client = Client::builder()
            .no_proxy()
            .resolve("model-host.test", addr)
            .build()?;
        let base = format!("http://model-host.test:{}/v1", addr.port());
        let form = Connection {
            name: "Maya LAN".into(),
            base: base.clone(),
            ..Default::default()
        };
        assert!(form.uses_remote_http());
        let provider = Provider::connect(form, "remote".into(), "unused".into(), &client).await?;
        assert_eq!(provider.base, base);
        assert_eq!(provider.models, ["fixture-model"]);
        server.abort();
        Ok(())
    }

    #[tokio::test]
    async fn polystrata_connects_and_streams_with_an_optional_key() -> Result<()> {
        use axum::{Json, Router, http::HeaderMap, routing::{get, post}};
        use axum::http::StatusCode;
        for key in ["", "fixture-key"] {
            let auth = move |headers: &HeaderMap| {
                assert_eq!(headers.get("authorization").and_then(|h| h.to_str().ok()),
                    (!key.is_empty()).then_some("Bearer fixture-key"));
            };
            let app = Router::new()
                .route("/v1/models", get(move |headers: HeaderMap| async move {
                    auth(&headers);
                    Json(json!({"object":"list","data":[
                        {"id":"inkling-mini","context_length":32768,"architecture":{"input_modalities":["text","image"],"output_modalities":["text"]}},
                        {"id":"second","context_length":8192,"status":{"value":"unloaded"}},
                        {"id":"image-generator","architecture":{"output_modalities":["image"]}}
                    ]}))
                }))
                .route("/v1/chat/completions", post(move |headers: HeaderMap, Json(body): Json<Value>| async move {
                    auth(&headers);
                    assert_eq!(body["model"], "second");
                    assert_eq!(body["reasoning_effort"], "none");
                    assert_eq!(body["stream"], true);
                    assert_eq!(body["tools"].as_array().unwrap().len(), 1);
                    assert_eq!(body["tools"][0]["function"]["name"], "read");
                    if body["messages"][1]["content"] == "oversize" {
                        return (StatusCode::BAD_REQUEST, json!({"error":{"message":"Request exceeds the context window: 8310 tokens", "code":"context_length_exceeded"}}).to_string());
                    }
                    let text = json!({"choices":[{"delta":{"content":"Ready."},"finish_reason":"stop"}]});
                    let usage = json!({"choices":[], "usage":{"prompt_tokens":10,"completion_tokens":2}});
                    (StatusCode::OK, format!("data: {text}\n\ndata: {usage}\n\ndata: [DONE]\n\n"))
                }));
            let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
            let base = format!("http://{}/v1", listener.local_addr()?);
            let server = tokio::spawn(async { axum::serve(listener, app).await.unwrap() });
            let api = Ollama::with_client(crate::local_servers::client(Duration::from_secs(5))?);
            let id = Provider::new_id()?;
            let provider = Provider::connect(Connection { name:"My GPU".into(), base,
                protocol:Protocol::PolyStrata, key:key.into() }, id.clone(), id, &api.0).await?;
            assert_eq!(provider.models, ["inkling-mini", "second"]);
            assert!(provider.sees("inkling-mini") && !provider.metered());
            let mut obs = crate::automation::Observation::default();
            obs.tuning.thinking = crate::state::Thinking::Off;
            let messages = [Message::new("system", r#"{"name":"read","args":{"path":"main.rs"}}"#), Message::new("user","Hello")];
            let result = provider.chat(&api, "second", &messages, 100, &mut obs).await;
            assert_eq!(result?, "Ready.");
            assert_eq!((obs.input, obs.output, obs.window), (10, 2, Some(8192)));
            let expected = Limits::default().allowance(Some(8192), &messages)
                - Protocol::PolyStrata.tool_prompt_tokens(&messages[0]);
            assert_eq!(obs.output_budget, Some(expected));
            let mut oversized = messages;
            oversized[1].content = "oversize".into();
            let error = provider.chat(&api, "second", &oversized, 100, &mut obs).await.unwrap_err();
            provider.forget_key()?;
            server.abort();
            assert!(error.is::<PromptTooLong>() && error.to_string().contains("8310 tokens"));
        }
        Ok(())
    }

    #[tokio::test]
    async fn named_ollama_connections_route_the_same_tag_to_independent_servers() -> Result<()> {
        use axum::{Json, Router, routing::{get, post}};
        async fn server(answer: &'static str, cloud: bool) -> Result<(String, tokio::task::JoinHandle<()>)> {
            let router = Router::new()
                .route("/api/tags", get(move || async move {
                    Json(json!({"models":[{"name":"same:latest","remote_model":if cloud { "remote" } else { "" }}]}))
                }))
                .route("/api/show", post(|| async { Json(json!({"context_length":262144})) }))
                .route("/api/ps", get(|| async { Json(json!({"models":[{"name":"same:latest","context_length":131072}]})) }))
                .route("/api/chat", post(move |Json(body): Json<Value>| async move {
                    assert_eq!(body["model"], "same:latest");
                    assert_eq!(body["options"]["num_ctx"].is_null(), cloud);
                    if !cloud { assert_eq!(body["options"]["num_ctx"], 8192); }
                    Json(json!({"message":{"role":"assistant","content":answer},"done":true}))
                }));
            let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
            let address = format!("http://{}", listener.local_addr()?);
            Ok((address, tokio::spawn(async { axum::serve(listener, router).await.unwrap() })))
        }

        let api = Ollama::new()?;
        let mut state = crate::state::State::default();
        state.preferences.ollama_on = true;
        for (answer, cloud) in [("First server", false), ("Second server", true)] {
            let (base, fixture) = server(answer, cloud).await?;
            let name = state.available_provider_name("Ollama");
            let profile = Provider::connect(Connection { name, base, protocol: Protocol::Ollama, key: String::new() },
                Provider::new_id()?, String::new(), &api.0).await?;
            let model = format!("@{}/same:latest", profile.id);
            let scoped = api.scoped(&profile.id, &profile.base, String::new());
            assert_eq!(scoped.context_window(&model, None).await,
                Some(if cloud { 262144 } else { 131072 }));
            assert_eq!(scoped.context_window(&model, Some(8192)).await, Some(8192));
            let mut observed = crate::automation::Observation::default();
            observed.tuning.context = Some(8192);
            let result = profile.chat(&api, "same:latest", &[Message::new("user","Hello")], 100, &mut observed).await?;
            assert_eq!(observed.window, Some(8192));
            assert_eq!(result, answer);
            state.providers.push(profile);
            fixture.abort();
        }
        assert_ne!(state.providers[0].id, state.providers[1].id);
        assert_eq!(state.providers[0].name, "Ollama-2");
        assert_eq!(state.providers[1].name, "Ollama-3");
        assert_eq!(state.available_provider_name("Remote GPU"), "Remote GPU");
        Ok(())
    }

    #[test]
    fn responses_use_the_offered_schema_and_return_a_native_tool_call() {
        let tools = response_tools(&Message::new("system", r#"{"name":"web_search","args":{"query":"public terms"}}"#));
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0]["type"], "function");
        assert_eq!(tools[0]["name"], "web_search");
        assert_eq!(tools[0]["parameters"]["required"][0], "query");
        let answer = response_tool_call(&json!({"output":[
            {"type":"reasoning"},
            {"type":"function_call","name":"web_search","arguments":r#"{"query":"pre-lit trees"}"#}
        ]})).unwrap();
        assert!(matches!(crate::tools::extract(&answer).1,
            Some(Ok(crate::tools::Envelope { call: crate::tools::Call::WebSearch { query }, .. }))
                if query == "pre-lit trees"));
    }
    #[test]
    fn loaded_quant_uses_the_selected_instance_and_respects_ambiguity() {
        let catalog=json!({"models":[{"key":"shared","quantization":{"name":"Q4_K_M"},
            "loaded_instances":[
                {"id":"one","config":{"kv_cache_dtype":"f16"}},
                {"id":"two","config":{"quantization":"q8_0","kv_cache_dtype":"fp8"}}
            ]}]});
        assert_eq!(loaded_quant(&catalog,"one").unwrap().summary(),"Weights Q4_K_M · KV cache F16");
        assert_eq!(loaded_quant(&catalog,"two").unwrap().summary(),"Weights Q8_0 · KV cache FP8");
        assert!(loaded_quant(&catalog,"shared").is_none());
        assert!(loaded_quant(&catalog,"other").is_none());
    }

    #[test]
    fn local_servers_report_their_context_in_the_model_list() {
        let studio = json!({"models":[{"key":"a","max_context_length":262144,
            "loaded_instances":[{"id":"a-1","config":{"context_length":8192}},
                                {"id":"a-2","config":{"context_length":"32768"}}]}]});
        assert_eq!(model_context(&studio,"a"),Some(8192));
        assert_eq!(model_context(&studio,"a-2"),Some(32768));
        assert_eq!(model_context(&studio,"b"),None);
        // Project Maya's /v1/models.
        let maya = json!({"object":"list","data":[{"id":"inkling-2-mini","meta":{"n_ctx":262144},"context_length":262144}]});
        assert_eq!(model_context(&maya, "inkling-2-mini"), Some(262144));
        // One model served under another name still counts.
        assert_eq!(model_context(&maya, "inkling"), Some(262144));
        let vllm =
            json!({"data":[{"id":"a","max_model_len":32768},{"id":"b","max_model_len":8192}]});
        assert_eq!(model_context(&vllm, "b"), Some(8192));
        assert_eq!(model_context(&vllm, "c"), None);
        let loading = json!({"data":[{"id":"x","context_length":0}]});
        assert_eq!(model_context(&loading, "x"), None);
        assert!(
            local_host("127.0.0.1")
                && local_host("192.168.1.42")
                && local_host("model-host.local")
        );
        assert!(!local_host("api.openai.com") && !local_host("8.8.8.8"));
    }

    #[test]
    fn reasoning_models_are_recognized_from_catalogs_and_names() {
        assert!(reasoning_name("@ollama-cloud/inkling-2-small:cloud"));
        assert!(reasoning_name("gpt-oss:20b") && reasoning_name("@openai/o3-mini"));
        assert!(reasoning_name("@openrouter/deepseek/deepseek-r1"));
        assert!(!reasoning_name("gemma3:12b") && !reasoning_name("@openai/gpt-4o"));
        assert!(!reasoning_name("@openrouter/meta/llama-3.1-70b"));
        let listed = crate::generation::Limits::from_metadata(
            &json!({"id":"x","supported_parameters":["temperature","reasoning"]}),
            false,
        );
        assert!(listed.reasoning);
        let ollama = crate::generation::Limits::from_metadata(
            &json!({"capabilities":["completion","thinking"]}),
            false,
        );
        assert!(ollama.reasoning);
    }

    #[test]
    fn vision_and_audio_come_from_catalogs_and_names() {
        assert!(
            vision_name("llava:13b") && vision_name("gemma3:12b") && vision_name("@openai/gpt-4o")
        );
        assert!(!vision_name("gemma3:1b") && !vision_name("deepseek-r1:8b"));
        assert!(audio_name("gemma3n:e4b") && audio_name("@openrouter/openai/gpt-4o-audio-preview"));
        assert!(!audio_name("qwen3:8b"));
        let routed = crate::generation::Limits::from_metadata(
            &json!({"architecture":{"input_modalities":["text","image","audio"]}}),
            false,
        );
        assert!(routed.vision && routed.audio);
        let ollama = crate::generation::Limits::from_metadata(
            &json!({"capabilities":["completion","vision"]}),
            false,
        );
        assert!(ollama.vision && !ollama.audio);
    }

    #[test]
    fn catalog_prices_are_read_per_token() {
        let l = crate::generation::Limits::from_metadata(
            &json!({"pricing":{"prompt":"0.000003","completion":0.000015}}),
            false,
        );
        assert_eq!(l.price, Some((0.000003, 0.000015)));
        assert!(
            crate::generation::Limits::from_metadata(&json!({}), false)
                .price
                .is_none()
        );
    }

    #[test]
    fn images_use_each_protocols_content_parts() {
        let m = Message::new("user", "What is this?").with_images(vec!["iVBORw0KGgo".into()]);
        let plain = Message::new("assistant", "A cat.");
        let chat = wire_messages(Protocol::ChatCompletions, [&m, &plain].into_iter());
        assert_eq!(
            chat[0]["content"][1]["image_url"]["url"],
            "data:image/png;base64,iVBORw0KGgo"
        );
        assert_eq!(chat[1]["content"], "A cat.");
        assert!(chat[1].get("images").is_none());
        let claude = wire_messages(Protocol::Messages, [&m].into_iter());
        assert_eq!(claude[0]["content"][0]["source"]["media_type"], "image/png");
        assert_eq!(claude[0]["content"][1]["text"], "What is this?");
        let responses = wire_messages(Protocol::Responses, [&m].into_iter());
        assert_eq!(responses[0]["content"][1]["type"], "input_image");
        // Ollama reads the `images` field directly.
        assert_eq!(
            serde_json::to_value(&m).unwrap()["images"][0],
            "iVBORw0KGgo"
        );
    }

    #[test]
    fn gpt_six_oauth_uses_the_selected_reasoning_effort() {
        assert!(reasoning_name("@chatgpt/gpt-6.2-sol"));
        assert!(reasoning_name("@chatgpt/gpt-7-preview"));
        let efforts = openai_efforts(Protocol::ChatGpt, "gpt-6.2-sol").unwrap();
        assert_eq!(efforts.values, ["low", "medium", "high", "xhigh", "max"]);
        let mut tuning = crate::state::Tuning {
            think_value: Some("xhigh".into()), temperature: Some(0.2), ..Default::default()
        };
        let mut body = json!({"model":"gpt-6.2-sol"});
        apply_tuning(Protocol::ChatGpt, &tuning, &mut body, 4096);
        assert_eq!(body["reasoning"]["effort"], "xhigh");
        assert!(body.get("temperature").is_none());
        tuning.think_value = None;
        tuning.thinking = crate::state::Thinking::Off;
        apply_tuning(Protocol::ChatGpt, &tuning, &mut body, 4096);
        assert_eq!(body["reasoning"]["effort"], "low");
        body["model"] = json!("gpt-6.1-terra");
        apply_tuning(Protocol::ChatGpt, &tuning, &mut body, 4096);
        assert_eq!(body["reasoning"]["effort"], "none");
    }

    #[test]
    fn tuning_maps_to_each_protocol() {
        use crate::state::{Thinking, Tuning};
        let t = Tuning {
            thinking: Thinking::High,
            temperature: Some(0.3),
            ..Default::default()
        };
        let mut body = json!({"max_tokens": 4096});
        apply_tuning(Protocol::Messages, &t, &mut body, 4096);
        assert_eq!(body["thinking"]["budget_tokens"], 3072);
        assert_eq!(body["max_tokens"], 4096);
        assert!(body.get("temperature").is_none());
        let mut tiny = json!({"max_tokens":700});
        apply_tuning(Protocol::Messages, &t, &mut tiny, 700);
        assert_eq!(tiny["max_tokens"],700);
        assert!(tiny.get("thinking").is_none());
        let mut body = json!({});
        apply_tuning(Protocol::ChatCompletions, &t, &mut body, 4096);
        assert_eq!(body["reasoning_effort"], "high");
        assert_eq!(body["temperature"], json!(0.3_f32));
        let off = Tuning {
            thinking: Thinking::Off,
            ..Default::default()
        };
        let mut body = json!({});
        apply_tuning(Protocol::Responses, &off, &mut body, 4096);
        assert_eq!(body["reasoning"]["effort"], "minimal");
        let mut body = json!({});
        apply_tuning(
            Protocol::ChatCompletions,
            &Tuning::default(),
            &mut body,
            4096,
        );
        assert_eq!(body, json!({}));
    }

    #[tokio::test]
    async fn stream_length_signals_preserve_text_and_usage_across_protocols() {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;
        for (protocol, events) in [
            (Protocol::ChatCompletions, vec![
                json!({"choices":[{"delta":{"content":"partial code"},"finish_reason":"length"}]}).to_string(),
                json!({"choices":[],"usage":{"completion_tokens":99}}).to_string(),
                "[DONE]".into(),
            ]),
            (Protocol::Messages, vec![
                json!({"type":"content_block_delta","delta":{"type":"text_delta","text":"partial code"}}).to_string(),
                json!({"type":"message_delta","delta":{"stop_reason":"max_tokens"},"usage":{"output_tokens":99}}).to_string(),
                json!({"type":"message_stop"}).to_string(),
            ]),
            (Protocol::Responses, vec![
                json!({"type":"response.output_text.delta","delta":"partial code"}).to_string(),
                json!({"type":"response.incomplete","response":{"incomplete_details":{"reason":"max_output_tokens"},"usage":{"output_tokens":99}}}).to_string(),
            ]),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let p = Provider {
                base: format!("http://{}/v1",listener.local_addr().unwrap()),
                protocol, id:"test".into(), name:"Test".into(), models:vec!["tiny".into()],
                model_limits:[("tiny".into(), Limits {output:Some(2048), context:Some(32768), ..Default::default()})].into(),
                credential:None, catalog_warning:None, needs_auth:false,
                #[cfg(any(windows, target_os = "android"))]
                registration:None,
                #[cfg(any(windows, target_os = "linux"))]
                claude_login:None,
            };
            let server = std::thread::spawn(move || {
                loop {
                    let (mut stream, _) = listener.accept().unwrap();
                    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                    let mut input = BufReader::new(&stream);
                    let mut headers = String::new();
                    while !headers.ends_with("\r\n\r\n") { assert!(input.read_line(&mut headers).unwrap() > 0); }
                    let catalog = headers.starts_with("GET ");
                    let (mime, body) = if catalog {
                        ("application/json", json!({"data":[{"id":"tiny","max_output_tokens":2048}]}).to_string())
                    } else {
                        let length = headers.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length: ").and_then(|n| n.parse::<usize>().ok())).unwrap();
                        let mut request = vec![0; length];
                        input.read_exact(&mut request).unwrap();
                        let v: Value = serde_json::from_slice(&request).unwrap();
                        assert_eq!(v.get("max_tokens").or_else(||v.get("max_output_tokens")).unwrap(),2048);
                        ("text/event-stream", events.iter().map(|e|format!("data: {e}\n\n")).collect())
                    };
                    write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
                    if !catalog { break; }
                }
            });
            let mut obs = crate::automation::Observation::default();
            let http = Client::builder().no_proxy().timeout(Duration::from_secs(5)).build().unwrap();
            let api = Ollama::with_client(http);
            let answer = p.chat(&api, "tiny", &[Message::new("user", "code")], 100, &mut obs).await.unwrap();
            assert!(obs.output_limited);
            assert_eq!(obs.output,99);
            assert_eq!(answer,"partial code");
            server.join().unwrap();
        }
    }

    #[tokio::test]
    async fn a_native_call_from_a_text_protocol_server_becomes_a_taught_call() {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;
        // Ollama's /v1 can turn a model's call syntax into tool_calls with no text, though no
        // tools were sent. A taught tool is kept; one the system prompt never taught is not.
        for (taught, expect) in [(true, true), (false, false)] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let p = Provider {
                base: format!("http://{}/v1", listener.local_addr().unwrap()),
                protocol: Protocol::ChatCompletions, id: "test".into(), name: "Test".into(), models: vec!["tiny".into()],
                model_limits: Default::default(), credential: None, catalog_warning: None, needs_auth: false,
                #[cfg(any(windows, target_os = "android"))]
                registration: None,
                #[cfg(any(windows, target_os = "linux"))]
                claude_login: None,
            };
            let events = [
                json!({"choices":[{"delta":{"content":"","tool_calls":[{"index":0,"function":{"name":"http_request","arguments":"{\"url\":\"http://h:8188/"}}]}}]}).to_string(),
                json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"system_stats\"}"}}]},"finish_reason":"tool_calls"}]}).to_string(),
                "[DONE]".to_string(),
            ];
            // If the client is denied loopback access, join must still terminate.
            listener.set_nonblocking(true).unwrap();
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            let server = std::thread::spawn(move || loop {
                let (mut stream, _) = loop {
                    assert!(std::time::Instant::now() < deadline, "Test provider never received the expected request");
                    match listener.accept() {
                        Ok(connection) => break connection,
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(10)),
                        Err(e) => panic!("Test provider could not accept a connection: {e}"),
                    }
                };
                stream.set_nonblocking(false).unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                let mut input = BufReader::new(&stream);
                let mut headers = String::new();
                while !headers.ends_with("\r\n\r\n") { assert!(input.read_line(&mut headers).unwrap() > 0); }
                let catalog = headers.starts_with("GET ");
                let body = if catalog {
                    json!({"data":[{"id":"tiny"}]}).to_string()
                } else {
                    let length = headers.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length: ").and_then(|n| n.parse::<usize>().ok())).unwrap();
                    let mut request = vec![0; length];
                    input.read_exact(&mut request).unwrap();
                    events.iter().map(|e| format!("data: {e}\n\n")).collect()
                };
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
                if !catalog { break; }
            });
            let system = if taught {
                r#"Tools: {"name":"http_request","args":{"url":"http://host/"}}"#
            } else {
                "No tools."
            };
            let mut obs = crate::automation::Observation::default();
            let api = Ollama::with_client(Client::builder().no_proxy().timeout(Duration::from_secs(5)).build().unwrap());
            let result = p.chat(&api, "tiny", &[Message::new("system", system), Message::new("user", "check it")], 100, &mut obs).await;
            server.join().unwrap();
            if expect {
                let answer = result.unwrap();
                let (_, call) = crate::tools::extract(&answer);
                let call = call.expect("a call").unwrap();
                assert!(matches!(call.call, crate::tools::Call::HttpRequest(ref s) if s.url == "http://h:8188/system_stats"), "{answer}");
            } else {
                assert!(result.is_err(), "an untaught call stays rejected");
            }
        }
    }

    #[tokio::test]
    async fn inkling_stream_requires_a_terminal_record_to_accept_generated_code() {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;
        for finished in [false, true] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let base = format!("http://{}/v1", listener.local_addr().unwrap());
            let provider: Provider = serde_json::from_value(json!({
                "id":"local", "name":"Maya", "base":base, "protocol":"ChatCompletions", "models":["inkling"]
            })).unwrap();
            let worker = std::thread::spawn(move || {
                for path in ["/apply-template", "/completion"] {
                    let (mut socket, _) = listener.accept().unwrap();
                    let mut input = BufReader::new(&socket);
                    let mut headers = String::new();
                    while !headers.ends_with("\r\n\r\n") { assert!(input.read_line(&mut headers).unwrap() > 0); }
                    assert!(headers.starts_with(&format!("POST {path} ")));
                    let length = headers.lines().filter_map(|s| s.split_once(':')).find(|(name,_)| name.eq_ignore_ascii_case("content-length")).unwrap().1.trim().parse().unwrap();
                    let mut payload = vec![0; length];
                    input.read_exact(&mut payload).unwrap();
                    let request: Value = serde_json::from_slice(&payload).unwrap();
                    let mut body = json!({"prompt":"<|message_user|>write code<|end_message|>"}).to_string();
                    let mut mime = "application/json";
                    if path == "/completion" {
                        assert_eq!(request["stream"], true);
                        mime = "text/event-stream";
                        body = format!("data: {}\r\n\r\n", json!({"content":"<html>", "stop":false}));
                        if finished {
                            body.push_str(&format!("data: {}\n\n", json!({"content":"", "stop":true, "stop_type":"limit", "tokens_predicted":4, "tokens_evaluated":12})));
                        }
                    }
                    write!(socket, "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: {mime}\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
                }
            });
            let client = Client::builder().no_proxy().timeout(Duration::from_secs(5)).build().unwrap();
            let mut obs = crate::automation::Observation {output:3,..Default::default()};
            let (preview, _) = tokio::sync::watch::channel(Default::default());
            let result = provider.inkling_final(&client, "", &json!({"model":"inkling","messages":[]}), 64, &mut obs, Some(&preview)).await;
            assert_eq!(preview.borrow().text, "<html>");
            if finished {
                assert_eq!(result.unwrap(), "<html>");
                assert_eq!((obs.input, obs.output, obs.output_limited), (12, 7, true));
            } else {
                assert!(result.unwrap_err().to_string().contains("disconnected"));
            }
            worker.join().unwrap();
        }
    }

    #[test]
    fn qualified_model_ids() {
        assert_eq!(route("@p7/vendor/model"), ("p7", "vendor/model"));
        assert_eq!(route("vendor/model"), ("ollama", "vendor/model"));
    }
}
