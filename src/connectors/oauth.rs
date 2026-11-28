//! Browser consent for Spindle's registered public clients.
use super::Service;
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

#[derive(Clone, Copy)]
struct Provider {
    authorize: &'static str,
    token: &'static str,
    scope: &'static str,
    host: &'static str,
    port: u16,
}

fn provider(service: Service) -> Provider {
    match service {
        Service::OneDrive => Provider {
            authorize: "https://login.microsoftonline.com/common/oauth2/v2.0/authorize",
            token: "https://login.microsoftonline.com/common/oauth2/v2.0/token",
            scope: "https://graph.microsoft.com/Files.Read offline_access",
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
                "https://www.googleapis.com/auth/drive.metadata.readonly"
            },
            host: "127.0.0.1",
            port: 0,
        },
        Service::Dropbox => Provider {
            authorize: "https://www.dropbox.com/oauth2/authorize",
            token: "https://api.dropboxapi.com/oauth2/token",
            scope: "files.metadata.read",
            host: "localhost",
            port: 51487,
        },
    }
}

fn client_id(service: Service) -> Option<&'static str> {
    match service {
        Service::OneDrive => option_env!("SPINDLE_ONEDRIVE_CLIENT_ID"),
        Service::GitHub => option_env!("SPINDLE_GITHUB_CONNECTOR_CLIENT_ID"),
        Service::Gmail => option_env!("SPINDLE_GMAIL_DESKTOP_CLIENT_ID"),
        Service::GoogleDrive => option_env!("SPINDLE_GOOGLE_DRIVE_DESKTOP_CLIENT_ID"),
        Service::Dropbox => option_env!("SPINDLE_DROPBOX_CLIENT_ID"),
    }
    .map(str::trim)
    .filter(|id| !id.is_empty())
}

pub(super) fn unavailable(service: Service) -> Option<&'static str> {
    if cfg!(target_os = "android") && matches!(service, Service::Gmail | Service::GoogleDrive) {
        Some("Google account sign-in is available in the desktop app when configured.")
    } else if client_id(service).is_none() {
        Some("This build has no sign-in registration for this service.")
    } else {
        None
    }
}

pub(super) fn github_install_url() -> Option<Url> {
    let slug = option_env!("SPINDLE_GITHUB_CONNECTOR_SLUG")?.trim();
    if slug.is_empty() || !slug.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-') {
        return None;
    }
    Url::parse(&format!("https://github.com/apps/{slug}/installations/new")).ok()
}

#[derive(Serialize, Deserialize)]
pub(super) struct Credential {
    pub(super) access_token: String,
    pub(super) refresh_token: Option<String>,
    pub(super) expires: Option<i64>,
    pub(super) client_id: Option<String>,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: Option<String>,
    refresh_token: Option<String>,
    expires_in: Option<u64>,
    error: Option<String>,
}

impl TokenResponse {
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

async fn json<T: DeserializeOwned>(mut response: Response) -> Result<T> {
    ensure!(
        response.status().is_success(),
        "Sign-in service returned HTTP {}.",
        response.status()
    );
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            bytes.len() + chunk.len() <= 64 * 1024,
            "Sign-in response was too large."
        );
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| anyhow::anyhow!("Invalid sign-in response."))
}

fn cancelled(cancel: &AtomicBool) -> Result<()> {
    ensure!(!cancel.load(Ordering::Acquire), "Sign-in cancelled.");
    Ok(())
}

async fn device_sign_in(
    http: &Client,
    client_id: &str,
    cancel: &AtomicBool,
    show_code: impl FnOnce(String),
) -> Result<Credential> {
    let app = provider(Service::GitHub);
    let response = http
        .post(app.authorize)
        .form(&[("client_id", client_id), ("scope", "offline_access")])
        .header("Accept", "application/json")
        .send()
        .await?;
    let challenge: DeviceChallenge = json(response).await?;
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
    let _ = webbrowser::open(DEVICE_URL);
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
        ("scope", app.scope),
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
    cancel: &AtomicBool,
    show_code: impl FnOnce(String),
) -> Result<Credential> {
    if let Some(reason) = unavailable(service) {
        bail!("{reason}");
    }
    let client_id = client_id(service).context("Spindle's sign-in registration is missing.")?;
    if service == Service::GitHub {
        return device_sign_in(http, client_id, cancel, show_code).await;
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
    let url = authorization_url(service, client_id, &redirect, &state, &verifier)?;
    webbrowser::open(url.as_str()).context("Open the system browser for sign-in")?;
    let code = wait_callback(listener, &state, cancel)?;
    cancelled(cancel)?;
    let response = http
        .post(app.token)
        .form(&[
            ("client_id", client_id),
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("redirect_uri", &redirect),
            ("code_verifier", &verifier),
        ])
        .send()
        .await?;
    let token: TokenResponse = json(response).await?;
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
        .form(&[
            ("client_id", client_id),
            ("grant_type", "refresh_token"),
            ("refresh_token", &refresh),
        ])
        .send()
        .await?;
    let token: TokenResponse = json(response).await?;
    token.credential(client_id, Some(refresh))
}

#[cfg(test)]
mod tests {
    use super::*;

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
