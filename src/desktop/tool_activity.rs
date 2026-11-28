use super::*;
use crate::state::{State, Turn};

const ROW_HEIGHT: f32 = 34.;
const PAGE_BYTES: usize = 16 * 1024;

pub(super) fn is_step(turn: &Turn) -> bool {
    turn.tool.is_some() || turn.call.is_some()
}

pub(super) fn at(state: &State, index: usize) -> Option<&Turn> {
    state
        .history
        .get(index)
        .filter(|message| message.role != "user")?;
    state.thread.turns.get(&index).filter(|turn| is_step(turn))
}

pub(super) fn title(turn: &Turn) -> &str {
    turn.tool.as_ref().map_or("Tool call", |note| &note.summary)
}

pub(super) fn status(turn: &Turn) -> &str {
    turn.tool.as_ref().map_or("", |note| &note.status)
}

pub(super) fn failed(status: &str) -> bool {
    let status = status.to_ascii_lowercase();
    let markers = [
        "failed", "failure", "not ", "couldn't", "can't ", "denied", "blocked", "stopped", "error",
    ];
    markers.iter().any(|marker| status.starts_with(marker)) || status.ends_with("failed")
}

pub(super) fn is_result(text: &str) -> bool {
    !text.starts_with(crate::engine::NUDGE)
}

/// A stored response belongs to the preceding call. Spindle's continuation notes have their own row.
fn result<'a>(state: &'a State, index: usize, pending: Option<&'a str>) -> Option<&'a str> {
    let next = index + 1;
    let result = if next == state.history.len() {
        pending
    } else if state.thread.tool_results.contains(&next) {
        state
            .history
            .get(next)
            .map(|message| message.content.as_str())
    } else {
        None
    };
    result.filter(|text| is_result(text))
}

