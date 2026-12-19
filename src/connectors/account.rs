//! Capability checks are independent of provider scopes. For example, Google's
//! compose scope includes sending mail, even when a user allows only drafts.
use super::{Service, http};
use anyhow::{Context, Result, bail, ensure};
use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use reqwest::{Method, RequestBuilder, Response, Url};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Permissions {
    pub read: bool,
    pub edit: bool,
    pub drafts: bool,
    pub send: bool,
    pub organize: bool,
}
impl Default for Permissions {
    fn default() -> Self {
        Self {
            read: true,
            edit: false,
            drafts: false,
            send: false,
            organize: false,
        }
    }
}
impl Service {
    pub fn is_mail(self) -> bool {
        matches!(self, Self::Gmail | Self::Outlook)
    }
}
impl Permissions {
    pub fn subset(self, old: Self) -> bool {
        (!self.read || old.read)
            && (!self.edit || old.edit)
            && (!self.drafts || old.drafts)
            && (!self.send || old.send)
            && (!self.organize || old.organize)
    }
    pub fn validate(self, service: Service) -> Result<()> {
        ensure!(
            self.read || self.edit || self.drafts || self.send || self.organize,
            "Select at least one permission to authorize."
        );
        ensure!(
            if service.is_mail() {
                !self.edit
            } else {
                !self.drafts && !self.send && !self.organize
            },
            "This service does not support the selected permissions."
        );
        Ok(())
    }
    pub(super) fn scope(self, service: Service, basic: &str) -> String {
        if self == Self::default() {
            return basic.into();
        }
        let mut scopes = Vec::new();
        match service {
            Service::Gmail => {
                if self.organize {
                    scopes.push("https://www.googleapis.com/auth/gmail.modify");
                } else {
                    if self.read {
                        scopes.push("https://www.googleapis.com/auth/gmail.readonly");
                    }
                    if self.drafts {
                        scopes.push("https://www.googleapis.com/auth/gmail.compose");
                    } else if self.send {
                        scopes.push("https://www.googleapis.com/auth/gmail.send");
                    }
                }
            }
            Service::Outlook => {
                if self.drafts || self.organize {
                    scopes.push("https://graph.microsoft.com/Mail.ReadWrite");
                } else if self.read {
                    scopes.push("https://graph.microsoft.com/Mail.Read");
                }
                if self.send {
                    scopes.push("https://graph.microsoft.com/Mail.Send");
                }
                scopes.push("offline_access");
            }
            Service::Dropbox => {
                if self.read {
                    scopes.extend(["files.metadata.read", "files.content.read"]);
                }
                if self.edit {
                    scopes.push("files.content.write");
                }
            }
            Service::OneDrive if self.edit => {
                scopes.push("https://graph.microsoft.com/Files.ReadWrite offline_access")
            }
            Service::GoogleDrive if self.edit => {
                scopes.push("https://www.googleapis.com/auth/drive")
            }
            Service::Box if self.edit => scopes.push("root_readwrite"),
            _ => scopes.push(basic),
        }
        scopes.join(" ")
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub service: Service,
    #[serde(flatten)]
    pub operation: Operation,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Operation {
    ListFolder {
        parent: String,
    },
    ReadFile {
        id: String,
    },
    CreateFile {
        parent: String,
        name: String,
        content: FileContent,
    },
    UpdateFile {
        id: String,
        content: FileContent,
        revision: String,
    },
    ReadMessage {
        id: String,
    },
    Draft {
        to: String,
        subject: String,
        body: String,
    },
    Send {
        to: String,
        subject: String,
        body: String,
    },
    Folders {},
    CreateFolder {
        name: String,
    },
    Organize {
        id: String,
        folder: String,
        #[serde(default)]
        remove_from: Option<String>,
    },
}
const GRAPH: &str = "https://graph.microsoft.com/v1.0/me";
const GMAIL: &str = "https://gmail.googleapis.com/gmail/v1/users/me";
const DRIVE: &str = "https://www.googleapis.com";
const BOX: &str = "https://api.box.com/2.0";
const BOX_UPLOAD: &str = "https://upload.box.com/api/2.0";
const DBX: &str = "https://content.dropboxapi.com/2/files";
const LIMIT: usize = 512 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum FileContent {
    Text(String),
    Binary { base64: String, mime_type: String },
}

impl FileContent {
    fn valid(&self) -> bool {
        match self {
            Self::Text(text) => text.len() <= LIMIT,
            Self::Binary { base64, mime_type } => {
                mime_type.len() <= 128
                    && mime_type.split_once('/').is_some_and(|(a, b)| {
                        [a, b].iter().all(|part| {
                            !part.is_empty()
                                && part
                                    .bytes()
                                    .all(|c| c.is_ascii_alphanumeric() || b".+-".contains(&c))
                        })
                    })
                    && base64.len() <= LIMIT.div_ceil(3) * 4
                    && STANDARD
                        .decode(base64)
                        .is_ok_and(|data| data.len() <= LIMIT)
            }
        }
    }

    fn mime(&self) -> &str {
        match self {
            Self::Text(_) => "text/plain; charset=utf-8",
            Self::Binary { mime_type, .. } => mime_type,
        }
    }

    fn bytes(&self) -> Result<Vec<u8>> {
        match self {
            Self::Text(text) => Ok(text.as_bytes().to_vec()),
            Self::Binary { base64, .. } => Ok(STANDARD.decode(base64)?),
        }
    }

    fn preview(&self) -> String {
        match self {
            Self::Text(text) => text.clone(),
            Self::Binary { mime_type, .. } => format!(
                "{} bytes Â· {mime_type}",
                self.bytes().map_or(0, |bytes| bytes.len())
            ),
        }
    }
}

fn segment(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 1024
        && !matches!(text, "." | "..")
        && !text
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\'))
}
fn url(base: &str, parts: &[&str]) -> Result<Url> {
    let mut result = Url::parse(base)?;
    result
        .path_segments_mut()
        .unwrap()
        .extend(parts.iter().copied());
    Ok(result)
}
fn safe_line(text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= 512 && !text.chars().any(char::is_control)
}

fn single_revision(value: &str) -> bool {
    if !safe_line(value) || value.trim() != value {
        return false;
    }
    if let Some(tag) = value.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        // An opaque entity tag can contain commas. Multiple If-Match tags have
        // a closing and opening quote between the revisions.
        return tag.bytes().all(|b| (0x21..=0x7e).contains(&b) && b != b'"');
    }
    // Box, Dropbox and some Graph accounts return an unquoted revision.
    value
        .bytes()
        .all(|b| b.is_ascii_graphic() && !b",*\"".contains(&b))
}
fn address(to: &str) -> bool {
    to.split_once('@')
        .is_some_and(|(left, right)| !left.is_empty() && !right.is_empty() && !right.contains('@'))
        && to.len() <= 254
        && to
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._%+-@".contains(&c))
}
impl Request {
    pub fn summary(&self) -> String {
        use Operation::*;
        let s = self.service.label();
        match &self.operation {
            ListFolder { parent } => format!("List {s} folder {parent}"),
            ReadFile { id } => format!("Read {s} file {id}"),
            CreateFile { parent, name, .. } => format!("Create {s} file {name} in {parent}"),
            UpdateFile { id, .. } => format!("Update {s} file {id}"),
            ReadMessage { id } => format!("Read {s} message {id}"),
            Draft { to, .. } => format!("Save {s} draft to {to}"),
            Send { to, .. } => format!("Send {s} email to {to}"),
            Folders {} => format!("List {s} mail folders"),
            CreateFolder { name } => format!("Create {s} mail folder {name}"),
            Organize {
                id,
                folder,
                remove_from,
            } => format!(
                "Organize {s} message {id} in {folder}{}",
                remove_from
                    .as_ref()
                    .map_or(String::new(), |old| format!(" and remove label {old}"))
            ),
        }
    }
    fn check(&self, p: Permissions) -> Result<()> {
        use Operation::*;
        let id_ok = |id: &str| {
            if self.service == Service::Dropbox {
                (id.starts_with('/') || id.starts_with("id:"))
                    && id.len() <= 1024
                    && !id.chars().any(char::is_control)
            } else {
                segment(id)
            }
        };
        let (mail, allowed, valid) = match &self.operation {
            ListFolder { parent } => (false, p.read, parent == "root" || id_ok(parent)),
            ReadFile { id } => (false, p.read, id_ok(id)),
            CreateFile {
                parent,
                name,
                content,
            } => (
                false,
                p.edit,
                (parent == "root"
                    || (id_ok(parent)
                        && (self.service != Service::Dropbox || parent.starts_with('/'))))
                    && segment(name)
                    && content.valid(),
            ),
            UpdateFile {
                id,
                content,
                revision,
            } => (
                false,
                p.edit,
                id_ok(id) && content.valid() && single_revision(revision),
            ),
            ReadMessage { id } => (true, p.read, segment(id)),
            Draft { to, subject, body } | Send { to, subject, body } => (
                true,
                if matches!(self.operation, Send { .. }) {
                    p.send
                } else {
                    p.drafts
                },
                address(to) && safe_line(subject) && body.len() <= LIMIT,
            ),
            Folders {} => (true, p.read || p.organize, true),
            CreateFolder { name } => (true, p.organize, safe_line(name)),
            Organize {
                id,
                folder,
                remove_from,
            } => (
                true,
                p.organize,
                segment(id)
                    && segment(folder)
                    && remove_from.as_ref().is_none_or(|f| {
                        self.service == Service::Gmail && segment(f) && f != folder
                    }),
            ),
        };
        ensure!(
            self.service != Service::GitHub && mail == self.service.is_mail(),
            "Choose a service that supports this action."
        );
        ensure!(
            allowed,
            "This action is off for {}. Change permissions in Settings â€º Connectors â€º Manage.",
            self.service.label()
        );
        ensure!(
            valid,
            "Invalid identifier, revision, recipient, name or content size."
        );
        Ok(())
    }
    pub fn preview(&self) -> Result<String> {
        self.check(self.service.permissions()?)?;
        let mut detail = self.summary();
        match &self.operation {
            Operation::Send { subject, body, .. } | Operation::Draft { subject, body, .. } => {
                detail.push_str(&format!("\nSubject: {subject}\n\n{body}"))
            }
            Operation::UpdateFile {
                content, revision, ..
            } => detail.push_str(&format!(
                "\nPrevious revision: {revision}\n\n{}",
                content.preview()
            )),
            Operation::CreateFile { content, .. } => {
                detail.push_str(&format!("\n\n{}", content.preview()))
            }
            _ => {}
        }
        Ok(detail)
    }
    pub async fn execute(&self) -> Result<String> {
        self.execute_bound(None).await
    }
    pub(crate) async fn execute_bound(&self,expected:Option<&str>)->Result<String>{
        let client = http()?;
        let grant = self.service.access(&client).await?;
        ensure!(expected.is_none_or(|id|id==grant.connection),"The approved mail connection changed");
        self.check(grant.permissions)?;
        let auth = |m: Method, u: Url| client.request(m, u).bearer_auth(&grant.access_token);
        let mut file_revision = None;
        let mut box_name = None;
        if let Operation::ReadFile { id } | Operation::UpdateFile { id, .. } = &self.operation {
            let metadata = match self.service {
                Service::Box => Some((url(BOX, &["files", id])?, "etag")),
                Service::OneDrive if matches!(self.operation, Operation::ReadFile { .. }) => {
                    Some((url(GRAPH, &["drive", "items", id])?, "eTag"))
                }
                _ => None,
            };
            if let Some((url, tag)) = metadata {
                let meta = self
                    .service
                    .read_json(auth(Method::GET, url).send().await?)
                    .await?;
                file_revision = meta[tag].as_str().map(str::to_owned);
                box_name = meta["name"].as_str().map(str::to_owned);
            }
        }
        let req = if self.service.is_mail() {
            self.mail_request(&auth)?
        } else {
            self.file_request(&auth, box_name.as_deref())?
        };
        let mut response = req.send().await?;
        if matches!(self.operation, Operation::ReadFile { .. })
            && response.status().is_redirection()
        {
            let to = Url::parse(
                response
                    .headers()
                    .get("location")
                    .context("Missing download location")?
                    .to_str()?,
            )?;
            ensure!(
                download_allowed(self.service, &to),
                "The service returned an unexpected download destination."
            );
            response = client
                .get(to)
                .send()
                .await
                .map_err(reqwest::Error::without_url)?;
        }
        let status = response.status();
        if status.as_u16() == 412 || status.as_u16() == 409 {
            bail!("The item changed or the name already exists. Read it again before editing.");
        }
        ensure!(
            status.is_success(),
            "{} returned HTTP {}. Check account permissions and the item ID.",
            self.service.label(),
            status.as_u16()
        );
        let mut revision = response
            .headers()
            .get("etag")
            .and_then(|s| s.to_str().ok())
            .unwrap_or("")
            .to_owned();
        if self.service == Service::Dropbox
            && let Some(meta) = response.headers().get("dropbox-api-result")
        {
            revision = serde_json::from_slice::<Value>(meta.as_bytes())?["rev"]
                .as_str()
                .unwrap_or("")
                .to_owned();
        }
        if let Some(confirmed) = file_revision {
            revision = confirmed;
        }
        let content_type = response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(';').next())
            .unwrap_or("application/octet-stream")
            .to_owned();
        let data = bounded(response).await?;
        if matches!(self.operation, Operation::ReadFile { .. }) {
            let content = match std::str::from_utf8(&data) {
                Ok(text) if !text.contains('\0') => FileContent::Text(text.to_owned()),
                _ => FileContent::Binary {
                    base64: STANDARD.encode(&data),
                    mime_type: content_type,
                },
            };
            return Ok(json!({"revision":revision,"content":content}).to_string());
        }
        if data.is_empty() {
            return Ok(format!("{} Â· accepted", self.summary()));
        }
        let value: Value = serde_json::from_slice(&data)?;
        if self.service == Service::Gmail && matches!(self.operation, Operation::ReadMessage { .. })
        {
            let payload = &value["payload"];
            let body = gmail_body(payload, "text/plain")
                .or_else(|| gmail_body(payload, "text/html"))
                .unwrap_or_else(|| value["snippet"].as_str().unwrap_or_default().to_owned());
            let headers: Vec<_> = payload["headers"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|h| {
                    h["name"].as_str().is_some_and(|name| {
                        ["from", "to", "subject", "date"]
                            .iter()
                            .any(|key| key.eq_ignore_ascii_case(name))
                    })
                })
                .collect();
            return Ok(json!({"id":value["id"],"headers":headers,"body":body}).to_string());
        }
        if matches!(self.operation, Operation::ListFolder { .. }) {
            return Ok(self.service.results(value, "")?.to_string());
        }
        if matches!(
            self.operation,
            Operation::CreateFile { .. } | Operation::UpdateFile { .. }
        ) {
            let file = if self.service == Service::Box {
                &value["entries"][0]
            } else {
                &value
            };
            return Ok(json!({"id":file["id"],"name":file["name"],
                "revision": file.get("eTag").or_else(|| file.get("etag")).or_else(|| file.get("rev")).cloned().unwrap_or_else(|| json!(revision))}).to_string());
        }
        Ok(serde_json::to_string(&value)?)
    }

