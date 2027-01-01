use super::*;
use crate::libraries::{self, Action, Library, Session, issue, label};
use std::collections::BTreeMap;

type Tx = UnboundedSender<String>;

#[cfg(not(target_os = "android"))]
mod companion_ui;
mod links;
mod handoff;
mod origin;
#[cfg(not(target_os = "android"))]
mod run_in;
pub(super) use links::project_links;
pub(super) mod claude;

#[derive(Default)]
pub(super) struct Panel {
    #[cfg(not(target_os = "android"))]
    pub(super) companion: companion_ui::Panel,
    selected: String,
    origin: Option<origin::Lookup>,
    copy: Option<u64>,
    filter: String,
    provider: String,
    archive: bool,
    model: String,
    pub(super) reopen: Option<u64>,
    older: usize,
    transcript: bool,
    reading: claude::Reading,
    sharing: bool,
    confirm_all: Option<(String, String)>,
    compose: bool,
    drafts: BTreeMap<String, (String, String)>,
    pending: Option<(String, u64)>,
    handoff: Option<handoff::Form>,
}
fn when(time: i64) -> String {
    if time <= 0 {
        return String::new();
    }
    chrono::DateTime::from_timestamp(time, 0)
        .map(|v| {
            v.with_timezone(&chrono::Local)
                .format("%b %d · %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}
fn source(row: &Session) -> String {
    if row.host.is_empty() {
        label(&row.kind).into()
    } else {
        format!("{} · {}", label(&row.kind), row.host)
    }
}

impl Panel {
    pub(super) fn has_selection(&self) -> bool {
        !self.selected.is_empty()
    }
    pub(super) fn activate(&self, tx: &Tx) {
        issue(tx, Action::Open(self.selected.clone()));
    }
    pub(super) fn back(&mut self, tx: &Tx) -> bool {
        if let Some(form) = &self.handoff {
            if !form.pending() {
                self.handoff = None;
                issue(tx, Action::Inspect(None));
            }
            return true;
        }
        if self.selected.is_empty() {
            return false;
        }
        self.select(String::new(), tx);
        true
    }
    pub(super) fn begin_handoff(&mut self, tx: &Tx, id: u64) {
        self.select(String::new(), tx);
        self.handoff = Some(handoff::Form::new(libraries::handoff::Origin::Chat(id)));
    }
    pub(super) fn select(&mut self, key: String, tx: &Tx) {
        self.origin = None;
        self.copy = None;
        self.handoff=None;
        #[cfg(not(target_os = "android"))]
        self.companion.show_history();
        self.selected = key;
        self.confirm_all = None;
        self.older = 0;
        self.reading=Default::default();
        self.transcript=false;
        self.sharing = false;
        self.compose = false;
        self.activate(tx);
    }
    pub(super) fn list(&mut self, ui: &mut egui::Ui, lib: &Library, tx: &Tx, id: &str) {
        ui.push_id(id,|ui|{
            ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("Find a project or chat").desired_width(f32::INFINITY));
            ui.horizontal_wrapped(|ui|{
                egui::ComboBox::from_id_salt("connected-kind").width(117.)
                    .selected_text(if self.provider.is_empty(){"All sources"}else{label(&self.provider)})
                    .show_ui(ui,|ui|{
                        ui.selectable_value(&mut self.provider,String::new(),"All sources");
                        for (kind,title) in libraries::SOURCES {ui.selectable_value(&mut self.provider,kind.into(),title);}
                    });
                ui.checkbox(&mut self.archive,"Archived");
            });
            let q=self.filter.to_lowercase();
            let mut projects=BTreeMap::<_,Vec<&Session>>::new();
            for s in lib.index.entries.values().chain(lib.peers.values()){
                if (!self.archive && s.archived) || (!self.provider.is_empty() && self.provider!=s.kind){continue}
                let linked=lib.linked_project(s);
                if !q.is_empty() && !linked.is_some_and(|p|p.name.to_lowercase().contains(&q)) && !label(&s.kind).to_lowercase().contains(&q) && ![&s.title,&s.project,&s.folder,&s.host,&s.model].iter().any(|t|t.to_lowercase().contains(&q)) {continue}
                let group=match linked {
                    Some(p)=>(format!("Linked · {}",p.name),crate::projects::display_path(&p.path),String::new(),true),
                    None=>(s.project.clone(),s.folder.clone(),s.host.clone(),false),
                };
                projects.entry(group).or_default().push(s);
            }
            let mut groups:Vec<_>=projects.into_iter().collect();
            for (_,rows) in &mut groups {rows.sort_by_key(|s|std::cmp::Reverse(s.updated));}
            groups.sort_by_key(|(_,rows)|std::cmp::Reverse(rows[0].updated));
            let count=groups.iter().map(|(_,v)|v.len()).sum::<usize>();
            ui.weak(format!("{} projects · {count} chats",groups.len()));
            egui::ScrollArea::vertical().id_salt("groups").auto_shrink([false,false]).show(ui,|ui|{
                for (i,((project,folder,host,linked),rows)) in groups.into_iter().enumerate(){
                    let header=if host.is_empty(){project.clone()}else{format!("{project} · {host}")};
                    egui::CollapsingHeader::new(format!("{}   {}",header,rows.len()))
                        .id_salt((&project,&folder,&host,linked,!q.is_empty())).default_open(i==0 || !q.is_empty() || rows.iter().any(|s|s.key==self.selected))
                        .show(ui,|ui|{
                            if id!="side" && !folder.is_empty(){ui.small(&folder);}
                            let mut related=BTreeMap::<&str,Vec<&Session>>::new();
                            for row in &rows {
                                if row.kind=="claude-code" && !row.family.is_empty(){
                                    related.entry(&row.family).or_default().push(*row);
                                }
                            }
                            for row in rows {
                                let family=related.get(row.family.as_str()).filter(|v|v.len()>1);
                                if family.is_some_and(|v|v[0].key!=row.key){continue;}
                                let mut button=|ui:&mut egui::Ui,item:&Session,number:Option<usize>|{
                                    ui.horizontal(|ui|{
                                        super::source_badge::Badge::connected(item,lib.permits_send(&item.key)).show(ui);
                                        let title=match number {
                                            Some(n)=>format!("{n} · {} · {}",when(item.updated),item.title),
                                            None=>item.title.clone(),
                                        };
                                        let btn=egui::Button::new(title).frame(false).selected(item.key==self.selected).truncate();
                                        if ui.add_sized([ui.available_width(),27.],btn)
                                            .on_hover_text(format!("{}\n{}\n{}  {}",item.title,item.folder,source(item),when(item.updated))).clicked(){
                                            self.select(item.key.clone(),tx);
                                        }
                                    });
                                };
                                if let Some(siblings)=family {
                                    let heading=format!("{} sessions · {}",siblings.len(),row.title.chars().take(64).collect::<String>());
                                    egui::CollapsingHeader::new(heading).id_salt(("related",&row.family,&folder,&host))
                                        .default_open(!q.is_empty()).show(ui,|ui|{
                                            for (n,item) in siblings.iter().enumerate(){button(ui,item,Some(n+1));}
                                        });
                                }else{ button(ui,row,None); }
                            }
                        }).header_response.on_hover_text(folder);
                }
                if count==0 && !lib.scanning{
                    ui.weak(if lib.enabled.is_empty(){"Connect a harness on your computer or share a thread from a paired device."}
                        else{"No matching chats. Check the source, search and archive filters."});
                }
            });
        });
    }
    fn sync_options(&mut self, ui: &mut egui::Ui, state: &crate::state::State, tx: &Tx) {
        let lib = &state.libraries;
        if !libraries::SYNC_ALL_SOURCES
            .iter()
            .any(|kind| lib.enabled.contains(*kind))
        {
            return;
        }
        ui.separator();
        ui.strong("Sync all");
        let Some(pool) = &state.space else {
            self.confirm_all = None;
            ui.weak("Pair a device in Settings → Sync to share all chats from this computer.");
            return;
        };
        let scope = libraries::sync_scope(pool);
        ui.weak("Share read-only copies with every device in this sync pool. Turning this off keeps individual shares.");
        ui.push_id("sync-all", |ui| {
            ui.horizontal_wrapped(|ui| {
                for kind in libraries::SYNC_ALL_SOURCES {
                    if !lib.enabled.contains(kind) {
                        continue;
                    }
                    let mut on = lib.syncs_all(kind, &scope);
                    if ui.checkbox(&mut on, label(kind)).changed() {
                        self.sharing = false;
                        self.confirm_all = on.then(|| (kind.to_owned(), scope.clone()));
                        if !on {
                            issue(tx, Action::SyncAll(kind.into(), scope.clone(), false));
                        }
                    }
                }
            })
        });
        if let Some((kind, confirmed_scope)) = self.confirm_all.clone() {
            if confirmed_scope != scope
                || !lib.enabled.contains(&kind)
                || lib.syncs_all(&kind, &scope)
            {
                self.confirm_all = None;
                return;
            }
            let name = label(&kind);
            let count = lib
                .index
                .entries
                .values()
                .filter(|row| row.kind == kind)
                .count();
            ui.group(|ui|{
                ui.strong(format!("Sync all {name} chats?"));
                ui.label(format!("{count} found so far. Includes archived chats, future chats and new messages. Visible text can contain private information. Files stay separate. Copies may remain after you stop sharing."));
                ui.horizontal_wrapped(|ui|{
                    if ui.button(format!("Sync all {name} chats")).clicked(){
                        issue(tx,Action::SyncAll(kind,scope,true));
                        self.confirm_all=None;
                    }
                    if ui.button("Cancel").clicked(){self.confirm_all=None;}
                });
            });
        }
    }
    fn actions(&mut self, ui: &mut egui::Ui, row: &Session, view: &View, tx: &Tx, recent: &[crate::projects::Project]) {
        let state = &view.state;
        let lib = &state.libraries;
        let key = &row.key;
        let local = row.host.is_empty();
        links::picker(ui, lib, row, recent, tx);
        let all = local
            && state
                .space
                .as_ref()
                .is_some_and(|pool| lib.syncs_all(&row.kind, &libraries::sync_scope(pool)));
        ui.horizontal_wrapped(|ui| {
            if self.model.is_empty()
                || (self.model != state.model && !view.models.contains(&self.model))
            {
                self.model = state.model.clone();
            }
            egui::ComboBox::from_id_salt("connected-model")
                .width(170.)
                .selected_text(if self.model.is_empty() {
                    "Choose a model".into()
                } else {
                    state.model_label(&self.model)
                })
                .show_ui(ui, |ui| {
                    for m in &view.models {
                        if !state.hidden_models.contains(m) {
                            ui.selectable_value(&mut self.model, m.clone(), state.model_label(m));
                        }
                    }
                });
            let caption = if lib.branching {
                "Checking latest…"
            } else if lib.branches.contains_key(key) {
                "New branch"
            } else {
                "Branch in Spindle"
            };
            if ui
                .add_enabled(
                    !self.model.is_empty() && !lib.branching && lib.sending.is_none(),
                    egui::Button::new(caption),
                )
                .on_hover_text(if local {
                    "Refresh the source and start a separate Spindle chat."
                } else {
                    "Start a separate chat from the latest complete copy received on this device."
                })
                .clicked()
            {
                issue(tx, Action::Branch(key.clone(), self.model.clone()));
            }
            if local && let Some(pool) = &state.space {
                let shared = lib.shares.get(&format!("{}:{key}", row.kind))
                    == Some(&pool.identity.device.id);
                if all {
                    ui.weak(format!("Sync all · {}", label(&row.kind)))
                        .on_hover_text(if shared {
                            "Also shared individually. Turning off Sync all keeps this chat shared."
                        } else {
                            "Managed under Local libraries → Sync all."
                        });
                } else if shared {
                    if ui.button("Stop sharing").clicked() {
                        issue(tx, Action::Share(key.clone(), row.revision.clone(), false));
                    }
                } else if ui.button("Share…").clicked() {
                    self.sharing = !self.sharing;
                }
            }
            if local && !cfg!(target_os="android") && ui.add_enabled(lib.sending.is_none() && !lib.branching,
                egui::Button::new("Hand off…")).on_hover_text("Continue in another connected session after reviewing the text").clicked(){
                self.handoff=Some(handoff::Form::new(libraries::handoff::Origin::Native(key.clone())));
            }
        });
        if self.sharing && local && !all {
            ui.group(|ui|{
                ui.label("Share this conversation and future visible messages with all devices in this sync pool? No project files are included. Earlier copies may remain after sharing stops.");
                ui.horizontal_wrapped(|ui|{
                    if ui.button("Share this chat").clicked(){
                        issue(tx,Action::Share(key.clone(),row.revision.clone(),true));
                        self.sharing=false;
                    }
                    if ui.button("Cancel").clicked(){self.sharing=false;}
                });
            });
        }
        ui.weak("Branch replies stay in Spindle. Source updates leave your branch unchanged.");
        if lib.permits_send(key) {
            if row.kind == "codex" && (state.development_only || state.household_reserve > 0) {
                ui.weak("Connected send to Codex is blocked by your account protections.");
                return;
            }
            ui.toggle_value(&mut self.compose, "Send to original · Experimental");
            if self.compose {
                let name = label(&row.kind);
                ui.label(format!("Appends to this {name} session using its account and settings. Finish any active turn there first."));
                if matches!(row.kind.as_str(), "opencode" | "hermes") {
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        "The native harness can run tools with its own permissions.",
                    );
                }
                let (rev, text) = self.drafts.entry(key.clone()).or_default();
                if text.is_empty() || rev.is_empty() {
                    rev.clone_from(&row.revision);
                }
                let busy = lib.sending.is_some() || lib.branching || self.pending.is_some();
                ui.add_enabled(
                    !busy,
                    egui::TextEdit::multiline(text)
                        .id_salt(("native-draft", key))
                        .hint_text("Message for the original session")
                        .desired_rows(2)
                        .desired_width(f32::INFINITY),
                );
                if *rev != row.revision {
                    ui.label("This session changed. Review the new messages before sending.");
                    if ui
                        .add_enabled(!busy, egui::Button::new("I've reviewed the changes"))
                        .clicked()
                    {
                        rev.clone_from(&row.revision);
                    }
                } else if ui
                    .add_enabled(
                        !busy && !text.trim().is_empty(),
                        egui::Button::new(format!("Send via {name}")),
                    )
                    .clicked()
                {
                    self.pending = Some((key.clone(), lib.completed));
                    issue(tx, Action::Send(key.clone(), rev.clone(), text.clone()));
                }
            }
        }
    }
    fn acknowledge(&mut self, lib: &Library) {
        if let Some((key, previous)) = &self.pending
            && lib.sending.is_none()
        {
            if *previous != lib.completed {
                if let Some((done, true, _)) = &lib.feedback
                    && done == key
                {
                    self.drafts.remove(key);
                }
                self.pending = None;
            } else if lib.error.is_some() {
                self.pending = None;
            }
        }
    }
    pub(super) fn show(&mut self, ui: &mut egui::Ui, view: &View, tx: &Tx, recent: &[crate::projects::Project]) {
        let lib = &view.state.libraries;
        self.acknowledge(lib);
        self.resolve_origin(lib, tx);
        libraries::LAST_VIEW.store(
            crate::automation::now(),
            std::sync::atomic::Ordering::Relaxed,
        );
        ui.ctx().request_repaint_after(Duration::from_secs(3));

        ui.horizontal_wrapped(|ui| {
            if let Some(id) = self.copy
                && view.state.thread_data(id).is_some()
                && ui.button("← My copy").clicked()
            {
                self.reopen = Some(id);
            }
            if !self.selected.is_empty() && ui.button("← Projects").clicked() {
                self.back(tx);
            }
            if lib.sending.is_some() {
                ui.spinner();
                ui.label("Waiting for the original session…");
                if ui.button("Stop native reply").clicked() {
                    issue(tx, Action::Stop);
                }
            } else if lib.scanning {
                ui.spinner();
            } else if !cfg!(target_os = "android") && ui.button("Refresh")
                .on_hover_text("Check local libraries and reread the open local conversation.").clicked() {
                issue(tx, Action::Refresh);
            }
            if let Some(row) = lib.session(&self.selected) && row.host.is_empty() && row.read_at > 0 {
                ui.weak(format!("Source checked {}", when(row.read_at)));
            } else if lib.checked > 0 && self.selected.is_empty() {
                ui.weak(format!("Library checked {}", when(lib.checked)));
            }
        });
        if !cfg!(target_os = "android") {
            egui::CollapsingHeader::new("Local libraries").default_open(lib.enabled.is_empty()).show(ui,|ui|{
                ui.weak("Follow local histories. Sync and branching only read the original sessions.");
                ui.horizontal_wrapped(|ui|{
                    for (kind,name) in libraries::SOURCES {
                        let mut on=lib.enabled.contains(kind);
                        if ui.add_enabled(lib.sending.is_none(),egui::Checkbox::new(&mut on,name)).changed(){
                            if !on && lib.session(&self.selected).is_some_and(|s|s.kind==kind && s.host.is_empty()){
                                self.selected.clear();
                            }
                            issue(tx,Action::Source(kind.into(),on));
                        }
                    }
                });
                if !lib.enabled.is_empty() {
                    self.sync_options(ui,&view.state,tx);
                    ui.separator();
                    ui.strong("Connected send · Experimental");
                    ui.weak("Off by default. Allow explicit replies through each local app’s account and permissions. Shared copies stay read-only.");
                    ui.push_id("connected-send",|ui|ui.horizontal_wrapped(|ui|{
                        for (kind,name) in libraries::SOURCES {
                            if lib.enabled.contains(kind) {
                                let mut on=lib.connected_send.contains(kind);
                                if ui.checkbox(&mut on,name).changed(){
                                    self.compose=false;
                                    issue(tx,Action::ConnectedSend(kind.into(),on));
                                }
                            }
                        }
                    }));
                }
            });
        }
        if let Some(e) = &lib.error {
            ui.colored_label(ui.visuals().warn_fg_color, e);
        }
        self.origin_status(ui, lib);
        for (kind, e) in &lib.index.errors {
            ui.weak(format!("{} · {e}", label(kind)));
        }
        if lib.index.remaining != 0 && !lib.sync_all.is_empty() {
            ui.weak(format!(
                "Preparing chats for sync · {} remaining",
                lib.index.remaining
            ));
        }
        if lib.index.skipped != 0 {
            ui.weak(format!(
                "{} unreadable or incomplete sessions · retrying automatically",
                lib.index.skipped
            ));
        }
        ui.separator();
        if let Some(form)=&mut self.handoff {
            if let Some(key)=form.show(ui,view,tx){self.select(key,tx);}
            return;
        }
        #[cfg(not(target_os = "android"))]
        if self.companion.draw(ui, view, lib.session(&self.selected), tx) {
            return;
        }
        if self.selected.is_empty() {
            ui.heading("Projects and conversations");
            if !cfg!(target_os="android") && !view.state.history.is_empty() && !lib.enabled.is_empty()
                && ui.add_enabled(lib.sending.is_none() && !lib.branching,egui::Button::new("Hand off current Spindle chat…"))
                    .on_hover_text(view.state.thread.label(&view.state.history)).clicked(){
                self.begin_handoff(tx, view.state.chat_id);
            }
            self.list(ui, lib, tx, "main");
            return;
        }
        let Some(row) = lib.session(&self.selected) else {
            ui.label(
                "This session is unavailable. Check the source computer or choose another thread.",
            );
            return;
        };
        ui.strong(&row.title);
        ui.horizontal_wrapped(|ui| {
            super::source_badge::Badge::connected(row,lib.permits_send(&row.key)).show(ui);
            ui.colored_label(
                crate::widgets::accent(),
                if lib.permits_send(&row.key) {
                    "Connected send · Experimental"
                } else if row.host.is_empty() {
                    "Read-only source"
                } else {
                    "Read-only · copy from device"
                },
            );
            ui.label(source(row));
            ui.label(&row.project);
            if !row.model.is_empty() {
                ui.weak(&row.model);
            }
            if row.updated > 0 {
                ui.weak(when(row.updated));
            }
        });
        if !row.folder.is_empty() {
            ui.weak(&row.folder);
        }
        if let Some((id, rev)) = lib.branches.get(&row.key)
            && view.state.thread_data(*id).is_some()
        {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(!lib.branching, egui::Button::new("Open my branch"))
                    .clicked()
                {
                    self.reopen = Some(*id);
                }
                if !row.revision.is_empty() && rev != &row.revision {
                    ui.weak("Source updated since your last branch.");
                }
            });
        }
        if let Some((key, ok, message)) = &lib.feedback
            && key == &row.key
        {
            ui.colored_label(
                if *ok {
                    crate::widgets::accent()
                } else {
                    ui.visuals().warn_fg_color
                },
                message,
            );
        }
        if row.unavailable {
            ui.label("Waiting for a complete transcript. Showing the last available messages.");
            if row.lines.is_empty() { return; }
        } else if row.catching_up {
            ui.weak("More messages arrived during this check. Catching up…");
        }
        if row.history_gap {
            ui.weak("Earlier turns from the original Codex thread are unavailable on this device.");
        }
        if row.lines.is_empty() && row.inherited.is_empty() {
            ui.spinner();
            ui.label("Loading history…");
            return;
        }
        let claude=row.kind=="claude-code" || row.kind=="claude";
        if claude{
            ui.horizontal_wrapped(|ui|{
                ui.selectable_value(&mut self.transcript,false,"Conversation");
                ui.selectable_value(&mut self.transcript,true,"Transcript")
                    .on_hover_text("Show the original visible messages in order, including notices.");
                if !row.host.is_empty(){ui.weak("Agent details stay on the source device.");}
            });
        }
        let room = (ui.available_height()
            - if lib.permits_send(&row.key) {
                if self.compose { 290. } else { 178. }
            } else if ui.available_width() < 600. {
                146.
            } else {
                98.
            })
        .max(80.);
        let start = (row.inherited.len() + row.lines.len()).saturating_sub(self.older + 40);
        egui::ScrollArea::vertical()
            .id_salt(("native-history", &row.key, self.transcript))
            .stick_to_bottom(true)
            .max_height(room)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if claude && !self.transcript {
                    self.reading.show(ui,row);
                    return;
                }
                if let Some(jobs)=row.delegates.as_ref().filter(|jobs|!jobs.is_empty()) {
                    egui::CollapsingHeader::new(format!("Delegated work · {}",jobs.len()))
                        .id_salt(("local-jobs",&row.key))
                        .show(ui,|ui| {
                            for (i,job) in jobs.iter().enumerate() {
                                if row.inherited_jobs > 0 {
                                    if i == 0 { ui.weak("Original thread"); }
                                    if i == row.inherited_jobs { ui.weak("This branch"); }
                                }
                                let status = if job.failed {"Failed"} else if job.answer.is_empty() {"No saved reply"} else {"Replied"};
                                egui::CollapsingHeader::new(format!("{} · {status}",job.model.trim_start_matches("@ollama-cloud/")))
                                    .id_salt(i).show(ui,|ui| {
                                        ui.weak(&job.task);
                                        ui.label(&job.answer);
                                        if !job.answer.is_empty() && ui.small_button("Copy quote for parent").clicked() {
                                            let body=job.answer.chars().take(700).collect::<String>().replace('\n',"\n> ");
                                            ui.ctx().copy_text(format!("> {}\n> {body}\n\n",job.model));
                                        }
                                    });
                            }
                        });
                }
                if start > 0
                    && ui
                        .button(format!("Show earlier messages · {start} remaining"))
                        .clicked()
                {
                    self.older += 40;
                }
                for (i, l) in row.inherited.iter().chain(row.lines.iter()).enumerate().skip(start) {
                    if !row.inherited.is_empty() {
                        if i == start && i < row.inherited.len() {
                            ui.weak("Original thread · shown only on this device");
                        }
                        if i == row.inherited.len() {
                            ui.separator();
                            ui.weak("This branch");
                        }
                    }
                    if l.role == "user" {
                        ui.strong("You");
                    } else {
                        ui.colored_label(crate::widgets::accent(), label(&row.kind));
                    }
                    ui.add(egui::Label::new(&l.content).wrap().selectable(true));
                    ui.add_space(10.);
                }
            });
        if row.lines.is_empty() || row.unavailable || row.catching_up {
            return;
        }
        ui.separator();
        egui::ScrollArea::vertical()
            .id_salt("connected-actions")
            .show(ui, |ui| self.actions(ui, row, view, tx, recent));
    }
}

