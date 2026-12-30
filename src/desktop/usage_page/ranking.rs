//! Rank measured Spindle activity. Account percentages cannot be split by chat.
use super::{BTreeMap, Panel, Totals, colors, egui, grouped, period};
use crate::{projects::Project, state::State};
use std::path::Path;

const PREVIEW: usize = 6;
const WEEK: usize = 1;

pub(super) fn provider_name(state: &State, source: &str) -> String {
    state
        .providers
        .iter()
        .find(|p| p.id == source)
        .map(|p| p.name.clone())
        .unwrap_or_else(|| match source {
            "ollama" => "Ollama".into(),
            "ollama-cloud" => "Ollama Cloud".into(),
            _ => source.to_owned(),
        })
}

// An empty selection means all projects. NUL cannot be a project path.
pub(super) fn project_key(path: Option<&Path>) -> String {
    path.map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| "\0".into())
}

pub(super) fn project_label(path: Option<&Path>, recent: &[Project]) -> String {
    let Some(path) = path else {
        return "No project".into();
    };
    recent
        .iter()
        .find(|p| p.path == path)
        .map(|p| p.name.clone())
        .unwrap_or_else(|| {
            path.file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned()
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Target<'a> {
    Project(Option<&'a Path>),
    Thread(u64),
    Unknown,
}

#[derive(Default)]
pub(super) struct Breakdown {
    chats: BTreeMap<Option<u64>, Totals>,
    pub(super) total: Totals,
}

impl Breakdown {
    pub(super) fn add(&mut self, chat: Option<u64>, t: &Totals) {
        self.total.add(t);
        self.chats.entry(chat).or_default().add(t);
    }

    fn recent(state: &State, provider: &str, now: i64) -> Self {
        let (start, _, _) = period(WEEK, false, now);
        let mut result = Self::default();
        for row in state.reporting.local.iter() {
            if (start..=now).contains(&row.hour) && (provider.is_empty() || row.source == provider)
            {
                result.add(row.chat, &row.totals);
            }
        }
        result
    }

    fn ranked<'a>(&self, state: &'a State, threads: bool, cost: bool) -> Vec<(Target<'a>, Totals)> {
        let mut groups = BTreeMap::<_, Totals>::new();
        for (&id, totals) in &self.chats {
            let target = match id.and_then(|id| state.thread_data(id).map(|(t, _)| (id, t))) {
                Some((id, _)) if threads => Target::Thread(id),
                Some((_, t)) => Target::Project(t.project.as_deref()),
                None => Target::Unknown,
            };
            groups.entry(target).or_default().add(totals);
        }
        let mut rows: Vec<_> = groups
            .into_iter()
            .filter(|(_, t)| value(t, cost) > 0.)
            .collect();
        rows.sort_by(|(_, a), (_, b)| value(b, cost).total_cmp(&value(a, cost)));
        rows
    }

    pub(super) fn detail(
        &self,
        ui: &mut egui::Ui,
        panel: &mut Panel,
        state: &State,
        recent: &[Project],
        cost: bool,
    ) {
        if value(&self.total, cost) <= 0. {
            return;
        }
        ui.separator();
        if panel.project.is_empty() {
            switch(ui, &mut panel.threads);
        } else if ui.link("← All projects").clicked() {
            panel.project.clear();
            panel.threads = false;
            panel.expanded = false;
            panel.scroll_top = true;
            return;
        }
        let threads = panel.threads || !panel.project.is_empty();
        let rows = self.ranked(state, threads, cost);
        if rows.iter().all(|(target, _)| *target == Target::Unknown) {
            ui.weak("No local thread details for this selection.");
            return;
        }
        if let Some(target) = self.list(ui, state, recent, &rows, cost, panel.expanded) {
            panel.drill_down(target);
        }
        if rows.len() > PREVIEW {
            let label = if panel.expanded {
                "Show fewer".into()
            } else {
                format!(
                    "Show all {} {}",
                    rows.len(),
                    if threads { "threads" } else { "projects" }
                )
            };
            if ui.link(label).clicked() {
                panel.expanded = !panel.expanded;
            }
        }
    }

    fn list<'a>(
        &self,
        ui: &mut egui::Ui,
        state: &State,
        recent: &[Project],
        rows: &[(Target<'a>, Totals)],
        cost: bool,
        expanded: bool,
    ) -> Option<Target<'a>> {
        let total = value(&self.total, cost);
        let units = if cost {
            "reported + estimated cost"
        } else {
            "tracked tokens"
        };
        ui.weak(format!("Share of {} {units}", amount(&self.total, cost)));
        let mut selected = None;
        let style = egui::TextStyle::Body;
        let height = (ui.text_style_height(&style) + 14.).max(ui.spacing().interact_size.y);
        let font = style.resolve(ui.style());
        for (target, t) in rows
            .iter()
            .take(if expanded { rows.len() } else { PREVIEW })
        {
            let clickable = *target != Target::Unknown;
            let sense = if clickable {
                egui::Sense::click()
            } else {
                egui::Sense::hover()
            };
            let (rect, row) =
                ui.allocate_exact_size(egui::vec2(ui.available_width(), height), sense);
            if !ui.is_rect_visible(rect) {
                continue;
            }
            let (name, hint) = match target {
                Target::Thread(id) => {
                    let (thread, h) = state.thread_data(*id)?;
                    let name = thread.label(h);
                    (
                        name.to_owned(),
                        format!(
                            "{} · #{id}\n{name}",
                            project_label(thread.project.as_deref(), recent)
                        ),
                    )
                }
                Target::Project(path) => (
                    project_label(*path, recent),
                    path.map(crate::projects::display_path)
                        .unwrap_or_else(|| "Threads outside projects".into()),
                ),
                Target::Unknown => (
                    "Unattributed".into(),
                    "No matching local thread. Includes unlinked calls and device summaries."
                        .into(),
                ),
            };
            let share = value(t, cost) / total;
            let right = format!("{}  ·  {}", amount(t, cost), percent(share));
            if clickable {
                row.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Button,
                        true,
                        format!("{name}  {right}"),
                    )
                });
                if row.clicked() {
                    selected = Some(*target);
                }
                if row.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
            }
            let color = if !clickable {
                ui.visuals().weak_text_color()
            } else if row.hovered() || row.has_focus() {
                ui.painter()
                    .rect_filled(rect, 3, ui.visuals().widgets.hovered.weak_bg_fill);
                ui.visuals().hyperlink_color
            } else {
                colors()[1]
            };
            let paint = ui.painter().with_clip_rect(rect);
            let ink = ui.visuals().text_color();
            let y = rect.center().y - 2.;
            let amount_rect = paint.text(
                egui::pos2(rect.right(), y),
                egui::Align2::RIGHT_CENTER,
                right,
                font.clone(),
                ink,
            );
            let space = amount_rect.left() - rect.left() - ui.spacing().item_spacing.x;
            if space > 0. {
                let mut job = egui::text::LayoutJob::simple(name, font.clone(), ink, space);
                job.wrap.max_rows = 1;
                job.wrap.break_anywhere = true;
                let text = ui.fonts(|f| f.layout_job(job));
                paint.galley(egui::pos2(rect.left(), y - text.size().y / 2.), text, ink);
            }
            row.on_hover_ui(|ui| {
                ui.label(hint);
                super::totals(ui, t, cost);
            });
            let mut bar = rect;
            bar.set_top(rect.bottom() - 3.);
            paint.rect_filled(bar, 2, ui.visuals().faint_bg_color);
            bar.set_width(rect.width() * share as f32);
            paint.rect_filled(bar, 2, color);
        }
        selected
    }
}

