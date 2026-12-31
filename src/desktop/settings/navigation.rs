//! One settings destination at a time, with the same directory on desktop and phone.
use super::*;

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub(in crate::desktop) enum Section {
    #[default]
    Providers,
    Models,
    Memory,
    Council,
    Limits,
    Conversation,
    Shortcuts,
    Appearance,
    Region,
    Updates,
    Trust,
    Household,
    Sandbox,
    ComputerUse,
    Sync,
    Imports,
    Reset,
    Connectors,
    Skills,
    Plugins,
    Troubleshooting,
}

impl Section {
    fn info(self) -> (Icon, &'static str, &'static str) {
        match self {
            Self::Providers => (
                Icon::Server,
                "Model providers",
                "connections add account sign in api key ollama local servers openai claude codex chat models api budget keepass credentials optional tools",
            ),
            Self::Models => (
                Icon::Chip,
                "Models",
                "advanced tuning parameters temperature capabilities favorite hide visible thinking context size defaults",
            ),
            Self::Memory => (
                Icon::Memory,
                "Memory",
                "remember memories forget saved project facts",
            ),
            Self::Council => (
                Icon::Swarm,
                "Review council",
                "roster members reviewers models",
            ),
            Self::Limits => (
                Icon::Clock,
                "Run limits",
                "tool steps time tokens calls bobbins continue context compaction summary summarize allowance",
            ),
            Self::Conversation => (
                Icon::Chat,
                "Conversations",
                "chat font message text size composer toolbar compact keyboard enter send queue follow ups steering enhancements age guidance minors 18",
            ),
            Self::Shortcuts => (Icon::Settings, "Keyboard shortcuts", "hotkeys keys bindings keyboard commands palette guide remap shortcuts"),
            Self::Appearance => (
                Icon::Focus,
                "Appearance",
                "theme light dark system accent color display nerd stats notifications alerts startup sign in background tray close",
            ),
            Self::Region => (
                Icon::Globe,
                "Web region",
                "country search vpn location shopping regional",
            ),
            Self::Updates => (
                Icon::Reload,
                "Updates",
                "version automatic install release notes credits about licenses build",
            ),
            Self::Trust => (
                Icon::Shield,
                "Trust and approvals",
                "permissions model trust watch mode access supervised supervision commands grants safety tools workspace",
            ),
            Self::Household => (
                Icon::Queue,
                "Household usage",
                "chatgpt plan reserve family account budget block codex development",
            ),
            Self::Sandbox => (
                Icon::Terminal,
                "Sandbox",
                "tools terminal shell python packages builds android code execution",
            ),
            Self::ComputerUse => (
                Icon::Screen,
                "Computer use",
                "browser link web access chrome edge apps control permissions actions background native",
            ),
            Self::Sync => (
                Icon::Cycle,
                "Sync",
                "pair devices remote execution sharing network server projects transfer backup",
            ),
            Self::Imports => (
                Icon::Import,
                "Imports",
                "history migration conversations chats codex claude hermes opencode open webui open-webui notes markdown restore",
            ),
            Self::Reset => (Icon::Cycle, "Export and reset", "factory local device clear erase delete data history backup conversations chats notes"),
            Self::Connectors => (
                Icon::Hub,
                "Connectors",
                "accounts mail gmail drive google github onedrive outlook obsidian vault dropbox box",
            ),
            Self::Skills => (
                Icon::Skill,
                "Skills",
                "instructions library install create workspace",
            ),
            Self::Plugins => (Icon::Plug, "Plugins", "extensions tools install"),
            Self::Troubleshooting => (
                Icon::Tool,
                "Troubleshooting",
                "diagnostics logs errors support report recovery repair",
            ),
        }
    }

    pub(super) fn is_integration(self) -> bool {
        matches!(
            self,
            Self::Skills
                | Self::Plugins
                | Self::Connectors
                | Self::Imports
                | Self::Reset
                | Self::ComputerUse
                | Self::Troubleshooting
        )
    }

