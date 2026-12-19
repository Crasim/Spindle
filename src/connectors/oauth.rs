//! Browser consent for Spindle's registered public clients.
use super::{Permissions, Service, SignInBlocker};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use reqwest::{Client, Response, Url};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

const CALLBACK: &str = "/spindle/connect";
const GITHUB_DEVICE: &str = "https://github.com/login/device";
const GITHUB_APP_SLUG: &str = "spindle-connector";
// GitHub's immutable public account ID for the owner of Crasim/Spindle.
const GITHUB_PUBLISHER: u64 = 219873036;
static DISCOVERED_GITHUB_ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct GitHubRegistration {
    pub client_id: String,
    pub slug: String,
}

impl GitHubRegistration {
    fn validate(&self) -> Result<()> {
        ensure!((self.client_id.starts_with("Iv1.") || self.client_id.starts_with("Iv23"))
            && (12..=128).contains(&self.client_id.len())
            && self.client_id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'.'),
            "Copy the Client ID from your GitHub App’s General page.");
        ensure!(!self.slug.is_empty() && self.slug.len() <= 100
            && self.slug.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-'),
            "Enter the app name from its github.com/apps/ address.");
        Ok(())
    }
    fn path() -> std::path::PathBuf {
        crate::runtime::data_dir().join("connectors/github-app.json")
    }
}

static LOCAL_GITHUB: std::sync::LazyLock<std::sync::RwLock<Option<GitHubRegistration>>> = std::sync::LazyLock::new(|| {
    let saved: Option<GitHubRegistration> = std::fs::read(GitHubRegistration::path()).ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    std::sync::RwLock::new(saved.filter(|app| app.validate().is_ok()))
});

pub(crate) fn local_github_app() -> Option<GitHubRegistration> {
    LOCAL_GITHUB.read().unwrap().clone()
}

pub(crate) fn set_local_github_app(app: Option<GitHubRegistration>) -> Result<()> {
    ensure!(!Service::GitHub.connected(), "Disconnect GitHub before changing apps.");
    let mut current = LOCAL_GITHUB.write().unwrap();
    let path = GitHubRegistration::path();
    if let Some(registration) = &app {
        registration.validate()?;
        let parent = path.parent().unwrap();
        std::fs::create_dir_all(parent)?;
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer(&mut file, registration)?;
        file.as_file().sync_all()?;
        file.persist(path)?;
    } else if let Err(e) = std::fs::remove_file(path)
        && e.kind() != std::io::ErrorKind::NotFound {
        return Err(e.into());
    }
    *current = app;
    Ok(())
}

#[derive(Clone, Copy)]
struct Provider<'a> {
    authorize: &'a str,
    token: &'a str,
    scope: &'static str,
    host: &'static str,
    port: u16,
}

fn provider(service: Service) -> Provider<'static> {
    match service {
        Service::OneDrive | Service::Outlook => Provider {
            authorize: "https://login.microsoftonline.com/common/oauth2/v2.0/authorize",
            token: "https://login.microsoftonline.com/common/oauth2/v2.0/token",
            scope: if service == Service::OneDrive {
                "https://graph.microsoft.com/Files.Read offline_access"
            } else {
                "https://graph.microsoft.com/Mail.Read offline_access"
            },
            host: "localhost",
            port: 0,
        },
        Service::GitHub => Provider {
            authorize: "https://github.com/login/device/code",
            token: "https://github.com/login/oauth/access_token",
            scope: "",
            host: "",
            port: 0,
        },
        Service::Gmail | Service::GoogleDrive => Provider {
            authorize: "https://accounts.google.com/o/oauth2/v2/auth",
            token: "https://oauth2.googleapis.com/token",
            scope: if service == Service::Gmail {
                "https://www.googleapis.com/auth/gmail.readonly"
            } else {
                "https://www.googleapis.com/auth/drive.readonly"
            },
            host: "127.0.0.1",
            port: 0,
        },
        Service::Dropbox => Provider {
            authorize: "https://www.dropbox.com/oauth2/authorize",
            token: "https://api.dropboxapi.com/oauth2/token",
            scope: "files.metadata.read files.content.read",
            host: "localhost",
            port: 51487,
        },
        Service::Box => Provider {
            authorize: option_env!("SPINDLE_BOX_BROKER_URL").unwrap_or(""),
            token: option_env!("SPINDLE_BOX_BROKER_URL").unwrap_or(""),
            scope: "root_readonly",
            host: "127.0.0.1",
            port: 51488,
        },
    }
}

