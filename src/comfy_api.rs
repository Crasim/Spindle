//! `comfyui`: full access to a ComfyUI server for capable models.
//!
//! The guided `image` tool covers everyday pictures with workflows the user set up. This one
//! has no guide rails: the model can look up the nodes and model files installed on the server,
//! upload files from its working folder, queue any workflow it builds in ComfyUI's API format
//! (images, video, audio, 3D…), and get every output back as a file.
//!
//! Before queuing, Spindle checks the graph against the server's installed nodes (node types,
//! required inputs, links and choice values), so the model gets its mistakes back as a list it
//! can fix instead of a failed job. Looking things up on the configured server needs no
//! approval; running a workflow, or anything on another server, is approved per server like
//! `http_request`.

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const MAX_TEXT: usize = 12_000;
const MAX_NODES: usize = 1_000;
const MAX_INPUTS: usize = 16;
const MAX_INPUT_BYTES: u64 = 256 << 20;
const MAX_OUTPUT_BYTES: u64 = 2 << 30;
const MAX_OUTPUT_TOTAL: u64 = 8 << 30;
const MAX_OUTPUT_FILES: usize = 64;
const MAX_INFO: usize = 128 << 20;
/// How long a run waits by default, and at most, for the workflow to finish.
pub(crate) const DEFAULT_MINUTES: u64 = 20;
const MAX_MINUTES: u64 = 180;
/// How long ComfyUI may stay unreachable during a run before Spindle gives up on it.
const UNREACHABLE: Duration = Duration::from_secs(120);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Action {
    /// nodes, models, system or run.
    #[serde(default = "nodes")]
    pub action: String,
    /// Another ComfyUI server; omit to use the one in Settings › Model providers › Image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    /// nodes: words to find in node names, display names or categories.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search: Option<String>,
    /// nodes: node types to describe in full (their inputs and outputs).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<String>,
    /// models: the model folder to list, such as checkpoints or loras.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// run: the workflow in API format, or the path of a .json file in the working folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow: Option<Value>,
    /// run: files from the working folder to upload, by name. The workflow refers to each as
    /// "{{input:NAME}}", which becomes the uploaded file's name on the server.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub inputs: BTreeMap<String, String>,
    /// run: the folder in the working folder for the outputs (default comfyui).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub save: Option<String>,
    /// run: how long to wait for the workflow, in minutes (default 20, up to 180).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_minutes: Option<u64>,
}

fn nodes() -> String {
    "nodes".into()
}

/// What a finished run produced.
pub struct Outcome {
    /// Saved files, relative to the working folder, with their sizes.
    pub files: Vec<(String, u64)>,
    pub texts: Vec<String>,
    checks: Vec<String>,
    pub seconds: u64,
    pub prompt_id: String,
}

impl Action {
    fn kind(&self) -> String {
        self.action.trim().to_ascii_lowercase()
    }

    /// Lookups only read the server's catalog.
    pub fn reads(&self) -> bool {
        self.kind() != "run"
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            matches!(self.kind().as_str(), "nodes" | "models" | "system" | "run"),
            "Use action nodes, models, system or run"
        );
        ensure!(self.names.len() <= 40, "Describe up to 40 node types at a time");
        if self.kind() == "run" {
            ensure!(self.workflow.is_some(), "Give the workflow to run (API format, or a .json file in the working folder)");
            ensure!(self.inputs.len() <= MAX_INPUTS, "Upload up to {MAX_INPUTS} files per run");
            for (name, path) in &self.inputs {
                ensure!(
                    !name.is_empty() && name.len() <= 64 && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')),
                    "Input names are letters, digits, dots, dashes and underscores"
                );
                ensure!(!path.trim().is_empty(), "Name the file for input {name}");
            }
            if let Some(save) = &self.save {
                crate::net_request::save_path(Path::new("."), &format!("{}/x", save.trim().trim_end_matches('/')))?;
            }
            ensure!(
                self.timeout_minutes.is_none_or(|m| (1..=MAX_MINUTES).contains(&m)),
                "Wait 1 to {MAX_MINUTES} minutes"
            );
        }
        Ok(())
    }

    /// The server's base address: the one given, or the configured image server.
    pub fn base(&self, configured: &str) -> Result<String> {
        crate::comfy::address(self.server.as_deref().unwrap_or(configured))
    }

    pub fn summary(&self) -> String {
        match self.kind().as_str() {
            "run" => "Run a ComfyUI workflow".into(),
            "models" => format!("List ComfyUI models{}", self.folder.as_deref().map(|f| format!(" in {f}")).unwrap_or_default()),
            "system" => "Check the ComfyUI server".into(),
            _ if !self.names.is_empty() => format!("Describe ComfyUI nodes {}", self.names.join(", ")),
            _ => format!("Find ComfyUI nodes{}", self.search.as_deref().map(|s| format!(" for {s}")).unwrap_or_default()),
        }
    }

    /// What the user approves for a run.
    pub fn preview(&self, base: &str, root: &Path) -> Result<String> {
        let mut text = format!(
            "Spindle will run a workflow on the ComfyUI server at {} for the model, outside the sandbox.",
            origin(base)?
        );
        if let Ok(graph) = self.graph(root) {
            let mut kinds = BTreeMap::<String, usize>::new();
            if is_ui(&graph) {
                for node in graph["nodes"].as_array().into_iter().flatten() {
                    *kinds.entry(node["type"].as_str().unwrap_or("?").to_owned()).or_default() += 1;
                }
            }
            for node in graph.as_object().into_iter().flat_map(|o| o.values()).filter(|_| !is_ui(&graph)) {
                *kinds.entry(node["class_type"].as_str().unwrap_or("?").to_owned()).or_default() += 1;
            }
            text.push_str(&format!(
                "\n\nNodes ({}): {}",
                kinds.values().sum::<usize>(),
                kinds.iter().map(|(k, n)| if *n > 1 { format!("{k} ×{n}") } else { k.clone() }).collect::<Vec<_>>().join(", ")
            ));
        }
        if !self.inputs.is_empty() {
            text.push_str(&format!(
                "\nUploads from the working folder: {}",
                self.inputs.values().map(String::as_str).collect::<Vec<_>>().join(", ")
            ));
        }
        text.push_str(&format!(
            "\nOutputs are saved in {}/ in the working folder.\n\nApproving for the conversation or project covers later runs on this server only.",
            self.save_folder()
        ));
        Ok(text)
    }

    fn save_folder(&self) -> String {
        self.save.as_deref().map(|s| s.trim().trim_end_matches('/')).filter(|s| !s.is_empty()).unwrap_or("comfyui").to_owned()
    }

    /// The workflow graph, from the call or from a file in the working folder.
    fn graph(&self, root: &Path) -> Result<Value> {
        let graph = match self.workflow.as_ref().context("Give the workflow to run")? {
            Value::String(path) if !path.trim_start().starts_with('{') => {
                let file = crate::net_request::save_path(root, path)?;
                let text = std::fs::read_to_string(&file).with_context(|| format!("Couldn't read the workflow {path}"))?;
                serde_json::from_str(&text).with_context(|| format!("{path} isn't valid JSON"))?
            }
            Value::String(text) => serde_json::from_str(text).context("The workflow isn't valid JSON")?,
            other => other.clone(),
        };
        // Accept {"prompt": {...}} as ComfyUI's own /prompt body is shaped.
        let graph = match graph.get("prompt") {
            Some(inner) if inner.is_object() && graph.as_object().is_some_and(|o| !o.contains_key("class_type")) => inner.clone(),
            _ => graph,
        };
        if is_ui(&graph) {
            let count = graph["nodes"].as_array().map_or(0, Vec::len);
            ensure!(count > 0 && count <= MAX_NODES, "Use 1 to {MAX_NODES} nodes");
            return Ok(graph);
        }
        let nodes = graph.as_object().context("The workflow must be an object of node IDs")?;
        ensure!(!nodes.is_empty() && nodes.len() <= MAX_NODES, "Use 1 to {MAX_NODES} nodes");
        Ok(graph)
    }
}

