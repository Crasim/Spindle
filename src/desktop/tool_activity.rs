use super::tool_syntax::Syntax;
use super::*;
use crate::state::{State, Turn};
use serde_json::Value;

const ROW_HEIGHT: f32 = 34.;
const PAGE_BYTES: usize = 16 * 1024;
const MAX_FORMATTED_REQUEST: usize = 256 * 1024;

struct RequestView {
    tool: String,
    blocks: Vec<RequestBlock>,
}

struct RequestBlock {
    heading: &'static str,
    text: String,
    syntax: Syntax,
}

#[derive(Default)]
struct RequestFormatter;

impl egui::cache::ComputerMut<&str, Option<Arc<RequestView>>> for RequestFormatter {
    fn compute(&mut self, raw: &str) -> Option<Arc<RequestView>> {
        RequestView::parse(raw).map(Arc::new)
    }
}

impl RequestView {
    fn parse(raw: &str) -> Option<Self> {
        let mut json = serde_json::from_str::<Value>(raw).ok()?;
        let envelope = json.as_object_mut()?;
        let name_key = if envelope.get("name").and_then(Value::as_str).is_some() {
            "name"
        } else {
            "tool"
        };
        let Value::String(tool) = envelope.remove(name_key)? else {
            return None;
        };
        if tool.trim().is_empty() {
            return None;
        }
        let mut args = envelope
            .remove("args")
            .unwrap_or_else(|| Value::Object(Default::default()));
        let mut blocks = Vec::new();
        if let Some(fields) = args.as_object_mut() {
            let shell = match fields.get("shell").and_then(Value::as_str) {
                Some("powershell" | "power_shell") => Syntax::PowerShell,
                Some("cmd") => Syntax::Cmd,
                _ => Syntax::Shell,
            };
            let source = match fields
                .get("path")
                .and_then(Value::as_str)
                .and_then(|path| path.rsplit_once('.'))
                .map(|(_, extension)| extension.to_ascii_lowercase())
                .as_deref()
            {
                Some("json") => Syntax::Json,
                Some("ps1") => Syntax::PowerShell,
                Some("sh" | "bash") => Syntax::Shell,
                Some("bat" | "cmd") => Syntax::Cmd,
                Some("py") => Syntax::Python,
                Some("js" | "mjs" | "cjs") => Syntax::JavaScript,
                _ => Syntax::Plain,
            };
            for (field, heading, syntax) in [
                ("command", "Command", shell),
                ("script", "Script", Syntax::JavaScript),
                (
                    "code",
                    "Code",
                    if tool == "python" {
                        Syntax::Python
                    } else {
                        source
                    },
                ),
                ("content", "File contents", source),
                ("find", "Find", source),
                ("replace", "Replace", source),
            ] {
                if fields.get(field).and_then(Value::as_str).is_some()
                    && let Some(Value::String(text)) = fields.remove(field)
                {
                    blocks.push(RequestBlock {
                        heading,
                        text,
                        syntax,
                    });
                }
            }
        }
        if !args.as_object().is_some_and(|fields| fields.is_empty()) {
            blocks.push(RequestBlock {
                heading: "Arguments",
                text: serde_json::to_string_pretty(&args).ok()?,
                syntax: Syntax::Json,
            });
        }
        if !envelope.is_empty() {
            blocks.push(RequestBlock {
                heading: "Metadata",
                text: serde_json::to_string_pretty(envelope).ok()?,
                syntax: Syntax::Json,
            });
        }
        Some(Self { tool, blocks })
    }
}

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
            request_payload(ui, request);
        }
        if let Some(text) = result {
            response_payload(ui, "Response", text);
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
            response_payload(ui, section, text);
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

pub(super) fn row(ui: &mut egui::Ui, icon: Icon, label: &str, error: bool, show: impl FnOnce(&mut egui::Ui)) {
    row_with(ui, label, error, |ui, color| symbol(ui, icon, color), show);
}

pub(super) fn row_with(ui: &mut egui::Ui, label: &str, error: bool, mark: impl FnOnce(&mut egui::Ui, Color), show: impl FnOnce(&mut egui::Ui)) {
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
    mark(&mut header, color);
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
        .hline(rect.x_range(), rect.bottom(), egui::Stroke::new(1.0_f32, line()));
    if open {
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(10, 5))
            .show(ui, show);
    }
}

