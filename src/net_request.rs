//! `http_request`: a request Spindle makes for the model to a server outside the sandbox,
//! such as an API on the local network (ComfyUI, a home server) or a public web API.
//!
//! Code in the sandbox has no network. Instead the model asks Spindle, the user approves the
//! server (its origin: scheme, host and port) once, for the conversation or for the project,
//! and Spindle makes the request, pinned to the addresses it checked. Redirects are reported,
//! not followed, so an approved server can't send the request somewhere else.

use anyhow::{Context, Result, ensure};
use reqwest::{Method, Url};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub(crate) mod credential;

/// The most request body Spindle sends.
pub const MAX_BODY: usize = 1 << 20;
/// The most response Spindle reads.
pub const MAX_RESPONSE: usize = 16 << 20;
/// The most response text returned to the model.
const MAX_TEXT: usize = 12_000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Spec {
    #[serde(default = "get")]
    pub method: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    /// JSON (an object or array) is sent as application/json; a string as text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<serde_json::Value>,
    /// Save the response body to this file in the working folder (for images and other files).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub save: Option<String>,
}

fn get() -> String {
    "GET".into()
}

/// Headers the model may not set: Spindle owns these, or they'd carry the user's secrets
/// somewhere they weren't meant for.
const RESERVED: &[&str] = &[
    "host", "content-length", "transfer-encoding", "connection", "upgrade", "proxy-authorization",
    "cookie", "te", "trailer", "keep-alive",
];

impl Spec {
    pub fn method(&self) -> Result<Method> {
        let m = self.method.trim().to_ascii_uppercase();
        ensure!(
            matches!(m.as_str(), "GET" | "HEAD" | "POST" | "PUT" | "PATCH" | "DELETE" | "OPTIONS"),
            "Use GET, HEAD, POST, PUT, PATCH, DELETE or OPTIONS"
        );
        Ok(Method::from_bytes(m.as_bytes())?)
    }

    pub fn url(&self) -> Result<Url> {
        let value = self.url.trim();
        ensure!(value.len() <= 4096, "The URL is too long");
        let url = Url::parse(value).context("Use a complete URL, such as http://image-server:8188/system_stats")?;
        ensure!(
            matches!(url.scheme(), "http" | "https") && url.host_str().is_some_and(|h| !h.is_empty()),
            "Use an HTTP or HTTPS URL with a host name"
        );
        ensure!(
            url.username().is_empty() && url.password().is_none(),
            "Leave credentials out of the URL"
        );
        Ok(url)
    }

    /// The server this reaches, with its explicit port.
    pub fn origin(&self) -> Result<String> {
        origin(&self.url()?)
    }

    /// Check everything that can be checked before asking the user.
    pub fn validate(&self) -> Result<()> {
        credential::validate(self)?;
        self.method()?;
        self.url()?;
        ensure!(self.headers.len() <= 32, "Send at most 32 headers");
        for (name, value) in &self.headers {
            ensure!(
                !name.is_empty() && name.len() <= 128 && name.bytes().all(|b| b.is_ascii_graphic() && b != b':'),
                "Header names are letters, digits and dashes"
            );
            ensure!(!RESERVED.contains(&name.to_ascii_lowercase().as_str()), "Spindle sets the {name} header itself");
            ensure!(value.len() <= 8192 && !value.contains(['\r', '\n']), "Header values are one line");
        }
        ensure!(self.body_bytes()?.map_or(0, |b| b.1.len()) <= MAX_BODY, "Send a body up to 1 MB");
        if let Some(save) = &self.save {
            ensure!(!save.trim().is_empty(), "Name the file to save");
        }
        Ok(())
    }

    fn body_bytes(&self) -> Result<Option<(&'static str, Vec<u8>)>> {
        Ok(match &self.body {
            None | Some(serde_json::Value::Null) => None,
            Some(serde_json::Value::String(s)) => Some(("text/plain; charset=utf-8", s.as_bytes().to_vec())),
            Some(v) => Some(("application/json", serde_json::to_vec(v)?)),
        })
    }

