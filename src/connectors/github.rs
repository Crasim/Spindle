//! Approved repository operations using the signed-in user's GitHub App grant.
use super::{Service, http};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use reqwest::{Client, Method, RequestBuilder, Url};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Create {
        repo: String,
        #[serde(default)]
        public: bool,
    },
    Fork {
        repo: String,
        destination: String,
    },
    Clone {
        repo: String,
    },
    PushCommit {
        repo: String,
        branch: String,
        sha: String,
    },
    Read {
        repo: String,
        #[serde(default)]
        path: String,
        #[serde(default)]
        branch: Option<String>,
    },
    Branch {
        repo: String,
        branch: String,
        sha: String,
    },
    Push {
        repo: String,
        branch: String,
        path: String,
        content: String,
        message: String,
        #[serde(default)]
        sha: Option<String>,
    },
    PullRequest {
        repo: String,
        branch: String,
        base: String,
        title: String,
        #[serde(default)]
        source_repo: Option<String>,
        #[serde(default)]
        body: String,
    },
    Merge {
        repo: String,
        number: u64,
        sha: String,
    },
}

fn repo_parts(repo: &str) -> Result<(&str, &str)> {
    let (owner, name) = repo.split_once('/').context("Use owner/repository")?;
    ensure!(
        [owner, name].iter().all(|part| !part.is_empty()
            && part.len() <= 100
            && !part.starts_with(['.', '-'])
            && !part.ends_with('.')
            && part
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))),
        "Use an exact GitHub owner/repository"
    );
    Ok((owner, name))
}

fn branch_ok(branch: &str) -> bool {
    !branch.is_empty()
        && branch.len() <= 200
        && branch != "HEAD"
        && !branch.starts_with('-')
        && !branch.contains("..")
        && branch.split('/').all(|p| {
            !p.is_empty() && !p.starts_with('.') && !p.ends_with('.') && !p.ends_with(".lock")
        })
        && branch
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-/".contains(&c))
}
fn sha_ok(sha: &str) -> bool {
    matches!(sha.len(), 40 | 64) && sha.bytes().all(|c| c.is_ascii_hexdigit())
}
fn path_ok(path: &str) -> bool {
    path.len() <= 1024
        && !path.contains('\\')
        && !path.chars().any(char::is_control)
        && path
            .split('/')
            .all(|p| !matches!(p, "" | "." | "..") && !p.eq_ignore_ascii_case(".git"))
}

impl Action {
    fn repo(&self) -> &str {
        match self {
            Self::Create { repo, .. }
            | Self::Fork { repo, .. }
            | Self::Clone { repo }
            | Self::PushCommit { repo, .. }
            | Self::Read { repo, .. }
            | Self::Branch { repo, .. }
            | Self::Push { repo, .. }
            | Self::PullRequest { repo, .. }
            | Self::Merge { repo, .. } => repo,
        }
    }
    pub fn summary(&self) -> String {
        match self {
            Self::Create { repo, public } => format!(
                "Create {} repository {repo}",
                if *public { "public" } else { "private" }
            ),
            Self::Fork { repo, destination } => format!("Fork {repo} to {destination}"),
            Self::Clone { repo } => format!("Clone {repo} into the project"),
            Self::PushCommit { repo, branch, sha } => {
                format!("Push commit {sha} to {repo} on {branch}")
            }
            Self::Read { repo, path, branch } => format!(
                "Read {repo}/{path} on {}",
                branch.as_deref().unwrap_or("the default branch")
            ),
            Self::Branch { repo, branch, .. } => format!("Create branch {branch} in {repo}"),
            Self::Push {
                repo, branch, path, ..
            } => format!("Push {path} to {repo} on {branch}"),
            Self::PullRequest {
                repo, branch, base, ..
            } => format!("Open PR in {repo} from {branch} into {base}"),
            Self::Merge { repo, number, .. } => format!("Merge {repo} PR #{number}"),
        }
    }
    pub fn preview(&self, root: &Path) -> Result<String> {
        let (_, name) = repo_parts(self.repo())?;
        let valid = match self {
            Self::Create { .. } => true,
            Self::Fork { destination, .. } => {
                repo_parts(destination)?;
                !destination.eq_ignore_ascii_case(self.repo())
            }
            Self::Clone { .. } => {
                ensure!(
                    root.is_dir() && root.join(name).symlink_metadata().is_err(),
                    "Choose a project without an existing {name} folder"
                );
                true
            }
            Self::Read { path, branch, .. } => {
                (path.is_empty() || path_ok(path)) && branch.as_deref().is_none_or(branch_ok)
            }
            Self::Branch { branch, sha, .. } => branch_ok(branch) && sha_ok(sha),
            Self::PushCommit { branch, sha, .. } => branch_ok(branch) && sha_ok(sha),
            Self::Push {
                branch,
                path,
                content,
                message,
                sha,
                ..
            } => {
                branch_ok(branch)
                    && path_ok(path)
                    && content.len() <= 256 * 1024
                    && !message.trim().is_empty()
                    && message.len() <= 1024
                    && sha.as_deref().is_none_or(sha_ok)
            }
            Self::PullRequest {
                branch,
                base,
                title,
                source_repo,
                body,
                ..
            } => {
                branch_ok(branch)
                    && branch_ok(base)
                    && (branch != base
                        || source_repo
                            .as_ref()
                            .is_some_and(|r| !r.eq_ignore_ascii_case(self.repo())))
                    && source_repo.as_ref().is_none_or(|r| repo_parts(r).is_ok())
                    && !title.trim().is_empty()
                    && title.len() <= 256
                    && body.len() <= 16 * 1024
            }
            Self::Merge { number, sha, .. } => *number > 0 && sha_ok(sha),
        };
        ensure!(
            valid,
            "Invalid repository operation. Check paths, branches and the full Git object SHA."
        );
        let mut detail = self.summary();
        match self {
            Self::Push {
                message,
                content,
                sha,
                ..
            } => detail.push_str(&format!(
                "\nCommit: {message}\nPrevious blob: {}\n\n{content}",
                sha.as_deref().unwrap_or("new file")
            )),
            Self::PullRequest {
                title,
                body,
                source_repo,
                ..
            } => detail.push_str(&format!(
                "\nSource repository: {}\n{title}\n\n{body}",
                source_repo.as_deref().unwrap_or(self.repo())
            )),
            Self::Branch { sha, .. } | Self::Merge { sha, .. } => {
                detail.push_str(&format!("\nCommit: {sha}"))
            }
            Self::Clone { .. } => {
                detail.push_str(&format!("\nDestination: {}", root.join(name).display()))
            }
            _ => {}
        }
        Ok(detail)
    }

