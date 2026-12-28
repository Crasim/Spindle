//! Image generation and editing with ComfyUI.
//!
//! Spindle sends ComfyUI a workflow in its API format: a built-in text-to-image graph for
//! SDXL-style checkpoints (with a source image for edits), or the user's own API workflow. In the
//! user's workflow, text fields written as `{{prompt}}`, `{{negative}}`, `{{seed}}`,
//! `{{width}}` and `{{height}}` are filled in. Spindle then waits for the result and
//! downloads the images saved by the workflow.

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

mod render;
pub(crate) use render::{Progress, ProgressTx};

/// Give the guided image tool the same per-job wait as the general ComfyUI tool.
const COMFY_JOB_LIMIT: Duration = Duration::from_secs(60 * crate::comfy_api::DEFAULT_MINUTES);
pub(crate) const LOCAL_COMFYUI: &str = "http://127.0.0.1:8188";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum Backend {
    #[default]
    ComfyUi,
    StableDiffusion,
}

/// What an image request does. Every task runs on a workflow tagged for it, or on Spindle's
/// built-in graph when the server has what that needs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Task {
    #[default]
    New,
    Edit,
    RemoveBackground,
    Inpaint,
    Outpaint,
    Upscale,
}

impl Task {
    pub const ALL: [Task; 6] = [Task::New, Task::Edit, Task::RemoveBackground, Task::Inpaint, Task::Outpaint, Task::Upscale];

    pub fn label(self) -> &'static str {
        match self {
            Task::New => "New image",
            Task::Edit => "Edit with a reference",
            Task::RemoveBackground => "Remove background",
            Task::Inpaint => "Inpaint (change a masked area)",
            Task::Outpaint => "Outpaint (extend the canvas)",
            Task::Upscale => "Upscale",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Task::New => "new",
            Task::Edit => "edit",
            Task::RemoveBackground => "remove_background",
            Task::Inpaint => "inpaint",
            Task::Outpaint => "outpaint",
            Task::Upscale => "upscale",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Some(match text.trim().to_ascii_lowercase().replace(['-', ' '], "_").as_str() {
            "new" | "generate" | "create" | "txt2img" => Task::New,
            "edit" | "img2img" | "reference" => Task::Edit,
            "remove_background" | "remove_bg" | "background_removal" | "rembg" | "cutout" | "no_background" => Task::RemoveBackground,
            "inpaint" | "inpainting" | "fill" => Task::Inpaint,
            "outpaint" | "outpainting" | "extend" | "expand" | "uncrop" => Task::Outpaint,
            "upscale" | "enlarge" | "upres" | "super_resolution" => Task::Upscale,
            _ => return None,
        })
    }

    /// Works on an existing image.
    pub fn source(self) -> bool {
        self != Task::New
    }

    /// Needs a description of what to make.
    pub fn prompt(self) -> bool {
        matches!(self, Task::New | Task::Edit | Task::Inpaint | Task::Outpaint)
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Settings {
    pub url: String,
    /// Checkpoint for the built-in workflow; empty picks one.
    pub checkpoint: String,
    /// Path to a workflow in ComfyUI's API format; empty uses the built-in one.
    pub workflow: String,
    pub edit_workflow: String,
    pub backend: Backend,
    pub aspect_ratio: String,
    pub transparent: bool,
    /// Images per prompt when a request doesn't say.
    pub count: u32,
    pub profiles: Vec<Workflow>,
    pub default_profile: String,
}

impl Settings {
    pub fn configured(prefs: &crate::state::Preferences) -> bool {
        !match prefs.image_backend {
            Backend::ComfyUi => &prefs.comfyui,
            Backend::StableDiffusion => &prefs.sd_webui,
        }.trim().is_empty()
    }

    pub fn from(prefs: &crate::state::Preferences) -> Self {
        let address = match prefs.image_backend {
            Backend::ComfyUi if prefs.comfyui.trim().is_empty() => LOCAL_COMFYUI,
            Backend::ComfyUi => &prefs.comfyui,
            Backend::StableDiffusion => &prefs.sd_webui,
        };
        Self {
            url: address.trim().trim_end_matches('/').to_owned(),
            checkpoint: prefs.comfy_checkpoint.trim().to_owned(),
            workflow: prefs.comfy_workflow.trim().to_owned(),
            edit_workflow: prefs.comfy_edit_workflow.trim().to_owned(),
            backend: prefs.image_backend,
            aspect_ratio: prefs.image_aspect_ratio.clone(),
            transparent: prefs.image_transparent,
            count: prefs.image_count.clamp(1, MAX_IMAGES as u32),
            profiles: prefs.comfy_profiles.clone(),
            default_profile: prefs.comfy_profile.clone(),
        }
    }
    pub fn ready(&self) -> bool {
        !self.url.is_empty()
    }
    pub fn label(&self) -> &'static str {
        match self.backend {
            Backend::ComfyUi => "ComfyUI",
            Backend::StableDiffusion => "Stable Diffusion WebUI",
        }
    }

    pub async fn describe(&self) -> Result<String> {
        ensure!(
            self.ready(),
            "Set an image server in Settings › Model providers › Image"
        );
        let mut lines = vec![format!(
            "{} · default aspect {}",
            self.label(),
            if self.aspect_ratio.is_empty() {
                "1:1"
            } else {
                &self.aspect_ratio
            }
        )];
        if self.backend == Backend::StableDiffusion {
            let url = crate::local_servers::address(&self.url)?;
            let values: Value = client()?
                .get(format!("{url}/sdapi/v1/sd-models"))
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            lines.extend(
                values
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v["title"].as_str())
                    .take(60)
                    .map(|title| format!("Checkpoint: {title}")),
            );
        } else {
            let models = catalog(&self.url).await?;
            if models.checkpoints.is_empty() && models.diffusion.is_empty() {
                lines.push("ComfyUI responded and listed no checkpoint or diffusion model files.".into());
            }
            if !models.missing.is_empty() {
                lines.push(format!("Catalog incomplete: could not read {}.", models.missing.join(" or ")));
            }
            lines.push(format!(
                "Built-in transparent PNG: {}",
                if models.alpha() {
                    "available"
                } else {
                    "background removal model missing"
                }
            ));
            lines.extend(
                models
                    .checkpoints
                    .iter()
                    .take(50)
                    .map(|title| format!("Checkpoint: {title}")),
            );
            lines.extend(models.diffusion.iter().take(50).map(|name| {
                format!(
                    "Diffusion: {name}{}",
                    if Catalog::builtin_diffusion(name) {
                        " (built-in)"
                    } else {
                        " (requires workflow)"
                    }
                )
            }));
            lines.extend(self.profiles.iter().map(|p| {
                format!(
                    "Workflow {} ({}){} · presets: {} · options: {}",
                    p.name,
                    p.task().key(),
                    if p.name.eq_ignore_ascii_case(&self.default_profile) { " · selected" } else { "" },
                    if p.preview.is_some() { "preview, final" } else { "final" },
                    json!(p.parameters)
                )
            }));
            if !self.profiles.is_empty() {
                lines.push("For a saved workflow, leave model unset to use its saved weights and encoders.".into());
            }
            for task in Task::ALL {
                let tagged: Vec<_> = self.profiles.iter().filter(|p| p.task() == task).map(|p| p.name.as_str()).collect();
                let how = if !tagged.is_empty() {
                    format!("workflow {}", tagged.join(", "))
                } else {
                    models.builtin_task(task).unwrap_or_else(|| "not available: register a workflow for it".into())
                };
                lines.push(format!("Task {}: {how}", task.key()));
            }
        }
        Ok(lines.join("\n"))
    }
}

pub const ASPECT_RATIOS: [&str; 7] = ["1:1", "4:3", "3:4", "16:9", "9:16", "16:10", "10:16"];
const MAX_IMAGES: usize = 4;

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct Workflow {
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub edit: bool,
    /// The task this workflow does; older profiles only said whether they edit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<Task>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub parameters: BTreeMap<String, Value>,
    /// Where Spindle puts each value, chosen when the workflow was imported: slot name (such as
    /// `prompt`) → node and input. Used instead of typing {{prompt}} into the workflow.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub slots: BTreeMap<String, Slot>,
    /// Where in ComfyUI's saved workflows this came from, for reloading it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<PresetSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_preset: Option<PresetSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sampler_steps: Option<Slot>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub slot_classes: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct PresetSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<[u32; 2]>,
}