pub(super) fn request_payload(ui: &mut egui::Ui, raw: &str) {
    let parsed = (raw.len() <= MAX_FORMATTED_REQUEST)
        .then(|| {
            ui.memory_mut(|memory| {
                memory
                    .caches
                    .cache::<egui::cache::FrameCache<Option<Arc<RequestView>>, RequestFormatter>>()
                    .get(raw)
            })
        })
        .flatten();
    payload(ui, "Request", raw, |ui| {
        if let Some(request) = parsed {
            ui.horizontal_wrapped(|ui| {
                ui.weak("Tool");
                ui.label(
                    Text::new(&request.tool)
                        .monospace()
                        .strong()
                        .color(accent()),
                );
            });
            for block in &request.blocks {
                ui.push_id(block.heading, |ui| {
                    let heading = match block.syntax.label() {
                        Some(language)
                            if block.syntax != Syntax::Json || block.heading == "File contents" =>
                        {
                            format!("{} · {language}", block.heading)
                        }
                        _ => block.heading.to_owned(),
                    };
                    ui.weak(heading);
                    text_pages(ui, &block.text, block.syntax);
                });
            }
        } else {
            text_pages(ui, raw, json_syntax(raw));
        }
    });
}

fn response_payload(ui: &mut egui::Ui, label: &str, text: &str) {
    let body = if text.starts_with("Tool result") {
        text.split_once('\n').map_or(text, |(_, body)| body)
    } else {
        text
    };
    payload(ui, label, text, |ui| {
        text_pages(ui, text, json_syntax(body))
    });
}

fn json_syntax(text: &str) -> Syntax {
    match text.trim() {
        text if text.starts_with('{') && text.ends_with('}')
            || text.starts_with('[') && text.ends_with(']') =>
        {
            Syntax::Json
        }
        _ => Syntax::Plain,
    }
}

fn payload(ui: &mut egui::Ui, label: &str, raw: &str, show: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(panel())
        .corner_radius(6)
        .inner_margin(8)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.weak(label);
                if small(ui, Icon::Copy, &format!("Copy {}", label.to_lowercase())) {
                    ui.ctx().copy_text(raw.to_owned());
                }
            });
            ui.push_id(label, show);
        });
}

fn text_pages(ui: &mut egui::Ui, display: &str, syntax: Syntax) {
    let id = ui.make_persistent_id("payload-page");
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
            let layout = syntax.layout(&display[offset..end], ui.visuals().dark_mode);
            ui.add(egui::Label::new(layout).wrap().selectable(true));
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
}

#[test]
fn request_view_decodes_command_lines_and_preserves_other_fields() {
    let request = RequestView::parse(r#"{"v":1,"tool":"host_shell","args":{"shell":"powershell","command":"Get-Content -LiteralPath 'sample.txt'\nWrite-Output 'Ready'","enabled":true}}"#).unwrap();
    assert_eq!(request.tool, "host_shell");
    let [command, arguments, metadata] = request.blocks.as_slice() else {
        panic!("unexpected request blocks");
    };
    assert_eq!(command.heading, "Command");
    assert_eq!(command.syntax, Syntax::PowerShell);
    assert_eq!(command.text.lines().count(), 2);
    assert_eq!(
        serde_json::from_str::<Value>(&arguments.text).unwrap(),
        serde_json::json!({"shell":"powershell","enabled":true})
    );
    assert_eq!(
        serde_json::from_str::<Value>(&metadata.text).unwrap(),
        serde_json::json!({"v":1})
    );
    assert!(RequestView::parse("{\"name\":").is_none());
}