    pub async fn execute(&self, root: &Path, cancel: &AtomicBool) -> Result<String> {
        self.preview(root)?;
        let client = http()?;
        let grant = Service::GitHub.access(&client).await?;
        ensure!(
            grant.client_id.is_some(),
            "Reconnect GitHub with Sign in to choose repositories."
        );
        let api = Api {
            client: &client,
            token: &grant.access_token,
            origin: "https://api.github.com",
        };
        self.run(&api, root, cancel).await
    }

    async fn run(&self, api: &Api<'_>, root: &Path, cancel: &AtomicBool) -> Result<String> {
        let repo = self.repo();
        let (owner, name) = repo_parts(repo)?;
        let base = format!("/repos/{repo}");
        if !matches!(self, Self::Create { .. }) {
            api.check_selection(repo).await?;
        }
        ensure!(
            !cancel.load(Ordering::Acquire),
            "GitHub operation cancelled"
        );
        let value = match self {
            Self::Create { public, .. } => {
                let user = api.get("/user").await?;
                let personal = user["login"]
                    .as_str()
                    .context("Missing GitHub account")?
                    .eq_ignore_ascii_case(owner);
                let endpoint = if personal {
                    "/user/repos".to_owned()
                } else {
                    format!("/orgs/{owner}/repos")
                };
                let response = api
                    .request(Method::POST, &endpoint)
                    .json(&json!({"name": name, "private": !public,"auto_init":true}))
                    .send()
                    .await?;
                if response.status() == reqwest::StatusCode::FORBIDDEN {
                    let mut url = Url::parse("https://github.com/new")?;
                    url.query_pairs_mut()
                        .append_pair("owner", owner)
                        .append_pair("name", name)
                        .append_pair("visibility", if *public { "public" } else { "private" });
                    return confirm_on_github(url);
                }
                Service::GitHub.read_json(response).await?
            }
            Self::Fork { destination, .. } => {
                let (to_owner, to_name) = repo_parts(destination)?;
                let user = api.get("/user").await?;
                let mut body = json!({"name":to_name});
                if !user["login"]
                    .as_str()
                    .context("Missing GitHub account")?
                    .eq_ignore_ascii_case(to_owner)
                {
                    body["organization"] = json!(to_owner);
                }
                let response = api
                    .request(Method::POST, &format!("{base}/forks"))
                    .json(&body)
                    .send()
                    .await?;
                if response.status() == reqwest::StatusCode::FORBIDDEN {
                    return confirm_on_github(Url::parse(&format!(
                        "https://github.com/{repo}/fork"
                    ))?);
                }
                Service::GitHub.read_json(response).await?
            }
            Self::Clone { .. } => return clone_repo(root, repo, api.token, cancel).await,
            Self::PushCommit { branch, sha, .. } => {
                return push_commit(root, repo, branch, sha, api.token, cancel).await;
            }
            Self::Read { path, .. } | Self::Push { path, .. } => {
                let mut url = Url::parse(&format!("{}{base}/contents", api.origin))?;
                if !path.is_empty() {
                    url.path_segments_mut().unwrap().extend(path.split('/'));
                }
                if let Self::Push {
                    content,
                    branch,
                    message,
                    sha,
                    ..
                } = self
                {
                    let mut body = json!({"content":STANDARD.encode(content),"branch":branch,"message":message});
                    if let Some(sha) = sha {
                        body["sha"] = json!(sha);
                    }
                    api.json(api.with_url(Method::PUT, url).json(&body)).await?
                } else {
                    if let Self::Read {
                        branch: Some(branch),
                        ..
                    } = self
                    {
                        url.query_pairs_mut().append_pair("ref", branch);
                    }
                    let result = api.json(api.with_url(Method::GET, url)).await?;
                    if let Some(entries) = result.as_array() {
                        return Ok(serde_json::to_string(
                            &entries
                                .iter()
                                .map(|v| json!({"path":v["path"],"type":v["type"],"sha":v["sha"]}))
                                .collect::<Vec<_>>(),
                        )?);
                    }
                    ensure!(
                        result["type"] == "file" && result["encoding"] == "base64",
                        "Clone the repository to read this object."
                    );
                    let bytes = STANDARD.decode(
                        result["content"]
                            .as_str()
                            .context("Missing file data")?
                            .replace('\n', ""),
                    )?;
                    let text = String::from_utf8(bytes)
                        .context("Clone the repository to read a binary file.")?;
                    return Ok(format!(
                        "GitHub file {repo}/{path} · blob {}\n{text}",
                        result["sha"]
                    ));
                }
            }
            Self::Branch { branch, sha, .. } => {
                api.json(
                    api.request(Method::POST, &format!("{base}/git/refs"))
                        .json(&json!({"ref":format!("refs/heads/{branch}"),"sha":sha})),
                )
                .await?
            }
            Self::PullRequest {
                branch,
                base: target,
                source_repo,
                title,
                body,
                ..
            } => {
                let mut data = json!({"head":branch,"base":target,"title":title,"body":body});
                if let Some(source) = source_repo {
                    api.check_selection(source).await?;
                    let (from, name) = repo_parts(source)?;
                    data["head"] = json!(format!("{from}:{branch}"));
                    data["head_repo"] = json!(name);
                }
                api.json(
                    api.request(Method::POST, &format!("{base}/pulls"))
                        .json(&data),
                )
                .await?
            }
            Self::Merge { number, sha, .. } => {
                api.json(
                    api.request(Method::PUT, &format!("{base}/pulls/{number}/merge"))
                        .json(&json!({"sha":sha})),
                )
                .await?
            }
        };
        Ok(serde_json::to_string(
            &json!({"result":self.summary(),"url":value["html_url"],"commit":value["commit"]["sha"],"number":value["number"],"sha":value["sha"],"ref":value["ref"],"merged":value["merged"]}),
        )?)
    }
}

