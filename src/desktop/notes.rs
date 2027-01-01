//! Memory, the living plan and git in the desktop: the notes shown under replies, the Plan
//! side panel, the Memory settings tab and the project page's Git section.

use super::*;
use std::collections::BTreeMap;
use crate::plan::{Step, Update};

#[derive(Default)]
pub(super) struct PlanPane {
    pub(super) session: Option<super::session_summary::Session>,
    /// Steps to highlight, from the plan note the user clicked.
    pub(super) highlight: Vec<usize>,
    revision: String,
    replace_goal: bool,
    revising: bool,
    pub(super) submitted: bool,
    editing: Option<(usize, String)>,
    adding: String,
    clearing: bool,
}

impl PlanPane {
    pub(super) fn show(&mut self, ui: &mut egui::Ui, view: &View, ime: &mut android_ime::ComposerIme) -> Option<side_tabs::Pick> {
        let thread = &view.state.thread;
        let goal = &view.state.goal;
        let plan = egui::CollapsingHeader::new("Plan").default_open(true)
            .show(ui, |ui| self.show_plan(ui, thread, goal, ime)).body_returned.flatten();
        ui.separator();
        self.session.get_or_insert_with(|| session_summary::Session::capture(view)).show(ui, thread).or(plan)
    }

    fn show_plan(&mut self, ui: &mut egui::Ui, thread: &crate::state::ThreadInfo, goal: &str, ime: &mut android_ime::ComposerIme) -> Option<side_tabs::Pick> {
        let steps = &thread.steps;
        if !goal.is_empty() {
            ui.add(egui::Label::new(Text::new(goal).strong()).truncate()).on_hover_text(goal);
        }
        if let Some(change) = thread.plan_changes.last() {
            ui.add(egui::Label::new(Text::new(change).color(muted())).truncate()).on_hover_text(change);
        }
        if self.revising {
            ui.label(Text::new("Revise plan").strong());
            ime.multiline(ui, "plan-revision", &mut self.revision, |edit| {
                edit.desired_rows(3).desired_width(f32::INFINITY).hint_text("What should change?")
            });
            ui.checkbox(&mut self.replace_goal, "Replace the current objective");
            let mut apply = false;
            ui.horizontal(|ui| {
                apply = ui.add_enabled(!self.revision.trim().is_empty() && self.revision.len() <= 1500, egui::Button::new("Apply change")).clicked();
                if ui.button("Back").clicked() { self.revising = false; }
            });
            if apply { self.submitted = true; }
            return apply.then(|| side_tabs::Pick::RevisePlan { change: self.revision.trim().into(), replace_goal: self.replace_goal });
        }
        if ui.small_button("Revise plan…").on_hover_text("Change the plan while work is running").clicked() {
            self.revising = true;
        }
        let mut next = None;
        let done = steps.iter().filter(|s| s.done).count();
        if steps.is_empty() {
            ui.label(
                Text::new(
                    "No plan yet. Ask for one with /plan, let the model start one for \
                     multi-step work, or add steps here. The plan stays with this \
                     conversation when you change models.",
                )
                .color(muted())
                .size(13.),
            );
        } else {
            ui.add(
                egui::ProgressBar::new(done as f32 / steps.len() as f32)
                    .desired_height(6.)
                    .fill(accent()),
            );
            ui.weak(format!("{done} of {} done", steps.len()));
        }
        ui.add_space(6.);
        for (i, step) in steps.iter().enumerate() {
            let lit = self.highlight.contains(&i);
            egui::Frame::new()
                .fill(if lit {
                    highlight()
                } else {
                    egui::Color32::TRANSPARENT
                })
                .corner_radius(8)
                .inner_margin(egui::Margin::symmetric(6, 3))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let mut checked = step.done;
                        if ui.checkbox(&mut checked, "").changed() {
                            let mut s = steps.to_vec();
                            s[i].done = checked;
                            next = Some(s);
                        }
                        if let Some((at, text)) = &mut self.editing
                            && *at == i
                        {
                            let width = (ui.available_width() - 30.).max(40.);
                            let r = ime.field(ui, ("plan-step", i), text, Default::default(),
                                |edit| edit.desired_width(width));
                            r.request_focus();
                            if ui.input(|inp| inp.key_pressed(egui::Key::Enter))
                                || r.lost_focus()
                            {
                                let mut s = steps.to_vec();
                                s[i].text = text.trim().to_owned();
                                if s[i].text.is_empty() {
                                    s.remove(i);
                                }
                                next = Some(s);
                                self.editing = None;
                            } else if ui
                                .input(|inp| inp.key_pressed(egui::Key::Escape))
                            {
                                self.editing = None;
                            }
                            return;
                        }
                        let text = if step.done {
                            Text::new(&step.text).strikethrough().color(muted())
                        } else {
                            Text::new(&step.text).color(ink())
                        };
                        let r = ui.add(
                            egui::Label::new(text)
                                .wrap()
                                .sense(egui::Sense::click()),
                        );
                        if r.on_hover_text("Click to edit").clicked() {
                            self.editing = Some((i, step.text.clone()));
                        }
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if cross(ui, "Remove step") {
                                    let mut s = steps.to_vec();
                                    s.remove(i);
                                    next = Some(s);
                                }
                            },
                        );
                    });
                });
        }
        ui.add_space(6.);
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 50.).max(40.);
            let r = ime.field(ui, "plan-add-step", &mut self.adding, Default::default(),
                |edit| edit.hint_text("Add a step").desired_width(width));
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (ui.button("Add").clicked() || enter) && !self.adding.trim().is_empty()
            {
                let mut s = steps.to_vec();
                s.push(Step {
                    text: std::mem::take(&mut self.adding).trim().to_owned(),
                    done: false,
                });
                next = Some(s);
            }
        });
        if !steps.is_empty() {
            ui.horizontal(|ui| {
                if self.clearing {
                    ui.label(Text::new("Clear every step?").color(Color::LIGHT_RED));
                    if ui.small_button("Clear").clicked() {
                        next = Some(vec![]);
                        self.clearing = false;
                    }
                    if ui.small_button("Keep").clicked() {
                        self.clearing = false;
                    }
                } else if ui.small_button("Clear plan").clicked() {
                    self.clearing = true;
                }
            });
        }
        next.map(side_tabs::Pick::PlanSteps)
    }

    pub(super) fn revision_accepted(&mut self) {
        self.revising = false;
        self.revision.clear();
        self.replace_goal = false;
        self.submitted = false;
    }
}

#[derive(Default)]
pub(super) struct MemoryPage {
    /// Memories to highlight, from the memory note the user clicked.
    pub(super) highlight: Vec<u64>,
    editing: Option<(u64, String)>,
    adding: String,
    personal: bool,
    /// Show only this project's memories (from the project menu or page).
    pub(super) filter: Option<PathBuf>,
}

fn project_name(path: &std::path::Path) -> String {
    crate::projects::existing(path)
        .ok()
        .flatten()
        .map(|p| p.name)
        .or_else(|| path.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| crate::projects::display_path(path))
}

/// Settings › Sandbox › Components: what the user is typing and confirming.
#[derive(Default)]
pub(super) struct ComponentsPane {
    adding: String,
    removing: bool,
}

#[derive(Default)]
pub(super) struct GitPane {
    folder: PathBuf,
    status: Option<Result<crate::git::Status, String>>,
    commit: Option<String>,
    confirm: bool,
    initializing: bool,
    feedback: String,
}

/// What the user did with a note under a reply.
pub(super) enum NoteAction {
    ShowMemory(Vec<u64>),
    UndoMemory(Vec<u64>),
    ShowPlan(Vec<usize>),
    ShowSandbox,
}

/// A small rounded note, like "Memory updated", that can be clicked.
fn pill(ui: &mut egui::Ui, icon: Icon, text: &str, hover: &str) -> egui::Response {
    let inner = egui::Frame::new()
        .fill(raised())
        .stroke(egui::Stroke::new(1_f32, line()))
        .corner_radius(14)
        .inner_margin(egui::Margin::symmetric(10, 4))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                symbol(ui, icon, accent());
                ui.label(Text::new(text).size(13.).color(ink()));
            });
        });
    let r = ui.interact(
        inner.response.rect,
        ui.id().with(("pill", text)),
        egui::Sense::click(),
    );
    if r.hovered() {
        ui.painter().rect_stroke(
            inner.response.rect,
            14.,
            egui::Stroke::new(1_f32, accent()),
            egui::StrokeKind::Inside,
        );
    }
    r.on_hover_text(hover)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn cross(ui: &mut egui::Ui, hover: &str) -> bool {
    let (rect, r) = ui.allocate_exact_size(egui::vec2(20., 20.), egui::Sense::click());
    let color = if r.hovered() { ink() } else { muted() };
    let (c, d) = (rect.center(), 4.);
    let stroke = egui::Stroke::new(1.5_f32, color);
    ui.painter()
        .line_segment([c + egui::vec2(-d, -d), c + egui::vec2(d, d)], stroke);
    ui.painter()
        .line_segment([c + egui::vec2(-d, d), c + egui::vec2(d, -d)], stroke);
    r.on_hover_text(hover).clicked()
}

fn shorten(text: &str, n: usize) -> String {
    if text.chars().count() <= n {
        text.to_owned()
    } else {
        format!("{}…", text.chars().take(n).collect::<String>())
    }
}

/// Notes under a reply for the memories it saved and the plan changes it made.
pub(super) fn reply_notes(
    ui: &mut egui::Ui,
    turn: &crate::state::Turn,
    memories: &[crate::memory::Memory],
) -> Option<NoteAction> {
    let mut action = None;
    let kept: Vec<&crate::memory::Memory> = turn
        .remembered
        .iter()
        .filter_map(|id| memories.iter().find(|m| m.id == *id))
        .collect();
    if turn.remembered.is_empty() && turn.plan.is_none() {
        return None;
    }
    ui.horizontal_wrapped(|ui| {
        if !turn.remembered.is_empty() {
            if kept.is_empty() {
                ui.weak("Memory removed");
            } else {
                let more = if kept.len() > 1 {
                    format!(" (+{} more)", kept.len() - 1)
                } else {
                    String::new()
                };
                let text = format!("Memory updated · {}{more}", shorten(&kept[0].text, 48));
                if pill(ui, Icon::Memory, &text, "See what was saved").clicked() {
                    action = Some(NoteAction::ShowMemory(turn.remembered.clone()));
                }
                if ui
                    .small_button("Undo")
                    .on_hover_text("Forget what this reply saved")
                    .clicked()
                {
                    action = Some(NoteAction::UndoMemory(turn.remembered.clone()));
                }
            }
        }
        if let Some(update) = &turn.plan {
            let text = format!("Plan updated · {}", update.summary());
            if pill(ui, Icon::Plan, &text, "Open the plan and see the changes").clicked() {
                action = Some(NoteAction::ShowPlan(update.changed.clone()));
            }
        }
    });
    action
}

pub(super) fn permission_label(event: &crate::state::PermissionEvent) -> String {
    use crate::{policy::Level, state::PermissionDecision};
    let decision = match &event.decision {
        PermissionDecision::Requested => "Permission requested",
        PermissionDecision::Approved(Level::Once) => "Approved once",
        PermissionDecision::Approved(Level::Task) => "Approved for this task",
        PermissionDecision::Approved(Level::Session) => "Approved until Spindle exits",
        PermissionDecision::Approved(Level::Conversation) => "Approved for this chat",
        PermissionDecision::Approved(Level::Project) => "Approved for this project",
        PermissionDecision::Approved(Level::Always) => "Approved always",
        PermissionDecision::UsedGrant { .. } => "Allowed by a saved approval",
        PermissionDecision::Denied => "Denied by you",
        PermissionDecision::Blocked => "Blocked by Spindle",
        PermissionDecision::AlreadyDenied => "Skipped after denial",
        PermissionDecision::Revoked => "Approval revoked",
    };
    let tool = match event.tool.as_str() {
        "setup" => "Set up the sandbox".into(),
        "python" => "Run Python".into(),
        "test" => "Run tests".into(),
        "build_binary" => "Build an executable".into(),
        "test_binary" => "Test an executable".into(),
        "apply" => "Apply sandbox edits".into(),
        other => other.replace('_', " "),
    };
    match &event.trust {
        Some(level) => format!("Blocked · {level} model · {tool}"),
        None => format!("{decision} · {tool}"),
    }
}

pub(super) fn permission_history<'a>(ui: &mut egui::Ui, events: impl Iterator<Item = &'a crate::state::PermissionEvent>) {
    use crate::state::PermissionDecision;
    let events: Vec<_> = events.collect();
    let Some(last) = events.last() else { return; };
    let mut counts = [0; 4];
    for event in &events {
        match event.decision {
            PermissionDecision::Requested => {}
            PermissionDecision::Approved(_) | PermissionDecision::UsedGrant { .. } => counts[0] += 1,
            PermissionDecision::Denied => counts[1] += 1,
            PermissionDecision::Blocked | PermissionDecision::AlreadyDenied => counts[2] += 1,
            PermissionDecision::Revoked => counts[3] += 1,
        }
    }
    let label = if counts.iter().sum::<usize>() <= 1 {
        permission_label(last)
    } else {
        let counts = counts.into_iter().zip(["allowed", "denied", "blocked", "revoked"])
            .filter(|(count, _)| *count > 0).map(|(count, status)| format!("{count} {status}")).collect::<Vec<_>>();
        format!("Permissions · {}", counts.join(" · "))
    };
    egui::CollapsingHeader::new(Text::new(label).size(13.).color(ink()))
        .id_salt("permission-history")
        .show(ui, |ui| {
            for event in events {
                ui.horizontal_wrapped(|ui| {
                    symbol(ui, Icon::Shield, muted());
                    ui.label(permission_label(event));
                    ui.weak(crate::automation::local_time(event.time));
                    if let Some(id) = event.request {
                        ui.weak(format!("Request #{id}"));
                    }
                });
                if let PermissionDecision::UsedGrant { scope, grant } = event.decision {
                    ui.weak(format!("Permission #{grant} · {}", scope.label()));
                }
                if event.trust.is_some() {
                    ui.weak("This model’s trust level blocks the action. Review it in Settings › Trust and approvals.");
                }
                if let Some(prerequisite) = &event.sandbox_prerequisite {
                    ui.weak(format!("{} · {}", prerequisite.requested_tool, prerequisite.requirement.label()));
                }
            }
        });
}

/// A diff coloured for reading: added lines green, removed red, hunk headers in the accent.
pub(super) fn diff_text(text: &str) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    append_diff(&mut job, text);
    job
}

fn append_diff(job: &mut egui::text::LayoutJob, text: &str) {
    let font = egui::FontId::monospace(12.);
    for (line, tone) in diff_lines(text) {
        job.append(line, 0., egui::TextFormat::simple(font.clone(), tone.color()));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DiffTone { Header, Added, Removed, Hunk, Body }

impl DiffTone {
    pub(super) fn color(self) -> Color {
        match self {
            Self::Header => muted(), Self::Added => crate::widgets::diff_added(),
            Self::Removed => crate::widgets::diff_removed(), Self::Hunk => accent(), Self::Body => ink(),
        }
    }
}

pub(super) fn diff_lines(text: &str) -> impl Iterator<Item = (&str, DiffTone)> {
    let mut lines = text.split_inclusive('\n').peekable();
    let mut next_header = false;
    let mut remaining = 0usize;
    std::iter::from_fn(move || {
        let line = lines.next()?;
        let file_header = remaining == 0 && line.starts_with("--- ") && lines.peek().is_some_and(|l| l.starts_with("+++ "));
        if let Some(header) = line.strip_prefix("@@ -") {
            // A deletion of "-- text" followed by an addition of "++ text" also looks like file headers.
            let count = |range: &str| range.split_once(',').map_or(Some(1usize), |(_, n)| n.parse().ok());
            remaining = header.split_whitespace().take(2).map(count).collect::<Option<Vec<_>>>()
                .filter(|counts| counts.len() == 2).map_or(0, |counts| counts[0].saturating_add(counts[1]));
        } else if !file_header {
            remaining = remaining.saturating_sub(match line.as_bytes().first() {
                Some(b' ') => 2, Some(b'-' | b'+') => 1, _ => 0,
            });
        }
        let tone = if next_header || file_header { DiffTone::Header }
            else if line.starts_with('+') { DiffTone::Added }
            else if line.starts_with('-') { DiffTone::Removed }
            else if line.starts_with("@@") || line.starts_with("── ") { DiffTone::Hunk }
            else { DiffTone::Body };
        next_header = file_header;
        Some((line, tone))
    })
}

/// Text that shows what a tool call would change.
fn preview(call: &crate::tools::Call) -> Option<String> {
    let clip = |s: &str, sign: char| -> String {
        let mut out: Vec<String> = s.lines().take(30).map(|l| format!("{sign} {l}")).collect();
        if s.lines().count() > 30 {
            out.push(format!("{sign} …"));
        }
        out.join("\n")
    };
    match call {
        crate::tools::Call::Patch { find, replace, .. } => {
            Some(format!("{}\n{}", clip(find, '-'), clip(replace, '+')))
        }
        crate::tools::Call::Create { content, .. } => Some(clip(content, '+')),
        _ => None,
    }
}

pub(super) fn question_card(ui: &mut egui::Ui, state: &crate::state::State, q: &crate::state::ChatQuestion) -> Option<String> {
    if let Some(run)=state.bobbins.runs.get(&state.chat_id).filter(|r|r.interview) {
        let answer=interview_reply(ui,state,state.chat_id,q,&run.bobbin)?;
        return Some(format!("/bobbin {answer}"));
    }
    question_reply(ui,state,q).map(|value| format!("/answer-question {} {} {value}",state.chat_id,q.id))
}

pub(super) fn interview_reply(ui:&mut egui::Ui,state:&crate::state::State,chat:u64,q:&crate::state::ChatQuestion,owner:&str)->Option<serde_json::Value>{
    let key=egui::Id::new(("finish-interview",chat,q.id));
    let mut finish=ui.data(|d|d.get_temp::<bool>(key).unwrap_or(false));
    if ui.checkbox(&mut finish,"Draft the brief after this answer").changed(){
        ui.data_mut(|d|d.insert_temp(key,finish));
    }
    let value=question_reply_in(ui,state,chat,q)?;
    Some(serde_json::json!({"action":"answer","id":owner,"chat":chat,"question":q.id,"value":value,"finish":finish}))
}

pub(super) fn question_reply(ui: &mut egui::Ui, state: &crate::state::State, q: &crate::state::ChatQuestion) -> Option<serde_json::Value> {
    question_reply_in(ui, state, state.chat_id, q)
}

pub(super) fn question_reply_in(ui: &mut egui::Ui, state: &crate::state::State, chat: u64, q: &crate::state::ChatQuestion) -> Option<serde_json::Value> {
    let mut reply = None;
    let id = egui::Id::new(("question-draft", chat, q.id));
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.strong(&q.prompt);
        ui.vertical(|ui| {
            for (index, label) in q.choices.iter().take(4).enumerate() {
                let (provider, tag) = crate::providers::route(label);
                let display = if tag != label && state.provider_name(provider) != "Disconnected" {
                    state.model_label(label)
                } else { label.clone() };
                let label = crate::state::ChatQuestion::numbered_label(index, &display);
                if ui.add(egui::Button::new(label).wrap()).clicked() { reply = Some(serde_json::json!(index)); }
            }
        });
        let mut draft = ui.data_mut(|d| d.get_temp::<String>(id).unwrap_or_default());
        let edited = ui.add(egui::TextEdit::singleline(&mut draft).id(id.with("input"))
            .desired_width(ui.available_width()).hint_text(if q.choices.is_empty() { "Your answer" } else { "Choice number or your own answer" }));
        let enter = edited.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        ui.horizontal(|ui| {
            if !draft.trim().is_empty() && (ui.button("Send answer").clicked() || enter) {
                reply = Some(serde_json::json!(draft.trim()));
            }
            if ui.button("Skip").clicked() { reply = Some(serde_json::Value::Null); }
        });
        if edited.changed() { ui.data_mut(|d| d.insert_temp(id, draft)); }
    });
    reply
}

