//! Settings › Model providers › Image

use super::*;
use crate::comfy::{ASPECT_RATIOS, Backend, Catalog, PresetSettings, Slot, Task, Workflow};
use std::collections::BTreeMap;
use anyhow::{Result, ensure};
use std::sync::mpsc;

#[derive(Default)]
pub(super) struct ImagesForm {
    initialized: bool,
    url: String,
    workflow: String,
    edit_workflow: String,
    backend: Backend,
    stable_diffusion: String,
    checkpoint: String,
    aspect_ratio: String,
    transparent: bool,
    count: u32,
    profiles: Vec<WorkflowForm>,
    default_profile: String,
    catalog: Option<Catalog>,
    checking: Option<mpsc::Receiver<Result<Catalog>>>,
    status: String,
    /// Importing a workflow saved in ComfyUI: its list, then the chosen one.
    server_list: Option<mpsc::Receiver<Result<Vec<String>>>>,
    server_workflows: Vec<String>,
    fetching: Option<mpsc::Receiver<Result<(String, serde_json::Value)>>>,
    import: Option<Import>,
    save_now: bool,
    /// The workflow being fetched again from ComfyUI, by its place in the list.
    reloading: Option<usize>,
}

/// A workflow fetched from ComfyUI, waiting for the user to say where values go.
struct Import {
    source: String,
    name: String,
    task: Task,
    graph: serde_json::Value,
    slots: BTreeMap<String, Slot>,
}

fn background<T: Send + 'static>(
    work: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
) -> mpsc::Receiver<anyhow::Result<T>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(work());
    });
    rx
}

fn block_on<T>(future: impl std::future::Future<Output = anyhow::Result<T>>) -> anyhow::Result<T> {
    tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(future)
}

/// Choose, for each value Spindle fills in, the node input it goes to.
fn slot_editor(ui: &mut egui::Ui, salt: impl std::hash::Hash + Copy, graph: &serde_json::Value, task: Task, slots: &mut BTreeMap<String, Slot>, classes: &mut BTreeMap<String, String>) {
    let inputs = crate::comfy::widget_inputs(graph);
    let describe = |slot: &Slot| {
        inputs.iter().find(|(id, _, input, _)| *id == slot.node && *input == slot.input)
            .map_or_else(|| format!("#{} {}", slot.node, slot.input), |(id, title, input, _)| format!("#{id} {title} › {input}"))
    };
    egui::Grid::new(("slot-editor", salt)).num_columns(2).spacing([10., 6.]).show(ui, |ui| {
        for (name, label) in crate::comfy::slot_names(task) {
            ui.label(label);
            let text = matches!(name, "prompt" | "negative" | "image" | "mask");
            let current = slots.get(name).map_or_else(|| "Not used".to_owned(), describe);
            crate::widgets::InlineChoice::from_id_salt(("slot", salt, name)).selected_text(current).width(340.).show_ui(ui, |ui| {
                if ui.selectable_label(!slots.contains_key(name), "Not used").clicked() {
                    slots.remove(name);
                    classes.remove(name);
                }
                for (id, title, input, value) in &inputs {
                    if value.is_string() != text || (!text && !value.is_number()) {
                        continue;
                    }
                    let mut preview = value.as_str().map_or_else(|| value.to_string(), str::to_owned);
                    if preview.chars().count() > 40 {
                        preview = preview.chars().take(40).collect::<String>() + "…";
                    }
                    let chosen = slots.get(name).is_some_and(|s| s.node == *id && s.input == *input);
                    if ui.selectable_label(chosen, format!("#{id} {title} › {input}"))
                        .on_hover_text(format!("Now: {preview}"))
                        .clicked()
                    {
                        slots.insert(name.to_owned(), Slot { node: id.clone(), input: input.clone() });
                        if let Some(class) = graph[id]["class_type"].as_str() {
                            classes.insert(name.to_owned(), class.to_owned());
                        }
                    }
                }
            });
            ui.end_row();
        }
    });
}