    /// What the user approves.
    pub fn preview(&self) -> Result<String> {
        let url = self.url()?;
        let mut text = format!(
            "Spindle will make this request for the model, outside the sandbox:\n{} {}\nServer: {}",
            self.method()?,
            url,
            origin(&url)?
        );
        if credential::validate(self)? {
            text.push_str("\nUses a one-use credential armed in Model privacy for this exact URL. Only the HTTP status code goes back to the model.");
            return Ok(text);
        }
        if !self.headers.is_empty() {
            text.push_str("\nHeaders: ");
            text.push_str(
                &self
                    .headers
                    .keys()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    .join(", "),
            );
        }
        if let Some((_, body)) = self.body_bytes()? {
            let shown = String::from_utf8_lossy(&body);
            let excerpt: String = shown.chars().take(1500).collect();
            text.push_str(&format!("\n\nBody ({} bytes):\n{excerpt}", body.len()));
            if shown.chars().count() > 1500 {
                text.push('…');
            }
        }
        if let Some(save) = &self.save {
            text.push_str(&format!("\n\nThe response is saved as {save} in the working folder."));
        }
        text.push_str("\n\nThe reply goes to the model. Approving for the conversation or project covers later requests to this server only.");
        Ok(text)
    }
}

pub fn origin(url: &Url) -> Result<String> {
    let host = url.host_str().context("The URL has no host")?.to_ascii_lowercase();
    let port = url.port_or_known_default().context("The URL has no port")?;
    Ok(format!("{}://{host}:{port}", url.scheme()))
}

/// The policy target for a server: a path no file ever has, so a grant for it covers only
/// that server, and never a folder.
pub fn target(spec: &Spec) -> Result<PathBuf> {
    let url = spec.url()?;
    let host = url.host_str().context("The URL has no host")?.to_ascii_lowercase();
    let port = url.port_or_known_default().context("The URL has no port")?;
    Ok(PathBuf::from("network").join(url.scheme()).join(host.replace(':', "_")).join(port.to_string()))
}

/// Where a `save` lands: inside the working folder, never Spindle's or git's own files.
pub fn save_path(root: &Path, save: &str) -> Result<PathBuf> {
    let relative = Path::new(save.trim());
    ensure!(
        relative.is_relative()
            && relative.components().all(|c| matches!(c, std::path::Component::Normal(_)))
            && relative.file_name().is_some(),
        "Save to a file name inside the working folder, such as images/cat.png"
    );
    let path = root.join(relative);
    ensure!(!crate::policy::protected(&path), "That location is protected");
    Ok(path)
}

/// Make the approved request. `root` is the working folder, for `save`.
#[cfg(test)]
async fn run(spec: &Spec, root: &Path, cancel: &std::sync::atomic::AtomicBool) -> Result<String> {
    run_for(spec, root, cancel, 0, "").await
}