/// One provider's public registration of Spindle.
#[derive(Clone, Debug, Default, Deserialize, serde::Serialize, PartialEq, Eq)]
pub struct PublisherApp {
    #[serde(default)]
    pub client_id: String,
    /// Google's desktop clients send a secret too; Google says it isn't treated as secret.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub client_secret: String,
}

/// Which registration a service signs in with.
pub fn publisher_key(service: Service) -> Option<&'static str> {
    match service {
        Service::OneDrive | Service::Outlook => Some("microsoft"),
        Service::Gmail | Service::GoogleDrive => Some("google"),
        Service::Dropbox => Some("dropbox"),
        Service::GitHub | Service::Box => None,
    }
}

const BUNDLED_APPS: &str = include_str!("../../assets/connector-apps.json");

fn publisher_file() -> std::path::PathBuf {
    crate::runtime::data_dir().join("connector-apps.json")
}

/// The registrations: values entered in Publisher setup on this device, then the ones Spindle
/// was built with.
pub fn publisher_apps() -> std::collections::BTreeMap<String, PublisherApp> {
    let parse = |text: &str| -> std::collections::BTreeMap<String, PublisherApp> {
        serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(text)
            .unwrap_or_default()
            .into_iter()
            .filter(|(k, _)| !k.starts_with('_'))
            .filter_map(|(k, v)| Some((k, serde_json::from_value(v).ok()?)))
            .collect()
    };
    let mut apps = parse(BUNDLED_APPS);
    if let Ok(text) = std::fs::read_to_string(publisher_file()) {
        for (key, app) in parse(&text) {
            if !app.client_id.trim().is_empty() {
                apps.insert(key, app);
            }
        }
    }
    apps
}

pub fn save_publisher_app(key: &str, app: &PublisherApp) -> Result<()> {
    let mut saved: std::collections::BTreeMap<String, PublisherApp> = std::fs::read_to_string(publisher_file())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let app = PublisherApp { client_id: app.client_id.trim().to_owned(), client_secret: app.client_secret.trim().to_owned() };
    ensure!(app.client_id.len() <= 200 && app.client_secret.len() <= 200, "That value is too long");
    if app.client_id.is_empty() {
        saved.remove(key);
    } else {
        saved.insert(key.to_owned(), app);
    }
    let path = publisher_file();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, serde_json::to_vec_pretty(&saved)?)?;
    Ok(())
}

/// Whether a registration is still the placeholder Spindle ships with.
pub fn is_placeholder(value: &str) -> bool {
    let v = value.trim();
    v.is_empty() || v.contains("REPLACE") || v.chars().all(|c| c == '0' || c == '-')
}

fn client_secret(service: Service) -> Option<String> {
    let key = publisher_key(service)?;
    option_env!("SPINDLE_GOOGLE_DESKTOP_CLIENT_SECRET")
        .filter(|_| key == "google")
        .map(str::to_owned)
        .or_else(|| publisher_apps().get(key).map(|a| a.client_secret.clone()))
        .filter(|s| !s.trim().is_empty() && !is_placeholder(s))
}

fn client_id(service: Service) -> Option<std::borrow::Cow<'static, str>> {
    let built = built_client_id(service);
    if built.is_some() || service == Service::GitHub || service == Service::Box {
        return built;
    }
    let app = publisher_apps().remove(publisher_key(service)?)?;
    Some(std::borrow::Cow::<str>::Owned(app.client_id)).filter(|id| !id.trim().is_empty())
}

/// Whether this service still signs in with placeholder registration.
pub fn needs_publisher(service: Service) -> bool {
    publisher_key(service).is_some() && client_id(service).is_none_or(|id| is_placeholder(&id))
}