/// The policy target for a ComfyUI server: the same one `http_request` uses, so approving the
/// server covers both.
pub fn target(base: &str) -> Result<PathBuf> {
    crate::net_request::target(&crate::net_request::Spec {
        method: "GET".into(),
        url: base.into(),
        headers: Default::default(),
        body: None,
        save: None,
    })
}

pub fn origin(base: &str) -> Result<String> {
    crate::net_request::origin(&reqwest::Url::parse(base)?)
}

/// Every node type installed on the server, with its inputs and outputs.
pub async fn object_info(http: &reqwest::Client, url: &str) -> Result<Value> {
    get_json(http, &format!("{url}/object_info"), MAX_INFO).await
}

pub(crate) async fn get_json(http: &reqwest::Client, url: &str, limit: usize) -> Result<Value> {
    let mut response = http
        .get(url)
        .send()
        .await
        .with_context(|| format!("Couldn't reach ComfyUI at {url}"))?
        .error_for_status()?;
    Ok(serde_json::from_slice(&crate::comfy::read_response(&mut response, limit).await?)?)
}

/// The address that answers ComfyUI's API: the base, or the base with /api.
pub(crate) async fn endpoint(http: &reqwest::Client, base: &str) -> Result<String> {
    for url in std::iter::once(base.to_owned()).chain(crate::comfy::alternate_api(base)) {
        if get_json(http, &format!("{url}/system_stats"), 1 << 20).await.is_ok_and(|v| v["system"].is_object()) {
            return Ok(url);
        }
    }
    bail!("Couldn't reach ComfyUI at {base}. Check the address and that it's running.")
}

fn cut(mut text: String) -> String {
    if text.len() > MAX_TEXT {
        let mut end = MAX_TEXT;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push_str("\n… (cut; narrow the search)");
    }
    text
}

/// Look something up on the server: nodes, models or its status.
pub async fn lookup(action: &Action, base: &str) -> Result<String> {
    let http = crate::comfy::client()?;
    let url = endpoint(&http, base).await?;
    Ok(cut(match action.kind().as_str() {
        "system" => {
            let (stats_url, queue_url) = (format!("{url}/system_stats"), format!("{url}/queue"));
            let (stats, queue) = tokio::join!(
                get_json(&http, &stats_url, 1 << 20),
                get_json(&http, &queue_url, 8 << 20)
            );
            let stats = stats?;
            let mut lines = vec![format!(
                "ComfyUI {} · Python {} · {}",
                stats["system"]["comfyui_version"].as_str().unwrap_or("?"),
                stats["system"]["python_version"].as_str().unwrap_or("?").split_whitespace().next().unwrap_or("?"),
                stats["system"]["os"].as_str().unwrap_or("?")
            )];
            for d in stats["devices"].as_array().into_iter().flatten() {
                let gb = |v: &Value| v.as_f64().map_or("?".into(), |b| format!("{:.1}", b / 1e9));
                lines.push(format!("{} · {} GB VRAM free of {}", d["name"].as_str().unwrap_or("device"), gb(&d["vram_free"]), gb(&d["vram_total"])));
            }
            if let Ok(q) = queue {
                lines.push(format!(
                    "Queue: {} running, {} waiting",
                    q["queue_running"].as_array().map_or(0, Vec::len),
                    q["queue_pending"].as_array().map_or(0, Vec::len)
                ));
            }
            lines.join("\n")
        }
        "models" => match action.folder.as_deref().map(str::trim).filter(|f| !f.is_empty()) {
            None => {
                let folders = get_json(&http, &format!("{url}/models"), 1 << 20).await?;
                format!(
                    "Model folders: {}\nList one with {{\"action\":\"models\",\"folder\":\"checkpoints\"}}.",
                    folders.as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")
                )
            }
            Some(folder) => {
                ensure!(folder.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')), "Use a folder name from the models list");
                let files = get_json(&http, &format!("{url}/models/{folder}"), 16 << 20).await?;
                let names: Vec<_> = files.as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                if names.is_empty() {
                    format!("{folder} has no model files on this server.")
                } else {
                    format!("{folder} ({}):\n{}", names.len(), names.join("\n"))
                }
            }
        },
        _ => {
            let info = get_json(&http, &format!("{url}/object_info"), MAX_INFO).await?;
            let all = info.as_object().context("ComfyUI returned no node list")?;
            if !action.names.is_empty() {
                action
                    .names
                    .iter()
                    .map(|name| match all.get(name.trim()) {
                        Some(node) => describe(name.trim(), node),
                        None => format!("{name}: not installed.{}", similar(all.keys(), name)),
                    })
                    .collect::<Vec<_>>()
                    .join("\n\n")
            } else if let Some(search) = action.search.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                let words: Vec<String> = search.to_lowercase().split_whitespace().map(str::to_owned).collect();
                let found: Vec<String> = all
                    .iter()
                    .filter(|(name, node)| {
                        let text = format!(
                            "{} {} {} {}",
                            name,
                            node["display_name"].as_str().unwrap_or(""),
                            node["category"].as_str().unwrap_or(""),
                            node["description"].as_str().unwrap_or("")
                        )
                        .to_lowercase();
                        words.iter().all(|w| text.contains(w.as_str()))
                    })
                    .map(|(name, node)| {
                        format!("{name} · {} · {}", node["display_name"].as_str().unwrap_or(name), node["category"].as_str().unwrap_or(""))
                    })
                    .take(150)
                    .collect();
                if found.is_empty() {
                    format!("No installed node matches \"{search}\". Try fewer or other words.")
                } else {
                    format!(
                        "{} matching nodes (type · name · category). Describe them with \"names\":\n{}",
                        found.len(),
                        found.join("\n")
                    )
                }
            } else {
                let mut categories = BTreeMap::<String, usize>::new();
                for node in all.values() {
                    let top = node["category"].as_str().unwrap_or("other").split('/').next().unwrap_or("other").to_owned();
                    *categories.entry(top).or_default() += 1;
                }
                format!(
                    "{} node types installed. Categories: {}\nSearch with {{\"action\":\"nodes\",\"search\":\"3d mesh\"}}, then describe with \"names\".",
                    all.len(),
                    categories.iter().map(|(c, n)| format!("{c} ({n})")).collect::<Vec<_>>().join(", ")
                )
            }
        }
    }))
}

fn similar<'a>(names: impl Iterator<Item = &'a String>, wanted: &str) -> String {
    let key = wanted.to_lowercase().replace(['_', ' ', '-'], "");
    let close: Vec<_> = names
        .filter(|n| {
            let n = n.to_lowercase().replace(['_', ' ', '-'], "");
            !key.is_empty() && (n.contains(&key) || key.contains(&n) && n.len() > 3)
        })
        .take(8)
        .cloned()
        .collect();
    if close.is_empty() { String::new() } else { format!(" Similar: {}", close.join(", ")) }
}

/// The choices an input spec offers (old `[[...]]` and new `["COMBO", {"options": [...]}]` forms).
fn spec_choices(spec: &Value) -> Option<Vec<Value>> {
    let wrapped = json!({"input": {"required": {"x": spec}}});
    let choices = crate::comfy::choice_options(&wrapped, "x")?;
    Some(choices.iter().map(|c| c.get("key").cloned().unwrap_or_else(|| c.clone())).collect())
}

