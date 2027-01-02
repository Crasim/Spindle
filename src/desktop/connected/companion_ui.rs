use super::*;
use crate::companion::{self, Watch};
use serde_json::Value;
use std::{collections::BTreeSet, path::PathBuf};

#[derive(Default)]
pub(in crate::desktop) struct Panel {
    root: PathBuf,
    selected: BTreeSet<String>,
    selection: String,
    watch: Option<Watch>,
    feed: Feed,
    title: String,
    error: String,
    display: bool,
    ended: bool,
    refresh: bool,
}
#[derive(Default)]
struct Card {
    title: String,
    text: String,
    task: String,
    key: String,
    detail: String,
    child: bool,
    progress: bool,
    warning: bool,
    next: u64,
}

#[test]
fn native_display_matches_turns_and_groups_assignments_without_replay() {
    use serde_json::json;
    let mut feed = Feed::default();
    let batch = json!({"session_id":"one","event":"MessageDisplay","message_id":"reply","index":0,"delta":"First "});
    feed.push(&json!({"session_id":"one","event":"UserPromptSubmit","prompt":"Do a review."}));
    feed.push(&batch);
    feed.push(&batch);
    feed.push(&json!({"session_id":"other","event":"Stop","last_assistant_message":"foreign"}));
    assert_eq!(feed.rows[1].text, "First ");
    feed.push(&json!({"session_id":"one","event":"MessageDisplay","message_id":"reply","index":1,"delta":"line","final":true}));
    feed.push(&json!({"session_id":"one","event":"Stop","last_assistant_message":"First line"}));
    feed.push(&json!({"event":"assigned","model":"one","task":"review"}));
    feed.push(&json!({"event":"tokens","model":"one","input":18,"output":17,"recorded":true}));
    feed.push(&json!({"event":"returned","model":"one","text":"all done","ok":true}));
    assert_eq!(feed.rows.len(), 3);
    assert_eq!(feed.rows[1].text, "First line");
    assert_eq!(feed.rows[2].text, "all done");
    assert_eq!(feed.rows[2].detail, "18 in · 17 out");
    assert!(!feed.rows[2].progress);
    assert!(!feed.skipped);
}
#[derive(Default)]
struct Feed {
    rows: Vec<Card>,
    sid: String,
    turn: usize,
    skipped: bool,
}
impl Feed {
    fn child(&mut self, key: &str) -> &mut Card {
        if let Some(i) = self.rows.iter().rposition(|e| e.child && e.key == key) {
            return &mut self.rows[i];
        }
        self.rows.push(Card {
            title: key.into(),
            key: key.into(),
            child: true,
            ..Default::default()
        });
        self.rows.last_mut().unwrap()
    }
    fn push(&mut self, v: &Value) {
        let get = |k: &str| v[k].as_str().unwrap_or("");
        if !get("session_id").is_empty() {
            if self.sid.is_empty() {
                self.sid = get("session_id").to_owned()
            }
            if self.sid != get("session_id") {
                return;
            }
        }
        if self.rows.len() >= 256 {
            self.rows.drain(..32);
            self.turn = self.turn.saturating_sub(32);
            self.skipped = true;
        }
        match get("event") {
            "UserPromptSubmit" => {
                self.turn = self.rows.len();
                self.rows.push(Card {
                    title: "You".into(),
                    text: get("prompt").into(),
                    ..Default::default()
                })
            }
            "MessageDisplay" => {
                let key = get("message_id");
                if key.is_empty() {
                    return;
                }
                let i = self.rows[self.turn..]
                    .iter()
                    .position(|r| !r.child && r.key == key)
                    .map(|n| n + self.turn)
                    .unwrap_or_else(|| {
                        self.rows.push(Card {
                            title: "Claude".into(),
                            key: key.into(),
                            ..Default::default()
                        });
                        self.rows.len() - 1
                    });
                let row = &mut self.rows[i];
                let index = v["index"].as_u64().unwrap_or(0);
                if index < row.next {
                    return;
                }
                if index != row.next || row.text.len() > 128_000 {
                    self.skipped = true;
                }
                if row.text.len() <= 128_000 {
                    row.text.push_str(get("delta"))
                }
                row.next = index.saturating_add(1);
                row.progress = v["final"] != true;
            }
            "Stop" => {
                let text = get("last_assistant_message");
                if !text.is_empty() {
                    if let Some(row) = self.rows[self.turn..]
                        .iter_mut()
                        .rev()
                        .find(|r| r.title == "Claude" && !r.child)
                    {
                        row.text = text.into();
                        row.progress = false
                    } else {
                        self.rows.push(Card {
                            title: "Claude".into(),
                            text: text.into(),
                            ..Default::default()
                        });
                    }
                }
            }
            "assigned" | "tokens" | "returned" => {
                let row = self.child(get("model"));
                row.title = get("model").trim_start_matches("@ollama-cloud/").into();
                match get("event") {
                    "assigned" => {
                        row.task = get("task").into();
                        row.progress = true
                    }
                    "tokens" => {
                        row.detail = format!(
                            "{} in · {} out{}",
                            v["input"],
                            v["output"],
                            if v["recorded"] == false {
                                " · usage not saved"
                            } else {
                                ""
                            }
                        )
                    }
                    _ => {
                        row.text = get("text").into();
                        row.progress = false;
                        row.warning = v["ok"] != true
                    }
                }
            }
            "SubagentStart" | "SubagentStop" => {
                let row = self.child(get("agent_id"));
                row.title = format!("Claude · {}", get("agent_type"));
                row.text = get("last_assistant_message").into();
                row.progress = get("event") == "SubagentStart";
            }
            "PreToolUse" => {
                if get("tool_name") != "mcp__spindle_session__spindle_delegate" {
                    self.rows.push(Card {
                        title: format!("Tool · {}", get("tool_name")),
                        progress: true,
                        ..Default::default()
                    })
                }
            }
            "PostToolUse" | "PostToolUseFailure" => {
                let title = format!("Tool · {}", get("tool_name"));
                if let Some(r) = self
                    .rows
                    .iter_mut()
                    .rev()
                    .find(|r| r.progress && r.title == title)
                {
                    r.progress = false;
                    r.warning = get("event") == "PostToolUseFailure";
                }
            }
            _ => {}
        }
    }
    fn show(&self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical()
            .id_salt("live-parent")
            .stick_to_bottom(true)
            .show(ui, |ui| {
                if self.skipped {
                    ui.weak("Partial preview · see the saved session for history.");
                }
                if self.rows.is_empty() {
                    ui.weak("Waiting for activity in the native terminal…");
                }
                for (i, row) in self.rows.iter().enumerate() {
                    let caption = format!(
                        "{}{}{}",
                        row.title,
                        if row.progress {
                            " · Working…"
                        } else if row.warning {
                            " · Failed"
                        } else {
                            ""
                        },
                        if row.detail.is_empty() {
                            String::new()
                        } else {
                            format!(" · {}", row.detail)
                        }
                    );
                    if row.child {
                        egui::CollapsingHeader::new(caption)
                            .id_salt(("worker", i, &row.key))
                            .show(ui, |ui| {
                                if !row.task.is_empty() {
                                    ui.weak(&row.task);
                                }
                                if !row.text.is_empty() {
                                    ui.label(&row.text);
                                    if ui
                                        .small_button("Copy quote for parent")
                                        .on_hover_text("Paste in the original terminal to reply")
                                        .clicked()
                                    {
                                        let body = row
                                            .text
                                            .chars()
                                            .take(700)
                                            .collect::<String>()
                                            .replace('\n', "\n> ");
                                        ui.ctx()
                                            .copy_text(format!("> {}\n> {body}\n\n", row.title));
                                    }
                                }
                            });
                    } else if row.title == "You" {
                        crate::desktop::message_row(ui, true, |ui| {
                            ui.strong(caption);
                            ui.add(egui::Label::new(&row.text).wrap().selectable(true));
                        });
                    } else if row.text.is_empty() {
                        ui.small(caption);
                    } else {
                        ui.colored_label(crate::widgets::accent(), caption);
                        ui.label(&row.text);
                        ui.add_space(6.);
                    }
                }
            });
    }
}
impl Panel {
    pub(super) fn show_history(&mut self) {
        self.display = false;
        self.selected.clear();
    }
    pub(in crate::desktop) fn set_root(&mut self, p: &std::path::Path) {
        self.root = p.into();
    }
    pub(in crate::desktop) fn poll(&mut self, ctx: &egui::Context) {
        let Some(w) = &self.watch else { return };
        ctx.request_repaint_after(Duration::from_millis(160));
        loop {
            match w.events.try_recv() {
                Ok(event) => {
                    if event["event"] == "closed" {
                        self.error = event["error"].as_str().unwrap_or("").into();
                        self.watch = None;
                        self.ended = true;
                        self.refresh = true;
                        break;
                    }
                    if event["event"] == "Stop" {
                        self.refresh = true;
                    }
                    self.feed.push(&event)
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.watch = None;
                    self.ended = true;
                    break;
                }
                Err(_) => break,
            }
        }
    }
    pub(super) fn draw(
        &mut self,
        ui: &mut egui::Ui,
        view: &View,
        row: Option<&Session>,
        tx: &Tx,
    ) -> bool {
        if self.refresh && !view.state.libraries.scanning {
            self.refresh = false;
            if !view.state.libraries.enabled.is_empty() {
                issue(tx, Action::Refresh)
            }
        }
        if !self.title.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.strong(&self.title);
                if self.ended {
                    ui.weak("Ended");
                }
                if ui
                    .small_button(if self.display {
                        "View history"
                    } else {
                        "View activity"
                    })
                    .clicked()
                {
                    self.display = !self.display;
                }
                if self.ended && ui.small_button("Dismiss").clicked() {
                    self.title.clear();
                    self.display = false;
                    self.error.clear();
                }
            });
            if !self.error.is_empty() {
                ui.colored_label(ui.visuals().warn_fg_color, &self.error);
            }
            if self.display {
                ui.small("Send messages and handle permissions in the native terminal. This preview stays on this device.");
                self.feed.show(ui);
                return true;
            }
            if !self.ended {
                return false;
            }
        }
        if row.is_some_and(|r| {
            !r.host.is_empty()
                || r.unavailable
                || r.archived
                || !matches!(r.kind.as_str(), "claude-code" | "codex")
        }) {
            return false;
        }
        let key = row.map_or("", |r| r.key.as_str());
        if let Some(url) = row.and_then(desktop_link)
            && !view.state.development_only
            && view.state.household_reserve == 0
            && ui
                .small_button("Open in Codex desktop")
                .on_hover_text(
                    "Open this local conversation in the desktop app. No message is sent.",
                )
                .clicked()
        {
            #[cfg(windows)]
            let opened = crate::desktop::shell_open_target(&url);
            #[cfg(not(windows))]
            let opened = std::process::Command::new(if cfg!(target_os = "macos") {
                "open"
            } else {
                "xdg-open"
            })
            .arg(&url)
            .spawn()
            .map(|_| ());
            if let Err(e) = opened {
                self.error = format!("Could not open Codex desktop. {e}");
            }
        }
        if !self.error.is_empty() && self.title.is_empty() {
            ui.weak(&self.error);
        }
        if self.selection != key {
            self.selected.clear();
            self.selection = key.into();
        }
        egui::CollapsingHeader::new(if row.is_some(){"Resume in terminal"}else{"Start a native session"}).id_salt(("native-launch",key)).show(ui,|ui|{
            ui.small("Opens your local CLI with its own sign-in and permissions. Close other writers to this session first.");
            let allowed:Vec<_>=view.models.iter().filter(|m|companion::valid(m)).collect();
            self.selected.retain(|m|allowed.contains(&m));
            if !allowed.is_empty(){
                ui.menu_button(format!("Allow delegation · {}",self.selected.len()),|ui|{
                    ui.set_max_width(270.);
                    ui.small("One text task per selected model. Cloud models receive task text. No worker tools or files.");
                    egui::ScrollArea::vertical().max_height(220.).show(ui,|ui|{
                        for model in allowed{
                            let mut yes=self.selected.contains(model);
                            if ui.add_enabled(yes||self.selected.len()<8,egui::Checkbox::new(&mut yes,view.state.model_label(model))).changed(){
                                if yes{self.selected.insert(model.clone());}else{self.selected.remove(model);}
                            }
                        }
                    });
                });
            }
            ui.horizontal_wrapped(|ui|{
                for kind in ["claude-code","codex"]{
                    if row.is_some_and(|r|r.kind!=kind){continue}
                    let blocked=kind=="codex" && (view.state.development_only || view.state.household_reserve>0);
                    if ui.add_enabled(!blocked,egui::Button::new(if kind=="codex"{"Open Codex CLI"}else{"Open Claude Code"})).on_disabled_hover_text("Blocked by workspace account protections").clicked(){
                        let sid=row.map(|r|r.sid.clone());
                        let folder=row.map_or_else(||Ok(self.root.clone()),crate::libraries::native::directory);
                        match folder.and_then(|folder|companion::start(self.root.clone(),companion::Session{kind:kind.into(),sid:sid.clone(),models:self.selected.iter().cloned().collect(),folder},true)){
                            Ok(w)=>{
                                self.title=format!("{} · {}",label(kind),row.map_or("New session",|r|r.title.as_str()));
                                self.feed=Feed{sid:sid.unwrap_or_default(),..Default::default()};
                                self.watch=Some(w);self.ended=false;self.error.clear();self.display=true;self.selected.clear();
                                ui.ctx().request_repaint();
                            }
                            Err(e)=>self.error=e.to_string()
                        }
                    }
                }
            });
        });
        false
    }
}

fn desktop_link(row: &Session) -> Option<String> {
    if row.kind != "codex" || !row.host.is_empty() || row.archived || row.unavailable {
        return None;
    }
    // Apply the same strict UUID check as native resume. Neither project paths
    // nor imported titles are permitted anywhere in the link.
    if !companion::launch::uuid(&row.sid) {
        return None;
    }
    Some(format!("codex://threads/{}", row.sid))
}

#[test]
fn desktop_only_opens_exact_local_codex_ids() {
    let mut s = Session {
        kind: "codex".into(),
        sid: "00000000-1111-4444-aaaa-123456789abc".into(),
        ..Default::default()
    };
    assert_eq!(
        desktop_link(&s).unwrap(),
        "codex://threads/00000000-1111-4444-aaaa-123456789abc"
    );
    s.host = "other".into();
    assert!(desktop_link(&s).is_none());
    s.host.clear();
    s.sid = "new?prompt=untrusted".into();
    assert!(desktop_link(&s).is_none());
}