/// The approval card for a tool call waiting on the user. Returns the command for the choice.
pub(super) fn approval_card(ui: &mut egui::Ui, req: &crate::state::Pending, preferences: &crate::policy::ApprovalPreferences, trust_levels: &[crate::trust::Level]) -> Option<String> {
    use crate::policy::{Level, warning};
    let mut choice = None;
    ui.add_space(10.);
    egui::Frame::new()
        .fill(raised())
        .stroke(egui::Stroke::new(1.5_f32, accent()))
        .corner_radius(12)
        .inner_margin(14)
        .show(ui, |ui| {
            ui.set_width(ui.available_width().min(720.));
            ui.horizontal(|ui| {
                symbol(ui, Icon::Shield, accent());
                ui.label(Text::new(req.call.call.summary()).strong().size(15.).color(ink()));
            });
            let scope = if req.risk == crate::policy::Risk::Browser {
                format!("Paired tab for chat #{}", req.chat)
            } else if matches!(req.call.call, crate::tools::Call::DesktopControl(_)) {
                "Local desktop".into()
            } else if req.risk == crate::policy::Risk::SandboxBuild {
                "This device".into()
            } else {
                crate::projects::display_path(&req.target)
            };
            let permission = match &req.call.call {
                crate::tools::Call::HostShell { .. } => "Run a local shell command",
                crate::tools::Call::DesktopControl(_) => "App control",
                _ => req.risk.label(),
            };
            if matches!(req.call.call, crate::tools::Call::CallModel { .. }) {
                ui.weak(format!("Requested by {} · {} trust", route(&req.model).1, req.level));
            } else { ui.label(
                Text::new(format!(
                    "{} · {} · {} ({})",
                    permission, scope,
                    if req.level.is_empty() { format!("{} model", req.trust.label()) } else { format!("Trust: {}", req.level) },
                    route(&req.model).1
                ))
                .size(12.)
                .color(muted()),
            ); }
            if let Some(text) = (!req.preview.is_empty()).then(|| req.preview.clone()).or_else(|| preview(&req.call.call)) {
                egui::Frame::new()
                    .fill(surface())
                    .corner_radius(6)
                    .inner_margin(8)
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical().max_height(220.).show(ui, |ui| {
                            ui.add(egui::Label::new(diff_text(&text)).wrap());
                        });
                    });
            }
            let offered = req.offered(preferences);
            let per_chat = req.permit == Some(crate::trust::Permit::Chat)
                && !matches!(req.call.call, crate::tools::Call::HostShell { .. });
            ui.horizontal_wrapped(|ui| {
                for level in &offered {
                    if req.risk == crate::policy::Risk::Browser && req.project.is_none() && *level == Level::Project {
                        continue;
                    }
                    let installing = req.risk == crate::policy::Risk::Install;
                    let text = match (&req.call.call, level, installing) {
                        (crate::tools::Call::Apply{},Level::Once,_)=>"Apply changes".to_owned(),
                        (crate::tools::Call::CallModel { trust: Some(id), .. }, Level::Once, _) => {
                            let name = crate::trust::all(trust_levels).into_iter()
                                .find(|level| level.id.eq_ignore_ascii_case(id))
                                .map(|level| level.name).unwrap_or_else(|| id.clone());
                            format!("Allow {name} once")
                        }
                        (crate::tools::Call::LoadTool{..}, Level::Once, _) => "Load this tool".to_owned(),
                        (crate::tools::Call::Setup {}, Level::Once, _) => "Set up the sandbox".to_owned(),
                        (crate::tools::Call::BuildApk { .. }, Level::Once, _) => "Build APK".to_owned(),
                        (_, Level::Conversation, _) if req.risk == crate::policy::Risk::SandboxBuild => {
                            "Allow builds and tests in this chat".to_owned()
                        }
                        (_, Level::Once, true) => "Install".to_owned(),
                        (_, Level::Conversation, true) => "Allow installs in this conversation".to_owned(),
                        (_, Level::Conversation, _) if per_chat => "Allow for this chat".to_owned(),
                        _ => level.label().to_owned(),
                    };
                    let mut button = if *level == Level::Once && installing {
                        ui.add(egui::Button::new(Text::new(text).strong().color(Color::WHITE)).fill(accent()))
                    } else {
                        ui.button(text)
                    };
                    if let Some(w) = warning(req.risk, *level) {
                        button = button.on_hover_text(w);
                    }
                    if button.clicked() {
                        let word = match level {
                            Level::Once => "once",
                            Level::Task => "task",
                            Level::Session => "session",
                            Level::Conversation => "conversation",
                            Level::Project => "project",
                            Level::Always => "always",
                        };
                        choice = Some(format!("/approve {} {word}", req.id));
                    }
                }
                if let Some(raise) = req.raise.as_deref().filter(|_| !crate::trust::always_asks(&req.call.call)) {
                    let name = crate::trust::find(trust_levels, raise).name;
                    if req.delegation_exception() {
                        if ui.button(format!("Set model trust to {name}"))
                            .on_hover_text(crate::trust::find(trust_levels, raise).describe()).clicked() {
                            choice = Some(format!("/approve {} model-trust", req.id));
                        }
                    } else if ui.button(format!("Trust as {name} for this chat"))
                        .on_hover_text(format!("Allow this, and treat {} as {name} for the rest of this chat. Its own level doesn't change.", route(&req.model).1))
                        .clicked()
                    {
                        choice = Some(format!("/approve {} raise", req.id));
                    }
                }
                let deny = if matches!(req.call.call,crate::tools::Call::Apply{}) { "Keep staged" } else if req.risk == crate::policy::Risk::Install { "Not now" } else { "Deny" };
                if ui.button(deny).clicked() {
                    choice = Some(format!("/deny {}", req.id));
                }
            });
            if matches!(req.call.call, crate::tools::Call::CallModel { trust: Some(_), .. }) {
                ui.weak("This trust level applies to the displayed helper assignment only.");
            } else if matches!(req.call.call, crate::tools::Call::CallModel { .. }) {
                if req.delegation_exception() && req.raise.is_some() {
                    ui.weak("Allow once covers only this request. Setting model trust also grants that level’s other permissions in future chats on this device.");
                } else {
                    ui.weak("Allow once covers only this request.");
                }
            } else if matches!(req.call.call, crate::tools::Call::HostShell { .. }) && offered.contains(&Level::Session) {
                ui.weak("No matching permission covers this exact command, shell, model and working folder. A session ends when Spindle exits. Commands can act outside this folder.");
            } else if matches!(req.call.call, crate::tools::Call::HostShell { .. }) {
                ui.weak("Approval applies only to the command shown above.");
            } else if matches!(req.call.call, crate::tools::Call::DesktopControl(_)) {
                ui.weak("Approve only the actions shown. Press Esc to revoke desktop access and invalidate pending approvals.");
            } else if req.risk == crate::policy::Risk::SandboxBuild {
                ui.weak("Review saved approvals with /permissions. Revoke with /revoke.");
            } else if req.risk == crate::policy::Risk::Native {
                ui.weak("Approval applies only to the action shown above.");
            } else if req.risk == crate::policy::Risk::Browser {
                ui.weak("Standing approvals apply to this URL, model, and action type. Manage them in Computer use.");
            } else if matches!(req.call.call, crate::tools::Call::GitHubProject(_)) {
                ui.weak("Approval applies to this GitHub operation and repository.");
            } else if matches!(req.call.call, crate::tools::Call::AccountAction(_)) {
                ui.weak("Approve this specific account action.");
            } else if req.risk == crate::policy::Risk::Connector {
                ui.weak("The selected model receives the results of this read.");
            } else if preferences.manual(req.risk) {
                ui.weak("This category requires manual approval on this device.");
            } else if !offered.contains(&Level::Project) && req.risk != crate::policy::Risk::Install {
                ui.label(
                    Text::new(format!(
                        "The {} trust level asks for this. Change a model's trust level in Settings › Trust and approvals.",
                        if req.level.is_empty() { req.trust.label() } else { &req.level }
                    ))
                    .size(12.)
                    .color(muted()),
                );
            }
        });
    choice
}

/// The bar under a conversation whose sandbox copy has changes not yet in the project, and the
/// indicator for code running in the sandbox. Returns a command.
/// The note under a reply whose edits Spindle applied to the project. Returns true when the
/// user clicks Undo.
fn legacy_applied_note(ui: &mut egui::Ui, applied: &crate::state::Applied, can_undo: bool) -> bool {
    let mut undo = false;
    ui.add_space(4.);
    let failed = applied.keep.as_os_str().is_empty();
    let head = match &applied.undone {
        Some(text) => format!("Undone · {}", shorten(text, 110)),
        None => shorten(applied.summary.lines().next().unwrap_or_default(), 120),
    };
    ui.horizontal_wrapped(|ui| {
        symbol(
            ui,
            Icon::Shield,
            if failed {
                Color::from_rgb(230, 160, 90)
            } else {
                accent()
            },
        );
        egui::CollapsingHeader::new(Text::new(head).size(13.).color(if failed {
            Color::from_rgb(230, 160, 90)
        } else {
            muted()
        }))
        .id_salt(ui.id().with("applied-diff"))
        .show(ui, |ui| {
            for line in applied.summary.lines().skip(1) {
                ui.label(
                    Text::new(line)
                        .size(12.)
                        .color(Color::from_rgb(230, 160, 90)),
                );
            }
            egui::ScrollArea::vertical()
                .max_height(320.)
                .show(ui, |ui| {
                    let mut job = egui::text::LayoutJob::default();
                    let font = egui::FontId::monospace(12.);
                    for line in applied.diff.lines() {
                        let color = if line.starts_with("+ ") {
                            Color::from_rgb(120, 200, 130)
                        } else if line.starts_with("- ") {
                            Color::from_rgb(230, 120, 120)
                        } else if line.starts_with("@@") || line.starts_with("── ") {
                            accent()
                        } else {
                            muted()
                        };
                        job.append(
                            &format!("{line}\n"),
                            0.,
                            egui::TextFormat::simple(font.clone(), color),
                        );
                    }
                    ui.add(egui::Label::new(job).selectable(true));
                });
        });
        if can_undo && !failed
            && applied.undone.is_none()
            && small(ui, Icon::Undo, "Undo the edits from this reply")
        {
            undo = true;
        }
    });
    undo
}

fn edit_counts(edits: &[&crate::edit_summary::Edit]) -> Option<[Text; 2]> {
    let (added, removed) = edits.iter().filter_map(|edit| edit.lines)
        .reduce(|(a, r), (da, dr)| (a + da, r + dr))?;
    Some([
        Text::new(format!("+{added}")).color(Color::from_rgb(110, 185, 125)),
        Text::new(format!("−{removed}")).color(Color::from_rgb(225, 112, 112)),
    ])
}

pub(super) fn file_summary(
    ui: &mut egui::Ui, summary: &super::reply_files::Summary<'_>, can_undo: bool,
) -> (Option<super::reply_files::Click>, Option<usize>) {
    let mut undo = None;
    for &(index, applied) in &summary.applied {
        if applied.edits.is_empty() && ui.push_id(index, |ui| legacy_applied_note(ui, applied, can_undo)).inner {
            undo = Some(index);
        }
    }
    let files: BTreeMap<&str, &super::reply_files::File<'_>> = summary.files.iter()
        .filter(|(name, _)| !summary.shown.contains(**name))
        .map(|(name, file)| (*name, file))
        .collect();
    if files.is_empty() { return (None, undo); }
    let models: Vec<_> = files.keys().copied().filter(|name| crate::model_preview::is_model(std::path::Path::new(name))).collect();
    let edits: Vec<_> = files.values().flat_map(|file| file.edits.iter().copied()).collect();
    let id = ui.id().with("file-summary");
    let (mut show_all, mut selected, mut confirming) = ui.data(|data| (
        data.get_temp::<bool>(id.with("all")).unwrap_or(false),
        data.get_temp::<String>(id.with("selected")),
        data.get_temp::<usize>(id.with("undo")),
    ));
    let mut click = None;
    // A wider sibling can grow the scroll area's layout past the edge of the chat pane.
    let mut bounds = ui.available_rect_before_wrap();
    bounds.max.x = bounds.right().min(ui.clip_rect().right()).max(bounds.left());
    let mut card = ui.new_child(egui::UiBuilder::new().max_rect(bounds));
    egui::Frame::new().fill(raised()).corner_radius(10).inner_margin(12).show(&mut card, |ui| {
        let width = ui.available_width();
        ui.set_width(width);
        ui.horizontal_wrapped(|ui| {
            if edits.is_empty() {
                symbol(ui, Icon::Reader, accent());
                if models.len()==files.len() {
                    ui.strong(if models.len()>1 {format!("3D models · {}",models.len())} else {"3D model".to_owned()});
                }else{ui.strong("Files");}
                return;
            }
            symbol(ui, Icon::Rename, accent());
            let count = files.values().filter(|file| !file.edits.is_empty()).count();
            ui.strong(format!("Edited {count} file{}", if count == 1 { "" } else { "s" }));
            for count in edit_counts(&edits).into_iter().flatten() {
                ui.label(count);
            }
            for &(index, applied) in &summary.applied {
                if !applied.edits.is_empty() && applied.undone.is_none() && !applied.keep.as_os_str().is_empty()
                    && ui.push_id(index, |ui| ui.add_enabled_ui(can_undo, |ui| small_control(ui, Icon::Undo, "Undo edits", false)).inner
                        .on_hover_text(applied.summary.lines().next().unwrap_or("Undo edits"))
                        .on_disabled_hover_text("Finish work in this conversation before undoing edits")
                        .clicked()).inner
                {
                    confirming = Some(index);
                }
            }
            let diff_open = selected.is_some();
            let diff_label = if diff_open { "Hide changes" } else { "View changes" };
            if small_control(ui, Icon::Diff, diff_label, diff_open).clicked() {
                selected = if selected.is_some() { None } else {
                    files.iter().find(|(_, file)| !file.edits.is_empty()).map(|(name, _)| (*name).to_owned())
                };
            }
        });
        ui.separator();
        for (name, file) in files.iter().take(if show_all { files.len() } else { 3 }) {
            let mut row = ui.available_rect_before_wrap();
            row.max.x = row.left() + width;
            if let Some(action) = ui.scope_builder(egui::UiBuilder::new().id_salt(name).max_rect(row), |ui| {
                super::reply_files::rows(ui, name, file, &mut selected, edit_counts(&file.edits))
            }).inner {
                let mut action=action;
                if models.len()>1 && models.contains(name) {
                    action.models=models.iter().map(|s|s.to_string()).collect();
                }
                click = Some(action);
            }
        }
        if files.len() > 3 {
            let extra = files.len() - 3;
            let label = if show_all { "Show fewer files".to_owned() } else { format!("Show {extra} more file{}", if extra == 1 { "" } else { "s" }) };
            if ui.small_button(label).clicked() { show_all = !show_all; }
        }
        for &(_, apply) in &summary.applied {
            if apply.edits.is_empty() { continue; }
            for issue in apply.summary.lines().skip(1) { ui.weak(issue); }
            if let Some(undone) = &apply.undone { ui.weak(undone); }
        }
        if let Some(index) = confirming {
            ui.label("Undo this batch of edits? Files changed since then will be left alone.");
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(can_undo, egui::Button::new("Undo edits")).clicked() {
                    undo = Some(index);
                    confirming = None;
                }
                if ui.button("Cancel").clicked() { confirming = None; }
            });
        }
        if let Some(name) = selected.as_deref() && let Some(file) = files.get(name) {
            ui.separator();
            ui.strong(name);
            egui::ScrollArea::both().id_salt(id.with("diff")).max_height(320.).show(ui, |ui| {
                let mut job = egui::text::LayoutJob::default();
                for edit in &file.edits {
                    let patch = edit.patch.as_deref().filter(|patch| !patch.is_empty())
                        .unwrap_or("Text diff unavailable for this change.");
                    append_diff(&mut job, patch);
                    if !patch.ends_with('\n') { append_diff(&mut job, "\n"); }
                }
                ui.add(egui::Label::new(job).extend().selectable(true));
            });
        }
    });
    ui.advance_cursor_after_rect(card.min_rect());
    ui.data_mut(|data| {
        data.insert_temp(id.with("all"), show_all);
        if let Some(name) = selected { data.insert_temp(id.with("selected"), name); }
        else { data.remove::<String>(id.with("selected")); }
        if let Some(index) = confirming { data.insert_temp(id.with("undo"), index); }
        else { data.remove::<usize>(id.with("undo")); }
    });
    (click, undo)
}

pub(super) fn sandbox_bar(
    ui: &mut egui::Ui,
    changes: &[String],
    job: Option<&str>,
    image_progress: Option<&crate::comfy::Progress>,
    chat: u64,
    applying: bool,
    discarding: &mut bool,
) -> Option<String> {
    let mut command = None;
    if let Some(progress) = image_progress {
        ui.add_space(8.);
        egui::Frame::new().fill(raised()).corner_radius(10).inner_margin(12).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if progress.steps.is_none() {
                    ui.spinner();
                }
                ui.label(Text::new(&progress.label).color(ink()).size(13.));
                if ui.small_button("Stop").clicked() {
                    command = Some(format!("/stop-run {chat}"));
                }
            });
            if let Some((done, total)) = progress.steps {
                ui.add(egui::ProgressBar::new(done as f32 / total as f32).desired_width(ui.available_width().min(370.)));
            }
        });
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(150));
    } else if let Some(job) = job {
        ui.add_space(8.);
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(Text::new(format!("{job}…")).color(muted()).size(13.));
            if ui.small_button("Stop").clicked() {
                command = Some(format!("/stop-run {chat}"));
            }
        });
    }
    if changes.is_empty() || applying {
        return command;
    }
    ui.add_space(8.);
    egui::Frame::new()
        .fill(raised())
        .stroke(egui::Stroke::new(1_f32, line()))
        .corner_radius(10)
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width().min(720.));
            ui.horizontal(|ui| {
                symbol(ui, Icon::Shield, accent());
                let n = changes.len();
                ui.label(
                    Text::new(format!(
                        "{n} change{} in the sandbox copy, not yet in the project",
                        if n == 1 { "" } else { "s" }
                    ))
                    .color(ink())
                    .size(13.),
                )
                .on_hover_text(changes.join("\n"));
            });
            ui.horizontal(|ui| {
                if ui.button("Review and apply…").clicked() {
                    command = Some("/apply".to_owned());
                }
                if *discarding {
                    ui.label(
                        Text::new("Throw away the copy's changes?")
                            .color(Color::LIGHT_RED)
                            .size(12.),
                    );
                    if ui.small_button("Discard").clicked() {
                        command = Some("/discard".to_owned());
                        *discarding = false;
                    }
                    if ui.small_button("Keep").clicked() {
                        *discarding = false;
                    }
                } else if ui.small_button("Discard copy…").clicked() {
                    *discarding = true;
                }
            });
        });
    command
}