    fn mail_request(
        &self,
        auth: &impl Fn(Method, Url) -> RequestBuilder,
    ) -> Result<RequestBuilder> {
        use Operation::*;
        let gmail = self.service == Service::Gmail;
        let base = if gmail { GMAIL } else { GRAPH };
        Ok(match &self.operation {
            ReadMessage { id } => {
                let mut u = url(base, &["messages", id])?;
                if gmail {
                    u.query_pairs_mut().append_pair("format", "full");
                } else {
                    u.query_pairs_mut()
                        .append_pair("$select", "from,toRecipients,subject,body,receivedDateTime");
                }
                auth(Method::GET, u).header("Prefer", "outlook.body-content-type=\"text\"")
            }
            Draft { to, subject, body } | Send { to, subject, body } => {
                let draft = matches!(self.operation, Draft { .. });
                if gmail {
                    let subject = STANDARD.encode(subject.as_bytes());
                    let raw = format!(
                        "To: {to}\r\nSubject: =?UTF-8?B?{subject}?=\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=UTF-8\r\nContent-Transfer-Encoding: base64\r\n\r\n{}",
                        STANDARD
                            .encode(body)
                            .as_bytes()
                            .chunks(76)
                            .map(|c| std::str::from_utf8(c).unwrap())
                            .collect::<Vec<_>>()
                            .join("\r\n")
                    );
                    let message = json!({"raw":URL_SAFE_NO_PAD.encode(raw)});
                    if draft {
                        auth(Method::POST, url(base, &["drafts"])?)
                            .json(&json!({"message":message}))
                    } else {
                        auth(Method::POST, url(base, &["messages", "send"])?).json(&message)
                    }
                } else {
                    let message = json!({"subject":subject,"body":{"contentType":"Text","content":body},"toRecipients":[{"emailAddress":{"address":to}}]});
                    if draft {
                        auth(Method::POST, url(base, &["messages"])?).json(&message)
                    } else {
                        auth(Method::POST, url(base, &["sendMail"])?)
                            .json(&json!({"message":message}))
                    }
                }
            }
            Folders {} => auth(
                Method::GET,
                url(base, &[if gmail { "labels" } else { "mailFolders" }])?,
            ),
            CreateFolder { name } => {
                if gmail {
                    auth(Method::POST, url(base, &["labels"])?).json(&json!({"name":name}))
                } else {
                    auth(Method::POST, url(base, &["mailFolders"])?)
                        .json(&json!({"displayName":name}))
                }
            }
            Organize {
                id,
                folder,
                remove_from,
            } => {
                if gmail {
                    auth(Method::POST, url(base, &["messages", id, "modify"])?)
                        .json(&json!({"addLabelIds":[folder],"removeLabelIds":remove_from.iter().collect::<Vec<_>>()}))
                } else {
                    auth(Method::POST, url(base, &["messages", id, "move"])?)
                        .json(&json!({"destinationId":folder}))
                }
            }
            _ => bail!("Choose a mail operation."),
        })
    }

