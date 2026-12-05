use super::{
    android_apk_request, comfy_offered, contains_image_request, needs_web_address,
    wants_browser_link, wants_builtin_browser,
};
use crate::{
    comfy::{Backend, Settings},
    state::{self, State, Task},
};

pub(super) fn append(system: &mut String, state: &State, task: &Task, request: &str, first: &str) {
    if task.skill.is_some() {
        return;
    }
    let name = relevant_skill(state, request)
        .or_else(|| android_apk_request(first).then_some(state::APK_SKILL_NAME));
    if let Some(name) = name
        && let Some(definition) = state::builtin_skill(name)
        && !task.context.contains(definition)
    {
        system.push_str("\n\nTask guide (use offered tools and actual paths):\n");
        system.push_str(&format!("Spindle skill: {name}\n"));
        system.push_str(definition);
    }
}

fn relevant_skill(state: &State, request: &str) -> Option<&'static str> {
    let lower = request.to_lowercase();
    let words: Vec<_> = lower.split(|c: char| !c.is_alphanumeric()).collect();
    let mentions = |phrases: &[&str]| phrases.iter().any(|phrase| lower.contains(phrase));
    let has_word = |candidates: &[&str]| candidates.iter().any(|word| words.contains(word));

    if android_apk_request(request) {
        return Some(state::APK_SKILL_NAME);
    }
    if !state.preferences.block_web
        && (wants_browser_link(request) || wants_builtin_browser(request))
    {
        return Some(state::BROWSER_SKILL_NAME);
    }
    if comfy_offered(state)
        && has_word(&["comfyui", "comfy"])
        && has_word(&["graph", "nodes", "workflow"])
    {
        return Some("comfyui-workflows");
    }
    if state.preferences.image_backend == Backend::ComfyUi || Settings::configured(&state.preferences) {
        let source_file = mentions(&[".png", ".jpeg", ".jpg", ".webp"]);
        let image = contains_image_request(request) || source_file;
        if has_word(&[
            "inpaint",
            "inpainting",
            "outpaint",
            "outpainting",
            "upscale",
            "upscaling",
        ]) || mentions(&[
            "remove the background",
            "remove background",
            "extend the canvas",
        ]) || image && has_word(&["edit", "retouch"])
            || source_file && has_word(&["add", "remove", "replace", "change"])
        {
            return Some("image-editing");
        }
        if image
            && has_word(&[
                "generate",
                "create",
                "make",
                "draw",
                "illustrate",
                "sketch",
                "render",
                "paint",
                "design",
                "produce",
            ])
        {
            return Some("image-generation");
        }
    }
    if crate::project_history::asks_for_history(request) {
        return Some("project-recall");
    }
    if has_word(&["html"]) || mentions(&["interactive preview"]) {
        return Some("html-preview");
    }
    if !state.preferences.block_web && needs_web_address(request) {
        return Some("web-research");
    }
    if has_word(&["obsidian"])
        || has_word(&["note", "notes"])
            && has_word(&[
                "search", "draft", "create", "write", "edit", "update", "tag", "attached",
            ])
    {
        return Some("notes-workflow");
    }
    if has_word(&[
        "file", "files", "code", "source", "diff", "patch", "sandbox",
    ]) {
        return Some("workspace-files");
    }
    None
}