/// An input's type for the model: a type name, or the installed choices.
fn input_type(spec: &Value) -> String {
    if let Some(choices) = spec_choices(spec) {
        let shown: Vec<_> = choices.iter().take(25).map(|c| c.as_str().map_or(c.to_string(), str::to_owned)).collect();
        let more = choices.len().saturating_sub(shown.len());
        return format!("one of [{}{}]", shown.join(", "), if more > 0 { format!(", … {more} more") } else { String::new() });
    }
    let kind = spec[0].as_str().unwrap_or("?").to_owned();
    let options = &spec[1];
    let extras: Vec<String> = ["default", "min", "max"]
        .into_iter()
        .filter_map(|k| options.get(k).filter(|v| !v.is_null()).map(|v| format!("{k} {v}")))
        .collect();
    if extras.is_empty() { kind } else { format!("{kind} ({})", extras.join(", ")) }
}

fn describe(name: &str, node: &Value) -> String {
    let mut lines = vec![format!("{name} · {} · {}", node["display_name"].as_str().unwrap_or(name), node["category"].as_str().unwrap_or(""))];
    if let Some(d) = node["description"].as_str().filter(|d| !d.is_empty()) {
        lines.push(d.chars().take(300).collect());
    }
    for section in ["required", "optional"] {
        for (input, spec) in node["input"][section].as_object().into_iter().flatten() {
            lines.push(format!("  {section} {input}: {}", input_type(spec)));
        }
    }
    let outputs: Vec<String> = node["output"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(i, t)| {
            let label = node["output_name"][i].as_str().unwrap_or("");
            format!("{i}: {}{}", t.as_str().map_or(t.to_string(), str::to_owned), if label.is_empty() { String::new() } else { format!(" ({label})") })
        })
        .collect();
    lines.push(format!("  outputs: {}", if outputs.is_empty() { "none (an output node)".into() } else { outputs.join(", ") }));
    lines.join("\n")
}

/// A workflow as ComfyUI's editor saves it (nodes and links), rather than the API format.
pub fn is_ui(graph: &Value) -> bool {
    graph["nodes"].is_array() && graph.get("links").is_some()
}

/// Seed controls the editor keeps beside a number but the API doesn't take.
const CONTROLS: [&str; 4] = ["fixed", "increment", "decrement", "randomize"];

/// An input the editor shows as a widget (a value), not a socket.
fn widget(spec: &Value) -> bool {
    if spec[1]["forceInput"].as_bool() == Some(true) {
        return false;
    }
    spec[0].is_array() || matches!(spec[0].as_str(), Some("INT" | "FLOAT" | "STRING" | "BOOLEAN" | "COMBO" | "COLOR" | "COMFY_DYNAMICCOMBO_V3"))
}

/// Newer node types that accept any input type (switches and other templated inputs).
fn any_type(kind: &str) -> bool {
    kind == "*" || kind.starts_with("COMFY_") && kind.ends_with("_V3") && kind != "COMFY_DYNAMICCOMBO_V3"
}

/// The widgets a node shows, in order, with a dynamic combo's chosen option's own widgets
/// following it once its value is known.
fn widget_names(spec: &Value, order: &[String], sockets: Option<&BTreeSet<String>>) -> Vec<(String, Value)> {
    order
        .iter()
        .filter_map(|name| {
            let input = spec["input"]["required"].get(name).or_else(|| spec["input"]["optional"].get(name))?;
            // A value input, or anything the saved node shows that isn't one of its sockets.
            let is_widget = widget(input) || sockets.is_some_and(|s| !s.contains(name));
            is_widget.then(|| (name.clone(), input.clone()))
        })
        .collect()
}

/// How well a value suits an input, for telling two readings of the saved values apart.
fn suits(spec: &Value, value: &Value) -> bool {
    match spec[0].as_str() {
        Some("INT") => value.as_i64().is_some() || value.as_u64().is_some(),
        Some("FLOAT") => value.is_number(),
        Some("BOOLEAN") => value.is_boolean(),
        Some("STRING" | "COLOR") => value.is_string(),
        _ => match spec_choices(spec) {
            Some(choices) => choices.contains(value),
            None => true,
        },
    }
}