#[test]
fn connected_views_fit_narrow_and_desktop_panels() {
    use crate::libraries::{Index, Line};
    let mut v = View::default();
    v.models.push("example".to_owned());
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let mut index = Index::default();
    let row = Session {
        key: "thread".into(),
        project: "Example".into(),
            folder: "/workspace/Example".into(),
        title: "Two turns".into(),
        revision: "version".into(),
        kind: "claude-code".into(),
        lines: std::sync::Arc::new(vec![
            Line {
                role: "user".into(),
                content: "Hello".into(),
            },
            Line {
                role: "assistant".into(),
                content: "Welcome".into(),
            },
        ]),
        ..Default::default()
    };
    index.entries.insert(row.key.clone(), row);
    v.state.libraries.index = std::sync::Arc::new(index);
    v.state.libraries.enabled.insert("claude-code".into());
    v.state.libraries.enabled.insert("codex".into());
    v.state.libraries.enabled.insert("opencode".into());
    let pool = crate::sync::adapter::SyncState::new(
        crate::sync::space::Space::create("desk", None).unwrap().id,
    );
    let scope = libraries::sync_scope(&pool);
    v.state.space = Some(pool);
    for enabled in [false, true] {
        if enabled {
            v.state
                .libraries
                .sync_all
                .insert("claude-code".into(), scope.clone());
            v.state
                .libraries
                .connected_send
                .insert("claude-code".into());
        }
        for width in [320., 1040.] {
            for selected in ["", "thread"] {
                let mut panel = Panel {
                    selected: selected.into(),
                    confirm_all: Some(("codex".into(), scope.clone())),
                    compose: enabled,
                    ..Default::default()
                };
                let ctx = egui::Context::default();
                let out = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 670.),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            if selected.is_empty() {
                                panel.sync_options(ui, &v.state, &tx);
                            }
                            panel.show(ui, &v, &tx, &[]);
                            assert!(
                                ui.min_rect().width() <= width,
                                "overflow {width} {:?}",
                                ui.min_rect()
                            );
                        });
                    },
                );
                assert!(!out.shapes.is_empty());
                assert_eq!(
                    panel.drafts.contains_key("thread"),
                    enabled && selected == "thread" && !cfg!(target_os = "android")
                );
            }
        }
    }
    assert!(rx.try_recv().is_err());
}

#[test]
fn clear_draft_only_after_a_verified_send() {
    let mut lib = Library::default();
    let mut panel = Panel::default();
    panel
        .drafts
        .insert("one".into(), ("rev".into(), "draft".into()));
    for ok in [false, true] {
        panel.pending = Some(("one".into(), lib.completed));
        lib.sending = Some("one".into());
        panel.acknowledge(&lib);
        assert!(panel.drafts.contains_key("one"));
        lib.sending = None;
        lib.completed += 1;
        lib.feedback = Some(("one".into(), ok, "result".into()));
        panel.acknowledge(&lib);
        assert_eq!(panel.drafts.is_empty(), ok);
        assert!(panel.pending.is_none());
    }
}
