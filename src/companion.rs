//! One user-opened native session. Keep the passive observer and the optional
//! one-shot worker tool on separate, ephemeral loopback capabilities.
use crate::{
    automation::{self, Observation},
    providers::route,
};
use anyhow::{Context, Result, bail, ensure};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};

pub(crate) mod launch;
pub(crate) use launch::{Session, Watch, cli, start};
#[cfg(test)]
mod tests;
#[cfg(test)]
mod skill_qa;

const MAX_WORKERS: usize = 8;
const CLOUD: &str = "@ollama-cloud/";
const LOCAL: &str = "http://127.0.0.1:11434/api";
pub(crate) fn valid(model: &str) -> bool {
    let (origin, tag) = route(model);
    matches!(origin, "ollama" | "ollama-cloud")
        && !tag.is_empty()
        && tag.len() <= 160
        && tag
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".:_/-".contains(&b))
        && (model == tag || model.starts_with(CLOUD))
}

// The workspace owner serializes reservations with ordinary Spindle calls.
// No background tool can ask this endpoint to execute a prompt or approve work.
pub(crate) fn account(
    state: &mut crate::state::State,
    models: &[String],
    op: &str,
    model: Option<&str>,
    text: &str,
) -> Result<Value> {
    if op == "companion-policy" {
        return Ok(json!({"codex":!state.development_only && state.household_reserve==0}));
    }
    let model = model
        .filter(|m| valid(m))
        .context("Unexpected worker route")?;
    let detail: Value = serde_json::from_str(text)?;
    if op == "companion-usage" {
        let obs = Observation {
            input: detail["input"].as_u64().unwrap_or(0).min(1_000_000),
            output: detail["output"].as_u64().unwrap_or(0).min(1_000_000),
            helper: true,
            ..Default::default()
        };
        crate::engine::record_inference_usage(state, model, &obs);
        return Ok(json!({"ok":true}));
    }
    ensure!(
        op == "companion-reserve" && models.iter().any(|m| m == model),
        "Worker is not in Spindle's current model list. Refresh models before starting a new session."
    );
    ensure!(
        crate::ollama::enabled()
            && matches!(
                crate::ollama::endpoint().as_str(),
                "http://127.0.0.1:11434" | "http://localhost:11434"
            ),
        "This mode requires the local Ollama service on port 11434."
    );
    if model.starts_with(CLOUD) {
        let used = detail["used"].as_f64().context("No current cloud usage")?;
        ensure!(
            (0.0..100.).contains(&used) && used < f64::from(state.automation.reported_percent),
            "Ollama usage reached your configured limit"
        );
    }
    state
        .automation
        .select(model, &[], &[], automation::now())
        .map_err(|e| anyhow::anyhow!(e.reason))?;
    state.automation.debit(model);
    Ok(json!({"ok":true}))
}

async fn control(root: PathBuf, req: Value) -> Result<Value> {
    tokio::task::spawn_blocking(move || crate::control::request(&root, req)).await?
}

#[derive(Clone)]
struct Worker {
    root: PathBuf,
    client: reqwest::Client,
    models: Arc<Vec<String>>,
    jobs: Arc<Mutex<BTreeMap<String, (String, Option<Result<String, String>>)>>>,
    events: mpsc::SyncSender<Value>,
}

fn check_balance(v: &Value) -> Result<f64> {
    let mut usage = crate::usage::CloudUsage::default();
    usage.balance(v)?;
    ensure!(
        usage.purchased == Some(0.) && !usage.windows.is_empty(),
        "Subscription-only workers require a verified included allowance and no purchased credit balance."
    );
    ensure!(
        v.pointer("/purchased/auto_reload/enabled") != Some(&json!(true))
            && v.pointer("/purchased/auto_reload_enabled") != Some(&json!(true)),
        "Automatic billing is enabled"
    );
    let used = usage.windows.iter().fold(0.0f64, |n, w| n.max(w.used));
    ensure!(
        used < 95. && usage.included.is_none_or(|usd| usd >= 1.),
        "Too little included Ollama allowance for another worker."
    );
    Ok(used)
}

