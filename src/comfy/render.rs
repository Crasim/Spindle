use anyhow::{Context, Result, bail, ensure};
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::watch;
use tokio::time::{sleep, timeout};
use tokio_tungstenite::{
    connect_async_with_config,
    tungstenite::{Message, protocol::WebSocketConfig},
};

const POLL: Duration = Duration::from_secs(2);
const READ_TIMEOUT: Duration = Duration::from_secs(8);
const OUTAGE: Duration = Duration::from_secs(120);
const LIVE_LIMIT: Duration = Duration::from_secs(60 * 60);
const QUEUE_CHECK: Duration = Duration::from_secs(15);

enum QueueState {
    Running,
    Pending,
    Missing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Progress {
    pub label: String,
    pub steps: Option<(u64, u64)>,
}

pub(crate) type ProgressTx = watch::Sender<Progress>;

impl Progress {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            steps: None,
        }
    }
}

pub(super) fn report(status: Option<&ProgressTx>, progress: Progress) {
    if let Some(status) = status {
        status.send_if_modified(|current| {
            if *current == progress {
                return false;
            }
            *current = progress;
            true
        });
    }
}

pub(super) struct Job<'a> {
    pub http: &'a reqwest::Client,
    pub base: &'a str,
    pub graph: &'a Value,
    pub id: &'a str,
    pub client_id: &'a str,
    pub progress: Option<&'a ProgressTx>,
    pub cancel: &'a AtomicBool,
}

impl Job<'_> {
    pub async fn wait(&self) -> Result<Value> {
        report(self.progress, Progress::new("Queued in ComfyUI"));
        tokio::select! {
            result = self.history() => result,
            _ = self.watch_socket(), if self.progress.is_some() => unreachable!("progress watcher does not finish"),
        }
    }

    async fn history(&self) -> Result<Value> {
        let started = Instant::now();
        let mut unavailable = None;
        let mut next_queue_check = QUEUE_CHECK;
        let mut missing = false;
        loop {
            if self.cancel.load(Ordering::Relaxed) {
                let _ = self
                    .http
                    .post(format!("{}/queue", self.base))
                    .timeout(READ_TIMEOUT)
                    .json(&json!({"delete": [self.id]}))
                    .send()
                    .await;
                // Older servers interrupt whichever prompt is active, regardless of the ID.
                if self
                    .json("jobs")
                    .await
                    .is_ok_and(|job| job["status"] == "in_progress")
                {
                    let _ = self
                        .http
                        .post(format!("{}/interrupt", self.base))
                        .timeout(READ_TIMEOUT)
                        .json(&json!({"prompt_id": self.id}))
                        .send()
                        .await;
                }
                bail!("Stopped");
            }
            ensure!(
                started.elapsed() < LIVE_LIMIT,
                "ComfyUI job {} did not finish in time. Check its queue before retrying.",
                self.id
            );
            let history = match self.json("history").await {
                Ok(history) => {
                    if unavailable.take().is_some() {
                        self.replace_reconnecting(Progress::new(
                            "Reconnected · waiting for ComfyUI",
                        ));
                    }
                    history
                }
                Err(error) => {
                    let since = unavailable.get_or_insert_with(Instant::now);
                    ensure!(
                        since.elapsed() < OUTAGE,
                        "Could not reconnect to ComfyUI job {}: {error:#}",
                        self.id
                    );
                    report(self.progress, Progress::new("Reconnecting to ComfyUI"));
                    sleep(POLL).await;
                    continue;
                }
            };
            if let Some(entry) = history.get(self.id) {
                let status = &entry["status"];
                if status["status_str"] == "error" {
                    let message = status["messages"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|message| message[0] == "execution_error")
                        .map(|message| {
                            let error = &message[1];
                            format!(
                                "node {} {}: {}",
                                error["node_id"].as_str().unwrap_or("?"),
                                error["node_type"].as_str().unwrap_or(""),
                                error["exception_message"]
                                    .as_str()
                                    .unwrap_or("the workflow failed")
                                    .trim()
                            )
                        })
                        .unwrap_or_else(|| "the workflow failed".into());
                    bail!("ComfyUI job {}: {message}", self.id);
                }
                if status["completed"] == true {
                    return Ok(entry.clone());
                }
            } else if started.elapsed() >= next_queue_check {
                next_queue_check = started.elapsed() + QUEUE_CHECK;
                match self.queue_state().await {
                    Some(QueueState::Running) => {
                        missing = false;
                        if let Some(progress) = self.progress {
                            progress.send_if_modified(|status| {
                                if status.label != "Queued in ComfyUI" {
                                    return false;
                                }
                                *status = Progress::new("Rendering in ComfyUI");
                                true
                            });
                        }
                    }
                    Some(QueueState::Pending) => missing = false,
                    Some(QueueState::Missing) => {
                        ensure!(
                            !missing,
                            "Job {} disappeared from ComfyUI's queue and history. Check whether the server restarted or the job was removed.",
                            self.id
                        );
                        missing = true;
                    }
                    None => ensure!(
                        started.elapsed() < super::COMFY_JOB_LIMIT,
                        "Could not confirm the status of ComfyUI job {}. Check its queue before retrying.",
                        self.id
                    ),
                }
            }
            sleep(POLL).await;
        }
    }

    async fn json(&self, route: &str) -> Result<Value> {
        let base = if route == "jobs" {
            format!(
                "{}/api",
                self.base.strip_suffix("/api").unwrap_or(self.base)
            )
        } else {
            self.base.to_owned()
        };
        let url = format!("{base}/{route}/{}", self.id);
        timeout(
            READ_TIMEOUT,
            crate::comfy_api::get_json(self.http, &url, 64 << 20),
        )
        .await
        .context("ComfyUI did not respond")?
    }

    async fn queue_state(&self) -> Option<QueueState> {
        let url = format!("{}/queue", self.base);
        let Ok(Ok(queue)) = timeout(
            READ_TIMEOUT,
            crate::comfy_api::get_json(self.http, &url, 64 << 20),
        )
        .await
        else {
            return None;
        };
        let contains = |key: &str| {
            queue[key]
                .as_array()
                .map(|jobs| jobs.iter().any(|job| job[1] == self.id))
        };
        Some(if contains("queue_running")? {
            QueueState::Running
        } else if contains("queue_pending")? {
            QueueState::Pending
        } else {
            QueueState::Missing
        })
    }

    fn replace_reconnecting(&self, progress: Progress) {
        if let Some(status) = self.progress {
            status.send_if_modified(|current| {
                if current.label != "Reconnecting to ComfyUI" {
                    return false;
                }
                *current = progress;
                true
            });
        }
    }

    async fn watch_socket(&self) -> ! {
        let mut base = reqwest::Url::parse(self.base).expect("validated ComfyUI URL");
        let scheme = if base.scheme() == "https" {
            "wss"
        } else {
            "ws"
        };
        let _ = base.set_scheme(scheme);
        let path = format!("{}/ws", base.path().trim_end_matches('/'));
        base.set_path(&path);
        base.query_pairs_mut()
            .append_pair("clientId", self.client_id);
        let mut configured = base.clone();
        if let Some(path) = path.strip_suffix("/api/ws") {
            configured.set_path(&format!("{path}/ws"));
        }
        let mut attached = false;
        let mut delay = POLL;
        loop {
            let config = WebSocketConfig::default()
                .max_message_size(Some(8 << 20))
                .max_frame_size(Some(8 << 20));
            if let Ok(Ok((mut socket, _))) = timeout(
                READ_TIMEOUT,
                connect_async_with_config(configured.as_str(), Some(config), false),
            )
            .await
            {
                let mut node = None;
                attached = true;
                delay = POLL;
                self.replace_reconnecting(Progress::new("Reconnected · waiting for ComfyUI"));
                while let Some(Ok(message)) = socket.next().await {
                    let Message::Text(text) = message else {
                        if matches!(message, Message::Close(_)) {
                            break;
                        }
                        continue;
                    };
                    if let Ok(event) = serde_json::from_str(&text)
                        && let Some(progress) =
                            event_progress(self.graph, self.id, &event, &mut node)
                    {
                        report(self.progress, progress);
                    }
                }
            } else if configured != base {
                std::mem::swap(&mut configured, &mut base);
            }
            if attached {
                report(self.progress, Progress::new("Reconnecting to ComfyUI"));
            }
            sleep(delay).await;
            delay = (delay * 2).min(Duration::from_secs(20));
        }
    }
}

