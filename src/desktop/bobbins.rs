use super::*;
use crate::bobbins::{AssignmentDraft, Draft, Picture, Profile, home};
mod sigil;
mod companion;
mod desk;
pub(super) use desk::compose_reply;
mod workspace;
pub(super) use workspace::review_suggestions;
mod mirrors;
mod interview;
mod sharing;
#[cfg(test)]
mod creator_tests;
#[cfg(test)]
pub(crate) use creator_tests::launch_test_forge;
use sigil::Activity;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicBool, Ordering},
};

const PALETTE: [(Color, &str); 6] = [
    (Color::from_rgb(86, 186, 146), "Jade"),
    (Color::from_rgb(104, 151, 226), "Blue"),
    (Color::from_rgb(171, 135, 222), "Violet"),
    (Color::from_rgb(233, 171, 112), "Amber"),
    (Color::from_rgb(213, 123, 151), "Rose"),
    (Color::from_rgb(118, 173, 179), "Teal"),
];
const PICKER_WIDTH: f32 = 520.;

#[derive(Clone, Copy, Default, PartialEq)]
enum Tab {
    #[default]
    Overview,
    Assignments,
    Runs,
    Notebook,
    Memory,
    Settings,
    Appearance,
    Export,
}

#[derive(Default)]
pub(super) struct Screen {
    selected: Option<String>,
    tab: Tab,
    search: String,
    filter: String,
    project_filter: Option<PathBuf>,
    projects: Option<Vec<crate::projects::Project>>,
    editor: Option<Editor>,
    message: String,
    project_message: Option<String>,
    sent_chat: Option<u64>,
    assignment: Option<(Option<String>, AssignmentDraft)>,
    schedule: Option<ScheduleForm>,
    steering: Option<(u64, String)>,
    deleting: Option<String>,
    notebook: Option<(u64, String)>,
    reset_memory: bool,
    handoff: Option<desk::Handoff>,
    importing: bool,
    import_file: String,
    import_error: String,
    export: Option<sharing::Export>,
    brief: Option<(u64, String)>,
    art: Artwork,
}

#[derive(Default)]
struct Artwork {
    photos: BTreeMap<String, Option<egui::TextureHandle>>,
    shells: sigil::Textures,
    companions: [[Option<egui::TextureHandle>; 2]; companion::COLLECTIONS.len()],
    sheets: BTreeMap<String, Option<egui::TextureHandle>>,
}

#[derive(Clone, Copy, Default)]
struct Look<'a> {
    activity: Activity,
    blink: bool,
    model: Option<&'a str>,
    demo_rate: Option<f32>,
}

struct Editor {
    key: Option<String>,
    revision: Option<u64>,
    draft: Draft,
    appearance: bool,
    file: String,
    prompt: String,
    artwork: Vec<String>,
    job: Option<AssetJob>,
    feedback: String,
    saving: Option<std::time::Instant>,
    demo_rate: f32,
    preview: Activity,
    collection: usize,
    starters: Vec<AssignmentDraft>,
    imported: bool,
    follow_form: bool,
    blink: bool,
    welcome: bool,
    greeting: String,
    starting: Option<u64>,
}

struct AssetJob {
    receive: Receiver<anyhow::Result<Vec<String>>>,
    cancel: Arc<AtomicBool>,
}
impl Drop for AssetJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

struct ScheduleForm {
    key: String,
    when: String,
    interval: i64,
    skip_missed: bool,
}

fn send(app: &mut Desktop, command: Value) {
    app.send(format!("/bobbin {command}"));
}

fn label(app: &Desktop, model: &str) -> String {
    if model.is_empty() {
        return "Select a model".into();
    }
    let (provider, tag) = route(model);
    format!("{} / {tag}", app.provider_name(provider))
}

// The native keyboard resizes the outer viewport. The reply editor can
// also have an inner scrollbar, so reveal the controls from the outer UI.
fn follow_input(ui: &mut egui::Ui, edit: &egui::Response, bottom: f32) {
    if !edit.has_focus() || !mobile_navigation(ui.ctx()) { return; }
    let key = edit.id.with("bobbin-viewport");
    let height = ui.clip_rect().height();
    let shrank = ui.data_mut(|data| {
        let previous = data.get_temp::<f32>(key);
        data.insert_temp(key, height);
        previous.is_none_or(|old| old > height)
    });
    if (shrank || edit.gained_focus() || edit.changed()) && bottom > ui.clip_rect().bottom() {
        let mut rect = edit.rect;
        rect.max.y = bottom;
        rect.min.y = rect.min.y.max(bottom - 180.);
        ui.scroll_to_rect(rect, Some(egui::Align::Max));
    }
}

fn field(
    ime: &mut android_ime::ComposerIme,
    ui: &mut egui::Ui,
    label: &str,
    value: &mut String,
    rows: usize,
) {
    ui.label(label);
    let response = ime.multiline(ui, ("bobbin", label), value, |edit| {
        edit.desired_width(f32::INFINITY)
            .desired_rows(rows)
            .char_limit(if rows == 1 { 240 } else { 6_000 })
    });
    if label == "Message" {
        follow_input(ui, &response, response.rect.bottom() + 54.);
    }
    ui.add_space(6.);
}

fn tile(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(raised())
        .stroke(egui::Stroke::new(1_f32, line()))
        .corner_radius(12.)
        .inner_margin(14)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            body(ui);
        });
    ui.add_space(8.);
}

fn initials(name: &str) -> String {
    name.split_whitespace()
        .take(2)
        .filter_map(|word| word.chars().next())
        .flat_map(char::to_uppercase)
        .take(3)
        .collect()
}

fn picture(
    ui: &mut egui::Ui,
    draft: &Draft,
    artwork: &mut Artwork,
    length: f32,
    look: Look<'_>,
) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(length, length), egui::Sense::hover());
    if !ui.is_rect_visible(rect) { return; }
    avatar_body(ui, rect, draft, artwork, look);
    if draft.sigil_badge && !draft.standalone_sigil() && length >= 56. {
        // Keep compact roster marks legible without covering the avatar's face.
        let side = (length * 0.40).clamp(27., 86.);
        let badge = egui::Rect::from_min_size(rect.max - egui::vec2(side,side),egui::vec2(side,side));
        ui.painter_at(rect).circle_filled(badge.center(),side*0.5,Color::from_rgb(18,24,31));
        let color = PALETTE.get(draft.color).unwrap_or(&PALETTE[0]).0;
        sigil::preview(ui,badge,&mut artwork.shells,draft,color,look);
    }
}

fn avatar_body(ui:&mut egui::Ui,rect:egui::Rect,draft:&Draft,artwork:&mut Artwork,look:Look<'_>) {
    let length=rect.width();
    if (draft.picture == Picture::Companion && draft.avatar.is_none()) || draft.picture == Picture::Sheet {
        companion::draw(ui, rect, artwork, draft, look.activity, look.blink);
        return;
    }
    let paint = ui.painter_at(rect);
    let color = PALETTE.get(draft.color).unwrap_or(&PALETTE[0]).0;
    paint.rect_filled(rect, length * 0.24, color.gamma_multiply(0.23));
    let assets = &mut artwork.photos;
    if let Some(key) = &draft.avatar {
        if assets.len() >= 64 && !assets.contains_key(key) {
            assets.clear();
        }
        let image = assets.entry(key.clone()).or_insert_with(|| {
            let file = crate::bobbins::avatar_path(key).ok()?;
            let bytes = std::fs::read(file).ok()?;
            if bytes.len() > 512 * 1024 {
                return None;
            }
            let image = image::load_from_memory(&bytes).ok()?.to_rgba8();
            if image.dimensions() != (256, 256) {
                return None;
            }
            Some(ui.ctx().load_texture(
                format!("Bobbin {key}"),
                egui::ColorImage::from_rgba_unmultiplied([256, 256], image.as_raw()),
                egui::TextureOptions::LINEAR,
            ))
        });
        if let Some(image) = image {
            paint.image(
                image.id(),
                rect.shrink(2.),
                egui::Rect::from_min_max(egui::pos2(0., 0.), egui::pos2(1., 1.)),
                Color::WHITE,
            );
            return;
        }
    }
    let c = rect.center();
    let p = |x: f32, y: f32| c + egui::vec2(x, y) * length;
    let stroke = egui::Stroke::new(length * 0.05, color);
    match draft.picture {
        Picture::Sigil | Picture::Character => {
            sigil::preview(ui, rect, &mut artwork.shells, draft, color, look);
        }
        Picture::Initials | Picture::Companion | Picture::Sheet => {
            paint.text(
                c,
                egui::Align2::CENTER_CENTER,
                initials(&draft.name),
                egui::FontId::proportional(length * 0.36),
                color,
            );
        }
        Picture::Spool => {
            for y in [-0.26, 0.26] {
                paint.line_segment([p(-0.25, y), p(0.25, y)], stroke);
            }
            for x in [-0.18, 0.18] {
                paint.line_segment([p(x, -0.26), p(x, 0.26)], stroke);
            }
            for y in [-0.10, 0., 0.10] {
                paint.line_segment([p(-0.18, y + 0.05), p(0.18, y - 0.05)], stroke);
            }
        }
        Picture::Shuttle => {
            paint.add(egui::Shape::closed_line(
                vec![p(-0.30, 0.), p(0., -0.19), p(0.30, 0.), p(0., 0.19)],
                stroke,
            ));
            paint.circle_filled(c, length * 0.076, color);
        }
        Picture::Loop => {
            paint.circle_stroke(p(-0.13, -0.08), length * 0.18, stroke);
            paint.circle_stroke(p(0.13, 0.08), length * 0.18, stroke);
        }
    }
}

