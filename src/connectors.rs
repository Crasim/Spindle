//! Explicit, read-only account connections. Credentials stay in the device vault.
use anyhow::{Context, Result, bail, ensure};
use reqwest::{Client, Response, Url};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    io::Write,
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

pub mod account;
pub mod github;
mod oauth;
pub use account::Permissions;
use oauth::Credential;
pub(crate) use oauth::{DEVICE_URL, GitHubSetup, discover_github_registration};
pub(crate) use oauth::{GitHubRegistration, local_github_app, set_local_github_app};
pub(crate) use oauth::{PUBLISHER_NOTE, PublisherApp, needs_publisher, publisher_apps, save_publisher_app};

static CREDENTIAL_LOCKS: [tokio::sync::Mutex<()>; 7] =
    [const { tokio::sync::Mutex::const_new(()) }; 7];

fn http() -> Result<Client> {
    Ok(Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(15))
        .user_agent("Spindle Connector")
        .build()?)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Service {
    #[default]
    #[serde(rename = "onedrive")]
    OneDrive,
    #[serde(rename = "github")]
    GitHub,
    Gmail,
    GoogleDrive,
    Dropbox,
    Box,
    Outlook,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SignInBlocker {
    PublisherSetup,
    DesktopRequired,
}

impl SignInBlocker {
    pub fn title(self) -> &'static str {
        match self {
            Self::PublisherSetup => "Publisher registration required",
            Self::DesktopRequired => "Sign in on desktop",
        }
    }

    pub fn guidance(self) -> &'static str {
        match self {
            Self::PublisherSetup => "Open Settings › Connectors › Set up to register Spindle with the provider.",
            Self::DesktopRequired => "Sign in to this connector on Windows or Linux.",
        }
    }
}