fn built_client_id(service: Service) -> Option<std::borrow::Cow<'static, str>> {
    if service == Service::GitHub && let Some(local) = local_github_app() {
        return Some(local.client_id.into());
    }
    match service {
        Service::OneDrive => option_env!("SPINDLE_ONEDRIVE_CLIENT_ID"),
        Service::GitHub => option_env!("SPINDLE_GITHUB_CONNECTOR_CLIENT_ID")
            .filter(|id| !id.trim().is_empty())
            .or_else(|| DISCOVERED_GITHUB_ID.get().map(String::as_str)),
        Service::Gmail => option_env!("SPINDLE_GMAIL_DESKTOP_CLIENT_ID"),
        Service::GoogleDrive => option_env!("SPINDLE_GOOGLE_DRIVE_DESKTOP_CLIENT_ID"),
        Service::Dropbox => option_env!("SPINDLE_DROPBOX_CLIENT_ID"),
        Service::Box => option_env!("SPINDLE_BOX_CLIENT_ID"),
        Service::Outlook => option_env!("SPINDLE_OUTLOOK_CLIENT_ID")
            .filter(|id| !id.trim().is_empty())
            .or(option_env!("SPINDLE_ONEDRIVE_CLIENT_ID")),
    }
    .map(str::trim)
    .filter(|id| !id.is_empty())
    .map(std::borrow::Cow::Borrowed)
}

pub(super) fn sign_in_blocker(service: Service) -> Option<SignInBlocker> {
    if client_id(service).is_none()
        || (service == Service::Box
            && !Url::parse(provider(service).authorize).is_ok_and(|u| {
                u.scheme() == "https"
                    && u.host_str().is_some()
                    && u.username().is_empty()
                    && u.password().is_none()
            }))
    {
        Some(SignInBlocker::PublisherSetup)
    } else if cfg!(target_os = "android") && matches!(service, Service::Gmail | Service::GoogleDrive) {
        Some(SignInBlocker::DesktopRequired)
    } else {
        None
    }
}

pub(super) fn github_install_url() -> Option<Url> {
    let local = local_github_app();
    let slug = if let Some(registration) = &local {
        registration.slug.as_str()
    } else if DISCOVERED_GITHUB_ID.get().is_some() {
        GITHUB_APP_SLUG
    } else {
        option_env!("SPINDLE_GITHUB_CONNECTOR_SLUG")?.trim()
    };
    if slug.is_empty() || !slug.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-') {
        return None;
    }
    Url::parse(&format!("https://github.com/apps/{slug}/installations/new")).ok()
}

#[derive(Deserialize)]
struct GitHubApp {
    slug: String,
    client_id: String,
    owner: GitHubOwner,
    permissions: std::collections::BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct GitHubOwner {
    id: u64,
}

impl GitHubApp {
    fn verified_client_id(self) -> Result<String> {
        ensure!(
            self.slug == GITHUB_APP_SLUG
                && self.owner.id == GITHUB_PUBLISHER
                && self
                    .permissions
                    .iter()
                    .all(|(name, level)| match name.as_str() {
                        "metadata" => level == "read",
                        "contents" | "pull_requests" | "repository_creation" =>
                            level == "read" || level == "write",
                        _ => false,
                    })
                && self
                    .permissions
                    .get("metadata")
                    .is_some_and(|level| level == "read")
                && !self.client_id.is_empty()
                && self.client_id.len() <= 128
                && self
                    .client_id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'.' || c == b'_'),
            "Spindle could not verify the GitHub app or its repository permissions."
        );
        Ok(self.client_id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GitHubSetup {
    Missing,
    Private,
    DeviceFlow,
}

impl std::fmt::Display for GitHubSetup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Missing => "GitHub could not find the Spindle Connector app. Its publisher can register it with Set up.",
            Self::Private => "Spindle Connector is private. Choose Use app to sign in with the owner’s registration.",
            Self::DeviceFlow => "GitHub reports that Device Flow is disabled. The app owner must enable it in General and save changes, then you can sign in.",
        })
    }
}

impl std::error::Error for GitHubSetup {}

pub(crate) async fn discover_github_registration() -> Result<()> {
    let client = super::http()?;
    let id = github_registration(&client,
        &format!("https://api.github.com/apps/{GITHUB_APP_SLUG}"),
        &format!("https://github.com/apps/{GITHUB_APP_SLUG}")).await?;
    let _ = DISCOVERED_GITHUB_ID.set(id);
    Ok(())
}

