use crate::compaction::{PromptEntry, PromptSnapshot, SourceSizePolicy, source_size_label};
use eframe::egui;

const ENTRIES_PER_PAGE: usize = 20;
const TEXT_PAGE: usize = 4096;

pub(super) fn source_size_command(chat: u64, project: bool, policy: Option<SourceSizePolicy>) -> String {
    format!("/source-size {}", serde_json::json!([chat, project, policy]))
}

pub(super) fn source_size_picker(
    ui: &mut egui::Ui, chat: u64, project: bool, has_project: bool,
    policy: Option<SourceSizePolicy>, window: Option<u64>,
) -> Option<String> {
    use SourceSizePolicy::{ActiveModel, Automatic, KeepWithin};
    let default = if has_project && !project { "Project default" } else { "Automatic" };
    let label = match policy {
        None => default.into(),
        Some(Automatic) => "Automatic".into(),
        Some(ActiveModel) => "Use active model".into(),
        Some(KeepWithin(window)) => format!("Keep about {} per file", source_size_label(window)),
    };
    let mut selected = policy;
    ui.horizontal_wrapped(|ui| {
        ui.label(if project { "Project" } else { "Conversation" });
        crate::widgets::InlineChoice::from_id_salt(("source-size", chat, project))
            .selected_text(label).width(ui.available_width().clamp(160., 280.))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut selected, None, default);
                if has_project && !project {
                    ui.selectable_value(&mut selected, Some(Automatic), "Automatic");
                }
                ui.selectable_value(&mut selected, Some(ActiveModel), "Use active model");
                if let Some(window) = window {
                    ui.selectable_value(&mut selected, Some(KeepWithin(window)),
                        format!("Keep about {} per file", source_size_label(window)));
                }
            });
    });
    (selected != policy).then(|| source_size_command(chat, project, selected))
}

fn file_header(entry: &PromptEntry) -> Option<&str> {
    let mut lines = entry.text.lines();
    let first = lines.next()?;
    if first.starts_with(crate::compaction::ATTACHED_FILE) { return Some(first); }
    if !first.starts_with("Tool result ") || !first.contains(" · Read ") { return None; }
    let range = lines.next()?;
    let body = lines.next()?;
    (range.contains(" · lines ") && range.contains(" · hash ")
        && !body.starts_with("Use the file context included") && body != "Excerpt released.").then_some(range)
}

fn excerpt(text: &str, page: usize) -> &str {
    let start = text.floor_char_boundary(page.saturating_mul(TEXT_PAGE).min(text.len()));
    let end = text.floor_char_boundary(page.saturating_add(1).saturating_mul(TEXT_PAGE).min(text.len()));
    &text[start..end]
}

fn pager(ui: &mut egui::Ui, id: egui::Id, pages: usize) -> usize {
    if pages <= 1 { return 0; }
    let mut page = ui.data(|d| d.get_temp::<usize>(id)).unwrap_or(0).min(pages - 1);
    ui.horizontal(|ui| {
        if ui.add_enabled(page > 0, egui::Button::new("‹")).on_hover_text("Previous page").clicked() { page -= 1; }
        ui.label(format!("{} / {pages}", page + 1));
        if ui.add_enabled(page + 1 < pages, egui::Button::new("›")).on_hover_text("Next page").clicked() { page += 1; }
    });
    ui.data_mut(|d| d.insert_temp(id, page));
    page
}

