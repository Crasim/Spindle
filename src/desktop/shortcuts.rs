//! Local keyboard commands. The same definitions drive dispatch, the palette,
//! the guide, Settings and menu hints. IDs are persisted, labels are not.
use super::{Desktop, Page, egui, settings::Section, side_tabs, sidebar};
use crate::state::Preferences;
use egui::{Event, Key, Modifiers};

mod ui;
pub(super) use ui::Panel;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Anywhere,
    Chat,
    Notes,
    Projects,
    Bobbins,
    Review,
}

macro_rules! commands {
    ($( $name:ident, $scope:ident, $title:literal, $default:literal, $search:literal; )*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub(super) enum Action { $( $name, )* }
        impl Action {
            const ALL: &'static [Self] = &[$(Self::$name,)*];
            fn id(self) -> &'static str { match self { $(Self::$name => stringify!($name),)* } }
            fn title(self) -> &'static str { match self { $(Self::$name => $title,)* } }
            fn scope(self) -> Scope { match self { $(Self::$name => Scope::$scope,)* } }
            fn default_key(self) -> &'static str { match self { $(Self::$name => $default,)* } }
            fn terms(self) -> &'static str { match self { $(Self::$name => $search,)* } }
        }
    };
}

commands! {
    Palette, Anywhere, "Command palette", "Ctrl+Shift+P", "find actions";
    Guide, Anywhere, "Keyboard shortcut guide", "Ctrl+/", "hotkeys help keybindings";
    Customize, Anywhere, "Customize shortcuts", "", "keyboard hotkeys change keybindings";
    NewChat, Anywhere, "New chat outside any project", "Ctrl+N", "/new conversation";
    Search, Anywhere, "Search chats", "Ctrl+Shift+F", "find conversation history";
    Sidebar, Anywhere, "Toggle sidebar", "Ctrl+B", "collapse expand drawer";
    Chat, Anywhere, "Current conversation", "", "return chat";
    Projects, Anywhere, "Projects", "", "browse folders";
    Notes, Anywhere, "Notes", "", "notebook markdown";
    Bobbins, Anywhere, "Bobbins", "", "agents roster";
    Pinned, Anywhere, "Pinned items", "", "favorites sidebar";
    Recent, Anywhere, "Recent items", "", "history sidebar";
    Unread, Anywhere, "Unread items", "", "updated sidebar";
    Archive, Anywhere, "Archive", "", "archived projects chats restore cleanup";
    Connected, Anywhere, "Connected chats", "", "codex claude linked";
    Queue, Anywhere, "Work queue", "", "/queue tasks";
    Attention, Anywhere, "Needs attention", "", "approvals questions";
    Automations, Anywhere, "Automations", "", "/automation /runs schedule";
    Usage, Anywhere, "Usage details", "", "tokens budget analytics";
    Panel, Anywhere, "Toggle side panel", "", "reader";
    Document, Anywhere, "Open a document", "Ctrl+O", "/open reader";
    Files, Anywhere, "Chat files", "", "attachments outputs";
    Library, Anywhere, "File library", "", "reader folder";
    Browser, Anywhere, "Browser", "", "web";
    Settings, Anywhere, "Settings", "", "preferences";
    Providers, Anywhere, "Model providers", "", "settings connections";
    Models, Anywhere, "Model settings", "", "settings configure";
    Conversation, Anywhere, "Conversation preferences", "", "settings enter send";
    Appearance, Anywhere, "Appearance", "", "settings theme";
    Sync, Anywhere, "Sync and devices", "", "settings pairing";
    Imports, Anywhere, "Import chats and notes", "", "/import-chat settings migration open webui";
    Export, Anywhere, "Export and reset settings", "", "backup markdown settings";
    Skills, Anywhere, "Skills", "", "settings library";
    Connectors, Anywhere, "Connectors", "", "settings integrations";
    Access, Anywhere, "Trust and permissions", "", "settings approvals";
    Updates, Anywhere, "Updates", "", "settings releases";
    ZoomReset, Anywhere, "Reset zoom", "Ctrl+0", "scale";
    Quit, Anywhere, "Exit Spindle", "Ctrl+Q", "quit close";
    Model, Chat, "Choose model", "Ctrl+K", "/model picker";
    Focus, Chat, "Toggle focus mode", "Ctrl+Shift+Space", "distraction free";
    Overview, Chat, "Conversation overview", "", "summary";
    EditChat, Chat, "Conversation settings", "", "/settings /rename title";
    ArchiveChat, Chat, "Archive or restore current chat", "", "conversation hide recover";
    RunOn, Chat, "Choose where to run", "", "/run-on device";
    Share, Chat, "Copy conversation as Markdown", "", "/share clipboard";
    Supervise, Chat, "Trust and activity", "", "supervise watch";
    Plan, Chat, "Show plan", "", "tasks side panel";
    Helpers, Chat, "Show subagents", "", "helpers side panel";
    CreateProject, Projects, "Create project", "", "new project";
    ArchiveProject, Projects, "Archive or restore current project", "", "hide recover";
    NewBobbin, Bobbins, "New Bobbin", "", "create agent";
    NewNote, Notes, "New note", "", "create markdown";
    Save, Notes, "Save note", "Ctrl+S", "markdown";
    ExportNote, Notes, "Export Markdown", "", "save note as";
    Previous, Review, "Previous file", "Left", "review back";
    Next, Review, "Next file", "Right", "review forward";
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Chord {
    key: Key,
    ctrl: bool,
    alt: bool,
    shift: bool,
}

impl Chord {
    fn new(key: Key, m: Modifiers) -> Self {
        Self {
            key,
            ctrl: m.command || m.ctrl,
            alt: m.alt,
            shift: m.shift,
        }
    }
    fn parse(text: &str) -> Option<Self> {
        let (ctrl, rest) = text
            .strip_prefix("Ctrl+")
            .map_or((false, text), |s| (true, s));
        let (alt, rest) = rest
            .strip_prefix("Alt+")
            .map_or((false, rest), |s| (true, s));
        let (shift, rest) = rest
            .strip_prefix("Shift+")
            .map_or((false, rest), |s| (true, s));
        let key = match rest {
            "Left" => Key::ArrowLeft,
            "Right" => Key::ArrowRight,
            _ => Key::from_name(rest)?,
        };
        Some(Self {
            key,
            ctrl,
            alt,
            shift,
        })
    }
    fn label(self) -> String {
        let key = match self.key {
            Key::ArrowLeft => "Left",
            Key::ArrowRight => "Right",
            Key::Slash => "/",
            Key::Comma => ",",
            k => k.name(),
        };
        format!(
            "{}{}{}{key}",
            if self.ctrl { "Ctrl+" } else { "" },
            if self.alt { "Alt+" } else { "" },
            if self.shift { "Shift+" } else { "" }
        )
    }
    fn validate(self) -> Result<(), &'static str> {
        use Key::*;
        if self.ctrl && self.alt {
            return Err("Ctrl+Alt is reserved for AltGr typing.");
        }
        if matches!(
            self.key,
            Enter
                | Escape
                | Tab
                | Backspace
                | Delete
                | Insert
                | Home
                | End
                | PageUp
                | PageDown
                | ArrowUp
                | ArrowDown
                | ArrowLeft
                | ArrowRight
                | Copy
                | Cut
                | Paste
                | Plus
                | Minus
                | Equals
        ) || (self.ctrl && matches!(self.key, A | C | V | X | Z | Y))
            || (self.alt && matches!(self.key, F4 | Space))
        {
            return Err("Reserved for editing, navigation or the system. Try another shortcut.");
        }
        if !self.ctrl && !self.alt && !(F1..=F12).contains(&self.key) {
            return Err("Use Ctrl or Alt with a key, or press F1–F12.");
        }
        Ok(())
    }
}