async fn github_registration(client: &Client, api: &str, listing: &str) -> Result<String> {
    let response = client.get(api)
        .header("Accept", "application/vnd.github+json")
        .header("Cache-Control", "no-cache")
        .send()
        .await
        .context("Could not reach GitHub")?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        // Private and nonexistent apps both return API 404. Only the official API
        // can supply a client ID. The public page is used solely for setup guidance.
        let page = client.get(listing).header("Accept-Language", "en").header("Cache-Control", "no-cache")
            .send().await.context("Could not check the GitHub app's visibility")?;
        if page.status() == reqwest::StatusCode::NOT_FOUND { return Err(GitHubSetup::Missing.into()); }
        ensure!(page.status().is_success(), "GitHub could not confirm app visibility (HTTP {}). Try again.", page.status());
        let bytes = limited_body(page, 1024 * 1024).await?;
        let words = String::from_utf8_lossy(&bytes);
        if words.split_whitespace().collect::<Vec<_>>().join(" ").contains("Spindle Connector is a private GitHub App") {
            return Err(GitHubSetup::Private.into());
        }
        bail!("GitHub has a listing for Spindle Connector, but its API has not returned the registration. Choose Retry to check again.");
    }
    let app: GitHubApp = json(response).await?;
    app.verified_client_id()
}

#[derive(Serialize, Deserialize)]
pub(super) struct Credential {
    /// Opaque identity of this sign-in. Reconnecting gets a new identity.
    #[serde(default)]
    pub(super) connection: String,
    #[serde(default)]
    pub(super) permissions: Permissions,
    pub(super) access_token: String,
    pub(super) refresh_token: Option<String>,
    pub(super) expires: Option<i64>,
    pub(super) client_id: Option<String>,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: Option<String>,
    scope: Option<String>,
    refresh_token: Option<String>,
    expires_in: Option<u64>,
    error: Option<String>,
}

impl TokenResponse {
    fn verify_scopes(&self, requested: &str) -> Result<()> {
        if let Some(scopes) = &self.scope {
            let normalize = |scope: &str| {
                scope
                    .trim_start_matches("https://graph.microsoft.com/")
                    .to_owned()
            };
            let granted: Vec<_> = scopes.split_whitespace().map(normalize).collect();
            ensure!(
                requested
                    .split_whitespace()
                    .filter(|s| *s != "offline_access")
                    .all(|s| granted.contains(&normalize(s))),
                "Some selected permissions were declined. Choose the permissions you want and sign in again."
            );
        }
        Ok(())
    }

    fn credential(self, client_id: &str, prior_refresh: Option<String>) -> Result<Credential> {
        let access_token = self
            .access_token
            .filter(|token| {
                !token.is_empty() && token.len() <= 8192 && !token.chars().any(char::is_whitespace)
            })
            .context("The service returned no usable access credential. Sign in again.")?;
        let expires = self
            .expires_in
            .map(|age| crate::automation::now().saturating_add(age.min(i64::MAX as u64) as i64));
        Ok(Credential {
            connection: crate::sync::core::hex(&crate::vault::random::<16>()?),
            permissions: Permissions::default(),
            access_token,
            refresh_token: self
                .refresh_token
                .filter(|token| !token.is_empty())
                .or(prior_refresh),
            expires,
            client_id: Some(client_id.to_owned()),
        })
    }
}

#[derive(Deserialize)]
struct DeviceChallenge {
    device_code: String,
    user_code: String,
    expires_in: u64,
    interval: u64,
}

pub(crate) const DEVICE_URL: &str = GITHUB_DEVICE;

/// A refused token exchange while Spindle still has placeholder registration says so.
async fn publisher_hint(service: Service, response: Response) -> Result<Response> {
    if !response.status().is_success() && needs_publisher(service) {
        bail!("{}", PUBLISHER_NOTE);
    }
    Ok(response)
}

pub const PUBLISHER_NOTE: &str = "This Spindle build doesn't have its registration with the provider yet, so the provider refuses the sign-in. Whoever publishes Spindle sets it up once in Settings › Connectors › Publisher setup.";

async fn json<T: DeserializeOwned>(response: Response) -> Result<T> {
    ensure!(
        response.status().is_success(),
        "Sign-in service returned HTTP {}.",
        response.status()
    );
    let bytes = limited_body(response, 64 * 1024).await?;
    serde_json::from_slice(&bytes).map_err(|_| anyhow::anyhow!("Invalid sign-in response."))
}

async fn limited_body(mut response: Response, limit: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            bytes.len() + chunk.len() <= limit,
            "Sign-in response was too large."
        );
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn cancelled(cancel: &AtomicBool) -> Result<()> {
    ensure!(!cancel.load(Ordering::Acquire), "Sign-in cancelled.");
    Ok(())
}