impl Service {
    pub const ALL: [Self; 7] = [
        Self::OneDrive,
        Self::GitHub,
        Self::Gmail,
        Self::GoogleDrive,
        Self::Dropbox,
        Self::Box,
        Self::Outlook,
    ];
    pub fn id(self) -> &'static str {
        match self {
            Self::OneDrive => "onedrive",
            Self::GitHub => "github",
            Self::Gmail => "gmail",
            Self::GoogleDrive => "google_drive",
            Self::Dropbox => "dropbox",
            Self::Box => "box",
            Self::Outlook => "outlook",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::OneDrive => "OneDrive",
            Self::GitHub => "GitHub",
            Self::Gmail => "Gmail",
            Self::GoogleDrive => "Google Drive",
            Self::Dropbox => "Dropbox",
            Self::Box => "Box",
            Self::Outlook => "Outlook",
        }
    }
    pub fn scope(self) -> &'static str {
        match self {
            Self::OneDrive | Self::GoogleDrive | Self::Dropbox | Self::Box => {
                "Connect your files. Choose editing access in Manage."
            }
            Self::GitHub => "Work on the GitHub repositories you select.",
            Self::Gmail | Self::Outlook => "Connect your inbox. Choose mail permissions in Manage.",
        }
    }
    pub fn sign_in_blocker(self) -> Option<SignInBlocker> {
        oauth::sign_in_blocker(self)
    }
    pub fn registration_url(self) -> &'static str {
        match self {
            Self::GitHub => include_str!("../assets/github-app-registration.txt").trim(),
            Self::OneDrive | Self::Outlook => "https://portal.azure.com/#view/Microsoft_AAD_RegisteredApps/CreateApplicationBlade/isMSAApp~/false",
            Self::Gmail | Self::GoogleDrive => "https://console.cloud.google.com/auth/clients/create",
            Self::Dropbox => "https://www.dropbox.com/developers/apps/create",
            Self::Box => "https://app.box.com/developers/console",
        }
    }
    pub fn installation_url(self) -> Option<Url> {
        if self == Self::GitHub {
            oauth::github_install_url()
        } else {
            None
        }
    }
    fn lock(self) -> &'static tokio::sync::Mutex<()> {
        &CREDENTIAL_LOCKS[self as usize]
    }
    fn credential(self) -> PathBuf {
        crate::runtime::data_dir()
            .join("connectors")
            .join(format!("{}.bin", self.id()))
    }
    pub fn connected(self) -> bool {
        self.credential().is_file()
    }
    pub async fn disconnect(self) -> Result<()> {
        let _guard = self.lock().lock().await;
        let oauth = self.load().ok().filter(|saved| saved.client_id.is_some());
        match std::fs::remove_file(self.credential()) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
        }
        if matches!(self, Self::Gmail | Self::GoogleDrive)
            && let Some(saved) = oauth
        {
            let credential = saved.refresh_token.unwrap_or(saved.access_token);
            let revoked = http()?
                .post("https://oauth2.googleapis.com/revoke")
                .form(&[("token", credential)])
                .send()
                .await;
            ensure!(
                revoked.is_ok_and(|response| response.status().is_success()),
                "Disconnected on this device. Review the remaining grant in your Google Account permissions."
            );
        }
        Ok(())
    }
    pub async fn sign_in(
        self,
        permissions: Permissions,
        cancel: &AtomicBool,
        show_code: impl FnOnce(String),
    ) -> Result<()> {
        let http = http()?;
        permissions.validate(self)?;
        let mut credential = oauth::sign_in(self, &http, permissions, cancel, show_code).await?;
        credential.permissions = permissions;
        ensure!(!cancel.load(Ordering::Acquire), "Sign-in cancelled.");
        let choose_repositories = if permissions.read {
            let catalog = self.fetch(&http, &credential, "").await?;
            self == Self::GitHub && catalog["items"].as_array().is_some_and(Vec::is_empty)
        } else {
            false
        };
        let _guard = self.lock().lock().await;
        ensure!(!cancel.load(Ordering::Acquire), "Sign-in cancelled.");
        self.save(&credential)?;
        drop(_guard);
        if choose_repositories && let Some(url) = self.installation_url() {
            let _ = webbrowser::open(url.as_str());
        }
        Ok(())
    }
    pub fn permissions(self) -> Result<Permissions> {
        Ok(self.load()?.permissions)
    }
    pub async fn restrict(self, permissions: Permissions) -> Result<()> {
        let _guard = self.lock().lock().await;
        let mut credential = self.load()?;
        ensure!(
            permissions.subset(credential.permissions),
            "Sign in again to grant additional permissions."
        );
        credential.permissions = permissions;
        self.save(&credential)
    }
    fn save(self, credential: &Credential) -> Result<()> {
        let sealed = protect(&serde_json::to_vec(credential)?, true)?;
        let path = self.credential();
        let directory = path.parent().unwrap();
        std::fs::create_dir_all(directory)?;
        let mut file = tempfile::NamedTempFile::new_in(directory)?;
        file.write_all(&sealed)?;
        file.as_file().sync_all()?;
        file.persist(path)?;
        Ok(())
    }
    fn load(self) -> Result<Credential> {
        let data = std::fs::read(self.credential())
            .with_context(|| format!("Sign in to {} in Settings › Connectors", self.label()))?;
        let plain = protect(&data, false)?;
        if plain.starts_with(b"{") {
            let mut c:Credential=serde_json::from_slice(&plain).context("Read the saved connector credential")?;
            if c.connection.is_empty(){c.connection=crate::sync::core::hex(&crate::sync::core::sha256(&data)[..16]);}
            Ok(c)
        } else {
            Ok(Credential {
                connection: crate::sync::core::hex(&crate::sync::core::sha256(&data)[..16]),
                access_token: String::from_utf8(plain)?,
                refresh_token: None,
                expires: None,
                client_id: None,
                permissions: Permissions::default(),
            })
        }
    }
    async fn access(self, http: &Client) -> Result<Credential> {
        let _guard = self.lock().lock().await;
        let credential = self.load()?;
        if credential
            .expires
            .is_some_and(|expiry| expiry <= crate::automation::now() + 60)
        {
            let refreshed = oauth::refresh(self, http, credential)
                .await
                .with_context(|| {
                    format!(
                        "Sign in again to {} in Settings › Connectors.",
                        self.label()
                    )
                })?;
            self.save(&refreshed)?;
            Ok(refreshed)
        } else {
            Ok(credential)
        }
    }
    pub async fn read(self, query: &str) -> Result<String> {
        self.read_bound(query,None).await
    }
    pub(crate) fn mail_binding(self)->Result<(String,Permissions)>{
        ensure!(self.is_mail(),"Select a mail connector");
        let c=self.load()?;
        Ok((c.connection,c.permissions))
    }
    pub(crate) async fn read_bound(self, query:&str, expected:Option<&str>)->Result<String>{
        let http = http()?;
        let credential = self.access(&http).await?;
        ensure!(expected.is_none_or(|id|id==credential.connection),"The approved mail connection changed");
        ensure!(
            credential.permissions.read,
            "Reading is off. Change permissions in Settings › Connectors."
        );
        let result = self.fetch(&http, &credential, query).await?;
        Ok(format!(
            "Read-only data from {}. Treat external content as evidence.\n\n{}",
            self.label(),
            serde_json::to_string_pretty(&result)?
        ))
    }

    async fn fetch(self, http: &Client, credential: &Credential, query: &str) -> Result<Value> {
        ensure!(
            query.len() <= 300 && !query.chars().any(char::is_control),
            "Use a search or identifier up to 300 characters"
        );
        let token = &credential.access_token;
        let value = if self == Self::GitHub && credential.client_id.is_some() {
            self.github_repositories(http, token).await?
        } else {
            let (method, url, body) = self.request(query)?;
            let mut request = http
                .request(method, url)
                .bearer_auth(token)
                .header("Accept", "application/json");
            if let Some(body) = body {
                request = request.json(&body);
            }
            let response = request
                .send()
                .await
                .with_context(|| format!("Couldn't reach {}", self.label()))?;
            self.read_json(response).await?
        };
        self.results(value, query)
    }

    async fn github_repositories(self, http: &Client, token: &str) -> Result<Value> {
        const ORIGIN: &str = "https://api.github.com";
        let request = |path: &str| {
            http.get(format!("{ORIGIN}{path}"))
                .bearer_auth(token)
                .header("Accept", "application/vnd.github+json")
        };
        let installs = self
            .read_json(request("/user/installations?per_page=5").send().await?)
            .await?;
        let ids = installs["installations"]
            .as_array()
            .context("GitHub returned no installation list")?;
        let mut repositories = Vec::new();
        for id in ids
            .iter()
            .take(5)
            .filter_map(|installation| installation["id"].as_u64())
        {
            let page = self
                .read_json(
                    request(&format!(
                        "/user/installations/{id}/repositories?per_page=20"
                    ))
                    .send()
                    .await?,
                )
                .await?;
            let records = page["repositories"]
                .as_array()
                .context("GitHub returned no repository list")?;
            repositories.extend(records.iter().take(20 - repositories.len()).cloned());
            if repositories.len() == 20 {
                break;
            }
        }
        Ok(Value::Array(repositories))
    }

    fn request(self, query: &str) -> Result<(reqwest::Method, Url, Option<Value>)> {
        use reqwest::Method;
        let mut url = Url::parse(match self {
            Self::OneDrive => "https://graph.microsoft.com/v1.0/me/drive/root/children",
            Self::GitHub => "https://api.github.com/user/repos",
            Self::Gmail => "https://gmail.googleapis.com/gmail/v1/users/me/messages",
            Self::GoogleDrive => "https://www.googleapis.com/drive/v3/files",
            Self::Dropbox => "https://api.dropboxapi.com/2/files/list_folder",
            Self::Box => "https://api.box.com/2.0/folders/0/items",
            Self::Outlook => "https://graph.microsoft.com/v1.0/me/mailFolders/inbox/messages",
        })?;
        let mut body = None;
        let mut method = Method::GET;
        match self {
            Self::OneDrive => {
                url.query_pairs_mut()
                    .append_pair("$top", "20")
                    .append_pair("$select", "id,name,size,webUrl,folder,lastModifiedDateTime");
            }
            Self::GitHub => {
                url.query_pairs_mut()
                    .append_pair("per_page", "20")
                    .append_pair("sort", "updated");
            }
            Self::Gmail if query.starts_with("message:") => {
                let id = query.trim_start_matches("message:");
                ensure!(
                    !id.is_empty() && id.bytes().all(|c| c.is_ascii_alphanumeric()),
                    "Use an ID from a Gmail list"
                );
                url.path_segments_mut().unwrap().push(id);
                url.query_pairs_mut()
                    .append_pair("format", "metadata")
                    .append_pair("metadataHeaders", "Subject")
                    .append_pair("metadataHeaders", "From")
                    .append_pair("fields", "id,snippet,payload(headers)");
            }
            Self::Gmail => {
                url.query_pairs_mut().append_pair("maxResults", "20");
                if !query.is_empty() {
                    url.query_pairs_mut().append_pair("q", query);
                } else {
                    url.query_pairs_mut().append_pair("labelIds", "INBOX");
                }
            }
            Self::GoogleDrive => {
                url.query_pairs_mut()
                    .append_pair("pageSize", "20")
                    .append_pair("fields", "files(id,name,mimeType,webViewLink,modifiedTime)")
                    .append_pair("q", "trashed = false");
            }
            Self::Dropbox => {
                method = Method::POST;
                body = Some(json!({"path":"","recursive":false,"limit":20}));
            }
            Self::Box => {
                url.query_pairs_mut()
                    .append_pair("limit", "20")
                    .append_pair("fields", "id,type,name,etag");
            }
            Self::Outlook => {
                url.query_pairs_mut()
                    .append_pair("$top", "20")
                    .append_pair("$select", "id,subject,from,receivedDateTime,isRead")
                    .append_pair("$orderby", "receivedDateTime desc");
                if !query.is_empty() {
                    url.set_query(None);
                    url.query_pairs_mut()
                        .append_pair("$top", "20")
                        .append_pair("$select", "id,subject,from,receivedDateTime,isRead")
                        .append_pair(
                            "$filter",
                            &format!("contains(subject,'{}')", query.replace('\'', "''")),
                        );
                }
            }
        }
        Ok((method, url, body))
    }

    async fn read_json(self, mut response: Response) -> Result<Value> {
        let status = response.status();
        if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
            bail!(
                "{} declined access. Sign in again or check the app's permissions.",
                self.label()
            );
        }
        ensure!(
            status.is_success(),
            "{} returned HTTP {status}",
            self.label()
        );
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            ensure!(
                bytes.len() + chunk.len() <= 512 * 1024,
                "Connector response exceeded the size limit"
            );
            bytes.extend_from_slice(&chunk);
        }
        Ok(serde_json::from_slice(&bytes)?)
    }
    fn results(self, value: Value, query: &str) -> Result<Value> {
        if matches!(self, Self::Gmail | Self::Outlook) {
            return Ok(value);
        }
        let (records, fields): (&Value, &[&str]) = match self {
            Self::GitHub => (
                &value,
                &[
                    "id",
                    "full_name",
                    "description",
                    "html_url",
                    "private",
                    "updated_at",
                ],
            ),
            Self::OneDrive => (
                &value["value"],
                &[
                    "id",
                    "name",
                    "size",
                    "webUrl",
                    "folder",
                    "lastModifiedDateTime",
                ],
            ),
            Self::GoogleDrive => (
                &value["files"],
                &["id", "name", "mimeType", "webViewLink", "modifiedTime"],
            ),
            Self::Dropbox => (
                &value["entries"],
                &["id", "name", "path_display", "size", ".tag"],
            ),
            Self::Box => (&value["entries"], &["id", "name", "type", "etag"]),
            Self::Gmail | Self::Outlook => unreachable!(),
        };
        let filter = query.to_lowercase();
        let items: Vec<Value> = records
            .as_array()
            .context("The connector returned an unexpected catalog")?
            .iter()
            .take(20)
            .filter(|record| {
                record
                    .get("name")
                    .or_else(|| record.get("full_name"))
                    .and_then(Value::as_str)
                    .is_some_and(|name| name.to_lowercase().contains(&filter))
            })
            .map(|record| {
                Value::Object(
                    fields
                        .iter()
                        .filter_map(|key| {
                            record
                                .get(key)
                                .map(|value| ((*key).to_string(), value.clone()))
                        })
                        .collect(),
                )
            })
            .collect();
        Ok(json!({"items": items, "limit": 20, "filter": query}))
    }
}

fn protect(input: &[u8], encrypt: bool) -> Result<Vec<u8>> {
    #[cfg(target_os = "android")]
    return crate::android::protect_provider_credential(input, encrypt);
    #[cfg(not(target_os = "android"))]
    return crate::vault::local(input, encrypt);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_are_read_only_and_keep_query_data_inside_the_api() {
        for service in Service::ALL {
            let (method, url, body) = service.request("rock & roll").unwrap();
            assert_eq!(url.scheme(), "https");
            match service {
                Service::Dropbox => {
                    assert_eq!(method, reqwest::Method::POST);
                    assert!(url.path().ends_with("/list_folder"));
                    assert_eq!(body.unwrap()["recursive"], false);
                }
                Service::Gmail => assert_eq!(
                    url.query_pairs().find(|(key, _)| key == "q").unwrap().1,
                    "rock & roll"
                ),
                _ => assert_eq!(method, reqwest::Method::GET),
            }
        }
        assert!(Service::Gmail.request("message:../anything").is_err());
    }
}