fn preset_editor(ui: &mut egui::Ui, label: &str, preset: &mut Option<PresetSettings>) {
    let mut enabled = preset.is_some();
    if ui.checkbox(&mut enabled, label).changed() {
        *preset = enabled.then(PresetSettings::default);
    }
    let Some(preset) = preset else { return };
    ui.horizontal_wrapped(|ui| {
        let mut custom_steps = preset.steps.is_some();
        if ui.checkbox(&mut custom_steps, "Set sampling steps").changed() {
            preset.steps = custom_steps.then_some(4);
        }
        if let Some(steps) = &mut preset.steps {
            ui.add(egui::DragValue::new(steps).range(1..=200));
        }
    });
    let mut size = preset.size.is_some();
    if ui.checkbox(&mut size, "Set canvas size").changed() {
        preset.size = size.then_some([512, 512]);
    }
    if let Some([width, height]) = &mut preset.size {
        ui.horizontal_wrapped(|ui| {
            ui.add(egui::DragValue::new(width).range(256..=2048).speed(8).prefix("Width "));
            ui.add(egui::DragValue::new(height).range(256..=2048).speed(8).prefix("Height "));
        });
    }
}

fn sampler_picker(ui: &mut egui::Ui, salt: usize, graph: &serde_json::Value, profile: &mut Workflow) {
    let label = profile.sampler_steps.as_ref().map_or_else(|| "Automatic".into(), |slot| format!("#{} {}", slot.node, slot.input));
    ui.label("Sampling steps input");
    crate::widgets::InlineChoice::from_id_salt(("steps-input", salt)).selected_text(label).width(300.).show_ui(ui, |ui| {
        if ui.selectable_label(profile.sampler_steps.is_none(), "Automatic").clicked() {
            profile.sampler_steps = None;
            profile.slot_classes.remove("steps");
        }
        for (node, title, input, _) in crate::comfy::widget_inputs(graph).into_iter().filter(|(_, _, input, value)| {
            input == "steps" && (value.as_u64().is_some() || value == "{{steps}}")
        }) {
            let chosen = profile.sampler_steps.as_ref().is_some_and(|slot| slot.node == node && slot.input == input);
            if ui.selectable_label(chosen, format!("#{node} {title}")).clicked() {
                if let Some(class) = graph[&node]["class_type"].as_str() {
                    profile.slot_classes.insert("steps".into(), class.into());
                }
                profile.sampler_steps = Some(Slot { node, input });
            }
        }
    });
}

#[derive(Default)]
struct WorkflowForm {
    value: Workflow,
    options: String,
    /// The workflow's graph, read when its fields are shown.
    graph: Option<serde_json::Value>,
}

impl From<&Workflow> for WorkflowForm {
    fn from(value: &Workflow) -> Self {
        Self {
            value: value.clone(),
            options: serde_json::to_string_pretty(&value.parameters).unwrap_or_default(),
            graph: None,
        }
    }
}