pub async fn run_for(spec: &Spec, root: &Path, cancel: &std::sync::atomic::AtomicBool, chat: u64, model: &str) -> Result<String> {
    spec.validate()?;
    let authenticated = credential::validate(spec)?;
    let url = spec.url()?;
    let method = spec.method()?;
    let host = url.host_str().context("The URL has no host")?.trim_matches(['[', ']']).to_owned();
    let port = url.port_or_known_default().context("The URL has no port")?;
    // Resolve once and pin: the request goes to the addresses resolved now.
    let addresses: Vec<std::net::SocketAddr> = tokio::time::timeout(
        Duration::from_secs(10),
        tokio::net::lookup_host((host.as_str(), port)),
    )
    .await
    .with_context(|| format!("Looking up {host} took too long"))?
    .with_context(|| format!("Couldn't find {host} on the network"))?
    .collect();
    ensure!(!addresses.is_empty(), "{host} has no network address");
    let mut client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(120))
        .user_agent(concat!("Spindle/", env!("CARGO_PKG_VERSION")));
    if host.parse::<std::net::IpAddr>().is_err() {
        client = client.resolve_to_addrs(&host, &addresses);
    }
    if authenticated { client = client.no_proxy(); }
    let client = client.build()?;
    let mut request = client.request(method.clone(), url.clone());
    if authenticated {
        ensure!(!cancel.load(std::sync::atomic::Ordering::Relaxed), "Request stopped");
        let (name, value) = credential::take(spec, chat, model)?;
        request = request.header(name, value);
    } else {
        for (name, value) in &spec.headers {
            request = request.header(name.as_str(), value.as_str());
        }
    }
    if let Some((kind, body)) = spec.body_bytes()? {
        if !spec.headers.keys().any(|k| k.eq_ignore_ascii_case("content-type")) {
            request = request.header("content-type", kind);
        }
        request = request.body(body);
    }
    let send = request.send();
    tokio::pin!(send);
    let mut response = loop {
        tokio::select! {
            r = &mut send => break r.map_err(|e| if authenticated {
                anyhow::anyhow!("The authenticated HTTPS check failed. The credential was consumed.")
            } else { anyhow::anyhow!(describe(&e, &host, port)) })?,
            _ = tokio::time::sleep(Duration::from_millis(200)) => {
                ensure!(!cancel.load(std::sync::atomic::Ordering::Relaxed), "Request stopped");
            }
        }
    };
    let status = response.status();
    if authenticated {
        return Ok(format!("Authenticated HTTPS check · HTTP {}", status.as_u16()));
    }
    let kind = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_owned();
    let location = response
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(!cancel.load(std::sync::atomic::Ordering::Relaxed), "Request stopped");
        ensure!(bytes.len() + chunk.len() <= MAX_RESPONSE, "The reply is larger than 16 MB");
        bytes.extend_from_slice(&chunk);
    }
    let mut out = format!(
        "{} {} → {} {}",
        method,
        url,
        status.as_u16(),
        status.canonical_reason().unwrap_or("")
    );
    if !kind.is_empty() {
        out.push_str(&format!("\nContent-Type: {kind}"));
    }
    if let Some(location) = location {
        out.push_str(&format!(
            "\nRedirects to {location} (not followed; request that URL if it's on an approved server)"
        ));
    }
    if let Some(save) = &spec.save {
        let path = save_path(root, save)?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        ensure!(status.is_success(), "{out}\nNot saved: the server answered with an error.\n{}", text(&bytes, &kind));
        std::fs::write(&path, &bytes)?;
        out.push_str(&format!("\nSaved {} bytes as {save}", bytes.len()));
        return Ok(out);
    }
    out.push_str(&format!("\n{} bytes", bytes.len()));
    if !bytes.is_empty() {
        out.push_str("\n\n");
        out.push_str(&text(&bytes, &kind));
    }
    Ok(out)
}

/// The response for the model: JSON compactly pretty-printed, text as is, binary described.
fn text(bytes: &[u8], kind: &str) -> String {
    let textual = kind.is_empty()
        || kind.starts_with("text/")
        || kind.contains("json")
        || kind.contains("xml")
        || kind.contains("javascript");
    let Ok(s) = std::str::from_utf8(bytes).map_err(|_| ()).and_then(|s| if textual { Ok(s) } else { Err(()) }) else {
        return format!(
            "(binary {}, {} bytes: request it again with \"save\" to keep it as a file)",
            if kind.is_empty() { "data" } else { kind },
            bytes.len()
        );
    };
    let shown = match serde_json::from_str::<serde_json::Value>(s) {
        Ok(v) => serde_json::to_string_pretty(&v).unwrap_or_else(|_| s.to_owned()),
        Err(_) => s.to_owned(),
    };
    if shown.chars().count() <= MAX_TEXT {
        return shown;
    }
    let mut cut: String = shown.chars().take(MAX_TEXT).collect();
    cut.push_str(&format!(
        "\n… ({} more characters not shown; save it to a file and read it in parts)",
        shown.chars().count() - MAX_TEXT
    ));
    cut
}

fn describe(e: &reqwest::Error, host: &str, port: u16) -> String {
    if e.is_connect() {
        format!("Couldn't connect to {host}:{port}: nothing answered, or it refused. Check the server is running and reachable from this device.")
    } else if e.is_timeout() {
        format!("{host}:{port} didn't answer in time")
    } else {
        format!("The request to {host}:{port} failed: {e}")
    }
}