fn run_activity(view: &View, chat: u64, run: &crate::bobbins::Run) -> Activity {
    use crate::bobbins::Status;
    if !run.status.active() {
        return match run.status {
            Status::Done => Activity::Complete,
            Status::Failed | Status::Interrupted => Activity::Failed,
            _ => Activity::Ready,
        };
    }
    if run.awaiting_answer.is_some() {
        Activity::NeedsAnswer
    } else if view.state.requests.iter().any(|request| request.chat == chat && !request.approved) {
        Activity::NeedsApproval
    } else if matches!(view.stop, Some(crate::engine::StopTarget::Tool { chat: owner, .. }) if owner == chat) {
        Activity::UsingTools
    } else if run.held_task.is_some() {
        Activity::Paused
    } else if run.sleeping(&view.state, chat) {
        Activity::Sleeping
    } else if run.status == Status::Running {
        Activity::Working
    } else {
        Activity::Queued
    }
}

fn profile_activity(view: &View, id: &str, profile: &Profile) -> Activity {
    desk::focus(view, id).map_or_else(|| idle_activity(view, profile), |(_, activity)| activity)
}

fn idle_activity(view: &View, profile: &Profile) -> Activity {
    if profile.paused || profile.archived { return Activity::Paused; }
    if !view.models.contains(&profile.draft.model) { return Activity::Unavailable; }
    Activity::Ready
}

fn choice<T: Copy + Eq>(ui: &mut egui::Ui, caption: &str, value: &mut T, options: &[(T, &'static str)]) {
    ui.vertical(|ui| {
        ui.label(caption);
        egui::ComboBox::from_id_salt(caption)
            .selected_text(sigil::name(options, *value))
            .show_ui(ui, |ui| {
                for &(option, name) in options {
                    ui.selectable_value(value, option, name);
                }
            });
    });
}

impl Desktop {
    pub(super) fn bobbin_sidebar(&mut self, ui: &mut egui::Ui) {
        let screen = &mut self.bobbins;
        if screen.editor.is_some() || screen.handoff.is_some() {
            if ui.button("Resume Bobbin setup").clicked() {
                self.navigate_to(Page::Bobbins);
            }
            return;
        }
        let mut open = false;
        let mut task = None;
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 32. - ui.spacing().item_spacing.x).max(30.);
            if thread_view::thread_button(ui, Text::new("All Bobbins").size(14.).strong(),
                egui::vec2(width, 32.), self.page == Page::Bobbins && screen.selected.is_none()).clicked() {
                screen.selected = None;
                screen.project_filter = None;
                screen.filter.clear();
                screen.search.clear();
                open = true;
            }
            if small(ui, Icon::New, &super::Hotkey::NewBobbin.hint(&self.view.state.preferences, "New Bobbin")) {
                screen.start_new(self.view.state.model.clone(), None);
                open = true;
            }
        });
        let mut profiles: Vec<_> = self.view.state.bobbins.profiles.iter()
            .filter(|(_, p)| !p.archived).collect();
        profiles.sort_by_cached_key(|(_, p)| (!p.pinned, p.draft.name.to_lowercase()));
        if profiles.is_empty() && self.view.state.space.as_ref().is_none_or(|s|s.bobbin.mirrors.is_empty()) {
            ui.weak("Use + to create a Bobbin.");
        }
        let activities = desk::attention(&self.view);
        for (id, profile) in profiles {
            let activity = activities.get(id.as_str()).and_then(|(_, focus)| *focus)
                .map_or_else(|| idle_activity(&self.view, profile), |(_, a)| a);
            let selected = self.page == Page::Bobbins && screen.selected.as_ref() == Some(id);
            ui.push_id(id, |ui| ui.horizontal(|ui| {
                picture(ui, &profile.draft, &mut screen.art, 30., Look {activity, ..Default::default()});
                let size = egui::vec2(ui.available_width(), if mobile_navigation(ui.ctx()) {42.} else {34.});
                let name = &profile.draft.name;
                if thread_view::thread_button(ui, Text::new(name).size(14.), size, selected)
                    .on_hover_text(format!("{name} · {}", activity.label())).clicked() {
                    screen.select(id, Tab::Overview);
                    open = true;
                }
            }));
            if screen.selected.as_ref() == Some(id) {
                ui.indent(("work",id), |ui| {
                    let rows = self.view.state.bobbins.runs.iter().rev().filter(|(chat,r)|r.bobbin==*id &&
                        self.view.state.thread_data(**chat).is_some_and(|(t,_)|!t.archived));
                    let tasks=rows.filter(|(_,r)|r.assignment.is_some() || r.handed_from.is_some() || r.interview)
                        .map(|(&chat,r)|(Some(chat),r.title.as_str(),r.status.active(),false)).collect();
                    let (show, chat) = screen.tree(ui, id, tasks, self.page, self.view.state.chat_id);
                    open |= show;
                    task = chat;
                });
            }
        }
        if let Some(sync)=&self.view.state.space {
            for (key,m) in &sync.bobbin.mirrors {
                if screen.remote_row(ui,key,m) { open=true; }
                if screen.selected.as_ref()==Some(key) {
                    ui.indent(("remote-work",key),|ui|{
                        let tasks=m.card.tasks.iter().filter(|t|t.assignment || t.interview)
                            .map(|t|(crate::sync::thread_live::start_chat(&self.view.state,&t.chat),t.title.as_str(),t.status.active(),t.home_only)).collect();
                        let (show,chat)=screen.tree(ui,key,tasks,self.page,self.view.state.chat_id);
                        open |= show;
                        if chat.is_some(){task=chat;}
                    });
                }
            }
        }
        if let Some(chat) = task {
            desk::open_run(self,chat);
        } else if open {
            self.navigate_to(Page::Bobbins);
        }
    }

    pub(super) fn bobbins_page(&mut self, ui: &mut egui::Ui) {
        let mut screen = std::mem::take(&mut self.bobbins);
        let lane = super::chat_layout::Layout::reader(ui.available_rect_before_wrap(), false).column;
        // Keep the column clip fixed to the viewport as its contents scroll.
        super::chat_layout::column(ui, lane, |ui| {
            egui::ScrollArea::vertical()
                .id_salt(("bobbins", &screen.selected, screen.tab as u8))
                .show(ui, |ui| screen.render(self, ui));
        });
        self.bobbins = screen;
    }

    pub(super) fn bobbin_run_footer(&mut self, ctx: &egui::Context, lane: egui::Rangef) {
        let chat = self.view.state.chat_id;
        let run = &self.view.state.bobbins.runs[&chat];
        let activity = run_activity(&self.view, chat, run);
        let (back, reply, cancel) = egui::TopBottomPanel::bottom("bobbin-run")
            .frame(egui::Frame::new().fill(panel()).inner_margin(10))
            .show(ctx, |ui| super::chat_layout::column(ui, lane, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let back = control(ui, Icon::Back, "Bobbin runs", egui::vec2(126., 30.), false)
                        .clicked();
                    picture(ui, &run.configuration, &mut self.bobbins.art, 30., Look {
                        activity,
                        model: run.actual_model.as_deref(),
                        ..Default::default()
                    });
                    ui.strong(&run.configuration.name);
                    ui.weak(if run.status.active() { activity.label() } else { run.status.label() });
                    (
                        back,
                        !run.status.active() && self.view.state.bobbins.profiles.contains_key(&run.bobbin)
                            && ui.button("Messages").clicked(),
                        run.status.active() && ui.button("Cancel run").clicked(),
                    )
                })
                .inner
            }))
            .inner;
        if back || reply {
            self.bobbins.editor = None;
            self.bobbins.select(&run.bobbin, if reply { Tab::Overview } else { Tab::Runs });
            self.page = Page::Bobbins;
        }
        if cancel {
            send(self, json!({"action":"cancel","chat":chat}));
        }
    }
}