impl Action {
    fn supported(self) -> bool {
        !cfg!(target_os = "android") || !matches!(self, Self::Quit)
    }
    pub(in crate::desktop) fn key<'a>(self, prefs: &'a Preferences) -> &'a str {
        prefs
            .keyboard_shortcuts
            .get(self.id())
            .map(String::as_str)
            .unwrap_or(self.default_key())
    }
    pub(in crate::desktop) fn hint(self, prefs: &Preferences, title: &str) -> String {
        let key = self.key(prefs);
        if key.is_empty() {
            title.to_owned()
        } else {
            format!("{title} ({key})")
        }
    }
    fn bound_to(self, prefs: &Preferences, chord: Chord) -> bool {
        let binding = self.key(prefs);
        !binding.is_empty()
            && Chord::parse(binding) == Some(chord)
            && (binding == self.default_key() || chord.validate().is_ok())
    }
    fn owner(prefs: &Preferences, chord: Chord) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|a| a.supported() && a.bound_to(prefs, chord))
    }
    fn context(self) -> &'static str {
        match self.scope() {
            Scope::Chat => "Chat",
            Scope::Projects => "Projects",
            Scope::Bobbins => "Bobbins",
            Scope::Notes => "Notes",
            Scope::Review => "File review",
            Scope::Anywhere => "General",
        }
    }
    pub(super) fn slash<'a>(prefs: &'a Preferences, cmd: &str) -> &'a str {
        Self::ALL
            .iter()
            .find(|a| {
                a.terms()
                    .split_whitespace()
                    .any(|s| s.starts_with('/') && s == cmd)
            })
            .map_or("", |a| a.key(prefs))
    }
}