fn icon(turn: &Turn) -> Icon {
    let call = turn.call.as_deref().unwrap_or_default();
    let name = call
        .strip_prefix(r#"{"name":""#)
        .and_then(|tail| tail.split_once('"'))
        .map(|(name, _)| name);
    match name {
        Some(
            "host_shell" | "python" | "run_tool" | "remote_job" | "test" | "build_binary"
            | "build_apk" | "test_binary",
        ) => Icon::Terminal,
        Some("list" | "read" | "file_history" | "read_skill") => Icon::Folder,
        Some("search" | "web_search" | "search_notes") => Icon::Search,
        Some("patch" | "create" | "apply") => Icon::Diff,
        Some("browser" | "web_open" | "browser_tab" | "preview_html" | "desktop_control") => {
            Icon::Reader
        }
        Some("setup" | "install" | "load_tool") => Icon::Shield,
        _ => Icon::Tool,
    }
}

/// A compact transcript row with the request and response on the same disclosure.
pub(super) fn step(
    ui: &mut egui::Ui,
    state: &State,
    index: usize,
    turn: &Turn,
    pending: Option<&str>,
) -> Option<notes::NoteAction> {
    ui.push_id(
        (
            "tool-step",
            state.chat_id,
            index,
            turn.request_at,
            title(turn),
        ),
        |ui| {
            step_details(ui, turn, result(state, index, pending))
                .then_some(notes::NoteAction::ShowSandbox)
        },
    )
    .inner
}

pub(super) fn step_failed(state: &State, index: usize, turn: &Turn, pending: Option<&str>) -> bool {
    failed(status(turn)) || result(state, index, pending).is_some_and(response_failed)
}

fn step_details(ui: &mut egui::Ui, turn: &Turn, result: Option<&str>) -> bool {
    let title = title(turn);
    let status = status(turn);
    let error = failed(status) || result.is_some_and(response_failed);
    let status = if status.is_empty() && error {
        "Failed"
    } else {
        status
    };
    let label = if status.is_empty() {
        title.to_owned()
    } else {
        format!("{title} · {status}")
    };
    let mut sandbox = false;
    row(ui, icon(turn), &label, error, |ui| {
        if let Some(request) = turn.call.as_deref() {
            let pretty = (request.len() <= PAGE_BYTES)
                .then(|| {
                    serde_json::from_str::<serde_json::Value>(request)
                        .ok()
                        .and_then(|value| serde_json::to_string_pretty(&value).ok())
                })
                .flatten();
            payload(ui, "Request", pretty.as_deref().unwrap_or(request), request);
        }
        if let Some(text) = result {
            payload(ui, "Response", text, text);
        }
        if turn.call.is_none() && result.is_none() {
            ui.weak("Only the action status is available in this conversation.");
        }
        if title.starts_with("Set up the sandbox") || title.starts_with("Install Python packages") {
            sandbox = ui.link("Sandbox settings").clicked();
        }
    });
    sandbox
}

pub(super) fn standalone_result(ui: &mut egui::Ui, text: &str) {
    let heading = text.lines().next().unwrap_or_default();
    let (prefix, section) = if is_result(text) {
        ("Result", "Response")
    } else {
        ("Spindle", "Note")
    };
    let heading = heading
        .split_once(" · ")
        .map_or(heading, |(_, detail)| detail);
    let heading = if heading.is_empty() {
        prefix.to_owned()
    } else {
        format!("{prefix} · {heading}")
    };
    let label: String = heading.chars().take(180).collect();
    row(
        ui,
        if is_result(text) {
            Icon::Tool
        } else {
            Icon::Chat
        },
        &label,
        response_failed(text),
        |ui| {
            payload(ui, section, text, text);
        },
    );
}

fn response_failed(text: &str) -> bool {
    let mut lines = text.lines();
    lines.next().is_some_and(failed)
        || lines
            .next()
            .is_some_and(|line| line.starts_with("Error:") || line.starts_with("The user denied"))
}

fn row(ui: &mut egui::Ui, icon: Icon, label: &str, error: bool, show: impl FnOnce(&mut egui::Ui)) {
    let id = ui.make_persistent_id("activity-details");
    let mut open = ui.data(|data| data.get_temp::<bool>(id).unwrap_or_default());
    if !open && TranscriptRows::skip(ui, ROW_HEIGHT) {
        return;
    }
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), ROW_HEIGHT),
        egui::Sense::hover(),
    );
    let response = ui.interact(rect, id, egui::Sense::click());
    if response.clicked() {
        open = !open;
        ui.data_mut(|data| data.insert_temp(id, open));
    }
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 6, hover());
    }
    let color = if error {
        Color::from_rgb(196, 117, 65)
    } else {
        muted()
    };
    let mut header = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(egui::vec2(9., 0.)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    symbol(&mut header, icon, color);
    disclosure(&mut header, open, color);
    header.add(
        egui::Label::new(
            Text::new(label)
                .size(13.)
                .color(if error { color } else { ink() }),
        )
        .truncate()
        .selectable(false),
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    response
        .on_hover_text(label)
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    ui.painter()
        .hline(rect.x_range(), rect.bottom(), egui::Stroke::new(1., line()));
    if open {
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(10, 5))
            .show(ui, show);
    }
}

fn payload(ui: &mut egui::Ui, label: &str, display: &str, raw: &str) {
    egui::Frame::new()
        .fill(panel())
        .corner_radius(6)
        .inner_margin(8)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let id = ui.make_persistent_id(label);
            ui.horizontal(|ui| {
                ui.weak(label);
                if small(ui, Icon::Copy, &format!("Copy {}", label.to_lowercase())) {
                    ui.ctx().copy_text(raw.to_owned());
                }
            });
            let last_page = display.len().saturating_sub(1) / PAGE_BYTES;
            let page = ui
                .data(|data| data.get_temp::<usize>(id).unwrap_or(0))
                .min(last_page);
            let offset = display.floor_char_boundary(page * PAGE_BYTES);
            let end = display.floor_char_boundary(((page + 1) * PAGE_BYTES).min(display.len()));
            egui::ScrollArea::vertical()
                .id_salt((id, offset))
                .max_height(200.)
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(Text::new(&display[offset..end]).monospace().size(12.))
                            .wrap()
                            .selectable(true),
                    );
                });
            if last_page > 0 {
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(page > 0, egui::Button::new("Previous").small())
                        .clicked()
                    {
                        ui.data_mut(|data| data.insert_temp(id, page.saturating_sub(1)));
                    }
                    ui.weak(format!("{} of {}", page + 1, last_page + 1));
                    if ui
                        .add_enabled(page < last_page, egui::Button::new("Next").small())
                        .clicked()
                    {
                        ui.data_mut(|data| data.insert_temp(id, page + 1));
                    }
                });
            }
        });
}