    fn matches(self, query: &str) -> bool {
        let (_, title, terms) = self.info();
        let title = title.to_lowercase();
        query
            .split_whitespace()
            .all(|q| title.contains(q) || terms.contains(q))
    }
}

const GROUPS: &[(&str, &[Section])] = &[
    (
        "Preferences",
        &[
            Section::Conversation,
            Section::Shortcuts,
            Section::Appearance,
            Section::Region,
            Section::Updates,
        ],
    ),
    (
        "AI and models",
        &[
            Section::Providers,
            Section::Models,
            Section::Household,
            Section::Memory,
            Section::Limits,
            Section::Council,
        ],
    ),
    (
        "Tools and access",
        &[
            Section::Trust,
            Section::Sandbox,
            Section::ComputerUse,
            Section::Skills,
            Section::Plugins,
            Section::Connectors,
        ],
    ),
    (
        "Data and devices",
        &[Section::Sync, Section::Imports, Section::Reset, Section::Troubleshooting],
    ),
];

const PROVIDER_RESULTS: &[(ProviderKind, Icon, &str, &str)] = &[
    (
        ProviderKind::Voice,
        Icon::Mic,
        "Voice providers",
        "voice providers speech tts stt microphone audio dictation live transcription fish translation",
    ),
    (
        ProviderKind::Image,
        Icon::Document,
        "Image providers",
        "image providers comfyui stable diffusion illustrations generation",
    ),
];

fn group_heading(ui: &mut egui::Ui, label: &str) {
    ui.add_space(11.);
    ui.label(Text::new(label).color(muted()).size(13.).strong());
    ui.add_space(3.);
}

#[derive(Default)]
pub(in crate::desktop) struct Navigation {
    pub section: Section,
    pub index: bool,
    from_index: bool,
    query: String,
}

impl Navigation {
    pub(in crate::desktop) fn leave(&mut self) {
        self.index = false;
        self.from_index = false;
        self.query.clear();
    }
    pub(in crate::desktop) fn back(&mut self) -> bool {
        if self.from_index && !self.index {
            self.index = true;
            self.from_index = false;
            return true;
        }
        false
    }
}

impl Desktop {
    pub(in crate::desktop) fn open_section(&mut self, section: Section) {
        self.open_settings();
        self.settings_nav.section = section;
    }

