//! Conversation-local story takes. ComfyUI owns the reference images and ancestry.
//! A durable submission record separates rendering from collecting an existing job.
use crate::{comfy, comfy_api};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Workflow {
    #[default]
    Sdxl,
    Flux3,
}

impl Workflow {
    pub fn title(self) -> &'static str {
        match self {
            Self::Sdxl => "SDXL",
            Self::Flux3 => "FLUX.3",
        }
    }

    fn template(self) -> Result<Value> {
        Ok(serde_json::from_str(match self {
            Self::Sdxl => include_str!("story/sdxl.json"),
            Self::Flux3 => include_str!("story/flux3.json"),
        })?)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    #[default]
    Continue,
    Retry,
    Branch(u32),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Prompt {
    pub scene: String,
    pub notes: String,
    pub action: Action,
    pub seed: u64,
    pub parent: u32,
    pub first: u32,
    pub id: Option<String>,
    #[serde(default)]
    pub node_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Take {
    pub n: u32,
    pub prompt: Prompt,
    pub image: Descriptor,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Descriptor {
    filename: String,
    subfolder: String,
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Draft {
    pub notes: String,
    pub scene: String,
    pub action: Action,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Story {
    pub key: String,
    pub title: String,
    pub backend: String,
    pub workflow: Workflow,
    pub draft: Draft,
    pub takes: Vec<Take>,
    pub current: u32,
    pub pending: Option<Prompt>,
    pub failure: Option<String>,
    revision: u64,
}

fn valid_key(key: &str) -> bool {
    key.strip_prefix("story_")
        .is_some_and(|k| k.len() == 32 && k.bytes().all(|c| c.is_ascii_hexdigit()))
}

fn atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(path.parent().context("Missing story folder")?)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

/// The local library is outside the model's project. Never derive paths from story titles.
pub fn library(workspace: &Path, chat: u64) -> PathBuf {
    let hash = ring::digest::digest(
        &ring::digest::SHA256,
        workspace.as_os_str().as_encoded_bytes(),
    );
    crate::runtime::data_dir()
        .join("story-scenes")
        .join(crate::sync::core::hex(&hash.as_ref()[..16]))
        .join(chat.to_string())
}

pub fn list(dir: &Path) -> Result<Vec<(String, String)>> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut rows = Vec::new();
    for item in fs::read_dir(dir)? {
        let item = item?;
        if !item.file_type()?.is_dir() {
            continue;
        }
        let key = item.file_name().to_string_lossy().into_owned();
        if valid_key(&key)
            && let Ok(story) = Story::open(dir, &key)
        {
            rows.push((key, story.title));
        }
    }
    rows.sort_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(&b.0)));
    Ok(rows)
}

pub fn selected(dir: &Path) -> Result<Option<Story>> {
    if !dir.join("current").exists() {
        return Ok(None);
    }
    let key = fs::read_to_string(dir.join("current"))?;
    Story::open(dir, &key).map(Some)
}

impl Story {
    pub fn new(dir: &Path, title: &str, backend: &str, workflow: Workflow) -> Result<Self> {
        ensure!(
            !title.trim().is_empty() && title.len() <= 240,
            "Enter a short story title"
        );
        let backend = comfy::address(backend)?;
        let url = reqwest::Url::parse(&backend)?;
        ensure!(
            url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none(),
            "Use a ComfyUI address without credentials"
        );
        let key = format!(
            "story_{}",
            crate::sync::core::hex(&crate::vault::random::<16>()?)
        );
        let mut story = Story {
            key,
            title: title.trim().into(),
            workflow,
            backend,
            draft: Draft::default(),
            takes: vec![],
            current: 0,
            pending: None,
            failure: None,
            revision: 0,
        };
        fs::create_dir_all(dir)?;
        fs::create_dir(dir.join(&story.key))?;
        story.save(dir)?;
        story.select(dir)?;
        Ok(story)
    }

    pub fn select(&self, dir: &Path) -> Result<()> {
        atomic(&dir.join("current"), self.key.as_bytes())
    }

    pub fn open(dir: &Path, key: &str) -> Result<Self> {
        ensure!(valid_key(key), "Invalid story key");
        let story: Story = serde_json::from_slice(&fs::read(dir.join(key).join("story.json"))?)?;
        ensure!(story.key == key, "Mismatched story key");
        Ok(story)
    }

    fn lock(&self, dir: &Path) -> Result<fs::File> {
        ensure!(valid_key(&self.key), "Invalid story key");
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dir.join(&self.key).join("job.lock"))?;
        lock.try_lock()
            .context("This story already has an active job")?;
        if self.revision > 0 {
            ensure!(
                Self::open(dir, &self.key)?.revision == self.revision,
                "This story changed elsewhere. Reopen it to load the latest take."
            );
        }
        Ok(lock)
    }

    pub fn save(&mut self, dir: &Path) -> Result<()> {
        let _lock = self.lock(dir)?;
        self.store(dir)
    }

    fn store(&mut self, dir: &Path) -> Result<()> {
        self.revision += 1;
        let result = atomic(
            &dir.join(&self.key).join("story.json"),
            &serde_json::to_vec_pretty(self)?,
        );
        if result.is_err() {
            self.revision -= 1;
        }
        result
    }

    pub fn image_path(&self, dir: &Path, n: u32) -> PathBuf {
        dir.join(&self.key).join(format!("take-{n}.png"))
    }

    fn plan(&self) -> Result<Prompt> {
        ensure!(
            self.pending.is_none(),
            "Check the previous job before submitting again"
        );
        let last = self.takes.last();
        let base = match self.draft.action {
            Action::Continue => last,
            Action::Retry => {
                let prior = last.context("Render the first scene before retrying")?;
                self.takes.iter().find(|t| t.n == prior.prompt.parent)
            }
            Action::Branch(n) => Some(
                self.takes
                    .iter()
                    .find(|t| t.n == n)
                    .context("Select an existing take")?,
            ),
        };
        let retry = self.draft.action == Action::Retry;
        let mut scene = self.draft.scene.trim();
        if retry && scene.is_empty() {
            scene = &last.unwrap().prompt.scene;
        }
        ensure!(
            !scene.is_empty() && scene.len() <= 16000,
            "Describe the next scene in up to 16 KB"
        );
        let mut notes = self.draft.notes.trim();
        if notes.is_empty()
            && let Some(t) = if retry { last } else { base }
        {
            notes = &t.prompt.notes;
        }
        ensure!(notes.len() <= 16000, "Keep story notes under 16 KB");
        let seed = u64::from_le_bytes(crate::vault::random::<8>()?) & ((1 << 53) - 1);
        Ok(Prompt {
            action: self.draft.action,
            scene: scene.into(),
            notes: notes.into(),
            parent: base.map_or(0, |t| t.n),
            first: base.map_or(0, |t| t.prompt.first),
            seed,
            id: None,
            node_error: None,
        })
    }

    fn graph(&self, p: &Prompt) -> Result<Value> {
        let mut graph = self.workflow.template()?;
        let (action, take) = match p.action {
            Action::Continue => ("Continue", 1),
            Action::Retry => ("Retry latest", 1),
            Action::Branch(n) => ("Continue from take", n),
        };
        let input = &mut graph["20"]["inputs"];
        input["story_name"] = json!(self.key);
        input["story_notes"] = json!(p.notes);
        input["next_scene"] = json!(p.scene);
        input["action"] = json!(action);
        input["take"] = json!(take);
        graph["7"]["inputs"]["seed"] = json!(p.seed);
        ensure!(
            graph["6"]["inputs"]["batch_size"] == 1,
            "Story workflow must produce one image"
        );
        Ok(graph)
    }
}

fn job_id(text: &str) -> bool {
    (1..=128).contains(&text.len())
        && text
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

fn validate(graph: &Value, info: &Value) -> Result<()> {
    let issues = comfy_api::check(graph, info, &Default::default());
    ensure!(
        issues.is_empty(),
        "This workflow is unavailable on this server. {}",
        issues.join("\n")
    );
    Ok(())
}

fn output(key: &str, entry: &Value) -> Result<(u32, Descriptor)> {
    ensure!(
        entry["status"]["completed"] == true && entry["status"]["status_str"] == "success",
        "The story job did not complete successfully"
    );
    let image: Descriptor = serde_json::from_value(entry["outputs"]["9"]["images"][0].clone())
        .context(
            "ComfyUI returned no saved scene from node 9. A recap alone cannot advance the story.",
        )?;
    let folder = image.subfolder.replace('\\', "/");
    ensure!(
        folder == format!("Stories/Story-{key}") && image.kind == "output",
        "Scene belongs to a different story"
    );
    let raw = image
        .filename
        .strip_prefix("scene_")
        .and_then(|s| s.strip_suffix("_.png"))
        .filter(|s| s.len() >= 5 && s.bytes().all(|v| v.is_ascii_digit()))
        .context("Invalid scene filename")?;
    let n = raw.parse::<u32>()?;
    ensure!(n > 0, "Invalid story take");
    Ok((n, image))
}

impl Story {
    pub async fn run(&mut self, dir: &Path, server: &str, resume: bool) -> Result<()> {
        self.run_at_quality(dir, server, resume, false).await
    }

    async fn run_at_quality(
        &mut self,
        dir: &Path,
        server: &str,
        resume: bool,
        reduced: bool,
    ) -> Result<()> {
        let _lock = self.lock(dir)?;
        ensure!(
            self.backend == comfy::address(server)?,
            "Select the original ComfyUI server to resume this story"
        );
        ensure!(
            resume == self.pending.is_some(),
            "Check the outstanding job before requesting another take"
        );
        let http = comfy::client()?;
        let base = comfy_api::endpoint(&http, &self.backend).await?;
        self.failure = None;
        let result = self.collect(dir, &http, &base, reduced).await;
        if let Err(e) = &result {
            self.failure = Some(format!("{e:#}").chars().take(1200).collect());
        }
        self.store(dir)?;
        result
    }

    async fn collect(
        &mut self,
        dir: &Path,
        http: &reqwest::Client,
        base: &str,
        reduced: bool,
    ) -> Result<()> {
        if self.pending.is_none() {
            let prompt = self.plan()?;
            let mut graph = self.graph(&prompt)?;
            if reduced && cfg!(test) {
                graph["6"]["inputs"]["width"] = json!(512);
                graph["6"]["inputs"]["height"] = json!(512);
                graph["7"]["inputs"]["steps"] = json!(if self.workflow == Workflow::Sdxl {
                    10
                } else {
                    4
                });
                for id in ["22", "23"] {
                    if graph[id]["inputs"]["megapixels"].is_number() {
                        graph[id]["inputs"]["megapixels"] = json!(0.25);
                    }
                }
            }
            let info = comfy_api::object_info(http, base).await?;
            validate(&graph, &info)?;
            // A lost response must not cause another POST on restart.
            self.pending = Some(prompt);
            self.store(dir)?;
            let response = http
                .post(format!("{base}/prompt"))
                .json(&json!({"prompt": graph}))
                .send()
                .await?;
            let status = response.status();
            let reply: Value = response.json().await?;
            let errors = reply
                .get("node_errors")
                .filter(|e| !e.is_null() && !e.as_object().is_some_and(|v| v.is_empty()));
            let problem = errors.or_else(|| reply.get("error").filter(|v| !v.is_null()));
            let id = reply["prompt_id"].as_str().filter(|v| job_id(v));
            if let Some(id) = id {
                let job = self.pending.as_mut().unwrap();
                job.id = Some(id.into());
                if !status.is_success() || problem.is_some() {
                    job.node_error = Some(
                        format!(
                            "Workflow had node errors ({status}): {}",
                            problem.unwrap_or(&Value::Null)
                        )
                        .chars()
                        .take(600)
                        .collect(),
                    );
                }
                self.store(dir)?;
            } else {
                if status.is_client_error() || problem.is_some() {
                    self.pending = None;
                }
                bail!(
                    "No job ID from ComfyUI ({status}). {}",
                    problem.unwrap_or(&Value::Null)
                );
            }
        }
        let job = self.pending.as_ref().unwrap();
        let id = match job.id.clone() {
            Some(id) => id,
            None => {
                let history =
                    comfy_api::get_json(http, &format!("{base}/history?max_items=100"), 64 << 20)
                        .await?;
                let queue = comfy_api::get_json(http, &format!("{base}/queue"), 8 << 20).await?;
                let id = recover_id(&self.key, job.seed, &history, &queue)
                    .context("No matching job found yet. Check the original server. No scene was resubmitted.")?;
                self.pending.as_mut().unwrap().id = Some(id.clone());
                self.store(dir)?;
                id
            }
        };
        ensure!(job_id(&id), "Invalid ComfyUI job ID");
        let start = Instant::now();
        let entry = loop {
            let history =
                comfy_api::get_json(http, &format!("{base}/history/{id}"), 32 << 20).await?;
            if let Some(row) = history.get(&id) {
                if row["status"]["status_str"] == "error"
                    || row["status"]["status_str"] == "interrupted"
                {
                    let error = row["status"]["messages"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find_map(|msg| msg[1]["exception_message"].as_str())
                        .unwrap_or("Check the ComfyUI job log");
                    self.pending = None;
                    bail!("Story job {id} failed. {error}");
                }
                if row["status"]["completed"] == true {
                    break row.clone();
                }
            }
            ensure!(
                start.elapsed() < Duration::from_secs(3600),
                "Job {id} may still be running. Check the saved job again."
            );
            if start.elapsed() > Duration::from_secs(10)
                && history.get(&id).is_none()
                && let Ok(q) = comfy_api::get_json(http, &format!("{base}/queue"), 8 << 20).await
                && !comfy_api::queued_here(&q, &id)
            {
                bail!(
                    "Job {id} is absent from history and queue. Check the original server. No duplicate was submitted."
                );
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        };
        // A finished recap without a saved image is a terminal failure. Keep the
        // draft so the user can correct it. Ambiguous outcomes stay pending.
        if !entry["outputs"]["9"]["images"]
            .as_array()
            .is_some_and(|v| !v.is_empty())
        {
            let reason = self.pending.take().and_then(|p| p.node_error)
                .unwrap_or_else(|| "ComfyUI returned no saved scene from node 9. A recap alone cannot advance the story.".into());
            bail!("{reason}");
        }
        if let Some(reason) = &self.pending.as_ref().unwrap().node_error {
            bail!("{reason}");
        }
        let (n, image) = output(&self.key, &entry)?;
        ensure!(
            self.takes.last().is_none_or(|prior| n > prior.n),
            "ComfyUI returned a previously saved take"
        );
        let mut reply = http
            .get(format!("{base}/view"))
            .query(&[
                ("filename", &image.filename),
                ("subfolder", &image.subfolder),
                ("type", &image.kind),
            ])
            .send()
            .await?
            .error_for_status()?;
        let bytes = comfy::read_response(&mut reply, 64 << 20).await?;
        let path = self.image_path(dir, n);
        tokio::task::spawn_blocking(move || -> Result<()> {
            let pic = decode(&bytes)?;
            crate::media_quality::picture(&pic)?;
            atomic(&path, &bytes)
        })
        .await??;
        let mut prompt = self.pending.take().unwrap();
        if prompt.first == 0 {
            prompt.first = n;
        }
        self.draft = Draft {
            notes: prompt.notes.clone(),
            ..Default::default()
        };
        self.takes.push(Take { n, prompt, image });
        self.current = n;
        Ok(())
    }
}

pub fn decode(bytes: &[u8]) -> Result<image::DynamicImage> {
    let mut reader =
        image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 << 20);
    reader.limits(limits);
    Ok(reader.decode()?)
}

fn recover_id(key: &str, seed: u64, history: &Value, queue: &Value) -> Option<String> {
    let completed = history
        .as_object()
        .into_iter()
        .flat_map(|o| o.values())
        .map(|v| &v["prompt"]);
    let active = ["queue_running", "queue_pending"]
        .into_iter()
        .flat_map(|k| queue[k].as_array().into_iter().flatten());
    let ids = completed
        .chain(active)
        .filter_map(|a| {
            if a[2]["20"]["inputs"]["story_name"] != key || a[2]["7"]["inputs"]["seed"] != seed {
                return None;
            }
            a[1].as_str().filter(|id| job_id(id))
        })
        .collect::<std::collections::BTreeSet<_>>();
    (ids.len() == 1).then(|| ids.first().unwrap().to_string())
}