pub(super) fn show(ui: &mut egui::Ui, snapshot: Option<&PromptSnapshot>) {
    ui.heading("Model context");
    let Some(request) = snapshot else {
        ui.label("Send a message in this chat to inspect the next model request.");
        return;
    };
    ui.label(format!("{} · Step {}", request.model, request.step));
    let capacity = request.window.map(|n| format!(" · {n} token window")).unwrap_or_default();
    let (entries, tokens) = if let Some(pending) = &request.scanning {
        let Some((entries, tokens)) = pending.get() else {
            ui.weak("Checking text on this device…");
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
            return;
        };
        (entries, *tokens)
    } else { (&request.entries, request.tokens) };
    ui.weak(format!("{} messages · ≈{} text tokens{capacity}", entries.len(), tokens));
    if let Some(outcome) = &request.enhancement {
        ui.label(format!("Enhancements · {outcome}"));
    }
    if request.files.budget > 0 {
        let files = &request.files;
        ui.weak(format!("Working files ≈{} / {} tokens", files.used, files.budget))
            .on_hover_text("Attachments and file reads share up to 25% of the model window.");
    }
    if let Some(guidance) = request.guidance {
        ui.weak(format!("Suggested source size ≈{} per file", source_size_label(guidance.window)));
    }
    if let Some(warning) = &request.files.warning {
        ui.colored_label(egui::Color32::from_rgb(204, 144, 48), warning);
    }
    let reduced=&request.files.shortened;
    if !reduced.is_empty() {
        let saved=reduced.iter().map(|r|r.saved).sum::<u64>();
        egui::CollapsingHeader::new(format!("{} shorter tool results · ≈{saved} tokens omitted",reduced.len())).show(ui,|ui|{
            ui.weak("Estimate for this request. Open an entry to read the original.");
            egui::ScrollArea::vertical().id_salt("original-tool-results").max_height(270.).show(ui,|ui|{
                for item in reduced.iter().rev() {
                    let why=if item.repeated {"duplicate"} else {"excerpt"};
                    let key=ui.make_persistent_id(("original",request.task,request.step,item.row));
                    egui::CollapsingHeader::new(format!("Row {} · {} · {why} · ≈{} tokens",item.row+1,item.kind,item.saved))
                        .id_salt(key).show(ui,|ui|{
                            let body=&item.original.content;
                            let part=pager(ui,key.with("page"),body.len().div_ceil(TEXT_PAGE));
                            ui.add(egui::Label::new(excerpt(body,part)).wrap().selectable(true));
                        });
                }
            });
        });
    }
    ui.weak("Latest request, before provider formatting. Open a message to inspect its text.");
    let filter = ui.make_persistent_id("context-file-filter");
    let mut files = ui.data(|d| d.get_temp::<bool>(filter)).unwrap_or(false);
    if ui.checkbox(&mut files, "File excerpts only").changed() {
        ui.data_mut(|d| d.insert_temp(filter, files));
    }
    let entries: Vec<_> = entries.iter().enumerate().rev()
        .filter(|(_, entry)| !files || file_header(entry).is_some()).collect();
    if entries.is_empty() {
        ui.label("No file excerpts in this request.");
        return;
    }
    let scope = ui.make_persistent_id(("prompt", request.task, request.step));
    let page = pager(ui, scope.with(files), entries.len().div_ceil(ENTRIES_PER_PAGE));
    egui::ScrollArea::vertical().id_salt(scope.with("scroll")).show(ui, |ui| {
        for &(i, entry) in entries.iter().skip(page * ENTRIES_PER_PAGE).take(ENTRIES_PER_PAGE) {
            let title = file_header(entry).or_else(|| entry.text.lines().next()).unwrap_or("");
            let end = title.floor_char_boundary(title.len().min(120));
            let title = &title[..end];
            let images = if entry.images > 0 { format!(" · {} image(s)", entry.images) } else { String::new() };
            let label = format!("{} · {}{images} · {title}", i + 1, entry.role);
            egui::CollapsingHeader::new(label).id_salt(scope.with(i)).show(ui, |ui| {
                let part = pager(ui, scope.with(("body", i)), entry.text.len().div_ceil(TEXT_PAGE));
                ui.add(egui::Label::new(excerpt(&entry.text, part)).wrap().selectable(true));
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn context_pages_preserve_unicode_and_show_only_recorded_file_results() {
        let body = "猫".repeat(TEXT_PAGE);
        let rebuilt: String = (0..body.len().div_ceil(TEXT_PAGE)).map(|n| excerpt(&body, n)).collect();
        assert_eq!(rebuilt, body);
        let message = crate::ollama::Message::new("user", "Tool result r · Read game.js\ngame.js · lines 2-4 of 9 · hash abc\n2  score()")
            .with_images(vec!["private-image-bytes".into()]);
        let snapshot = PromptSnapshot::capture(2, 1, "fixture", Some(8192), &[message.clone()]);
        assert_eq!(snapshot.entries[0].text, message.content);
        assert_eq!(snapshot.entries[0].images, 1);
        assert_eq!(file_header(&snapshot.entries[0]), Some("game.js · lines 2-4 of 9 · hash abc"));
    }
}