/// Convert an editor workflow to the API format, using the server's node list for the order
/// of each node's values. Notes are dropped, reroutes and bypassed nodes are passed through,
/// and primitive nodes become plain values.
pub fn ui_to_api(ui: &Value, info: &Value) -> Result<Value> {
    ensure!(
        ui["definitions"]["subgraphs"].as_array().is_none_or(Vec::is_empty),
        "This workflow uses subgraphs. In ComfyUI, unpack them or use Workflow › Export (API)."
    );
    let nodes: BTreeMap<String, &Value> = ui["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|n| Some((json_id(&n["id"])?, n)))
        .collect();
    // link id → (from node, from slot)
    let mut links = BTreeMap::new();
    for link in ui["links"].as_array().into_iter().flatten() {
        let parsed = if let Some(a) = link.as_array() {
            (json_id(&a[0]), json_id(&a[1]), a[2].as_u64())
        } else {
            (json_id(&link["id"]), json_id(&link["origin_id"]), link["origin_slot"].as_u64())
        };
        if let (Some(id), Some(from), Some(slot)) = parsed {
            links.insert(id, (from, slot));
        }
    }
    let kind = |n: &Value| n["type"].as_str().unwrap_or("").to_owned();
    // Follow a link through reroutes and bypassed nodes to a real output, or a primitive's value.
    fn resolve(link: &str, links: &BTreeMap<String, (String, u64)>, nodes: &BTreeMap<String, &Value>, info: &Value, depth: usize) -> Option<Value> {
        let (from, slot) = links.get(link)?;
        let node = nodes.get(from)?;
        let kind = node["type"].as_str().unwrap_or("");
        let incoming = |index: Option<usize>| -> Option<Value> {
            let inputs = node["inputs"].as_array()?;
            let input = match index {
                Some(i) => inputs.get(i)?,
                None => {
                    let wanted = node["outputs"][*slot as usize]["type"].as_str().unwrap_or("");
                    inputs.iter().find(|i| i["type"].as_str() == Some(wanted) && !i["link"].is_null())?
                }
            };
            resolve(&json_id(&input["link"])?, links, nodes, info, depth + 1)
        };
        if depth > 64 {
            return None;
        }
        if kind == "Reroute" {
            return incoming(Some(0));
        }
        if kind == "PrimitiveNode" || kind.starts_with("Primitive") && info.get(kind).is_none() {
            return node["widgets_values"].get(0).cloned();
        }
        if node["mode"].as_u64() == Some(4) {
            return incoming(None);
        }
        Some(json!([from, slot]))
    }
    let mut api = serde_json::Map::new();
    for (id, node) in &nodes {
        let class = kind(node);
        let mode = node["mode"].as_u64().unwrap_or(0);
        if mode == 2 || mode == 4 || matches!(class.as_str(), "Note" | "MarkdownNote" | "Reroute" | "PrimitiveNode") {
            continue;
        }
        let Some(spec) = info.get(&class) else {
            if class.contains("Note") || class.is_empty() {
                continue;
            }
            // Keep it so the check names the missing node.
            api.insert(id.clone(), json!({"class_type": class, "inputs": {}}));
            continue;
        };
        let mut inputs = serde_json::Map::new();
        let mut linked = BTreeSet::new();
        let sockets: Option<BTreeSet<String>> = node["inputs"].as_array().map(|list| {
            list.iter()
                .filter(|i| i.get("widget").is_none_or(Value::is_null))
                .filter_map(|i| i["name"].as_str().map(str::to_owned))
                .collect()
        });
        for input in node["inputs"].as_array().into_iter().flatten() {
            let Some(name) = input["name"].as_str() else { continue };
            if let Some(link) = json_id(&input["link"]) {
                linked.insert(name.to_owned());
                if let Some(value) = resolve(&link, &links, &nodes, info, 0) {
                    inputs.insert(name.to_owned(), value);
                }
            }
        }
        // Where the saved node lists each input. The node list's JSON loses the order of a dynamic
        // option's own inputs, so the saved node's order is the one to follow for those.
        let listed: Vec<String> = node["inputs"].as_array().into_iter().flatten()
            .filter_map(|i| i["name"].as_str().map(str::to_owned))
            .collect();
        let rank = |name: &str| listed.iter().position(|n| n == name).unwrap_or(usize::MAX);
        let order: Vec<String> = ["required", "optional"]
            .into_iter()
            .flat_map(|section| {
                spec["input_order"][section]
                    .as_array()
                    .map(|names| names.iter().filter_map(|n| n.as_str().map(str::to_owned)).collect::<Vec<_>>())
                    .unwrap_or_else(|| spec["input"][section].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default())
            })
            .collect();
        match &node["widgets_values"] {
            Value::Object(values) => {
                for (name, value) in values {
                    if order.contains(name) && !linked.contains(name) {
                        inputs.insert(name.clone(), value.clone());
                    }
                }
            }
            Value::Array(values) => {
                // Older editors keep a value for a widget turned into a linked input; newer
                // ones drop it. Whichever reading uses up the values is the one saved.
                let widgets = widget_names(spec, &order, sockets.as_ref());
                let place = |keep_linked: bool, with_subs: bool| -> (usize, Vec<(String, Value)>) {
                    let mut out = vec![];
                    let mut at = 0;
                    let mut queue: std::collections::VecDeque<(String, Value)> = widgets.iter().cloned().collect();
                    while let Some((name, input_spec)) = queue.pop_front() {
                        let is_linked = linked.contains(&name);
                        if is_linked && !keep_linked {
                            continue;
                        }
                        let Some(value) = values.get(at) else { break };
                        at += 1;
                        if !is_linked {
                            out.push((name.clone(), value.clone()));
                        }
                        if input_spec[0].as_str() == Some("INT")
                            && values.get(at).and_then(|v| v.as_str()).is_some_and(|v| CONTROLS.contains(&v))
                        {
                            at += 1;
                        }
                        if with_subs && input_spec[0].as_str() == Some("COMFY_DYNAMICCOMBO_V3")
                            && let Some(option) = input_spec[1]["options"].as_array().into_iter().flatten()
                                .find(|o| o["key"].as_str() == value.as_str())
                        {
                            let mut subs: Vec<(String, Value)> = ["required", "optional"].into_iter()
                                .flat_map(|section| option["inputs"][section].as_object().into_iter().flatten()
                                    .filter(|(_, sub)| widget(sub))
                                    .map(|(sub, spec)| (format!("{name}.{sub}"), spec.clone()))
                                    .collect::<Vec<_>>())
                                .collect();
                            // Required before optional, each in the saved node's order.
                            let required = |n: &str| option["inputs"]["required"].get(n.rsplit_once('.').map_or(n, |p| p.1)).is_some();
                            subs.sort_by_key(|(n, _)| (!required(n), rank(n)));
                            for sub in subs.into_iter().rev() {
                                queue.push_front(sub);
                            }
                        }
                    }
                    (at, out)
                };
                // Older editors keep values for linked widgets, and older nodes saved no values
                // for a dynamic option's own widgets. Use the reading whose values suit their
                // inputs best, then the one that uses every value, then the fuller one.
                let mut specs: BTreeMap<String, Value> = widgets.iter().cloned().collect();
                for (name, input_spec) in &widgets {
                    for option in input_spec[1]["options"].as_array().into_iter().flatten() {
                        for section in ["required", "optional"] {
                            for (sub, sub_spec) in option["inputs"][section].as_object().into_iter().flatten() {
                                specs.insert(format!("{name}.{sub}"), sub_spec.clone());
                            }
                        }
                    }
                }
                let score = |(used, list): &(usize, Vec<(String, Value)>)| {
                    let fit = list.iter().filter(|(name, value)| specs.get(name).is_none_or(|spec| suits(spec, value))).count();
                    let misfit = list.len() - fit;
                    (std::cmp::Reverse(misfit), *used == values.len(), list.len())
                };
                let placed = [(true, true), (false, true), (true, false), (false, false)]
                    .into_iter()
                    .map(|(keep, subs)| place(keep, subs))
                    .max_by_key(|reading| score(reading))
                    .map(|(_, list)| list)
                    .unwrap_or_default();
                for (name, value) in placed {
                    inputs.insert(name, value);
                }
            }
            _ => {}
        }
        // A dynamic option's own inputs that the saved node had no values for take their defaults.
        for name in &order {
            let Some(chosen) = inputs.get(name).and_then(Value::as_str).map(str::to_owned) else { continue };
            let input_spec = spec["input"]["required"].get(name).or_else(|| spec["input"]["optional"].get(name));
            let Some(option) = input_spec.filter(|s| s[0].as_str() == Some("COMFY_DYNAMICCOMBO_V3"))
                .and_then(|s| s[1]["options"].as_array()?.iter().find(|o| o["key"].as_str() == Some(chosen.as_str())).cloned())
            else { continue };
            for (sub, sub_spec) in option["inputs"]["required"].as_object().into_iter().flatten() {
                let key = format!("{name}.{sub}");
                if !inputs.contains_key(&key) && let Some(default) = sub_spec[1].get("default") {
                    inputs.insert(key, default.clone());
                }
            }
        }
        api.insert(id.clone(), json!({"class_type": class, "inputs": inputs}));
    }
    ensure!(!api.is_empty(), "The workflow has no nodes to run");
    Ok(Value::Object(api))
}

fn json_id(v: &Value) -> Option<String> {
    v.as_u64().map(|n| n.to_string()).or_else(|| v.as_str().map(str::to_owned)).filter(|s| !s.is_empty())
}

/// Output nodes that save a file and only hand back its path (such as Hy3DExportMesh) get a
/// PreviewAny node, so the path shows up in the result and Spindle can fetch the file.
fn report_paths(graph: &mut Value, info: &Value) {
    if info.get("PreviewAny").is_none() {
        return;
    }
    let Some(nodes) = graph.as_object_mut() else { return };
    let mut next = nodes.keys().filter_map(|k| k.parse::<u64>().ok()).max().unwrap_or(0) + 1000;
    let mut added = vec![];
    for (id, node) in nodes.iter() {
        let Some(spec) = node["class_type"].as_str().and_then(|c| info.get(c)) else { continue };
        if spec["output_node"].as_bool() != Some(true) {
            continue;
        }
        for (slot, kind) in spec["output"].as_array().into_iter().flatten().enumerate() {
            let label = spec["output_name"][slot].as_str().unwrap_or("").to_lowercase();
            if kind.as_str() == Some("STRING") && (label.contains("path") || label.contains("file")) {
                added.push((next.to_string(), json!({"class_type": "PreviewAny", "inputs": {"source": [id, slot]}})));
                next += 1;
            }
        }
    }
    for (id, node) in added {
        nodes.insert(id, node);
    }
}

/// A text output that names a file in ComfyUI's output folder: (subfolder, file name).
fn output_path(text: &str) -> Option<(String, String)> {
    let text = text.trim().trim_matches('"').replace('\\', "/");
    let ext = text.rsplit_once('.')?.1.to_ascii_lowercase();
    if !["glb", "gltf", "obj", "ply", "stl", "fbx", "3mf", "dae", "usdz", "mp4", "webm", "gif", "mov", "wav", "flac", "mp3", "ogg", "png", "jpg", "jpeg", "webp"]
        .contains(&ext.as_str()) || text.contains('\n') || text.len() > 1024
    {
        return None;
    }
    let relative = match text.rfind("/output/") {
        Some(at) => &text[at + "/output/".len()..],
        None if text.starts_with('/') || text.get(1..3) == Some(":/") => return None,
        None => text.trim_start_matches("output/"),
    };
    ensure_relative(relative)?;
    let (sub, name) = relative.rsplit_once('/').unwrap_or(("", relative));
    Some((sub.to_owned(), name.to_owned()))
}

fn ensure_relative(path: &str) -> Option<()> {
    (!path.is_empty() && path.split('/').all(|p| !p.is_empty() && p != "..")).then_some(())
}

/// Problems with a workflow against the server's installed nodes, for the model to fix.
/// The spec of a dynamic option's own input, such as `sampling_mode.top_p`, for the option chosen.
fn dynamic_input<'a>(spec: &'a Value, given: Option<&serde_json::Map<String, Value>>, name: &str) -> Option<&'a Value> {
    let (parent, sub) = name.split_once('.')?;
    let chosen = given?.get(parent)?.as_str()?;
    let parent_spec = spec["input"]["required"].get(parent).or_else(|| spec["input"]["optional"].get(parent))?;
    let option = parent_spec[1]["options"].as_array()?.iter().find(|o| o["key"].as_str() == Some(chosen))?;
    option["inputs"]["required"].get(sub).or_else(|| option["inputs"]["optional"].get(sub))
}