impl Screen {
    pub(super) fn for_project(&mut self, path: PathBuf, text: String) {
        self.selected = None;
        self.handoff = None;
        self.notebook = None;
        self.editor = None;
        self.project_filter = Some(path);
        self.project_message = Some(text);
        self.filter.clear();
        self.search.clear();
    }

    fn render(&mut self, app: &mut Desktop, ui: &mut egui::Ui) {
        ui.set_max_width(ui.available_width().min(980.));
        if self.projects.is_none() {
            self.refresh_projects(&app.root);
        }
        if let Some(mut handoff) = self.handoff.take() {
            if handoff.render(app, ui) { self.handoff = Some(handoff); }
        } else if let Some(mut editor) = self.editor.take() {
            if editor.render(self, app, ui) {
                self.editor = Some(editor);
            }
        } else if let Some(key) = self.selected.clone().filter(|key| key.contains('/')) {
            self.remote(app,ui,&key);
        } else if let Some((id, profile)) = self.selected.clone().and_then(|id| {
            app.view
                .state
                .bobbins
                .profiles
                .get(&id)
                .cloned()
                .map(|profile| (id, profile))
        }) {
            self.detail(app, ui, &id, &profile);
        } else {
            self.roster(app, ui);
        }
        if app.notice.starts_with("Error:") || app.notice.starts_with("Bobbin schedule paused:") || app.notice.starts_with("Copy saved to Spindle Notes") {
            ui.add_space(6.);
            ui.colored_label(accent(), &app.notice);
        }
    }

    fn refresh_projects(&mut self, root: &std::path::Path) {
        let current = crate::projects::existing(root).ok().flatten();
        self.projects = Some(crate::projects::library(current.as_ref()).unwrap_or_default());
    }

    fn select(&mut self, id: &str, tab: Tab) {
        self.handoff = None;
        if self.selected.as_deref() != Some(id) {
            self.brief = None;
            self.message.clear();
            self.sent_chat = None;
            self.assignment = None;
            self.schedule = None;
            self.steering = None;
            self.deleting = None;
            self.notebook = None;
            self.reset_memory = false;
            self.export = None;
        }
        self.selected = Some(id.into());
        self.tab = tab;
        if tab == Tab::Overview
            && let Some(message) = self.project_message.take()
        {
            self.message = message;
        }
    }

    pub(super) fn can_start_new(&self) -> bool {
        self.editor.is_none() && !self.importing
    }
    pub(super) fn start_new(&mut self, model: String, project: Option<PathBuf>) {
        self.importing = false;
        self.editor = Some(Editor::new(
            None,
            None,
            Draft {
                model,
                picture: Picture::Companion,
                continuity: true,
                sigil: crate::bobbins::sigil::Sigil { motion: true, ..Default::default() },
                project,
                ..Draft::default()
            },
            false,
        ));
    }