fn confirm_on_github(url: Url) -> Result<String> {
    webbrowser::open(url.as_str()).context("Open GitHub for confirmation")?;
    Ok(format!(
        "GitHub requires the account owner to finish this operation. Opened {url}. Completion is unverified. After creating it, select the repository in GitHub's Spindle installation settings."
    ))
}

struct Api<'a> {
    client: &'a Client,
    token: &'a str,
    origin: &'a str,
}
impl Api<'_> {
    fn with_url(&self, method: Method, url: Url) -> RequestBuilder {
        self.client
            .request(method, url)
            .bearer_auth(self.token)
            .header("Accept", "application/vnd.github+json")
    }
    fn request(&self, method: Method, path: &str) -> RequestBuilder {
        self.with_url(
            method,
            Url::parse(&format!("{}{path}", self.origin)).expect("validated GitHub path"),
        )
    }
    async fn json(&self, req: RequestBuilder) -> Result<Value> {
        let response = req.send().await?;
        if response.status() == reqwest::StatusCode::FORBIDDEN {
            bail!(
                "GitHub declined this operation. Check this repository’s Spindle installation permissions and branch rules."
            );
        }
        Service::GitHub.read_json(response).await
    }
    async fn get(&self, path: &str) -> Result<Value> {
        self.json(self.request(Method::GET, path)).await
    }

    async fn check_selection(&self, repo: &str) -> Result<()> {
        let (owner, _) = repo_parts(repo)?;
        // Public repositories can answer /repos even without an installation. Always
        // verify membership in *this user's* app installations before touching one.
        for page in 1.. {
            let data = self
                .get(&format!("/user/installations?per_page=30&page={page}"))
                .await?;
            let installs = data["installations"]
                .as_array()
                .context("Missing GitHub installations")?;
            for install in installs.iter().filter(|i| {
                i["account"]["login"]
                    .as_str()
                    .is_some_and(|v| v.eq_ignore_ascii_case(owner))
            }) {
                let id = install["id"].as_u64().context("Missing installation ID")?;
                for n in 1.. {
                    let data = self
                        .get(&format!(
                            "/user/installations/{id}/repositories?per_page=30&page={n}"
                        ))
                        .await?;
                    let repos = data["repositories"]
                        .as_array()
                        .context("Missing selected repositories")?;
                    if repos.iter().any(|r| {
                        r["full_name"]
                            .as_str()
                            .is_some_and(|v| v.eq_ignore_ascii_case(repo))
                    }) {
                        return Ok(());
                    }
                    if repos.len() < 30 {
                        break;
                    }
                }
            }
            if installs.len() < 30 {
                break;
            }
        }
        bail!(
            "{repo} is outside this connection. Choose the repository in Settings › Connectors › GitHub › Manage."
        )
    }
}

