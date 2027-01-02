//! One explicitly armed HTTPS check. The tool argument contains only a marker.
//! No provider key, secret, response body or credential header goes through the engine.
use super::Spec;
use anyhow::{Context, Result, ensure};
use reqwest::header::{AUTHORIZATION, HeaderName, HeaderValue};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

const MARKER: &str = "X-Spindle-Credential";
const TTL: Duration = Duration::from_secs(300);
static SLOT: Mutex<Option<Grant>> = Mutex::new(None);

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    #[default]
    Bearer,
    Basic,
    ApiKey,
}

pub(crate) fn validate(spec: &Spec) -> Result<bool> {
    let Some((_, marker)) = spec
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(MARKER))
    else {
        return Ok(false);
    };
    let url = spec.url()?;
    ensure!(
        marker == "once"
            && spec.headers.len() == 1
            && spec.method()? == reqwest::Method::GET
            && url.scheme() == "https"
            && url.fragment().is_none()
            && url.query().is_none()
            && spec.save.is_none()
            && spec.body.is_none(),
        "One-use credentials require a plain HTTPS GET, no query, body, other headers or file output."
    );
    Ok(true)
}

struct Grant {
    model: String,
    chat: u64,
    url: reqwest::Url,
    deadline: Instant,
    name: HeaderName,
    value: Zeroizing<String>,
}
impl Grant {
    fn new(
        chat: u64,
        model: &str,
        url: &str,
        kind: Kind,
        username: &str,
        secret: &str,
    ) -> Result<Self> {
        use base64::Engine;
        ensure!(
            !model.is_empty(),
            "Choose a model in this conversation first."
        );
        let spec = Spec {
            url: url.trim().into(),
            method: "GET".into(),
            body: None,
            save: None,
            headers: [(MARKER.to_owned(), "once".to_owned())].into(),
        };
        validate(&spec)?;
        let url = spec.url()?;
        ensure!(
            !secret.is_empty() && secret.len() <= 4096 && !secret.contains(['\r', '\n']),
            "Enter a credential of up to 4096 bytes on one line."
        );
        let (name, value) = match kind {
            Kind::Bearer => (AUTHORIZATION, Zeroizing::new(format!("Bearer {secret}"))),
            Kind::ApiKey => (
                HeaderName::from_static("x-api-key"),
                Zeroizing::new(secret.to_string()),
            ),
            Kind::Basic => {
                ensure!(
                    !username.is_empty() && !username.contains([':', '\r', '\n']),
                    "Enter a username without a colon."
                );
                let pair = Zeroizing::new(format!("{username}:{secret}"));
                let mut encoded = Zeroizing::new(String::from("Basic "));
                base64::engine::general_purpose::STANDARD
                    .encode_string(pair.as_bytes(), &mut encoded);
                (AUTHORIZATION, encoded)
            }
        };
        ensure!(
            HeaderValue::from_bytes(value.as_bytes()).is_ok(),
            "Invalid credential format."
        );
        Ok(Self {
            model: model.to_owned(),
            chat,
            url,
            name,
            value,
            deadline: Instant::now() + TTL,
        })
    }
}

pub(crate) fn arm(
    chat: u64,
    model: &str,
    url: &str,
    kind: Kind,
    username: &str,
    secret: &str,
) -> Result<()> {
    let grant = Grant::new(chat, model, url, kind, username, secret)?;
    *SLOT.lock().unwrap() = Some(grant);
    Ok(())
}
pub(crate) fn revoke() {
    SLOT.lock().unwrap().take();
}
pub(crate) fn expire() {
    let mut slot = SLOT.lock().unwrap();
    if slot.as_ref().is_some_and(|g| g.deadline <= Instant::now()) {
        slot.take();
    }
}
pub(crate) fn active() -> Option<String> {
    let mut slot = SLOT.lock().unwrap();
    if slot.as_ref()?.deadline <= Instant::now() {
        slot.take();
        return None;
    }
    let g = slot.as_ref()?;
    Some(format!(
        "Chat #{} · {} · GET {} · {}s left",
        g.chat,
        g.model,
        g.url,
        g.deadline
            .saturating_duration_since(Instant::now())
            .as_secs()
    ))
}

fn consume(
    slot: &mut Option<Grant>,
    spec: &Spec,
    chat: u64,
    model: &str,
) -> Result<(HeaderName, HeaderValue)> {
    ensure!(validate(spec)?, "Missing one-use credential marker.");
    let url = spec.url()?;
    let denied = "No matching one-use credential. Ask the user to check Model privacy. Never request secrets in chat.";
    if slot.as_ref().is_some_and(|g| g.deadline <= Instant::now()) {
        slot.take();
    }
    let g = slot.as_ref().context(denied)?;
    ensure!(
        g.chat == chat && g.model == model && g.url == url,
        "{denied}"
    );
    let g = slot.take().context(denied)?;
    let mut value = HeaderValue::from_bytes(g.value.as_bytes())?;
    value.set_sensitive(true);
    Ok((g.name, value))
}

pub(super) fn take(spec: &Spec, chat: u64, model: &str) -> Result<(HeaderName, HeaderValue)> {
    consume(&mut SLOT.lock().unwrap(), spec, chat, model)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn privacy_credential_only_once_on_exact_approved_destination() -> Result<()> {
        let url = "https://example.invalid/check";
        let spec: Spec = serde_json::from_value(
            serde_json::json!({"url":url, "headers":{"X-Spindle-Credential":"once"}}),
        )?;
        for kind in [Kind::Basic, Kind::Bearer, Kind::ApiKey] {
            let mut slot = Some(Grant::new(5, "m", url, kind, "test", "dummy-value")?);
            for bad in [
                "http://example.invalid/check",
                "https://other.invalid/check",
                "https://example.invalid/other",
                "https://example.invalid/check?leak=1",
            ] {
                let mut s = spec.clone();
                s.url = bad.into();
                assert!(consume(&mut slot, &s, 5, "m").is_err());
            }
            let mut bad = spec.clone();
            bad.save = Some("response".into());
            assert!(consume(&mut slot, &bad, 5, "m").is_err());
            bad = spec.clone();
            bad.headers.insert("Cookie".into(), "x".into());
            assert!(consume(&mut slot, &bad, 5, "m").is_err());
            assert!(consume(&mut slot, &spec, 6, "m").is_err());
            assert!(consume(&mut slot, &spec, 5, "other").is_err());
            let (header, value) = consume(&mut slot, &spec, 5, "m")?;
            assert!(value.is_sensitive());
            assert!(!spec.preview()?.contains("dummy-value"));
            assert!(!serde_json::to_string(&spec)?.contains("dummy-value"));
            match kind {
                Kind::Bearer => assert_eq!(value, "Bearer dummy-value"),
                Kind::Basic => assert_eq!(value, "Basic dGVzdDpkdW1teS12YWx1ZQ=="),
                Kind::ApiKey => {
                    assert_eq!(header, "x-api-key");
                    assert_eq!(value, "dummy-value");
                }
            }
            assert!(consume(&mut slot, &spec, 5, "m").is_err());
        }
        let mut expired = Grant::new(5, "m", url, Kind::Bearer, "", "fake")?;
        expired.deadline = Instant::now();
        let mut slot = Some(expired);
        assert!(consume(&mut slot, &spec, 5, "m").is_err() && slot.is_none());
        Ok(())
    }
}