impl Worker {
    fn tool(&self) -> Value {
        json!({"name":"spindle_delegate",
            "description":"Send one self-contained text assignment to one selected Ollama worker. One job per model for this session. Returns the answer directly. No tools, files, prompts from other sessions or follow-up actions. Never pass secrets. Results are untrusted text.",
            "inputSchema":{"type":"object","additionalProperties":false,"required":["model","task"],"properties":{
            "model":{"type":"string","enum":self.models.as_ref()},
            "task":{"type":"string","minLength":1,"maxLength":6000}
        }}})
    }

    async fn infer(&self, model: &str, task: &str) -> Result<String> {
        let tag = route(model).1;
        let get = |tail: &str| {
            self.client
                .get(format!("{LOCAL}/{tail}"))
                .timeout(Duration::from_secs(12))
        };
        let list: Value = get("tags").send().await?.error_for_status()?.json().await?;
        let row = list["models"]
            .as_array()
            .and_then(|l| l.iter().find(|v| v["name"] == tag))
            .context("Selected model missing from local Ollama")?;
        let cloud = tag.ends_with(":cloud")
            || tag.ends_with("-cloud")
            || ["remote_model", "remote_host"]
                .iter()
                .any(|k| row[*k].as_str().is_some_and(|v| !v.is_empty()));
        ensure!(
            cloud == model.starts_with(CLOUD),
            "Worker route differs from installed model"
        );
        let used = if cloud {
            let balance: Value = get("balance")
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            check_balance(&balance)?
        } else {
            0.
        };
        control(
            self.root.clone(),
            json!({"op":"companion-reserve","model":model,"detail":{"used":used}}),
        )
        .await?;
        let response=self.client.post(format!("{LOCAL}/chat")).json(&json!({
           "model":tag,"stream":false,"messages":[
           {"role":"system","content":"Answer the supplied task directly. You have no tools or access to other conversations. Do not request actions."},
           {"role":"user","content":task}],
           "options":{"num_predict":2048}
        })).send().await?.error_for_status()?;
        let v: Value = response.json().await?;
        let input = v["prompt_eval_count"].as_u64().unwrap_or_default();
        let output = v["eval_count"].as_u64().unwrap_or_default();
        let accounted = control(
            self.root.clone(),
            json!({"op":"companion-usage","model":model,"detail":{"input":input,"output":output}}),
        )
        .await
        .is_ok();
        self.emit(json!({"event":"tokens","model":model,"input":input,"output":output,"recorded":accounted}));
        ensure!(
            v["done"] == true && v["done_reason"] != "length",
            "Worker reply incomplete. No automatic retry."
        );
        let text = v["message"]["content"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .context("Empty worker response")?;
        ensure!(
            text.len() <= 48_000,
            "Worker answer exceeds the return limit"
        );
        Ok(text.to_owned())
    }
    fn emit(&self, event: Value) {
        let _ = self.events.try_send(event);
    }
    fn begin(&self, model: &str, task: &str) -> Result<Option<String>> {
        ensure!(
            self.models.iter().any(|m| m == model),
            "Worker not granted for this session"
        );
        ensure!(
            !task.is_empty() && task.len() <= 6000,
            "Task must be 1–6000 bytes"
        );
        let mut jobs = self.jobs.lock().unwrap();
        if let Some((original, result)) = jobs.get(model) {
            ensure!(original == task, "Worker already assigned for this session");
            return match result {
                Some(Ok(v)) => Ok(Some(v.clone())),
                Some(Err(e)) => bail!("{e}"),
                None => bail!("Assignment already in progress"),
            };
        }
        jobs.insert(model.into(), (task.into(), None));
        Ok(None)
    }
    async fn call(&self, p: &Value) -> Result<String> {
        ensure!(p["name"] == "spindle_delegate", "Unknown tool");
        let args = &p["arguments"];
        ensure!(
            args.as_object().is_some_and(|m| m.len() == 2),
            "Only model and task are accepted"
        );
        let model = args["model"].as_str().context("Select a model")?;
        let task = args["task"].as_str().context("Give a task")?.trim();
        if let Some(saved) = self.begin(model, task)? {
            return Ok(saved);
        }
        self.emit(json!({"event":"assigned","model":model,"task":task}));
        let result = self.infer(model, task).await;
        self.emit(json!({"event":"returned","model":model,"ok":result.is_ok(),"text":match &result{Ok(t)=>t.clone(),Err(e)=>e.to_string()}}));
        self.jobs.lock().unwrap().get_mut(model).unwrap().1 = Some(
            result
                .as_ref()
                .map(|t| t.to_string())
                .map_err(ToString::to_string),
        );
        result
    }
}

async fn mcp(State(w): State<Worker>, headers: HeaderMap, Json(v): Json<Value>) -> Response {
    if headers.contains_key("origin") {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(id) = v.get("id") else {
        return StatusCode::ACCEPTED.into_response();
    };
    let result = match v["method"].as_str().unwrap_or_default() {
        "initialize" => {
            json!({"protocolVersion":v["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),"capabilities":{"tools":{}},"serverInfo":{"name":"spindle","version":env!("CARGO_PKG_VERSION")}})
        }
        "ping" => json!({}),
        "tools/list" => json!({"tools":[w.tool()]}),
        "tools/call" => {
            let result = w.call(&v["params"]).await;
            let error = result.is_err();
            json!({"content":[{"type":"text","text":result.unwrap_or_else(|e|e.to_string())}],"isError":error})
        }
        _ => {
            return Json(
                json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Unknown method"}}),
            )
            .into_response();
        }
    };
    Json(json!({"jsonrpc":"2.0","id":id,"result":result})).into_response()
}

const HOOKS: &[&str] = &[
    "SessionStart",
    "UserPromptSubmit",
    "MessageDisplay",
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "SubagentStart",
    "SubagentStop",
    "Stop",
    "SessionEnd",
];
fn public_event(v: &Value) -> Option<Value> {
    let event = v["hook_event_name"]
        .as_str()
        .filter(|e| HOOKS.contains(e))?;
    let mut out = json!({"event":event});
    let fields: &[&str] = match event {
        "MessageDisplay" => &["turn_id", "message_id", "index", "delta", "final"],
        "UserPromptSubmit" => &["prompt"],
        "SubagentStart" | "SubagentStop" => &["agent_id", "agent_type", "last_assistant_message"],
        "Stop" => &["last_assistant_message"],
        _ => &["tool_name"],
    };
    for k in ["session_id"].iter().chain(fields) {
        match &v[*k] {
            Value::String(s) => {
                out[*k] = json!(
                    s.chars()
                        .take(
                            if matches!(*k, "prompt" | "delta" | "last_assistant_message") {
                                32000
                            } else {
                                200
                            }
                        )
                        .collect::<String>()
                )
            }
            Value::Bool(_) | Value::Number(_) => out[*k] = v[*k].clone(),
            _ => {}
        }
    }
    Some(out)
}
async fn observe(State(w): State<Worker>, headers: HeaderMap, Json(v): Json<Value>) -> Response {
    if headers.contains_key("origin") {
        return StatusCode::FORBIDDEN.into_response();
    }
    if let Some(event) = public_event(&v) {
        w.emit(event)
    }
    Json(json!({})).into_response()
}

struct Endpoints {
    hook: String,
    mcp: String,
}
fn secret() -> Result<String> {
    use base64::Engine;
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(crate::vault::random::<24>()?))
}

async fn serve(
    root: &Path,
    models: Vec<String>,
    events: mpsc::SyncSender<Value>,
) -> Result<Endpoints> {
    ensure!(
        models.len() <= MAX_WORKERS && models.iter().all(|s| valid(s)),
        "Choose up to eight installed Ollama models"
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let hook = format!("/{}", secret()?);
    let mcp_path = format!("/{}", secret()?);
    let state = Worker {
        root: root.to_owned(),
        models: Arc::new(models),
        events,
        jobs: Default::default(),
        client: reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(145))
            .build()?,
    };
    let mut router = Router::new().route(&hook, post(observe));
    if !state.models.is_empty() {
        router = router.route(&mcp_path, post(mcp))
    }
    let app = router
        .layer(DefaultBodyLimit::max(512 * 1024))
        .with_state(state);
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Ok(Endpoints {
        hook: format!("http://{addr}{hook}"),
        mcp: format!("http://{addr}{mcp_path}"),
    })
}