// Match the modifiers on the key event itself. egui's consume_key accepts
// extra Shift/Alt modifiers, which would fire the wrong remapped action.
fn take(ctx: &egui::Context, matches: impl Fn(Chord) -> bool) -> bool {
    ctx.input_mut(|i| {
        let mut triggered = false;
        i.events.retain(|e| {
            if let Event::Key {
                key,
                pressed: true,
                repeat,
                modifiers,
                ..
            } = e
                && matches(Chord::new(*key, *modifiers))
            {
                triggered |= !repeat;
                return false;
            }
            true
        });
        triggered
    })
}

impl Desktop {
    pub(super) fn hint(&self, action: Action, title: &str) -> String {
        action.hint(&self.view.state.preferences, title)
    }

    pub(super) fn take_hotkey(&self, ctx: &egui::Context, action: Action) -> bool {
        take(ctx, |chord| {
            action.bound_to(&self.view.state.preferences, chord)
        })
    }

    fn relevant(&self, action: Action) -> bool {
        match action.scope() {
            Scope::Anywhere => true,
            Scope::Chat => self.page == Page::Chat,
            Scope::Projects => matches!(self.page, Page::Project | Page::Projects),
            Scope::Notes => self.page == Page::Notes,
            Scope::Bobbins => self.page == Page::Bobbins,
            Scope::Review => self.reader.reviewing(),
        }
    }

    fn available(&self, ctx: &egui::Context, a: Action) -> bool {
        use Action::*;
        if !a.supported() {
            return false;
        }
        if a != NewNote
            && matches!(a.scope(), Scope::Chat | Scope::Review | Scope::Notes)
            && (!self.relevant(a) || self.drawer || self.has_detail_panel())
        {
            return false;
        }
        match a {
            Focus => {
                !self
                    .view
                    .state
                    .bobbins
                    .runs
                    .contains_key(&self.view.state.chat_id)
                    && !(super::narrow(ctx) && self.reader.open)
            }
            Save | ExportNote => self.notebook.editing(),
            NewNote => !self.notebook.has_unsaved_work(),
            NewBobbin => self.bobbins.can_start_new(),
            CreateProject => !self.projects.has_dialog(),
            ArchiveProject => {
                self.page == Page::Project
                    && self.projects.home.is_some()
                    && !self.has_detail_panel()
            }
            ArchiveChat => {
                let state = &self.view.state;
                !self.view.working_in(state.chat_id)
                    && (state.thread.started
                        || !state.history.is_empty()
                        || !state.thread.title.is_empty()
                        || state.thread.archived)
            }
            _ => true,
        }
    }