fn switch(ui: &mut egui::Ui, threads: &mut bool) {
    ui.horizontal_wrapped(|ui| {
        ui.selectable_value(threads, false, "Projects");
        ui.selectable_value(threads, true, "Threads");
    });
}

fn value(t: &Totals, cost: bool) -> f64 {
    if cost {
        t.reported + t.estimated
    } else {
        t.tokens() as f64
    }
}

fn amount(t: &Totals, cost: bool) -> String {
    if cost {
        let usd = value(t, true);
        return if usd < 0.01 {
            "<$0.01".into()
        } else {
            format!("${usd:.2}")
        };
    }
    let n = t.tokens();
    for (unit, suffix) in [
        (1_000_000_000_000, "T"),
        (1_000_000_000, "B"),
        (1_000_000, "M"),
        (1_000, "K"),
    ] {
        if n >= unit {
            return format!("{:.1}{suffix}", n as f64 / unit as f64).replace(".0", "");
        }
    }
    grouped(n)
}

fn percent(share: f64) -> String {
    if share < 0.01 {
        "<1%".into()
    } else if share > 0.995 && share < 1. {
        ">99%".into()
    } else {
        format!("{:.0}%", share * 100.)
    }
}

impl Panel {
    fn drill_down(&mut self, target: Target<'_>) {
        match target {
            Target::Project(path) => {
                self.project = project_key(path);
                self.chat.clear();
            }
            Target::Thread(id) => self.chat = id.to_string(),
            Target::Unknown => return,
        }
        self.threads = true;
        self.expanded = false;
        self.scroll_top = true;
    }