async fn clone_repo(root: &Path, repo: &str, token: &str, cancel: &AtomicBool) -> Result<String> {
    let (_, name) = repo_parts(repo)?;
    let destination = root.join(name);
    let stage = tempfile::tempdir_in(root)?;
    let empty = tempfile::tempdir()?;
    let checkout = stage.path().join("checkout");
    let remote = format!("https://github.com/{repo}.git");
    let mut git = isolated_git(empty.path());
    authenticate_git(&mut git, &remote, token);
    git.args([
        "clone",
        "--template=",
        "--no-recurse-submodules",
        "--",
        &remote,
    ])
    .arg(&checkout);
    run_git(git, cancel).await?;
    publish_checkout(&checkout, &destination)?;
    Ok(format!(
        "Cloned {repo} to {} including Git history.",
        destination.display()
    ))
}

fn isolated_git(empty: &Path) -> tokio::process::Command {
    let mut git = tokio::process::Command::new("git");
    for (name, _) in std::env::vars_os().filter(|(name, _)| {
        name.to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("GIT_")
    }) {
        git.env_remove(name);
    }
    git.current_dir(empty)
        .env("GIT_CEILING_DIRECTORIES", empty.parent().unwrap())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", empty.join("empty-config"))
        .env("GIT_ALLOW_PROTOCOL", "https")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args([
            "-c",
            "credential.helper=",
            "-c",
            "http.followRedirects=false",
            "-c",
            "core.symlinks=false",
            "-c",
            "core.hooksPath=",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    git.creation_flags(0x0800_0000);
    git
}

fn authenticate_git(git: &mut tokio::process::Command, remote: &str, token: &str) {
    let auth = STANDARD.encode(format!("x-access-token:{token}"));
    git.env("GIT_CONFIG_COUNT", "1")
        .env("GIT_CONFIG_KEY_0", format!("http.{remote}.extraHeader"))
        .env("GIT_CONFIG_VALUE_0", format!("Authorization: Basic {auth}"));
}

async fn push_commit(
    root: &Path,
    repo: &str,
    branch: &str,
    sha: &str,
    token: &str,
    cancel: &AtomicBool,
) -> Result<String> {
    let (_, name) = repo_parts(repo)?;
    let gitdir = if root.join(name).join(".git").is_dir() {
        root.join(name).join(".git")
    } else {
        root.join(".git")
    };
    let objects = gitdir
        .join("objects")
        .canonicalize()
        .context("Choose a project containing the cloned repository and commit.")?;
    let root = root.canonicalize()?;
    let config = gitdir.join("config").canonicalize()?;
    ensure!(
        objects.starts_with(&root)
            && config.starts_with(&root)
            && !objects.join("info/alternates").exists(),
        "Choose a self-contained project checkout."
    );
    let scratch = tempfile::tempdir()?;
    let empty = scratch.path();
    let remote = format!("https://github.com/{repo}.git");
    let out = isolated_git(empty)
        .args(["config", "--no-includes", "--file"])
        .arg(config)
        .args(["--get", "remote.origin.url"])
        .stdout(std::process::Stdio::piped())
        .output()
        .await?;
    let url = std::str::from_utf8(&out.stdout)?.trim();
    ensure!(
        out.status.success()
            && url
                .trim_end_matches(".git")
                .eq_ignore_ascii_case(remote.trim_end_matches(".git")),
        "The local checkout belongs to a different repository."
    );
    // Only borrow the checkout's objects. Its hooks, remotes, filters and URL rewrites must
    // never run with the connector credential.
    let bare = empty.join("isolated.git");
    let mut init = isolated_git(empty);
    init.args(["init", "--bare", "--template="]).arg(&bare);
    run_git(init, cancel).await?;
    let mut push = isolated_git(empty);
    push.arg("--git-dir")
        .arg(&bare)
        .env("GIT_ALTERNATE_OBJECT_DIRECTORIES", objects)
        .args([
            "push",
            "--no-verify",
            "--",
            &remote,
            &format!("{sha}:refs/heads/{branch}"),
        ]);
    authenticate_git(&mut push, &remote, token);
    run_git(push, cancel).await?;
    Ok(format!("Pushed {sha} to {repo} on {branch}."))
}

async fn run_git(mut git: tokio::process::Command, cancel: &AtomicBool) -> Result<()> {
    ensure!(!cancel.load(Ordering::Acquire), "Git operation cancelled");
    let mut child = git
        .spawn()
        .context("Install Git on this device to clone or push a commit")?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(600);
    loop {
        if cancel.load(Ordering::Acquire) || std::time::Instant::now() > deadline {
            let _ = child.kill().await;
            bail!("Git operation cancelled or timed out");
        }
        if let Some(status) = child.try_wait()? {
            ensure!(
                status.success(),
                "Git declined the operation. Check the commit, branch rules, Contents access and available disk space."
            );
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    Ok(())
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn publish_checkout(from: &Path, to: &Path) -> Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let from = CString::new(from.as_os_str().as_bytes())?;
    let to = CString::new(to.as_os_str().as_bytes())?;
    let result = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            1u32,
        )
    };
    if result < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        Json, Router,
        routing::{get, put},
    };
    use std::sync::{Arc, atomic::AtomicUsize};

    #[tokio::test]
    async fn only_selected_repositories_receive_the_exact_approved_push() {
        let hits = Arc::new(AtomicUsize::new(0));
        let wrote = hits.clone();
        let router = Router::new()
            .route(
                "/user/installations",
                get(|| async {
                    Json(json!({"installations":[{"id":7,"account":{"login":"testing"}}]}))
                }),
            )
            .route(
                "/user/installations/7/repositories",
                get(|| async { Json(json!({"repositories":[{"full_name":"testing/selected"}]})) }),
            )
            .route(
                "/repos/testing/selected/contents/notes.md",
                put(move |Json(body): Json<Value>| async move {
                    assert_eq!(body["branch"], "work");
                    assert_eq!(body["content"], STANDARD.encode("new"));
                    assert_eq!(body["sha"], "a".repeat(40));
                    wrote.fetch_add(1, Ordering::Relaxed);
                    Json(json!({"commit":{"sha":"updated"}}))
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let worker = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let client = Client::builder().no_proxy().build().unwrap();
        let api = Api {
            client: &client,
            token: "test-only",
            origin: &origin,
        };
        let root = tempfile::tempdir().unwrap();
        let cancel = AtomicBool::new(false);
        let action = |repo: &str| Action::Push {
            repo: repo.into(),
            branch: "work".into(),
            path: "notes.md".into(),
            content: "new".into(),
            message: "Update notes".into(),
            sha: Some("a".repeat(40)),
        };
        let denied = action("testing/other")
            .run(&api, root.path(), &cancel)
            .await
            .unwrap_err();
        assert!(denied.to_string().contains("outside this connection"));
        assert_eq!(hits.load(Ordering::Relaxed), 0);
        let allowed = action("testing/selected");
        assert!(allowed.preview(root.path()).unwrap().contains("notes.md"));
        assert!(
            allowed
                .run(&api, root.path(), &cancel)
                .await
                .unwrap()
                .contains("updated")
        );
        assert_eq!(hits.load(Ordering::Relaxed), 1);
        assert!(repo_parts("testing/../other").is_err());
        assert!(!branch_ok("main:other"));
        worker.abort();
    }
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn publish_checkout(from: &Path, to: &Path) -> Result<()> {
    ensure!(
        to.symlink_metadata().is_err(),
        "The clone destination already exists"
    );
    Ok(std::fs::rename(from, to)?)
}