    fn roster(&mut self, app: &mut Desktop, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.heading("Bobbins");
            if control(ui, Icon::New, "New Bobbin", egui::vec2(132., 33.), false)
                .on_hover_text(app.hint(super::Hotkey::NewBobbin, "New Bobbin")).clicked() {
                self.start_new(app.view.state.model.clone(), self.project_filter.clone());
            }
        });
        if ui.small_button("Import a shared Bobbin…").clicked() {
            self.importing = !self.importing;
            self.import_error.clear();
        }
        if self.importing {
            tile(ui, |ui| {
                ui.strong("Open a Bobbin template");
                ui.weak("Review the instructions and assignments before saving. Choose your own model and access. Importing never starts work.");
                field(&mut app.android_ime,ui,"Template file path (.bobbin.json)",&mut self.import_file,1);
                ui.horizontal_wrapped(|ui| {
                    #[cfg(windows)]
                    if ui.button("Choose template…").clicked()
                        && let Some(file) = rfd::FileDialog::new().add_filter("Bobbin template", &["json"]).pick_file() {
                        self.import_file = file.to_string_lossy().into_owned();
                        self.import_error.clear();
                    }
                    if ui.add_enabled(!self.import_file.trim().is_empty(),egui::Button::new("Review template")).clicked() {
                        match crate::bobbins::pack::import(std::path::Path::new(self.import_file.trim())) {
                            Ok((draft,assignments)) => {
                                let mut editor=Editor::new(None,None,draft,false);
                                editor.starters=assignments;
                                editor.imported=true;
                                editor.follow_form=false;
                                self.editor=Some(editor);
                                self.importing=false;
                                self.import_file.clear();
                                self.import_error.clear();
                                self.project_filter=None;
                                self.project_message=None;
                                self.search.clear();
                                self.filter.clear();
                            }
                            Err(err) => self.import_error=format!("{err:#}").chars().take(380).collect(),
                        }
                    }
                    if ui.button("Cancel").clicked() {self.importing=false;}
                });
                if !self.import_error.is_empty() {ui.colored_label(accent(),&self.import_error);}
            });
        }
        ui.weak("Message a Bobbin, give it a routine or pick up a delivery.");
        ui.add_space(10.);
        app.android_ime
            .multiline(ui, "search-bobbins", &mut self.search, |edit| {
                edit.desired_rows(1)
                    .hint_text("Search Bobbins")
                    .desired_width(300.)
            });
        ui.horizontal_wrapped(|ui| {
            if self.filter.is_empty() {
                self.filter = "Active".into();
            }
            for item in ["Active", "Inbox", "Working", "Paused", "Archived"] {
                ui.selectable_value(&mut self.filter, item.into(), item);
            }
        });
        project_picker(
            ui,
            "roster-project",
            &mut self.project_filter,
            self.projects.as_deref().unwrap_or(&[]),
            "All projects",
        );
        ui.add_space(10.);
        let registry = &app.view.state.bobbins;
        let query = self.search.trim().to_lowercase();
        let activities = desk::attention(&app.view);
        let mut matches: Vec<_> = registry
            .profiles
            .iter()
            .filter_map(|(id, p)| {
                let (active, focus) = activities.get(id.as_str()).copied().unwrap_or_default();
                let activity = focus.map_or_else(|| idle_activity(&app.view, p), |(_, a)| a);
                let status = match self.filter.as_str() {
                    "Archived" => p.archived,
                    "Paused" => p.paused && !p.archived,
                    "Inbox" => !p.archived && desk::in_inbox(activity),
                    "Working" => !p.archived && active != 0,
                    _ => !p.archived,
                };
                let visible = status
                    && self
                        .project_filter
                        .as_ref()
                        .is_none_or(|path| p.draft.project.as_ref() == Some(path))
                    && (query.is_empty()
                        || format!("{} {}", p.draft.name, p.draft.purpose)
                            .to_lowercase()
                            .contains(&query));
                visible.then_some((id, p, active, activity))
            })
            .collect();
        matches.sort_by_cached_key(|(_, p, _, _)| (!p.pinned, p.draft.name.to_lowercase()));
        let mut remote_count=0;
        if self.project_filter.is_none() && let Some(sync)=&app.view.state.space {
            for (key,m) in &sync.bobbin.mirrors {
                if self.filter=="Archived" || self.filter=="Paused" && !m.card.paused
                    || self.filter=="Inbox" && !m.needs_answer()
                    || self.filter=="Working" && !m.card.tasks.iter().any(|t|t.status.active())
                    || !format!("{} {}",m.card.name,m.device).to_lowercase().contains(&query) {continue;}
                remote_count+=1;
                self.remote_row(ui,key,m);
            }
        }
        if matches.is_empty() && remote_count==0 {
            tile(ui, |ui| {
                ui.strong(if registry.profiles.is_empty() {
                    "Your first Bobbin"
                } else {
                    "No matching Bobbins"
                });
                if registry.profiles.is_empty() {
                    ui.label("Choose New Bobbin to meet a character, pick a model and talk through its first assignment.");
                }
            });
        }
        let mut command = None;
        for (id, profile, count, activity) in matches {
            ui.push_id(id, |ui| tile(ui, |ui| {
                ui.horizontal(|ui| {
                    picture(ui, &profile.draft, &mut self.art, 76., Look { activity, ..Default::default() });
                    ui.vertical(|ui| {
                        ui.add(egui::Label::new(Text::new(&profile.draft.name).size(17.).strong()).wrap());
                        ui.add(egui::Label::new(&profile.draft.purpose).wrap());
                    });
                });
                if (desk::in_inbox(activity) || activity == Activity::Sleeping)
                    && let Some((_, Some((chat, _)))) = activities.get(id.as_str()) {
                    ui.colored_label(accent(), desk::headline(&app.view, *chat, activity));
                }
                ui.weak(label(app, &profile.draft.model));
                ui.horizontal_wrapped(|ui| {
                    ui.weak(home());
                    ui.strong(if profile.archived { "Archived" } else { activity.label() });
                    if count > 1 { ui.weak(format!("{count} active")); }
                    if !profile.paused && let Some(next) = upcoming(&profile) {
                        ui.weak(format!("Next {}", crate::automation::local_time(next)));
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    if ui.button(if profile.archived { "View" } else { "Open" }).clicked() { self.select(id, Tab::Overview); }
                    if !profile.archived && ui.button(if profile.nearby { "Tuck away" } else { "Keep nearby" }).clicked() {
                        command = Some(json!({"action":"nearby","id":id,"show":!profile.nearby}));
                    }
                    if ui.button("View runs").clicked() { self.select(id, Tab::Runs); }
                    if !profile.archived && ui.button(if profile.paused { "Resume" } else { "Pause" }).clicked() {
                        command = Some(json!({"action": if profile.paused { "resume" } else { "pause" }, "id":id, "stop":false}));
                    }
                });
            }));
        }
        if let Some(command) = command {
            send(app, command);
        }
    }

    fn detail(&mut self, app: &mut Desktop, ui: &mut egui::Ui, id: &str, profile: &Profile) {
        if ui.button("Back to Bobbins").clicked() {
            self.selected = None;
            self.export = None;
            return;
        }
        ui.add_space(5.);
        let activity = profile_activity(&app.view, id, profile);
        ui.horizontal(|ui| {
            picture(ui, &profile.draft, &mut self.art, 92., Look { activity, ..Default::default() });
            ui.vertical(|ui| {
                ui.heading(&profile.draft.name);
                ui.label(&profile.draft.purpose);
                ui.colored_label(accent(), if profile.archived { "Archived" } else { activity.label() });
                if !profile.archived && ui.button(if profile.nearby { "Tuck away" } else { "Keep nearby" })
                    .on_hover_text("Show this Bobbin over your other work in Spindle").clicked() {
                    send(app, json!({"action":"nearby","id":id,"show":!profile.nearby}));
                }
            });
        });
        self.host_settings(app, ui, id, profile);
        ui.add_space(8.);
        ui.horizontal_wrapped(|ui| {
            for (tab, label) in [
                (Tab::Overview, "Main conversation"),
                (Tab::Assignments, "Assignments"),
                (Tab::Runs, "Runs"),
                (Tab::Notebook, "Notebook"),
                (Tab::Memory, "Memory"),
                (Tab::Settings, "Settings"),
                (Tab::Appearance, "Appearance"),
                (Tab::Export, "Export"),
            ] {
                ui.selectable_value(&mut self.tab, tab, label);
            }
        });
        ui.separator();
        if self.tab != Tab::Export { self.export = None; }
        match self.tab {
            Tab::Export => self.export_panel(app, ui, id, profile),
            Tab::Overview => self.overview(app, ui, id, profile),
            Tab::Assignments => self.assignments(app, ui, id, profile),
            Tab::Runs => self.runs(app, ui, id),
            Tab::Notebook => workspace::notebook(app, ui, id, profile),
            Tab::Memory => self.memory(app, ui, id, profile),
            Tab::Settings | Tab::Appearance => {
                self.editor = Some(Editor::new(
                    Some(id.into()),
                    Some(profile.revision),
                    profile.draft.clone(),
                    self.tab == Tab::Appearance,
                ));
                self.tab = Tab::Overview;
                ui.ctx().request_repaint();
            }
        }
    }

    fn overview(&mut self, app: &mut Desktop, ui: &mut egui::Ui, id: &str, p: &Profile) {
        let proposals = p.desk.book.pages.values().filter(|page|page.suggestion.is_some()).count();
        if proposals != 0 && ui.link(format!("Review notebook suggestions · {proposals}")).clicked() {
            self.tab = Tab::Notebook;
        }
        if self.meeting(app,ui,id,p) {return;}
        self.mail(app, ui, id, p);
        egui::CollapsingHeader::new("Model, home and access").show(ui, |ui| {
            ui.strong("Home device");
            ui.label(home());
            ui.strong("Model");
            ui.label(label(app, &p.draft.model));
            access(ui, &p.draft);
            if let Some(sync)=&app.view.state.space {
                for (&kind,list) in &p.draft.routes{
                    ui.strong(kind.label());
                    for (i,endpoint) in list.iter().enumerate(){
                        ui.label(format!("{}. {}",i+1,crate::sync::remote::delegation::describe(sync,kind,endpoint)));
                    }
                }
            }
            if p.draft.shows_sigil() {
                egui::CollapsingHeader::new("Reading the sigil").show(ui, |ui| {
                    let activity = profile_activity(&app.view, id, p);
                    let length = ui.available_width().min(320.);
                    let mut mark = p.draft.clone();
                    if !mark.standalone_sigil() { mark.picture = Picture::Sigil; mark.avatar=None; }
                    picture(ui, &mark, &mut self.art, length, Look { activity, ..Default::default() });
                    sigil::details(ui, &p.draft.sigil, &p.draft.model, activity, None);
                });
            }
        });
        if !p.archived {
            tile(ui, |ui| {
                if self.sent_chat.is_some_and(|prior| {
                    app.view
                        .state
                        .bobbins
                        .runs
                        .range((prior.saturating_add(1))..)
                        .any(|(_, r)| r.bobbin == id && r.assignment.is_none())
                }) {
                    self.message.clear();
                    self.sent_chat = None;
                    ui.ctx().request_repaint();
                }
                field(&mut app.android_ime, ui, "Message", &mut self.message, 3);
                let ready = !p.paused && app.view.models.contains(&p.draft.model);
                if ui.add_enabled(ready && self.sent_chat.is_none(),egui::Button::new("Talk it through…"))
                    .on_hover_text("Interview me about this work before proposing an assignment").clicked() {
                    let text=if self.message.trim().is_empty() {crate::bobbins::INTERVIEW_START} else {self.message.as_str()};
                    self.sent_chat=Some(app.view.state.bobbins.runs.keys().next_back().copied().unwrap_or(0));
                    send(app,json!({"action":"interview","id":id,"text":text}));
                }
                if !ready {
                    ui.weak(if p.paused {
                        "Resume this Bobbin to start new work."
                    } else {
                        "Connect the model or choose another in Settings."
                    });
                }
                if app.notice.starts_with("Error:") {
                    self.sent_chat = None;
                }
                if ui
                    .add_enabled(
                        ready && self.sent_chat.is_none() && !self.message.trim().is_empty(),
                        egui::Button::new("Send message"),
                    )
                    .clicked()
                {
                    self.sent_chat = Some(
                        app.view
                            .state
                            .bobbins
                            .runs
                            .keys()
                            .next_back()
                            .copied()
                            .unwrap_or(0),
                    );
                    send(app, json!({"action":"run","id":id,"prompt":self.message}));
                }
            });
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button(if p.pinned { "Unpin" } else { "Pin" }).clicked() { send(app, json!({"action":"pin","id":id,"pinned":!p.pinned})); }
            if p.draft.picture.uses_sigil() && p.draft.avatar.is_none() {
                crate::widgets::InlineChoice::from_label("duplicate Bobbin").selected_text("Duplicate").show_ui(ui, |ui| {
                    for (mode, label) in [("keep", "Keep exact appearance"), ("lineage", "Create a lineage variant"), ("new", "Start with a new sigil")] {
                        if ui.button(label).clicked() { send(app, json!({"action":"duplicate","id":id,"appearance":mode})); }
                    }
                });
            } else if ui.button("Duplicate").clicked() {
                send(app, json!({"action":"duplicate","id":id}));
            }
            if p.archived {
                if ui.button("Restore").clicked() { send(app, json!({"action":"restore","id":id})); }
                if ui.button("Delete Bobbin…").clicked() { self.deleting = Some(String::new()); }
            } else {
                if ui.button(if p.paused { "Resume" } else { "Pause after current runs" }).clicked() {
                    send(app, json!({"action":if p.paused { "resume" } else { "pause" },"id":id,"stop":false}));
                }
                if app.view.state.bobbins.live(id).next().is_some() && ui.button("Pause and stop runs").clicked() {
                    send(app, json!({"action":"pause","id":id,"stop":true}));
                }
                if ui.button("Archive").on_hover_text("Stop active work and disable schedules").clicked() { send(app, json!({"action":"archive","id":id})); }
            }
        });
        if let Some(name) = &mut self.deleting {
            let mut close = false;
            field(
                &mut app.android_ime,
                ui,
                "Type the Bobbin name to delete it. Run chats are kept.",
                name,
                1,
            );
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(name == &p.draft.name, egui::Button::new("Delete Bobbin"))
                    .clicked()
                {
                    send(app, json!({"action":"delete","id":id,"name":name}));
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
            if close {
                self.deleting = None;
            }
        }
    }

    fn assignments(&mut self, app: &mut Desktop, ui: &mut egui::Ui, id: &str, profile: &Profile) {
        if !profile.archived && ui.button("New assignment").clicked() {
            self.assignment = Some((None, AssignmentDraft::default()));
            app.notice.clear();
        }
        if let Some((key, draft)) = &mut self.assignment {
            let mut close = false;
            tile(ui, |ui| {
                interview::assignment_fields(app, ui, draft);
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Save assignment").clicked() {
                        send(app, json!({"action":"assign","id":id,"assignment":key,"revision":profile.revision,"draft":draft}));
                    }
                    if ui.button("Back").clicked() { close = true; }
                });
            });
            if close || app.notice == "Assignment saved" {
                self.assignment = None;
            }
        }
        for (key, assignment) in &profile.assignments {
            ui.push_id(key, |ui| {
                tile(ui, |ui| {
                    ui.strong(&assignment.draft.title);
                    ui.label(&assignment.draft.done);
                    if let Some(schedule) = &assignment.schedule {
                        ui.weak(if schedule.enabled {
                            format!("Next {}", crate::automation::local_time(schedule.next))
                        } else {
                            "Schedule inactive".into()
                        });
                        if let Some(error) = &schedule.last_error {
                            ui.weak(error);
                        }
                    }
                    if !profile.archived {
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .add_enabled(!profile.paused, egui::Button::new("Run now"))
                                .clicked()
                            {
                                send(
                                    app,
                                    json!({"action":"run","id":id,"assignment":key,"prompt":""}),
                                );
                            }
                            if ui.button("Edit").clicked() {
                                self.assignment =
                                    Some((Some(key.clone()), assignment.draft.clone()));
                                app.notice.clear();
                            }
                            if !cfg!(target_os = "android") && ui.button("Schedule…").clicked() {
                                app.notice.clear();
                                let saved = assignment.schedule.as_ref();
                                self.schedule = Some(ScheduleForm {
                                    key: key.clone(),
                                    when: crate::automation::local_time(
                                        saved
                                            .map_or(0, |s| s.next)
                                            .max(crate::automation::now() + 3600),
                                    ),
                                    interval: saved.map_or(0, |s| s.interval),
                                    skip_missed: saved.is_some_and(|s| s.skip_missed),
                                });
                            }
                            if assignment.schedule.as_ref().is_some_and(|s| s.enabled)
                                && ui.button("Pause schedule").clicked()
                            {
                                send(
                                    app,
                                    json!({"action":"pause_schedule","id":id,"assignment":key}),
                                );
                            }
                        });
                    }
                })
            });
        }
        if let Some(form) = &mut self.schedule {
            let mut close = false;
            tile(ui, |ui| {
                ui.strong("Schedule preview");
                ui.label(label(app, &profile.draft.model));
                ui.weak(home());
                access(ui, &profile.draft);
                field(
                    &mut app.android_ime,
                    ui,
                    "First run in local time (YYYY-MM-DD HH:MM)",
                    &mut form.when,
                    1,
                );
                ui.horizontal_wrapped(|ui| {
                    for (interval, title) in [
                        (0, "Once"),
                        (3600, "Every hour"),
                        (86400, "Every 24 hours"),
                        (604800, "Every 7 days"),
                    ] {
                        ui.selectable_value(&mut form.interval, interval, title);
                    }
                });
                ui.checkbox(&mut form.skip_missed, "Skip missed runs");
                let next = crate::automation::parse_local(&form.when)
                    .ok()
                    .filter(|t| *t > crate::automation::now());
                if let Some(next) = next {
                    ui.weak(format!("First run {}", crate::automation::local_time(next)));
                    if form.interval > 0 {
                        ui.weak(format!(
                            "Following run {}",
                            crate::automation::local_time(next + form.interval)
                        ));
                    }
                } else {
                    ui.weak("Choose a valid future date and time.");
                }
                ui.horizontal_wrapped(|ui| {
                    if let Some(next) = next && ui.add_enabled(!profile.paused, egui::Button::new("Enable schedule")).clicked() {
                        send(app, json!({"action":"schedule","id":id,"assignment":form.key,"revision":profile.revision,"next":next,"interval":form.interval,"skip_missed":form.skip_missed}));
                    }
                    if ui.button("Back").clicked() { close = true; }
                });
            });
            if close || app.notice.starts_with("Schedule enabled for ") {
                self.schedule = None;
            }
        }
    }

    fn runs(&mut self, app: &mut Desktop, ui: &mut egui::Ui, id: &str) {
        let mut listed = app
            .view
            .state
            .bobbins
            .runs
            .iter()
            .rev()
            .filter(|(_, run)| run.bobbin == id)
            .peekable();
        if listed.peek().is_none() {
            ui.weak("Runs and their outputs appear here.");
        }
        let mut queued = BTreeMap::new();
        for task in &app.view.state.queue {
            if let Some(chat) = task.origin {
                queued.entry(chat).or_insert(task);
            }
        }
        let mut command = None;
        let mut open = None;
        for (&chat, run) in listed {
            let task = queued.get(&chat);
            let held = task.and_then(|task| task.hold_reason.as_deref());
            let actual = run.actual_model.as_deref().unwrap_or(&run.configuration.model);
            let model = label(app, actual);
            let activity = run_activity(&app.view, chat, run);
            let unread = app.view.state.unread.contains(&chat);
            let can_open = app.view.state.thread_data(chat).is_some();
            let ime = &mut app.android_ime;
            ui.push_id(chat, |ui| {
                tile(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        picture(ui, &run.configuration, &mut self.art, 36., Look { activity, model: Some(actual), ..Default::default() });
                        ui.strong(&run.title);
                        ui.label(if run.held_task.is_some() {
                            "Paused"
                        } else if held.is_some() {
                            "Waiting"
                        } else {
                            run.status.label()
                        });
                        if unread {
                            ui.colored_label(accent(), "Unread");
                        }
                    });
                    ui.weak(format!(
                        "{} · {}",
                        crate::automation::local_time(run.triggered),
                        if run.assignment.is_some() {
                            "Assignment"
                        } else {
                            "Message"
                        }
                    ));
                    ui.weak(format!("{model} · {}", run.home));
                    if run.configuration.shows_sigil() {
                        egui::CollapsingHeader::new("Reading the sigil").show(ui, |ui| {
                            let rate = app.view.state.thread_data(chat).and_then(|(thread, _)| {
                                thread.turns.values().rev().filter(|turn| turn.model == actual).find_map(|turn| turn.tokens_per_second)
                            });
                            sigil::details(ui, &run.configuration.sigil, actual, activity, rate);
                        });
                    }
                    if run.missed > 0 {
                        ui.weak(format!("{} missed occurrences combined", run.missed));
                    }
                    if let Some(source) = run.handed_from {
                        if ui.link(format!("Handed over from run #{source}")).clicked() { open = Some(source); }
                    }
                    if !run.outcome.is_empty() {
                        ui.label(&run.outcome);
                    }
                    if let Some(held) = held {
                        ui.weak(held);
                    }
                    ui.horizontal_wrapped(|ui| {
                        if run.status == crate::bobbins::Status::Done && can_open && ui.button("Hand off…").clicked() {
                            self.handoff = Some(desk::Handoff::new(&app.view.state, chat));
                            app.notice.clear();
                        }
                        if ui
                            .add_enabled(can_open, egui::Button::new("Open run"))
                            .clicked()
                        {
                            open = Some(chat);
                        }
                        if run.status.active() {
                            if ui
                                .add_enabled(task.is_some(), egui::Button::new("Steer"))
                                .clicked()
                            {
                                self.steering = Some((chat, String::new()));
                            }
                            if ui.button("Cancel run").clicked() {
                                command = Some(json!({"action":"cancel","chat":chat}));
                            }
                        }
                    });
                    if let Some((target, correction)) = &mut self.steering
                        && *target == chat
                    {
                        field(ime, ui, "Correction for this run", correction, 2);
                        if ui.button("Send correction").clicked() {
                            command = Some(json!({"action":"steer","chat":chat,"text":correction}));
                        }
                    }
                })
            });
        }
        if let Some(command) = command {
            send(app, command);
        }
        if let Some(chat) = open {
            app.send(format!("/open {chat}"));
            app.page = Page::Chat;
            app.drawer = false;
        }
        if app.notice == "Bobbin correction queued" {
            self.steering = None;
        }
    }
}