impl PresetSettings {
    fn validate(&self) -> Result<()> {
        ensure!(self.steps.is_none_or(|n| (1..=200).contains(&n)), "Set sampling steps from 1 to 200");
        if let Some([width, height]) = self.size {
            Options { width: Some(width), height: Some(height), ..Default::default() }.dimensions("")?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Preset { Preview, Final }

/// A node's input that takes one of Spindle's values.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct Slot {
    pub node: String,
    pub input: String,
}

/// The values an imported workflow can take, with labels, for a task.
pub fn slot_names(task: Task) -> Vec<(&'static str, &'static str)> {
    let mut names = Vec::new();
    if task.prompt() {
        names.extend([("prompt", "Prompt"), ("negative", "Negative prompt")]);
    }
    if task.source() {
        names.push(("image", "Source image"));
    }
    if task == Task::Inpaint {
        names.push(("mask", "Mask"));
    }
    if matches!(task, Task::New) {
        names.extend([("width", "Width"), ("height", "Height")]);
    }
    if task != Task::RemoveBackground && task != Task::Upscale {
        names.push(("seed", "Seed"));
    }
    names
}

/// Put each slot's placeholder into the workflow, so the usual filling applies.
fn apply_slots(graph: &mut Value, slots: &BTreeMap<String, Slot>) -> Result<()> {
    let mut mapped = std::collections::BTreeSet::new();
    for (name, slot) in slots {
        ensure!(mapped.insert((&slot.node, &slot.input)), "Node {} input {} is mapped more than once. Check Edit fields in Image settings.", slot.node, slot.input);
        let input = &graph[&slot.node]["inputs"][&slot.input];
        let matches = match name.as_str() {
            "width" | "height" | "seed" => input.is_number(),
            _ => input.is_string(),
        };
        ensure!(matches || input.as_str().is_some_and(|value| value.trim() == format!("{{{{{name}}}}}")),
            "Node {} input {} can no longer take the {name}. Reload the saved workflow and check Edit fields in Image settings.", slot.node, slot.input);
    }
    for (name, slot) in slots {
        graph[&slot.node]["inputs"][&slot.input] = json!(format!("{{{{{name}}}}}"));
    }
    Ok(())
}

fn check_slot_classes(graph: &Value, profile: &Workflow, repaired_prompt: bool) -> Result<()> {
    let roles = profile.slots.iter().map(|(name, slot)| (name.as_str(), slot))
        .chain(profile.sampler_steps.as_ref().map(|slot| ("steps", slot)));
    for (name, slot) in roles {
        if name == "prompt" && repaired_prompt { continue; }
        if let Some(expected) = profile.slot_classes.get(name) {
            let actual = graph[&slot.node]["class_type"].as_str().unwrap_or("missing");
            ensure!(actual == expected, "Node {} for {name} changed from {expected} to {actual}. Reload the workflow and choose the field again.", slot.node);
        }
    }
    Ok(())
}

fn apply_preset(
    graph: &mut Value, profile: &Workflow, request: &mut Request,
) -> Result<()> {
    let preset = match request.preset {
        Some(Preset::Preview) => Some(profile.preview.as_ref()
            .with_context(|| format!("Set up a Preview preset for {} in Image settings", profile.name))?),
        Some(Preset::Final) | None => profile.final_preset.as_ref(),
    };
    if let Some(preset) = preset {
        preset.validate()?;
        if let Some(steps) = preset.steps {
            let override_steps = request.parameters.get("steps").and_then(Value::as_u64)
                .unwrap_or(u64::from(steps));
            let slot = if let Some(slot) = &profile.sampler_steps {
                slot.clone()
            } else {
                let mut candidates = graph.as_object().into_iter().flat_map(|nodes| nodes.iter())
                    .filter(|(_, node)| node["inputs"]["steps"].as_u64().is_some() || node["inputs"]["steps"] == "{{steps}}");
                let (id, _) = candidates.next().context("This workflow has no steps field. Choose a sampling steps input in Image settings.")?;
                ensure!(candidates.next().is_none(), "This workflow has several steps fields. Choose the sampling steps input in Image settings.");
                Slot { node: id.clone(), input: "steps".into() }
            };
            let input = graph.get_mut(&slot.node).and_then(|n| n["inputs"].get_mut(&slot.input))
                .filter(|value| value.as_u64().is_some() || **value == "{{steps}}")
                .with_context(|| format!("Node {} input {} is no longer a steps field. Check Image settings.", slot.node, slot.input))?;
            ensure!(!profile.slots.values().any(|mapped| mapped == &slot),
                "Node {} input {} is shared by sampling steps and another mapped field. Check Image settings.", slot.node, slot.input);
            *input = json!(override_steps);
        }
    }
    if let Some([width, height]) = preset.and_then(|value| value.size) {
        let saved = graph.to_string();
        for name in ["width", "height"] {
            let placeholder = format!("{{{{{name}}}}}");
            ensure!(
                profile.slots.contains_key(name) || saved.contains(&placeholder),
                "This preset needs a mapped {name} field for {}. Open Edit fields in Image settings.", profile.name
            );
        }
        if !request.explicit_size {
            (request.width, request.height) = (width, height);
        }
    } else if !request.explicit_size && (request.preset == Some(Preset::Final) || preset.is_some()) {
        let dimension = |name: &str| {
            let slot = profile.slots.get(name)?;
            u32::try_from(graph[&slot.node]["inputs"][&slot.input].as_u64()?).ok()
        };
        if let (Some(width), Some(height)) = (dimension("width"), dimension("height")) {
            (request.width, request.height) = (width, height);
        }
    }
    Ok(())
}

/// The inputs of a workflow that can take a value: (node id, node title, input, current value).
pub fn widget_inputs(graph: &Value) -> Vec<(String, String, String, Value)> {
    let mut ids: Vec<&String> = graph.as_object().map(|o| o.keys().collect()).unwrap_or_default();
    ids.sort_by_key(|id| (id.parse::<u64>().unwrap_or(u64::MAX), (*id).clone()));
    let mut found = Vec::new();
    for id in ids {
        let node = &graph[id];
        let title = node["_meta"]["title"].as_str().filter(|t| !t.is_empty())
            .or(node["class_type"].as_str()).unwrap_or("Node").to_owned();
        for (input, value) in node["inputs"].as_object().into_iter().flatten() {
            if !value.is_array() && !value.is_object() {
                found.push((id.clone(), title.clone(), input.clone(), value.clone()));
            }
        }
    }
    found
}

fn prompt_source(graph: &Value, link: &Value) -> Option<Slot> {
    let mut pending = vec![link];
    let mut seen = std::collections::HashSet::new();
    while let Some(link) = pending.pop() {
        let Some(id) = link.as_array().and_then(|a| a.first()).and_then(|id| {
            id.as_str().map(str::to_owned).or_else(|| id.as_u64().map(|n| n.to_string()))
        }) else { continue };
        if !seen.insert(id.clone()) {
            continue;
        }
        let node = &graph[&id];
        let inputs = &node["inputs"];
        let fields: &[&str] = match node["class_type"].as_str() {
            Some("ComfySwitchNode") => match inputs["switch"].as_bool() {
                Some(true) => &["on_true"],
                Some(false) => &["on_false"],
                None => continue,
            },
            Some("PrimitiveString" | "PrimitiveStringMultiline") => &["value"],
            _ => &["text", "prompt", "text_g", "string", "conditioning", "positive", "source"],
        };
        for &field in fields {
            if inputs[field].is_string() {
                return Some(Slot { node: id, input: field.to_owned() });
            }
        }
        pending.extend(fields.iter().rev().filter_map(|&field| inputs.get(field)));
    }
    None
}

fn conditioning_slot(graph: &Value, input: &str) -> Option<Slot> {
    // Different samplers may share one source. Ambiguous graphs are mapped in Edit fields.
    let nodes = graph.as_object()?;
    let mut active = std::collections::HashSet::new();
    let mut pending: Vec<&str> = nodes.iter()
        .filter(|(_, node)| node["class_type"].as_str().is_some_and(|name| name.starts_with("SaveImage")))
        .map(|(id, _)| id.as_str()).collect();
    while let Some(id) = pending.pop() {
        if active.insert(id) {
            pending.extend(graph[id]["inputs"].as_object().into_iter().flat_map(|inputs| inputs.values())
                .filter_map(|value| value.as_array()?.first()?.as_str()));
        }
    }
    let mut slots = nodes.iter().filter(|(id, _)| active.is_empty() || active.contains(id.as_str()))
        .filter_map(|(_, node)| {
            let field = if input == "positive" && node["class_type"] == "BasicGuider" { "conditioning" } else { input };
            node["inputs"].get(field).filter(|value| value.is_array())
        })
        .map(|link| prompt_source(graph, link));
    let first = slots.next()??;
    slots.all(|slot| slot.as_ref() == Some(&first)).then_some(first)
}

pub fn correct_prompt_slot(graph: &Value, slots: &mut BTreeMap<String, Slot>) -> bool {
    let Some(positive) = conditioning_slot(graph, "positive") else {
        return false;
    };
    if slots.values().any(|slot| slot == &positive) {
        return false;
    }
    slots.insert("prompt".to_owned(), positive);
    true
}

/// A prompt marker on an inactive switch branch can't affect the sampled image.
fn bind_workflow_prompt(graph: &mut Value) -> Result<()> {
    let has_marker = graph.as_object().into_iter().flat_map(|nodes| nodes.values())
        .flat_map(|node| node["inputs"].as_object().into_iter().flat_map(|inputs| inputs.values()))
        .any(|value| value.as_str().is_some_and(|text| text.contains("{{prompt}}")));
    if let Some(active) = conditioning_slot(graph, "positive") {
        let input = &mut graph[&active.node]["inputs"][&active.input];
        if input.as_str().is_some_and(|value| value.contains("{{prompt}}")) {
            return Ok(());
        }
        ensure!(!has_marker && !input.as_str().is_some_and(|value| value.contains("{{")),
            "The prompt doesn't reach the workflow's active text input (node {} {}). Choose that field in Image settings.",
            active.node, active.input);
        *input = json!("{{prompt}}");
        return Ok(());
    }
    ensure!(has_marker,
        "Choose the Prompt input in Edit fields for this workflow, or add {{{{prompt}}}} to the workflow in ComfyUI");
    Ok(())
}

/// Good first guesses for where each value goes in the saved workflow.
pub fn suggest_slots(graph: &Value, task: Task) -> BTreeMap<String, Slot> {
    let mut slots = BTreeMap::new();
    let Some(nodes) = graph.as_object() else { return slots };
    if task.prompt() && let Some(slot) = conditioning_slot(graph, "positive").or_else(|| {
        if nodes.values().any(|node| node["inputs"]["positive"].is_array()) {
            return None;
        }
        let mut encoders = nodes.iter().filter(|(_, node)| {
            node["class_type"].as_str().is_some_and(|class| class.contains("TextEncode"))
                && node["inputs"]["text"].is_string()
        });
        let (node, _) = encoders.next()?;
        encoders.next().is_none().then(|| Slot { node: node.clone(), input: "text".into() })
    }) {
        slots.insert("prompt".to_owned(), slot);
    }
    let wanted: Vec<&str> = slot_names(task).iter().map(|(n, _)| *n).collect();
    for (id, node) in nodes {
        let inputs = &node["inputs"];
        if wanted.contains(&"seed") && !slots.contains_key("seed") {
            for key in ["seed", "noise_seed"] {
                if inputs[key].is_number() {
                    slots.insert("seed".to_owned(), Slot { node: id.clone(), input: key.to_owned() });
                    break;
                }
            }
        }
        let class = node["class_type"].as_str().unwrap_or("");
        if wanted.contains(&"width") && class.starts_with("Empty") && class.contains("Latent")
            && inputs["width"].is_number() && inputs["height"].is_number() && !slots.contains_key("width")
        {
            slots.insert("width".to_owned(), Slot { node: id.clone(), input: "width".into() });
            slots.insert("height".to_owned(), Slot { node: id.clone(), input: "height".into() });
        }
        if wanted.contains(&"image") && class == "LoadImage" && !slots.contains_key("image") {
            slots.insert("image".to_owned(), Slot { node: id.clone(), input: "image".into() });
        }
        if wanted.contains(&"mask") && class == "LoadImageMask" && !slots.contains_key("mask") {
            slots.insert("mask".to_owned(), Slot { node: id.clone(), input: "image".into() });
        }
    }
    slots
}

/// The workflows saved in ComfyUI (its Workflows panel), by path.
pub async fn server_workflows(url: &str) -> Result<Vec<String>> {
    let http = client()?;
    let base = prompt_endpoint(&http, &address(url)?).await?;
    let list: Value = http
        .get(userdata_endpoint(&base))
        .query(&[("dir", "workflows"), ("recurse", "true"), ("split", "false")])
        .send()
        .await?
        .error_for_status()
        .context("ComfyUI didn't list its saved workflows")?
        .json()
        .await?;
    let mut names: Vec<String> = list.as_array().into_iter().flatten()
        .filter_map(|v| v.as_str().or_else(|| v["path"].as_str()))
        .filter(|p| p.to_ascii_lowercase().ends_with(".json"))
        .map(str::to_owned)
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    Ok(names)
}

fn userdata_endpoint(base: &str) -> String {
    let base = base.strip_suffix("/api").unwrap_or(base);
    format!("{base}/api/userdata")
}

/// Fetch a workflow saved in ComfyUI, in API form.
pub async fn import_server_workflow(url: &str, path: &str) -> Result<Value> {
    let http = client()?;
    let base = prompt_endpoint(&http, &address(url)?).await?;
    let workflow = fetch_server_workflow(&http, &base, path).await?;
    api_workflow(&http, &base, workflow).await
}

async fn fetch_server_workflow(http: &reqwest::Client, base: &str, path: &str) -> Result<Value> {
    let encoded: String = format!("workflows/{path}").bytes().map(|b| match b {
        b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
        _ => format!("%{b:02X}"),
    }).collect();
    let mut response = http
        .get(format!("{}/{encoded}", userdata_endpoint(base)))
        .timeout(CATALOG_TIMEOUT)
        .send()
        .await?
        .error_for_status()
        .with_context(|| format!("ComfyUI couldn't send {path}"))?;
    serde_json::from_slice(&read_response(&mut response, 32 * 1024 * 1024).await?)
        .context("The saved workflow isn't JSON")
}

async fn api_workflow(http: &reqwest::Client, base: &str, workflow: Value) -> Result<Value> {
    if crate::comfy_api::is_ui(&workflow) {
        let info = crate::comfy_api::object_info(http, base).await?;
        crate::comfy_api::ui_to_api(&workflow, &info)
    } else {
        Ok(workflow)
    }
}

/// The ComfyUI saved-workflow path a profile was set up from: recorded since beta.100, or
/// its name for profiles set up before then.
fn server_source(profile: &Workflow, path: &str) -> Option<String> {
    if let Some(source) = &profile.source {
        return Some(source.clone());
    }
    let dir = crate::state::data_dir().ok()?.join("image-workflows");
    std::path::Path::new(path).starts_with(&dir).then(|| format!("{}.json", profile.name))
}

/// Where imported workflows are kept.
pub fn imported_path(name: &str) -> Result<std::path::PathBuf> {
    let slug: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    let dir = crate::state::data_dir()?.join("image-workflows");
    std::fs::create_dir_all(&dir)?;
    Ok(dir.join(format!("{}.json", slug.trim_matches('-'))))
}

impl Workflow {
    pub fn task(&self) -> Task {
        self.task.unwrap_or(if self.edit { Task::Edit } else { Task::New })
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            (1..=48).contains(&self.name.len())
                && !self.name.eq_ignore_ascii_case("builtin")
                && !self.name.chars().any(char::is_control),
            "Give the workflow a name up to 48 characters"
        );
        ensure!(
            !self.path.trim().is_empty(),
            "Choose an API workflow JSON file"
        );
        ensure!(self.parameters.len() <= 20, "Use up to 20 workflow options");
        for preset in self.preview.iter().chain(&self.final_preset) {
            preset.validate()?;
        }
        for name in self.slots.keys() {
            ensure!(
                slot_names(self.task()).iter().any(|(n, _)| n == name),
                "{name} isn't a value {} workflows take",
                self.task().label().to_lowercase()
            );
        }
        for (name, value) in &self.parameters {
            ensure!(
                !name.is_empty()
                    && name.len() <= 48
                    && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                    && ![
                        "prompt",
                        "negative",
                        "seed",
                        "width",
                        "height",
                        "count",
                        "transparent",
                        "model",
                        "image",
                        "mask",
                        "scale",
                        "pad_left",
                        "pad_top",
                        "pad_right",
                        "pad_bottom"
                    ]
                    .contains(&name.as_str()),
                "Invalid workflow option name {name}"
            );
            ensure!(
                scalar(value),
                "Use text, numbers, or booleans as workflow defaults"
            );
        }
        Ok(())
    }
}

fn scalar(value: &Value) -> bool {
    value.is_boolean() || value.is_number() || value.as_str().is_some_and(|s| s.len() <= 2048)
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct Options {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aspect_ratio: Option<String>,
    /// A new composition rather than a correction to a reference image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_scene: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transparent: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<Preset>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub parameters: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<Task>,
    /// Inpaint: an image whose white (or painted) area is what changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask: Option<String>,
    /// Outpaint: pixels to add on each side.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extend: Option<Extend>,
    /// Upscale: how many times larger (default 2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f32>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct Extend {
    #[serde(default)]
    pub left: u32,
    #[serde(default)]
    pub top: u32,
    #[serde(default)]
    pub right: u32,
    #[serde(default)]
    pub bottom: u32,
}

impl Extend {
    pub fn padding(&self) -> Result<[u32; 4]> {
        let sides = [self.left, self.top, self.right, self.bottom];
        ensure!(sides.iter().all(|n| *n <= 2048), "Extend each side by up to 2,048 pixels");
        Ok(sides.map(|n| n.next_multiple_of(8)))
    }

    /// "right=256,top=128", or one number for every side.
    pub fn parse(text: &str) -> Result<Self> {
        let mut e = Extend::default();
        if let Ok(all) = text.trim().parse::<u32>() {
            return Ok(Extend { left: all, top: all, right: all, bottom: all });
        }
        for part in text.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            let (side, n) = part.split_once('=').context("Use --extend right=256,top=128")?;
            let n: u32 = n.trim().parse().context("Give the pixels to add as a number")?;
            match side.trim().to_ascii_lowercase().as_str() {
                "left" => e.left = n,
                "top" | "up" => e.top = n,
                "right" => e.right = n,
                "bottom" | "down" => e.bottom = n,
                other => bail!("Unknown side {other}; use left, top, right or bottom"),
            }
        }
        Ok(e)
    }
}

/// Visual editor input, submitted by the same path as an attached image.
#[derive(Deserialize, Serialize)]
pub(crate) struct EditorEdit {
    pub name: String,
    pub task: Task,
    pub prompt: String,
    pub workflow: Option<String>,
    pub mask: Option<String>,
    pub extend: Option<Extend>,
}

impl Options {
    pub fn dimensions(&self, default: &str) -> Result<(u32, u32)> {
        ensure!(
            self.aspect_ratio.is_none() || self.width.is_none() && self.height.is_none(),
            "Choose an aspect ratio or set both width and height"
        );
        match (self.width, self.height) {
            (Some(w), Some(h)) => {
                ensure!(
                    [w, h]
                        .into_iter()
                        .all(|n| (256..=2048).contains(&n) && n % 8 == 0),
                    "Width and height each need to be multiples of 8 from 256 to 2,048"
                );
                Ok((w, h))
            }
            (None, None) => Ok(match self.aspect_ratio.as_deref().unwrap_or(default) {
                "" | "1:1" => (1024, 1024),
                "4:3" => (1024, 768),
                "3:4" => (768, 1024),
                "16:9" => (1024, 576),
                "9:16" => (576, 1024),
                "16:10" => (1024, 640),
                "10:16" => (640, 1024),
                _ => bail!(
                    "Choose one of these aspect ratios: {}",
                    ASPECT_RATIOS.join(", ")
                ),
            }),
            _ => bail!("Set both width and height"),
        }
    }

    pub fn command(mut text: &str) -> Result<(Self, &str)> {
        let mut options = Self::default();
        // A count before the prompt: "/image 4x a turkey" or "/image x4 a turkey".
        if let Some((first, rest)) = text.trim_start().split_once(char::is_whitespace)
            && let Some(n) = first.strip_suffix(['x', '×']).or_else(|| first.strip_prefix(['x', '×']))
            && let Ok(n) = n.parse::<u32>()
        {
            options.count = Some(n);
            text = rest.trim_start();
        }
        while text.trim_start().starts_with("--") {
            let (flag, rest) = text
                .trim_start()
                .split_once(char::is_whitespace)
                .unwrap_or((text.trim_start(), ""));
            text = rest.trim_start();
            match flag {
                "--transparent" => options.transparent = Some(true),
                "--opaque" => options.transparent = Some(false),
                "--aspect" | "--size" | "--count" | "--model" | "--workflow" | "--option" | "--task" | "--mask"
                | "--extend" | "--scale" | "--preset" => {
                    let (value, rest) = if let Some(quoted) = text.strip_prefix('"') {
                        quoted
                            .split_once('"')
                            .context("Close the quoted image option")?
                    } else {
                        text.split_once(char::is_whitespace).unwrap_or((text, ""))
                    };
                    ensure!(!value.is_empty(), "Give a value for {flag}");
                    text = rest.trim_start();
                    match flag {
                        "--aspect" => options.aspect_ratio = Some(value.into()),
                        "--count" => {
                            options.count = Some(value.parse().context("Enter an image count")?)
                        }
                        "--model" => options.model = Some(value.into()),
                        "--workflow" => options.workflow = Some(value.into()),
                        "--preset" => options.preset = Some(match value.to_ascii_lowercase().as_str() {
                            "preview" => Preset::Preview,
                            "final" => Preset::Final,
                            _ => bail!("Choose the preview or final image preset"),
                        }),
                        "--task" => options.task = Some(Task::parse(value).with_context(|| format!("Unknown image task {value}"))?),
                        "--mask" => options.mask = Some(value.into()),
                        "--extend" => options.extend = Some(Extend::parse(value)?),
                        "--scale" => options.scale = Some(value.trim_end_matches(['x', '×']).parse().context("Enter a scale such as 2")?),
                        "--option" => {
                            let (key, value) =
                                value.split_once('=').context("Use --option NAME=VALUE")?;
                            options.parameters.insert(
                                key.into(),
                                serde_json::from_str(value).unwrap_or_else(|_| json!(value)),
                            );
                        }
                        _ => {
                            let (w, h) = value
                                .split_once(['x', 'X', '×'])
                                .context("Use --size WIDTHxHEIGHT")?;
                            options.width = Some(w.parse().context("Enter a width")?);
                            options.height = Some(h.parse().context("Enter a height")?);
                        }
                    }
                }
                "--" => break,
                _ => bail!("Unknown image option {flag}"),
            }
        }
        Ok((options, text))
    }
}

#[derive(Clone, Debug)]
pub struct Request {
    pub prompt: String,
    pub negative: String,
    pub width: u32,
    pub height: u32,
    pub seed: u64,
    pub count: u32,
    pub transparent: bool,
    pub model: Option<String>,
    pub workflow: Option<String>,
    pub preset: Option<Preset>,
    pub parameters: BTreeMap<String, Value>,
    use_source_dimensions: bool,
    explicit_size: bool,
    pub new_scene: bool,
    pub task: Task,
    /// Outpaint padding: left, top, right, bottom.
    pub pad: [u32; 4],
    pub scale: f32,
}

impl Request {
    pub fn new(prompt: &str) -> Self {
        Self {
            prompt: prompt.trim().to_owned(),
            negative: "blurry, low quality, watermark, text, deformed".into(),
            width: 1024,
            height: 1024,
            seed: seed(),
            count: 1,
            transparent: false,
            model: None,
            workflow: None,
            preset: None,
            parameters: BTreeMap::new(),
            use_source_dimensions: true,
            explicit_size: false,
            new_scene: false,
            task: Task::New,
            pad: [0; 4],
            scale: 2.0,
        }
    }