    fn run_action(&mut self, ctx: &egui::Context, a: Action) {
        use Action::*;
        if !self.available(ctx, a) {
            return;
        }
        if !matches!(a, Guide | Palette | Sidebar) {
            if super::narrow(ctx)
                && self.reader.open
                && !matches!(
                    a,
                    Previous
                        | Next
                        | Panel
                        | Files
                        | Library
                        | Browser
                        | Document
                        | Quit
                        | ZoomReset
                )
            {
                self.close_reader();
            }
            self.drawer = false;
            self.drawer_at = None;
        }
        match a {
            Palette | Guide => self.open_commands(ctx, a == Guide),
            Customize => self.open_section(Section::Shortcuts),
            NewChat => {
                self.new_conversation();
                self.focus = true;
            }
            Sidebar => {
                if super::narrow(ctx) {
                    self.drawer = !self.drawer;
                } else {
                    self.toggle_sidebar();
                }
            }
            Search => {
                self.navigate_to(Page::ChatSearch);
                self.chat_search.activate();
            }
            Chat => {
                self.navigate_to(Page::Chat);
                self.sidebar_tab = sidebar::Tab::Chats;
                self.focus = true;
            }
            Projects => self.navigate_to(Page::Projects),
            Archive => self.navigate_to(Page::Archive),
            ArchiveChat => {
                let state = &self.view.state;
                super::thread_view::action(
                    &self.tx,
                    state.chat_id,
                    crate::threads::Action::Archive(!state.thread.archived),
                );
            }
            ArchiveProject => {
                if let Some(path) = self.projects.home.as_ref().map(|p| p.path.clone()) {
                    self.set_project_archive(
                        &path,
                        !self.view.state.archived_projects.contains(&path),
                    );
                }
            }
            CreateProject => {
                self.navigate_to(Page::Projects);
                self.projects.start_create();
            }
            Bobbins => self.navigate_to(Page::Bobbins),
            NewBobbin => {
                self.navigate_to(Page::Bobbins);
                self.bobbins.start_new(self.view.state.model.clone(), None);
            }
            Notes => self.navigate_to(Page::Notes),
            NewNote => {
                self.navigate_to(Page::Notes);
                self.notebook.new_draft();
            }
            Save => self.notebook.save_shortcut(ctx),
            ExportNote => self.notebook.export_shortcut(),
            Pinned | Recent | Unread => {
                self.sidebar_tab = match a {
                    Pinned => sidebar::Tab::Pinned,
                    Recent => sidebar::Tab::Recent,
                    _ => sidebar::Tab::Unread,
                };
                if super::narrow(ctx) {
                    self.drawer = true;
                } else if self.view.state.preferences.compact_sidebar {
                    self.toggle_sidebar();
                }
            }
            Connected => {
                self.navigate_to(Page::Connected);
                self.connected.activate(&self.tx);
            }
            Queue => self.navigate_to(Page::Queue),
            Attention => self.navigate_to(Page::Attention),
            Automations => self.navigate_to(Page::Automations),
            Usage => self.open_usage_details(),
            Panel => {
                if self.reader.open {
                    self.close_reader()
                } else {
                    self.reader.open = true
                }
            }
            Document => {
                #[cfg(windows)]
                self.reader.pick(&self.root);
                #[cfg(not(windows))]
                {
                    self.reader.open = true;
                    self.reader.tab = side_tabs::Tab::Library;
                }
            }
            Files | Library | Browser | Plan | Helpers => {
                self.reader.tab = match a {
                    Files => side_tabs::Tab::Files,
                    Library => side_tabs::Tab::Library,
                    Browser => side_tabs::Tab::Browser,
                    Plan => side_tabs::Tab::Plan,
                    _ => side_tabs::Tab::Helpers,
                };
                self.reader.open = true;
            }
            Previous | Next => self.reader.step_review(a == Next),
            Settings => {
                self.open_settings();
                self.settings_nav.index = true;
            }
            Providers => self.open_section(Section::Providers),
            Models => self.open_section(Section::Models),
            Conversation => self.open_section(Section::Conversation),
            Appearance => self.open_section(Section::Appearance),
            Sync => self.open_section(Section::Sync),
            Imports => self.open_section(Section::Imports),
            Export => self.open_section(Section::Reset),
            Skills => self.open_section(Section::Skills),
            Connectors => self.open_section(Section::Connectors),
            Access => self.open_section(Section::Trust),
            Updates => self.open_section(Section::Updates),
            ZoomReset => ctx.set_zoom_factor(1.),
            Quit => self.shutdown.request_exit(&self.tx),
            Model => self.show_models(),
            Focus => {
                if self.focus_mode.is_some() {
                    self.exit_focus_mode()
                } else {
                    self.enter_focus_mode()
                }
            }
            Overview => {
                self.exit_focus_mode();
                self.overview = Some(self.view.state.chat_id);
            }
            EditChat => self.edit_thread(self.view.state.chat_id),
            RunOn => self.requested_composer_menu = Some(super::settings::ComposerMenu::RunOn),
            Share => self.share_pending = true,
            Supervise => self.supervisor.open(&self.view.state, &self.draft),
        }
        ctx.request_repaint();
    }
}
