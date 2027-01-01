use super::*;
use crate::sync::placement::{Kind, LOCAL_DEVICE, Scope, Selection, Target, target_label};

pub(super) fn routes(
    ui: &mut egui::Ui,
    state: &crate::state::State,
    routes: &mut crate::sync::remote::delegation::Routes,
) -> Option<String> {
    use crate::sync::remote::delegation::{Ability, candidates, describe, sharing};
    let mut command = None;
    ui.collapsing("Delegation and failover",|ui|{
        let Some(sync)=&state.space else{ui.weak("Set up a pool under Settings › Sync first.");return;};
        ui.weak("The Bobbin runs here. Add executors in preferred order. Spindle skips unavailable choices before approval. A submitted job stays on its chosen device.");
        ui.weak("To add another executor, open Settings › Sync › Devices › Manage on it and share Bobbin capabilities. All pool members can read remote inputs and results.");
        for kind in Ability::ALL{
            ui.push_id(kind.key(),|ui|{
                ui.separator();
                ui.strong(kind.label());
                let me=&sync.identity.device.id;
                let mut local=sharing(sync,me,kind).is_some();
                if ui.checkbox(&mut local,"Make this computer available here").on_hover_text("Only makes this connection selectable for local routes. Save the Bobbin after adding a route.").changed(){
                    command=Some(format!("/remote {} home {}",if local{"share"}else{"unshare"},kind.key()));
                }
                let mut list=routes.get(&kind).cloned().unwrap_or_default();
                let mut edit=None;
                for (i,e) in list.iter().enumerate() {
                    ui.horizontal_wrapped(|ui|{
                        ui.label(format!("{}. {}",i+1,describe(sync,kind,e)));
                        if i>0 && ui.small_button("Move up").clicked(){edit=Some((i,true));}
                        if ui.small_button("Remove").clicked(){edit=Some((i,false));}
                    });
                }
                if let Some((i,up))=edit {if up{list.swap(i,i-1);}else{list.remove(i);}}
                for e in candidates(sync,kind){
                    if !list.contains(&e) && ui.button(format!("Add {}",describe(sync,kind,&e))).clicked(){
                        list.retain(|old|old.device!=e.device);
                        list.push(e);
                    }
                }
                if list.is_empty(){routes.remove(&kind);}else{routes.insert(kind,list);}
            });
        }
    });
    command
}

fn paired_devices(state: &crate::state::State, kind: Kind) -> Vec<(Target, String, bool)> {
    let Some(sync) = &state.space else {
        return Vec::new();
    };
    let mut devices: Vec<_> = sync
        .remote
        .platforms
        .iter()
        .filter(|(id, os)| *id != &sync.identity.device.id && kind.supports(os))
        .map(|(id, _)| {
            let paused = sync.paused || sync.source_paused(id);
            let name = sync.remote.host_label(id);
            let label = if paused {
                format!("{name} · Sync paused")
            } else {
                name
            };
            (Target::Device(id.clone()), label, paused)
        })
        .collect();
    devices.sort_by_cached_key(|(_, label, _)| label.to_lowercase());
    devices
}

/// Reserve space for the screen and chevron even with a long device name.
fn device_button(ui: &mut egui::Ui, device: &str, remote: bool) -> egui::Response {
    let title = format!("Run on · {device}");
    let available = ui.available_width().clamp(1., 270.);
    let compact = available < 205.;
    let label = if compact { device } else { &title };
    let mut job = egui::text::LayoutJob::simple(
        label.into(),
        egui::FontId::proportional(if compact { 13. } else { 14. }),
        ink(),
        (available - 48.).max(1.),
    );
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let text = ui.fonts(|fonts| fonts.layout_job(job));
    let show_name = available >= 82.;
    let width = if show_name { text.size().x + 48. } else { 44. }.min(available);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 32.), egui::Sense::click());
    let open = settings::ComposerMenu::current(ui.ctx()) == Some(settings::ComposerMenu::RunOn);
    let fill = if open {
        highlight()
    } else if response.hovered() || response.has_focus() {
        hover()
    } else {
        raised()
    };
    let paint = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
    paint.rect_filled(rect, 9, fill);
    let center = rect.left_center() + egui::vec2(14., 0.);
    draw_with(
        &paint,
        Icon::Screen,
        egui::Rect::from_center_size(center, egui::Vec2::splat(17.)),
        if remote || open { accent() } else { muted() },
    );
    if show_name {
        paint.galley(center + egui::vec2(12., -text.size().y * 0.5), text, ink());
    }
    draw_with(
        &paint,
        Icon::Chevron,
        egui::Rect::from_center_size(
            rect.right_center() - egui::vec2(12., 0.),
            egui::Vec2::splat(15.),
        ),
        muted(),
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, true, &title));
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(title)
}