    pub fn configured(prompt: &str, options: &Options, settings: &Settings) -> Result<Self> {
        let mut request = Self::new(prompt);
        (request.width, request.height) = options.dimensions(&settings.aspect_ratio)?;
        request.use_source_dimensions = options.aspect_ratio.is_none() && options.width.is_none();
        request.explicit_size = !request.use_source_dimensions;
        request.new_scene = options.new_scene.unwrap_or_default();
        request.preset = options.preset;
        request.count = options.count.unwrap_or(settings.count.max(1));
        ensure!(
            (1..=MAX_IMAGES as u32).contains(&request.count),
            "Request one to {MAX_IMAGES} images"
        );
        request.transparent = options.transparent.unwrap_or(settings.transparent);
        request.model = options
            .model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        ensure!(
            request
                .model
                .as_ref()
                .is_none_or(|s| s.len() <= 256 && !s.chars().any(char::is_control)),
            "Invalid image model name"
        );
        request.workflow = options
            .workflow
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        ensure!(
            options.parameters.len() <= 20 && options.parameters.values().all(scalar),
            "Use up to 20 text, number, or boolean options"
        );
        request.parameters.clone_from(&options.parameters);
        request.task = options.task.unwrap_or_default();
        if let Some(e) = &options.extend {
            request.pad = e.padding()?;
        }
        if request.task == Task::Outpaint {
            ensure!(request.pad.iter().any(|n| *n > 0), "Say how far to extend, such as right=256");
        }
        if let Some(scale) = options.scale {
            ensure!((1.0..=8.0).contains(&scale), "Upscale between 1 and 8 times");
            request.scale = scale;
        }
        if request.task == Task::RemoveBackground {
            request.transparent = true;
        }
        Ok(request)
    }
}

fn seed() -> u64 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    (nanos as u64 ^ (nanos >> 64) as u64) % 1_000_000_000_000
}

/// What came back: the image and what made it.
pub struct Image {
    pub images: Vec<Vec<u8>>,
    pub checkpoint: String,
    pub seconds: u64,
}

pub const MAX_SOURCE_BYTES: usize = 6 * 1024 * 1024;

pub struct Source {
    pub bytes: Vec<u8>,
    pub format: image::ImageFormat,
    dimensions: (u32, u32),
}

impl Source {
    pub fn read(path: &std::path::Path) -> Result<Self> {
        use std::io::Read;
        let file = std::fs::File::open(path)?;
        ensure!(file.metadata()?.is_file(), "Select a regular image file");
        let mut bytes = Vec::new();
        file.take(MAX_SOURCE_BYTES as u64 + 1).read_to_end(&mut bytes)?;
        Self::new(bytes)
    }

    pub fn from_base64(encoded: &str) -> Result<Self> {
        use base64::Engine as _;
        ensure!(!encoded.is_empty() && encoded.len() <= MAX_SOURCE_BYTES.div_ceil(3) * 4, "Use an image up to 6 MB");
        Self::new(base64::engine::general_purpose::STANDARD.decode(encoded)?)
    }

    pub fn dimensions(&self) -> (u32, u32) {
        self.dimensions
    }

    fn paint_region(&self) -> Result<Option<PaintRegion>> {
        let image = image::load_from_memory_with_format(&self.bytes, self.format)?.into_rgba8();
        Ok(PaintRegion::around_mask(&image))
    }