pub fn check(graph: &Value, info: &Value, inputs: &BTreeMap<String, String>) -> Vec<String> {
    let mut problems = vec![];
    let Some(nodes) = graph.as_object() else {
        return vec!["The workflow must be an object of node IDs".into()];
    };
    let all = info.as_object();
    let mut outputs_seen = false;
    for (id, node) in nodes {
        let Some(class) = node["class_type"].as_str() else {
            problems.push(format!("Node {id} has no class_type"));
            continue;
        };
        let Some(spec) = all.and_then(|a| a.get(class)) else {
            problems.push(format!(
                "Node {id}: {class} isn't installed on this server.{}",
                all.map(|a| similar(a.keys(), class)).unwrap_or_default()
            ));
            continue;
        };
        outputs_seen |= spec["output_node"].as_bool() == Some(true);
        let given = node["inputs"].as_object();
        if node.get("inputs").is_some() && given.is_none() {
            problems.push(format!("Node {id} ({class}): inputs must be an object"));
            continue;
        }
        for (name, _) in spec["input"]["required"].as_object().into_iter().flatten() {
            if given.is_none_or(|g| !g.contains_key(name)) {
                problems.push(format!("Node {id} ({class}) is missing required input {name}"));
            }
        }
        for (name, value) in given.into_iter().flatten() {
            let wanted = spec["input"]["required"].get(name).or_else(|| spec["input"]["optional"].get(name))
                .or_else(|| dynamic_input(spec, given, name));
            if let Some(link) = value.as_array().filter(|a| a.len() == 2 && a[1].is_u64() && (a[0].is_string() || a[0].is_u64())) {
                let from = link[0].as_str().map_or(link[0].to_string(), str::to_owned);
                let slot = link[1].as_u64().unwrap_or(0) as usize;
                let Some(source) = nodes.get(&from) else {
                    problems.push(format!("Node {id} ({class}) input {name} links to node {from}, which isn't in the workflow"));
                    continue;
                };
                let source_class = source["class_type"].as_str().unwrap_or("");
                if let Some(source_spec) = all.and_then(|a| a.get(source_class)) {
                    let outs = source_spec["output"].as_array().map_or(0, Vec::len);
                    if slot >= outs {
                        problems.push(format!("Node {id} ({class}) input {name} uses output {slot} of node {from} ({source_class}), which has {outs} output(s)"));
                    } else if let (Some(have), Some(want)) = (source_spec["output"][slot].as_str(), wanted.and_then(|w| w[0].as_str())) {
                        let fits = have == want || any_type(have) || any_type(want) || want.split(',').any(|w| w.trim() == have) || have.split(',').any(|h| h.trim() == want);
                        if !fits && want != "COMBO" {
                            problems.push(format!("Node {id} ({class}) input {name} wants {want} but node {from} output {slot} gives {have}"));
                        }
                    }
                }
                continue;
            }
            if let (Some(number), Some(limits)) = (value.as_f64(), wanted.map(|w| &w[1])) {
                let (min, max) = (limits["min"].as_f64(), limits["max"].as_f64());
                if min.is_some_and(|m| number < m) || max.is_some_and(|m| number > m) {
                    problems.push(format!(
                        "Node {id} ({class}) input {name}: {number} is outside {} to {}",
                        min.map_or("any".into(), |m| m.to_string()),
                        max.map_or("any".into(), |m| m.to_string())
                    ));
                }
            }
            if let Some(text) = value.as_str() {
                if let Some(input) = text.strip_prefix("{{input:").and_then(|t| t.strip_suffix("}}")) {
                    if !inputs.contains_key(input) {
                        problems.push(format!("Node {id} ({class}) uses {{{{input:{input}}}}}, but no input named {input} is uploaded"));
                    }
                    continue;
                }
                if let Some(choices) = wanted.and_then(spec_choices)
                    && !choices.is_empty()
                    && !choices.iter().any(|c| c.as_str() == Some(text))
                {
                    let shown: Vec<_> = choices.iter().filter_map(Value::as_str).take(12).collect();
                    problems.push(format!(
                        "Node {id} ({class}) input {name}: \"{text}\" isn't available. Installed: {}{}",
                        shown.join(", "),
                        if choices.len() > shown.len() { ", …" } else { "" }
                    ));
                }
            }
        }
    }
    if problems.is_empty() && !outputs_seen {
        problems.push("The workflow has no output node (such as SaveImage, SaveVideo, SaveAudio or SaveGLB), so nothing would be saved".into());
    }
    problems
}