pub(super) fn chat_width(ui: &egui::Ui, view: &crate::engine::View, chat: u64) -> f32 {
    if view.remote_threads.contains_key(&chat) || view.state.chat_host(chat).is_some() {
        18. + ui.spacing().item_spacing.x
    } else { 0. }
}

pub(super) fn indicator(ui:&mut egui::Ui,view:&crate::engine::View,scope:Scope){
    let state=&view.state;
    let (active,default)=match &scope {
        Scope::Chat(id)=>(view.remote_threads.get(id),state.chat_host(*id)),
        Scope::Project(path)=>(view.remote_threads.iter().find(|(id,_)|state.thread_data(**id)
            .is_some_and(|(t,_)|t.project.as_ref()==Some(path))).map(|(_,w)|w),state.project_host(path)),
    };
    let Some(id)=active.map(|r|r.host.as_str()).or(default) else{return;};
    let name=view.sync_devices.iter().find(|m|m.0==id).map(|m|m.1.clone())
        .unwrap_or_else(||target_label(state,Some(&Target::Device(id.into()))));
    let (rect,response)=ui.allocate_exact_size(egui::vec2(18.,22.),egui::Sense::hover());
    draw_with(ui.painter(),Icon::Screen,egui::Rect::from_center_size(rect.center(),egui::Vec2::splat(16.)),accent());
    if let Some(r)=active {
        if matches!(scope, Scope::Project(_)) {
            ui.painter().circle_filled(rect.right_top()+egui::vec2(-1.,3.),3.,accent());
        }
        response.on_hover_text(format!("{name} · {}",if r.reconnecting{"Reconnecting"}else{&r.work.status}));
    }else{response.on_hover_text(format!("Run on · {name}"));}
}

pub(super) fn project_picker(ui:&mut egui::Ui,view:&crate::engine::View,path:&std::path::Path,lead:Option<u64>)->Option<Selection>{
    let state=&view.state;
    let device=state.project_prompt_host(path);
    if state.space.is_none() && device.is_none(){return None;}
    let name=device.map(|id|view.sync_devices.iter().find(|d|d.0==id).map(|m|m.1.clone())
        .unwrap_or_else(||target_label(state,Some(&Target::Device(id.into()))))).unwrap_or_else(||LOCAL_DEVICE.into());
    let mut selected=match lead {
        Some(id) => state.placement.pinned(id).then(|| device.map_or(Target::Local, |d| Target::Device(d.into()))),
        None => state.placement.project_default(path).cloned(),
    };
    let before=selected.clone();
    let label=if selected.is_none() && lead.is_some(){format!("Automatic · {name}")}
        else if selected.is_none(){format!("Last active · {name}")}else{name};
    ui.horizontal(|ui|{
        ui.label("Run on");
        crate::widgets::InlineChoice::from_id_salt(("project-host",path)).width(ui.available_width().min(380.))
            .selected_text(label).show_ui(ui,|ui|{
                ui.selectable_value(&mut selected,None,if lead.is_some() {"Follow thread default"} else {"Last active device"});
                ui.selectable_value(&mut selected,Some(Target::Local),LOCAL_DEVICE);
                for (id,title,removed,local) in &view.sync_devices{
                    if !removed && !local {ui.selectable_value(&mut selected,Some(Target::Device(id.clone())),title);}
                }
            });
    });
    if device.is_some(){ui.weak("Project files and tools stay on the host. Conversation history syncs here.");}
    (selected!=before).then(|| match (lead, selected) {
        (Some(chat), Some(device)) => Selection::ChatDevice { chat, device },
        (Some(follow), None) => Selection::FollowLast { follow },
        (None, device) => Selection::ProjectDevice { project:path.to_owned(), device },
    })
}