    fn file_request(
        &self,
        auth: &impl Fn(Method, Url) -> RequestBuilder,
        box_name: Option<&str>,
    ) -> Result<RequestBuilder> {
        use Operation::*;
        let s = self.service;
        let request = match &self.operation {
            ListFolder { parent } => match s {
                Service::OneDrive => {
                    let u = if parent == "root" { url(GRAPH, &["drive","root","children"])? }
                        else { url(GRAPH, &["drive","items",parent,"children"])? };
                    auth(Method::GET, u).query(&[("$top", "100"), ("$select","id,name,size,webUrl,folder,lastModifiedDateTime")])
                }
                Service::GoogleDrive => {
                    let id = parent.replace('\\', "\\\\").replace('\'', "\\'");
                    auth(Method::GET, url(DRIVE, &["drive","v3","files"])?)
                        .query(&[("q",format!("trashed = false and '{id}' in parents")),("pageSize","100".into()),("fields","files(id,name,mimeType,webViewLink,modifiedTime)".into())])
                }
                Service::Dropbox => auth(Method::POST, Url::parse("https://api.dropboxapi.com/2/files/list_folder")?)
                    .json(&json!({"path": if parent == "root" {""} else {parent}, "limit":100})),
                Service::Box => auth(Method::GET,url(BOX, &["folders", if parent == "root" {"0"} else {parent}, "items"])?)
                    .query(&[("fields","id,name,type,etag"),("limit","100")]),
                _ => bail!("Choose a file connector."),
            },
            ReadFile { id } => match s {
                Service::OneDrive => auth(Method::GET,url(GRAPH,&["drive","items",id,"content"])?),
                Service::GoogleDrive => auth(Method::GET,url(DRIVE,&["drive","v3","files",id])?).query(&[("alt","media")]),
                Service::Dropbox => auth(Method::POST,url(DBX,&["download"])?).header("Dropbox-API-Arg",dbx_header(json!({"path":id}))),
                Service::Box => auth(Method::GET,url(BOX,&["files",id,"content"])?),
                _ => bail!("Choose a file connector."),
            },
            CreateFile { parent,name,content } => match s {
                Service::Dropbox => {
                    let folder=if parent=="root" {""} else {parent.trim_end_matches('/')};
                    auth(Method::POST,url(DBX,&["upload"])?).header("Dropbox-API-Arg",dbx_header(json!({"path":format!("{folder}/{name}"),"mode":"add","autorename":false,"strict_conflict":true})))
                        .header("Content-Type","application/octet-stream").body(content.bytes()?)
                }
                Service::OneDrive => {
                    let u=if parent=="root" {url(GRAPH,&["drive","root:",&format!("{name}:"),"content"])?}
                        else {url(GRAPH,&["drive","items",&format!("{parent}:"),&format!("{name}:"),"content"])?};
                    auth(Method::PUT,u).query(&[("@microsoft.graph.conflictBehavior","fail")]).header("If-None-Match","*")
                        .header("Content-Type",content.mime()).body(content.bytes()?)
                }
                Service::Box => {
                    let p=if parent=="root" {"0"} else {parent};
                    let file=reqwest::multipart::Part::bytes(content.bytes()?).file_name(name.clone()).mime_str(content.mime())?;
                    let form=reqwest::multipart::Form::new().text("attributes",json!({"name":name,"parent":{"id":p}}).to_string()).part("file",file);
                    auth(Method::POST,url(BOX_UPLOAD,&["files","content"])?).multipart(form)
                }
                Service::GoogleDrive => {
                    let boundary=crate::sync::core::hex(&crate::vault::random::<24>()?);
                    let mime=content.mime();
                    let meta=json!({"name":name,"parents":[parent],"mimeType":mime.split(';').next().unwrap()});
                    let mut body=format!("--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{meta}\r\n--{boundary}\r\nContent-Type: {mime}\r\n\r\n").into_bytes();
                    body.extend(content.bytes()?);
                    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
                    auth(Method::POST,url(DRIVE,&["upload","drive","v3","files"])?).query(&[("uploadType","multipart")])
                        .header("Content-Type",format!("multipart/related; boundary={boundary}")).body(body)
                }
                _ => bail!("Choose a file connector."),
            },
            UpdateFile { id,content,revision } => match s {
                Service::OneDrive => auth(Method::PUT,url(GRAPH,&["drive","items",id,"content"])?).header("If-Match",revision).header("Content-Type",content.mime()).body(content.bytes()?),
                Service::GoogleDrive => auth(Method::PATCH,url(DRIVE,&["upload","drive","v3","files",id])?).query(&[("uploadType","media")]).header("If-Match",revision).header("Content-Type",content.mime()).body(content.bytes()?),
                Service::Dropbox => auth(Method::POST,url(DBX,&["upload"])?).header("Dropbox-API-Arg",dbx_header(json!({"path":id,"mode":{".tag":"update","update":revision},"strict_conflict":true}))).header("Content-Type","application/octet-stream").body(content.bytes()?),
                Service::Box => {
                    let file=reqwest::multipart::Part::bytes(content.bytes()?).file_name(box_name.context("Box returned no filename")?.to_owned()).mime_str(content.mime())?;
                    auth(Method::POST,url(BOX_UPLOAD,&["files",id,"content"])?).header("If-Match",revision).multipart(reqwest::multipart::Form::new().part("file",file))
                }
                _ => bail!("Choose a file connector."),
            },
            _ => bail!("Choose a file operation."),
        };
        Ok(request)
    }
}