    pub fn new(bytes: Vec<u8>) -> Result<Self> {
        ensure!(bytes.len() <= MAX_SOURCE_BYTES, "Use an image up to 6 MB");
        let format = image::guess_format(&bytes).context("Select a PNG or JPEG to edit")?;
        ensure!(
            matches!(format, image::ImageFormat::Png | image::ImageFormat::Jpeg),
            "Select a PNG or JPEG to edit"
        );
        let dimensions = image::ImageReader::with_format(std::io::Cursor::new(&bytes), format)
            .into_dimensions()
            .context("Read the source image dimensions")?;
        ensure!(
            dimensions.0 <= 4096 && dimensions.1 <= 4096,
            "Use an image up to 4,096 pixels per side"
        );
        Ok(Self {
            bytes,
            format,
            dimensions,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PaintRegion {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

impl PaintRegion {
    /// Keep enough surrounding image for the model to see the feature being edited.
    fn around_mask(image: &image::RgbaImage) -> Option<Self> {
        let (width, height) = image.dimensions();
        let (mut left, mut top, mut right, mut bottom) = (width, height, 0, 0);
        for (x, y, _) in image.enumerate_pixels().filter(|(_, _, pixel)| pixel[3] < 255) {
            left = left.min(x);
            top = top.min(y);
            right = right.max(x + 1);
            bottom = bottom.max(y + 1);
        }
        if left >= right || top >= bottom {
            return None;
        }
        let margin = ((right - left).max(bottom - top) / 2).clamp(64, 192);
        let axis = |start: u32, end: u32, size: u32| {
            let length = (end - start + 2 * margin).max(384).next_multiple_of(16).min(size);
            let offset = ((start + end).saturating_sub(length) / 2).min(size - length);
            (offset, length)
        };
        let (x, crop_width) = axis(left, right, width);
        let (y, crop_height) = axis(top, bottom, height);
        (crop_width < width || crop_height < height).then_some(Self { x, y, width: crop_width, height: crop_height })
    }

    /// A one-sided extension needs the new strip plus enough of the adjacent scene to blend it.
    fn beside_extension((width, height): (u32, u32), [left, top, right, bottom]: [u32; 4]) -> Option<Self> {
        let horizontal = left.max(right);
        let vertical = top.max(bottom);
        if left.min(right) == 0 && vertical == 0 && horizontal > 0 && width > 400 {
            let crop = (384 + horizontal).next_multiple_of(16);
            let x = if right > 0 { width + right - crop } else { 0 };
            Some(Self { x, y: 0, width: crop, height })
        } else if top.min(bottom) == 0 && horizontal == 0 && vertical > 0 && height > 400 {
            let crop = (384 + vertical).next_multiple_of(16);
            let y = if bottom > 0 { height + bottom - crop } else { 0 };
            Some(Self { x: 0, y, width, height: crop })
        } else {
            None
        }
    }
}

impl Source {
    /// Already has see-through pixels, such as an area erased in a paint program.
    pub fn has_transparency(&self) -> bool {
        image::load_from_memory_with_format(&self.bytes, self.format)
            .is_ok_and(|i| i.color().has_alpha() && i.to_rgba8().pixels().any(|p| p[3] < 255))
    }

    /// The image with the mask in its transparency: where the mask is white, the image becomes
    /// see-through. ComfyUI's Load Image reads that as the area to change, and the pixels stay
    /// as they were.
    pub fn masked(&self, mask: &Source) -> Result<Source> {
        let base = image::load_from_memory_with_format(&self.bytes, self.format)?.to_rgba8();
        let mask = image::load_from_memory_with_format(&mask.bytes, mask.format)?;
        let mask = if mask.width() != base.width() || mask.height() != base.height() {
            mask.resize_exact(base.width(), base.height(), image::imageops::FilterType::Triangle)
        } else {
            mask
        };
        // A painted mask may be white strokes, or strokes on a see-through layer.
        let rgba = mask.to_rgba8();
        let layered = rgba.pixels().any(|p| p[3] < 255);
        let mut out = base;
        let mut changed = 0usize;
        for (pixel, m) in out.pixels_mut().zip(rgba.pixels()) {
            let luma = (u32::from(m[0]) * 299 + u32::from(m[1]) * 587 + u32::from(m[2]) * 114) / 1000;
            let amount = if layered { u32::from(m[3]) * luma / 255 } else { luma };
            if amount > 127 {
                changed += 1;
            }
            pixel[3] = (255 - amount.min(255)) as u8;
        }
        ensure!(changed > 0, "The mask is empty: paint the area to change in white");
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(out).write_to(&mut png, image::ImageFormat::Png)?;
        Ok(Source { bytes: png.into_inner(), format: image::ImageFormat::Png, dimensions: self.dimensions })
    }
}

pub(crate) fn client() -> Result<reqwest::Client> {
    crate::local_servers::client(Duration::from_secs(60))
}

pub(crate) fn address(input: &str) -> Result<String> {
    let input = input.trim();
    if input.is_empty() {
        Ok(LOCAL_COMFYUI.into())
    } else if input.contains("://") {
        crate::local_servers::address(input)
    } else {
        let mut url = reqwest::Url::parse(&format!("http://{input}"))
            .context("Enter a ComfyUI hostname or HTTP address")?;
        let authority = input.split('/').next().unwrap_or(input);
        if !authority.rsplit(']').next().is_some_and(|host| host.contains(':')) {
            let _ = url.set_port(Some(8188));
        }
        crate::local_servers::address(url.as_str())
    }
}

#[derive(Default)]
pub struct Catalog {
    pub checkpoints: Vec<String>,
    pub diffusion: Vec<String>,
    encoders: Vec<String>,
    vaes: Vec<String>,
    background: Vec<String>,
    reference: bool,
    pub upscalers: Vec<String>,
    pub missing: Vec<&'static str>,
}

const CATALOG_TIMEOUT: Duration = Duration::from_secs(8);

async fn object(http: &reqwest::Client, url: &str, node: &str) -> Result<Value> {
    let value: Value = http
        .get(format!("{url}/object_info/{node}"))
        .timeout(CATALOG_TIMEOUT)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    Ok(value.get(node).cloned().unwrap_or_default())
}

pub(crate) fn choice_options<'a>(node: &'a Value, field: &str) -> Option<&'a Vec<Value>> {
    ["required", "optional"].into_iter().find_map(|section| {
        let specs = &node["input"][section][field];
        specs[0].as_array().or_else(|| specs[1]["options"].as_array())
    })
}

fn choices(node: &Value, field: &str) -> Vec<String> {
    choice_options(node, field).into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

async fn model_files(http: &reqwest::Client, url: &str, folder: &str) -> Result<Vec<String>> {
    Ok(http.get(format!("{url}/models/{folder}"))
        .timeout(CATALOG_TIMEOUT).send().await?.error_for_status()?
        .json::<Vec<String>>().await?)
}

fn model_choices(node: &Value, input: &str, files: Result<Vec<String>>) -> Vec<String> {
    let mut names = choices(node, input);
    names.extend(files.unwrap_or_default());
    names.sort();
    names.dedup();
    names
}

pub async fn catalog(url: &str) -> Result<Catalog> {
    let http = client()?;
    catalog_endpoint(&http, &address(url)?).await.map(|(_, catalog)| catalog)
}

pub(crate) fn alternate_api(url: &str) -> Option<String> {
    (!url.ends_with("/api")).then(|| format!("{url}/api"))
}

async fn catalog_endpoint(http: &reqwest::Client, url: &str) -> Result<(String, Catalog)> {
    let first = catalog_at(http, url).await;
    if first.as_ref().is_ok_and(|catalog| catalog.missing.is_empty() && catalog.model_count() > 0) {
        return Ok((url.to_owned(), first?));
    }
    if let Some(other) = alternate_api(url)
        && let Ok(catalog) = catalog_at(http, &other).await
        && first.as_ref().map_or(true, |first|
            (catalog.model_count() > 0, catalog.missing.is_empty(), catalog.model_count())
                > (first.model_count() > 0, first.missing.is_empty(), first.model_count()))
    {
        return Ok((other, catalog));
    }
    Ok((url.to_owned(), first?))
}

async fn catalog_at(http: &reqwest::Client, url: &str) -> Result<Catalog> {
    let (upscale_node, upscale_files) = tokio::join!(
        object(http, url, "UpscaleModelLoader"),
        model_files(http, url, "upscale_models"),
    );
    let (checkpoints, diffusion, clip, vae, background, reference, checkpoint_files, diffusion_files, encoder_files, vae_files) = tokio::join!(
        object(http, url, "CheckpointLoaderSimple"),
        object(http, url, "UNETLoader"),
        object(http, url, "CLIPLoader"),
        object(http, url, "VAELoader"),
        object(http, url, "LoadBackgroundRemovalModel"),
        object(http, url, "ReferenceLatent"),
        model_files(http, url, "checkpoints"),
        model_files(http, url, "diffusion_models"),
        model_files(http, url, "text_encoders"),
        model_files(http, url, "vae"),
    );
    let mut missing = vec![];
    for (label, node, field, files) in [
        ("checkpoints", &checkpoints, "ckpt_name", &checkpoint_files),
        ("diffusion models", &diffusion, "unet_name", &diffusion_files),
    ] {
        if files.is_err() && node.as_ref().ok().and_then(|node| choice_options(node, field)).is_none() {
            missing.push(label);
        }
    }
    let checkpoints = model_choices(&checkpoints.unwrap_or_default(), "ckpt_name", checkpoint_files);
    let diffusion = model_choices(&diffusion.unwrap_or_default(), "unet_name", diffusion_files);
    ensure!(
        missing.is_empty() || !checkpoints.is_empty() || !diffusion.is_empty(),
        "Couldn't read the ComfyUI catalog at {url} (missing {}). If ComfyUI is on another device, use its reachable LAN or VPN address in Settings › Model providers › Image.",
        missing.join(" and "),
    );
    Ok(Catalog {
        checkpoints,
        diffusion,
        encoders: model_choices(&clip.unwrap_or_default(), "clip_name", encoder_files),
        vaes: model_choices(&vae.unwrap_or_default(), "vae_name", vae_files),
        background: choices(&background.unwrap_or_default(), "bg_removal_name"),
        reference: reference.is_ok_and(|node| !node.is_null()),
        upscalers: model_choices(&upscale_node.unwrap_or_default(), "model_name", upscale_files),
        missing,
    })
}

async fn prompt_endpoint(http: &reqwest::Client, url: &str) -> Result<String> {
    for endpoint in std::iter::once(url.to_owned()).chain(alternate_api(url)) {
        let Ok(response) = http.get(format!("{endpoint}/prompt"))
            .timeout(CATALOG_TIMEOUT).send().await.and_then(reqwest::Response::error_for_status)
        else { continue; };
        if response.json::<Value>().await.is_ok_and(|value| value["exec_info"].is_object()) {
            return Ok(endpoint);
        }
    }
    bail!("Couldn't reach the ComfyUI prompt API at {url}. Check the address and that the server is reachable from this device.")
}

impl Catalog {
    pub(crate) fn model_count(&self) -> usize {
        self.checkpoints.len() + self.diffusion.len()
    }

    pub fn alpha(&self) -> bool {
        !self.background.is_empty()
    }

    /// A checkpoint made for inpainting, when one is installed.
    pub fn inpaint_checkpoint(&self) -> Option<&String> {
        self.checkpoints.iter().find(|n| {
            let l = n.to_lowercase();
            l.contains("inpaint") && !["audio", "sd3", "flux"].iter().any(|w| l.contains(w))
        })
    }

    /// How the built-in graphs can do each task on this server.
    pub fn builtin_task(&self, task: Task) -> Option<String> {
        match task {
            Task::New | Task::Edit => (self.model_count() > 0).then(|| "built-in".into()),
            Task::RemoveBackground => self.background.first().map(|m| format!("built-in with {m}")),
            Task::Inpaint | Task::Outpaint => self.paint_model("").ok().map(|m| format!("built-in with {m}")),
            Task::Upscale => Some(match self.upscalers.first() {
                Some(m) => format!("built-in with {m}"),
                None => "built-in (Lanczos resize; add an upscale model for detail)".into(),
            }),
        }
    }

    pub fn builtin_diffusion(name: &str) -> bool {
        let name = normal_model(name);
        name.contains("flux3") && name.contains("klein")
            || name.contains("flux2") && name.contains("klein")
            || name.contains("flux1") && (name.contains("schnell") || name.contains("dev"))
    }

    fn paint_model(&self, wanted: &str) -> Result<String> {
        if !wanted.is_empty() {
            return self.model(wanted);
        }
        // Keep masked edits on a compatible FLUX Klein stack when it is available.
        // Check the encoder and VAE as well as the diffusion weight before choosing it.
        self.diffusion.iter().find(|name| {
            let family = normal_model(name);
            flux_klein(name) && has_weight(&self.encoders, klein_encoder(&family)).is_some()
                && has_weight(&self.vaes, "flux2vae").is_some()
        }).cloned().or_else(|| self.inpaint_checkpoint().cloned())
            .or_else(|| pick(&self.checkpoints))
            .context("ComfyUI lists no compatible paint model. Register an Inpaint or Outpaint workflow.")
    }

    fn model(&self, wanted: &str) -> Result<String> {
        if wanted.is_empty() {
            return pick(&self.checkpoints)
                .or_else(|| {
                    self.diffusion
                        .iter()
                        .find(|name| Self::builtin_diffusion(name))
                        .cloned()
                })
                .context("No compatible built-in image model found. Register a ComfyUI workflow");
        }
        self.checkpoints
            .iter()
            .chain(&self.diffusion)
            .find(|name| name.eq_ignore_ascii_case(wanted))
            .or_else(|| {
                let family = normal_model(wanted);
                matches!(family.as_str(), "flux1" | "flux2" | "flux3")
                    .then(|| {
                        self.diffusion.iter().find(|name| {
                            normal_model(name).contains(&family) && Self::builtin_diffusion(name)
                        })
                    })
                    .flatten()
            })
            .cloned()
            .with_context(|| format!("ComfyUI does not list the image model {wanted}"))
    }
}

fn flux_klein(name: &str) -> bool {
    let name = normal_model(name);
    name.contains("klein") && (name.contains("flux2") || name.contains("flux3"))
}

fn klein_encoder(family: &str) -> &'static str {
    if family.contains("flux3") { "qwen3vl4b" }
    else if family.contains("9b") { "qwen38b" }
    else { "qwen34b" }
}

fn has_weight<'a>(weights: &'a [String], needle: &str) -> Option<&'a String> {
    weights.iter().find(|name| normal_model(name).contains(needle))
}

fn normal_model(name: &str) -> String {
    name.to_ascii_lowercase().replace(['.', '-', '_', ' '], "")
}

/// The checkpoint the built-in workflow uses when none is chosen: an SDXL image model.
pub fn pick(names: &[String]) -> Option<String> {
    let lower = |n: &String| n.to_lowercase();
    let image = |n: &&String| {
        let l = lower(n);
        ![
            "inpaint", "audio", "sd3", "ace_step", "refiner", "video", "svd", "flux",
        ]
        .iter()
        .any(|w| l.contains(w))
    };
    names
        .iter()
        .filter(image)
        .find(|n| lower(n).contains("sd_xl_base"))
        .or_else(|| names.iter().filter(image).find(|n| lower(n).contains("xl")))
        .or_else(|| names.iter().find(image))
        .cloned()
}

/// The built-in text-to-image workflow (SDXL settings).
fn builtin(checkpoint: &str, r: &Request, source: Option<&str>) -> Value {
    let mut graph = json!({
        "4": {"class_type": "CheckpointLoaderSimple", "inputs": {"ckpt_name": checkpoint}},
        "5": {"class_type": "EmptyLatentImage", "inputs": {"width": r.width, "height": r.height, "batch_size": r.count}},
        "6": {"class_type": "CLIPTextEncode", "inputs": {"text": r.prompt, "clip": ["4", 1]}},
        "7": {"class_type": "CLIPTextEncode", "inputs": {"text": r.negative, "clip": ["4", 1]}},
        "3": {"class_type": "KSampler", "inputs": {
            "seed": r.seed, "steps": 25, "cfg": 6.5, "sampler_name": "dpmpp_2m",
            "scheduler": "karras", "denoise": 1.0,
            "model": ["4", 0], "positive": ["6", 0], "negative": ["7", 0], "latent_image": ["5", 0]
        }},
        "8": {"class_type": "VAEDecode", "inputs": {"samples": ["3", 0], "vae": ["4", 2]}},
        "9": {"class_type": "SaveImage", "inputs": {"filename_prefix": "spindle", "images": ["8", 0]}}
    });
    if let Some(source) = source {
        graph["10"] = json!({"class_type": "LoadImage", "inputs": {"image": source}});
        graph["5"] =
            json!({"class_type": "VAEEncode", "inputs": {"pixels": ["11", 0], "vae": ["4", 2]}});
        graph["11"] = json!({"class_type":"ImageScale","inputs":{
            "image":["10",0],"upscale_method":"lanczos","width":r.width,"height":r.height,"crop":"disabled"
        }});
        if r.count > 1 {
            graph["12"] = json!({"class_type":"RepeatLatentBatch","inputs":{"samples":["5",0],"amount":r.count}});
            graph["3"]["inputs"]["latent_image"] = json!(["12", 0]);
        }
        graph["3"]["inputs"]["denoise"] = json!(if r.new_scene { 0.84 } else { 0.6 });
    }
    graph
}

fn flux_graph(name: &str, models: &Catalog, r: &Request, source: Option<&str>) -> Result<Value> {
    let family = normal_model(name);
    ensure!(
        Catalog::builtin_diffusion(name),
        "Register a ComfyUI workflow for the diffusion model {name}"
    );
    let new = family.contains("flux3");
    let klein = family.contains("klein");
    let full = family.contains("base");
    let required = |list: &[String], needle: &str| -> Result<String> {
        has_weight(list, needle).cloned().with_context(|| format!("ComfyUI is missing {needle} for {name}"))
    };
    let (clip, vae, steps, cfg, latent) = if new || klein {
        let encoder = klein_encoder(&family);
        let clip = json!({"class_type":"CLIPLoader","inputs":{
            "clip_name":required(&models.encoders,encoder)?,
            "type":if new {"flux3"} else {"flux2"},"device":"default"
        }});
        let steps = if full {
            50
        } else if new {
            16
        } else {
            4
        };
        (
            clip,
            required(&models.vaes, "flux2vae")?,
            steps,
            if full { 3.5 } else { 1.0 },
            "EmptyFlux2LatentImage",
        )
    } else {
        let clip = json!({"class_type":"DualCLIPLoader","inputs":{
            "clip_name1":required(&models.encoders,"clipl")?,
            "clip_name2":required(&models.encoders,"t5xxl")?,
            "type":"flux","device":"default"
        }});
        let vae = models
            .vaes
            .iter()
            .find(|n| n.rsplit(['/', '\\']).next() == Some("ae.safetensors"))
            .context("ComfyUI is missing ae.safetensors for FLUX.1")?;
        (
            clip,
            vae.clone(),
            if family.contains("schnell") { 4 } else { 20 },
            1.0,
            "EmptySD3LatentImage",
        )
    };
    let align = if klein { 16 } else { 8 };
    let mut graph = json!({
        "1":{"class_type":"UNETLoader","inputs":{"unet_name":name,"weight_dtype":"default"}},
        "2":clip,
        "3":{"class_type":"VAELoader","inputs":{"vae_name":vae}},
        "4":{"class_type":"CLIPTextEncode","inputs":{"clip":["2",0],"text":r.prompt}},
        "5":{"class_type":"ConditioningZeroOut","inputs":{"conditioning":["4",0]}},
        "6":{"class_type":latent,"inputs":{"width":r.width.next_multiple_of(align),"height":r.height.next_multiple_of(align),"batch_size":r.count}},
        "7":{"class_type":"KSampler","inputs":{"model":["1",0],"positive":["4",0],"negative":["5",0],
           "latent_image":["6",0],"seed":r.seed,"steps":steps,"cfg":cfg,"sampler_name":"euler","scheduler":"simple","denoise":1.0}},
        "8":{"class_type":"VAEDecode","inputs":{"samples":["7",0],"vae":["3",0]}},
        "9":{"class_type":"SaveImage","inputs":{"filename_prefix":"spindle","images":["8",0]}}
    });
    if !klein && !family.contains("schnell") {
        graph["10"] =
            json!({"class_type":"FluxGuidance","inputs":{"conditioning":["4",0],"guidance":3.5}});
        graph["7"]["inputs"]["positive"] = json!(["10", 0]);
    }
    if let Some(source) = source {
        ensure!(
            klein && models.reference,
            "Register a reference-image edit workflow for {name}"
        );
        graph["11"] = json!({"class_type":"LoadImage","inputs":{"image":source}});
        graph["12"] = json!({"class_type":"VAEEncode","inputs":{"pixels":["11",0],"vae":["3",0]}});
        reference_conditioning(&mut graph, "12");
    }
    Ok(graph)
}

fn reference_conditioning(graph: &mut Value, latent: &str) {
    for (id, input) in [("13", "positive"), ("14", "negative")] {
        let conditioning = graph["7"]["inputs"][input].clone();
        graph[id] = json!({"class_type":"ReferenceLatent","inputs":{
            "conditioning": conditioning, "latent": [latent, 0]
        }});
        graph["7"]["inputs"][input] = json!([id, 0]);
    }
}

fn transparent_output(graph: &mut Value, models: &Catalog) -> Result<()> {
    let model = models.background.iter().find(|s| s.to_ascii_lowercase().contains("birefnet"))
        .or_else(|| models.background.first())
        .context("ComfyUI needs a background-removal model to make a transparent PNG. You can also select an alpha-output workflow")?;
    let images = graph["9"]["inputs"]["images"].clone();
    graph["90"] =
        json!({"class_type":"LoadBackgroundRemovalModel","inputs":{"bg_removal_name":model}});
    graph["91"] = json!({"class_type":"RemoveBackground","inputs":{"image":images,"bg_removal_model":["90",0]}});
    graph["92"] = json!({"class_type":"InvertMask","inputs":{"mask":["91",0]}});
    graph["93"] =
        json!({"class_type":"JoinImageWithAlpha","inputs":{"image":images,"alpha":["92",0]}});
    graph["9"]["inputs"]["images"] = json!(["93", 0]);
    Ok(())
}

/// Fill a user's workflow: `{{prompt}}` and the others become the request's values. A field
/// that is exactly `{{seed}}`, `{{width}}` or `{{height}}` becomes a number.
fn fill(workflow: &Value, r: &Request, source: Option<&str>) -> Value {
    match workflow {
        Value::String(s) => match s.trim() {
            "{{seed}}" => json!(r.seed),
            "{{width}}" => json!(r.width),
            "{{height}}" => json!(r.height),
            "{{count}}" => json!(r.count),
            "{{transparent}}" => json!(r.transparent),
            "{{model}}" => r
                .model
                .as_ref()
                .map_or_else(|| workflow.clone(), |name| json!(name)),
            "{{image}}" => source.map_or_else(|| workflow.clone(), |name| json!(name)),
            key if key.starts_with("{{")
                && key.ends_with("}}")
                && r.parameters.contains_key(&key[2..key.len() - 2]) =>
            {
                r.parameters[&key[2..key.len() - 2]].clone()
            }
            _ => Value::String(
                s.replace("{{prompt}}", &r.prompt)
                    .replace("{{negative}}", &r.negative)
                    .replace("{{seed}}", &r.seed.to_string()),
            ),
        },
        Value::Array(a) => Value::Array(a.iter().map(|v| fill(v, r, source)).collect()),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, v)| (k.clone(), fill(v, r, source)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// The task's own slots: {{mask}} (the source, whose transparency is the mask), the outpaint
/// padding and the upscale factor.
fn fill_task(workflow: &Value, r: &Request, source: Option<&str>) -> Value {
    match workflow {
        Value::String(s) => match s.trim() {
            "{{mask}}" => source.map_or_else(|| workflow.clone(), |name| json!(name)),
            "{{pad_left}}" => json!(r.pad[0]),
            "{{pad_top}}" => json!(r.pad[1]),
            "{{pad_right}}" => json!(r.pad[2]),
            "{{pad_bottom}}" => json!(r.pad[3]),
            "{{scale}}" => json!(r.scale),
            _ => workflow.clone(),
        },
        Value::Array(a) => Value::Array(a.iter().map(|v| fill_task(v, r, source)).collect()),
        Value::Object(o) => Value::Object(o.iter().map(|(k, v)| (k.clone(), fill_task(v, r, source))).collect()),
        other => other.clone(),
    }
}

fn workflow<'a>(
    settings: &'a Settings,
    r: &Request,
    task: Task,
) -> Result<Option<(&'a str, Option<&'a Workflow>)>> {
    let wanted = r.workflow.as_deref().unwrap_or("");
    if wanted.eq_ignore_ascii_case("builtin")
        || wanted.is_empty() && settings.default_profile.eq_ignore_ascii_case("builtin")
    {
        ensure!(
            r.parameters.is_empty(),
            "Choose a registered workflow to set custom node options"
        );
        return Ok(None);
    }
    if !wanted.is_empty() {
        let profile = settings
            .profiles
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(wanted))
            .with_context(|| format!("No registered image workflow named {wanted}"))?;
        ensure!(
            profile.task() == task,
            "The workflow {} is for {}, not {}",
            profile.name,
            profile.task().key(),
            task.key()
        );
        profile.validate()?;
        return Ok(Some((&profile.path, Some(profile))));
    }
    // The default workflow when it does this task, then any workflow tagged for it.
    let tagged = settings
        .profiles
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case(&settings.default_profile) && p.task() == task)
        .or_else(|| settings.profiles.iter().find(|p| p.task() == task));
    if let Some(profile) = tagged {
        profile.validate()?;
        return Ok(Some((&profile.path, Some(profile))));
    }
    ensure!(
        r.parameters.is_empty(),
        "Choose a registered workflow to set custom node options"
    );
    let path = match task {
        Task::New => &settings.workflow,
        Task::Edit => &settings.edit_workflow,
        _ => return Ok(None),
    };
    Ok((!path.is_empty()).then_some((path.as_str(), None)))
}

/// Whether the user set a default workflow that does this task (rather than Automatic).
fn chosen_default(settings: &Settings, task: Task) -> bool {
    settings.profiles.iter().any(|p| p.name.eq_ignore_ascii_case(&settings.default_profile) && p.task() == task)
}

/// Point a workflow's model loaders at `name`: checkpoint loaders for a checkpoint, diffusion
/// model loaders for a diffusion model. False when the workflow has no loader of that kind.
fn swap_model(graph: &mut Value, name: &str, models: &Catalog) -> bool {
    let input = if models.checkpoints.iter().any(|c| c == name) {
        "ckpt_name"
    } else if models.diffusion.iter().any(|d| d == name) {
        "unet_name"
    } else {
        return false;
    };
    let mut swapped = false;
    for node in graph.as_object_mut().into_iter().flat_map(|n| n.values_mut()) {
        if let Some(slot) = node.get_mut("inputs").and_then(|i| i.get_mut(input))
            && slot.is_string()
        {
            *slot = json!(name);
            swapped = true;
        }
    }
    swapped
}

/// In a saved editor workflow, the first Load Image takes the source image (and a Load Image
/// Mask the mask) unless the workflow already marks them with {{image}} and {{mask}}.
fn auto_slots(graph: &mut Value, task: Task) {
    let text = graph.to_string();
    let Some(nodes) = graph.as_object_mut() else { return };
    let mut ids: Vec<(u64, String)> = nodes.keys().map(|k| (k.parse().unwrap_or(u64::MAX), k.clone())).collect();
    ids.sort();
    if task.source() && !text.contains("{{image}}")
        && let Some((_, id)) = ids.iter().find(|(_, id)| nodes[id]["class_type"] == "LoadImage")
    {
        nodes.get_mut(id).unwrap()["inputs"]["image"] = json!("{{image}}");
    }
    if task == Task::Inpaint && !text.contains("{{mask}}") {
        for (_, id) in &ids {
            if nodes[id]["class_type"] == "LoadImageMask" {
                let inputs = &mut nodes.get_mut(id).unwrap()["inputs"];
                inputs["image"] = json!("{{mask}}");
                inputs["channel"] = json!("alpha");
            }
        }
    }
}

fn checkpoint_loader(checkpoint: &str) -> Value {
    json!({"class_type": "CheckpointLoaderSimple", "inputs": {"ckpt_name": checkpoint}})
}