/// Put the uploaded names in place of "{{input:NAME}}".
fn fill(value: &mut Value, uploaded: &BTreeMap<String, String>) {
    match value {
        Value::String(s) => {
            if let Some(name) = s.strip_prefix("{{input:").and_then(|t| t.strip_suffix("}}"))
                && let Some(server_name) = uploaded.get(name)
            {
                *s = server_name.clone();
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|v| fill(v, uploaded)),
        Value::Object(map) => map.values_mut().for_each(|v| fill(v, uploaded)),
        _ => {}
    }
}

/// Files and text a finished prompt reported, from its history entry.
fn outputs(entry: &Value) -> (Vec<(String, String, String)>, Vec<String>) {
    let mut files = vec![];
    let mut texts = vec![];
    let mut seen = BTreeSet::new();
    for node in entry["outputs"].as_object().into_iter().flat_map(|o| o.values()) {
        for (_, items) in node.as_object().into_iter().flatten() {
            for item in items.as_array().into_iter().flatten() {
                if let Some(name) = item["filename"].as_str() {
                    let file = (
                        name.to_owned(),
                        item["subfolder"].as_str().unwrap_or("").to_owned(),
                        item["type"].as_str().unwrap_or("output").to_owned(),
                    );
                    if file.2 != "input" && seen.insert(file.clone()) {
                        files.push(file);
                    }
                } else if let Some(text) = item.as_str().filter(|t| !t.trim().is_empty()) {
                    texts.push(text.chars().take(4000).collect());
                }
            }
        }
    }
    if files.iter().any(|f| f.2 == "output") {
        files.retain(|f| f.2 == "output");
    }
    (files, texts)
}

fn unused(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_owned();
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (2..).map(|n| path.with_file_name(format!("{stem}-{n}{ext}"))).find(|p| !p.exists()).unwrap()
}

/// Upload the inputs, check and queue the workflow, wait for it, and save every output in
/// the working folder.
pub async fn run(action: &Action, base: &str, root: &Path, cancel: &AtomicBool) -> Result<Outcome> {
    action.validate()?;
    let mut graph = action.graph(root)?;
    let http = crate::comfy::client()?;
    let url = endpoint(&http, base).await?;
    let info = get_json(&http, &format!("{url}/object_info"), MAX_INFO).await?;
    if is_ui(&graph) {
        graph = ui_to_api(&graph, &info)?;
    }
    let problems = check(&graph, &info, &action.inputs);
    ensure!(
        problems.is_empty(),
        "The workflow doesn't fit this server, so it wasn't queued:\n- {}",
        problems.join("\n- ")
    );
    let mut uploaded = BTreeMap::new();
    for (name, path) in &action.inputs {
        ensure!(!cancel.load(Ordering::Relaxed), "Stopped");
        let file = crate::net_request::save_path(root, path)?;
        let size = std::fs::metadata(&file).with_context(|| format!("{path} isn't in the working folder"))?.len();
        ensure!(size <= MAX_INPUT_BYTES, "{path} is over 256 MB");
        let bytes = tokio::fs::read(&file).await?;
        let file_name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| name.clone());
        let form = reqwest::multipart::Form::new()
            .text("type", "input")
            .text("overwrite", "true")
            .text("subfolder", "spindle")
            .part("image", reqwest::multipart::Part::bytes(bytes).file_name(file_name));
        let data: Value = http
            .post(format!("{url}/upload/image"))
            .multipart(form)
            .send()
            .await
            .with_context(|| format!("Couldn't upload {path}"))?
            .error_for_status()?
            .json()
            .await?;
        let server_name = data["name"].as_str().filter(|s| !s.is_empty()).context("ComfyUI didn't return the uploaded file name")?;
        let sub = data["subfolder"].as_str().unwrap_or("");
        uploaded.insert(name.clone(), if sub.is_empty() { server_name.to_owned() } else { format!("{sub}/{server_name}") });
    }
    fill(&mut graph, &uploaded);
    report_paths(&mut graph, &info);
    ensure!(!cancel.load(Ordering::Relaxed), "Stopped");
    let started = Instant::now();
    let client_id = format!("spindle-{}", crate::sync::core::hex(&crate::vault::random::<8>()?));
    let queued: Value = http
        .post(format!("{url}/prompt"))
        .json(&json!({"prompt": graph, "client_id": client_id}))
        .send()
        .await
        .with_context(|| format!("Couldn't reach ComfyUI at {url}"))?
        .json()
        .await?;
    if let Some(error) = queued.get("error") {
        let details: Vec<String> = queued["node_errors"]
            .as_object()
            .into_iter()
            .flatten()
            .flat_map(|(id, e)| {
                e["errors"].as_array().cloned().unwrap_or_default().into_iter().map(move |x| {
                    format!("node {id}: {}", x["details"].as_str().filter(|d| !d.is_empty()).or(x["message"].as_str()).unwrap_or("error"))
                })
            })
            .collect();
        bail!(
            "ComfyUI refused the workflow: {}{}",
            error["message"].as_str().unwrap_or("unknown error"),
            if details.is_empty() { String::new() } else { format!("\n- {}", details.join("\n- ")) }
        );
    }
    let id = queued["prompt_id"].as_str().context("ComfyUI didn't return a prompt id")?.to_owned();
    let mut limit = Duration::from_secs(60 * action.timeout_minutes.unwrap_or(DEFAULT_MINUTES));
    let mut silent_since: Option<Instant> = None;
    let entry = loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = http.post(format!("{url}/queue")).json(&json!({"delete": [id]})).send().await;
            let _ = http.post(format!("{url}/interrupt")).json(&json!({"prompt_id": id})).send().await;
            bail!("Stopped");
        }
        // Only extend the default for this exact job, never an explicit deadline.
        if started.elapsed() >= limit && action.timeout_minutes.is_none()
            && limit.as_secs() < 3600 && silent_since.is_none()
            && let Ok(queue) = get_json(&http, &format!("{url}/queue"), 8 << 20).await
            && queued_here(&queue, &id)
        {
            limit += Duration::from_secs(600);
        }
        ensure!(
            started.elapsed() < limit,
            "The workflow didn't finish within {} minutes. It may still be running in ComfyUI (prompt {id}); ask again with a longer timeout_minutes.",
            limit.as_secs() / 60
        );
        tokio::time::sleep(Duration::from_millis(1000)).await;
        let history = match get_json(&http, &format!("{url}/history/{id}"), 64 << 20).await {
            Ok(history) => {
                silent_since = None;
                history
            }
            Err(_) => {
                // A busy server can be slow to answer, but one that stays unreachable has
                // usually crashed, and the job is gone with it.
                let since = *silent_since.get_or_insert_with(Instant::now);
                ensure!(
                    since.elapsed() < UNREACHABLE,
                    "ComfyUI stopped responding while running the workflow (prompt {id}), so it has probably crashed. Check its console, restart it, and try again."
                );
                continue;
            }
        };
        let Some(entry) = history.get(&id) else { continue };
        if entry["status"]["status_str"] == "error" {
            let message = entry["status"]["messages"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|m| m[0] == "execution_error")
                .map(|m| {
                    format!(
                        "{} (node {} {})",
                        m[1]["exception_message"].as_str().unwrap_or("the workflow failed").trim(),
                        m[1]["node_id"].as_str().unwrap_or("?"),
                        m[1]["node_type"].as_str().unwrap_or("")
                    )
                })
                .next()
                .unwrap_or_else(|| "the workflow failed".into());
            bail!("ComfyUI: {message}");
        }
        if entry["status"]["completed"] == true {
            break entry.clone();
        }
    };
    let (mut files, texts) = outputs(&entry);
    for (sub, name) in texts.iter().filter_map(|t| output_path(t)) {
        let file = (name, sub, "output".to_owned());
        if !files.contains(&file) {
            files.push(file);
        }
    }
    let folder = action.save_folder();
    let dir = crate::net_request::save_path(root, &format!("{folder}/x"))?.parent().unwrap().to_owned();
    std::fs::create_dir_all(&dir)?;
    let mut saved = vec![];
    let mut checks = Vec::new();
    let mut total = 0u64;
    for (name, sub, kind) in files.into_iter().take(MAX_OUTPUT_FILES) {
        ensure!(!cancel.load(Ordering::Relaxed), "Stopped");
        let mut response = http
            .get(format!("{url}/view"))
            .query(&[("filename", &name), ("subfolder", &sub), ("type", &kind)])
            .send()
            .await?
            .error_for_status()?;
        // Stream to disk: video and 3D outputs can be large.
        let leaf = Path::new(&name).file_name().context("An output has no file name")?.to_owned();
        let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
        let mut size = 0u64;
        while let Some(chunk) = response.chunk().await? {
            ensure!(!cancel.load(Ordering::Relaxed), "Stopped");
            size += chunk.len() as u64;
            total += chunk.len() as u64;
            ensure!(size <= MAX_OUTPUT_BYTES, "{name} is over 2 GB");
            ensure!(total <= MAX_OUTPUT_TOTAL, "The outputs are over 8 GB in total");
            std::io::Write::write_all(tmp.as_file_mut(), &chunk)?;
        }
        tmp.as_file().sync_all()?;
        let file = tmp.path().to_owned();
        let label = name.clone();
        let result = tokio::task::spawn_blocking(move || crate::media_quality::download(&file, &label, size))
            .await?.with_context(|| format!("Invalid ComfyUI output {name} (prompt {id})"))?;
        ensure!(!cancel.load(Ordering::Relaxed), "Stopped");
        let path = unused(&dir.join(leaf));
        let detail = result.unwrap_or_else(|| "File received, content unverified".into());
        checks.push(format!("{} · {detail}", path.file_name().unwrap().to_string_lossy()));
        tmp.persist_noclobber(&path)?;
        saved.push((path.strip_prefix(root).unwrap_or(&path).to_string_lossy().replace('\\', "/"), size));
    }
    ensure!(!saved.is_empty() || !texts.is_empty(), "The workflow finished without any output");
    Ok(Outcome { files: saved, checks, texts, seconds: started.elapsed().as_secs(), prompt_id: id })
}