fn gmail_body(part: &Value, mime: &str) -> Option<String> {
    if part["filename"]
        .as_str()
        .is_some_and(|name| !name.is_empty())
    {
        return None;
    }
    if part["mimeType"] == mime {
        let data = part["body"]["data"].as_str()?;
        return URL_SAFE_NO_PAD
            .decode(data.trim_end_matches('='))
            .ok()
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
    }
    part["parts"]
        .as_array()?
        .iter()
        .find_map(|child| gmail_body(child, mime))
}

fn dbx_header(value: Value) -> String {
    value
        .to_string()
        .chars()
        .map(|c| {
            if c.is_ascii() {
                c.to_string()
            } else {
                c.encode_utf16(&mut [0; 2])
                    .iter()
                    .map(|unit| format!("\\u{unit:04x}"))
                    .collect()
            }
        })
        .collect()
}

fn download_allowed(service: Service, to: &Url) -> bool {
    let domains: &[&str] = match service {
        Service::OneDrive => &[
            "sharepoint.com",
            "sharepoint-df.com",
            "1drv.com",
            "storage.live.com",
            "onedrive.com",
        ],
        Service::Box => &["boxcloud.com", "box.com"],
        _ => &[],
    };
    to.scheme() == "https"
        && to.port_or_known_default() == Some(443)
        && to.username().is_empty()
        && to.password().is_none()
        && to.host_str().is_some_and(|h| {
            domains
                .iter()
                .any(|s| h == *s || h.ends_with(&format!(".{s}")))
        })
}
async fn bounded(mut response: Response) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    while let Some(bytes) = response.chunk().await? {
        ensure!(
            data.len() + bytes.len() <= LIMIT,
            "This item is too large to open in chat."
        );
        data.extend_from_slice(&bytes);
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_preserve_binary_content_and_mail_prefers_the_plain_body() {
        let content: FileContent =
            serde_json::from_value(json!({"mime_type":"image/png","base64":"AP+A"})).unwrap();
        assert!(content.valid());
        assert_eq!(content.bytes().unwrap(), [0, 255, 128]);
        let msg = json!({"parts":[{"mimeType":"text/plain","filename":"attached.txt","body":{"data":"Zm9v"}},
            {"parts":[{"mimeType":"text/plain","body":{"data":"aGVsbG8"}}]}]});
        assert_eq!(gmail_body(&msg, "text/plain").as_deref(), Some("hello"));
    }

    fn mail(service: Service, action: &str) -> Request {
        serde_json::from_value(json!({"service":service,"action":action,"to":"reader@example.org","subject":"Review","body":"Ready"})).unwrap()
    }

    #[test]
    fn drafting_cannot_send_and_one_provider_cannot_target_another() {
        let client = reqwest::Client::new();
        for service in [Service::Gmail, Service::Outlook] {
            let draft = mail(service, "draft");
            let send = mail(service, "send");
            let p = Permissions {
                read: false,
                drafts: true,
                ..Default::default()
            };
            assert!(draft.check(p).is_ok());
            assert!(send.check(p).is_err());
            assert!(send.check(Permissions { send: true, ..p }).is_ok());
            assert!(!Permissions { send: true, ..p }.subset(p));
            let build = |r: &Request| {
                r.mail_request(&|m, u| client.request(m, u))
                    .unwrap()
                    .build()
                    .unwrap()
            };
            let saved = build(&draft);
            let sent = build(&send);
            assert_ne!(saved.url().path(), sent.url().path());
            assert_eq!(saved.url().host(), sent.url().host());
            assert!(sent.url().path().ends_with(if service == Service::Gmail {
                "/messages/send"
            } else {
                "/sendMail"
            }));
            assert!(draft.check(Permissions::default()).is_err());
        }
        assert!(!address("reader@example.org\r\nBcc:other@example.org"));
        assert!(!download_allowed(
            Service::OneDrive,
            &Url::parse("https://sharepoint.com.example.org/f").unwrap()
        ));
    }

    #[test]
    fn file_edits_require_opt_in_and_build_conditional_requests() {
        for invalid in ["*", " *", "\"first\", \"second\"", "\r\n", "one,two"] {
            assert!(!single_revision(invalid));
        }
        let client = reqwest::Client::new();
        for s in [
            Service::OneDrive,
            Service::GoogleDrive,
            Service::Box,
            Service::Dropbox,
        ] {
            let op = Operation::UpdateFile {
                id: if s == Service::Dropbox {
                    "/notes.txt".into()
                } else {
                    "item".into()
                },
                content: FileContent::Text("new".into()),
                revision: if s == Service::OneDrive {
                    r#""{file-id},3""#
                } else {
                    "old-revision"
                }
                .into(),
            };
            let r = Request {
                service: s,
                operation: op,
            };
            assert!(r.check(Default::default()).is_err());
            assert!(
                r.check(Permissions {
                    edit: true,
                    ..Default::default()
                })
                .is_ok()
            );
            let built = r
                .file_request(&|m, u| client.request(m, u), Some("original.txt"))
                .unwrap()
                .build()
                .unwrap();
            if s == Service::Dropbox {
                let args: Value =
                    serde_json::from_str(built.headers()["Dropbox-API-Arg"].to_str().unwrap())
                        .unwrap();
                assert_eq!(args["mode"]["update"], "old-revision");
            } else {
                assert_eq!(
                    built.headers()["If-Match"],
                    if s == Service::OneDrive {
                        r#""{file-id},3""#
                    } else {
                        "old-revision"
                    }
                );
            }
        }
        assert!(
            !Permissions {
                edit: true,
                ..Default::default()
            }
            .subset(Permissions::default())
        );
    }
}