async fn device_sign_in(
    app: Provider<'_>,
    http: &Client,
    client_id: &str,
    cancel: &AtomicBool,
    show_code: impl FnOnce(String),
    open_browser: impl FnOnce(&str),
) -> Result<Credential> {
    let response = http
        .post(app.authorize)
        .form(&[("client_id", client_id)])
        .header("Accept", "application/json")
        .send()
        .await?;
    let status = response.status();
    let bytes = limited_body(response, 64 * 1024).await?;
    let body = serde_json::from_slice::<serde_json::Value>(&bytes).ok();
    if body.as_ref().and_then(|v| v["error"].as_str()) == Some("device_flow_disabled") {
        return Err(GitHubSetup::DeviceFlow.into());
    }
    ensure!(status.is_success(), "GitHub could not start device authorization (HTTP {status}).");
    let body = body.context("Invalid GitHub device authorization response")?;
    if body.get("error").is_some() {
        bail!(
            "GitHub declined to start authorization. Check the connector's registered client ID."
        );
    }
    let challenge: DeviceChallenge =
        serde_json::from_value(body).context("GitHub returned an incomplete sign-in challenge")?;
    ensure!(
        !challenge.user_code.is_empty()
            && challenge.user_code.len() <= 32
            && challenge
                .user_code
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-'),
        "GitHub returned an invalid sign-in code."
    );
    cancelled(cancel)?;
    show_code(challenge.user_code);
    // The sign-in panel also has Open in case the browser cannot launch automatically.
    open_browser(DEVICE_URL);
    let deadline = Instant::now() + Duration::from_secs(challenge.expires_in.min(900));
    let mut interval = challenge.interval.clamp(5, 900);
    while Instant::now() < deadline {
        let next = (Instant::now() + Duration::from_secs(interval)).min(deadline);
        while Instant::now() < next {
            cancelled(cancel)?;
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        cancelled(cancel)?;
        if Instant::now() >= deadline {
            break;
        }
        let response = http
            .post(app.token)
            .header("Accept", "application/json")
            .form(&[
                ("client_id", client_id),
                ("device_code", &challenge.device_code),
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ])
            .send()
            .await?;
        let token: TokenResponse = json(response).await?;
        match token.error.as_deref() {
            Some("authorization_pending") => {}
            Some("slow_down") => interval = interval.saturating_add(5),
            Some("access_denied") => bail!("GitHub sign-in was declined."),
            Some("expired_token") => break,
            Some("device_flow_disabled") => return Err(GitHubSetup::DeviceFlow.into()),
            Some(_) => bail!(
                "GitHub could not complete sign-in. Check the app's device flow registration."
            ),
            None => return token.credential(client_id, None),
        }
    }
    bail!("GitHub sign-in timed out. Sign in again for a new code.")
}

fn authorization_url(
    service: Service,
    permissions: Permissions,
    client_id: &str,
    redirect: &str,
    state: &str,
    verifier: &str,
) -> Result<Url> {
    let app = provider(service);
    let challenge = URL_SAFE_NO_PAD.encode(ring::digest::digest(
        &ring::digest::SHA256,
        verifier.as_bytes(),
    ));
    let mut url = Url::parse(app.authorize)?;
    url.query_pairs_mut().extend_pairs([
        ("client_id", client_id),
        ("response_type", "code"),
        ("redirect_uri", redirect),
        ("scope", permissions.scope(service, app.scope).as_str()),
        ("state", state),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
    ]);
    match service {
        Service::Gmail | Service::GoogleDrive => url
            .query_pairs_mut()
            .append_pair("access_type", "offline")
            .append_pair("prompt", "consent select_account"),
        Service::Dropbox => url
            .query_pairs_mut()
            .append_pair("token_access_type", "offline"),
        _ => url
            .query_pairs_mut()
            .append_pair("prompt", "select_account"),
    };
    Ok(url)
}

fn callback_target(target: &str, state: &str) -> Option<Result<String>> {
    let query = target.strip_prefix(CALLBACK)?.strip_prefix('?')?;
    let url = Url::parse(&format!("http://127.0.0.1{CALLBACK}?{query}")).ok()?;
    let one = |name: &str| {
        let mut values = url
            .query_pairs()
            .filter_map(|(key, value)| (key == name).then_some(value));
        let value = values.next()?;
        values.next().is_none().then_some(value)
    };
    if one("state").as_deref() != Some(state) {
        return None;
    }
    if url.query_pairs().any(|(key, _)| key == "error") {
        return Some(Err(anyhow::anyhow!(
            "Sign-in was declined or the account could not grant access."
        )));
    }
    Some(
        one("code")
            .filter(|code| !code.is_empty())
            .map(|code| code.into_owned())
            .context("The browser returned no authorization code."),
    )
}

fn wait_callback(listener: TcpListener, state: &str, cancel: &AtomicBool) -> Result<String> {
    listener.set_nonblocking(true)?;
    let deadline = Instant::now() + Duration::from_secs(240);
    while Instant::now() < deadline {
        cancelled(cancel)?;
        let (mut stream, _) = match listener.accept() {
            Ok(connection) => connection,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(80));
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        stream.set_write_timeout(Some(Duration::from_secs(2)))?;
        let mut request = String::new();
        if BufReader::new((&stream).take(8192))
            .read_line(&mut request)
            .is_err()
        {
            continue;
        }
        let mut parts = request.split_ascii_whitespace();
        if parts.next() != Some("GET") {
            continue;
        }
        if let Some(result) = parts
            .next()
            .and_then(|target| callback_target(target, state))
        {
            let _ = stream.write_all(b"HTTP/1.0 200 OK\r\nContent-Type: text/plain\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\n\r\nReturn to Spindle to see the sign-in result.");
            return result;
        }
        let _ = stream.write_all(b"HTTP/1.0 400 Bad Request\r\nCache-Control: no-store\r\n\r\nUnrecognized sign-in attempt.");
    }
    bail!("Sign-in timed out. Open a new sign-in to try again.")
}

pub(super) async fn sign_in(
    service: Service,
    http: &Client,
    permissions: Permissions,
    cancel: &AtomicBool,
    show_code: impl FnOnce(String),
) -> Result<Credential> {
    if let Some(blocker) = sign_in_blocker(service) {
        bail!("{}", blocker.guidance());
    }
    let client_id = client_id(service).context("Spindle's sign-in registration is missing.")?;
    let client_id = client_id.as_ref();
    if service == Service::GitHub {
        return device_sign_in(
            provider(service),
            http,
            client_id,
            cancel,
            show_code,
            |url| {
                let _ = webbrowser::open(url);
            },
        )
        .await;
    }
    let app = provider(service);
    let listener =
        TcpListener::bind(("127.0.0.1", app.port)).context("Open the local sign-in callback")?;
    let redirect = format!(
        "http://{}:{}{CALLBACK}",
        app.host,
        listener.local_addr()?.port()
    );
    let state = URL_SAFE_NO_PAD.encode(crate::vault::random::<32>()?);
    let verifier = URL_SAFE_NO_PAD.encode(crate::vault::random::<48>()?);
    let url = authorization_url(
        service,
        permissions,
        client_id,
        &redirect,
        &state,
        &verifier,
    )?;
    webbrowser::open(url.as_str()).context("Open the system browser for sign-in")?;
    let code = wait_callback(listener, &state, cancel)?;
    cancelled(cancel)?;
    let secret = client_secret(service);
    let mut form = vec![
        ("client_id", client_id),
        ("grant_type", "authorization_code"),
        ("code", &code),
        ("redirect_uri", &redirect),
        ("code_verifier", &verifier),
    ];
    if let Some(secret) = &secret {
        form.push(("client_secret", secret));
    }
    let response = http.post(app.token).form(&form).send().await.map_err(anyhow::Error::from)?;
    let response = publisher_hint(service, response).await?;
    let token: TokenResponse = json(response).await?;
    token.verify_scopes(&permissions.scope(service, app.scope))?;
    token.credential(client_id, None)
}

pub(super) async fn refresh(
    service: Service,
    http: &Client,
    old: Credential,
) -> Result<Credential> {
    let client_id = old
        .client_id
        .as_deref()
        .context("Sign in again to renew this account.")?;
    let refresh = old
        .refresh_token
        .context("Sign in again to renew this account.")?;
    let response = http
        .post(provider(service).token)
        .header("Accept", "application/json")
        .form(&{
            let mut form = vec![
                ("client_id", client_id.to_owned()),
                ("grant_type", "refresh_token".to_owned()),
                ("refresh_token", refresh.clone()),
            ];
            if let Some(secret) = client_secret(service) {
                form.push(("client_secret", secret));
            }
            form
        })
        .send()
        .await?;
    let token: TokenResponse = json(response).await?;
    let mut renewed = token.credential(client_id, Some(refresh))?;
    renewed.permissions = old.permissions;
    renewed.connection = old.connection;
    Ok(renewed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spindle_ships_placeholder_registrations_that_still_open_sign_in() {
        let bundled: serde_json::Value = serde_json::from_str(BUNDLED_APPS).unwrap();
        for key in ["microsoft", "google", "dropbox"] {
            let app: PublisherApp = serde_json::from_value(bundled[key].clone()).unwrap();
            assert!(is_placeholder(&app.client_id), "{key}");
        }
        assert!(!is_placeholder("a1b2c3d4-0000-4000-8000-123456789abc"));
        assert!(!is_placeholder("123-abc.apps.googleusercontent.com"));
        // Sign-in goes to the provider's page rather than to publisher registration.
        if option_env!("SPINDLE_ONEDRIVE_CLIENT_ID").is_none() {
            assert!(sign_in_blocker(Service::OneDrive).is_none());
            assert!(sign_in_blocker(Service::Dropbox).is_none());
        }
        assert_eq!(publisher_key(Service::Outlook), Some("microsoft"));
        assert_eq!(publisher_key(Service::Gmail), Some("google"));
    }

    #[test]
    fn declined_mail_scope_does_not_enable_sending() {
        let token: TokenResponse =
            serde_json::from_value(serde_json::json!({"scope":"Mail.Read"})).unwrap();
        assert!(
            token
                .verify_scopes("https://graph.microsoft.com/Mail.Read offline_access")
                .is_ok()
        );
        assert!(
            token
                .verify_scopes(
                    "https://graph.microsoft.com/Mail.Read https://graph.microsoft.com/Mail.Send"
                )
                .is_err()
        );
    }

    #[tokio::test]
    async fn github_discovery_distinguishes_private_missing_and_unconfirmed_listings() {
        use axum::{Router, routing::get, http::StatusCode};
        let router = Router::new()
            .route("/api", get(|| async { StatusCode::NOT_FOUND }))
            .route("/private", get(|| async { "<p>Spindle Connector is a private\n      GitHub App.</p>" }))
            .route("/changed", get(|| async { "<p>GitHub listing</p>" }))
            .route("/busy", get(|| async { StatusCode::TOO_MANY_REQUESTS }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let client = Client::builder().no_proxy().build().unwrap();
        for (path, expected) in [("private", Some(GitHubSetup::Private)), ("absent", Some(GitHubSetup::Missing)),
            ("changed", None), ("busy", None)] {
            let error = github_registration(&client, &format!("{base}/api"), &format!("{base}/{path}")).await.unwrap_err();
            assert_eq!(error.downcast_ref::<GitHubSetup>().copied(), expected);
        }
        server.abort();
    }

    #[test]
    fn private_github_app_survives_restart_and_can_be_reset() -> Result<()> {
        const FIXTURE: &str = "SPINDLE_TEST_GITHUB_REGISTRATION";
        if let Ok(phase) = std::env::var(FIXTURE) {
            let app = GitHubRegistration { client_id: "Iv23fixtureClientId".into(), slug: "my-private-app".into() };
            if phase == "save" {
                assert!(local_github_app().is_none());
                let wrong = GitHubRegistration { client_id: "123456".into(), ..app.clone() };
                assert!(set_local_github_app(Some(wrong)).is_err());
                set_local_github_app(Some(app))?;
            }
            assert_eq!(client_id(Service::GitHub).as_deref(), Some("Iv23fixtureClientId"));
            assert!(sign_in_blocker(Service::GitHub).is_none());
            assert_eq!(github_install_url().unwrap().as_str(), "https://github.com/apps/my-private-app/installations/new");
            if phase == "reopen" {
                set_local_github_app(None)?;
                assert!(local_github_app().is_none());
                assert!(!GitHubRegistration::path().exists());
            }
            return Ok(());
        }
        let dir = tempfile::tempdir()?;
        for phase in ["save", "reopen"] {
            let run = std::process::Command::new(std::env::current_exe()?)
                .args(["--exact", "connectors::oauth::tests::private_github_app_survives_restart_and_can_be_reset"])
                .env("SPINDLE_DATA_DIR", dir.path()).env(FIXTURE, phase).output()?;
            ensure!(run.status.success() && String::from_utf8_lossy(&run.stdout).contains("1 passed"),
                "Private registration {phase} failed: {}", String::from_utf8_lossy(&run.stdout));
        }
        Ok(())
    }

    #[test]
    fn public_github_registration_is_bound_to_spindles_publisher_and_permissions() {
        let mut sample = serde_json::json!({
            "slug": GITHUB_APP_SLUG, "client_id": "Iv1.example",
            "owner": {"id": GITHUB_PUBLISHER}, "permissions": {"metadata": "read"}
        });
        let id = |app| {
            serde_json::from_value::<GitHubApp>(app)
                .unwrap()
                .verified_client_id()
        };
        assert_eq!(id(sample.clone()).unwrap(), "Iv1.example");
        sample["permissions"]["administration"] = "write".into();
        assert!(id(sample.clone()).is_err());
        sample["permissions"] = serde_json::json!({"metadata":"read"});
        sample["owner"]["id"] = 1.into();
        assert!(id(sample).is_err());
    }

    #[tokio::test]
    async fn github_device_consent_opens_github_and_uses_only_the_approved_grant() {
        use axum::{Json, Router, routing::post};
        let router = Router::new()
            .route("/disabled", post(|| async {
                (axum::http::StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"device_flow_disabled"})))
            }))
            .route(
                "/device",
                post(|body: String| async move {
                    assert_eq!(body, "client_id=local-test");
                    Json(serde_json::json!({
                        "user_code": "TEST-CODE", "device_code": "test-device",
                        "expires_in": 60, "interval": 5
                    }))
                }),
            )
            .route(
                "/token",
                post(|body: String| async move {
                    assert!(body.contains("device_code=test-device"));
                    Json(serde_json::json!({"access_token": "test-only", "expires_in": 60}))
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let authorize = format!("{origin}/device");
        let token = format!("{origin}/token");
        let endpoints = Provider {
            authorize: &authorize,
            token: &token,
            ..provider(Service::GitHub)
        };
        let http = Client::builder().no_proxy().build().unwrap();
        let cancel = AtomicBool::new(false);
        let disabled = format!("{origin}/disabled");
        let error = device_sign_in(Provider { authorize: &disabled, ..endpoints }, &http, "local-test",
            &cancel, |_| panic!("no code available"), |_| panic!("no consent page available")).await.err().unwrap();
        assert_eq!(error.downcast_ref::<GitHubSetup>(), Some(&GitHubSetup::DeviceFlow));
        let mut displayed = String::new();
        let mut opened = String::new();
        let grant = device_sign_in(
            endpoints,
            &http,
            "local-test",
            &cancel,
            |code| displayed = code,
            |url| opened = url.to_owned(),
        )
        .await
        .unwrap();
        assert_eq!(opened, "https://github.com/login/device");
        assert_eq!(displayed, "TEST-CODE");
        assert_eq!(grant.access_token, "test-only");
        let stopped = device_sign_in(
            endpoints,
            &http,
            "local-test",
            &cancel,
            |_| {},
            |_| cancel.store(true, Ordering::Release),
        )
        .await;
        assert!(stopped.err().unwrap().to_string().contains("cancelled"));
        server.abort();
    }

    #[test]
    fn callback_requires_one_matching_state_and_one_code() {
        for target in [
            "/other?state=expected&code=x",
            "/spindle/connect?state=bad&code=x",
            "/spindle/connect?state=expected&state=expected&code=x",
        ] {
            assert!(callback_target(target, "expected").is_none());
        }
        assert!(
            callback_target("/spindle/connect?state=expected&code=x&code=y", "expected")
                .unwrap()
                .is_err()
        );
        assert!(
            callback_target(
                "/spindle/connect?state=expected&error=access_denied",
                "expected"
            )
            .unwrap()
            .is_err()
        );
        assert_eq!(
            callback_target("/spindle/connect?state=expected&code=x%2By", "expected")
                .unwrap()
                .unwrap(),
            "x+y"
        );
    }

    #[test]
    fn browser_consent_keeps_the_verifier_local_and_asks_for_read_access() {
        for service in [
            Service::OneDrive,
            Service::Gmail,
            Service::GoogleDrive,
            Service::Dropbox,
        ] {
            let address = authorization_url(
                service,
                Permissions::default(),
                "public-id",
                "http://127.0.0.1/spindle/connect",
                "sample-state",
                "sample-verifier",
            )
            .unwrap();
            let pairs: std::collections::HashMap<_, _> = address.query_pairs().collect();
            assert_eq!(address.scheme(), "https");
            assert_eq!(pairs["scope"], provider(service).scope);
            assert_eq!(pairs["code_challenge_method"], "S256");
            assert_eq!(pairs["state"], "sample-state");
            assert!(!address.as_str().contains("sample-verifier"));
        }
    }
}