pub(crate) fn queued_here(queue: &Value, id: &str) -> bool {
    ["queue_running", "queue_pending"].iter().any(|kind|
        queue[*kind].as_array().is_some_and(|jobs| jobs.iter().any(|job| job[1].as_str() == Some(id))))
}

impl Outcome {
    pub fn report(&self) -> String {
        let mut lines = vec![format!("Finished in {} s (prompt {}).", self.seconds, self.prompt_id)];
        for (path, size) in &self.files {
            lines.push(format!("Saved {path} ({})", human(*size)));
        }
        lines.extend(self.checks.iter().cloned());
        for text in &self.texts {
            lines.push(format!("Text output: {text}"));
        }
        cut(lines.join("\n"))
    }
}

fn human(bytes: u64) -> String {
    match bytes {
        b if b >= 1 << 20 => format!("{:.1} MB", b as f64 / (1 << 20) as f64),
        b if b >= 1 << 10 => format!("{:.0} KB", b as f64 / 1024.),
        b => format!("{b} bytes"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn queue_extension_is_bound_to_our_job() {
        let queue = json!({"queue_running": [[1, "other"]], "queue_pending": [[2, "our-job"]]});
        assert!(queued_here(&queue, "our-job"));
        assert!(!queued_here(&queue, "missing"));
        assert!(!queued_here(&Value::Null, "our-job"));
    }

    fn info() -> Value {
        json!({
            "CheckpointLoaderSimple": {"input": {"required": {"ckpt_name": [["sdxl.safetensors", "flux.safetensors"]]}},
                "output": ["MODEL", "CLIP", "VAE"], "category": "loaders", "display_name": "Load Checkpoint"},
            "LoadImage": {"input": {"required": {"image": [["a.png"], {"image_upload": true}]}}, "output": ["IMAGE", "MASK"], "category": "image"},
            "VAEEncode": {"input": {"required": {"pixels": ["IMAGE"], "vae": ["VAE"]}}, "output": ["LATENT"], "category": "latent"},
            "SaveGLB": {"input": {"required": {"mesh": ["MESH"], "filename_prefix": ["STRING", {"default": "mesh/ComfyUI"}]}},
                "output": [], "output_node": true, "category": "3d"},
            "SaveImage": {"input": {"required": {"images": ["IMAGE"], "filename_prefix": ["STRING", {}]}}, "output": [], "output_node": true, "category": "image"}
        })
    }

    #[test]
    fn a_workflow_is_checked_against_the_installed_nodes() {
        let inputs = BTreeMap::from([("photo".to_owned(), "photo.png".to_owned())]);
        let good = json!({
            "1": {"class_type": "LoadImage", "inputs": {"image": "{{input:photo}}"}},
            "2": {"class_type": "SaveImage", "inputs": {"images": ["1", 0], "filename_prefix": "x"}}
        });
        assert!(check(&good, &info(), &inputs).is_empty());

        let bad = json!({
            "1": {"class_type": "CheckpointLoaderSimple", "inputs": {"ckpt_name": "missing.safetensors"}},
            "2": {"class_type": "VAEEncode", "inputs": {"pixels": ["1", 0], "vae": ["9", 0]}},
            "3": {"class_type": "Hunyuan3DThing", "inputs": {}},
            "4": {"class_type": "SaveImage", "inputs": {"images": ["1", 5]}},
            "5": {"class_type": "LoadImage", "inputs": {"image": "{{input:other}}"}}
        });
        let problems = check(&bad, &info(), &inputs).join("\n");
        for expected in [
            "\"missing.safetensors\" isn't available",
            "wants IMAGE but node 1 output 0 gives MODEL",
            "links to node 9",
            "Hunyuan3DThing isn't installed",
            "missing required input filename_prefix",
            "has 3 output(s)",
            "no input named other",
        ] {
            assert!(problems.contains(expected), "{expected} not in:\n{problems}");
        }
        let no_output = json!({"1": {"class_type": "LoadImage", "inputs": {"image": "a.png"}}});
        assert!(check(&no_output, &info(), &inputs)[0].contains("no output node"));
    }

    #[test]
    fn every_kind_of_output_is_collected() {
        let entry = json!({"outputs": {
            "9": {"images": [{"filename": "a.png", "subfolder": "", "type": "output"}, {"filename": "p.png", "subfolder": "", "type": "temp"}]},
            "10": {"3d": [{"filename": "mesh.glb", "subfolder": "mesh", "type": "output"}]},
            "11": {"audio": [{"filename": "song.flac", "subfolder": "", "type": "output"}], "text": ["a caption"]}
        }});
        let (files, texts) = outputs(&entry);
        let mut names: Vec<_> = files.iter().map(|f| f.0.as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, ["a.png", "mesh.glb", "song.flac"]);
        assert_eq!(texts, ["a caption"]);
        let mut graph = json!({"1": {"inputs": {"image": "{{input:photo}}", "other": "{{input:none}}"}}});
        fill(&mut graph, &BTreeMap::from([("photo".into(), "spindle/photo.png".into())]));
        assert_eq!(graph["1"]["inputs"]["image"], "spindle/photo.png");
        assert_eq!(graph["1"]["inputs"]["other"], "{{input:none}}");
    }

    #[test]
    fn an_editor_workflow_becomes_the_api_format() {
        let info = json!({
            "LoadImage": {"input": {"required": {"image": [["a.png"]]}}, "input_order": {"required": ["image"]}, "output": ["IMAGE"]},
            "Gen": {"input": {"required": {"model": [["m.ckpt"]], "image": ["IMAGE"], "steps": ["INT", {}], "seed": ["INT", {}], "mode": [["x", "y"]]}},
                "input_order": {"required": ["model", "image", "steps", "seed", "mode"]}, "output": ["LAT"]},
            "Export": {"input": {"required": {"lat": ["LAT"], "prefix": ["STRING", {}]}, "optional": {"save": ["BOOLEAN", {}]}},
                "input_order": {"required": ["lat", "prefix"], "optional": ["save"]}, "output": ["STRING"], "output_name": ["glb_path"], "output_node": true},
            "PreviewAny": {"input": {"required": {"source": ["*", {}]}}, "output": ["STRING"], "output_node": true}
        });
        let ui = json!({"nodes": [
            {"id": 1, "type": "LoadImage", "mode": 0, "widgets_values": ["a.png", "image"], "inputs": [], "outputs": [{"type": "IMAGE"}]},
            {"id": 7, "type": "Reroute", "mode": 0, "inputs": [{"name": "", "type": "*", "link": 1}], "outputs": [{"type": "IMAGE"}]},
            {"id": 2, "type": "Gen", "mode": 0, "widgets_values": ["m.ckpt", 25, 42, "fixed", "y"], "inputs": [{"name": "image", "type": "IMAGE", "link": 2}], "outputs": [{"type": "LAT"}]},
            {"id": 3, "type": "Export", "mode": 0, "widgets_values": ["3D/knight", true], "inputs": [{"name": "lat", "type": "LAT", "link": 3}]},
            {"id": 9, "type": "Note", "mode": 0, "widgets_values": ["hello"]}
        ], "links": [[1, 1, 0, 7, 0, "IMAGE"], [2, 7, 0, 2, 0, "IMAGE"], [3, 2, 0, 3, 0, "LAT"]]});
        let mut api = ui_to_api(&ui, &info).unwrap();
        assert_eq!(api["1"]["inputs"], json!({"image": "a.png"}));
        assert_eq!(api["2"]["inputs"], json!({"model": "m.ckpt", "image": ["1", 0], "steps": 25, "seed": 42, "mode": "y"}));
        assert_eq!(api["3"]["inputs"], json!({"lat": ["2", 0], "prefix": "3D/knight", "save": true}));
        assert!(api.get("7").is_none() && api.get("9").is_none());
        assert!(check(&api, &info, &BTreeMap::new()).is_empty(), "{:?}", check(&api, &info, &BTreeMap::new()));
        report_paths(&mut api, &info);
        assert!(api.as_object().unwrap().values().any(|n| n["class_type"] == "PreviewAny" && n["inputs"]["source"] == json!(["3", 0])));
        assert_eq!(output_path("C:\\ComfyUI\\output\\3D\\knight_00001_.glb"), Some(("3D".into(), "knight_00001_.glb".into())));
        assert_eq!(output_path("3D/knight_00001_.glb"), Some(("3D".into(), "knight_00001_.glb".into())));
        assert_eq!(output_path("../secrets.glb"), None);
        assert_eq!(output_path("a caption"), None);
    }

    /// Converts and checks a folder of saved editor workflows against a saved node list:
    /// SPINDLE_COMFY_WORKFLOWS=DIR (with object_info.json beside the workflows' folder).
    #[test]
    #[ignore = "needs a saved ComfyUI node list and workflows"]
    fn saved_editor_workflows_convert_against_a_real_server() {
        let dir = std::path::PathBuf::from(std::env::var("SPINDLE_COMFY_WORKFLOWS").unwrap());
        let info: Value = serde_json::from_slice(&std::fs::read(dir.parent().unwrap().join("object_info.json")).unwrap()).unwrap();
        let mut entries: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).collect();
        entries.sort();
        for path in entries {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let Ok(ui) = serde_json::from_slice::<Value>(&std::fs::read(&path).unwrap()) else {
                println!("{name}: not JSON");
                continue;
            };
            if !is_ui(&ui) {
                let problems = check(&ui, &info, &BTreeMap::new());
                println!("{name}: API format, {}", if problems.is_empty() { "OK".into() } else { problems.join(" | ") });
                continue;
            }
            match ui_to_api(&ui, &info) {
                Err(e) => println!("{name}: CONVERT {e:#}"),
                Ok(mut api) => {
                    let problems = check(&api, &info, &BTreeMap::new());
                    if std::env::var("SPINDLE_COMFY_SHOW").is_ok_and(|kind| api.as_object().unwrap().values().any(|n| n["class_type"] == kind.as_str())) {
                        for n in api.as_object().unwrap().values().filter(|n| Some(n["class_type"].as_str().unwrap()) == std::env::var("SPINDLE_COMFY_SHOW").ok().as_deref()) {
                            println!("  {n}");
                        }
                    }
                    report_paths(&mut api, &info);
                    println!("{name}: {} nodes, {}", api.as_object().unwrap().len(),
                        if problems.is_empty() { "OK".into() } else { problems.join(" | ") });
                }
            }
        }
    }

    #[test]
    fn workflows_come_inline_or_from_a_file() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("flow.json"), r#"{"1":{"class_type":"LoadImage","inputs":{}}}"#).unwrap();
        let mut action = Action { action: "run".into(), workflow: Some(json!("flow.json")), ..Default::default() };
        assert!(action.graph(root.path()).unwrap()["1"].is_object());
        action.workflow = Some(json!({"prompt": {"1": {"class_type": "X", "inputs": {}}}}));
        assert!(action.graph(root.path()).unwrap()["1"].is_object());
        action.workflow = Some(json!({"nodes": [{"id": 1, "type": "LoadImage"}], "links": []}));
        assert!(is_ui(&action.graph(root.path()).unwrap()));
        action.workflow = Some(json!("../outside.json"));
        assert!(action.graph(root.path()).is_err());
        action.save = Some("../up".into());
        assert!(action.validate().is_err());
    }
}