fn upcoming(profile: &Profile) -> Option<i64> {
    profile
        .assignments
        .values()
        .filter_map(|assignment| assignment.enabled_schedule().map(|schedule| schedule.next))
        .min()
}

fn project_picker(
    ui: &mut egui::Ui,
    id: &str,
    value: &mut Option<PathBuf>,
    projects: &[crate::projects::Project],
    none: &str,
) {
    let current = value.as_ref().map(|path| {
        projects
            .iter()
            .find(|p| &p.path == path)
            .map_or_else(|| crate::projects::display_path(path), |p| p.name.clone())
    });
    crate::widgets::InlineChoice::from_id_salt(id)
        .selected_text(current.as_deref().unwrap_or(none))
        .width(PICKER_WIDTH)
        .show_ui(ui, |ui| {
            ui.selectable_value(value, None, none);
            for p in projects {
                ui.selectable_value(value, Some(p.path.clone()), &p.name)
                    .on_hover_text(crate::projects::display_path(&p.path));
            }
        });
}

fn access(ui: &mut egui::Ui, draft: &Draft) {
    ui.strong("Access");
    if draft.read_project
        && let Some(path) = &draft.project
    {
        ui.label(format!(
            "Read project · {}",
            crate::projects::display_path(path)
        ));
    }
    if draft.read_project_chats {
        ui.label("Look up conversations in this project with High trust or above");
    }
    if draft.output_files {
        ui.label("Save files in the run chat");
    }
    if draft.web {
        ui.label("Search and read public pages");
    }
    if !draft.read_project && !draft.read_project_chats && !draft.output_files && !draft.web {
        ui.label("Prompt and reply");
    }
}