/// The project page's Permissions section: standing grants with Revoke, and recent actions.
pub(super) fn permissions_section(
    ui: &mut egui::Ui,
    state: &crate::state::State,
    project: &std::path::Path,
) -> Option<String> {
    use crate::policy::Holder;
    let chats: std::collections::BTreeSet<u64> = std::iter::once((state.chat_id, &state.thread))
        .chain(state.chats.iter().map(|(id, c)| (*id, &c.thread)))
        .filter(|(_, t)| t.project.as_deref() == Some(project))
        .map(|(id, _)| id)
        .collect();
    let grants: Vec<&crate::policy::Grant> = state
        .grants
        .iter()
        .filter(|g| match &g.holder {
            Holder::Project(p) | Holder::Session(p) => p == project,
            Holder::Conversation(id) => chats.contains(id),
            Holder::Always => false,
        })
        .collect();
    let mut command = None;
    ui.horizontal(|ui| {
        symbol(ui, Icon::Shield, muted());
        ui.label("Permissions");
    });
    if grants.is_empty() {
        ui.label(
            Text::new("Nothing allowed beyond reading project files. Spindle asks first.")
                .size(12.)
                .color(muted()),
        );
    }
    for g in grants {
        ui.horizontal(|ui| {
            ui.add(egui::Label::new(Text::new(g.describe()).size(12.).color(ink())).wrap());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if cross(ui, "Revoke") {
                    command = Some(format!("/revoke {}", g.id));
                }
            });
        });
    }
    let actions: Vec<&crate::state::ActionRecord> = state
        .actions
        .iter()
        .rev()
        .filter(|a| chats.contains(&a.chat))
        .take(30)
        .collect();
    if !actions.is_empty() {
        egui::CollapsingHeader::new(Text::new("Action log").size(12.))
            .id_salt("action-log")
            .show(ui, |ui| {
                for a in actions {
                    let when = chrono::DateTime::from_timestamp(a.time, 0)
                        .map(|d| {
                            d.with_timezone(&chrono::Local)
                                .format("%b %-d %H:%M")
                                .to_string()
                        })
                        .unwrap_or_default();
                    ui.label(
                        Text::new(format!("{when} · {}", a.summary))
                            .size(12.)
                            .color(ink()),
                    );
                    ui.label(
                        Text::new(format!(
                            "{} · {}{}",
                            route(&a.model).1,
                            a.decision,
                            if a.outcome.is_empty() {
                                String::new()
                            } else {
                                format!(" · {}", a.outcome)
                            }
                        ))
                        .size(11.)
                        .color(if a.ok {
                            muted()
                        } else {
                            Color::from_rgb(230, 160, 90)
                        }),
                    );
                }
            });
    }
    command
}

/// A note in the conversation for plan edits the user made between messages.
pub(super) fn user_plan_note(ui: &mut egui::Ui, update: &Update) -> Option<NoteAction> {
    let mut action = None;
    ui.add_space(8.);
    ui.vertical_centered(|ui| {
        let text = format!("You updated the plan · {}", update.summary());
        if pill(ui, Icon::Plan, &text, "Open the plan and see the changes").clicked() {
            action = Some(NoteAction::ShowPlan(update.changed.clone()));
        }
    });
    action
}

impl Desktop {
    pub(super) fn note_action(&mut self, action: NoteAction) {
        match action {
            NoteAction::ShowMemory(ids) => {
                self.show_memories(None);
                self.memory.highlight = ids;
            }
            NoteAction::UndoMemory(ids) => {
                for id in ids {
                    self.send(format!("/forget {id}"));
                }
            }
            NoteAction::ShowSandbox => {
                self.open_section(settings::Section::Sandbox);
            }
            NoteAction::ShowPlan(changed) => {
                self.plan.highlight = changed;
                self.reader.open = true;
                self.reader.tab = side_tabs::Tab::Plan;
            }
        }
    }

    pub(super) fn set_steps(&mut self, steps: Vec<Step>) {
        self.plan.highlight.clear();
        self.send(format!(
            "/plan-steps {}",
            serde_json::to_string(&steps).expect("Serializable plan")
        ));
    }

    /// Settings › Sandbox: Spindle's Python, the sandbox check and whether running code is on.
    pub(super) fn sandbox_settings(&mut self, ui: &mut egui::Ui) {
        if ui.link("Trust and approvals").clicked() {
            self.settings_nav.section = settings::Section::Trust;
        }
        self.sandbox_components(ui);
    }

    fn sandbox_components(&mut self, ui: &mut egui::Ui) {
        if cfg!(target_os = "android") {
            ui.heading("Android builds");
            ui.label("Spindle can compile and sign small Java Android apps in an isolated service on this device.");
            ui.label("Ask for a Java APK in chat, then approve Build APK. Use Download on the resulting file.");
            ui.weak("The built-in profile uses Android framework APIs and a programmatic UI.");
            return;
        }
        let runtime = crate::runtime::installed();
        let report = self.view.state.sandbox.clone();
        let job = self.view.job.clone();
        let mut command: Option<String> = None;
        let card = |ui: &mut egui::Ui, add: &mut dyn FnMut(&mut egui::Ui)| {
            egui::Frame::new()
                .fill(panel())
                .inner_margin(16)
                .corner_radius(10)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    add(ui);
                });
            ui.add_space(12.);
        };
        card(ui, &mut |ui| {
            ui.horizontal(|ui| {
                symbol(ui, Icon::Shield, accent());
                ui.label(Text::new("Sandbox").size(19.).strong());
            });
            let on = crate::execution::ready(&self.view.state);
            ui.label(
                Text::new(if on {
                    "Running code is on."
                } else {
                    "Running code is off."
                })
                .strong()
                .color(if on { accent() } else { ink() }),
            );
            ui.label(
                Text::new(
                    "Models run tests and scripts in a sandbox: a copy of the project, Spindle's own Python, no network and no access to your other files. Edits reach the project when a reply finishes (with Undo), or when you approve, as set below. Anything outside the sandbox asks first.",
                )
                .size(13.)
                .color(muted()),
            );
            let mut prefs = self.view.state.preferences.clone();
            if ui
                .checkbox(
                    &mut prefs.auto_apply,
                    "Apply the model's edits to the project when it finishes a reply",
                )
                .on_hover_text(
                    "Each reply shows what changed, with Undo. Off: you approve each apply.",
                )
                .changed()
            {
                command = Some(format!(
                    "/preferences {}",
                    serde_json::to_string(&prefs).unwrap()
                ));
            }
            if ui
                .checkbox(
                    &mut prefs.block_web,
                    "Block web access for the model browser",
                )
                .on_hover_text("Blocks public web search, public pages, connected tabs, requests to servers outside the sandbox and internet requests from local tests. Local page tests can still run.")
                .changed()
            {
                command = Some(format!("/preferences {}", serde_json::to_string(&prefs).unwrap()));
            }
            if !on {
                ui.label(
                    Text::new(crate::execution::unavailable(&self.view.state))
                        .size(13.)
                        .color(ink()),
                );
            }
            if let Some(job) = &job {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(format!("{job}…"));
                });
            }
        });
        card(ui, &mut |ui| {
            ui.horizontal(|ui| {
                ui.label(Text::new("Sandbox check").strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add_enabled(
                            runtime.is_some() && job.is_none(),
                            egui::Button::new("Run the check"),
                        )
                        .on_hover_text("Tries to break each promise the sandbox makes")
                        .clicked()
                    {
                        command = Some("/sandbox-check".into());
                    }
                });
            });
            if let Some(r) = &report
                && ui
                    .small_button("Copy report")
                    .on_hover_text("Copy the check results as text")
                    .clicked()
            {
                ui.ctx().copy_text(r.text());
            }
            match &report {
                None => {
                    ui.weak("Not run yet.");
                }
                Some(r) => {
                    let when = chrono::DateTime::from_timestamp(r.time, 0)
                        .map(|d| {
                            d.with_timezone(&chrono::Local)
                                .format("%b %-d %H:%M")
                                .to_string()
                        })
                        .unwrap_or_default();
                    ui.label(
                        Text::new(format!("{} · {when}", r.backend))
                            .size(12.)
                            .color(muted()),
                    );
                    for c in &r.checks {
                        ui.horizontal(|ui| {
                            let (mark, color) = if c.passed {
                                ("✓", accent())
                            } else {
                                ("✗", Color::LIGHT_RED)
                            };
                            ui.label(Text::new(mark).color(color).strong());
                            ui.label(Text::new(&c.name).size(13.).color(ink()));
                            ui.label(Text::new(&c.detail).size(12.).color(muted()));
                        });
                    }
                    if !r.problem.is_empty() {
                        ui.label(Text::new(&r.problem).size(13.).color(ink()));
                    }
                }
            }
        });
        if crate::browser::SUPPORTED {
            card(ui, &mut |ui| self.model_browser_settings(ui));
        }
        let data = crate::runtime::data_dir();
        if crate::native::supported() {
            card(ui, &mut |ui| {
                ui.label(Text::new("Native builds").size(16.).strong());
                ui.label("Compile and test Rust, C and C++. Each build or retest asks for approval. Tested binaries appear in the chat's Build outputs for export.");
                if crate::rust_build::available() {
                    ui.weak("Rust stable detected for sandboxed .rs builds");
                } else {
                    #[cfg(not(target_os = "android"))]
                    ui.hyperlink_to("Install stable Rust for sandboxed builds", optional_tools::RUST);
                }
                if crate::native::compiler(&data).is_some() {
                    ui.weak(format!("{} installed", crate::native::compiler_label()));
                } else if ui.add_enabled(job.is_none(), egui::Button::new(format!("Install {}", crate::native::compiler_label()))).clicked() {
                    command = Some("/compiler-install".into());
                }
            });
        }
        let packages = crate::packages::list(&data);
        let mut install: Option<String> = None;
        card(ui, &mut |ui| {
            ui.label(Text::new("Components").size(16.).strong());
            ui.label(
                Text::new("What Spindle has installed for running code. All of it lives in Spindle's own folder and is used only inside the sandbox.")
                    .size(12.)
                    .color(muted()),
            );
            ui.add_space(6.);
            // Spindle's Python
            ui.horizontal(|ui| {
                ui.label(Text::new("Python").strong().color(ink()));
                match &runtime {
                    Some(rt) => {
                        ui.label(
                            Text::new(format!("{} · installed", rt.version))
                                .size(12.)
                                .color(accent()),
                        );
                    }
                    None => {
                        ui.label(Text::new("not installed").size(12.).color(muted()));
                    }
                }
                ui.with_layout(
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| match &runtime {
                        Some(_) if self.components.removing => {
                            if ui.small_button("Keep").clicked() {
                                self.components.removing = false;
                            }
                            if ui.small_button("Remove").clicked() {
                                command = Some("/remove-runtime".into());
                                self.components.removing = false;
                            }
                            ui.label(
                                Text::new("Remove Python? Running code turns off.")
                                    .size(12.)
                                    .color(Color::LIGHT_RED),
                            );
                        }
                        Some(_) => {
                            if ui
                                .add_enabled(job.is_none(), egui::Button::new("Remove…").small())
                                .clicked()
                            {
                                self.components.removing = true;
                            }
                        }
                        None => {
                            if ui
                                .add_enabled(
                                    job.is_none(),
                                    egui::Button::new(format!(
                                        "Set up Python {}",
                                        crate::runtime::PIN.version
                                    )),
                                )
                                .clicked()
                            {
                                command = Some("/runtime-install".into());
                            }
                        }
                    },
                );
            });
            ui.label(
                Text::new(match &runtime {
                    Some(rt) => crate::projects::display_path(&rt.home),
                    None => format!(
                        "Downloads python-build-standalone {} (about 37 MB) from github.com, checked against a pinned SHA-256.",
                        crate::runtime::PIN.release
                    ),
                })
                .size(12.)
                .color(muted()),
            );
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(Text::new("spindle_docs").strong().color(ink()));
                ui.label(Text::new("built in").size(12.).color(accent()));
            });
            ui.label(
                Text::new(
                    "Writes .docx and .xlsx files from scripts with only the standard library.",
                )
                .size(12.)
                .color(muted()),
            );
            ui.separator();
            ui.label(Text::new("Python packages").strong().color(ink()));
            if packages.is_empty() {
                ui.label(
                    Text::new("None installed. Models ask before installing one, or add one here.")
                        .size(12.)
                        .color(muted()),
                );
            }
            for p in &packages {
                ui.horizontal(|ui| {
                    ui.label(Text::new(&p.name).color(ink()).size(13.))
                        .on_hover_text(&p.summary);
                    ui.label(
                        Text::new(format!(
                            "{} · {}",
                            p.version,
                            crate::packages::human(p.bytes)
                        ))
                        .size(12.)
                        .color(muted()),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if cross(ui, "Remove this package") && job.is_none() {
                            command = Some(format!("/remove-package {}", p.name));
                        }
                    });
                });
            }
            ui.add_enabled_ui(runtime.is_some() && job.is_none(), |ui| {
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.components.adding)
                            .hint_text("Package name, e.g. python-docx")
                            .desired_width(220.),
                    );
                    if ui
                        .button("Install")
                        .on_hover_text("From pypi.org, prebuilt packages only")
                        .clicked()
                    {
                        let specs: Vec<String> = self
                            .components
                            .adding
                            .split_whitespace()
                            .map(str::to_owned)
                            .collect();
                        if !specs.is_empty() && specs.iter().all(|s| crate::packages::valid(s)) {
                            install = Some(specs.join(" "));
                            self.components.adding.clear();
                        }
                    }
                });
                let missing: Vec<&(&str, &str)> = crate::packages::SUGGESTED
                    .iter()
                    .filter(|(name, _)| !packages.iter().any(|p| p.name.eq_ignore_ascii_case(name)))
                    .collect();
                if !missing.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(Text::new("Suggested:").size(12.).color(muted()));
                        for (name, why) in missing {
                            if ui.small_button(*name).on_hover_text(*why).clicked() {
                                install = Some((*name).to_owned());
                            }
                        }
                    });
                }
            });
        });
        if let Some(specs) = install {
            command = Some(format!("/install-packages {specs}"));
        }
        if let Some(cmd) = command {
            self.send(cmd);
        }
    }

    fn model_browser_settings(&mut self, ui: &mut egui::Ui) {
        ui.label(Text::new("Model browser").size(16.).strong());
        ui.label("Spindle starts Edge, Chrome or Chromium with a fresh profile for web browsing and HTML tests.");
        let saved = &self.view.state.preferences.browser_path;
        let mut path = self
            .browser_path_draft
            .clone()
            .unwrap_or_else(|| saved.clone());
        ui.label("Browser executable");
        ui.horizontal(|ui| {
            let browse_width = if cfg!(windows) { 90. } else { 0. };
            ui.add(
                egui::TextEdit::singleline(&mut path)
                    .desired_width((ui.available_width() - browse_width).max(50.))
                    .hint_text("Automatic detection"),
            );
            #[cfg(windows)]
            if ui.button("Browse…").clicked()
                && let Some(file) = rfd::FileDialog::new()
                    .set_title("Choose a Chromium browser executable")
                    .add_filter("Executables", &["exe"])
                    .pick_file()
            {
                path = file.to_string_lossy().into_owned();
            }
        });
        let configured = path.trim();
        let changed = configured != saved;
        let found = crate::browser::resolve(configured);
        match &found {
            Ok(exe) => {
                let label = if configured.is_empty() { "Detected" } else { "Selected" };
                ui.weak(format!("{label} · {}", crate::projects::display_path(exe)));
            }
            Err(error) => {
                if configured.is_empty() {
                    ui.label(error.to_string());
                } else {
                    ui.label(format!("Browser path unavailable. {:#}", error.root_cause()));
                }
            }
        }
        let mut command = None;
        let mut reset = false;
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(
                changed && (configured.is_empty() || found.is_ok()),
                egui::Button::new("Save browser"),
            ).clicked() {
                command = Some(format!("/browser-path {}", serde_json::json!(configured)));
            }
            if ui.add_enabled(
                !configured.is_empty() || !saved.is_empty(),
                egui::Button::new("Use auto-detection"),
            ).clicked() {
                command = Some("/browser-path \"\"".into());
                reset = true;
            }
            if ui.add_enabled(self.view.job.is_none(), egui::Button::new("Check browser")).clicked() {
                command = Some(format!("/browser-check {}", serde_json::json!(configured)));
            }
        });
        let last_check = self.view.browser_check.as_ref()
            .filter(|(checked, _)| checked == configured);
        if let Some((_, result)) = last_check {
            ui.label(result);
        }
        if found.is_err() || last_check.is_some_and(|(_, result)| result.starts_with("Browser check failed")) {
            ui.label("Install a compatible browser, then check again.");
            ui.horizontal_wrapped(|ui| {
                ui.hyperlink_to("Download Chrome", "https://www.google.com/chrome/");
                ui.hyperlink_to("Download Edge", "https://www.microsoft.com/edge/download");
                ui.hyperlink_to("Get Chromium", "https://www.chromium.org/getting-involved/download-chromium/");
            });
        }
        if reset {
            path.clear();
        }
        self.browser_path_draft = (path != self.view.state.preferences.browser_path).then_some(path);
        if let Some(command) = command {
            self.send(command);
        }
    }

    /// Show the Memory settings, optionally only one project's memories.
    pub(super) fn show_memories(&mut self, project: Option<PathBuf>) {
        self.memory.filter = project;
        self.memory.highlight.clear();
        self.open_section(settings::Section::Memory);
    }

    /// Settings › Memory: the switches, and everything Spindle remembers to read, edit or forget.
    pub(super) fn memory_settings(&mut self, ui: &mut egui::Ui) {
        let state = &self.view.state;
        let mut prefs = state.preferences.clone();
        let memories = state.memories.clone();
        let off = state.memory_off.clone();
        let filter = self.memory.filter.clone();
        let mut library: Vec<(PathBuf, String)> = self
            .projects
            .recent
            .iter()
            .map(|p| (p.path.clone(), p.name.clone()))
            .collect();
        for m in &memories {
            if let Some(p) = &m.project
                && !library.iter().any(|(path, _)| path == p)
            {
                library.push((p.clone(), project_name(p)));
            }
        }
        let mut commands: Vec<String> = vec![];
        let mut prefs_changed = false;
        if let Some(path) = &filter {
            ui.horizontal(|ui| {
                symbol(ui, Icon::Folder, accent());
                ui.label(
                    Text::new(format!("{} · memories", project_name(path)))
                        .size(19.)
                        .strong(),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("All memories").clicked() {
                        self.memory.filter = None;
                    }
                });
            });
            let mut on = !off.contains(path);
            let enabled = prefs.memory && prefs.project_memory;
            if ui
                .add_enabled(
                    enabled,
                    egui::Checkbox::new(&mut on, "Use memory in this project's chats"),
                )
                .changed()
            {
                commands.push(format!(
                    "/memory-project {}",
                    serde_json::to_string(&(path, on)).expect("Serializable path")
                ));
            }
            if !enabled {
                ui.weak("Project memory is turned off for every project in All memories.");
            }
            ui.add_space(8.);
        } else {
            egui::Frame::new()
                .fill(panel())
                .inner_margin(16)
                .corner_radius(10)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        symbol(ui, Icon::Memory, accent());
                        ui.label(Text::new("Memory").size(19.).strong());
                    });
                    prefs_changed |= ui
                        .checkbox(&mut prefs.memory, "Remember things between conversations")
                        .changed();
                    ui.add_enabled_ui(prefs.memory, |ui| {
                        ui.indent("memory-scopes", |ui| {
                            prefs_changed |= ui
                                .checkbox(&mut prefs.personal_memory, "Personal memory")
                                .on_hover_text("Facts about you, used in every chat")
                                .changed();
                            prefs_changed |= ui
                                .checkbox(&mut prefs.project_memory, "Project memory")
                                .on_hover_text(
                                    "Facts about a project, used only in that project's chats",
                                )
                                .changed();
                            if !library.is_empty() {
                                ui.add_enabled_ui(prefs.project_memory, |ui| {
                                    ui.indent("memory-projects", |ui| {
                                        for (path, name) in &library {
                                            let mut on = !off.contains(path);
                                            ui.horizontal(|ui| {
                                                if ui.checkbox(&mut on, name).changed() {
                                                    commands.push(format!(
                                                        "/memory-project {}",
                                                        serde_json::to_string(&(path, on))
                                                            .expect("Serializable path")
                                                    ));
                                                }
                                                let count = memories
                                                    .iter()
                                                    .filter(|m| m.project.as_ref() == Some(path))
                                                    .count();
                                                if ui
                                                    .small_button(format!("{count} saved"))
                                                    .on_hover_text("See this project's memories")
                                                    .clicked()
                                                {
                                                    self.memory.filter = Some(path.clone());
                                                }
                                            });
                                        }
                                    });
                                });
                            }
                        });
                    });
                    ui.label(
                        Text::new(
                            "Models save short facts when you share something worth keeping, and \
                             each reply that saves one shows a note you can undo. Turning a memory \
                             off keeps what is saved but stops chats from using or adding to it. \
                             Memories are stored encrypted with your session and leave this \
                             computer only in requests to the model you chose.",
                        )
                        .size(13.)
                        .color(muted()),
                    );
                });
            ui.add_space(12.);
        }
        let mut groups: Vec<(Option<PathBuf>, Vec<&crate::memory::Memory>)> = vec![];
        for m in memories.iter().rev() {
            if filter.is_some() && m.project != filter {
                continue;
            }
            match groups.iter_mut().find(|(p, _)| *p == m.project) {
                Some((_, list)) => list.push(m),
                None => groups.push((m.project.clone(), vec![m])),
            }
        }
        groups.sort_by_key(|(p, _)| p.is_some());
        if groups.is_empty() {
            ui.weak("Nothing remembered yet.");
        }
        for (scope, list) in &groups {
            let paused = match scope {
                None => !(prefs.memory && prefs.personal_memory),
                Some(p) => !(prefs.memory && prefs.project_memory) || off.contains(p),
            };
            if filter.is_none() {
                let title = match scope {
                    None => "Personal".to_owned(),
                    Some(path) => format!("Project · {}", project_name(path)),
                };
                ui.horizontal(|ui| {
                    ui.label(Text::new(title).strong().color(muted()));
                    if paused {
                        ui.weak("· off");
                    }
                });
            } else if paused {
                ui.weak("Off: these are kept but not used.");
            }
            for m in list {
                let lit = self.memory.highlight.contains(&m.id);
                egui::Frame::new()
                    .fill(if lit { highlight() } else { raised() })
                    .stroke(egui::Stroke::new(
                        1_f32,
                        if lit { accent() } else { line() },
                    ))
                    .corner_radius(8)
                    .inner_margin(egui::Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        if let Some((id, text)) = &mut self.memory.editing
                            && *id == m.id
                        {
                            ui.add(
                                egui::TextEdit::multiline(text)
                                    .desired_rows(2)
                                    .desired_width(f32::INFINITY),
                            );
                            let (save, cancel) = ui
                                .horizontal(|ui| {
                                    (ui.button("Save").clicked(), ui.button("Cancel").clicked())
                                })
                                .inner;
                            if save {
                                commands.push(format!(
                                    "/memory-edit {}",
                                    serde_json::to_string(&(m.id, text.trim()))
                                        .expect("Serializable memory")
                                ));
                            }
                            if save || cancel {
                                self.memory.editing = None;
                            }
                            return;
                        }
                        ui.horizontal(|ui| {
                            let color = if paused { muted() } else { ink() };
                            ui.add(egui::Label::new(Text::new(&m.text).color(color)).wrap());
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if cross(ui, "Forget this") {
                                        commands.push(format!("/forget {}", m.id));
                                    }
                                    if ui.small_button("Edit").clicked() {
                                        self.memory.editing = Some((m.id, m.text.clone()));
                                    }
                                    let when = chrono::DateTime::from_timestamp(m.saved, 0)
                                        .map(|d| {
                                            d.with_timezone(&chrono::Local)
                                                .format("%b %-d")
                                                .to_string()
                                        })
                                        .unwrap_or_default();
                                    ui.weak(when);
                                },
                            );
                        });
                    });
            }
            ui.add_space(10.);
        }
        ui.add_space(6.);
        ui.label(Text::new("Add a memory").strong().color(muted()));
        let current = state.thread.project.clone();
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.memory.adding)
                    .hint_text("Something Spindle should remember")
                    .desired_width((ui.available_width() - 190.).max(160.)),
            );
            if filter.is_none() && current.is_some() {
                ui.checkbox(&mut self.memory.personal, "Personal");
            }
            if ui.button("Remember").clicked() && !self.memory.adding.trim().is_empty() {
                let text = std::mem::take(&mut self.memory.adding).trim().to_owned();
                commands.push(match (&filter, &current) {
                    (Some(path), _) => format!(
                        "/remember-in {}",
                        serde_json::to_string(&(path, &text)).expect("Serializable memory")
                    ),
                    (None, Some(_)) if !self.memory.personal => format!("/remember {text}"),
                    _ => format!("/remember-personal {text}"),
                });
            }
        });
        if filter.is_none() && current.is_some() {
            ui.weak("Without Personal, the memory belongs to the open conversation's project.");
        }
        if prefs_changed {
            commands.insert(
                0,
                format!(
                    "/preferences {}",
                    serde_json::to_string(&prefs).expect("Serializable preferences")
                ),
            );
        }
        for cmd in commands {
            self.send(cmd);
        }
    }
}