#[cfg(test)]
mod dynamic_option_order {
    use serde_json::json;

    /// The node list's JSON sorts a dynamic option's inputs by name; the saved node keeps the
    /// order the values were written in (TextGenerate in a FLUX.3 Klein workflow).
    #[test]
    fn a_dynamic_options_values_follow_the_saved_nodes_order() {
        let info = json!({"TextGenerate": {"input": {"required": {
            "prompt": ["STRING", {}],
            "sampling_mode": ["COMFY_DYNAMICCOMBO_V3", {"options": [
                {"key": "on", "inputs": {"required": {
                    "temperature": ["FLOAT", {"min": 0.01, "max": 2.0}],
                    "top_k": ["INT", {"min": 0, "max": 1000}],
                    "top_p": ["FLOAT", {"min": 0.0, "max": 1.0}],
                    "min_p": ["FLOAT", {"min": 0.0, "max": 1.0}],
                    "repetition_penalty": ["FLOAT", {"min": 0.0, "max": 5.0}],
                    "seed": ["INT", {"min": 0}]
                }, "optional": {"presence_penalty": ["FLOAT", {"min": 0.0, "max": 5.0}]}}},
                {"key": "off", "inputs": {"required": {}}}
            ]}]
        }}, "input_order": {"required": ["prompt", "sampling_mode"]}, "output": ["STRING"], "output_node": true}});
        let inputs: Vec<_> = ["prompt", "sampling_mode", "sampling_mode.temperature", "sampling_mode.top_k", "sampling_mode.top_p",
            "sampling_mode.min_p", "sampling_mode.repetition_penalty", "sampling_mode.seed", "sampling_mode.presence_penalty"]
            .iter().map(|n| json!({"name": n, "widget": {"name": n}, "link": null})).collect();
        let ui = json!({"nodes": [{"id": 11, "type": "TextGenerate", "inputs": inputs,
            "widgets_values": ["a turkey", "on", 1, 1, 0.95, 0, 1.05, 0, 1.5]}], "links": []});
        let api = super::ui_to_api(&ui, &info).unwrap();
        let got = &api["11"]["inputs"];
        assert_eq!(got["sampling_mode.temperature"], 1);
        assert_eq!(got["sampling_mode.top_p"], 0.95);
        assert_eq!(got["sampling_mode.repetition_penalty"], 1.05);
        assert_eq!(got["sampling_mode.presence_penalty"], 1.5);
        assert!(super::check(&api, &info, &Default::default()).is_empty());
        // The check catches a value outside an option input's range.
        let mut bad = api.clone();
        bad["11"]["inputs"]["sampling_mode.top_p"] = json!(1.5);
        let problems = super::check(&bad, &info, &Default::default());
        assert!(problems.iter().any(|p| p.contains("sampling_mode.top_p") && p.contains("outside")), "{problems:?}");
    }
}