fn event_progress(
    graph: &Value,
    id: &str,
    event: &Value,
    active: &mut Option<String>,
) -> Option<Progress> {
    let data = &event["data"];
    let kind = event["type"].as_str()?;
    // ComfyUI's reconnect snapshot can omit the ID on its per-client executing message.
    if data["prompt_id"]
        .as_str()
        .map_or(kind != "executing" || data["node"].is_null(), |prompt| {
            prompt != id
        })
    {
        return None;
    }
    match kind {
        "execution_start" => Some(Progress::new("Starting workflow")),
        "execution_success" => Some(Progress::new("Retrieving images")),
        "executing" => {
            let node = data["node"].as_str()?;
            let class = graph[node]["class_type"].as_str()?;
            *active = Some(node.to_owned());
            let label = if class.contains("Sampler") {
                "Sampling"
            } else if class.contains("Loader") {
                "Loading model"
            } else if class == "VAEDecode" {
                "Decoding image"
            } else if class == "SaveImage" {
                "Saving image"
            } else {
                class
            };
            Some(Progress::new(label))
        }
        "progress" => {
            let node = data["node"].as_str().or(active.as_deref())?;
            let class = graph[node]["class_type"].as_str()?;
            let (value, max) = (data["value"].as_u64()?, data["max"].as_u64()?);
            if max == 0 || value > max {
                return None;
            }
            let action = if class.contains("Sampler") {
                "Sampling"
            } else {
                class
            };
            Some(Progress {
                label: format!("{action} {value} of {max}"),
                steps: Some((value, max)),
            })
        }
        _ => None,
    }
}