impl Editor {
    fn new(key: Option<String>, revision: Option<u64>, draft: Draft, appearance: bool) -> Self {
        Self {
            collection: companion::collection(draft.form),
            starters: Vec::new(),
            imported: false,
            follow_form: key.is_none(),
            blink: false,
            welcome: key.is_none(),
            greeting: String::new(),
            starting: None,
            key,
            revision,
            draft,
            appearance,
            file: String::new(),
            prompt: String::new(),
            artwork: vec![],
            job: None,
            feedback: String::new(),
            saving: None,
            demo_rate: 0.,
            preview: Activity::default(),
        }
    }

    fn render(&mut self, screen: &mut Screen, app: &mut Desktop, ui: &mut egui::Ui) -> bool {
        if let Some(before)=self.starting {
            if let Some((_,run))=app.view.state.bobbins.runs.range(before.saturating_add(1)..)
                .find(|(_,r)|r.interview && r.configuration.model==self.draft.model
                    && r.configuration.name==self.draft.name.trim()) {
                screen.select(&run.bobbin,Tab::Overview);
                app.notice.clear();
                ui.ctx().request_repaint();
                return false;
            }
            if app.notice.starts_with("Error:"){self.starting=None;}
            else {ui.spinner();ui.label("Starting your conversation…");return true;}
        }
        if self.saving.is_some() && app.notice == "Bobbin saved" {
            return false;
        }
        if self
            .saving
            .is_some_and(|t| t.elapsed() > Duration::from_secs(5))
            || app.notice.starts_with("Error:")
        {
            self.saving = None;
        }
        if panel_header(
            ui,
            if self.key.is_some() {
                "Bobbin settings"
            } else {
                "New Bobbin"
            },
            "Back",
        ) {
            return false;
        }
        ui.horizontal_wrapped(|ui| {
            if self.key.is_none() && ui.selectable_label(self.welcome && !self.appearance,"Meet your Bobbin").clicked() {
                self.welcome=true;
                self.appearance=false;
            }
            if ui.selectable_label(!self.welcome && !self.appearance,if self.key.is_none() {"Manual setup"} else {"Profile"}).clicked() {
                self.welcome=false;
                self.appearance=false;
            }
            if ui.selectable_label(self.appearance,"Appearance").clicked() {self.appearance=true;}
        });
        ui.add_space(9.);
        if self.welcome && !self.appearance {
            self.welcome_panel(screen,app,ui);
            return true;
        }
        if self.appearance {
            self.appearance(screen, app, ui);
            if self.welcome {
                if ui.button("Continue to interview").clicked(){self.appearance=false;}
                return true;
            }
        } else {
            if self.key.is_none() && self.draft.name.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Research brief").clicked() {
                        self.draft.name = "Research brief".into(); self.draft.purpose = "Compare options and cite the sources".into();
                        self.draft.instructions = "Separate verified details from assumptions. List the sources and open questions.".into();
                        self.draft.form = crate::bobbins::Form::Tuft;
                    }
                    if ui.button("Project digest").clicked() {
                        self.draft.name = "Project digest".into(); self.draft.purpose = "Summarize decisions, changes and open work".into();
                        self.draft.instructions = "Keep the digest brief. Include filenames and identify anything that still needs a decision.".into();
                        self.draft.form = crate::bobbins::Form::Reed;
                    }
                });
            }
            if self.imported {
                ui.strong("Review imported Bobbin");
                ui.weak("Read the standing instructions and starter assignments. Model, project, memory and tool access are yours to choose.");
            }
            if self.draft.picture == Picture::Companion && self.draft.avatar.is_none() {
                self.form_picker(ui, &mut screen.art);
            } else if self.draft.avatar.is_some() {
                picture(ui,&self.draft,&mut screen.art,110.,Look::default());
            }
            field(&mut app.android_ime, ui, "Name", &mut self.draft.name, 1);
            field(
                &mut app.android_ime,
                ui,
                "Purpose",
                &mut self.draft.purpose,
                1,
            );
            field(
                &mut app.android_ime,
                ui,
                "Standing instructions",
                &mut self.draft.instructions,
                4,
            );
            if self.key.is_none() { self.starter_fields(app, ui); }
            ui.checkbox(&mut self.draft.continuity, "Remember recent work");
            ui.weak("Recall up to six completed exchanges. Direct messages and each assignment keep separate histories.");
            if !cfg!(target_os = "android") {
                ui.checkbox(&mut self.draft.check_back, "Allow one automatic check-in per run");
                ui.weak("If work depends on a later event, this Bobbin can return once in 5 minutes to 24 hours. This uses model allowance. Turning this off cancels pending check-ins.");
            }
            ui.strong("Home device");
            ui.label(home());
            ui.strong("Model");
            crate::widgets::InlineChoice::from_id_salt("bobbin model")
                .selected_text(label(app, &self.draft.model))
                .width(PICKER_WIDTH)
                .show_ui(ui, |ui| {
                    for model in &app.view.models {
                        ui.selectable_value(
                            &mut self.draft.model,
                            model.clone(),
                            label(app, model),
                        );
                    }
                });
            ui.add_space(7.);
            ui.strong("Project and access");
            project_picker(
                ui,
                "bobbin project",
                &mut self.draft.project,
                screen.projects.as_deref().unwrap_or(&[]),
                "No project",
            );
            if ui.button("Refresh projects").clicked() {
                screen.refresh_projects(&app.root);
            }
            if self.draft.project.is_none() {
                self.draft.read_project = false;
                self.draft.read_project_chats = false;
            }
            ui.add_enabled(
                self.draft.project.is_some(),
                egui::Checkbox::new(&mut self.draft.read_project, "Read files in this project"),
            );
            ui.add_enabled(self.draft.project.is_some(),
                egui::Checkbox::new(&mut self.draft.read_project_chats, "Look up chats in this project"))
                .on_hover_text("Requires High or Full control with project chat access. Excerpts go to the model. Tasks that use them stay on the home device.");
            ui.checkbox(
                &mut self.draft.output_files,
                "Create output files in run chats",
            );
            ui.add_enabled(
                !app.view.state.preferences.block_web,
                egui::Checkbox::new(&mut self.draft.web, "Search and read public web pages"),
            );
            #[cfg(not(target_os = "android"))]
            if let Some(cmd)=app.optional_tools.checklist(ui,&mut self.draft.requirements,app.view.job.is_some()){app.send(cmd);}
            if let Some(cmd)=super::remote_work::routes(ui,&app.view.state,&mut self.draft.routes){app.send(cmd);}
            if self.key.is_some() {
                ui.weak(
                    "Changing purpose, instructions, model, access or memory starts fresh context, disables the notebook and pauses schedules for review.",
                );
            }
        }
        ui.add_space(12.);
        if self.key.is_none() && ui.button("Continue to interview").clicked() {
            self.welcome = true;
            self.appearance = false;
        }
        let ready = !self.draft.name.trim().is_empty()
            && !self.draft.purpose.trim().is_empty()
            && !self.draft.model.is_empty();
        if ui
            .add_enabled(
                ready && self.saving.is_none(),
                egui::Button::new(if self.key.is_none() {
                    "Create Bobbin"
                } else {
                    "Save changes"
                }),
            )
            .clicked()
        {
            app.notice = "Saving Bobbin…".into();
            send(
                app,
                json!({"action":"save","id":self.key,"revision":self.revision,"draft":self.draft,"assignments":self.starters}),
            );
            self.saving = Some(std::time::Instant::now());
        }
        true
    }

    fn form_picker(&mut self, ui: &mut egui::Ui, art: &mut Artwork) {
        ui.horizontal_wrapped(|ui| {
            for (i,(name,_)) in companion::COLLECTIONS.iter().enumerate() {
                ui.selectable_value(&mut self.collection,i,*name);
            }
        });
        ui.horizontal_wrapped(|ui| {
            for form in companion::COLLECTIONS[self.collection].1 {
                let name=format!("{form:?}");
                let mut option = self.draft.clone();
                if option.form != form {
                    option.form = form;
                    option.sigil_badge = false;
                }
                ui.push_id(&name, |ui| {
                    let response = ui.vertical(|ui| {
                        ui.set_width(72.);
                        picture(ui, &option, art, 66., Look::default());
                        if ui.selectable_label(self.draft.form == form, &name).clicked() {
                            self.select_form(form);
                        }
                    }).response;
                    if response.interact(egui::Sense::click()).clicked() { self.select_form(form); }
                });
            }
        });
        ui.weak(format!("Selected avatar · {:?}",self.draft.form));
    }

    fn appearance(&mut self, screen: &mut Screen, app: &mut Desktop, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            for (preset, text) in [
                (Picture::Companion, "Companion"),
                (Picture::Initials, "Initials"),
                (Picture::Spool, "Spool"),
                (Picture::Shuttle, "Shuttle"),
                (Picture::Loop, "Loop"),
                (Picture::Sigil, "Sigil only"),
                (Picture::Character, "Character with display"),
            ] {
                if ui
                    .selectable_label(
                        self.draft.avatar.is_none() && self.draft.picture == preset,
                        text,
                    )
                    .clicked()
                {
                    self.draft.picture = preset;
                    self.draft.avatar = None;
                    if preset == Picture::Companion { self.draft.sigil.motion = true; }
                    if (preset.uses_sigil() || preset == Picture::Companion) && self.draft.sigil.seed == 0 {
                        self.reroll(false);
                    }
                }
            }
        });
        let sigil_selected = self.draft.standalone_sigil();
        let sheet = self.draft.picture == Picture::Sheet;
        let companion = sheet || (self.draft.picture == Picture::Companion && self.draft.avatar.is_none());
        if companion && !sheet {
            self.form_picker(ui, &mut screen.art);
        }
        if companion {
            if sheet {ui.strong("Custom pose sheet");}
            ui.horizontal_wrapped(|ui| {
                if ui.selectable_label(self.blink,"Blink").clicked() { self.blink=true; }
                for state in [Activity::Ready, Activity::Working, Activity::NeedsAnswer, Activity::Complete, Activity::Paused] {
                    if ui.selectable_label(!self.blink && self.preview==state, state.label()).clicked() {
                        self.blink=false;
                        self.preview=state;
                    }
                }
            });
            ui.checkbox(&mut self.draft.sigil.motion, "Animate gestures");
        }
        if !sigil_selected {
            if ui.checkbox(&mut self.draft.sigil_badge, "Show a sigil on this avatar").changed() {
                self.follow_form = false;
                if self.draft.sigil_badge && self.draft.sigil.seed==0 { self.reroll(false); }
            }
            if self.draft.sigil_badge {
                ui.weak("Hidden below 56 px. Turning it off keeps your design.");
            }
        }
        let length = if sigil_selected { (ui.available_width() - 49.).clamp(72., 320.) } else if companion || self.draft.sigil_badge { (ui.available_width() - 49.).clamp(72., 196.) } else { 72. };
        let activity = if companion { self.preview } else { Activity::Ready };
        ui.horizontal(|ui| {
            ui.push_id("large-preview", |ui| picture(ui, &self.draft, &mut screen.art, length, Look { activity, blink:self.blink, demo_rate: Some(self.demo_rate), ..Default::default() }));
            ui.push_id("compact-preview", |ui| picture(ui, &self.draft, &mut screen.art, 32., Look { activity, blink:self.blink, ..Default::default() }));
        });
        if sigil_selected {
            self.sigil_controls(ui);
        } else if self.draft.sigil_badge {
            egui::CollapsingHeader::new("Design your sigil").show(ui, |ui| {
                self.follow_form=false;
                let mut mark = self.draft.clone();
                mark.picture=Picture::Sigil;
                mark.avatar=None;
                let size=ui.available_width().min(218.);
                ui.push_id("badge-details",|ui| picture(ui,&mark,&mut screen.art,size,Look{activity,demo_rate:Some(self.demo_rate),..Default::default()}));
                self.sigil_controls(ui);
            });
        }
        if !companion || self.draft.sigil_badge { ui.horizontal_wrapped(|ui| {
            for (index, (color, name)) in PALETTE.iter().enumerate() {
                if ui
                    .selectable_label(self.draft.color == index, Text::new(*name).color(*color))
                    .clicked()
                {
                    self.draft.color = index;
                }
            }
        }); }
        ui.separator();
        egui::CollapsingHeader::new("Artwork").default_open((!sigil_selected && !companion) || sheet || self.job.is_some()).show(ui, |ui| {
            self.artwork(screen, app, ui);
        });
        if !self.feedback.is_empty() {
            ui.colored_label(accent(), &self.feedback);
        }
    }

    fn artwork(&mut self, screen: &mut Screen, app: &mut Desktop, ui: &mut egui::Ui) {
        field(
            &mut app.android_ime,
            ui,
            "Artwork file path (PNG or JPEG)",
            &mut self.file,
            1,
        );
        #[cfg(windows)]
        if ui.button("Choose artwork…").clicked()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("Avatar image", &["png", "jpg", "jpeg"])
                .pick_file()
        {
            self.file = path.to_string_lossy().into_owned();
        }
        if ui
            .add_enabled(
                !self.file.trim().is_empty(),
                egui::Button::new("Use artwork"),
            )
            .clicked()
        {
            match crate::bobbins::import_avatar(&PathBuf::from(self.file.trim())) {
                Ok(key) => {
                    self.draft.picture = Picture::Initials;
                    self.draft.avatar = Some(key);
                    if self.follow_form { self.draft.sigil_badge=false; }
                    self.feedback.clear();
                }
                Err(err) => self.feedback = format!("Artwork: {err:#}"),
            }
        }
        ui.weak("Animated PNG sheet · six square cells across, one or two rows. Ready, blink, work, request, delivery, rest.");
        if ui.add_enabled(!self.file.trim().is_empty(),egui::Button::new("Use as pose sheet")).clicked() {
            match crate::bobbins::pack::import_sheet(std::path::Path::new(self.file.trim())) {
                Ok(key) => {
                    self.draft.avatar=Some(key);
                    self.draft.picture=Picture::Sheet;
                    if self.follow_form { self.draft.sigil_badge=false; }
                    self.draft.sigil.motion=true;
                    self.feedback.clear();
                }
                Err(err)=>self.feedback=format!("{err:#}"),
            }
        }
        ui.separator();
        field(
            &mut app.android_ime,
            ui,
            "Describe an avatar",
            &mut self.prompt,
            3,
        );
        let settings = crate::comfy::Settings::from(&app.view.state.preferences);
        if let Some(job) = &self.job {
            match job.receive.try_recv() {
                Ok(Ok(assets)) => {
                    self.artwork = assets;
                    self.job = None;
                    self.feedback.clear();
                }
                Ok(Err(e)) => {
                    self.job = None;
                    self.feedback = format!("Generation: {e:#}");
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.job = None;
                    self.feedback = "Avatar generation stopped.".into();
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ui.weak("Generating avatars…");
                    if ui.button("Stop generation").clicked() {
                        self.job = None;
                    }
                    ui.ctx().request_repaint_after(Duration::from_millis(200));
                }
            }
        } else if settings.ready() {
            if ui
                .add_enabled(
                    !self.prompt.trim().is_empty(),
                    egui::Button::new(format!("Generate with {}", settings.label())),
                )
                .clicked()
            {
                let prompt = self.prompt.trim().to_owned();
                let (send, receive) = std::sync::mpsc::channel();
                let cancel = Arc::new(AtomicBool::new(false));
                let stop = cancel.clone();
                std::thread::spawn(move || {
                    let result = (|| -> anyhow::Result<Vec<String>> {
                        let runtime = tokio::runtime::Builder::new_current_thread()
                            .enable_all()
                            .build()?;
                        let request = crate::comfy::Request::configured(
                            &prompt,
                            &crate::comfy::Options {
                                aspect_ratio: Some("1:1".into()),
                                count: Some(2),
                                ..Default::default()
                            },
                            &settings,
                        )?;
                        let images = runtime.block_on(crate::comfy::run(
                            &settings,
                            &request,
                            None,
                            None,
                            stop.clone(),
                            None,
                        ))?;
                        anyhow::ensure!(!stop.load(Ordering::Relaxed), "Generation stopped.");
                        images
                            .images
                            .iter()
                            .map(|image| crate::bobbins::store_avatar(image))
                            .collect()
                    })();
                    let _ = send.send(result);
                });
                self.job = Some(AssetJob { receive, cancel });
                ui.ctx().request_repaint();
            }
            ui.weak("Your description is sent to the configured image server.");
        } else {
            ui.weak("Configure an image server in Settings to generate artwork.");
        }
        ui.horizontal_wrapped(|ui| {
            for (index, asset) in self.artwork.iter().enumerate() {
                ui.vertical(|ui| {
                    picture(
                        ui,
                        &Draft {
                            avatar: Some(asset.clone()),
                            picture: Picture::Initials,
                            ..self.draft.clone()
                        },
                        &mut screen.art,
                        72.,
                        Look::default(),
                    );
                    if ui
                        .selectable_label(
                            self.draft.avatar.as_ref() == Some(asset),
                            format!("Choose {}", index + 1),
                        )
                        .clicked()
                    {
                        self.draft.picture = Picture::Initials;
                        self.draft.avatar = Some(asset.clone());
                    }
                });
            }
        });
    }

    fn reroll(&mut self, motion_only: bool) {
        match crate::bobbins::sigil::Sigil::new_seed() {
            Ok(seed) if motion_only => self.draft.sigil.motion_seed = seed,
            Ok(seed) => self.draft.sigil.seed = seed,
            Err(error) => self.feedback = format!("Could not choose a new seed: {error}"),
        }
    }

    fn sigil_controls(&mut self, ui: &mut egui::Ui) {
        use crate::bobbins::sigil::{Architecture, Direction, Kernel, Line, Outline, Rank, Role, Shell, Terms, Ticks};
        let shares_motion = self.draft.picture == Picture::Sheet || (self.draft.picture == Picture::Companion && self.draft.avatar.is_none());
        let config = &mut self.draft.sigil;
        ui.horizontal_wrapped(|ui| {
            choice(ui, "Default kernel", &mut config.kernel, Kernel::CHOICES);
            choice(ui, "Work role", &mut config.role, Role::CHOICES);
            choice(ui, "Responsibility", &mut config.rank, Rank::CHOICES);
            if self.draft.picture == Picture::Character {
                choice(ui, "Shell", &mut config.shell, Shell::CHOICES);
            } else {
                choice(ui, "Border shape", &mut config.border, Outline::CHOICES);
            }
        });
        ui.horizontal_wrapped(|ui| {
            let shapes = &Outline::CHOICES[..Outline::CHOICES.len() - 1];
            choice(ui, "Layer shape", &mut config.geometry, shapes);
            choice(ui, "Tick marks", &mut config.ticks, Ticks::CHOICES);
        });
        if !shares_motion {ui.checkbox(&mut config.motion, "Animate this avatar");}
        if config.motion {
            ui.add(egui::Slider::new(&mut self.demo_rate, 0. ..=120.).text("Preview only · tok/s"));
        }
        egui::CollapsingHeader::new("Layer lines and directions").show(ui, |ui| {
            for i in 0..6 {
                ui.push_id(i, |ui| ui.horizontal_wrapped(|ui| {
                    ui.label(format!("Layer {}", i + 1));
                    choice(ui, "Line", &mut config.lines[i], Line::CHOICES);
                    choice(ui, "Direction", &mut config.directions[i], Direction::CHOICES);
                }));
            }
        });
        egui::CollapsingHeader::new("Model display details").show(ui, |ui| {
            if self.draft.model.is_empty() {
                ui.weak("Choose a model in Profile to set its display details.");
                return;
            }
            let model = &self.draft.model;
            let mut mark = config.mark(model);
            ui.weak(format!("Overrides for {}", route(model).1));
            ui.horizontal_wrapped(|ui| {
                choice(ui, "Kernel", &mut mark.kernel, Kernel::CHOICES);
                choice(ui, "Architecture", &mut mark.architecture, Architecture::CHOICES);
                choice(ui, "Weights terms", &mut mark.terms, Terms::CHOICES);
            });
            ui.horizontal_wrapped(|ui| {
                let tiers = [(None, "Automatic"),(Some(0), "Tier 0"),(Some(1), "Tier 1"),(Some(2), "Tier 2"),(Some(3), "Tier 3"),(Some(4), "Tier 4"),(Some(5), "Tier 5"),(Some(6), "Tier 6")];
                choice(ui, "Display tier", &mut mark.tier, &tiers);
                ui.vertical(|ui| {
                    ui.label("Physical layers");
                    let mut layers = mark.physical_layers.unwrap_or(0);
                    if ui.add(egui::DragValue::new(&mut layers).range(0..=4096).speed(0.25).custom_formatter(|n, _| {
                        if n == 0. { "Unknown".into() } else { format!("{n:.0}") }
                    })).changed() { mark.physical_layers = (layers > 0).then_some(layers); }
                });
            });
            if mark == (crate::bobbins::sigil::ModelMark{kernel:config.kernel,..Default::default()}) {
                config.models.remove(model);
            } else if config.models.contains_key(model) || config.models.len() < 128 {
                config.models.insert(model.clone(), mark);
            }
        });
        egui::CollapsingHeader::new("Reading the sigil").show(ui, |ui| {
            sigil::details(ui, config, &self.draft.model, Activity::Ready, None);
        });
        ui.horizontal_wrapped(|ui| {
            if ui.button("Reroll identity details").clicked() { self.reroll(false); }
            if ui.button("Reroll motion").clicked() { self.reroll(true); }
        });
    }
}