impl GitPane {
    /// The Git section of a project page: status, history and a confirmed commit.
    /// Returns true when the user asks for a review of the changes.
    pub(super) fn show(&mut self, ui: &mut egui::Ui, folder: &std::path::Path) -> bool {
        if self.folder != folder {
            *self = GitPane {
                folder: folder.to_owned(),
                ..Default::default()
            };
        }
        let mut review = false;
        if self.status.is_none() {
            self.status = Some(crate::git::status(folder).map_err(|e| e.to_string()));
        }
        ui.horizontal(|ui| {
            symbol(ui, Icon::Branch, muted());
            ui.label("Git");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("Refresh").clicked() {
                    self.status = None;
                    self.feedback.clear();
                }
            });
        });
        let status = match self.status.clone() {
            Some(Ok(s)) => s,
            Some(Err(e)) => {
                ui.label(Text::new(e).size(12.).color(muted()));
                return false;
            }
            None => return false,
        };
        if !status.repository {
            ui.label(
                Text::new("This folder is not a git repository.")
                    .size(12.)
                    .color(muted()),
            );
            if self.initializing {
                ui.horizontal(|ui| {
                    if ui.small_button("Create repository").clicked() {
                        self.feedback = match crate::git::init(folder) {
                            Ok(()) => "Repository created".into(),
                            Err(e) => e.to_string(),
                        };
                        self.initializing = false;
                        self.status = None;
                    }
                    if ui.small_button("Cancel").clicked() {
                        self.initializing = false;
                    }
                });
            } else if ui.small_button("Initialize…").clicked() {
                self.initializing = true;
            }
            return false;
        }
        let mut head = format!("On {}", status.branch);
        if !status.ahead_behind.is_empty() {
            head.push_str(&format!(" · {}", status.ahead_behind));
        }
        ui.label(Text::new(head).size(12.).color(muted()));
        if status.changes.is_empty() {
            ui.label(Text::new("No uncommitted changes").size(12.).color(muted()));
        } else {
            ui.label(
                Text::new(format!(
                    "{} uncommitted change{}",
                    status.changes.len(),
                    if status.changes.len() == 1 { "" } else { "s" }
                ))
                .size(12.),
            );
            egui::ScrollArea::vertical()
                .id_salt("git-changes")
                .max_height(120.)
                .show(ui, |ui| {
                    for change in &status.changes {
                        ui.horizontal(|ui| {
                            ui.label(Text::new(change.describe()).size(11.).color(accent()));
                            ui.add(
                                egui::Label::new(Text::new(&change.path).size(12.).color(ink()))
                                    .truncate(),
                            )
                            .on_hover_text(&change.path);
                        });
                    }
                });
            ui.horizontal(|ui| {
                if ui
                    .small_button("Review")
                    .on_hover_text("Ask the model to review the uncommitted changes")
                    .clicked()
                {
                    review = true;
                }
                if self.commit.is_none() && ui.small_button("Commit…").clicked() {
                    self.commit = Some(String::new());
                    self.confirm = false;
                }
            });
        }
        if let Some(message) = &mut self.commit {
            ui.add(
                egui::TextEdit::multiline(message)
                    .hint_text("Commit message")
                    .desired_rows(2)
                    .desired_width(f32::INFINITY),
            );
            let ready = !message.trim().is_empty();
            if self.confirm {
                ui.label(
                    Text::new(format!(
                        "Commit all {} changes on {}?",
                        status.changes.len(),
                        status.branch
                    ))
                    .size(12.)
                    .color(ink()),
                );
            }
            let mut done = None;
            ui.horizontal(|ui| {
                let label = if self.confirm {
                    "Confirm commit"
                } else {
                    "Commit"
                };
                if ui.add_enabled(ready, egui::Button::new(label)).clicked() {
                    if self.confirm {
                        done = Some(crate::git::commit(folder, message));
                    } else {
                        self.confirm = true;
                    }
                }
                if ui.small_button("Cancel").clicked() {
                    done = Some(Err(anyhow::anyhow!("")));
                }
            });
            match done {
                Some(Ok(summary)) => {
                    self.feedback = format!("Committed {summary}");
                    self.commit = None;
                    self.status = None;
                }
                Some(Err(e)) => {
                    self.feedback = e.to_string();
                    if self.feedback.is_empty() {
                        self.commit = None;
                    }
                }
                None => {}
            }
        }
        if !self.feedback.is_empty() {
            ui.label(Text::new(&self.feedback).size(12.).color(muted()));
        }
        if !status.log.is_empty() {
            egui::CollapsingHeader::new(Text::new("Recent commits").size(12.))
                .id_salt("git-log")
                .show(ui, |ui| {
                    for (hash, subject, when) in &status.log {
                        ui.horizontal(|ui| {
                            ui.label(Text::new(hash).monospace().size(11.).color(muted()));
                            ui.add(egui::Label::new(Text::new(subject).size(12.)).truncate())
                                .on_hover_text(format!("{subject} · {when}"));
                        });
                    }
                });
        }
        review
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Pos2};
    use std::collections::BTreeMap;

    fn run(app: &mut Desktop, ctx: &egui::Context, events: Vec<Event>) -> BTreeMap<String, Pos2> {
        run_at(app, ctx, events, egui::vec2(1280., 1200.))
    }

    fn run_at(
        app: &mut Desktop,
        ctx: &egui::Context,
        events: Vec<Event>,
        size: egui::Vec2,
    ) -> BTreeMap<String, Pos2> {
        label_positions(&draw_at(app, ctx, events, size)).into_iter().collect()
    }

    fn draw_at(
        app: &mut Desktop,
        ctx: &egui::Context,
        events: Vec<Event>,
        size: egui::Vec2,
    ) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, size)),
            events,
            ..Default::default()
        };
        let mut frame = eframe::Frame::_new_kittest();
        ctx.run(input, |ctx| eframe::App::update(app, ctx, &mut frame))
    }

    fn label_positions(output: &egui::FullOutput) -> Vec<(String, Pos2)> {
        fn collect(shape: &egui::Shape, labels: &mut Vec<(String, Pos2)>) {
            match shape {
                egui::Shape::Text(t) => {
                    labels.push((t.galley.text().into(), t.pos + t.galley.size() * 0.5));
                }
                egui::Shape::Vec(children) => children.iter().for_each(|c| collect(c, labels)),
                _ => {}
            }
        }
        let mut labels = Vec::new();
        for clipped in &output.shapes {
            collect(&clipped.shape, &mut labels);
        }
        labels
    }

    fn click(app: &mut Desktop, ctx: &egui::Context, pos: Pos2) -> BTreeMap<String, Pos2> {
        click_at_size(app, ctx, pos, egui::vec2(1280., 1200.))
    }

    fn click_at_size(app: &mut Desktop, ctx: &egui::Context, pos: Pos2, size: egui::Vec2) -> BTreeMap<String, Pos2> {
        for pressed in [true, false] {
            run_at(
                app,
                ctx,
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
                size,
            );
        }
        run_at(app, ctx, vec![], size)
    }

    #[test]
    fn recovery_opens_at_a_request_and_cancel_never_dispatches() {
        let ctx = egui::Context::default();
        ctx.style_mut(|s|s.animation_time=0.);
        let cc=eframe::CreationContext::_new_kittest(ctx.clone());
        let dir=tempfile::tempdir().unwrap();
        let (tx,mut commands)=tokio::sync::mpsc::unbounded_channel();
        let (_views,rx)=std::sync::mpsc::channel();
        let (_stream,preview)=tokio::sync::watch::channel(Default::default());
        let mut app=Desktop::new(&cc,dir.path().into(),tx,rx,preview,Accent::Blue);
        app.view.state.history.push(crate::ollama::Message::new("user","A request to recover"));
        app.view.state.history.push(crate::ollama::Message::new("assistant","Answer"));
        app.begin_recovery(None);
        assert!(app.has_detail_panel());
        run(&mut app,&ctx,vec![]);
        let labels=run(&mut app,&ctx,vec![]);
        assert!(labels.contains_key("Conversation only") && labels.contains_key("Tracked files only") && labels.contains_key("Both"));
        click(&mut app,&ctx,labels["Cancel"]);
        assert!(app.recovery.is_none());
        assert_eq!(app.view.state.history.len(),2);
        while let Ok(command)=commands.try_recv(){assert!(!command.starts_with("/recover "));}
    }

    #[test]
    fn provider_removal_card_confirms_only_the_selected_connection() {
        let ctx = egui::Context::default();
        ctx.style_mut(|s| s.animation_time = 0.);
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let dir = tempfile::tempdir().unwrap();
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        let (_views, rx) = std::sync::mpsc::channel();
        let (_stream, preview) = tokio::sync::watch::channel(Default::default());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        app.page = Page::Settings;
        app.view.state.preferences.ollama_on = false;
        app.view.state.providers.push(serde_json::from_value(serde_json::json!({
            "id": "p2", "name": "LM Studio", "base": "http://localhost:1234/v1",
            "protocol": "ChatCompletions", "models": []
        })).unwrap());
        run(&mut app, &ctx, vec![]);
        let cards = run(&mut app, &ctx, vec![]);
        let confirm = click(&mut app, &ctx, cards["Remove"]);
        let cards = click(&mut app, &ctx, confirm["Keep"]);
        assert!(!cards.contains_key("Remove connection"));
        let confirm = click(&mut app, &ctx, cards["Remove"]);
        click(&mut app, &ctx, confirm["Remove connection"]);
        let sent = std::iter::from_fn(|| commands.try_recv().ok())
            .filter(|c| c.starts_with("/disconnect")).collect::<Vec<_>>();
        assert_eq!(sent, ["/disconnect p2"]);
    }

    #[test]
    fn model_trust_button_opens_levels_beside_advanced() {
        let ctx = egui::Context::default();
        ctx.style_mut(|style| style.animation_time = 0.);
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let dir = tempfile::tempdir().unwrap();
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        let (_views, rx) = std::sync::mpsc::channel();
        let (_stream, preview) = tokio::sync::watch::channel(Default::default());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        app.page = Page::Settings;
        app.settings_nav.section = settings::Section::Models;
        app.view.models = vec!["example-model".into()];
        for width in [360., 1280.] {
            let size = egui::vec2(width, 1200.);
            run_at(&mut app, &ctx, vec![], size);
            let labels = run_at(&mut app, &ctx, vec![], size);
            let (trust, advanced) = (labels["Trust"], labels["Advanced"]);
            assert!(trust.x < advanced.x && advanced.x < width);
            assert!((trust.y - advanced.y).abs() < 2.);
        }
        let trust = run(&mut app, &ctx, vec![])["Trust"];
        let levels = click(&mut app, &ctx, trust);
        let _ = click(&mut app, &ctx, levels["Medium"]);
        assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|c| c == "/trust model example-model medium"));
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn computer_use_browser_card_manages_the_connected_browser() {
        let ctx = egui::Context::default();
        ctx.style_mut(|style| style.animation_time = 0.);
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let dir = tempfile::tempdir().unwrap();
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        let (_views, rx) = std::sync::mpsc::channel();
        let (_stream, preview) = tokio::sync::watch::channel(Default::default());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        app.page = Page::Settings;
        app.settings_nav.section = settings::Section::ComputerUse;
        app.view.state.preferences.app_control.enabled = true;
        app.view.browser_clients.push(crate::browser_native::BrowserClient {
            id: "sample".into(),
            browser: crate::browser::LinkBrowser::Edge,
            version: Some("0.5.4".into()),
            ready: true,
            has_tab: true,
            guided: true,
            managed: false,
            located: None,
        });
        app.view.browser_clients.push(crate::browser_native::BrowserClient {
            id: "sample-chrome".into(),
            browser: crate::browser::LinkBrowser::Chrome,
            version: Some(crate::browser_link::extension_version().into()),
            ready: true,
            has_tab: true,
            guided: true,
            managed: false,
            located: None,
        });
        let mut edge_manage = Pos2::ZERO;
        for width in [350., 1280.] {
            let size = egui::vec2(width, 1200.);
            run_at(&mut app, &ctx, vec![], size);
            let output = draw_at(&mut app, &ctx, vec![], size);
            let labels = label_positions(&output);
            let matching = |label: &str| -> Vec<Pos2> {
                labels.iter().filter_map(|(text, pos)| (text == label).then_some(*pos)).collect()
            };
            let edge = matching("Microsoft Edge")[0];
            let chrome = matching("Google Chrome")[0];
            let desktop = matching("Control desktop apps")[0];
            assert!(edge.y < chrome.y && chrome.y < desktop.y);
            let manage = matching("Manage");
            let switches = matching("On");
            let update = matching("Update")[0];
            assert_eq!(manage.len(), 3);
            assert_eq!(switches.len(), 3);
            assert!((update.y - manage[0].y).abs() < 2.);
            assert!(manage[0].x < update.x);
            for (button, switch) in manage.iter().zip(&switches) {
                assert!(button.x < switch.x);
                assert!((switch.x - switches[0].x).abs() < 1.);
                let card = output.shapes.iter().find_map(|painted| match &painted.shape {
                    egui::Shape::Rect(card)
                        if card.fill == panel()
                            && card.corner_radius == egui::CornerRadius::same(10)
                            && card.rect.contains(*switch) => Some(card.rect),
                    _ => None,
                }).expect("switch inside the card");
                assert!((44. ..=48.).contains(&(card.right() - switch.x)), "{card:?} at {width} with {switch:?}");
                assert!(card.right() <= width);
            }
            assert!(update.x < switches[0].x);
            edge_manage = manage[0];
        }
        let labels = click(&mut app, &ctx, edge_manage);
        assert!(labels.contains_key("Update Browser Link"));
        assert!(labels.contains_key("Back"));
        for text in ["Allow all", "Allowlist", "Blocklist", "Block all", "Saved model permissions"] {
            assert!(labels.contains_key(text), "missing {text}");
        }
        let labels = click(&mut app, &ctx, labels["Blocklist"]);
        assert!(commands.try_recv().is_ok_and(|command| command == "/browser-mode \"blocklist\""));
        click(&mut app, &ctx, labels["On"]);
        assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|sent| sent == "/browser-control edge off"));
    }

    #[test]
    fn built_in_browser_has_its_own_website_policy() {
        use crate::public_web::{Mode, Policy, Site};
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let dir = tempfile::tempdir().unwrap();
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        let (_views, rx) = std::sync::mpsc::channel();
        let (_stream, preview) = tokio::sync::watch::channel(Default::default());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        app.page = Page::Settings;
        app.settings_nav.section = settings::Section::ComputerUse;
        run(&mut app, &ctx, vec![]);
        let labels = run(&mut app, &ctx, vec![]);
        assert!(labels.contains_key("Built-in browser") && labels.contains_key("Public only"));
        let labels = click(&mut app, &ctx, labels["Access"]);
        for mode in ["Public only", "Allowlist", "Blocklist", "Allow all"] {
            assert!(labels.contains_key(mode), "Missing {mode}");
        }
        click(&mut app, &ctx, labels["Allowlist"]);
        let policy = |commands: &mut tokio::sync::mpsc::UnboundedReceiver<String>| {
            let command = commands.try_recv().unwrap();
            serde_json::from_str::<Policy>(command.strip_prefix("/web-access ").unwrap()).unwrap()
        };
        let mut selected = policy(&mut commands);
        assert_eq!(selected.mode, Mode::Allowlist);
        selected.allowlist.push(Site::parse("http://intranet.local:8080").unwrap());
        app.view.state.preferences.web_access = selected;
        let labels = run(&mut app, &ctx, vec![]);
        assert!(labels.contains_key("http://intranet.local:8080"));
        click(&mut app, &ctx, labels["Remove"]);
        assert!(policy(&mut commands).allowlist.is_empty());
        assert_eq!(app.view.state.preferences.browser_mode, crate::browser_link::Mode::default());
    }

    #[test]
    #[cfg(any(windows, target_os = "linux"))]
    fn app_control_management_exposes_workspace_permissions() {
        let ctx = egui::Context::default();
        ctx.style_mut(|style| style.animation_time = 0.);
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let dir = tempfile::tempdir().unwrap();
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        let (_views, rx) = std::sync::mpsc::channel();
        let (_stream, preview) = tokio::sync::watch::channel(Default::default());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        app.page = Page::Settings;
        app.settings_nav.section = settings::Section::ComputerUse;
        app.view.state.preferences.app_control.enabled = true;
        run(&mut app, &ctx, vec![]);
        let labels = run(&mut app, &ctx, vec![]);
        let edge = labels["Microsoft Edge"];
        let chrome = labels["Google Chrome"];
        let desktop = labels["Control desktop apps"];
        assert!(edge.y < chrome.y && chrome.y < desktop.y);
        let labels = click(&mut app, &ctx, labels["Manage"]);
        assert!(labels.contains_key("Back") && labels.contains_key("Revoke access"));
        assert!(!labels.contains_key("Google Chrome"));
        click(&mut app, &ctx, labels["Click in an approved window"]);
        assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|sent| sent == "/desktop-access [\"click\",false]"));
    }

    #[test]
    fn connector_cards_keep_sign_in_inline_and_plugin_find_opens_chat() {
        let ctx = egui::Context::default();
        ctx.style_mut(|style| style.animation_time = 0.);
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let dir = tempfile::tempdir().unwrap();
        let (tx, _commands) = tokio::sync::mpsc::unbounded_channel();
        let (_views, rx) = std::sync::mpsc::channel();
        let (_stream, preview) = tokio::sync::watch::channel(Default::default());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        app.page = Page::Settings;
        app.settings_nav.section = settings::Section::Connectors;
        app.connector_setup.github_error = Some(anyhow::anyhow!("GitHub is offline"));
        let mut obsidian_action = Pos2::ZERO;
        for width in [350., 1280.] {
            let size = egui::vec2(width, 1200.);
            run_at(&mut app, &ctx, vec![], size);
            let mut labels = label_positions(&draw_at(&mut app, &ctx, vec![], size));
            if !labels.iter().any(|(name, _)| name == "Obsidian") {
                let scroll = |dy| vec![
                    Event::PointerMoved(Pos2::new(width - 40., 700.)),
                    Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0., dy), modifiers: Default::default() }
                ];
                for _ in 0..8 {
                    labels.extend(label_positions(&draw_at(&mut app, &ctx, scroll(-180.), size)));
                }
                for _ in 0..8 {
                    run_at(&mut app, &ctx, scroll(180.), size);
                }
            }
            for title in ["OneDrive", "GitHub", "Gmail", "Google Drive", "Dropbox", "Box", "Outlook", "Obsidian"] {
                assert!(labels.iter().any(|(name, _)| name == title), "missing {title}");
            }
            let actions: Vec<_> = labels.iter()
                .filter_map(|(name, pos)| matches!(name.as_str(), "Connect" | "Manage" | "Retry" | "Sign in" | "Set up").then_some(*pos))
                .collect();
            let one_drive = labels.iter().find(|(name, _)| name == "OneDrive").unwrap().1;
            assert!(actions.iter().all(|pos| pos.x > one_drive.x && pos.x < width));
            for removed in ["Access token", "Details", "Check for updates"] {
                assert!(!labels.iter().any(|(name, _)| name == removed));
            }
            // Registering Spindle with providers is its own section, apart from signing in.
            assert!(labels.iter().any(|(name, _)| name == "Publisher setup"));
            obsidian_action = *actions.last().unwrap();
        }
        let labels = click(&mut app, &ctx, obsidian_action);
        assert!(labels.contains_key("Back") && labels.contains_key("Obsidian") && !labels.contains_key("OneDrive"));
        let labels = click(&mut app, &ctx, labels["Back"]);
        assert!(labels.contains_key("Obsidian"));
        let labels = click(&mut app, &ctx, labels["Plugins"]);
        assert!(labels.contains_key("Tool discovery") && labels.contains_key("Installed tools"));
        click(&mut app, &ctx, labels["Find"]);
        assert!(app.page == Page::Chat && app.draft == "Find an external tool for ");
    }

    #[test]
    fn connector_cards_sign_in_without_sending_users_to_registration() {
        use crate::connectors::{Service, SignInBlocker};
        let ctx = egui::Context::default();
        ctx.style_mut(|style| style.animation_time = 0.);
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let dir = tempfile::tempdir().unwrap();
        let (tx, _commands) = tokio::sync::mpsc::unbounded_channel();
        let (_views, rx) = std::sync::mpsc::channel();
        let (_stream, preview) = tokio::sync::watch::channel(Default::default());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        app.page = Page::Settings;
        app.settings_nav.section = settings::Section::Connectors;
        app.connector_setup.github_error = Some(crate::connectors::GitHubSetup::Missing.into());
        let size = egui::vec2(1280., 1600.);
        run_at(&mut app, &ctx, vec![], size);
        for service in Service::ALL {
            let labels = label_positions(&draw_at(&mut app, &ctx, vec![], size));
            let title_y = labels.iter().find(|(text, _)| text == service.label()).unwrap().1.y;
            let row = |label: &str| labels.iter().find(|(text, pos)| text == label && (pos.y - title_y).abs() < 24.);
            if service != Service::GitHub {
                // Signing in never opens a developer console; publisher setup is separate.
                assert!(row("Set up").is_none(), "{}", service.label());
                if service.sign_in_blocker().is_none() { assert!(row("Sign in").is_some(), "{}", service.label()); }
                continue;
            }
            if service.sign_in_blocker() != Some(SignInBlocker::PublisherSetup) {
                continue;
            }
            let pos = row("Set up").expect(service.label()).1;
            assert!(row("Sign in").is_none());
            let mut targets = Vec::new();
            for pressed in [true, false] {
                let output = draw_at(&mut app, &ctx, vec![Event::PointerMoved(pos),
                    Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }], size);
                for command in output.platform_output.commands {
                    if let egui::OutputCommand::OpenUrl(url) = command { targets.push(url.url); }
                }
            }
            assert_eq!(targets, [service.registration_url()], "{}", service.label());
        }
        if Service::GitHub.sign_in_blocker().is_some() {
            app.connector_setup.github_error = Some(crate::connectors::GitHubSetup::Private.into());
            let labels = label_positions(&draw_at(&mut app, &ctx, vec![], size));
            let pos = labels.iter().find(|(name, _)| name == "Visibility").unwrap().1;
            let mut targets = Vec::new();
            for pressed in [true, false] {
                let output = draw_at(&mut app, &ctx, vec![Event::PointerMoved(pos),
                    Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }], size);
                for command in output.platform_output.commands {
                    if let egui::OutputCommand::OpenUrl(url) = command { targets.push(url.url); }
                }
            }
            assert_eq!(targets, ["https://github.com/settings/apps/spindle-connector/advanced"]);
        }
    }

    #[test]
    fn blank_browser_offers_the_requested_website_in_the_chat() {
        let ctx = egui::Context::default();
        ctx.style_mut(|style| style.animation_time = 0.);
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let dir = tempfile::tempdir().unwrap();
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        let (_views, rx) = std::sync::mpsc::channel();
        let (_stream, preview) = tokio::sync::watch::channel(Default::default());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        app.page = Page::Chat;
        let chat = app.view.state.chat_id;
        app.view.state.browser_reads.insert(chat, crate::state::BrowserRead {
            id: 9, destination: Some(reqwest::Url::parse("https://example.com/cart").unwrap()),
            approved_origin: None, locating: None, model: "Example model".into(), steps: 0, read_only_chat: true,
            call: crate::tools::extract(crate::engine::BROWSER_TOOL_EXAMPLE).1.unwrap().unwrap(),
        });
        app.view.browser_clients.push(crate::browser_native::BrowserClient {
            id: "sample".into(), browser: crate::browser::LinkBrowser::Edge, version: None, ready: true, guided: true, has_tab: false, managed: false, located: None,
        });
        run(&mut app, &ctx, vec![]);
        let labels = run(&mut app, &ctx, vec![]);
        assert!(labels.contains_key("Update Browser Link to continue"));
        assert!(labels.contains_key("Update Browser Link for Microsoft Edge"));
        assert!(!labels.contains_key("Allow this site"));
        app.view.browser_clients[0].version = Some(crate::browser_link::extension_version().into());
        let labels = run(&mut app, &ctx, vec![]);
        assert!(labels.contains_key("https://example.com"));
        assert!(!labels.contains_key("Set up Browser Link"));
        click(&mut app, &ctx, labels["Allow this site"]);
        let expected = format!("/browser-site read-site {chat} 9 https://example.com");
        assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|sent| sent == expected));
        // A connection left behind by an older Spindle browser does not
        // replace the regular-browser setup or trigger a site approval.
        app.view.browser_clients[0].managed = true;
        let labels = run(&mut app, &ctx, vec![]);
        assert!(labels.contains_key("Connect your regular browser"));
        assert!(!labels.contains_key("Allow all"));
        assert!(!labels.contains_key("Open Spindle browser"));
        click(&mut app, &ctx, labels["Cancel"]);
        let expected = format!("/browser-site read-deny {chat} 9");
        assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|sent| sent == expected));
    }

    #[test]
    fn browser_access_choices_stay_in_the_requesting_chat() {
        let ctx = egui::Context::default();
        ctx.style_mut(|s| s.animation_time = 0.);
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let dir = tempfile::tempdir().unwrap();
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        let (_views, rx) = std::sync::mpsc::channel();
        let (_stream, preview) = tokio::sync::watch::channel(Default::default());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        app.page = Page::Chat;
        let chat = app.view.state.chat_id;
        let site = "https://example.com";
        app.view.browser_pairing = Some((chat, false));
        app.view.browser_tab_origin = Some(site.into());
        app.view.browser_site_request = Some(site.into());
        run(&mut app, &ctx, vec![]);
        for (label, choice) in [("Allow this site", "site"), ("Allow all", "all"), ("Deny", "deny")] {
            let labels = run(&mut app, &ctx, vec![]);
            assert!(labels.contains_key(site));
            click(&mut app, &ctx, labels[label]);
            let command = format!("/browser-site {choice} {chat} {site}");
            assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|sent| sent == command));
        }
        app.view.state.chat_id += 1;
        let labels = run(&mut app, &ctx, vec![]);
        assert!(!labels.contains_key("Allow this site"));
    }

    #[test]
    fn approvals_and_tool_results_render_in_the_conversation() {
        let ctx = egui::Context::default();
        ctx.style_mut(|s| s.animation_time = 0.);
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let dir = tempfile::tempdir().unwrap();
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        let (_views, rx) = std::sync::mpsc::channel();
        let (_stream, preview) = tokio::sync::watch::channel(Default::default());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        let state = &mut app.view.state;
        state.history = vec![
            crate::ollama::Message::new("user", "Fix it"),
            crate::ollama::Message::new("assistant", "Checking."),
            crate::ollama::Message::new(
                "user",
                "Tool result c1 · Read src/a.py\nsrc/a.py · lines 1-2 of 2 · hash abc\n    1  def f(x):",
            ),
            crate::ollama::Message::new("assistant", ""),
        ].into();
        state.thread.tool_results.insert(2);
        state.thread.turns.insert(
            1,
            crate::state::Turn {
                tool: Some(crate::state::ToolNote {
                    summary: "Read src/a.py".into(),
                    status: "Done".into(),
                }),
                ..Default::default()
            },
        );
        let root = dir.path().to_owned();
        state.requests.push(crate::state::Pending {
            level: String::new(), permit: None, raise: None,
            rewrite_base: None,
            remote:None,
            chat_read_only: false,
            id: 4,
            chat: state.chat_id,
            project: Some(root.clone()),
            root: root.clone(),
            call: crate::tools::Envelope {
                v: 1,
                id: "c2".into(),
                call: crate::tools::Call::Patch {
                    path: "src/a.py".into(),
                    find: "x < 10".into(),
                    replace: "x <= 10".into(),
                    hash: "abc".into(),
                },
            },
            risk: crate::policy::Risk::Write,
            target: root.join("src/a.py"),
            model: "one".into(),
            trust: crate::policy::Trust::Standard,
            steps: 1,
            created: 0,
            permission_row: None,
            sandbox_prerequisite: None,
            approved: false,
            reason: String::new(),
            preview: String::new(),
        });
        app.page = Page::Chat;
        run(&mut app, &ctx, vec![]);
        let labels = run(&mut app, &ctx, vec![]);
        let attention = click(&mut app, &ctx, labels["Needs attention · 1"]);
        assert!(app.page == Page::Attention && attention.contains_key("Tool approval"));
        click(&mut app, &ctx, attention["Review in conversation"]);
        assert_eq!(commands.try_recv().unwrap(), format!("/open {}", app.view.state.chat_id));
        assert!(app.page == Page::Chat);
        let labels = run(&mut app, &ctx, vec![]);
        // Tool steps start folded into one line.
        let folded = "Worked · 1 step · Read src/a.py";
        assert!(labels.contains_key(folded), "{:?}", labels.keys());
        assert!(!labels.contains_key("Read src/a.py · Done"));
        click(&mut app, &ctx, labels[folded]);
        let labels = run(&mut app, &ctx, vec![]);
        assert!(labels.contains_key("Worked · 1 step · Read src/a.py"));
        for text in [
            "Read src/a.py · Done",
            "Edit src/a.py",
            "- x < 10\n+ x <= 10",
            "Allow once",
            "Allow for this project",
            "Deny",
        ] {
            assert!(
                labels.contains_key(text),
                "missing {text:?} in {:?}",
                labels.keys()
            );
        }
        assert!(
            !labels.contains_key("Response"),
            "results start collapsed"
        );
        click(&mut app, &ctx, labels["Allow for this conversation"]);
        let sent: Vec<String> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
        assert_eq!(sent, vec!["/approve 4 conversation".to_owned()]);
    }

    #[test]
    fn chat_question_buttons_send_data_and_accept_a_typed_answer() {
        let ctx = egui::Context::default();
        ctx.style_mut(|s| s.animation_time = 0.);
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let dir = tempfile::tempdir().unwrap();
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        let (_views, rx) = std::sync::mpsc::channel();
        let (_stream, preview) = tokio::sync::watch::channel(Default::default());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        app.page = Page::Chat;
        let chat = app.view.state.chat_id;
        app.view.state.history = vec![crate::ollama::Message::new("user", "Ask a helper"),
            crate::ollama::Message::new("assistant", "Which model should I use?")].into();
        app.view.state.thread.questions.push(crate::state::ChatQuestion { id: 19, row: 1,
            prompt: "Which model?".into(), choices: vec!["Sol".into(),"2) Luna".into()], model: "lead".into() });
        run(&mut app, &ctx, vec![]);
        let labels = run(&mut app, &ctx, vec![]);
        assert!(labels["1. Sol"].y < labels["2. Luna"].y);
        click(&mut app, &ctx, labels["2. Luna"]);
        assert_eq!(commands.try_recv().unwrap(), format!("/answer-question {chat} 19 1"));
        let labels = run(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, labels["Choice number or your own answer"]);
        run(&mut app, &ctx, vec![Event::Text("2".into())]);
        let labels = run(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, labels["Send answer"]);
        assert_eq!(commands.try_recv().unwrap(), format!(r#"/answer-question {chat} 19 "2""#));
        // Simulate the next open question with its own draft.
        app.view.state.thread.questions[0].id = 20;
        app.view.state.thread.questions[0].choices.clear();
        let labels = run(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, labels["Your answer"]);
        run(&mut app, &ctx, vec![Event::Text("Another model".into())]);
        let labels = run(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, labels["Send answer"]);
        assert_eq!(commands.try_recv().unwrap(), format!(r#"/answer-question {chat} 20 "Another model""#));
        let long = "Use the smaller model to review all the draft edits and check the final output before publishing";
        app.view.state.thread.questions[0].choices = ["Sol", "Luna", "Both", long].map(str::to_owned).to_vec();
        let phone = egui::vec2(320., 760.);
        draw_at(&mut app, &ctx, vec![], phone);
        let drawn = draw_at(&mut app, &ctx, vec![], phone);
        let labels: BTreeMap<_, _> = label_positions(&drawn).into_iter().collect();
        let last = format!("4. {long}");
        assert!(labels.contains_key("1. Sol") && labels.contains_key(&last), "Phone chat labels: {:?}", labels.keys());
        assert!(labels["1. Sol"].y < labels["2. Luna"].y && labels["2. Luna"].y < labels["3. Both"].y
            && labels["3. Both"].y < labels[&last].y);
        assert!(drawn.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t)
            if t.galley.text() == last && t.galley.rows.len() > 1 && !t.galley.elided)));
    }

    #[test]
    fn delegation_offers_one_time_or_saved_trust_in_chat() {
        let ctx = egui::Context::default();
        ctx.style_mut(|s| s.animation_time = 0.);
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let dir = tempfile::tempdir().unwrap();
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        let (_views, rx) = std::sync::mpsc::channel();
        let (_stream, preview) = tokio::sync::watch::channel(Default::default());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        app.page = Page::Chat;
        let state = &mut app.view.state;
        state.history = vec![crate::ollama::Message::new("user", "Ask a subagent"),
            crate::ollama::Message::new("assistant", "")].into();
        state.requests.push(crate::state::Pending {
            id: 42, chat: state.chat_id, model: "lead".into(), project: None,
            root: dir.path().into(), target: dir.path().into(), level: "Low".into(),
            permit: Some(crate::trust::Permit::Deny), raise: Some("medium".into()),
            trust: crate::policy::Trust::Restricted, risk: crate::policy::Risk::Read,
            call: crate::tools::Envelope { v: 1, id: "c".into(), call: crate::tools::Call::CallModel {
                model: "other".into(), cli_model: None, assignment: "Write hello world".into(), trust: None, workers: vec![],
                helper: None, accept: None, source: None, resume: false,
            } },
            preview: "Helper: other\n\nWrite hello world".into(), reason: String::new(),
            rewrite_base: None, remote: None, chat_read_only: false, steps: 0, created: 0,
            permission_row: None, sandbox_prerequisite: None, approved: false,
        });
        run(&mut app, &ctx, vec![]);
        for (label, command) in [("Allow once", "/approve 42 once"), ("Set model trust to Medium", "/approve 42 model-trust"), ("Deny", "/deny 42")] {
            let labels = run(&mut app, &ctx, vec![]);
            assert!(!labels.contains_key("Allow for this project"));
            click(&mut app, &ctx, labels[label]);
            assert_eq!(commands.try_recv().unwrap(), command);
        }
    }

    #[test]
    fn a_setup_request_reads_as_an_offer() {
        let ctx = egui::Context::default();
        ctx.style_mut(|s| s.animation_time = 0.);
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let dir = tempfile::tempdir().unwrap();
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        let (_views, rx) = std::sync::mpsc::channel();
        let (_stream, preview) = tokio::sync::watch::channel(Default::default());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        let chat = app.view.state.chat_id;
        app.view.state.history = vec![
            crate::ollama::Message::new("user", "Make a docx"),
            crate::ollama::Message::new("assistant", ""),
        ].into();
        app.view.state.requests.push(crate::state::Pending {
            level: String::new(), permit: None, raise: None,
            rewrite_base: None,
            remote:None,
            chat_read_only: false,
            id: 2,
            chat,
            project: None,
            root: dir.path().into(),
            call: crate::tools::Envelope {
                v: 1,
                id: "s1".into(),
                call: crate::tools::Call::Setup {},
            },
            risk: crate::policy::Risk::Install,
            target: dir.path().into(),
            model: "small:7b".into(),
            trust: crate::policy::Trust::Restricted,
            steps: 0,
            created: 0,
            permission_row: None,
            sandbox_prerequisite: None,
            approved: false,
            reason: String::new(),
            preview: "Downloads Python".into(),
        });
        app.page = Page::Chat;
        run(&mut app, &ctx, vec![]);
        let labels = run(&mut app, &ctx, vec![]);
        for text in ["Set up the sandbox", "Not now", "Downloads Python"] {
            assert!(
                labels.contains_key(text),
                "missing {text:?} in {:?}",
                labels.keys()
            );
        }
        click(&mut app, &ctx, labels["Set up the sandbox"]);
        let sent: Vec<String> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
        assert_eq!(sent, vec!["/approve 2 once".to_owned()]);
    }

    #[test]
    fn sidebar_has_no_mode_switch_and_keeps_the_draft() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let dir = tempfile::tempdir().unwrap();
        let (tx, _commands) = tokio::sync::mpsc::unbounded_channel();
        let (_views, rx) = std::sync::mpsc::channel();
        let (_stream, preview) = tokio::sync::watch::channel(Default::default());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        app.page = Page::Chat;
        app.draft = "a moonlit lake".into();
        run(&mut app, &ctx, vec![]);
        let labels = run(&mut app, &ctx, vec![]);
        assert!(!labels.contains_key("Make image"));
        assert!(!labels.contains_key("Cowork"));
        assert!(sidebar::target(&ctx, "Collapse sidebar (Ctrl+B)").bottom()
            <= sidebar::target(&ctx, "Chats").top());
        assert!(!labels.contains_key("Skill library"));
        assert_eq!(app.draft, "a moonlit lake");
    }

    #[test]
    fn context_tab_filters_and_expands_the_request_while_nerd_stats_are_off() {
        let ctx = egui::Context::default();
        ctx.style_mut(|s| s.animation_time = 0.);
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let dir = tempfile::tempdir().unwrap();
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let (_views, rx) = std::sync::mpsc::channel();
        let (_, preview) = tokio::sync::watch::channel(Default::default());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        app.page = Page::Chat;
        app.reader.open = true;
        let file = "Tool result r · Read game.js\ngame.js · lines 4-4 of 8 · hash abc\n4  return 135;";
        app.view.prompt_context = Some(std::sync::Arc::new(crate::compaction::PromptSnapshot::capture(
            9, 3, "fixture", Some(8192), &[crate::ollama::Message::new("system", "Fixture instructions"), crate::ollama::Message::new("user", file)])));
        // The side panel's tabs are icons: choose Context directly.
        app.reader.tab = side_tabs::Tab::Context;
        run(&mut app, &ctx, vec![]);
        let labels = run(&mut app, &ctx, vec![]);
        assert!(labels.contains_key("Model context"));
        let labels = click(&mut app, &ctx, labels["File excerpts only"]);
        assert!(!labels.keys().any(|s| s.contains("Fixture instructions")));
        let key = labels.keys().find(|s| s.contains("lines 4-4")).unwrap();
        let labels = click(&mut app, &ctx, labels[key]);
        assert!(labels.keys().any(|s| s.contains("return 135;")));
    }

    #[test]
    fn public_browser_opens_the_side_panel_while_loading() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let dir = tempfile::tempdir().unwrap();
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let (views, rx) = std::sync::mpsc::channel();
        let (_, preview) = tokio::sync::watch::channel(Default::default());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        let mut view = app.view.clone();
        view.browser_panel = Some(crate::execution::BrowserPanel {
            chat: view.state.chat_id,
            address: "https://example.com/".into(),
            activity: crate::execution::BrowserActivity::Opening,
        });
        views.send(view).unwrap();
        let labels = run(&mut app, &ctx, vec![]);
        assert!(app.reader.open);
        assert!(app.reader.tab == side_tabs::Tab::Browser);
        assert!(labels.contains_key("Spindle is opening this page…"));
    }

    #[test]
    fn turning_off_nerd_stats_reclaims_the_composer_footer() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let dir = tempfile::tempdir().unwrap();
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let (_, rx) = std::sync::mpsc::channel();
        let (_, preview) = tokio::sync::watch::channel(Default::default());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        app.draft = "Composer layout test".into();
        app.view.state.preferences.nerd_stats = true;
        run(&mut app, &ctx, vec![]);
        let with_stats = run(&mut app, &ctx, vec![]);
        assert!(with_stats.keys().any(|label| label.starts_with("Context ")));
        app.view.state.preferences.nerd_stats = false;
        run(&mut app, &ctx, vec![]);
        let compact = run(&mut app, &ctx, vec![]);
        assert!(!compact.keys().any(|label| label.starts_with("Context ")));
        assert!(compact["Composer layout test"].y > with_stats["Composer layout test"].y);
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn run_in_opens_only_the_chosen_local_session_and_does_not_send() {
        use crate::libraries::{Index, Line, Session};
        let dir = tempfile::tempdir().unwrap();
        for (kind, name) in [("codex", "Codex"), ("claude-code", "Claude Code"), ("opencode", "OpenCode")] {
            let ctx = egui::Context::default();
            ctx.style_mut(|s| s.animation_time = 0.);
            let cc = eframe::CreationContext::_new_kittest(ctx.clone());
            let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
            let (_views, rx) = std::sync::mpsc::channel();
            let (_stream, preview) = tokio::sync::watch::channel(Default::default());
            let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
            app.draft = "Review the atlas".into();
            let mut index = Index::default();
            for (key, remote, archived) in [("Local", false, false), ("Remote", true, false), ("Old", false, true)] {
                index.entries.insert(key.into(), Session {
                    key: key.into(), kind: kind.into(), project: "Atlas".into(), title: key.into(),
                    host: if remote { "Laptop".into() } else { String::new() },
                    revision: "rev".into(), archived,
                    lines: std::sync::Arc::new(vec![Line {role:"user".into(), content:"Plan the route".into()}]),
                    ..Default::default()
                });
            }
            app.view.state.libraries.index = std::sync::Arc::new(index);
            app.view.state.libraries.enabled.insert(kind.into());
            run(&mut app, &ctx, vec![]);
            let page = run(&mut app, &ctx, vec![]);
            let apps = click(&mut app, &ctx, page["Run in · Spindle"]);
            let off = click(&mut app, &ctx, apps[name]);
            assert!(!off.contains_key("Local · Atlas"));
            assert!(off.contains_key(&format!("Connected send for {name} · Experimental")));
            app.view.state.libraries.connected_send.insert(kind.into());
            // Let the floating menu grow to fit the newly visible destination list.
            run(&mut app, &ctx, vec![]);
            let choices = run(&mut app, &ctx, vec![]);
            assert!(choices.contains_key("Local · Atlas"), "{name}: {:?}", choices.keys());
            assert!(!choices.contains_key("Remote · Atlas"));
            assert!(!choices.contains_key("Old · Atlas"));
            click(&mut app, &ctx, choices["Local · Atlas"]);
            assert_eq!(app.page, Page::Connected);
            let destination = run(&mut app, &ctx, vec![]);
            assert!(destination.contains_key("Review the atlas"));
            assert!(destination.contains_key(&format!("Send via {name}")), "{name}: {:?}", destination.keys());
            assert_eq!(app.draft, "Review the atlas");
            let mut controller = crate::libraries::Controller::default();
            let mut opened = 0;
            while let Ok(cmd) = commands.try_recv() {
                if let Some(ticket) = cmd.strip_prefix("/library ") {
                    controller.command(&mut app.view.state, ticket, &[]).unwrap();
                    opened += 1;
                }
            }
            assert_eq!(opened, 1);
            assert!(app.view.state.libraries.sending.is_none());
        }
    }

    #[test]
    fn run_on_picks_a_device_inline_and_keeps_advanced_routes_in_settings() {
        use crate::sync::{adapter::SyncState, placement::Selection, space::Space};
        let ctx = egui::Context::default();
        ctx.style_mut(|s| s.animation_time = 0.);
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let dir = tempfile::tempdir().unwrap();
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        let (_views, rx) = std::sync::mpsc::channel();
        let (_stream, preview) = tokio::sync::watch::channel(Default::default());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        app.draft = "Build a release".into();
        run(&mut app, &ctx, vec![]);
        let labels = run(&mut app, &ctx, vec![]);
        let local = if cfg!(target_os = "android") { "This device" } else { "This computer" };
        let button = format!("Run on · {local}");
        let menu = click(&mut app, &ctx, labels[&button]);
        assert!(menu.contains_key(local) && menu.contains_key("Run on"));
        assert!(!menu.contains_key("Default device") && !menu.contains_key("Manage paired devices"));
        app.go_back(&ctx);
        assert!(commands.try_recv().is_err());

        let space = Space::create("Source", None).unwrap();
        let mut sync = SyncState::new(space.id);
        for (id, platform) in [("laptop", "linux"), ("paused", "windows"), ("other", "macos")] {
            sync.remote.platforms.insert(id.into(), platform.into());
        }
        app.view.sync_devices = [("laptop", "My laptop", false, false), ("paused", "Paused PC", false, false),
            ("other", "My Mac", false, false), ("self", "This phone", true, false), ("old", "Removed", false, true)]
            .map(|(id, name, me, removed)| (id.into(), name.into(), me, removed)).to_vec();
        sync.remote.platforms.insert(sync.identity.device.id.clone(), "windows".into());
        sync.device_rules.entry("paused".into()).or_default().paused = true;
        app.view.state.space = Some(sync);
        app.send("/run-on");
        run(&mut app, &ctx, vec![]);
        let menu = run(&mut app, &ctx, vec![]);
        let laptop = "My laptop";
        assert!(menu.contains_key(local) && menu.contains_key(laptop));
        assert!(menu.contains_key("My Mac") && !menu.contains_key("Removed") && !menu.contains_key("This phone"));
        click(&mut app, &ctx, menu["Paused PC"]);
        assert!(commands.try_recv().is_err());
        click(&mut app, &ctx, menu[laptop]);
        let selected = commands.try_recv().unwrap();
        serde_json::from_str::<Selection>(selected.strip_prefix("/run-on ").unwrap()).unwrap().apply(&mut app.view.state).unwrap();
        assert_eq!(app.view.state.placement.host(app.view.state.chat_id), Some("laptop"));
        assert!(settings::ComposerMenu::current(&ctx).is_none() && app.page == Page::Chat);
        let labels = run(&mut app, &ctx, vec![]);
        assert!(labels.contains_key(&format!("Run on · {laptop}")));
        assert_eq!(app.draft, "Build a release");

        // The chat selector and the compact tools shortcut open the same device list.
        for size in [egui::vec2(300., 350.), egui::vec2(360., 640.), egui::vec2(940., 720.)] {
            let open_devices = |app: &mut Desktop| {
                let picker = egui::Id::new("run-on-hit-target");
                ctx.data_mut(|data| data.remove::<egui::Rect>(picker));
                run_at(app, &ctx, vec![], size);
                run_at(app, &ctx, vec![], size);
                let button = ctx.data(|data| data.get_temp::<egui::Rect>(picker)).unwrap();
                assert!(button.top() >= 50. && button.bottom() <= 130., "{button:?}");
                assert!(button.left() >= 0. && button.right() <= size.x && button.width() >= 34.);
                let menu = if size.x == 360. {
                    let plus = ctx.data(|data| data.get_temp::<egui::Rect>(egui::Id::new("composer-tools-hit-target"))).unwrap();
                    let tools = click_at_size(app, &ctx, plus.center(), size);
                    click_at_size(app, &ctx, tools["Run on"], size);
                    run_at(app, &ctx, vec![], size)
                } else {
                    click_at_size(app, &ctx, button.center(), size)
                };
                assert!(menu["Run on"].y > button.bottom());
                assert!(menu[local].y > menu["Run on"].y + 20., "first device overlaps title");
                assert!(menu[laptop].y > menu[local].y + 20.);
                menu
            };
            let menu = open_devices(&mut app);
            assert!(app.page == Page::Chat);
            assert!(egui::Rect::from_min_size(Pos2::ZERO, size).contains(menu[local]));
            assert!(menu.contains_key(laptop) && !menu.contains_key("Default device"));
            click_at_size(&mut app, &ctx, menu[local], size);
            let selected = commands.try_recv().unwrap();
            serde_json::from_str::<Selection>(selected.strip_prefix("/run-on ").unwrap()).unwrap().apply(&mut app.view.state).unwrap();
            assert_eq!(app.view.state.placement.host(app.view.state.chat_id), None);
            assert!(settings::ComposerMenu::current(&ctx).is_none() && app.page == Page::Chat);

            let menu = open_devices(&mut app);
            click_at_size(&mut app, &ctx, menu[laptop], size);
            let selected = commands.try_recv().unwrap();
            serde_json::from_str::<Selection>(selected.strip_prefix("/run-on ").unwrap()).unwrap().apply(&mut app.view.state).unwrap();
            assert_eq!(app.view.state.placement.host(app.view.state.chat_id), Some("laptop"));
            assert_eq!(app.draft, "Build a release");
        }

        app.submit_chat(submission::Intent::Send);
        let first = commands.try_recv().unwrap();
        assert!(first.contains("/on-host") && first.contains("Build a release") && first.contains("laptop"));
        assert!(app.view.state.queue.is_empty());
        app.reject_all_submissions();
        assert_eq!(app.draft, "Build a release");
        app.open_settings();
        app.settings_nav.section = settings::Section::Sync;
        run(&mut app, &ctx, vec![]);
        let labels = run(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, labels["Remote execution"]);
        let mut settings = run(&mut app, &ctx, vec![]);
        // The route controls can span more than one viewport in Sync settings.
        for _ in 0..8 {
            settings.extend(run(&mut app, &ctx, vec![
                Event::PointerMoved(egui::pos2(700., 620.)),
                Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0., 180.), modifiers: Default::default() },
            ]));
        }
        for text in ["Default device", "Native builds and smoke tests", "Python scripts", "Installed tools", "Android APK builds"] {
            assert!(settings.contains_key(text), "missing execution control {text}");
        }
    }

    #[test]
    fn sandbox_changes_and_settings_show_their_state() {
        let ctx = egui::Context::default();
        ctx.style_mut(|s| s.animation_time = 0.);
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let dir = tempfile::tempdir().unwrap();
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        let (_views, rx) = std::sync::mpsc::channel();
        let (_stream, preview) = tokio::sync::watch::channel(Default::default());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        app.view.state.thread.sandbox_changes =
            vec!["changed calc.py".into(), "new report.docx".into()];
        app.view.job = Some("Run the tests".into());
        app.view.job_chat = Some(app.view.state.chat_id);
        app.page = Page::Chat;
        run(&mut app, &ctx, vec![]);
        let running = run(&mut app, &ctx, vec![]);
        assert!(running.contains_key("Run the tests…"));
        assert!(!running.contains_key("Review and apply…"));
        app.view.job = None;
        let labels = run(&mut app, &ctx, vec![]);
        assert!(
            labels.contains_key("2 changes in the sandbox copy, not yet in the project"),
            "{:?}",
            labels.keys()
        );
        click(&mut app, &ctx, labels["Review and apply…"]);
        let sent: Vec<String> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
        assert_eq!(sent, vec!["/apply".to_owned()]);
        app.view.state.sandbox = Some(crate::sandbox::Report {
            backend: "bubblewrap (/usr/bin/bwrap)".into(),
            checks: vec![crate::sandbox::Check {
                name: "No network".into(),
                passed: false,
                detail: "allowed".into(),
            }],
            problem: "Some checks failed, so running code stays off.".into(),
            ..Default::default()
        });
        app.settings_nav.section = settings::Section::Sandbox;
        app.page = Page::Settings;
        app.view.state.preferences.browser_path = dir.path().join("missing.exe").display().to_string();
        let size = egui::vec2(1280., 1600.);
        run_at(&mut app, &ctx, vec![], size);
        let labels = run_at(&mut app, &ctx, vec![], size);
        if crate::browser::SUPPORTED {
            for text in ["Check browser", "Use auto-detection", "Download Chrome", "Download Edge", "Get Chromium"] {
                assert!(labels.contains_key(text), "missing {text:?} in {:?}", labels.keys());
            }
        }
        for text in [
            "Running code is off.",
            "No network",
            "✗",
            "Run the check",
            "Components",
            "spindle_docs",
            "Python packages",
        ] {
            assert!(
                labels.contains_key(text),
                "missing {text:?} in {:?}",
                labels.keys()
            );
        }
    }

    /// Text drawn past the right edge of a phone-sized screen, for each page and dialog.
    #[test]
    fn nothing_runs_off_a_phone_screen() {
        let phone = egui::vec2(412., 860.);
        let ctx = egui::Context::default();
        ctx.style_mut(|s| s.animation_time = 0.);
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let dir = tempfile::tempdir().unwrap();
        let (tx, _commands) = tokio::sync::mpsc::unbounded_channel();
        let (_views, rx) = std::sync::mpsc::channel();
        let (_stream, preview) = tokio::sync::watch::channel(Default::default());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        let overflow = |app: &mut Desktop| -> Vec<String> {
            run_at(app, &ctx, vec![], phone);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, phone)),
                ..Default::default()
            };
            let mut frame = eframe::Frame::_new_kittest();
            let output = ctx.run(input, |ctx| eframe::App::update(app, ctx, &mut frame));
            fn walk(shape: &egui::Shape, clip: egui::Rect, out: &mut Vec<String>) {
                match shape {
                    egui::Shape::Text(t) => {
                        let r = t.galley.rect.translate(t.pos.to_vec2());
                        // Cut off by the screen's edge (not by a scroll area inside it).
                        if r.intersects(clip) && clip.right() >= 411. && r.right() > 412. + 1. {
                            out.push(format!(
                                "{:?} from {:.0} to {:.0} (clip to {:.0})",
                                t.galley.text(),
                                r.left(),
                                r.right(),
                                clip.right()
                            ));
                        }
                    }
                    egui::Shape::Vec(v) => v.iter().for_each(|c| walk(c, clip, out)),
                    _ => {}
                }
            }
            let mut out = vec![];
            for c in &output.shapes {
                walk(&c.shape, c.clip_rect, &mut out);
            }
            out
        };
        let mut problems = vec![];
        let mut check = |name: &str, app: &mut Desktop| {
            for p in overflow(app) {
                problems.push(format!("{name}: {p}"));
            }
        };
        check("chat", &mut app);
        app.notice = "Sandbox status: this is a long notice with enough words to wrap across several lines. ".repeat(5);
        check("status notice", &mut app);
        assert!(run_at(&mut app, &ctx, vec![], phone).contains_key("Dismiss"));
        app.notice.clear();
        app.toast = None;
        app.page = Page::Settings;
        check("providers", &mut app);
        app.provider_setup = super::super::settings::ProviderSetup::Choose;
        check("provider chooser", &mut app);
        app.provider_setup = super::super::settings::ProviderSetup::Configure("Ollama");
        check("provider setup form", &mut app);
        app.provider_setup = Default::default();
        app.settings_nav.section = settings::Section::Models;
        check("models", &mut app);
        app.settings_nav.section = settings::Section::Providers;
        for kind in [settings::ProviderKind::Image, settings::ProviderKind::Voice] {
            app.provider_kind = kind;
            check(kind.label(), &mut app);
        }
        app.provider_kind = settings::ProviderKind::Chat;
        app.settings_nav.section = settings::Section::Memory;
        check("memory", &mut app);
        app.settings_nav.section = settings::Section::Sandbox;
        check("sandbox", &mut app);
        for section in [settings::Section::Conversation,settings::Section::Appearance, settings::Section::Region,
            settings::Section::Household, settings::Section::Limits,settings::Section::Council,settings::Section::Trust] {
            app.settings_nav.section=section;
            check("settings", &mut app);
        }
        app.settings_nav.section = settings::Section::Sync;
        check("sync", &mut app);
        app.settings_nav.section = settings::Section::Providers;
        app.page = Page::Chat;
        app.edit_thread(app.view.state.chat_id);
        check("conversation settings", &mut app);
        let fields = run_at(&mut app, &ctx, vec![], egui::vec2(360., 450.));
        for label in ["Name", "Model", "Project", "Section", "Save"] {
            assert!(fields.contains_key(label), "conversation settings missing {label}");
        }
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }

    /// A phone: one column, the sidebar as a drawer that closes when you pick something.
    #[test]
    fn a_phone_sized_window_uses_a_drawer() {
        let phone = egui::vec2(412., 860.);
        let ctx = egui::Context::default();
        ctx.style_mut(|s| s.animation_time = 0.);
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let dir = tempfile::tempdir().unwrap();
        let (tx, _commands) = tokio::sync::mpsc::unbounded_channel();
        let (_views, rx) = std::sync::mpsc::channel();
        let (_stream, preview) = tokio::sync::watch::channel(Default::default());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        let tap = |app: &mut Desktop, pos: Pos2| {
            for pressed in [true, false] {
                run_at(
                    app,
                    &ctx,
                    vec![
                        Event::PointerMoved(pos),
                        Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Default::default(),
                        },
                    ],
                    phone,
                );
            }
            run_at(app, &ctx, vec![], phone)
        };
        run_at(&mut app, &ctx, vec![], phone);
        let labels = run_at(&mut app, &ctx, vec![], phone);
        assert!(
            !labels.contains_key("Settings"),
            "no sidebar: {:?}",
            labels.keys()
        );
        // The menu button at the top left opens the drawer.
        let labels = tap(&mut app, Pos2::new(28., 25.));
        assert!(app.drawer, "{:?}", labels.keys());
        assert!(labels.contains_key("×") && labels.contains_key("Settings"));
        // Choosing a page closes it.
        let labels = tap(&mut app, labels["Settings"]);
        assert!(!app.drawer);
        assert!(app.page == Page::Settings, "{:?}", labels.keys());
        // The phone directory opens one labeled section at a time.
        assert!(labels.contains_key("Appearance"));
        app.settings_nav.index = false;
        app.settings_nav.section = settings::Section::Sync;
        run_at(&mut app, &ctx, vec![], phone);
        let labels = run_at(&mut app, &ctx, vec![], phone);
        assert!(labels.contains_key("Start syncing"), "{:?}", labels.keys());
        // Back from Preferences returns to the chat and keeps its draft.
        let chat = app.view.state.chat_id;
        app.draft = "draft before settings".into();
        // The directory does not consume vertical space over the controls.
        assert!(!labels.contains_key("Preferences") && !labels.contains_key("Model providers"), "{:?}", labels.keys());
        app.settings_nav.section = settings::Section::Conversation;
        run_at(&mut app, &ctx, vec![], phone);
        tap(&mut app, Pos2::new(23., 25.));
        assert_eq!(app.page, Page::Chat);
        assert_eq!(app.view.state.chat_id, chat);
        assert_eq!(app.draft, "draft before settings");
        // The side panel covers the screen and × brings the chat back.
        app.reader.open = true;
        run_at(&mut app, &ctx, vec![], phone);
        let labels = run_at(&mut app, &ctx, vec![], phone);
        // The tab row is icons now, so the panel's header is just them and ×.
        assert!(!labels.contains_key("Viewer") && !labels.contains_key("Library"));
        assert!(labels["×"].x > 300.);
        app.reader.tab = side_tabs::Tab::Plan;
        run_at(&mut app, &ctx, vec![], phone);
        let labels = run_at(&mut app, &ctx, vec![], phone);
        assert!(app.reader.tab == side_tabs::Tab::Plan && labels.contains_key("Add a step"));
        let labels = tap(&mut app, labels["Revise plan…"]);
        assert!(labels.contains_key("Apply change") && labels.contains_key("Replace the current objective"));
        let labels = tap(&mut app, labels["Back"]);
        let close = labels["×"];
        assert!(close.x > 300., "{close:?}");
        tap(&mut app, close);
        assert!(!app.reader.open);
    }

    #[test]
    fn mobile_settings_back_restores_the_origin_even_from_a_detail_panel() {
        let phone = egui::vec2(320., 720.);
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let dir = tempfile::tempdir().unwrap();
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let (_, rx) = std::sync::mpsc::channel();
        let (_, preview) = tokio::sync::watch::channel(Default::default());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        app.page = Page::Project;
        app.open_settings();
        app.open_settings();
        app.details = true;
        run_at(&mut app, &ctx, vec![], phone);
        app.go_back(&ctx);
        run_at(&mut app, &ctx, vec![], phone);
        assert_eq!(app.page, Page::Project);
        assert!(!app.details);
        app.go_back(&ctx);
        assert_eq!(app.page, Page::Chat);
    }

    #[test]
    fn long_council_names_keep_remove_and_add_visible_on_a_phone() {
        let phone = egui::vec2(320., 3200.);
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let dir = tempfile::tempdir().unwrap();
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        let (_, rx) = std::sync::mpsc::channel();
        let (_, preview) = tokio::sync::watch::channel(Default::default());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        app.view.state.preferences.text_size = 22;
        app.open_settings();
        app.settings_nav.section = settings::Section::Council;
        let members = [
            "qwen3.5:9b",
            "Maternion/spark-x2.6:4b-Q8_0-some-very-long-unbroken-model-tag",
        ];
        for (kept, removed) in [(members[0], members[1]), (members[1], members[0])] {
            app.view.state.council = vec![kept.into(), removed.into()];
            run_at(&mut app, &ctx, vec![], phone);
            // The roster now has its own destination, including at the largest text size.
            let mut labels = run_at(&mut app, &ctx, vec![], phone);
            for _ in 0..30 {
                let next = run_at(&mut app, &ctx, vec![], phone);
                let settled = labels.get("Remove") == next.get("Remove");
                labels = next;
                if settled && labels.contains_key("Remove") { break; }
            }
            let pos = labels["Remove"];
            assert!(pos.x > 230. && pos.x < 288., "{pos:?}");
            let add = labels.iter().find(|(label, _)| label.ends_with("Add a model…")).unwrap().1;
            assert!(add.x > 0. && add.x < phone.x && add.y > pos.y && add.y < phone.y, "{add:?}");
            for pressed in [true, false] {
                run_at(&mut app, &ctx, vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() },
                ], phone);
            }
            let sent: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
            assert!(sent.contains(&format!("/council set {kept}")), "{sent:?}");
        }
    }

    /// Image and voice set-up lives under Model providers, beside chat providers, not in a
    /// tab of its own; Models only points there.
    #[test]
    fn image_and_voice_providers_are_sub_categories_of_model_providers() {
        let ctx = egui::Context::default();
        ctx.style_mut(|s| s.animation_time = 0.);
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let dir = tempfile::tempdir().unwrap();
        let (tx, _commands) = tokio::sync::mpsc::unbounded_channel();
        let (_views, rx) = std::sync::mpsc::channel();
        let (_stream, preview) = tokio::sync::watch::channel(Default::default());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        app.page = Page::Settings;
        run(&mut app, &ctx, vec![]);
        let labels = run(&mut app, &ctx, vec![]);
        assert!(!labels.contains_key("Images & voice"), "no separate tab");
        for kind in ["Chat models", "Image", "Voice"] {
            assert!(labels.contains_key(kind), "{kind}: {:?}", labels.keys());
        }
        assert!(labels.contains_key("+  Add provider"));
        click(&mut app, &ctx, labels["Image"]);
        let labels = run(&mut app, &ctx, vec![]);
        assert_eq!(app.provider_kind, settings::ProviderKind::Image);
        assert!(labels.contains_key("Image generation") && labels.contains_key("ComfyUI"), "{:?}", labels.keys());
        assert!(!labels.contains_key("+  Add provider"));
        click(&mut app, &ctx, labels["Voice"]);
        let labels = run(&mut app, &ctx, vec![]);
        assert!(labels.contains_key("Speak with") && labels.contains_key("Transcribe with"), "{:?}", labels.keys());
        // Models links to the image providers.
        app.settings_nav.section = settings::Section::Models;
        run(&mut app, &ctx, vec![]);
        let labels = run(&mut app, &ctx, vec![]);
        assert!(!labels.contains_key("Image generation"));
        // Text in a wrapped row reports the row's start, so click the link's right end.
        let out = draw_at(&mut app, &ctx, vec![], egui::vec2(1280., 1200.));
        fn find(shape: &egui::Shape, text: &str) -> Option<egui::Rect> {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == text => {
                    Some(t.galley.rect.translate(t.pos.to_vec2()))
                }
                egui::Shape::Vec(c) => c.iter().find_map(|c| find(c, text)),
                _ => None,
            }
        }
        let link = out.shapes.iter().find_map(|c| find(&c.shape, "Model providers › Image")).unwrap();
        click(&mut app, &ctx, Pos2::new(link.max.x - 20., link.center().y));
        run(&mut app, &ctx, vec![]);
        assert_eq!(app.settings_nav.section, settings::Section::Providers);
        assert_eq!(app.provider_kind, settings::ProviderKind::Image);
    }

    /// A project from another device: Spindle asks where projects go, and the folder can be
    /// picked by browsing (no path typing needed) and made on the spot.
    #[test]
    fn the_projects_folder_is_asked_for_and_picked_by_browsing() {
        let ctx = egui::Context::default();
        ctx.style_mut(|s| s.animation_time = 0.);
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let dir = tempfile::tempdir().unwrap();
        let docs = dir.path().join("Docs");
        std::fs::create_dir_all(docs.join("Work")).unwrap();
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        let (_views, rx) = std::sync::mpsc::channel();
        let (_stream, preview) = tokio::sync::watch::channel(Default::default());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        let space = crate::sync::space::Space::create("Phone", None).unwrap();
        let mut sync = crate::sync::adapter::SyncState::new(space.id.clone());
        sync.remote_projects
            .insert("p-1".into(), serde_json::json!({"name": "VRT reports"}));
        app.view.state.space = Some(sync);
        run(&mut app, &ctx, vec![]);
        let labels = run(&mut app, &ctx, vec![]);
        assert!(
            labels.contains_key("Where should projects go?")
                && labels.contains_key("Waiting for a folder: VRT reports"),
            "{:?}",
            labels.keys()
        );
        // Browse (Linux and phones use Spindle's own browser) from the Docs folder.
        app.sync_form.browse = Some(docs.clone());
        run(&mut app, &ctx, vec![]);
        let labels = run(&mut app, &ctx, vec![]);
        assert!(
            labels.contains_key("Choose a folder"),
            "{:?}",
            labels.keys()
        );
        click(&mut app, &ctx, labels["📁  Work"]);
        run(&mut app, &ctx, vec![]);
        assert_eq!(
            app.sync_form.browse.as_deref(),
            Some(docs.join("Work").as_path())
        );
        // Make a folder there and use it. Typed once, it arrives once (it was doubled when
        // the browser was drawn from two places), with the Sync page showing too.
        app.page = Page::Settings;
        app.settings_nav.section = settings::Section::Sync;
        run(&mut app, &ctx, vec![]);
        let labels = run(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, labels["New folder name"]);
        run(&mut app, &ctx, vec![Event::Text("Spindle".into())]);
        assert_eq!(app.sync_form.new_folder, "Spindle");
        let labels = run(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, labels["New folder"]);
        let target = docs.join("Work").join("Spindle");
        let _ = &labels;
        assert!(target.is_dir());
        let labels = run(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, labels["Use this folder"]);
        let sent: Vec<String> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
        assert!(
            sent.contains(&format!("/sync projects-folder {}", target.display())),
            "{sent:?}"
        );
        assert!(app.sync_form.browse.is_none());
    }

    #[test]
    fn sync_settings_header_and_branches_show_their_state() {
        let ctx = egui::Context::default();
        ctx.style_mut(|s| s.animation_time = 0.);
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let dir = tempfile::tempdir().unwrap();
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        let (_views, rx) = std::sync::mpsc::channel();
        let (_stream, preview) = tokio::sync::watch::channel(Default::default());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        app.settings_nav.section = settings::Section::Sync;
        app.page = Page::Settings;
        run(&mut app, &ctx, vec![]);
        let labels = run(&mut app, &ctx, vec![]);
        assert!(labels.contains_key("Start syncing"), "{:?}", labels.keys());
        assert!(labels.contains_key("Join"));

        // Set up, with a server, and a chat with a branch from another device.
        let space = crate::sync::space::Space::create("Desktop", None).unwrap();
        let mut sync = crate::sync::adapter::SyncState::new(space.id.clone());
        sync.links.push(crate::sync::adapter::Link {
            place: crate::sync::adapter::Place::Hosted {
                url: "https://sync.example".into(),
            },
            progress: Default::default(),
        });
        sync.status.last_ok = Some(crate::automation::now() - 120);
        let chat = app.view.state.chat_id;
        sync.branches.insert(
            chat,
            vec![crate::sync::adapter::BranchInfo {
                id: "b1".into(),
                device: "x".into(),
                device_name: "Laptop".into(),
                fork: 1,
                new_from: 1,
                recorded_at_ms: vec![],
                info: Default::default(),
                messages: vec![
                    crate::ollama::Message::new("user", "hi"),
                    crate::ollama::Message::new("user", "from laptop"),
                ],
                ..Default::default()
            }],
        );
        app.view.state.space = Some(sync);
        app.view.state.history = vec![crate::ollama::Message::new("user", "hi")].into();
        let labels = run(&mut app, &ctx, vec![]);
        for text in [
            "Add a device",
            "Network and servers",
            "Projects from other devices",
            "Sync now",
            "Synced 2 min ago",
        ] {
            assert!(
                labels.contains_key(text),
                "missing {text:?} in {:?}",
                labels.keys()
            );
        }
        app.page = Page::Chat;
        run(&mut app, &ctx, vec![]);
        let labels = run(&mut app, &ctx, vec![]);
        assert!(!labels.contains_key("Branch from Laptop"));
        let labels = click(&mut app, &ctx, labels["Overview"]);
        assert!(
            labels.contains_key("Branch from Laptop"),
            "{:?}",
            labels.keys()
        );
        // No other devices on this space's list in the test: the sidebar footer says so.
        assert!(
            labels.contains_key("⟳ Local"),
            "{:?}",
            labels.keys()
        );
        assert!((labels["⟳ Local"].y - labels["Settings"].y).abs() < 4.);
        click(&mut app, &ctx, labels["⟳ Local"]);
        assert_eq!(commands.try_recv().unwrap(), "/sync now");
        click(&mut app, &ctx, labels["Merge"]);
        assert_eq!(commands.try_recv().unwrap(), format!("/branch merge {chat} b1"));
        click(&mut app, &ctx, labels["Make main"]);
        let sent: Vec<String> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
        assert_eq!(sent, vec![format!("/branch main {chat} b1")]);

        let branches=app.view.state.space.as_mut().unwrap().branches.get_mut(&chat).unwrap();
        for index in 2..=6 {
            let mut branch=branches[0].clone();
            branch.id=format!("b{index}");
            branch.messages[1].content=format!("Alternative {index}");
            branches.push(branch);
        }
        let phone=egui::vec2(390.,780.);
        let tap=|app:&mut Desktop,pos:Pos2| {
            for pressed in [true,false] {
                run_at(app,&ctx,vec![Event::PointerMoved(pos),Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed,modifiers:Default::default()}],phone);
            }
            run_at(app,&ctx,vec![],phone)
        };
        app.view.state.thread.started = true;
        for width in [300., phone.x] {
            let size = egui::vec2(width, phone.y);
            run_at(&mut app, &ctx, vec![], size);
            let labels = run_at(&mut app, &ctx, vec![], size);
            let picker = ctx.data(|data| data.get_temp::<egui::Rect>(egui::Id::new("run-on-hit-target"))).unwrap();
            assert!(picker.width() >= 40. && picker.right() <= width);
            assert!((labels["Overview"].y - picker.center().y).abs() < 4., "Overview at {width}");
            assert!(labels["Overview"].x < picker.left());
            for label in ["Branches · 7", "Summary"] {
                assert!(labels[label].y > picker.bottom(), "{label} at {width}");
                assert!(labels[label].x < width);
            }
        }
        // Starting the thread to show Summary also reports it as the viewed chat.
        assert_eq!(commands.try_recv().unwrap(), format!("/view-thread {chat}"));
        let labels=run_at(&mut app,&ctx,vec![],phone);
        let options=tap(&mut app,labels["Branches · 7"]);
        for index in 2..=6 {
            assert!(options.keys().any(|label|label.ends_with(&format!(". Alternative {index}"))),"{:?}",options.keys());
        }
        let last=options.iter().find(|(label,_)|label.ends_with(". Alternative 6")).unwrap().1;
        tap(&mut app,*last);
        assert_eq!(commands.try_recv().unwrap(),format!("/branch version {chat} b6"));
    }

    #[test]
    fn worklist_is_reachable_on_phone_and_desktop_without_changing_the_draft() {
        let dir = tempfile::tempdir().unwrap();
        for size in [egui::vec2(320., 740.), egui::vec2(1280., 1000.)] {
            let (ctx, mut app) = transcript_tests::fixture(dir.path(), 0);
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            app.tx = tx;
            app.draft = "Keep this draft".into();
            run_at(&mut app, &ctx, vec![], size);
            let labels = run_at(&mut app, &ctx, vec![], size);
            let overview = click_at_size(&mut app, &ctx, labels["Overview"], size);
            let panel = click_at_size(&mut app, &ctx, overview["Worklist"], size);
            assert!(app.worklist_ui.open && app.overview.is_none());
            let input = panel.iter().find(|(s,_)|s.starts_with("For example, invent")).unwrap().1;
            click_at_size(&mut app, &ctx,*input,size);
            run_at(&mut app, &ctx,vec![Event::Text("Review all chapters".into())],size);
            let panel=run_at(&mut app, &ctx,vec![],size);
            click_at_size(&mut app,&ctx,panel["Draft worklist"],size);
            let commands:Vec<_>=std::iter::from_fn(||rx.try_recv().ok()).collect();
            assert!(commands.iter().any(|s|s=="/worklist new Review all chapters"),"{commands:?}");
            assert_eq!(app.draft, "Keep this draft");
            app.go_back(&ctx);
            assert!(!app.worklist_ui.open);
        }
    }

    #[test]
    fn focus_mode_keeps_the_chat_and_draft_on_phone_and_desktop() {
        let dir = tempfile::tempdir().unwrap();
        for size in [egui::vec2(300., 670.), egui::vec2(1280., 850.)] {
            let (ctx, mut app) = transcript_tests::fixture(dir.path(), 0);
            app.view.state.history.push(crate::ollama::Message::new("assistant", "Visible reply"));
            app.draft = "Keep this draft".into();
            let button = |name| ctx.data(|d| d.get_temp::<egui::Rect>(egui::Id::new(name))).unwrap().center();
            run_at(&mut app, &ctx, vec![], size);
            let labels = run_at(&mut app, &ctx, vec![], size);
            assert!(labels.contains_key("Overview"));
            let focused = click_at_size(&mut app, &ctx, button("focus-mode-button"), size);
            assert!(app.focus_mode.is_some());
            assert!(focused.contains_key("Visible reply"));
            assert!(!focused.contains_key("Overview") && !focused.contains_key("Settings"));
            assert!(!focused.keys().any(|s| s.starts_with("Run on ·")));
            let normal = click_at_size(&mut app, &ctx, button("exit-focus-button"), size);
            assert!(normal.contains_key("Overview"));
            assert!(app.focus_mode.is_none());
            click_at_size(&mut app, &ctx, button("focus-mode-button"), size);
            app.go_back(&ctx);
            assert!(app.focus_mode.is_none());
            assert_eq!(app.draft, "Keep this draft");
            if size.x > 1000. {
                app.reader.open = true;
                let shortcut = Event::Key { key: egui::Key::Space, physical_key: None,
                    pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND | egui::Modifiers::SHIFT };
                run_at(&mut app, &ctx, vec![shortcut], size);
                assert!(app.focus_mode.is_some() && !app.reader.open);
                let escape = Event::Key { key: egui::Key::Escape, physical_key: None,
                    pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
                run_at(&mut app, &ctx, vec![escape], size);
                assert!(app.focus_mode.is_none() && app.reader.open);
            }
        }
    }

    #[test]
    fn message_menu_retries_the_user_prompt_and_keeps_editing_local() {
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut app) = transcript_tests::fixture(dir.path(), 0);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        app.tx = tx;
        app.draft = "Unsent text".into();
        let chat = app.view.state.chat_id;
        for (role, text) in [("user","Actual prompt"), ("assistant",""), ("user","Tool result · Example"), ("assistant","Finished")] {
            app.view.state.history.push(crate::ollama::Message::new(role, text));
        }
        app.view.state.thread.turns.entry(1).or_default().tool = Some(crate::state::ToolNote {
            summary: "Search".into(), status: "Done".into()
        });
        app.view.state.thread.tool_results.insert(2);
        let size = egui::vec2(360., 800.);
        let menu = |index: usize| ctx.data(|d| d.get_temp::<egui::Rect>(
            egui::Id::new(("message-menu", chat, index)))).unwrap().center();
        run_at(&mut app, &ctx, vec![], size);
        run_at(&mut app, &ctx, vec![], size);
        let actions = click_at_size(&mut app, &ctx, menu(3), size);
        assert!(actions.contains_key("Copy message") && actions.contains_key("Read aloud"));
        assert!(!actions.contains_key("Edit message"));
        click_at_size(&mut app, &ctx, actions["Retry in new version"], size);
        let expected = crate::threads::Action::Resend {
            index: 0, original: "Actual prompt".into(), replacement: "Actual prompt".into()
        };
        assert_eq!(rx.try_recv().unwrap(), format!("/thread {chat} {}", serde_json::to_string(&expected).unwrap()));
        let user = click_at_size(&mut app, &ctx, menu(0), size);
        assert!(!user.contains_key("Read aloud"));
        click_at_size(&mut app, &ctx, user["Branch full chat"], size);
        assert_eq!(rx.try_recv().unwrap(), format!("/thread {chat} {}", serde_json::to_string(&crate::threads::Action::Branch).unwrap()));
        let user = click_at_size(&mut app, &ctx, menu(0), size);
        click_at_size(&mut app, &ctx, user["Edit message"], size);
        assert_eq!(app.message_editors.editing_row(chat), Some(0));
        assert_eq!(app.draft, "Unsent text");
        assert!(rx.try_recv().is_err());
        click_at_size(&mut app, &ctx, menu(3), size);
        assert!(ctx.memory(|m| m.any_popup_open()));
        app.page = Page::Settings;
        run_at(&mut app, &ctx, vec![], size);
        assert!(!ctx.memory(|m| m.any_popup_open()));
    }

    #[test]
    fn conversation_text_can_be_selected_and_copied() {
        let ctx = egui::Context::default();
        ctx.style_mut(|s| s.animation_time = 0.);
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let dir = tempfile::tempdir().unwrap();
        let (tx, _commands) = tokio::sync::mpsc::unbounded_channel();
        let (_views, rx) = std::sync::mpsc::channel();
        let (_stream, preview) = tokio::sync::watch::channel(Default::default());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        app.view.state.history = vec![
            crate::ollama::Message::new("user", "Why is the sky blue?"),
            crate::ollama::Message::new("assistant", "Sunlight scatters off the air."),
        ].into();
        app.page = Page::Chat;
        run(&mut app, &ctx, vec![]);
        let labels = run(&mut app, &ctx, vec![]);
        let at = labels["Sunlight scatters off the air."];
        // Start and finish inside the text, including with narrower system fonts.
        let from = labels["Why is the sky blue?"];
        let to = at + egui::vec2(52., 0.);
        let press = |pos, pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        run(&mut app, &ctx, vec![Event::PointerMoved(from)]);
        run(&mut app, &ctx, vec![press(from, true)]);
        run(&mut app, &ctx, vec![Event::PointerMoved(at)]);
        run(&mut app, &ctx, vec![Event::PointerMoved(to)]);
        run(&mut app, &ctx, vec![press(to, false)]);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                Pos2::ZERO,
                egui::vec2(1280., 1200.),
            )),
            events: vec![Event::Copy],
            ..Default::default()
        };
        let mut frame = eframe::Frame::_new_kittest();
        let out = ctx.run(input, |ctx| eframe::App::update(&mut app, ctx, &mut frame));
        let copied: Vec<String> = out
            .platform_output
            .commands
            .iter()
            .filter_map(|c| match c {
                egui::OutputCommand::CopyText(t) => Some(t.clone()),
                _ => None,
            })
            .collect();
        assert!(
            copied.iter().any(|t| t.contains("blue?\nSunlight scatters") && !t.contains("Why") && !t.contains("air.")),
            "copied {copied:?}"
        );
    }

    #[test]
    fn a_file_made_by_a_script_has_open_and_more_in_the_summary() {
        let ctx = egui::Context::default();
        ctx.style_mut(|s| s.animation_time = 0.);
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (tx, _commands) = tokio::sync::mpsc::unbounded_channel();
        let (_views, rx) = std::sync::mpsc::channel();
        let (_stream, preview) = tokio::sync::watch::channel(Default::default());
        let mut app = Desktop::new(&cc, root.clone(), tx, rx, preview, Accent::Blue);
        let chat = app.view.state.chat_id;
        let folder = crate::artifacts::folder(&root, chat).unwrap();
        std::fs::write(folder.join("why.docx"), vec![0u8; 3745]).unwrap();
        app.view.state.history = vec![
            crate::ollama::Message::new("user", "Make it"),
            crate::ollama::Message::new("assistant", "Done.\n\nSaved file: why.docx"),
        ].into();
        app.view.state.thread.turns.insert(
            1,
            crate::state::Turn {
                files: vec!["why.docx".into()],
                ..Default::default()
            },
        );
        app.page = Page::Chat;
        run(&mut app, &ctx, vec![]);
        let labels = run(&mut app, &ctx, vec![]);
        assert!(labels.contains_key("why.docx"), "{:?}", labels.keys());
        assert!(
            !labels.keys().any(|k| k.contains("Saved file:")),
            "{:?}",
            labels.keys()
        );
        assert!(labels.contains_key("Files") && labels.contains_key("Open"));
        assert!(!labels.contains_key("Download…"));
        let menu = click(&mut app, &ctx, labels["More"]);
        for action in ["Download…", "File history", "Show in folder"] {
            assert!(menu.contains_key(action), "missing {action}");
        }
    }

    #[test]
    fn notes_open_the_memory_and_the_plan() {
        let ctx = egui::Context::default();
        ctx.style_mut(|s| s.animation_time = 0.);
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let dir = tempfile::tempdir().unwrap();
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        let (_views, rx) = std::sync::mpsc::channel();
        let (_stream, preview) = tokio::sync::watch::channel(Default::default());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        let state = &mut app.view.state;
        state.history = vec![
            crate::ollama::Message::new("user", "Plan the move"),
            crate::ollama::Message::new("assistant", "Done."),
        ].into();
        crate::memory::save(state, "Prefers short answers", None, 0);
        state.thread.steps = vec![Step {
            text: "Port templates".into(),
            done: false,
        }];
        state.thread.turns.insert(
            1,
            crate::state::Turn {
                remembered: vec![1],
                plan: Some(Update {
                    added: 1,
                    changed: vec![0],
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        state.thread.plan_notes.insert(
            2,
            Update {
                completed: 1,
                ..Default::default()
            },
        );
        app.page = Page::Chat;
        run(&mut app, &ctx, vec![]);
        let labels = run(&mut app, &ctx, vec![]);
        assert!(
            labels.contains_key("You updated the plan · 1 done"),
            "{:?}",
            labels.keys()
        );
        let labels = click(&mut app, &ctx, labels["Plan updated · 1 added"]);
        assert!(app.reader.open && app.reader.tab == side_tabs::Tab::Plan && app.plan.highlight == vec![0]);
        assert!(labels.contains_key("Port templates"));
        click(
            &mut app,
            &ctx,
            labels["Memory updated · Prefers short answers"],
        );
        assert!(app.page == Page::Settings && app.settings_nav.section == settings::Section::Memory);
        assert_eq!(app.memory.highlight, vec![1]);
        let labels = run(&mut app, &ctx, vec![]);
        assert!(labels.contains_key("Prefers short answers") && labels.contains_key("Personal"));
        // Personal and project memory each have a switch.
        let labels = click(&mut app, &ctx, labels["Project memory"]);
        let sent: Vec<String> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
        assert!(
            sent.iter()
                .any(|c| c.starts_with("/preferences") && c.contains("\"project_memory\":false")),
            "{sent:?}"
        );
        assert!(labels.contains_key("Personal memory"));
        // A project's own page of memories, with its switch.
        let plans = dir.path().join("plans");
        app.view.state.memories.push(crate::memory::Memory {
            id: 9,
            text: "Uses Zola".into(),
            project: Some(plans.clone()),
            saved: 0,
        });
        app.show_memories(Some(plans.clone()));
        run(&mut app, &ctx, vec![]);
        let labels = run(&mut app, &ctx, vec![]);
        assert!(
            labels.contains_key("Uses Zola") && !labels.contains_key("Prefers short answers"),
            "{:?}",
            labels.keys()
        );
        click(&mut app, &ctx, labels["Use memory in this project's chats"]);
        let sent: Vec<String> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
        assert!(
            sent.iter()
                .any(|c| c.starts_with("/memory-project") && c.ends_with(",false]")),
            "{sent:?}"
        );
    }

    #[test]
    fn chat_summary_tracks_the_window_and_resizable_right_panel() {
        fn summary_rect(output: &egui::FullOutput) -> Option<egui::Rect> {
            let title = label_positions(output).into_iter().find(|(s, _)| s == "Summary")?.1;
            output.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.corner_radius == egui::CornerRadius::same(12)
                    && r.rect.contains(title) => Some(r.rect),
                _ => None,
            })
        }
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let dir = tempfile::tempdir().unwrap();
        let (tx, _commands) = tokio::sync::mpsc::unbounded_channel();
        let (_views, rx) = std::sync::mpsc::channel();
        let (_stream, preview) = tokio::sync::watch::channel(Default::default());
        let mut app = Desktop::new(&cc, dir.path().into(), tx, rx, preview, Accent::Blue);
        app.view.state.history.push(crate::ollama::Message::new(
            "assistant",
            "Checking the project",
        ));
        app.view.state.thread.steps.push(Step {
            text: "Review the build output".into(),
            done: false,
        });
        app.draft = "Keep this draft".into();
        let wide = egui::vec2(1900., 920.);
        draw_at(&mut app, &ctx, vec![], wide);
        let output = draw_at(&mut app, &ctx, vec![], wide);
        let labels: BTreeMap<_, _> = label_positions(&output).into_iter().collect();
        let composer = output
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Rect(shape)
                    if shape.corner_radius == egui::CornerRadius::same(14)
                        && shape.rect.top() > wide.y / 2.
                        && shape.rect.width() > 400. =>
                {
                    Some(shape.rect)
                }
                _ => None,
            })
            .expect("The wide chat has a composer");
        assert!(composer.width() <= 881., "{composer:?}");
        assert!(labels["Review the build output"].x > composer.right());
        assert!(labels["Checking the project"].x >= composer.left());
        assert!(!app.reader.open, "An active plan floats without opening the reader");
        let inset = f32::from(super::super::chat_layout::margin(&ctx));
        let docked = summary_rect(&output).unwrap();
        assert!((wide.x - docked.right() - inset).abs() <= 1., "{docked:?}");

        let chat = app.view.state.chat_id;
        let id = app.view.state.start_helper(chat, 3, "helper", "Check the meter").unwrap();
        app.view.state.finish_helper(&id, crate::state::HelperStatus::Completed, "The meter reads 42.".into(), crate::automation::now());
        app.plan.session = None;
        draw_at(&mut app, &ctx, vec![], wide);
        let summary = run_at(&mut app, &ctx, vec![], wide);
        assert!(!summary.contains_key("The meter reads 42."));
        assert!(summary.contains_key("Reply · The meter reads 42."));
        let name = &crate::state::HelperRun::names(&app.view.state.thread.helper_runs)[id.as_str()];
        let helper = summary[&format!("{name} · Replied · Check the meter")];
        assert!(docked.x_range().contains(helper.x));
        for pressed in [true, false] {
            draw_at(&mut app, &ctx, vec![Event::PointerMoved(helper), Event::PointerButton {
                pos: helper, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
            }], wide);
        }
        assert!(app.reader.open && app.reader.tab == side_tabs::Tab::Helpers);
        let opened = run_at(&mut app, &ctx, vec![], wide);
        let panel = egui::containers::panel::PanelState::load(&ctx, egui::Id::new("document-reader")).unwrap().rect;
        assert!(panel.contains(opened["The meter reads 42."]));
        app.reader.open = false;

        for n in 0..60 {
            app.view.state.thread.steps.push(Step { text: format!("Plan step {n}"), done: false });
        }
        draw_at(&mut app, &ctx, vec![], wide);
        let tall = summary_rect(&draw_at(&mut app, &ctx, vec![], wide)).unwrap();
        assert!(tall.height() > 600. && tall.bottom() <= wide.y, "{tall:?}");
        app.view.state.thread.steps.truncate(1);
        draw_at(&mut app, &ctx, vec![], wide);

        app.reader.open = true;
        app.reader.tab = side_tabs::Tab::Files;
        let reader_edge = || egui::containers::panel::PanelState::load(
            &ctx, egui::Id::new("document-reader")).unwrap().rect.left();
        draw_at(&mut app, &ctx, vec![], wide);
        let open = draw_at(&mut app, &ctx, vec![], wide);
        assert!((reader_edge() - summary_rect(&open).unwrap().right() - inset).abs() <= 1.);
        let drag = |app: &mut Desktop, to: f32| {
            let from = Pos2::new(reader_edge(), wide.y / 2.);
            let to = Pos2::new(to, from.y);
            let button = |pos, pressed| Event::PointerButton { pos, pressed,
                button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE };
            draw_at(app, &ctx, vec![button(from, true), Event::PointerMoved(to), button(to, false)], wide)
        };
        let destination = reader_edge() - 85.;
        let dragged = drag(&mut app, destination);
        assert!((reader_edge() - destination).abs() <= 1.);
        assert!((reader_edge() - summary_rect(&dragged).unwrap().right() - inset).abs() <= 1.);
        let small = drag(&mut app, wide.x * 0.5);
        assert!(summary_rect(&small).is_none(), "Give the chat space when the reader grows");
        assert!(summary_rect(&drag(&mut app, destination)).is_some());

        app.reader.open = false;
        let closed = draw_at(&mut app, &ctx, vec![], wide);
        assert_eq!(summary_rect(&closed).unwrap().right(), docked.right());
        let labels: BTreeMap<_, _> = label_positions(&closed).into_iter().collect();
        let close = labels["×"];
        for pressed in [true, false] {
            draw_at(
                &mut app,
                &ctx,
                vec![
                    Event::PointerMoved(close),
                    Event::PointerButton {
                        pos: close,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                wide,
            );
        }
        let labels = run_at(&mut app, &ctx, vec![], wide);
        assert!(!labels.contains_key("Review the build output"), "The float stays closed");

        app.reader.open = true;
        app.reader.tab = side_tabs::Tab::Plan;
        let narrow = egui::vec2(860., 900.);
        run_at(&mut app, &ctx, vec![], narrow);
        let labels = run_at(&mut app, &ctx, vec![], narrow);
        assert!(labels.contains_key("Review the build output") && labels.contains_key("Add a step"));
        assert!(!labels.contains_key("Summary") && labels.contains_key("Models"), "The summary stays in the side panel at this width");
        let reopened = draw_at(&mut app, &ctx, vec![], wide);
        assert!(summary_rect(&reopened).is_none());
        let step = label_positions(&reopened).into_iter().find(|(s, _)| s == "Review the build output").unwrap();
        assert!(step.1.x > reader_edge(), "An explicitly opened Summary stays inside the reader");
        assert_eq!(app.draft, "Keep this draft");
    }
}