/// Turn a misnamed call (fetch, curl, api_request…) into an `http_request`.
pub fn alias(name: &str) -> bool {
    matches!(
        name,
        "http_request" | "http" | "fetch" | "curl" | "api_request" | "request" | "http_get" | "http_post" | "rest"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(v: serde_json::Value) -> Spec {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn a_request_names_one_server_and_keeps_secrets_out() {
        let s = spec(serde_json::json!({"url": "http://Image-Server:8188/system_stats"}));
        assert_eq!(s.method().unwrap(), Method::GET);
        assert_eq!(s.origin().unwrap(), "http://image-server:8188");
        assert_eq!(target(&s).unwrap(), PathBuf::from("network/http/image-server/8188"));
        let https = spec(serde_json::json!({"url": "https://api.example.com/v1/x"}));
        assert_eq!(https.origin().unwrap(), "https://api.example.com:443");
        assert!(spec(serde_json::json!({"url": "http://u:p@host/"})).validate().is_err());
        assert!(spec(serde_json::json!({"url": "file:///etc/passwd"})).validate().is_err());
        assert!(spec(serde_json::json!({"url": "http://h/", "method": "CONNECT"})).validate().is_err());
        assert!(spec(serde_json::json!({"url": "http://h/", "headers": {"Host": "x"}})).validate().is_err());
        assert!(spec(serde_json::json!({"url": "http://h/", "headers": {"X-A": "a\r\nB: c"}})).validate().is_err());
        let post = spec(serde_json::json!({"url": "http://h:8188/prompt", "method": "post", "body": {"prompt": {}}}));
        post.validate().unwrap();
        assert!(post.preview().unwrap().contains("POST http://h:8188/prompt"));
        let root = Path::new("/w");
        assert_eq!(save_path(root, "out/a.png").unwrap(), PathBuf::from("/w/out/a.png"));
        assert!(save_path(root, "../a.png").is_err());
        assert!(save_path(root, "/etc/a").is_err());
        assert!(save_path(root, ".git/config").is_err());
    }

    #[tokio::test]
    async fn spindle_makes_the_request_and_saves_files() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            for _ in 0..3 {
                let (mut s, _) = listener.accept().await.unwrap();
                let mut buf = vec![0; 4096];
                let n = s.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let reply = if req.starts_with("POST /prompt") {
                    assert!(req.contains("application/json"));
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 20\r\n\r\n{\"prompt_id\":\"abc1\"}".to_string()
                } else if req.starts_with("GET /view") {
                    "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: 4\r\n\r\n\u{1}PNG".to_string()
                } else {
                    "HTTP/1.1 302 Found\r\nLocation: http://elsewhere/\r\nContent-Length: 0\r\n\r\n".to_string()
                };
                s.write_all(reply.as_bytes()).await.unwrap();
            }
        });
        let dir = std::env::temp_dir().join(format!("spindle-net-{port}"));
        std::fs::create_dir_all(&dir).unwrap();
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let post = spec(serde_json::json!({"url": format!("http://127.0.0.1:{port}/prompt"), "method": "POST", "body": {"prompt": {}}}));
        let out = run(&post, &dir, &cancel).await.unwrap();
        assert!(out.contains("200") && out.contains("\"prompt_id\": \"abc1\""), "{out}");
        let view = spec(serde_json::json!({"url": format!("http://127.0.0.1:{port}/view?filename=a.png"), "save": "images/a.png"}));
        let out = run(&view, &dir, &cancel).await.unwrap();
        assert!(out.contains("Saved 4 bytes"), "{out}");
        assert_eq!(std::fs::read(dir.join("images/a.png")).unwrap().len(), 4);
        let moved = spec(serde_json::json!({"url": format!("http://localhost:{port}/old")}));
        let out = run(&moved, &dir, &cancel).await.unwrap();
        assert!(out.contains("not followed"), "{out}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