fn remove_background_graph(models: &Catalog, image: &str) -> Result<(Value, String)> {
    let model = models.background.iter().find(|s| s.to_ascii_lowercase().contains("birefnet"))
        .or_else(|| models.background.first())
        .context("ComfyUI needs a background-removal model (such as BiRefNet), or register a workflow tagged remove_background")?;
    Ok((json!({
        "1": {"class_type": "LoadImage", "inputs": {"image": image}},
        "90": {"class_type": "LoadBackgroundRemovalModel", "inputs": {"bg_removal_name": model}},
        "91": {"class_type": "RemoveBackground", "inputs": {"image": ["1", 0], "bg_removal_model": ["90", 0]}},
        "92": {"class_type": "InvertMask", "inputs": {"mask": ["91", 0]}},
        "93": {"class_type": "JoinImageWithAlpha", "inputs": {"image": ["1", 0], "alpha": ["92", 0]}},
        "9": {"class_type": "SaveImage", "inputs": {"filename_prefix": "spindle", "images": ["93", 0]}}
    }), model.clone()))
}

fn upscale_graph(models: &Catalog, image: &str, (w, h): (u32, u32), scale: f32) -> Result<(Value, String)> {
    let (tw, th) = ((w as f32 * scale).round() as u32, (h as f32 * scale).round() as u32);
    ensure!(tw <= 16_384 && th <= 16_384, "That would be over 16,384 pixels per side");
    let mut graph = json!({
        "1": {"class_type": "LoadImage", "inputs": {"image": image}},
        "3": {"class_type": "ImageScale", "inputs": {"image": ["1", 0], "upscale_method": "lanczos", "width": tw, "height": th, "crop": "disabled"}},
        "9": {"class_type": "SaveImage", "inputs": {"filename_prefix": "spindle", "images": ["3", 0]}}
    });
    let label = match models.upscalers.iter().find(|m| m.to_lowercase().contains("4x")).or(models.upscalers.first()) {
        Some(model) => {
            graph["2"] = json!({"class_type": "UpscaleModelLoader", "inputs": {"model_name": model}});
            graph["4"] = json!({"class_type": "ImageUpscaleWithModel", "inputs": {"upscale_model": ["2", 0], "image": ["1", 0]}});
            graph["3"]["inputs"]["image"] = json!(["4", 0]);
            model.clone()
        }
        None => "Lanczos".into(),
    };
    Ok((graph, label))
}

fn paint_graph(models: &Catalog, r: &Request, checkpoint: &str, image: &str, region: Option<PaintRegion>) -> Result<Value> {
    let diffusion = models.diffusion.iter().any(|name| name == checkpoint);
    let (mut graph, load, encode, sampler, vae) = if diffusion {
        ensure!(flux_klein(checkpoint),
            "Choose a compatible paint model or register an {} workflow for {checkpoint}", r.task.key());
        let mut graph = flux_graph(checkpoint, models, r, None)?;
        if r.task == Task::Inpaint {
            graph["4"]["inputs"]["text"] = json!(flux_inpaint_prompt(&r.prompt));
        }
        (graph, "20", "21", "7", json!(["3", 0]))
    } else {
        (json!({
        "4": checkpoint_loader(checkpoint),
        "6": {"class_type": "CLIPTextEncode", "inputs": {"text": r.prompt, "clip": ["4", 1]}},
        "7": {"class_type": "CLIPTextEncode", "inputs": {"text": r.negative, "clip": ["4", 1]}},
        "3": {"class_type": "KSampler", "inputs": {
            "seed": r.seed, "steps": 30, "cfg": 6.5, "sampler_name": "dpmpp_2m", "scheduler": "karras", "denoise": 1.0,
            "model": ["4", 0], "positive": ["6", 0], "negative": ["7", 0]
        }},
        "8": {"class_type": "VAEDecode", "inputs": {"samples": ["3", 0], "vae": ["4", 2]}},
        "9": {"class_type": "SaveImage", "inputs": {"filename_prefix": "spindle", "images": ["8", 0]}}
        }), "1", "5", "3", json!(["4", 2]))
    };
    graph[load] = json!({"class_type": "LoadImage", "inputs": {"image": image}});
    let original = json!([load, 0]);
    let (canvas, full_mask) = if r.task == Task::Outpaint {
        let [left, top, right, bottom] = r.pad;
        let feathering = (r.width.min(r.height) / 12).clamp(24, 96);
        graph["11"] = json!({"class_type": "ImagePadForOutpaint", "inputs": {
            "image": original, "left": left, "top": top, "right": right, "bottom": bottom, "feathering": feathering
        }});
        (json!(["11", 0]), json!(["11", 1]))
    } else {
        (original.clone(), json!([load, 1]))
    };
    let (pixels, mask, x, y) = if let Some(PaintRegion { x, y, width, height }) = region {
        graph["26"] = json!({"class_type": "ImageCrop", "inputs": {"image": canvas, "x": x, "y": y, "width": width, "height": height}});
        graph["27"] = json!({"class_type": "CropMask", "inputs": {"mask": full_mask, "x": x, "y": y, "width": width, "height": height}});
        (json!(["26", 0]), json!(["27", 0]), x, y)
    } else {
        (canvas.clone(), full_mask, 0, 0)
    };
    if diffusion && r.task == Task::Inpaint {
        graph["23"] = json!({"class_type": "VAEEncode", "inputs": {"pixels": pixels, "vae": vae}});
        if models.reference {
            reference_conditioning(&mut graph, "23");
        }
        // Start with the intact subject and add noise only where the user painted.
        graph[encode] = json!({"class_type": "SetLatentNoiseMask", "inputs": {"samples": ["23", 0], "mask": mask}});
    } else {
        // The adjacent pixels guide outpainting. A separate subject reference can copy it into the new strip.
        graph[encode] = json!({"class_type": "VAEEncodeForInpaint", "inputs": {
            "pixels": pixels, "vae": vae, "mask": mask, "grow_mask_by": 8
        }});
    }
    graph[sampler]["inputs"]["latent_image"] = json!([encode, 0]);
    let composite_mask = if r.task == Task::Inpaint { feather_mask(&mut graph, mask) } else { mask };
    // Keep all pixels outside the original mask exact, including on a cropped render.
    graph["22"] = json!({"class_type": "ImageCompositeMasked", "inputs": {
        "destination": canvas, "source": ["8", 0], "x": x, "y": y, "resize_source": false, "mask": composite_mask
    }});
    graph["9"]["inputs"]["images"] = json!(["22", 0]);
    Ok(graph)
}

fn feather_mask(graph: &mut Value, mask: Value) -> Value {
    graph["28"] = json!({"class_type": "MaskToImage", "inputs": {"mask": mask}});
    graph["29"] = json!({"class_type": "ImageBlur", "inputs": {"image": ["28", 0], "blur_radius": 8, "sigma": 3.0}});
    graph["30"] = json!({"class_type": "ImageToMask", "inputs": {"image": ["29", 0], "channel": "red"}});
    graph["31"] = json!({"class_type": "MaskComposite", "inputs": {
        "destination": mask, "source": ["30", 0], "operation": "multiply", "x": 0, "y": 0
    }});
    json!(["31", 0])
}

fn flux_inpaint_prompt(prompt: &str) -> String {
    let prompt = prompt.trim_end_matches('.');
    // A one-word object name is an addition in a local edit, not a new-image caption.
    if !prompt.is_empty() && prompt.chars().all(|c| c.is_alphabetic() || c == '-')
        && !["blur", "brighten", "darken", "delete", "erase", "fix", "recolor", "remove", "sharpen", "smooth"]
            .iter().any(|verb| prompt.eq_ignore_ascii_case(verb))
    {
        format!("Add {prompt} to the existing subject in the reference image. Keep its original head, anatomy, pose, lighting, and style. Fit the {prompt} naturally to the existing subject.")
    } else {
        format!("Edit the reference image locally: {prompt}. Preserve existing subjects, anatomy, pose, and style except where the requested edit changes them. Fit additions naturally to the existing subject.")
    }
}