    /// The compact view is always local. Opening it in Tokens must reproduce
    /// the same selection, even after browsing a peer or an external history.
    pub(in crate::desktop) fn top_usage(
        &mut self,
        ui: &mut egui::Ui,
        state: &State,
        recent: &[Project],
        provider: &str,
    ) -> bool {
        let now = crate::automation::now();
        let (start, _, _) = period(WEEK, false, now);
        let mut sources = BTreeMap::new();
        for row in state.reporting.local.iter().filter(|r| {
            (start..=now).contains(&r.hour)
                && r.totals.tokens() > 0
                && (provider.is_empty() || provider == r.source)
        }) {
            if !sources.contains_key(&row.source) {
                sources.insert(row.source.clone(), provider_name(state, &row.source));
            }
        }
        if sources.is_empty() {
            return false;
        }
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.strong("Top usage");
            ui.weak("This device · 7 days");
            if sources.len() > 1 {
                super::select(ui, "All providers", &mut self.top_provider, &sources);
            } else if let Some(name) = sources.values().next() {
                ui.weak(name);
            }
        });
        let provider = if sources.len() > 1 {
            self.top_provider.as_str()
        } else {
            provider
        };
        let usage = Breakdown::recent(state, provider, now);
        switch(ui, &mut self.threads);
        let rows = usage.ranked(state, self.threads, false);
        let selected = usage.list(ui, state, recent, &rows, false, false);
        let link = if self.threads {
            "See full thread usage →"
        } else {
            "See full project usage →"
        };
        let open = ui.link(link).clicked() || selected.is_some();
        ui.separator();
        if open {
            self.tab = 1;
            self.range = WEEK;
            self.device = "local".into();
            self.provider = provider.into();
            self.model.clear();
            self.source.clear();
            self.chat.clear();
            self.project.clear();
            self.expanded = true;
            self.scroll_top = true;
            if let Some(target) = selected {
                self.drill_down(target);
            }
        }
        open
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        desktop::transcript_tests::visible_text,
        reporting::{self, Row},
        state::Conversation,
    };

    fn chat(state: &mut State, id: u64, path: Option<&str>, title: &str) {
        let mut chat = Conversation::default();
        chat.thread.project = path.map(Into::into);
        chat.thread.title = title.into();
        state.chats.insert(id, chat);
    }

    fn usage(chat: Option<u64>, hour: i64, source: &str, input: u64) -> Row {
        Row {
            chat,
            hour,
            source: source.into(),
            model: format!("@{source}/small"),
            totals: Totals {
                input,
                read: input / 2,
                calls: 1,
                metered: 1,
                ..Default::default()
            },
        }
    }

    #[test]
    fn shares_keep_all_measured_tokens_and_split_same_named_folders() {
        let now = 24 * reporting::DAY;
        let start = now - 6 * reporting::DAY;
        let mut state = State::default();
        state.chat_id = 1;
        state.thread.project = Some("a/game".into());
        chat(&mut state, 2, Some("a/game"), "Scene");
        chat(&mut state, 3, Some("b/game"), "Scene");
        chat(&mut state, 4, None, "Other");
        let mut first = usage(Some(1), start, "a", 280);
        first.totals.output = 20;
        first.totals.reasoning = 10;
        first.totals.estimated = 0.50;
        let mut other = usage(Some(3), now, "a", 250);
        other.totals.reported = 2.;
        state.reporting.local = std::sync::Arc::new(vec![
            first,
            usage(Some(2), now, "a", 200),
            usage(Some(1), now, "a", 50),
            other,
            usage(Some(4), now, "a", 100),
            usage(None, now, "a", 45),
            usage(Some(999), now, "a", 55),
            usage(Some(3), start - 3600, "a", 9000),
            usage(Some(4), now + 3600, "a", 9000),
            usage(Some(3), now, "b", 2000),
        ]);
        let data = Breakdown::recent(&state, "a", now);
        assert_eq!(data.total.tokens(), 1000);
        assert_eq!(Breakdown::recent(&state, "", now).total.tokens(), 3000);
        let ranked = data.ranked(&state, false, false);
        assert_eq!(
            ranked
                .iter()
                .map(|(k, t)| (*k, t.tokens()))
                .collect::<Vec<_>>(),
            [
                (Target::Project(Some(Path::new("a/game"))), 550),
                (Target::Project(Some(Path::new("b/game"))), 250),
                (Target::Project(None), 100),
                (Target::Unknown, 100),
            ]
        );
        assert_eq!(data.ranked(&state, true, false)[0].0, Target::Thread(1));
        assert_eq!(
            data.ranked(&state, false, true)[0].0,
            Target::Project(Some(Path::new("b/game")))
        );
        assert_eq!(amount(&data.total, true), "$2.50");
        assert_eq!(
            amount(
                &Totals {
                    input: 241_300_000,
                    ..Default::default()
                },
                false
            ),
            "241.3M"
        );
        assert_eq!(percent(0.004), "<1%");
    }

    #[test]
    fn compact_usage_drills_into_filtered_threads_and_back_without_sending() {
        let mut state = State::default();
        state.chat_id = 99;
        let now = crate::automation::now() / 3600 * 3600;
        chat(&mut state, 1, Some("a/Waterward"), "Map details");
        chat(
            &mut state,
            2,
            Some("a/Waterward"),
            &"Long thread ".repeat(50),
        );
        chat(&mut state, 3, Some("b/Other"), "Another");
        state.reporting.local = std::sync::Arc::new(vec![
            usage(Some(1), now, "a", 400),
            usage(Some(2), now, "a", 200),
            usage(Some(3), now, "a", 200),
            usage(Some(2), now, "b", 5000),
        ]);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        for width in [280., 360., 1024.] {
            let ctx = egui::Context::default();
            let mut panel = Panel {
                source: "history".into(),
                device: "peer".into(),
                model: "old".into(),
                project: "old".into(),
                chat: "15".into(),
                ..Default::default()
            };
            let draw = |p: &mut Panel, events| {
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 1350.),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            if p.tab == 0 {
                                p.top_usage(ui, &state, &[], "a");
                            } else {
                                super::super::graph(p, &state, &[], ui, &tx);
                            }
                            assert!(
                                ui.min_rect().width() <= width,
                                "overflow at {width}: {:?}",
                                ui.min_rect()
                            );
                        });
                    },
                )
            };
            let click = |p: &mut Panel, title: &str| {
                let out = draw(p, vec![]);
                let pos = visible_text(&out, title)
                    .unwrap_or_else(|| panic!("missing {title} at {width}"));
                for pressed in [true, false] {
                    draw(
                        p,
                        vec![
                            egui::Event::PointerMoved(pos),
                            egui::Event::PointerButton {
                                pos,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: egui::Modifiers::default(),
                            },
                        ],
                    );
                }
            };
            let out = draw(&mut panel, vec![]);
            assert!(visible_text(&out, "600  ·  75%").is_some());
            click(&mut panel, "Waterward");
            assert_eq!(panel.project, "a/Waterward");
            assert_eq!((panel.tab, panel.range), (1, WEEK));
            assert_eq!(panel.provider, "a");
            assert_eq!(panel.device, "local");
            assert!(panel.source.is_empty() && panel.chat.is_empty() && panel.model.is_empty());
            let out = draw(&mut panel, vec![]);
            assert!(visible_text(&out, "400  ·  67%").is_some());
            assert!(visible_text(&out, "200  ·  33%").is_some());
            click(&mut panel, "Map details");
            assert_eq!(panel.chat, "1");
            click(&mut panel, "← All threads");
            assert!(panel.chat.is_empty());
            click(&mut panel, "← All projects");
            assert!(panel.project.is_empty() && !panel.threads);
            click(&mut panel, "Threads");
            assert!(panel.threads);
        }
        assert!(rx.try_recv().is_err());
    }
}