impl Desktop {
    pub(super) fn run_on_picker(&mut self, ui: &mut egui::Ui) {
        use settings::ComposerMenu;
        let state = &self.view.state;
        let chat = state.chat_id;
        let selected = self
            .view
            .remote_threads
            .get(&chat)
            .map(|r| r.host.as_str())
            .or(state.chat_host(chat));
        let members = &self.view.sync_devices;
        let label = self.composer_destination();
        let busy = self.awaiting_submission()
            || self.view.working_in(chat)
            || state.requests.iter().any(|p| p.chat == chat);
        let button = device_button(ui, label, selected.is_some());
        #[cfg(test)]
        ui.ctx().data_mut(|data| {
            data.insert_temp(egui::Id::new("run-on-hit-target"), button.interact_rect)
        });
        let menu = ComposerMenu::RunOn;
        // The composer is drawn first. Let the tap on its shortcut finish before
        // opening the list, or the outside-click handler will close it immediately.
        if !ui.input(|i| i.pointer.any_click()) {
            menu.open_if_requested(ui, &button, &mut self.requested_composer_menu);
        }
        let mut pick = None;
        let mut follow = false;
        menu.show(ui, &button, 280., |ui, height| {
            // Size the list in a child UI. Resetting the parent height would move the
            // first device back over the menu title when the list grows after pairing.
            ui.vertical(|ui| {
                ui.set_max_height(height);
                egui::ScrollArea::vertical()
                    .max_height(height)
                    .show(ui, |ui| {
                        ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), |ui| {
                        if ui.add_enabled(!busy,egui::SelectableLabel::new(!state.placement.pinned(chat),"Follow project or last active device")).clicked(){
                            follow=true;
                        }
                            if ui
                                .add_enabled(
                                    !busy,
                                    egui::SelectableLabel::new(selected.is_none(), LOCAL_DEVICE),
                                )
                                .clicked()
                            {
                                pick = Some(Target::Local);
                            }
                            let mut paired: Vec<_> =
                                members.iter().filter(|m| !m.2 && !m.3).collect();
                            paired.sort_by_cached_key(|m| m.1.to_lowercase());
                            for (id, name, _, _) in paired {
                                let allowed = crate::sync::thread_live::permitted(state, id, chat);
                                let row =
                                    egui::SelectableLabel::new(selected == Some(id.as_str()), name);
                                let row = ui.add_enabled(!busy && allowed, row);
                                if row
                                .on_disabled_hover_text(if busy {
                                    "Wait for the current turn to finish before switching hosts."
                                } else {
                                    "Conversation sync must be enabled for this device and project."
                                })
                                .clicked()
                            {
                                pick = Some(Target::Device(id.clone()));
                            }
                            }
                        });
                    });
            });
        });
        if follow {
            self.save_execution_selection(Selection::FollowLast{follow:chat});
            ComposerMenu::dismiss(ui.ctx());
        } else if let Some(device) = pick {
            self.save_execution_selection(Selection::ChatDevice { chat, device });
            ComposerMenu::dismiss(ui.ctx());
        }
    }


    pub(super) fn save_execution_selection(&mut self, selection: Selection) {
        self.send(format!(
            "/run-on {}",
            serde_json::to_string(&selection).expect("Serializable execution selection")
        ));
    }

    pub(super) fn project_execution_panel(&mut self, ui: &mut egui::Ui, project: PathBuf) {
        if super::panel_header(ui, "Project execution", "Back") {
            self.project_execution = None;
            return;
        }
        egui::ScrollArea::vertical()
            .id_salt("execution-routes")
            .show(ui, |ui| {
                self.execution_routes(ui, Scope::Project(project));
            });
    }

    pub(super) fn execution_routes(&mut self, ui: &mut egui::Ui, scope: Scope) {
        let state = &self.view.state;
        let project = matches!(scope, Scope::Project(_));
        let has_project = matches!(&scope, Scope::Chat(id) if state.thread_data(*id).is_some_and(|(thread, _)| thread.project.is_some()));
        let mut change = None;
        let mut inventory = None;
        if project {
            ui.weak("Default devices for conversations in this project.");
        } else {
            ui.strong(format!(
                "Current chat · {}",
                state.thread.label(&state.history)
            ));
            ui.weak("Choose a default device or set one for a specific operation.");
        }
        ui.add_space(8.);
        for kind in std::iter::once(Kind::Default).chain(Kind::OPERATIONS) {
            let choice = state.placement.configured(&scope, kind);
            let effective = state.placement.effective(state, &scope, kind);
            let label = target_label(state, effective);
            let inherited = if kind == Kind::Default && has_project {
                "Use project default"
            } else {
                "Inherit"
            };
            egui::Frame::new()
                .fill(panel())
                .inner_margin(10)
                .corner_radius(8)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.strong(kind.label());
                    crate::widgets::InlineChoice::from_id_salt(("run-on", kind as u8))
                        .selected_text(if choice.is_some() {
                            label
                        } else {
                            format!("{inherited} · {label}")
                        })
                        .show_ui(ui, |ui| {
                            if ui.selectable_label(choice.is_none(), inherited).clicked() {
                                change = Some((kind, None));
                            }
                            if ui
                                .selectable_label(choice == Some(&Target::Local), LOCAL_DEVICE)
                                .clicked()
                            {
                                change = Some((kind, Some(Target::Local)));
                            }
                            for (device, label, _) in paired_devices(state, kind) {
                                if ui
                                    .selectable_label(choice == Some(&device), label)
                                    .clicked()
                                {
                                    change = Some((kind, Some(device)));
                                }
                            }
                        });
                    if let Some(sync) = &state.space
                        && let Some(Target::Device(id)) = effective
                        && sync
                            .remote
                            .platforms
                            .get(id)
                            .is_some_and(|os| !kind.supports(os))
                    {
                        ui.weak("Choose a different device for this operation.");
                    }
                    if let Some(sync) = &state.space
                        && let Some(Target::Device(id)) = effective
                        && sync.remote.platforms.contains_key(id)
                        && !sync.paused
                        && !sync.source_paused(id)
                        && ui.small_button("Check capabilities").clicked()
                    {
                        inventory = Some(id.clone());
                    }
                });
            ui.add_space(6.);
        }
        ui.weak("Remote jobs ask before sending files. On the destination, enable sandboxed jobs for this device in Sync settings.");
        if let Some((kind, target)) = change {
            self.save_execution_selection(Selection::Route(scope, kind, target));
        }
        if let Some(id) = inventory {
            self.send(format!("/remote inventory {id}"));
            self.project_execution = None;
            self.page = Page::Queue;
        } else if project && ui.button("Manage paired devices").clicked() {
            self.project_execution = None;
            self.open_section(super::settings::Section::Sync);
        }
    }

    pub(super) fn remote_jobs(&mut self, ui: &mut egui::Ui) {
        let Some(sync) = &self.view.state.space else {
            return;
        };
        let jobs = sync.remote.jobs();
        let reviews = crate::sync::remote::delegation::reviews(sync);
        if jobs.is_empty() && reviews.is_empty() {
            return;
        }
        let mut command = None;
        let mut export = None;
        ui.add_space(12.);
        ui.heading("Remote jobs");
        for (id, detail) in reviews {
            ui.push_id(&id, |ui| {
                ui.strong("Review incoming mail operation");
                ui.add(egui::Label::new(detail).wrap().selectable(true));
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Approve once here").clicked() {
                        command = Some(format!("/remote accept-step {id}"));
                    }
                    if ui.button("Decline").clicked() {
                        command = Some(format!("/remote decline-step {id}"));
                    }
                });
                ui.separator();
            });
        }
        for job in jobs.iter().enumerate().filter_map(|(i, j)| {
            (i < 24 || crate::sync::remote::delegation::uncertain(sync, j.id)).then_some(j)
        }) {
            let header = format!(
                "{} · {} · {}",
                job.label,
                sync.remote.host_label(job.host),
                job.status
            );
            egui::CollapsingHeader::new(header)
                .id_salt(("remote-job", job.id))
                .show(ui, |ui| {
                    ui.weak(format!("Job {}", &job.id[..12]));
                    if crate::sync::remote::delegation::uncertain(sync,job.id){
                        ui.weak("Check the executor, drafts, sent mail or image queue. Repeating an operation can duplicate it.");
                        if ui.button("I checked the outcome · allow a new request").clicked(){
                            command=Some(format!("/remote reconciled {}",job.id));
                        }
                    }
                    if let Some(detail) = job.detail {
                        ui.add(egui::Label::new(detail).wrap().selectable(true));
                    }
                    if job.output && ui.button("Save output").clicked() {
                        export = Some(job.id.to_owned());
                    }
                });
        }
        if let Some(cmd) = command {
            self.send(cmd);
        }
        if let Some(id) = export {
            self.send(format!("/remote save {id}"));
        }
    }
}