pub async fn run(
    settings: &Settings,
    r: &Request,
    source: Option<Source>,
    mask: Option<Source>,
    cancel: Arc<AtomicBool>,
    progress: Option<&ProgressTx>,
) -> Result<Image> {
    render::report(progress, Progress::new("Checking image settings"));
    let _time = crate::diagnostics::Timing::start("Background image generation");
    ensure!(
        settings.ready(),
        "Set the image server in Settings › Model providers › Image"
    );
    let task = if r.task == Task::New && source.is_some() { Task::Edit } else { r.task };
    ensure!(!task.prompt() || !r.prompt.is_empty(), "Describe the image to make");
    ensure!(!task.source() || source.is_some(), "{} needs an image to work on", task.label());
    let source = if task == Task::Inpaint {
        let source = source.context("Missing the source image")?;
        Some(tokio::task::spawn_blocking(move || {
            let _time = crate::diagnostics::Timing::start("Image mask preparation");
            if let Some(mask) = mask { return source.masked(&mask); }
            ensure!(source.has_transparency(),
                "Paint the area to change, or give a mask image (white where it should change)");
            Ok(source)
        }).await??)
    } else { source };
    let source_dimensions = source.as_ref().map(|s| s.dimensions);
    let mut request = r.clone();
    if r.use_source_dimensions
        && let Some(source) = &source
    {
        (request.width, request.height) = (
            (source.dimensions.0 / 8 * 8).max(8),
            (source.dimensions.1 / 8 * 8).max(8),
        );
    }
    let r = &request;
    if settings.backend == Backend::StableDiffusion {
        ensure!(r.preset.is_none(), "Render presets belong to registered ComfyUI workflows");
        ensure!(
            matches!(task, Task::New | Task::Edit),
            "Stable Diffusion WebUI makes and edits images here. Choose ComfyUI for {}",
            task.label().to_lowercase()
        );
        render::report(progress, Progress::new("Waiting for Stable Diffusion"));
        return stable_diffusion(&settings.url, r, source, cancel).await;
    }
    let address = address(&settings.url)?;
    let http = client()?;
    let selected = workflow(settings, r, task)?;
    ensure!(r.preset.is_none() || selected.is_some_and(|(_, profile)| profile.is_some()),
        "Select a registered ComfyUI workflow to use a render preset");
    let (url, graph, checkpoint) = if let Some((workflow_path, profile)) = selected {
        let base = prompt_endpoint(&http, &address).await?;
        // Use the current server workflow. A cached import is only needed if an older
        // profile points to a file the server no longer lists.
        let cached = || -> Result<Value> {
            let text = std::fs::read_to_string(workflow_path)
                .with_context(|| format!("Couldn't read the workflow {workflow_path}"))?;
            serde_json::from_str(&text).context("The workflow isn't valid JSON. Save it from ComfyUI again.")
        };
        let workflow = if let Some(source) = profile.and_then(|p| server_source(p, workflow_path)) {
            match fetch_server_workflow(&http, &base, &source).await {
                Ok(workflow) => workflow,
                Err(_) if profile.is_some_and(|profile| profile.source.is_none()) => cached()?,
                Err(error) => return Err(error).with_context(|| format!("Couldn't refresh the saved ComfyUI workflow {source}")),
            }
        } else {
            cached()?
        };
        let editor = crate::comfy_api::is_ui(&workflow);
        let mut workflow = api_workflow(&http, &base, workflow).await?;
        let mut request = r.clone();
        if let Some(profile) = profile {
            let mut slots = profile.slots.clone();
            let repaired_prompt = task.prompt() && correct_prompt_slot(&workflow, &mut slots);
            check_slot_classes(&workflow, profile, repaired_prompt)?;
            apply_preset(&mut workflow, profile, &mut request)?;
            apply_slots(&mut workflow, &slots)?;
        }
        if editor {
            auto_slots(&mut workflow, task);
        }
        if task.prompt() {
            bind_workflow_prompt(&mut workflow)?;
        }
        let text = workflow.to_string();
        ensure!(
            workflow
                .as_object()
                .is_some_and(|o| !o.is_empty() && o.values().all(|n| n.get("class_type").is_some())),
            "The workflow isn't a ComfyUI workflow. Save it from ComfyUI, or use Workflow › Export (API)."
        );
        if source.is_some() {
            ensure!(
                workflow
                    .as_object()
                    .unwrap()
                    .values()
                    .any(
                        |node| node["inputs"].as_object().is_some_and(|inputs| inputs
                            .values()
                            .any(|v| v.as_str().is_some_and(|s| s.trim() == "{{image}}")))
                    ),
                "The workflow needs {{{{image}}}} in an input, usually Load Image's image field"
            );
        }
        if let Some(profile) = profile {
            let mut options = profile.parameters.clone();
            for (key, value) in &r.parameters {
                let original = options.get_mut(key).with_context(|| {
                    format!("Unknown option {key} for workflow {}", profile.name)
                })?;
                ensure!(
                    original.is_string() == value.is_string()
                        && original.is_boolean() == value.is_boolean(),
                    "Use the configured value type for workflow option {key}"
                );
                *original = value.clone();
            }
            request.parameters = options;
        }
        // A saved workflow supplies its own model and encoder pairing. A request can
        // override it explicitly, and workflows with a model slot use the default.
        let wanted = r.model.clone().or_else(|| {
            (text.contains("{{model}}") && !settings.checkpoint.is_empty()).then(|| settings.checkpoint.clone())
        });
        let mut used_model = None;
        let url = if text.contains("{{model}}") {
            let name = wanted.as_deref().unwrap_or("");
            let models = catalog_at(&http, &base).await?;
            request.model = Some(models.model(name)?);
            used_model = request.model.clone();
            base
        } else if let Some(wanted) = &wanted {
            // Point the workflow's own model loader at the chosen model.
            let models = catalog_at(&http, &base).await?;
            let name = models.model(wanted)?;
            if !swap_model(&mut workflow, &name, &models) {
                let label = profile.map_or(workflow_path, |p| p.name.as_str());
                // A workflow picked automatically gives way to the built-in one, which can use
                // the chosen model; a workflow asked for by name says why it can't.
                if r.workflow.is_none() && r.preset.is_none() && !chosen_default(settings, task) && matches!(task, Task::New | Task::Edit)
                    && (models.checkpoints.contains(&name) || Catalog::builtin_diffusion(&name))
                {
                    let mut builtin = r.clone();
                    builtin.workflow = Some("builtin".into());
                    builtin.model = Some(name);
                    return Box::pin(run(settings, &builtin, source, None, cancel, progress)).await;
                }
                bail!(
                    "The workflow {label} has no model loader that can take {name}. Choose another model, or add {{{{model}}}} to its loader in ComfyUI"
                );
            }
            used_model = Some(name);
            base
        } else {
            base
        };
        let uploaded = upload(&http, &url, r.seed, source).await?;
        let workflow = fill_task(&workflow, r, uploaded.as_deref());
        let name = std::path::Path::new(workflow_path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let label = profile.map_or(name, |p| p.name.clone());
        (
            url,
            fill(&workflow, &request, uploaded.as_deref()),
            match used_model {
                Some(model) => format!("{label} with {model}"),
                None => label,
            },
        )
    } else {
        let (url, models) = catalog_endpoint(&http, &address).await?;
        if matches!(task, Task::New | Task::Edit) {
            let checkpoint = models.model(r.model.as_deref().unwrap_or(&settings.checkpoint))?;
            let uploaded = upload(&http, &url, r.seed, source).await?;
            let mut graph = if models.diffusion.contains(&checkpoint) {
                flux_graph(&checkpoint, &models, r, uploaded.as_deref())?
            } else {
                builtin(&checkpoint, r, uploaded.as_deref())
            };
            if r.transparent {
                transparent_output(&mut graph, &models)?;
            }
            (url, graph, checkpoint)
        } else if matches!(task, Task::Inpaint | Task::Outpaint) {
            let model = models.paint_model(r.model.as_deref().unwrap_or(&settings.checkpoint))?;
            let source = source.context("Missing the source image")?;
            let (source, region) = if flux_klein(&model) && task == Task::Inpaint {
                tokio::task::spawn_blocking(move || -> Result<_> {
                    let region = source.paint_region()?;
                    Ok((source, region))
                }).await??
            } else {
                let region = flux_klein(&model).then(|| PaintRegion::beside_extension(source.dimensions(), r.pad)).flatten();
                (source, region)
            };
            let uploaded = upload(&http, &url, r.seed, Some(source)).await?.context("Missing the source image")?;
            let graph = paint_graph(&models, r, &model, &uploaded, region)?;
            (url, graph, model)
        } else {
            let uploaded = upload(&http, &url, r.seed, source).await?.context("Missing the source image")?;
            let (graph, label) = if task == Task::RemoveBackground {
                remove_background_graph(&models, &uploaded)?
            } else {
                upscale_graph(&models, &uploaded, source_dimensions.unwrap_or((1024, 1024)), r.scale)?
            };
            (url, graph, label)
        }
    };
    ensure!(!cancel.load(Ordering::Relaxed), "Stopped");
    let started = Instant::now();
    let match_dimensions = selected.is_none() && matches!(task, Task::New | Task::Edit);
    // A workflow that can't make a batch runs once per image, with a new seed each time.
    let mut graph = graph;
    let rounds = if r.count > 1 && selected.is_some() && !set_batch(&mut graph, r.count) { r.count } else { 1 };
    let mut images = Vec::new();
    for round in 0..rounds {
        let mut graph = graph.clone();
        if round > 0 {
            reseed(&mut graph, r.seed.wrapping_add(u64::from(round)));
        }
        let submitted = submit(&http, &url, &graph, r, match_dimensions, &cancel, progress).await?;
        images.extend(submitted);
    }
    images.truncate(MAX_IMAGES);
    Ok(Image {
        images,
        checkpoint,
        seconds: started.elapsed().as_secs(),
    })
}

/// Queue a graph, wait for it, and fetch the images it saved.
async fn submit(
    http: &reqwest::Client,
    url: &str,
    graph: &Value,
    r: &Request,
    match_dimensions: bool,
    cancel: &AtomicBool,
    progress: Option<&ProgressTx>,
) -> Result<Vec<Vec<u8>>> {
    let client_id = format!("spindle-{}", crate::sync::core::hex(&crate::vault::random::<8>()?));
    let mut response = http
        .post(format!("{url}/prompt"))
        .json(&json!({"prompt": graph, "client_id": client_id}))
        .send()
        .await
        .with_context(|| format!("Couldn't submit to ComfyUI at {url}. Check its queue before retrying."))?;
    let status = response.status();
    let queued: Value = serde_json::from_slice(&read_response(&mut response, 4 * 1024 * 1024).await?)
        .with_context(|| format!("ComfyUI returned an invalid submission response (HTTP {status})"))?;
    if let Some(err) = queued.get("error") {
        let details = queued["node_errors"]
            .as_object()
            .map(|n| {
                // Each problem with its node, message and details, such as
                // "#11 TextGenerate: Value bigger than max (sampling_mode.top_p: 1.5, max 1.0)".
                n.iter()
                    .flat_map(|(id, e)| {
                        let class = e["class_type"].as_str().unwrap_or("").to_owned();
                        let id = id.clone();
                        e["errors"].as_array().cloned().unwrap_or_default().into_iter().map(move |e| {
                            let message = e["message"].as_str().unwrap_or("");
                            let details = e["details"].as_str().unwrap_or("");
                            let what = match (message.is_empty(), details.is_empty()) {
                                (false, false) => format!("{message}: {details}"),
                                (true, _) => details.to_owned(),
                                (_, true) => message.to_owned(),
                            };
                            format!("#{id} {class}: {what}")
                        })
                    })
                    .collect::<Vec<_>>()
                    .join("; ")
            })
            .unwrap_or_default();
        bail!(
            "ComfyUI refused the workflow: {}{}",
            err["message"].as_str().unwrap_or("unknown error"),
            if details.is_empty() {
                String::new()
            } else {
                format!(" ({details})")
            }
        );
    }
    ensure!(status.is_success(), "ComfyUI couldn't queue the workflow (HTTP {status})");
    let id = queued["prompt_id"]
        .as_str()
        .filter(|id| (1..=128).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
        .context("ComfyUI didn't return a prompt id")?
        .to_owned();
    let entry = render::Job { http, base: url, graph, id: &id, client_id: &client_id, progress, cancel }.wait().await?;
    let files = output_images(&entry["outputs"]);
    ensure!(!files.is_empty(), "ComfyUI job {id} finished without saving an image");
    render::report(progress, Progress::new("Retrieving images"));
    let mut images = Vec::new();
    for image in files.into_iter().take(MAX_IMAGES) {
        let download = http.get(format!("{url}/view"))
            .query(&[("filename", &image.0), ("subfolder", &image.1), ("type", &image.2)]);
        let mut attempts = 0;
        let bytes = loop {
            ensure!(!cancel.load(Ordering::Relaxed), "Stopped");
            let fetched = async {
                let mut response = download.try_clone().expect("a GET request can be cloned")
                    .send().await?.error_for_status()?;
                read_response(&mut response, 128 << 20).await
            }.await;
            match fetched {
                Ok(bytes) => break bytes,
                Err(error) if attempts == 2 => return Err(error).with_context(|| format!("Couldn't download output from ComfyUI job {id}")),
                Err(_) => {
                    attempts += 1;
                    render::report(progress, Progress::new("Reconnecting to download images"));
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
            }
        };
        let request = r.clone();
        images.push(tokio::task::spawn_blocking(move || png_image(bytes, &request, match_dimensions)).await??);
    }
    Ok(images)
}

/// Set the batch size of a workflow's empty latent images. False when it has none.
fn set_batch(graph: &mut Value, count: u32) -> bool {
    let mut set = false;
    for node in graph.as_object_mut().into_iter().flat_map(|n| n.values_mut()) {
        let latent = node["class_type"].as_str().is_some_and(|c| c.contains("Latent") && c.starts_with("Empty"));
        if let Some(slot) = node.get_mut("inputs").and_then(|i| i.get_mut("batch_size"))
            && latent
            && slot.is_number()
        {
            *slot = json!(count);
            set = true;
        }
    }
    set
}

/// Give every sampler a new seed.
fn reseed(graph: &mut Value, seed: u64) {
    for node in graph.as_object_mut().into_iter().flat_map(|n| n.values_mut()) {
        for key in ["seed", "noise_seed"] {
            if let Some(slot) = node.get_mut("inputs").and_then(|i| i.get_mut(key))
                && slot.is_number()
            {
                *slot = json!(seed);
            }
        }
    }
}

async fn stable_diffusion(
    url: &str,
    r: &Request,
    source: Option<Source>,
    cancel: Arc<AtomicBool>,
) -> Result<Image> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let http = crate::local_servers::client(Duration::from_secs(600))?;
    let url = crate::local_servers::address(url)?;
    ensure!(
        !r.transparent && r.workflow.is_none() && r.parameters.is_empty(),
        "Choose ComfyUI for transparent PNGs or node workflows"
    );
    let mut input = json!({
        "prompt": r.prompt, "negative_prompt": r.negative, "seed": r.seed,
        "width": r.width, "height": r.height, "steps": 25, "cfg_scale": 6.5, "batch_size": r.count
    });
    if let Some(name) = &r.model {
        let models: Value = http
            .get(format!("{url}/sdapi/v1/sd-models"))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let model = models
            .as_array()
            .into_iter()
            .flatten()
            .find(|m| m["title"] == *name || m["model_name"] == *name)
            .and_then(|m| m["title"].as_str())
            .context("Stable Diffusion WebUI does not list that checkpoint")?;
        input["override_settings"] = json!({"sd_model_checkpoint":model});
    }
    let command = if let Some(source) = source {
        input["init_images"] = json!([STANDARD.encode(source.bytes)]);
        input["denoising_strength"] = json!(if r.new_scene { 0.84 } else { 0.6 });
        "img2img"
    } else {
        "txt2img"
    };
    let started = Instant::now();
    ensure!(!cancel.load(Ordering::Relaxed), "Stopped");
    let request = async {
        let mut response = http
            .post(format!("{url}/sdapi/v1/{command}"))
            .json(&input)
            .send()
            .await
            .with_context(|| format!("Couldn't reach Stable Diffusion WebUI at {url}"))?
            .error_for_status()?;
        let bytes = read_response(&mut response, 90 * 1024 * 1024).await?;
        let options = r.clone();
        tokio::task::spawn_blocking(move || {
            let body: Value = serde_json::from_slice(&bytes)?;
            let first = body["info"]
                .as_str()
                .and_then(|s| serde_json::from_str::<Value>(s).ok())
                .and_then(|info| info["index_of_first_image"].as_u64())
                .unwrap_or(0) as usize;
            let images = body["images"]
                .as_array()
                .into_iter()
                .flatten()
                .skip(first)
                .take(MAX_IMAGES)
                .filter_map(Value::as_str)
                .map(|encoded| png_image(STANDARD.decode(encoded)?, &options, true))
                .collect::<Result<Vec<_>>>()?;
            ensure!(
                !images.is_empty(),
                "Stable Diffusion WebUI returned no image"
            );
            Ok(Image {
                images,
                checkpoint: "Stable Diffusion WebUI".into(),
                seconds: started.elapsed().as_secs(),
            })
        }).await?
    };
    tokio::select! {
        result = request => result,
        _ = async {
            while !cancel.load(Ordering::Relaxed) {
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        } => bail!("Stopped waiting for Stable Diffusion WebUI"),
    }
}

pub(crate) async fn read_response(response: &mut reqwest::Response, limit: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            bytes.len() + chunk.len() <= limit,
            "Image server response is too large"
        );
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn png_image(bytes: Vec<u8>, r: &Request, match_dimensions: bool) -> Result<Vec<u8>> {
    let _time = crate::diagnostics::Timing::start("Image decode and resize");
    let format =
        image::guess_format(&bytes).context("The image server returned an unreadable file")?;
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(&bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let mut image = reader.decode()?;
    crate::media_quality::picture(&image)?;
    if r.transparent {
        ensure!(
            image.color().has_alpha() && image.to_rgba8().pixels().any(|p| p[3] < 255),
            "The image workflow returned an opaque image. Choose a workflow that produces an alpha channel"
        );
    }
    if format == image::ImageFormat::Png
        && (!match_dimensions || image.width() == r.width && image.height() == r.height)
    {
        return Ok(bytes);
    }
    if match_dimensions && (image.width() != r.width || image.height() != r.height) {
        image = image.resize_exact(r.width, r.height, image::imageops::FilterType::Lanczos3);
    }
    let mut png = std::io::Cursor::new(Vec::new());
    image.write_to(&mut png, image::ImageFormat::Png)?;
    Ok(png.into_inner())
}

async fn upload(
    http: &reqwest::Client,
    url: &str,
    seed: u64,
    source: Option<Source>,
) -> Result<Option<String>> {
    let Some(source) = source else {
        return Ok(None);
    };
    let ext = if source.format == image::ImageFormat::Jpeg {
        "jpg"
    } else {
        "png"
    };
    let name = format!("spindle-edit-{seed}.{ext}");
    let form = reqwest::multipart::Form::new()
        .text("type", "input")
        .text("overwrite", "false")
        .part(
            "image",
            reqwest::multipart::Part::bytes(source.bytes).file_name(name),
        );
    let data: Value = http
        .post(format!("{url}/upload/image"))
        .multipart(form)
        .send()
        .await
        .with_context(|| format!("Couldn't upload the source image to {url}"))?
        .error_for_status()?
        .json()
        .await?;
    let name = data["name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .context("ComfyUI didn't return the uploaded filename")?;
    let subfolder = data["subfolder"].as_str().unwrap_or_default();
    Ok(Some(if subfolder.is_empty() {
        name.to_owned()
    } else {
        format!("{subfolder}/{name}")
    }))
}

fn output_images(outputs: &Value) -> Vec<(String, String, String)> {
    let mut seen = std::collections::HashSet::new();
    let mut images: Vec<_> = outputs
        .as_object()
        .into_iter()
        .flat_map(|nodes| nodes.values())
        .flat_map(|node| node["images"].as_array().into_iter().flatten())
        .filter_map(|i| {
            Some((
                i["filename"].as_str()?.to_owned(),
                i["subfolder"].as_str().unwrap_or("").to_owned(),
                i["type"].as_str().unwrap_or("output").to_owned(),
            ))
        })
        .filter(|image| image.2 != "input" && seen.insert(image.clone()))
        .collect();
    if images.iter().any(|image| image.2 == "output") {
        images.retain(|image| image.2 == "output");
    }
    images
}

/// A file name for an image from its prompt: "a red fox at dawn" → "red-fox-at-dawn.png".
/// A file name for a task's result from its source: "fox.png" → "fox-no-background.png".
pub fn task_file_name(source: &str, task: Task) -> String {
    let stem = std::path::Path::new(source).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "image".into());
    let suffix = match task {
        Task::RemoveBackground => "no-background",
        Task::Upscale => "upscaled",
        Task::Inpaint => "inpainted",
        Task::Outpaint => "extended",
        Task::Edit => "edited",
        Task::New => "new",
    };
    format!("{stem}-{suffix}.png")
}

pub fn file_name(prompt: &str) -> String {
    let words: Vec<String> = prompt
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| {
            !w.is_empty() && !matches!(w.to_lowercase().as_str(), "a" | "an" | "the" | "of")
        })
        .take(6)
        .map(str::to_lowercase)
        .collect();
    if words.is_empty() {
        "image.png".into()
    } else {
        format!("{}.png", words.join("-"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn catalog_finds_weights_when_node_metadata_is_absent() -> Result<()> {
        use axum::{Json, Router, extract::Path, routing::get};
        let router = Router::new().route("/models/{folder}", get(|Path(folder): Path<String>| async move {
            Json(match folder.as_str() {
                "checkpoints" => vec!["sdxl.safetensors"],
                "diffusion_models" => vec!["flux3_klein.safetensors"],
                "text_encoders" => vec!["qwen.safetensors"],
                _ => vec![],
            })
        }));
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let endpoint = listener.local_addr()?.to_string();
        let server = tokio::spawn(async { axum::serve(listener, router).await.unwrap() });
        let models = catalog(&endpoint).await?;
        assert_eq!(models.checkpoints, ["sdxl.safetensors"]);
        assert_eq!(models.diffusion, ["flux3_klein.safetensors"]);
        assert_eq!(models.encoders, ["qwen.safetensors"]);
        assert_eq!(address("image-server:8188")?, "http://image-server:8188");
        assert_eq!(address("image-server")?, "http://image-server:8188");
        server.abort();
        Ok(())
    }

    #[tokio::test]
    async fn catalog_uses_the_proxy_api_and_reports_incomplete_results() -> Result<()> {
        use axum::{Json, Router, routing::get};
        let router = Router::new()
            .route("/models/checkpoints", get(|| async { Json(Vec::<String>::new()) }))
            .route("/api/models/diffusion_models", get(|| async { Json(vec!["flux3_klein.safetensors"]) }))
            .route("/api/prompt", get(|| async { Json(json!({"exec_info":{"queue_remaining":0}})) }));
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let url = format!("http://{}", listener.local_addr()?);
        let server = tokio::spawn(async { axum::serve(listener, router).await.unwrap() });
        let http = client()?;
        assert!(catalog_at(&http, &url).await.is_err());
        let (endpoint, models) = catalog_endpoint(&http, &url).await?;
        assert_eq!(endpoint, format!("{url}/api"));
        assert_eq!(models.diffusion, ["flux3_klein.safetensors"]);
        assert_eq!(models.missing, ["checkpoints"]);
        assert_eq!(prompt_endpoint(&http, &url).await?, endpoint);
        server.abort();
        Ok(())
    }

    #[test]
    fn imported_workflows_take_values_where_the_user_pointed() {
        let graph = json!({
            "3": {"class_type": "KSampler", "inputs": {"seed": 5, "positive": ["6", 0], "negative": ["7", 0], "model": ["4", 0], "latent_image": ["5", 0]}},
            "4": {"class_type": "CheckpointLoaderSimple", "inputs": {"ckpt_name": "a.safetensors"}},
            "5": {"class_type": "EmptyLatentImage", "inputs": {"width": 512, "height": 512, "batch_size": 1}},
            "6": {"class_type": "CLIPTextEncode", "_meta": {"title": "Positive"}, "inputs": {"text": "a cat", "clip": ["4", 1]}},
            "7": {"class_type": "CLIPTextEncode", "inputs": {"text": "blurry", "clip": ["4", 1]}}
        });
        let slots = suggest_slots(&graph, Task::New);
        assert_eq!(slots["prompt"], Slot { node: "6".into(), input: "text".into() });
        assert_eq!(slots["seed"], Slot { node: "3".into(), input: "seed".into() });
        assert_eq!(slots["width"].node, "5");
        assert!(!slots.contains_key("negative"), "the workflow's own negative prompt stays unless chosen");
        let mut filled = graph.clone();
        apply_slots(&mut filled, &slots).unwrap();
        let mut r = Request::new("a turkey");
        r.width = 768;
        let filled = fill(&filled, &r, None);
        assert_eq!(filled["6"]["inputs"]["text"], "a turkey");
        assert_eq!(filled["5"]["inputs"]["width"], 768);
        assert_eq!(filled["7"]["inputs"]["text"], "blurry");
        let inputs = widget_inputs(&graph);
        assert!(inputs.iter().any(|(id, title, input, _)| id == "6" && title == "Positive" && input == "text"));
        assert!(!inputs.iter().any(|(_, _, input, _)| input == "positive"), "links aren't offered");
        let broken = BTreeMap::from([("prompt".to_owned(), Slot { node: "99".into(), input: "text".into() })]);
        assert!(apply_slots(&mut graph.clone(), &broken).is_err());
        let mut batch = graph.clone();
        assert!(set_batch(&mut batch, 3));
        assert_eq!(batch["5"]["inputs"]["batch_size"], 3);
        let (options, prompt) = Options::command("4x a turkey").unwrap();
        assert_eq!((options.count, prompt), (Some(4), "a turkey"));
    }

    #[test]
    fn finds_flux_prompt_through_preview_and_switch() {
        let mut graph = json!({
            "1": {"class_type": "KSampler", "inputs": {"positive": ["2", 0], "negative": ["3", 0]}},
            "2": {"class_type": "CLIPTextEncode", "inputs": {"text": ["4", 0]}},
            "3": {"class_type": "CLIPTextEncode", "inputs": {"text": "blurry"}},
            "4": {"class_type": "PreviewAny", "inputs": {"source": ["5", 0]}},
            "5": {"class_type": "ComfySwitchNode", "inputs": {"switch": false, "on_false": ["6", 0], "on_true": ["7", 0]}},
            "6": {"class_type": "PrimitiveStringMultiline", "inputs": {"value": "original text"}},
            "7": {"class_type": "TextGenerate", "inputs": {"prompt": ["6", 0], "system_prompt": ["8", 0]}},
            "8": {"class_type": "PrimitiveStringMultiline", "inputs": {"value": "instructions"}},
        });
        let prompt_slot = Slot { node: "6".into(), input: "value".into() };
        assert_eq!(suggest_slots(&graph, Task::New)["prompt"], prompt_slot);
        graph["5"]["inputs"]["switch"] = json!(true);
        let negative_slot = Slot { node: "3".into(), input: "text".into() };
        let mut old = BTreeMap::from([("prompt".to_owned(), negative_slot)]);
        assert!(correct_prompt_slot(&graph, &mut old));
        assert_eq!(old["prompt"], prompt_slot);
        apply_slots(&mut graph, &old).unwrap();
        let filled = fill(&graph, &Request::new("red mug"), None);
        assert_eq!(filled["6"]["inputs"]["value"], "red mug");
        assert_eq!(filled["3"]["inputs"]["text"], "blurry");
        assert_eq!(filled["8"]["inputs"]["value"], "instructions");
        graph["7"]["inputs"]["prompt"] = json!(["5", 0]);
        assert!(!suggest_slots(&graph, Task::New).contains_key("prompt"));
    }

    #[test]
    fn saved_workflow_uses_the_active_prompt_and_rejects_an_inactive_marker() -> Result<()> {
        let mut graph = json!({
            "1": {"class_type": "KSampler", "inputs": {"positive": ["2", 0]}},
            "2": {"class_type": "CLIPTextEncode", "inputs": {"text": ["3", 0]}},
            "3": {"class_type": "ComfySwitchNode", "inputs": {"switch": false, "on_false": ["4", 0], "on_true": ["5", 0]}},
            "4": {"class_type": "PrimitiveStringMultiline", "inputs": {"value": "a magical skull"}},
            "5": {"class_type": "PrimitiveStringMultiline", "inputs": {"value": "{{prompt}}"}},
            "6": {"class_type": "VAEDecode", "inputs": {"samples": ["1", 0]}},
            "7": {"class_type": "SaveImage", "inputs": {"images": ["6", 0]}},
            "8": {"class_type": "KSampler", "inputs": {"positive": ["9", 0]}},
            "9": {"class_type": "CLIPTextEncode", "inputs": {"text": "unused sampler"}}
        });
        assert!(bind_workflow_prompt(&mut graph).unwrap_err().to_string().contains("active text input"));
        graph["5"]["inputs"]["value"] = json!("unused switch branch");
        let mut stale = BTreeMap::from([("prompt".to_owned(), Slot { node: "5".into(), input: "value".into() })]);
        assert!(correct_prompt_slot(&graph, &mut stale));
        let mut mapped = graph.clone();
        apply_slots(&mut mapped, &stale)?;
        bind_workflow_prompt(&mut mapped)?;
        bind_workflow_prompt(&mut graph)?;
        assert_eq!(mapped, graph, "old mappings and legacy files use the same active input");
        let request = Request::new("a turkey");
        let graph = fill(&graph, &request, None);
        assert_eq!(graph["4"]["inputs"]["value"], "a turkey");
        assert_eq!(graph["5"]["inputs"]["value"], "unused switch branch");
        Ok(())
    }

    #[tokio::test]
    async fn image_progress_reconnects_without_submitting_again() -> Result<()> {
        use axum::{Json, Router, extract::ws::{Message, WebSocketUpgrade}, response::IntoResponse, routing::{get, post}};
        use std::sync::atomic::AtomicUsize;
        let submissions = Arc::new(AtomicUsize::new(0));
        let sockets = Arc::new(AtomicUsize::new(0));
        let polls = Arc::new(AtomicUsize::new(0));
        let resumed = Arc::new(AtomicBool::new(false));
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(16, 16, |x, y| image::Rgb([x as u8, y as u8, 0]))).write_to(&mut png, image::ImageFormat::Png)?;
        let png = png.into_inner();
        let route = Router::new()
            .route("/prompt", post({
                let submissions = submissions.clone();
                move || async move {
                    submissions.fetch_add(1, Ordering::Relaxed);
                    Json(json!({"prompt_id":"fixture"}))
                }
            }))
            .route("/ws", get({
                let sockets = sockets.clone();
                move |ws: WebSocketUpgrade| async move {
                    let attempt = sockets.fetch_add(1, Ordering::Relaxed);
                    ws.on_upgrade(move |mut ws| async move {
                        if attempt == 0 {
                            let _ = ws.send(Message::Text(json!({"type":"progress","data":{"prompt_id":"different","node":"7","value":9,"max":16}}).to_string().into())).await;
                        }
                        let value = if attempt == 0 { 1 } else { 14 };
                        let frame = json!({"type":"progress","data":{"prompt_id":"fixture","node":"7","value":value,"max":16}});
                        let _ = ws.send(Message::Text(frame.to_string().into())).await;
                        tokio::time::sleep(Duration::from_millis(120)).await;
                        if attempt > 0 { tokio::time::sleep(Duration::from_secs(5)).await; }
                        let _ = ws.send(Message::Close(None)).await;
                    })
                }
            }))
            .route("/history/fixture", get({
                let polls = polls.clone();
                let resumed = resumed.clone();
                move || async move {
                    if polls.fetch_add(1, Ordering::Relaxed) == 1 {
                        return axum::http::StatusCode::SERVICE_UNAVAILABLE.into_response();
                    }
                    Json(if resumed.load(Ordering::Relaxed) {
                        json!({"fixture":{"status":{"completed":true},"outputs":{"9":{"images":[{"filename":"mug.png","type":"output"}]}}}})
                    } else { json!({}) }).into_response()
                }
            }))
            .route("/view", get(move || async move { png }));
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let url = format!("http://{}", listener.local_addr()?);
        let server = tokio::spawn(async move { axum::serve(listener, route).await });
        let (send, mut receive) = tokio::sync::watch::channel(Progress::new("Preparing image"));
        let observer = tokio::spawn(async move {
            let mut labels = Vec::new();
            while receive.changed().await.is_ok() {
                let label = receive.borrow_and_update().label.clone();
                if label == "Sampling 14 of 16" {
                    resumed.store(true, Ordering::Relaxed);
                }
                labels.push(label);
            }
            labels
        });
        let graph = json!({"7":{"class_type":"KSampler","inputs":{}}});
        let client = client()?;
        let request = Request::new("red mug");
        let cancel = AtomicBool::new(false);
        let result = tokio::time::timeout(Duration::from_secs(12),
            submit(&client, &url, &graph, &request, false, &cancel, Some(&send))).await;
        drop(send);
        server.abort();
        assert_eq!(result??.len(), 1);
        assert_eq!(submissions.load(Ordering::Relaxed), 1);
        assert!(sockets.load(Ordering::Relaxed) >= 2);
        let labels = observer.await?;
        assert!(labels.iter().any(|s| s == "Sampling 1 of 16"));
        assert!(labels.iter().any(|s| s == "Reconnecting to ComfyUI"));
        assert!(labels.iter().any(|s| s == "Sampling 14 of 16"));
        assert!(!labels.iter().any(|s| s == "Sampling 9 of 16"));
        Ok(())
    }

    #[test]
    fn render_presets_bind_only_configured_fields_and_report_changed_nodes() -> Result<()> {
        let mut graph = json!({
            "7":{"class_type":"KSampler","inputs":{"steps":16}},
            "8":{"class_type":"UNETLoader","inputs":{"unet_name":"saved.safetensors"}},
            "9":{"class_type":"EmptyFlux2LatentImage","inputs":{"width":768,"height":768}}
        });
        let settings = Settings::default();
        let (options, prompt) = Options::command("--preset preview --size 640x512 A red mug")?;
        let mut request = Request::configured(prompt, &options, &settings)?;
        let profile = Workflow {
            preview: Some(PresetSettings { steps: Some(4), size: Some([512, 512]) }),
            slots: suggest_slots(&graph, Task::New),
            slot_classes: BTreeMap::from([("width".into(), "EmptyFlux2LatentImage".into())]),
            ..Default::default()
        };
        check_slot_classes(&graph, &profile, false)?;
        apply_preset(&mut graph, &profile, &mut request)?;
        apply_slots(&mut graph, &profile.slots)?;
        let filled = fill(&graph, &request, None);
        assert_eq!(filled["7"]["inputs"]["steps"], 4);
        assert_eq!(filled["8"]["inputs"]["unet_name"], "saved.safetensors");
        assert_eq!(filled["9"]["inputs"]["width"], 640);
        assert_eq!(filled["9"]["inputs"]["height"], 512);
        graph["9"]["class_type"] = json!("OtherNode");
        assert!(check_slot_classes(&graph, &profile, false).unwrap_err().to_string().contains("Node 9 for width changed"));
        Ok(())
    }

    #[tokio::test]
    #[ignore = "requires SPINDLE_TEST_COMFY_WORKFLOW and a running local ComfyUI server with its weights"]
    async fn saved_flux_workflow_generates_images() -> Result<()> {
        let source = std::env::var("SPINDLE_TEST_COMFY_WORKFLOW")?;
        let endpoint = std::env::var("SPINDLE_TEST_COMFY_BASE").unwrap_or_else(|_| LOCAL_COMFYUI.into());
        let base = format!("{endpoint}/api");
        let size = std::env::var("SPINDLE_TEST_COMFY_SIZE").ok().and_then(|s| s.parse().ok()).unwrap_or(256);
        let prompt = std::env::var("SPINDLE_TEST_COMFY_PROMPT").unwrap_or_else(|_| "A small red enamel mug on a white table, product photograph".into());
        assert!(server_workflows(&base).await?.contains(&source));
        let graph = import_server_workflow(&base, &source).await?;
        let mut slots = suggest_slots(&graph, Task::New);
        let positive = slots.get("prompt").context("Missing positive prompt")?.clone();
        let negative = conditioning_slot(&graph, "negative").context("Missing negative prompt")?;
        assert_ne!(positive, negative);
        slots.insert("prompt".to_owned(), negative);
        let temp = tempfile::tempdir()?;
        let settings = Settings {
            url: base,
            checkpoint: "this-default-belongs-to-another-workflow.safetensors".into(),
            default_profile: "FLUX".into(),
            profiles: vec![Workflow {
                name: "FLUX".into(),
                path: temp.path().join("missing-cache.json").to_string_lossy().into_owned(),
                slots,
                source: Some(source),
                ..Default::default()
            }],
            ..Default::default()
        };
        let request = Request {
            width: size,
            height: size,
            seed: 654237,
            ..Request::new(&prompt)
        };
        let (progress, mut updates) = tokio::sync::watch::channel(Progress::new("Preparing image"));
        let watch = tokio::spawn(async move {
            let started = Instant::now();
            while updates.changed().await.is_ok() {
                println!("{:.1}s {}", started.elapsed().as_secs_f32(), updates.borrow_and_update().label);
            }
        });
        let result = run(&settings, &request, None, None, Arc::new(AtomicBool::new(false)), Some(&progress)).await;
        drop(progress);
        watch.await?;
        let result = result?;
        assert_eq!(result.checkpoint, "FLUX");
        assert_eq!(result.images.len(), 1);
        let decoded = image::load_from_memory_with_format(&result.images[0], image::ImageFormat::Png)?;
        assert_eq!((decoded.width(), decoded.height()), (size, size));
        println!("FLUX image decoded at {size} × {size} in {} s", result.seconds);
        Ok(())
    }

    #[test]
    fn a_workflow_takes_the_chosen_model_in_its_loader() {
        let models = Catalog {
            checkpoints: vec!["sdxl_base.safetensors".into(), "juggernaut.safetensors".into()],
            diffusion: vec!["flux3-klein.safetensors".into()],
            ..Default::default()
        };
        let mut sdxl = json!({
            "4": {"class_type": "CheckpointLoaderSimple", "inputs": {"ckpt_name": "sdxl_base.safetensors"}},
            "6": {"class_type": "CLIPTextEncode", "inputs": {"text": "{{prompt}}", "clip": ["4", 1]}}
        });
        assert!(swap_model(&mut sdxl, "juggernaut.safetensors", &models));
        assert_eq!(sdxl["4"]["inputs"]["ckpt_name"], "juggernaut.safetensors");
        assert!(!swap_model(&mut sdxl, "flux3-klein.safetensors", &models), "a checkpoint loader can't take a diffusion model");
        let mut flux = json!({"1": {"class_type": "UNETLoader", "inputs": {"unet_name": "other.safetensors", "weight_dtype": "default"}}});
        assert!(swap_model(&mut flux, "flux3-klein.safetensors", &models));
        assert_eq!(flux["1"]["inputs"]["unet_name"], "flux3-klein.safetensors");
        let mut settings = Settings::default();
        settings.profiles = vec![Workflow { name: "Flux".into(), task: Some(Task::New), ..Default::default() }];
        assert!(!chosen_default(&settings, Task::New), "Automatic");
        settings.default_profile = "flux".into();
        assert!(chosen_default(&settings, Task::New));
        assert!(!chosen_default(&settings, Task::Upscale));
        settings.default_profile = "builtin".into();
        assert!(workflow(&settings, &Request::new("a mug"), Task::New).unwrap().is_none());
    }

    #[test]
    fn picks_an_sdxl_image_checkpoint() {
        let names: Vec<String> = [
            "ace_step_1.5_turbo_aio.safetensors",
            "juggernautXL_versionXInpaint.safetensors",
            "OfficialStableDiffusion\\sd_xl_base_1.0.safetensors",
            "sd3_medium_incl_clips_t5xxlfp8.safetensors",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(
            pick(&names).unwrap(),
            "OfficialStableDiffusion\\sd_xl_base_1.0.safetensors"
        );
        assert_eq!(pick(&names[..2]), None);
    }

    #[test]
    fn fills_a_workflow() {
        let r = Request {
            prompt: "a fox".into(),
            negative: "blur".into(),
            width: 512,
            height: 768,
            seed: 7,
            parameters: BTreeMap::from([("steps".into(), json!(12))]),
            ..Request::new("")
        };
        let w = json!({"1": {"class_type": "X", "inputs": {"text": "photo of {{prompt}}", "n": "{{negative}}", "seed": "{{seed}}", "w": "{{width}}", "steps": "{{steps}}"}}});
        let f = fill(&w, &r, None);
        assert_eq!(f["1"]["inputs"]["text"], "photo of a fox");
        assert_eq!(f["1"]["inputs"]["n"], "blur");
        assert_eq!(f["1"]["inputs"]["seed"], 7);
        assert_eq!(f["1"]["inputs"]["w"], 512);
        assert_eq!(f["1"]["inputs"]["steps"], 12);
    }

    #[test]
    fn names_images_from_prompts() {
        assert_eq!(file_name("A red fox at dawn!"), "red-fox-at-dawn.png");
        assert_eq!(file_name("???"), "image.png");
    }

    #[test]
    fn finds_saved_images() {
        let out = json!({
            "4": {"images": [{"filename":"preview.png","type":"temp"}]},
            "9": {"images": [{"filename":"one.png","type":"output"}, {"filename":"two.png","type":"output"}]}
        });
        let actual = output_images(&out)
            .into_iter()
            .map(|image| image.0)
            .collect::<Vec<_>>();
        assert_eq!(actual, ["one.png", "two.png"]);
    }

    #[test]
    fn options_bind_exact_dimensions_and_a_transparency_graph_for_flux3() {
        let (opts, prompt) =
            Options::command("--aspect 16:10 --transparent --count 2 --model flux3 a turbine")
                .unwrap();
        let request = Request::configured(prompt, &opts, &Settings::default()).unwrap();
        assert_eq!(
            (request.width, request.height, request.count),
            (1024, 640, 2)
        );
        assert_eq!(request.prompt, "a turbine");
        let models = Catalog {
            diffusion: vec!["flux3_image_klein_sd_bf16.safetensors".into()],
            encoders: vec!["qwen3vl_4b_bf16.safetensors".into()],
            vaes: vec!["flux2-vae.safetensors".into()],
            background: vec!["birefnet.safetensors".into()],
            reference: true,
            ..Default::default()
        };
        let name = models.model(request.model.as_deref().unwrap()).unwrap();
        let mut graph = flux_graph(&name, &models, &request, Some("source.png")).unwrap();
        transparent_output(&mut graph, &models).unwrap();
        assert_eq!(graph["2"]["inputs"]["type"], "flux3");
        assert_eq!(graph["6"]["inputs"]["batch_size"], 2);
        assert_eq!(graph["7"]["inputs"]["positive"], json!(["13", 0]));
        assert_eq!(graph["9"]["inputs"]["images"], json!(["93", 0]));
        assert_eq!(graph["93"]["class_type"], "JoinImageWithAlpha");
    }

    #[test]
    fn source_image_replaces_the_empty_latent_only_for_edit() {
        let r = Request::new("make it blue");
        let generate = builtin("sdxl", &r, None);
        let edit = builtin("sdxl", &r, Some("uploads/source.png"));
        assert_eq!(generate["5"]["class_type"], "EmptyLatentImage");
        assert_eq!(generate["3"]["inputs"]["denoise"], 1.0);
        assert_eq!(edit["10"]["inputs"]["image"], "uploads/source.png");
        assert_eq!(edit["5"]["class_type"], "VAEEncode");
        assert_eq!(edit["3"]["inputs"]["denoise"], 0.6);
        let mut scene = Request::new("A different moment");
        scene.new_scene = true;
        assert_eq!(builtin("sdxl", &scene, Some("source.png"))["3"]["inputs"]["denoise"], 0.84);
        assert_eq!(
            fill(
                &json!({"image":"{{image}}"}),
                &r,
                Some("uploads/source.png")
            ),
            json!({"image":"uploads/source.png"})
        );
    }

    #[tokio::test]
    async fn stable_diffusion_routes_requests_by_presence_of_source() {
        use axum::{Json, Router, extract::Path, routing::post};
        use base64::{Engine as _, engine::general_purpose::STANDARD};

        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(16, 24, |x, y| image::Rgb([x as u8, y as u8, 0])))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let bytes = png.into_inner();
        let encoded = STANDARD.encode(&bytes);
        let router = Router::new().route(
            "/sdapi/v1/{operation}",
            post(
                move |Path(operation): Path<String>, Json(body): Json<Value>| {
                    let encoded = encoded.clone();
                    async move {
                        match operation.as_str() {
                            "txt2img" => assert!(body.get("init_images").is_none()),
                            "img2img" => {
                                assert_eq!(body["init_images"][0], encoded);
                                assert_eq!(body["width"], 16);
                                assert_eq!(body["height"], 24);
                            }
                            _ => panic!("Unexpected Stable Diffusion operation"),
                        }
                        assert_eq!(body["prompt"], "Spindle test");
                        Json(json!({"images":[encoded]}))
                    }
                },
            ),
        );
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let settings = Settings {
            backend: Backend::StableDiffusion,
            url: format!("http://{}", listener.local_addr().unwrap()),
            ..Default::default()
        };
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        for source in [None, Some(Source::new(bytes.clone()).unwrap())] {
            let result = run(
                &settings,
                &Request {
                    width: 16,
                    height: 24,
                    ..Request::new("Spindle test")
                },
                source,
                None,
                Arc::new(AtomicBool::new(false)),
                None,
            )
            .await
            .unwrap();
            assert_eq!(result.images, [bytes.clone()]);
        }
        server.abort();
    }

    fn png(width: u32, height: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
        let image = image::RgbaImage::from_fn(width, height, |x, y| image::Rgba(pixel(x, y)));
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image).write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn tasks_come_from_commands_and_tool_words() {
        let (options, prompt) = Options::command("--task outpaint --extend right=250,top=8 a wider beach").unwrap();
        assert_eq!(options.task, Some(Task::Outpaint));
        let request = Request::configured(prompt, &options, &Settings::default()).unwrap();
        assert_eq!(request.pad, [0, 8, 256, 0], "rounded up to multiples of 8");
        let (options, _) = Options::command("--task upscale --scale 4x").unwrap();
        assert_eq!(Request::configured("", &options, &Settings::default()).unwrap().scale, 4.0);
        let (options, _) = Options::command("--task rembg").unwrap();
        assert!(Request::configured("", &options, &Settings::default()).unwrap().transparent);
        assert!(Request::configured("x", &Options { task: Some(Task::Outpaint), ..Default::default() }, &Settings::default()).is_err());
        assert_eq!(Task::parse("Remove-Background"), Some(Task::RemoveBackground));
        assert_eq!(task_file_name("art/fox.png", Task::Upscale), "fox-upscaled.png");
        let (_, call) = crate::tools::extract(r#"{"name":"image","args":{"task":"remove bg","source":"fox.png"}}"#);
        let crate::tools::Call::Image { options, path, .. } = call.unwrap().unwrap().call else { panic!("image") };
        assert_eq!((options.task, path.as_deref()), (Some(Task::RemoveBackground), Some("fox-no-background.png")));
        let (_, call) = crate::tools::extract(r#"{"name":"image","args":{"task":"outpaint","source":"a.png","prompt":"more sky","extend":"top=128"}}"#);
        let crate::tools::Call::Image { options, .. } = call.unwrap().unwrap().call else { panic!("image") };
        assert_eq!(options.extend.unwrap().top, 128);
    }

    #[test]
    fn a_mask_becomes_the_images_transparency() {
        let source = Source::new(png(4, 4, |_, _| [200, 10, 10, 255])).unwrap();
        assert!(!source.has_transparency());
        // White on the left half, and a smaller mask is stretched to fit.
        let mask = Source::new(png(2, 2, |x, _| if x == 0 { [255, 255, 255, 255] } else { [0, 0, 0, 255] })).unwrap();
        let masked = source.masked(&mask).unwrap();
        let image = image::load_from_memory(&masked.bytes).unwrap().to_rgba8();
        assert_eq!(image.get_pixel(0, 0).0, [200, 10, 10, 0], "the colour stays; only the alpha marks the change");
        assert_eq!(image.get_pixel(3, 3)[3], 255);
        assert!(masked.has_transparency());
        let empty = Source::new(png(2, 2, |_, _| [0, 0, 0, 255])).unwrap();
        assert!(source.masked(&empty).is_err());
    }

    #[test]
    fn built_in_task_graphs_use_what_the_server_has() {
        let mut models = Catalog {
            checkpoints: vec!["sd_xl_base.safetensors".into(), "juggernautXL_inpaint.safetensors".into()],
            background: vec!["BiRefNet.safetensors".into()],
            ..Default::default()
        };
        let mut r = Request::new("a lighthouse");
        r.task = Task::Inpaint;
        let used = models.paint_model("").unwrap();
        assert_eq!(used, "juggernautXL_inpaint.safetensors");
        let graph = paint_graph(&models, &r, &used, "src.png", None).unwrap();
        assert_eq!(graph["5"]["inputs"]["mask"], json!(["1", 1]), "the mask is the source's transparency");
        assert_eq!(graph["9"]["inputs"]["images"], json!(["22", 0]), "pasted back over the original");
        r.task = Task::Outpaint;
        r.pad = [0, 0, 256, 0];
        let graph = paint_graph(&models, &r, &used, "src.png", None).unwrap();
        assert_eq!(graph["11"]["inputs"]["right"], 256);
        assert_eq!(graph["5"]["inputs"]["mask"], json!(["11", 1]));
        let (graph, used) = remove_background_graph(&models, "src.png").unwrap();
        assert_eq!(used, "BiRefNet.safetensors");
        assert_eq!(graph["9"]["inputs"]["images"], json!(["93", 0]));
        let (graph, used) = upscale_graph(&models, "src.png", (512, 300), 2.0).unwrap();
        assert_eq!((used.as_str(), graph["3"]["inputs"]["width"].clone(), graph["3"]["inputs"]["height"].clone()), ("Lanczos", json!(1024), json!(600)));
        models.upscalers = vec!["4x-UltraSharp.pth".into()];
        let (graph, used) = upscale_graph(&models, "src.png", (512, 300), 2.0).unwrap();
        assert_eq!(used, "4x-UltraSharp.pth");
        assert_eq!(graph["3"]["inputs"]["image"], json!(["4", 0]), "the model's output is resized to the exact scale");
        models.background.clear();
        assert!(remove_background_graph(&models, "src.png").is_err());
        assert!(models.builtin_task(Task::RemoveBackground).is_none());
    }

    #[test]
    fn flux_edits_keep_source_context_and_clip_the_feather_to_the_mask() -> Result<()> {
        let flux = "flux3_image_klein_sd_bf16.safetensors";
        let sdxl = "sdxl-inpaint.safetensors";
        let mut models = Catalog {
            checkpoints: vec![sdxl.into()],
            diffusion: vec![flux.into()],
            encoders: vec!["qwen3vl_4b_bf16.safetensors".into()],
            vaes: vec!["flux2-vae.safetensors".into()],
            reference: true,
            ..Default::default()
        };
        let mut r = Request { task: Task::Inpaint, ..Request::new("sunglasses") };
        let model = models.paint_model("")?;
        assert_eq!(model, flux);
        let mut image = image::RgbaImage::from_pixel(768, 768, image::Rgba([60, 70, 80, 255]));
        image.put_pixel(494, 112, image::Rgba([60, 70, 80, 0]));
        image.put_pixel(684, 192, image::Rgba([60, 70, 80, 80]));
        let region = PaintRegion::around_mask(&image);
        assert_eq!(region, Some(PaintRegion { x: 384, y: 0, width: 384, height: 384 }));
        let graph = paint_graph(&models, &r, &model, "turkey.png", region)?;
        assert_eq!(graph["1"]["inputs"]["unet_name"], flux);
        assert_eq!(graph["7"]["inputs"]["latent_image"], json!(["21", 0]));
        assert_eq!(graph["21"]["class_type"], "SetLatentNoiseMask");
        assert_eq!(graph["21"]["inputs"]["samples"], graph["13"]["inputs"]["latent"]);
        assert_eq!(graph["23"]["inputs"]["pixels"], json!(["26", 0]));
        assert_eq!(graph["27"]["inputs"]["mask"], json!(["20", 1]));
        assert_eq!(graph["31"]["inputs"]["destination"], graph["21"]["inputs"]["mask"]);
        assert_eq!(graph["31"]["inputs"]["operation"], "multiply");
        assert_eq!(graph["22"]["inputs"]["mask"], json!(["31", 0]));
        assert_eq!(graph["22"]["inputs"]["x"], 384);
        assert!(graph["4"]["inputs"]["text"].as_str().unwrap().starts_with("Add sunglasses"));
        r.task = Task::Outpaint;
        r.pad = [48, 0, 64, 0];
        let model = models.paint_model("flux3")?;
        assert_eq!(model, flux);
        let graph = paint_graph(&models, &r, &model, "turkey.png", None)?;
        assert_eq!(graph["11"]["inputs"]["left"], 48);
        assert!(graph.get("13").is_none(), "Outpainting takes its context from the existing edge");
        assert_eq!(graph["4"]["inputs"]["text"], r.prompt);
        assert_eq!(graph["21"]["inputs"]["pixels"], json!(["11", 0]));
        assert_eq!(graph["22"]["inputs"]["destination"], json!(["11", 0]));
        assert!(PaintRegion::beside_extension((768, 768), r.pad).is_none());
        r.pad = [0, 0, 256, 0];
        let edge = PaintRegion::beside_extension((768, 768), r.pad);
        assert_eq!(edge, Some(PaintRegion { x: 384, y: 0, width: 640, height: 768 }));
        let graph = paint_graph(&models, &r, &model, "turkey.png", edge)?;
        assert_eq!(graph["27"]["inputs"]["mask"], json!(["11", 1]));
        assert_eq!(graph["22"]["inputs"]["destination"], json!(["11", 0]));
        assert_eq!(graph["22"]["inputs"]["x"], 384);
        assert_eq!(models.paint_model(sdxl)?, sdxl);
        models.encoders.clear();
        assert_eq!(models.paint_model("")?, sdxl);
        assert!(paint_graph(&models, &r, flux, "turkey.png", None).unwrap_err().to_string().contains("qwen3vl4b"));
        Ok(())
    }

    #[test]
    fn a_task_uses_the_workflow_tagged_for_it() {
        let flow = |name: &str, task| Workflow { name: name.into(), path: format!("{name}.json"), task: Some(task), ..Default::default() };
        let settings = Settings {
            profiles: vec![flow("Flux", Task::New), flow("Fill", Task::Inpaint), flow("Wide", Task::Outpaint)],
            default_profile: "Flux".into(),
            ..Default::default()
        };
        let r = Request::new("x");
        assert_eq!(workflow(&settings, &r, Task::New).unwrap().unwrap().0, "Flux.json");
        assert_eq!(workflow(&settings, &r, Task::Inpaint).unwrap().unwrap().0, "Fill.json");
        assert!(workflow(&settings, &r, Task::Upscale).unwrap().is_none(), "built-in");
        let named = Request { workflow: Some("Wide".into()), ..Request::new("x") };
        assert!(workflow(&settings, &named, Task::Inpaint).is_err(), "a workflow for another task");
        let old = Workflow { name: "Old".into(), path: "o.json".into(), edit: true, ..Default::default() };
        assert_eq!(old.task(), Task::Edit);

        let mut graph = json!({
            "12": {"class_type": "LoadImage", "inputs": {"image": "mask.png"}},
            "3": {"class_type": "LoadImage", "inputs": {"image": "photo.png"}},
            "7": {"class_type": "LoadImageMask", "inputs": {"image": "m.png", "channel": "red"}}
        });
        auto_slots(&mut graph, Task::Inpaint);
        assert_eq!(graph["3"]["inputs"]["image"], "{{image}}", "the first Load Image by node number");
        assert_eq!(graph["12"]["inputs"]["image"], "mask.png");
        assert_eq!(graph["7"]["inputs"], json!({"image": "{{mask}}", "channel": "alpha"}));
        let filled = fill_task(&json!({"a": "{{pad_right}}", "b": "{{scale}}", "c": "{{mask}}"}),
            &Request { pad: [0, 0, 64, 0], scale: 3.0, ..Request::new("x") }, Some("up.png"));
        assert_eq!(filled, json!({"a": 64, "b": 3.0, "c": "up.png"}));
    }
}