    pub(in crate::desktop) fn settings_page(&mut self, ui: &mut egui::Ui) {
        let section = self.settings_nav.section;
        if self.provider_setup != ProviderSetup::Connections {
            egui::ScrollArea::vertical()
                .id_salt("provider-wizard")
                .show(ui, |ui| self.settings(ui));
            return;
        }
        let wide = ui.available_width() >= 808.;
        if wide {
            self.settings_nav.index = false;
            self.settings_nav.from_index = false;
            let size = ui.available_size();
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(210., size.y),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(210.);
                        self.settings_directory(ui, false);
                    },
                );
                ui.separator();
                ui.add_space(8.);
                ui.allocate_ui_with_layout(
                    ui.available_size(),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| self.section_body(ui, false),
                );
            });
        } else if self.settings_nav.index {
            self.settings_directory(ui, true);
        } else {
            self.section_body(ui, true);
        }
        if self.settings_nav.section != section {
            ui.ctx().request_repaint();
        }
    }

    fn settings_directory(&mut self, ui: &mut egui::Ui, compact: bool) {
        ui.add_space(6.);
        ui.label(Text::new("Settings").strong().size(24.).color(ink()));
        ui.add_space(6.);
        let search = ui
            .horizontal(|ui| {
                let clearing = !self.settings_nav.query.is_empty();
                let width = (ui.available_width() - if clearing { 42. } else { 0. }).max(40.);
                let response = self.android_ime.field(
                    ui,
                    "settings-search",
                    &mut self.settings_nav.query,
                    Default::default(),
                    |field| {
                        field
                            .hint_text("Search settings")
                            .desired_width(width - 18.)
                            .margin(egui::Margin::symmetric(8, 8))
                    },
                );
                if clearing && crate::widgets::close_button(ui, "Clear settings search").clicked() {
                    self.settings_nav.query.clear();
                    response.request_focus();
                }
                response
            })
            .inner;
        #[cfg(test)]
        ui.ctx()
            .data_mut(|d| d.insert_temp(egui::Id::new("test-settings-search"), search.rect));
        let query = self.settings_nav.query.trim().to_lowercase();
        let enter = search.lost_focus()
            && ui.input(|i| i.key_pressed(egui::Key::Enter))
            && !query.is_empty();
        let mut first = None;
        let mut selected = None;
        let height = if compact { 42. } else { 33. };
        let active = self.settings_nav.section;
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt(("settings-index", query.is_empty()))
            .auto_shrink([false, false]);
        if search.changed() {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        scroll.show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.;
            let mut row = |ui: &mut egui::Ui,
                           section: Section,
                           kind: Option<ProviderKind>,
                           label: &str,
                           icon: Icon| {
                let entry = (section, kind);
                first.get_or_insert(entry);
                let current = section == active && kind.is_none_or(|k| k == self.provider_kind);
                let response = control(
                    ui,
                    icon,
                    label,
                    egui::vec2(ui.available_width(), height),
                    current,
                );
                if response.clicked() {
                    selected = Some(entry);
                }
                if compact {
                    let center = response.rect.right_center() - egui::vec2(15., 0.);
                    draw(
                        ui,
                        Icon::Forward,
                        egui::Rect::from_center_size(center, egui::Vec2::splat(14.)),
                        muted(),
                    );
                }
            };
            for &(group, sections) in GROUPS {
                let mut heading = false;
                for &section in sections {
                    if !section.matches(&query) {
                        continue;
                    }
                    if !heading {
                        heading = true;
                        group_heading(ui, group);
                    }
                    let (icon, label, _) = section.info();
                    row(ui, section, None, label, icon);
                }
            }
            if !query.is_empty() {
                let mut heading = false;
                for &(kind, icon, label, keywords) in PROVIDER_RESULTS {
                    if query.split_whitespace().all(|q| keywords.contains(q)) {
                        if !heading {
                            heading = true;
                            group_heading(ui, "Provider setup");
                        }
                        row(ui, Section::Providers, Some(kind), label, icon);
                    }
                }
            }
            if first.is_none() {
                ui.add_space(12.);
                ui.weak("No matching settings");
                if ui.link("Show all settings").clicked() {
                    self.settings_nav.query.clear();
                }
            }
        });
        if let Some((section, kind)) = selected.or(if enter { first } else { None }) {
            self.dismiss_settings_forms();
            self.settings_nav.section = section;
            self.settings_nav.index = false;
            self.settings_nav.from_index = compact;
            if let Some(kind) = kind {
                self.provider_kind = kind;
            } else if section == Section::Providers && !query.is_empty() {
                self.provider_kind = ProviderKind::Chat;
            }
            search.surrender_focus();
            ui.ctx().request_repaint();
        }
    }

    fn section_body(&mut self, ui: &mut egui::Ui, compact: bool) {
        let section = self.settings_nav.section;
        let (_, title, _) = section.info();
        let width = ui.available_width().min(780.);
        ui.set_max_width(width);
        ui.add_space(6.);
        ui.horizontal(|ui| {
            if compact
                && small_control_sized(ui, Icon::Back, "All settings", false, egui::vec2(36., 36.))
                    .clicked()
            {
                self.settings_nav.index = true;
                self.settings_nav.from_index = false;
            }
            ui.add(
                egui::Label::new(
                    Text::new(title)
                        .size(if compact { 20. } else { 24. })
                        .strong()
                        .color(ink()),
                )
                .truncate(),
            );
        });
        ui.separator();
        egui::ScrollArea::vertical()
            .id_salt((
                "settings-section",
                section,
                (section == Section::Providers).then(|| self.provider_kind.label()),
            ))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.push_id(section, |ui| self.settings(ui));
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::transcript_tests::{fixture, visible_text};
    use egui::{Event, Pos2, Rect, vec2};

    fn draw(
        app: &mut Desktop,
        ctx: &egui::Context,
        width: f32,
        events: Vec<Event>,
    ) -> egui::FullOutput {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 850.))),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    app.settings_page(ui);
                    assert!(
                        ui.min_rect().right() <= width + 1.,
                        "width {width} in {:?} reached {:?}",
                        app.settings_nav.section,
                        ui.min_rect()
                    );
                });
            },
        )
    }
    fn click(app: &mut Desktop, ctx: &egui::Context, width: f32, pos: Pos2) {
        for pressed in [true, false] {
            draw(
                app,
                ctx,
                width,
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            );
        }
    }

    #[test]
    fn typed_search_opens_a_provider_and_back_preserves_the_filter_and_chat() {
        for width in [320., 1050.] {
            let dir = tempfile::tempdir().unwrap();
            let (ctx, mut app) = fixture(dir.path(), 0);
            app.page = Page::Chat;
            app.draft = "waiting".into();
            app.open_settings();
            app.settings_nav.index = true;
            draw(&mut app, &ctx, width, vec![]);
            draw(&mut app, &ctx, width, vec![]);
            let search = ctx.data(|d| {
                d.get_temp::<Rect>(egui::Id::new("test-settings-search"))
                    .unwrap()
            });
            click(&mut app, &ctx, width, search.center());
            draw(&mut app, &ctx, width, vec![Event::Text("DiCtAtIoN".into())]);
            let results = draw(&mut app, &ctx, width, vec![]);
            assert!(visible_text(&results, "Review council").is_none());
            let item = visible_text(&results, "Voice providers").unwrap();
            click(&mut app, &ctx, width, item);
            assert_eq!(app.provider_kind, ProviderKind::Voice);
            assert!(!app.settings_nav.index);
            let out = draw(&mut app, &ctx, width, vec![]);
            assert!(visible_text(&out, "Transcribe with").is_some());
            if width < 808. {
                app.go_back(&ctx);
                assert!(app.settings_nav.index);
                assert_eq!(app.settings_nav.query, "DiCtAtIoN");
            }
            app.go_back(&ctx);
            assert_eq!(app.page, Page::Chat);
            assert_eq!(app.draft, "waiting");
            assert!(app.settings_nav.query.is_empty());
        }
    }

    #[test]
    fn factory_review_is_available_at_phone_and_desktop_widths(){
        for width in [320.,1050.] {
            let dir=tempfile::tempdir().unwrap();
            let (ctx,mut app)=fixture(dir.path(),0);
            app.open_section(Section::Reset);
            app.settings_nav.index=false;
            draw(&mut app,&ctx,width,vec![]);
            let page=draw(&mut app,&ctx,width,vec![]);
            assert!(visible_text(&page,"Export chats and notes…").is_some());
            assert!(visible_text(&page,"Review factory reset…").is_some());
            assert!(visible_text(&page,"Reset and restart").is_none());
            for (choice, action) in [("Notes only","Export notes…"), ("Markdown ZIP","Export Markdown ZIP…"), ("Chats only","Export chats…")] {
                let page=draw(&mut app,&ctx,width,vec![]);
                click(&mut app,&ctx,width,visible_text(&page,choice).unwrap());
                let updated=draw(&mut app,&ctx,width,vec![]);
                assert!(visible_text(&updated,action).is_some(),"{choice} at {width}");
                assert!(visible_text(&updated,"Reset and restart").is_none());
            }
        }
    }

    #[test]
    fn search_covers_permissions_reserves_and_individual_preferences() {
        for (term, section) in [
            ("approval", Section::Trust),
            ("reserve", Section::Household),
            ("context", Section::Limits),
            ("tray", Section::Appearance),
            ("credits", Section::Updates),
            ("council", Section::Council),
            ("send enter", Section::Conversation),
            ("factory reset", Section::Reset),
            ("open webui", Section::Imports),
        ] {
            assert!(section.matches(term));
            assert_eq!(
                GROUPS
                    .iter()
                    .filter(|(_, sections)| sections.contains(&section))
                    .count(),
                1
            );
        }
    }
}