impl ImagesForm {
    pub fn show(&mut self, ui: &mut egui::Ui, prefs: &crate::state::Preferences) -> Option<String> {
        if !self.initialized {
            self.initialized = true;
            self.url.clone_from(&prefs.comfyui);
            self.workflow.clone_from(&prefs.comfy_workflow);
            self.edit_workflow.clone_from(&prefs.comfy_edit_workflow);
            self.backend = prefs.image_backend;
            self.stable_diffusion.clone_from(&prefs.sd_webui);
            self.checkpoint.clone_from(&prefs.comfy_checkpoint);
            self.aspect_ratio.clone_from(&prefs.image_aspect_ratio);
            self.transparent = prefs.image_transparent;
            self.count = prefs.image_count.max(1);
            self.profiles = prefs
                .comfy_profiles
                .iter()
                .map(WorkflowForm::from)
                .collect();
            self.default_profile.clone_from(&prefs.comfy_profile);
            if self.backend == Backend::ComfyUi {
                self.scan();
            }
        }
        if let Some(rx) = &self.checking {
            match rx.try_recv() {
                Ok(Ok(catalog)) => {
                    self.status = format!(
                        "Connected · {} checkpoints · {} diffusion models{}",
                        catalog.checkpoints.len(),
                        catalog.diffusion.len(),
                        if catalog.alpha() {
                            " · Alpha available"
                        } else {
                            ""
                        }
                    );
                    if !catalog.missing.is_empty() {
                        self.status.push_str(&format!(" · Could not read {}", catalog.missing.join(" or ")));
                    } else if catalog.model_count() == 0 {
                        self.status.push_str(" · This server reports no installed image models");
                    }
                    self.catalog = Some(catalog);
                    self.checking = None;
                }
                Ok(Err(e)) => {
                    self.status = format!("{e:#}");
                    self.checking = None;
                }
                Err(mpsc::TryRecvError::Empty) => ui
                    .ctx()
                    .request_repaint_after(std::time::Duration::from_millis(100)),
                Err(mpsc::TryRecvError::Disconnected) => self.checking = None,
            }
        }
        egui::Frame::new().fill(panel()).inner_margin(16).corner_radius(10).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(Text::new("Image generation").strong().size(18.));
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut self.backend, Backend::ComfyUi, "ComfyUI");
                ui.selectable_value(&mut self.backend, Backend::StableDiffusion, "Stable Diffusion WebUI");
            });
            if self.backend == Backend::ComfyUi {
                ui.label("ComfyUI address");
                ui.weak("Leave blank for this device, or enter the LAN or VPN address of the ComfyUI host.");
                if ui.add(egui::TextEdit::singleline(&mut self.url).hint_text("http://localhost:8188")).changed() {
                    self.catalog = None;
                    self.checking = None;
                    self.status.clear();
                }
                if ui.add_enabled(self.checking.is_none(), egui::Button::new("Refresh models")).clicked() {
                    self.scan();
                }
                if self.checking.is_some() { ui.spinner(); }
                self.model_picker(ui);
            } else {
                ui.label("Stable Diffusion WebUI address");
                ui.add(egui::TextEdit::singleline(&mut self.stable_diffusion).hint_text("http://localhost:7860"));
            }
            ui.horizontal_wrapped(|ui| {
                ui.label("Default aspect ratio");
                let label = if self.aspect_ratio.is_empty() { "1:1" } else { &self.aspect_ratio };
                crate::widgets::InlineChoice::from_id_salt("image-aspect-ratio").selected_text(label).width(126.).show_ui(ui, |ui| {
                    for ratio in ASPECT_RATIOS {
                        ui.selectable_value(&mut self.aspect_ratio, ratio.to_owned(), ratio);
                    }
                });
                ui.label("Images per prompt");
                crate::widgets::InlineChoice::from_id_salt("image-count").selected_text(self.count.max(1).to_string()).width(60.).show_ui(ui, |ui| {
                    for n in 1..=4 {
                        ui.selectable_value(&mut self.count, n, n.to_string());
                    }
                });
                if self.backend == Backend::ComfyUi {
                    ui.checkbox(&mut self.transparent, "Transparent PNG by default");
                }
            });
            if self.backend == Backend::ComfyUi {
                self.workflows(ui);
            }
            if std::mem::take(&mut self.save_now) {
                match self.preferences(prefs) {
                    Ok(updated) => return Some(format!("/preferences {}", serde_json::json!(updated))),
                    Err(error) => self.status = error.to_string(),
                }
            }
            ui.weak("Use /image followed by a description. To select a render preset, put --preset preview or --preset final before the description.");
            if !self.status.is_empty() {
                ui.weak(&self.status);
            }
            if ui.button("Save image settings").clicked() {
                match self.preferences(prefs) {
                    Ok(updated) => return Some(format!("/preferences {}", serde_json::json!(updated))),
                    Err(error) => self.status = error.to_string(),
                }
            }
            None
        }).inner
    }

    fn scan(&mut self) {
        let (tx, rx) = mpsc::channel();
        let address = self.url.clone();
        self.checking = Some(rx);
        self.status = "Connecting…".into();
        // The workflows saved in ComfyUI, for the Workflows list.
        let url = if self.url.trim().is_empty() { crate::comfy::LOCAL_COMFYUI.to_owned() } else { self.url.clone() };
        self.server_list = Some(background(move || block_on(crate::comfy::server_workflows(&url))));
        std::thread::spawn(move || {
            let result = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(anyhow::Error::from)
                .and_then(|rt| rt.block_on(crate::comfy::catalog(&address)));
            let _ = tx.send(result);
        });
    }

    fn model_picker(&mut self, ui: &mut egui::Ui) {
        ui.label("Default model for built-in workflows");
        let label = if self.checkpoint.is_empty() {
            "Automatic"
        } else {
            &self.checkpoint
        };
        crate::widgets::InlineChoice::from_id_salt("comfy-checkpoint")
            .selected_text(label)
            .width(330.)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.checkpoint, String::new(), "Automatic");
                if let Some(models) = &self.catalog {
                    if !models.checkpoints.is_empty() {
                        ui.weak("Checkpoints");
                    }
                    for model in &models.checkpoints {
                        ui.selectable_value(&mut self.checkpoint, model.clone(), model);
                    }
                    if !models.diffusion.is_empty() {
                        ui.weak("Diffusion models");
                    }
                    for model in &models.diffusion {
                        ui.selectable_value(&mut self.checkpoint, model.clone(), model)
                            .on_hover_text(if Catalog::builtin_diffusion(model) {
                                "Built-in workflow available"
                            } else {
                                "Select a workflow that supports this model"
                            });
                    }
                }
            });
    }

    fn workflows(&mut self, ui: &mut egui::Ui) {
        ui.add_space(8.);
        ui.label(Text::new("Workflows").strong());
        let label = match self.default_profile.as_str() {
            "" => "Automatic",
            "builtin" => "Built-in",
            name => name,
        };
        ui.weak("Workflows saved in ComfyUI are listed here too. Choose one to set it up: you'll point Spindle at its prompt and other fields.");
        let mut import = None;
        let stem = |path: &str| std::path::Path::new(path).file_stem().map_or_else(|| path.to_owned(), |s| s.to_string_lossy().into_owned());
        crate::widgets::InlineChoice::from_id_salt("default-comfy-workflow")
            .selected_text(label)
            .width(ui.available_width().min(560.))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.default_profile, String::new(), "Automatic");
                ui.selectable_value(&mut self.default_profile, "builtin".to_owned(), "Built-in");
                for form in &self.profiles {
                    let name = form.value.name.trim();
                    if !name.is_empty() {
                        ui.selectable_value(&mut self.default_profile, name.to_owned(), name);
                    }
                }
                // Workflows saved in ComfyUI that Spindle hasn't set up yet: choosing one asks
                // where its prompt and other values go, then uses it.
                let new: Vec<&String> = self.server_workflows.iter()
                    .filter(|path| !self.profiles.iter().any(|p| p.value.name.trim().eq_ignore_ascii_case(&stem(path))))
                    .collect();
                if !new.is_empty() {
                    ui.separator();
                    ui.weak("Saved in ComfyUI");
                    for path in new {
                        if ui.selectable_label(false, stem(path)).on_hover_text(format!("{path} · set up for Spindle")).clicked() {
                            import = Some(path.clone());
                        }
                    }
                } else if self.server_list.is_some() {
                    ui.weak("Looking for workflows saved in ComfyUI…");
                }
            });
        if let Some(path) = import {
            let url = if self.url.trim().is_empty() { crate::comfy::LOCAL_COMFYUI.to_owned() } else { self.url.clone() };
            self.import = None;
            self.fetching = Some(background(move || {
                let graph = block_on(crate::comfy::import_server_workflow(&url, &path))?;
                Ok((path, graph))
            }));
        }
        if self.fetching.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak("Reading the workflow from ComfyUI…");
            });
        }
        self.import_panel(ui);
        if self.import.is_none() {
            self.selected_workflow(ui);
        }
        let mut remove = None;
        for (index, form) in self.profiles.iter_mut().enumerate() {
            let heading = if form.value.name.is_empty() {
                "New workflow"
            } else {
                &form.value.name
            };
            egui::CollapsingHeader::new(heading)
                .id_salt(("image-workflow", index))
                .default_open(form.value.name.is_empty())
                .show(ui, |ui| {
                    ui.label("Name");
                    ui.text_edit_singleline(&mut form.value.name);
                    ui.label("Workflow JSON (saved or API format)");
                    ui.text_edit_singleline(&mut form.value.path);
                    #[cfg(windows)]
                    if ui.small_button("Choose JSON file…").clicked() {
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("ComfyUI workflow", &["json"])
                            .pick_file()
                        {
                            form.value.path = path.to_string_lossy().into_owned();
                        }
                    }
                    let mut task = form.value.task();
                    ui.label("Task");
                    egui::ComboBox::from_id_salt(("image-workflow-task", index))
                        .selected_text(task.label())
                        .show_ui(ui, |ui| {
                            for choice in crate::comfy::Task::ALL {
                                ui.selectable_value(&mut task, choice, choice.label());
                            }
                        });
                    if task != form.value.task() {
                        form.value.task = Some(task);
                        form.value.edit = task == crate::comfy::Task::Edit;
                    }
                    if !form.value.slots.is_empty() || form.graph.is_some() {
                        let graph = form.graph.get_or_insert_with(|| {
                            std::fs::read(&form.value.path).ok()
                                .and_then(|b| serde_json::from_slice(&b).ok())
                                .filter(|g: &serde_json::Value| !crate::comfy_api::is_ui(g))
                                .unwrap_or(serde_json::Value::Null)
                        });
                        if graph.is_object() {
                            ui.label("Fields");
                            let task = form.value.task();
                            slot_editor(ui, ("profile", index), graph, task, &mut form.value.slots, &mut form.value.slot_classes);
                        }
                    }
                    ui.label("Custom option defaults (JSON)");
                    ui.add(
                        egui::TextEdit::multiline(&mut form.options)
                            .hint_text("{\"steps\": 16}")
                            .desired_rows(3),
                    );
                    preset_editor(ui, "Preview preset", &mut form.value.preview);
                    preset_editor(ui, "Final preset overrides", &mut form.value.final_preset);
                    if let Some(graph) = &form.graph
                        && graph.is_object()
                        && (form.value.preview.is_some() || form.value.final_preset.is_some())
                    {
                        sampler_picker(ui, index, graph, &mut form.value);
                    }
                    if ui.small_button("Remove workflow").clicked() {
                        remove = Some(index);
                    }
                });
        }
        if let Some(index) = remove {
            if self.profiles[index].value.name == self.default_profile {
                self.default_profile.clear();
            }
            self.profiles.remove(index);
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button("Add workflow from a file").clicked() {
                self.profiles.push(WorkflowForm::default());
            }
        });
        egui::CollapsingHeader::new(Text::new("Placeholders for workflows added from a file").color(muted()))
            .id_salt("workflow-placeholders")
            .show(ui, |ui| {
    ui.weak("Use a workflow saved from ComfyUI as it is, or one exported in API format. Type {{prompt}} where the description goes. Spindle puts the source image in the first Load Image (or wherever you write {{image}}), and the mask in its transparency. Other slots: {{model}}, {{width}}, {{height}}, {{seed}}, {{count}}, {{transparent}}, {{pad_left}}/{{pad_top}}/{{pad_right}}/{{pad_bottom}} for outpaint, {{scale}} for upscale, or a named option such as {{steps}}.");
            });
        if !self.workflow.is_empty() || !self.edit_workflow.is_empty() {
            egui::CollapsingHeader::new("Existing workflow paths").show(ui, |ui| {
                ui.label("Generation");
                ui.text_edit_singleline(&mut self.workflow);
                ui.label("Editing");
                ui.text_edit_singleline(&mut self.edit_workflow);
            });
        }
    }

    /// The chosen workflow: where Spindle puts each value, with a way to change it.
    fn selected_workflow(&mut self, ui: &mut egui::Ui) {
        let Some(index) = self.profiles.iter().position(|p| !self.default_profile.is_empty() && p.value.name.trim() == self.default_profile) else {
            return;
        };
        let form = &mut self.profiles[index];
        let graph = form.graph.get_or_insert_with(|| {
            std::fs::read(&form.value.path).ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or(serde_json::Value::Null)
        });
        let editing_id = egui::Id::new(("workflow-fields-open", index));
        let mut reload = None;
        let mut editing = ui.data(|d| d.get_temp::<bool>(editing_id)).unwrap_or(false);
        let was_editing = editing;
        egui::Frame::new().fill(raised()).corner_radius(8).inner_margin(12).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(Text::new(&form.value.name).strong());
                ui.weak(form.value.task().label());
            });
            let api = graph.is_object() && !crate::comfy_api::is_ui(graph);
            if !form.value.slots.is_empty() && api {
                let inputs = crate::comfy::widget_inputs(graph);
                egui::Grid::new(("workflow-fields", index)).num_columns(2).spacing([12., 4.]).show(ui, |ui| {
                    for (name, label) in crate::comfy::slot_names(form.value.task()) {
                        ui.weak(label);
                        match form.value.slots.get(name) {
                            Some(slot) => {
                                let found = inputs.iter().find(|(id, _, input, _)| *id == slot.node && *input == slot.input);
                                let text = found.map_or_else(
                                    || format!("#{} {} (missing)", slot.node, slot.input),
                                    |(id, title, input, _)| format!("#{id} {title} › {input}"),
                                );
                                let response = ui.label(text);
                                if let Some((_, _, _, value)) = found {
                                    let mut now = value.as_str().map_or_else(|| value.to_string(), str::to_owned);
                                    if now.chars().count() > 120 {
                                        now = now.chars().take(120).collect::<String>() + "…";
                                    }
                                    response.on_hover_text(format!("Saved value, replaced when Spindle runs it: {now}"));
                                }
                            }
                            None => {
                                ui.weak("Keeps the workflow's own value");
                            }
                        }
                        ui.end_row();
                    }
                });
                ui.weak("Uses the workflow's saved model unless a request selects another. Images per prompt sets its batch size.");
            } else if api {
                let text = graph.to_string();
                let used: Vec<&str> = ["prompt", "negative", "image", "mask", "seed", "width", "height", "count", "model"]
                    .into_iter()
                    .filter(|p| text.contains(&format!("{{{{{p}}}}}")))
                    .collect();
                ui.weak(if used.is_empty() {
                    "No fields are set up yet. Choose Edit fields to point Spindle at its prompt and other values.".to_owned()
                } else {
                    format!("Uses placeholders typed into the workflow: {}", used.join(", "))
                });
            } else if graph.is_object() {
                ui.weak("Saved from the ComfyUI editor. Spindle fills the text where {{prompt}} is typed and the first Load Image. To point at fields instead, choose it from the list under Saved in ComfyUI.");
            } else {
                ui.weak(format!("Couldn't read {}", form.value.path));
            }
            ui.horizontal_wrapped(|ui| {
                if api && ui.button(if editing { "Done" } else { "Edit fields" }).clicked() {
                    editing = !editing;
                }
                // Workflows set up from ComfyUI's list can be fetched again after changes there.
                let source = form.value.source.clone().or_else(|| {
                    let file = format!("{}.json", form.value.name);
                    self.server_workflows.iter().find(|p| p.eq_ignore_ascii_case(&file)).cloned()
                });
                if let Some(source) = source
                    && ui.add_enabled(self.fetching.is_none(), egui::Button::new("Reload from ComfyUI"))
                        .on_hover_text("Fetch this workflow again, keeping where its values go")
                        .clicked()
                {
                    reload = Some(source);
                }
            });
            if editing && api {
                ui.add_space(6.);
                if !was_editing && form.value.task().prompt()
                    && crate::comfy::correct_prompt_slot(graph, &mut form.value.slots)
                {
                    form.value.slot_classes.remove("prompt");
                }
                let task = form.value.task();
                slot_editor(ui, ("selected", index), graph, task, &mut form.value.slots, &mut form.value.slot_classes);
                ui.weak("Save image settings to keep changes.");
            }
        });
        ui.data_mut(|d| d.insert_temp(editing_id, editing));
        if let Some(path) = reload {
            let url = if self.url.trim().is_empty() { crate::comfy::LOCAL_COMFYUI.to_owned() } else { self.url.clone() };
            self.reloading = Some(index);
            self.fetching = Some(background(move || {
                let graph = block_on(crate::comfy::import_server_workflow(&url, &path))?;
                Ok((path, graph))
            }));
        }
    }

    fn import_panel(&mut self, ui: &mut egui::Ui) {
        if let Some(rx) = &self.server_list {
            match rx.try_recv() {
                Ok(Ok(list)) => {
                    self.server_workflows = list;
                    self.server_list = None;
                }
                Ok(Err(_)) => {
                    // An older ComfyUI without the user data API: only files added by hand.
                    self.server_list = None;
                }
                Err(mpsc::TryRecvError::Empty) => ui.ctx().request_repaint_after(std::time::Duration::from_millis(100)),
                Err(mpsc::TryRecvError::Disconnected) => self.server_list = None,
            }
        }
        if let Some(rx) = &self.fetching {
            match rx.try_recv() {
                Ok(Ok((path, graph))) => {
                    let name = std::path::Path::new(&path).file_stem().map_or_else(|| path.clone(), |s| s.to_string_lossy().into_owned());
                    let task = if graph.to_string().contains("\"LoadImage\"") { Task::Edit } else { Task::New };
                    self.fetching = None;
                    if let Some(index) = self.reloading.take()
                        && let Some(form) = self.profiles.get_mut(index)
                    {
                        // Same workflow, fresh from ComfyUI: keep where its values go.
                        match serde_json::to_vec_pretty(&graph).map_err(anyhow::Error::from)
                            .and_then(|bytes| Ok(std::fs::write(&form.value.path, bytes)?))
                        {
                            Ok(()) => {
                                form.graph = None;
                                form.value.source = Some(path);
                                self.status = format!("Reloaded {} from ComfyUI", form.value.name);
                                self.save_now = true;
                            }
                            Err(e) => self.status = format!("Couldn't save the workflow: {e:#}"),
                        }
                        return;
                    }
                    let slots = crate::comfy::suggest_slots(&graph, task);
                    self.import = Some(Import { source: path, name: name.chars().take(48).collect(), task, graph, slots });
                }
                Ok(Err(e)) => {
                    self.status = format!("{e:#}");
                    self.fetching = None;
                }
                Err(mpsc::TryRecvError::Empty) => ui.ctx().request_repaint_after(std::time::Duration::from_millis(100)),
                Err(mpsc::TryRecvError::Disconnected) => self.fetching = None,
            }
        }
        let Some(import) = &mut self.import else { return };
        let mut done = None;
        egui::Frame::new().fill(raised()).corner_radius(8).inner_margin(12).show(ui, |ui| {
            ui.label(Text::new("Set up workflow").strong());
            ui.horizontal(|ui| {
                ui.label("Name");
                ui.add(egui::TextEdit::singleline(&mut import.name).char_limit(48).desired_width(240.));
            });
            ui.horizontal(|ui| {
                ui.label("Task");
                let before = import.task;
                crate::widgets::InlineChoice::from_id_salt("import-task").selected_text(import.task.label()).show_ui(ui, |ui| {
                    for task in Task::ALL {
                        ui.selectable_value(&mut import.task, task, task.label());
                    }
                });
                if import.task != before {
                    import.slots = crate::comfy::suggest_slots(&import.graph, import.task);
                }
            });
            ui.weak("Check where Spindle sends the prompt and other values. Unassigned fields keep their saved values.");
            slot_editor(ui, "import", &import.graph, import.task, &mut import.slots, &mut BTreeMap::new());
            ui.horizontal(|ui| {
                if ui.button("Use this workflow").clicked() {
                    done = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    done = Some(false);
                }
            });
        });
        match done {
            Some(true) => {
                let import = self.import.take().unwrap();
                let saved = crate::comfy::imported_path(&import.name).and_then(|path| {
                    std::fs::write(&path, serde_json::to_vec_pretty(&import.graph)?)?;
                    Ok(path)
                });
                match saved {
                    Ok(path) => {
                        let name = import.name.trim().to_owned();
                        self.profiles.retain(|p| !p.value.name.eq_ignore_ascii_case(&name));
                        self.profiles.push(WorkflowForm::from(&Workflow {
                            name: name.clone(),
                            path: path.to_string_lossy().into_owned(),
                            task: Some(import.task),
                            edit: import.task == Task::Edit,
                                slot_classes: import.slots.iter().filter_map(|(name, slot)| {
                                    let class = import.graph[&slot.node]["class_type"].as_str()?;
                                    Some((name.clone(), class.to_owned()))
                                }).collect(),
                                slots: import.slots,
                            source: Some(import.source),
                            ..Default::default()
                        }));
                        self.default_profile.clone_from(&name);
                        self.status = format!("Set up {name}");
                        self.save_now = true;
                    }
                    Err(e) => {
                        self.status = format!("Couldn't save the workflow: {e:#}");
                        self.import = Some(import);
                    }
                }
            }
            Some(false) => self.import = None,
            None => {}
        }
    }

    fn preferences(&self, prefs: &crate::state::Preferences) -> Result<crate::state::Preferences> {
        let mut updated = prefs.clone();
        updated.image_backend = self.backend;
        updated.image_aspect_ratio.clone_from(&self.aspect_ratio);
        updated.image_transparent = self.backend == Backend::ComfyUi && self.transparent;
        updated.image_count = if self.count > 1 { self.count.min(4) } else { 0 };
        let address = |s: &str| {
            if s.trim().is_empty() {
                Ok(String::new())
            } else {
                crate::local_servers::address(&super::side_tabs::to_url(s))
            }
        };
        if self.backend == Backend::StableDiffusion {
            updated.sd_webui = address(&self.stable_diffusion)?;
            return Ok(updated);
        }
        updated.comfyui = if self.url.trim().is_empty() { String::new() } else { crate::comfy::address(&self.url)? };
        updated.comfy_checkpoint.clone_from(&self.checkpoint);
        updated.comfy_workflow = self.workflow.trim().to_owned();
        updated.comfy_edit_workflow = self.edit_workflow.trim().to_owned();
        let mut profiles = Vec::new();
        for form in &self.profiles {
            let mut profile = form.value.clone();
            profile.name = profile.name.trim().to_owned();
            profile.path = profile.path.trim().to_owned();
            profile.parameters = if form.options.trim().is_empty() {
                Default::default()
            } else {
                serde_json::from_str(&form.options)?
            };
            profile.validate()?;
            ensure!(
                !profiles
                    .iter()
                    .any(|p: &Workflow| p.name.eq_ignore_ascii_case(&profile.name)),
                "Give each workflow a different name"
            );
            profiles.push(profile);
        }
        updated.comfy_profile = if self.default_profile == "builtin"
            || profiles.iter().any(|p| p.name == self.default_profile)
        {
            self.default_profile.clone()
        } else {
            String::new()
        };
        updated.comfy_profiles = profiles;
        Ok(updated)
    }
}
