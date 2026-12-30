//! Usage is separate from execution policy. Peer snapshots are display-only.
use super::*;
use crate::reporting::{self, DAY, Totals};
use std::collections::BTreeMap;
mod ranking;
mod saved;
use ranking::{Breakdown, project_key, project_label};
type Tx = tokio::sync::mpsc::UnboundedSender<String>;

#[derive(Default)]
pub(super) struct Panel {
    opened: bool,
    tab: usize,
    range: usize,
    source: String,
    device: String,
    model: String,
    provider: String,
    project: String,
    chat: String,
    preview_threads: bool,
    filters: bool,
    offset: usize,
    query: String,
    open_chat: Option<u64>,
    saved: saved::Browser,
    preview: Option<ranking::Preview>,
    threads: bool,
    scroll_top: bool,
    price: Option<(String, [f64; 4])>,
}
fn grouped(n: u64) -> String {
    let mut s = n.to_string();
    for i in (1..s.len()).rev().skip(2).step_by(3) {
        s.insert(i, ',');
    }
    s
}
fn date(at: i64) -> String {
    chrono::DateTime::from_timestamp(at, 0)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%b %d · %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "unknown".into())
}
fn select(ui: &mut egui::Ui, id: &str, sel: &mut String, items: &BTreeMap<String, String>) {
    if !items.contains_key(sel) {
        sel.clear();
    }
    // Reserve each selector's width before laying out its contents so the
    // wrapped toolbar can move the whole control to the next line.
    let width = ((ui.max_rect().width() - ui.spacing().item_spacing.x) / 2.).clamp(100., 145.);
    ui.allocate_ui_with_layout(
        egui::vec2(width, ui.spacing().interact_size.y),
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            egui::ComboBox::from_id_salt(id)
                .width(width)
                .truncate()
                .selected_text(items.get(sel).map(String::as_str).unwrap_or(id))
                .show_ui(ui, |ui| {
                    ui.selectable_value(sel, String::new(), id);
                    for (key, name) in items {
                        ui.selectable_value(sel, key.clone(), name);
                    }
                });
        },
    );
}
fn window(ui: &mut egui::Ui, w: &crate::usage::Window, now: i64, stale: bool) {
    ui.horizontal_wrapped(|ui| {
        ui.strong(&w.name);
        ui.label(format!(
            "{:.1}% used  ·  {:.1}% left",
            w.used,
            100. - w.used
        ));
        if let Some(t) = w.reset {
            let m = t.saturating_sub(now).max(0).saturating_add(59) / 60;
            if m > 0 {
                ui.weak(format!("Resets {}  ·  {}h {}m", date(t), m / 60, m % 60));
            } else {
                ui.weak("Reset passed · waiting for update");
            }
        } else {
            ui.weak("No reset reported");
        }
    });
    let color = if stale {
        ui.visuals().weak_text_color()
    } else if w.used >= 85. {
        egui::Color32::from_rgb(225, 145, 71)
    } else {
        colors()[1]
    };
    ui.add(
        egui::ProgressBar::new(w.used as f32 / 100.)
            .fill(color)
            .desired_height(7.),
    );
    ui.add_space(7.);
}
fn toggle(ui: &mut egui::Ui, tx: &Tx, name: &str, label: &str, mut value: bool) {
    if ui.checkbox(&mut value, label).changed() {
        let _ = tx.send(format!(
            "/report-source {}",
            serde_json::json!([name, value])
        ));
    }
}
fn limits(ui: &mut egui::Ui, state: &crate::state::State) {
    let r = &state.reporting;
    let now = crate::automation::now();
    let mut seen = BTreeMap::new();
    for (device, accounts) in std::iter::once(("This device", &r.accounts))
        .chain(r.peers.values().map(|p| (p.name.as_str(), &p.accounts)))
    {
        for (name, s) in accounts {
            let key = if s.account.is_empty() {
                format!("{device}-{name}")
            } else if std::ptr::eq(accounts, &r.accounts) {
                state
                    .space
                    .as_ref()
                    .and_then(|sp| {
                        sp.identity
                            .keys
                            .tag(
                                crate::sync::core::Kind::Settings,
                                &format!("quota/{}", s.account),
                            )
                            .ok()
                    })
                    .unwrap_or_else(|| s.account.clone())
            } else {
                s.account.clone()
            };
            let item = seen.entry((name, key)).or_insert((device, s));
            if (s.fresh(now), s.checked) > (item.1.fresh(now), item.1.checked) {
                *item = (device, s);
            }
        }
    }
    for ((name, key), (device, s)) in seen {
        ui.group(|ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.heading(name);
                ui.label(&s.plan);
                ui.weak(format!("{} · {}", device, key.chars().take(6).collect::<String>()));
            });
            if s.checked > 0 {
                let label = if s.fresh(now) { "Account-wide" } else { "Stale reading" };
                ui.weak(format!("{label} · {}", date(s.checked)));
            }
            if let Some(e) = &s.error {
                ui.colored_label(ui.visuals().warn_fg_color, e);
            }
            for w in &s.windows {
                window(ui, w, now, !s.fresh(now));
            }
            if name == "Codex" && state.household_reserve > 0 {
                ui.weak(format!("Spindle household reserve {}% · verified separately on the signed-in connection", state.household_reserve));
            }
            // A newer peer window can win without hiding this device's account history.
            let local = r.accounts.get(name).filter(|local| {
                !local.account.is_empty() && state.space.as_ref()
                    .and_then(|sp| sp.identity.keys.tag(crate::sync::core::Kind::Settings,
                        &format!("quota/{}", local.account)).ok())
                    .is_some_and(|k| k == key)
            }).unwrap_or(s);
            if let Some(n) = local.lifetime {
                ui.label(format!("{} lifetime account tokens", grouped(n)));
            }
            if !local.daily.is_empty() {
                ui.push_id(&key, |ui| ui.collapsing("Account token history", |ui| {
                    ui.weak(format!("Last checked {}", date(local.checked)));
                    account_history(ui, &local.daily)
                }));
            }
        });
    }
    let a = &state.automation;
    let c = &a.cloud_usage;
    if !c.windows.is_empty() || c.requests.is_some() {
        ui.group(|ui| {
            ui.set_width(ui.available_width());
            ui.heading("Ollama Cloud");
            ui.weak(format!("Last check · {}", date(c.checked)));
            if let Some(n) = c.requests {
                ui.label(format!("{} requests in 7 days", grouped(n)));
            }
            for w in &c.windows {
                window(ui, w, now, !c.warnings.is_empty() || now - c.checked > 300);
            }
            for line in &c.warnings {
                ui.weak(line);
            }
        });
    }
    for (provider, (checked, windows)) in &a.provider_windows {
        ui.group(|ui| {
            ui.set_width(ui.available_width());
            let label = state
                .providers
                .iter()
                .find(|p| &p.id == provider)
                .map(|p| p.name.as_str())
                .unwrap_or(provider);
            ui.heading(label);
            ui.weak(format!(
                "Last response headers · {} · may include API throughput limits",
                date(*checked)
            ));
            for w in windows {
                window(ui, w, now, now - *checked > 300);
            }
        });
    }
}
fn account_history(ui: &mut egui::Ui, days: &BTreeMap<String, u64>) {
    let peak = days.values().copied().max().unwrap_or(0).max(1);
    let total = days.values().copied().fold(0u64, u64::saturating_add);
    ui.strong(format!(
        "{} tokens · {} reported days",
        grouped(total),
        days.len()
    ));
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 96.), egui::Sense::hover());
    let stride = rect.width() / days.len().max(1) as f32;
    for (i, n) in days.values().enumerate() {
        let x = rect.left() + i as f32 * stride;
        let h = rect.height() * (*n as f64 / peak as f64) as f32;
        ui.painter().rect_filled(
            egui::Rect::from_min_size(
                egui::pos2(x, rect.bottom() - h),
                egui::vec2((stride - 1.).max(1.), h),
            ),
            1.,
            colors()[1],
        );
    }
    if let Some(pos) = response.hover_pos()
        && let Some((d, n)) = days.iter().nth(((pos.x - rect.left()) / stride) as usize)
    {
        response.on_hover_text(format!("{d}  ·  {} tokens", grouped(*n)));
    }
    if let (Some(a), Some(b)) = (days.keys().next(), days.keys().next_back()) {
        ui.weak(format!("{a}  →  {b}   ·   busiest day {}", grouped(peak)));
    }
}
fn colors() -> [egui::Color32; 4] {
    use egui::Color32 as C;
    [
        C::from_rgb(95, 159, 230),
        C::from_rgb(59, 189, 144),
        C::from_rgb(169, 133, 223),
        C::from_rgb(227, 157, 67),
    ]
}
fn totals(ui: &mut egui::Ui, t: &Totals, cost: bool) {
    if cost {
        let dollars = |n: f64, count: u64| {
            if count == 0 {
                "—".to_owned()
            } else {
                format!("USD {n:.4}")
            }
        };
        ui.strong(format!(
            "{} reported   ·   {} estimated",
            dollars(t.reported, t.reported_calls),
            dollars(t.estimated, t.estimated_calls)
        ));
        ui.weak(format!(
            "{} unpriced or unreported · Cache savings {}",
            t.calls
                .saturating_sub(t.reported_calls.saturating_add(t.estimated_calls)),
            if t.savings_calls == 0 {
                "—".into()
            } else {
                format!("USD {:.4} across {} requests", t.savings, t.savings_calls)
            }
        ));
    } else {
        ui.strong(format!(
            "{} tokens  ·  {} of {} calls metered",
            grouped(t.tokens()),
            grouped(t.metered),
            grouped(t.calls)
        ));
        let [input, read, write, output] = t.parts();
        let value = |n, k: u64| if k == 0 { "—".into() } else { grouped(n) };
        ui.horizontal_wrapped(|ui| {
            for (i, item) in [
                format!("Other input {}", value(input, t.metered)),
                format!("Cache read {}", value(read, t.cache_reports)),
                format!("Cache write {}", value(write, t.write_reports)),
                format!("Output {}", value(output, t.metered)),
            ]
            .iter()
            .enumerate()
            {
                let (dot, _) = ui.allocate_exact_size(egui::vec2(9., 9.), egui::Sense::hover());
                ui.painter().circle_filled(dot.center(), 4., colors()[i]);
                ui.small(item);
            }
        });
        ui.weak(format!(
            "Reasoning {} within output · Helpers {} · Protocol retries {}",
            value(t.reasoning, t.reasoning_reports),
            t.helpers,
            t.retries
        ));
    }
}

fn bars(ui: &mut egui::Ui, bins: &[Totals], start: i64, step: i64, cost: bool) {
    let series = |t: &Totals| {
        if cost {
            [t.reported, t.estimated, 0., 0.]
        } else {
            t.parts().map(|x| x as f64)
        }
    };
    let peak = bins
        .iter()
        .map(|t| series(t).iter().sum::<f64>())
        .fold(0., f64::max);
    if peak <= 0. {
        ui.weak(if cost {
            "No priced calls in this selection"
        } else {
            "No reported tokens in this selection"
        });
        return;
    }
    let (rect, res) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 116.), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 6., ui.visuals().faint_bg_color);
    let stride = rect.width() / bins.len() as f32;
    for (i, t) in bins.iter().enumerate() {
        let x = rect.left() + i as f32 * stride;
        let mut y = rect.bottom();
        for (v, color) in series(t).into_iter().zip(colors()) {
            if v <= 0. {
                continue;
            }
            let top = y - (v / peak) as f32 * (rect.height() - 6.);
            p.rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(x + 0.4, top),
                    egui::pos2(x + (stride - 1.).max(0.8), y),
                ),
                1.,
                color,
            );
            y = top;
        }
    }
    if let Some(pos) = res.hover_pos() {
        let i = (((pos.x - rect.left()) / stride) as usize).min(bins.len() - 1);
        res.on_hover_ui(|ui| {
            ui.label(date(start + i as i64 * step));
            totals(ui, &bins[i], cost);
        });
    }
    ui.horizontal_wrapped(|ui| {
        ui.weak(date(start));
        ui.weak(if step == DAY {
            "Daily · UTC boundaries"
        } else {
            "Hourly"
        });
        ui.weak("→ now");
    });
}
fn period(range: usize, devices: bool, now: i64) -> (i64, i64, i64) {
    let days = [1, 7, 30, 90][range];
    let step = if days == 1 && !devices { 3600 } else { DAY };
    let count = if step == 3600 { 24 } else { days };
    (now / step * step - (count - 1) * step, step, count)
}
fn graph(
    panel: &mut Panel,
    state: &crate::state::State,
    recent: &[crate::projects::Project],
    ui: &mut egui::Ui,
    tx: &Tx,
) {
    let r = &state.reporting;
    let cost = panel.tab == 2;
    let mut feeds = BTreeMap::from([("local".to_owned(), "This device".to_owned())]);
    feeds.extend(r.peers.iter().map(|(id, d)| (id.clone(), d.name.clone())));
    let histories: BTreeMap<_, _> = r
        .history
        .keys()
        .map(|k| (k.clone(), format!("{k} history")))
        .collect();
    ui.horizontal_wrapped(|ui| {
        if ui.selectable_label(panel.filters, "Filters").clicked() {
            panel.filters = !panel.filters;
        }
        if !panel.source.is_empty()
            || !panel.device.is_empty()
            || !panel.model.is_empty()
            || !panel.provider.is_empty()
            || !panel.project.is_empty()
            || !panel.chat.is_empty()
        {
            if ui.link("Clear filters").clicked() {
                panel.source.clear();
                panel.device.clear();
                panel.model.clear();
                panel.provider.clear();
                panel.project.clear();
                panel.chat.clear();
                panel.reset_list();
            }
        }
    });
    if panel.filters {
        let previous = (panel.source.clone(), panel.device.clone());
        ui.horizontal_wrapped(|ui| {
            if !histories.is_empty() {
                select(ui, "Spindle", &mut panel.source, &histories);
            } else {
                panel.source.clear();
            }
            if panel.source.is_empty() {
                select(ui, "All devices", &mut panel.device, &feeds);
            }
        });
        if previous.0 != panel.source || previous.1 != panel.device {
            // Imported histories and peer summaries don't carry local conversation IDs.
            panel.chat.clear();
            panel.project.clear();
            panel.reset_list();
        }
    }
    let external = r.history.get(&panel.source);
    let devices = external.is_none() && panel.device != "local" && !r.peers.is_empty();
    ui.horizontal_wrapped(|ui| {
        for (idx, title) in [if devices { "Today" } else { "24h" }, "7d", "30d", "90d"]
            .iter()
            .enumerate()
        {
            ui.selectable_value(&mut panel.range, idx, *title);
        }
    });
    let now = crate::automation::now();
    let (start, step, count) = period(panel.range, devices, now);
    if devices {
        ui.weak("Paired summaries are daily. Select This device for hourly detail.");
    }
    let rows: Vec<_> = if let Some(history) = external {
        ui.weak("External history is shown separately to avoid double-counting imports and CLI helpers.");
        history.rows.iter().collect()
    } else {
        r.local
            .iter()
            .filter(|_| panel.device.is_empty() || panel.device == "local")
            .chain(
                r.peers
                    .iter()
                    .filter(|(id, _)| panel.device.is_empty() || *id == &panel.device)
                    .flat_map(|(_, p)| p.rows.iter()),
            )
            .collect()
    };
    let mut chat_projects = BTreeMap::new();
    let mut projects = BTreeMap::new();
    let mut models = BTreeMap::new();
    let mut providers = BTreeMap::new();
    for row in &rows {
        if panel.filters && !models.contains_key(&row.model) {
            models.insert(row.model.clone(), row.model.clone());
        }
        if panel.filters && !providers.contains_key(&row.source) {
            providers.insert(
                row.source.clone(),
                ranking::provider_name(state, &row.source),
            );
        }
        if (panel.filters || !panel.project.is_empty())
            && let Some(id) = row.chat
            && !chat_projects.contains_key(&id)
            && let Some((t, _)) = state.thread_data(id)
        {
            let path = t.project.as_deref();
            let key = project_key(path);
            projects
                .entry(key.clone())
                .or_insert_with(|| project_label(path, recent));
            chat_projects.insert(id, key);
        }
    }
    if panel.filters {
        ui.horizontal_wrapped(|ui| {
            select(ui, "All providers", &mut panel.provider, &providers);
            select(ui, "All models", &mut panel.model, &models);
            if !projects.is_empty() {
                select(ui, "All projects", &mut panel.project, &projects);
            } else {
                panel.project.clear();
            }
        });
    }
    let mut scope = vec![if external.is_some() {
        format!("{} history", panel.source)
    } else if panel.device.is_empty() {
        "All devices".into()
    } else {
        feeds
            .get(&panel.device)
            .cloned()
            .unwrap_or_else(|| "Unavailable device".into())
    }];
    if !panel.provider.is_empty() {
        scope.push(ranking::provider_name(state, &panel.provider));
    }
    if !panel.model.is_empty() {
        scope.push(panel.model.clone());
    }
    if let Some(name) = projects.get(&panel.project) {
        scope.push(name.clone());
    }
    ui.weak(scope.join(" · "));
    let chat = panel.chat.parse::<u64>().ok();
    if let Some(id) = chat {
        if let Some((thread, history)) = state.thread_data(id) {
            ui.strong(thread.label(history));
            ui.weak(format!(
                "{} · #{id}",
                project_label(thread.project.as_deref(), recent)
            ));
        }
        ui.horizontal_wrapped(|ui| {
            if ui.link("← All threads").clicked() {
                panel.chat.clear();
                panel.threads = true;
                panel.scroll_top = true;
            }
            if state.thread_data(id).is_some() && ui.button("Open chat").clicked() {
                panel.open_chat = Some(id);
            }
        });
    }
    let mut bins = vec![Totals::default(); count as usize];
    let mut by_model: BTreeMap<&str, Totals> = BTreeMap::new();
    let mut breakdown = Breakdown::default();
    for row in rows {
        if row.hour < start
            || row.hour > now
            || (!panel.model.is_empty() && row.model != panel.model)
            || (!panel.provider.is_empty() && row.source != panel.provider)
        {
            continue;
        }
        if chat.is_some() && row.chat != chat {
            continue;
        }
        if !panel.project.is_empty()
            && !row
                .chat
                .and_then(|id| chat_projects.get(&id))
                .is_some_and(|key| *key == panel.project)
        {
            continue;
        }
        let Some(bin) = bins.get_mut(((row.hour - start) / step) as usize) else {
            continue;
        };
        let mut t = row.totals.clone();
        if let Some((price, explicit)) = reporting::rate(state, &row.model) {
            t.price(price, explicit);
        }
        breakdown.add(row.chat, &t);
        bin.add(&t);
        by_model.entry(&row.model).or_default().add(&t);
    }
    ui.separator();
    if cost {
        ui.weak("Blue · reported cost     Green · API-equivalent estimate. Subscription bills and budgets are separate.");
    }
    totals(ui, &breakdown.total, cost);
    bars(ui, &bins, start, step, cost);
    if chat.is_none() {
        breakdown.detail(ui, panel, state, recent, cost);
    } else if !cost && !by_model.is_empty() {
        totals(ui, &breakdown.total, true);
    }
    if by_model.is_empty() {
        ui.label("For older conversations and imports, choose Saved chats.");
    }
    let mut models: Vec<_> = by_model.into_iter().collect();
    let value = |t: &Totals| {
        if cost {
            t.reported + t.estimated
        } else {
            t.tokens() as f64
        }
    };
    models.sort_by(|(_, a), (_, b)| value(b).total_cmp(&value(a)));
    if !models.is_empty() {
        ui.add_space(8.);
        ui.strong("By model");
    }
    for (model, t) in models {
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.strong(state.model_label(model));
            let sum = value(&breakdown.total);
            if cost && t.reported_calls == 0 && t.estimated_calls == 0 {
                ui.weak("Unpriced");
            } else if !cost && t.metered == 0 && t.tokens() == 0 {
                ui.weak("Unmetered");
            } else if sum > 0. {
                let amount = if cost {
                    format!("${:.4}", value(&t))
                } else {
                    format!("{} tokens", grouped(t.tokens()))
                };
                ui.label(format!("{amount} · {:.1}%", 100. * value(&t) / sum));
            }
            if cost && ui.small_button("Reporting prices…").clicked() {
                panel.price = Some((
                    model.to_owned(),
                    reporting::rate(state, model)
                        .map(|p| p.0)
                        .unwrap_or_default(),
                ));
            }
        });
        if value(&breakdown.total) > 0. {
            ui.add(
                egui::ProgressBar::new((value(&t) / value(&breakdown.total)) as f32)
                    .fill(colors()[1])
                    .desired_height(5.),
            );
        }
        ui.push_id(model, |ui| {
            ui.collapsing("Breakdown", |ui| {
                totals(ui, &t, false);
                totals(ui, &t, true);
            });
        });
        if cost
            && let Some((name, price)) = &mut panel.price
            && name == model
        {
            ui.label("USD per million tokens · applies to unpriced records");
            ui.horizontal_wrapped(|ui| {
                for (n, label) in price.iter_mut().zip(["Input", "Read", "Write", "Output"]) {
                    ui.label(label);
                    ui.add(egui::DragValue::new(n).speed(0.01).range(0.0..=1e9));
                }
            });
            if ui.button("Save prices").clicked() {
                let _ = tx.send(format!(
                    "/report-rate {}",
                    serde_json::json!([model, price])
                ));
                panel.price = None;
            }
        }
    }
}

impl Desktop {
    pub(super) fn open_usage_limits(&mut self) {
        self.usage_page.start_details("");
        self.usage_page.tab = 0;
        self.open_usage_details();
    }

    pub(super) fn open_usage_details(&mut self) {
        if self.sidebar_tab == sidebar::Tab::Usage {
            self.sidebar_tab = sidebar::Tab::Chats;
        }
        self.navigate_to(Page::Usage);
        reporting::FOREGROUND.notify_one();
    }

    pub(super) fn usage_dashboard(&mut self, ui: &mut egui::Ui) {
        if !cfg!(target_os = "android")
            && !self.view.state.reporting.accounts_initialized
            && !self.usage_page.opened
        {
            self.usage_page.opened = true;
            let _ = self.tx.send(r#"/report-source ["open",true]"#.to_owned());
        }
        let state = &self.view.state;
        let r = &state.reporting;
        if std::mem::take(&mut self.usage_page.scroll_top) {
            ui.scroll_to_cursor(Some(egui::Align::Min));
        }
        ui.horizontal_wrapped(|ui| {
            if ui.link("← Chat").clicked() {
                self.page = Page::Chat;
            }
            for (i, label) in [
                (1, "Tokens"),
                (2, "Cost"),
                (3, "Saved chats"),
                (0, "Limits"),
            ] {
                ui.selectable_value(&mut self.usage_page.tab, i, label);
            }
            if ui
                .add_enabled(
                    !r.updating,
                    egui::Button::new(if r.updating { "Checking…" } else { "Refresh" }),
                )
                .clicked()
            {
                let _ = self.tx.send("/usage".into());
            }
        });
        ui.add_space(6.);
        if self.usage_page.tab == 3 {
            let previous = self.usage_page.saved.selected;
            self.usage_page.open_chat =
                self.usage_page
                    .saved
                    .show(ui, state, &self.projects.recent, &mut self.analytics);
            self.usage_page.scroll_top = previous != self.usage_page.saved.selected;
        } else if self.usage_page.tab == 0 {
            ui.strong("Subscription accounts");
            ui.weak("Read account-wide limits from installed CLIs every five minutes and on return. No prompt is sent.");
            if !cfg!(target_os = "android") {
                ui.horizontal_wrapped(|ui| {
                    for name in ["Codex", "Claude"] {
                        toggle(ui, &self.tx, name, name, r.enabled.contains(name));
                    }
                });
            }
            limits(ui, state);
        } else {
            graph(
                &mut self.usage_page,
                state,
                &self.projects.recent,
                ui,
                &self.tx,
            );
        }
        ui.separator();
        ui.collapsing("History sources and device sharing", |ui| {
            if !cfg!(target_os = "android") {
                ui.weak("Read usage metadata in selected local histories without importing conversations. Requires Python 3.11+.");
                for (name,label) in reporting::SOURCES[2..].iter().zip(["Codex history","Claude Code history","OpenCode history","Hermes history"]) {
                    ui.horizontal_wrapped(|ui| {
                        toggle(ui, &self.tx, name, label, r.enabled.contains(*name));
                        if let Some(h) = r.history.get(*name) {
                            ui.weak(if h.unavailable {
                                "Source unavailable · check its folder".into()
                            } else {
                                format!("{} files · {} skipped · {}", h.files, h.skipped, date(h.checked))
                            });
                        }
                    });
                }
                if let Some(e) = &r.scan_error {
                    ui.label(e);
                }
            }
            ui.weak("Share daily Spindle totals by model, costs and account windows with your paired pool. Previously shared records can remain on peers. External history stays local.");
            toggle(ui, &self.tx, "share", "Share usage with paired devices", r.share);
        });
        if let Some(id) = self.usage_page.open_chat.take() {
            self.open_conversation(id);
        }
        if ui.button("Budgets and automatic resume").clicked() {
            self.tasks.tab = 2;
            self.page = Page::Automations;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::transcript_tests::{fixture, visible_text};

    #[test]
    fn details_lists_chats_beyond_the_first_page_and_opens_the_exact_chat() {
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut app) = fixture(dir.path(), 0);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        app.tx = tx;
        app.view.state.reporting.accounts_initialized = true;
        app.draft = "Keep this".into();
        for id in 10..=36 {
            let mut chat = crate::state::Conversation::default();
            chat.thread.title = format!("Topic {id}");
            chat.thread.project = Some("Notes".into());
            app.view.state.chats.insert(id, chat);
            reporting::record(
                &mut app.view.state,
                "@a/fixture",
                &crate::automation::Observation {
                    input: 100 * id,
                    output: 10,
                    reported_usd: Some(0.01),
                    ..Default::default()
                },
                Some(id),
            );
        }
        app.view.state.model = "@a/fixture".into();
        let draw = |app: &mut Desktop, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(360., 1600.),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        if app.page == Page::Chat {
                            app.inline_usage(ui, false);
                        } else {
                            app.usage_dashboard(ui);
                        }
                        assert!(ui.min_rect().width() <= 360.);
                    });
                },
            )
        };
        let click = |app: &mut Desktop, title: &str| {
            let out = draw(app, vec![]);
            let pos = visible_text(&out, title).unwrap_or_else(|| panic!("missing {title}"));
            for pressed in [true, false] {
                draw(
                    app,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            pressed,
                            button: egui::PointerButton::Primary,
                            modifiers: Default::default(),
                        },
                    ],
                );
            }
        };
        click(&mut app, "Details");
        assert_eq!(app.page, Page::Usage);
        assert!(app.usage_page.threads);
        assert_eq!(app.usage_page.provider, "a");
        click(&mut app, "Next");
        assert!(visible_text(&draw(&mut app, vec![]), "Topic 10").is_some());
        app.usage_page.query = "#25".into();
        click(&mut app, "Topic 25");
        assert_eq!(app.usage_page.chat, "25");
        assert!(rx.try_recv().is_err());
        click(&mut app, "Open chat");
        assert_eq!(rx.try_recv().unwrap(), "/open 25");
        assert_eq!(app.draft, "Keep this");
        app.open_usage_limits();
        click(&mut app, "Saved chats");
        app.usage_page.saved.query = "#27".into();
        click(&mut app, "Topic 27");
        assert_eq!(app.usage_page.saved.selected, Some(27));
        click(&mut app, "Open chat");
        assert_eq!(rx.try_recv().unwrap(), "/open 27");
        assert_eq!(app.draft, "Keep this");
    }

    #[test]
    fn account_and_ledger_views_fit_phone_and_desktop() {
        assert_eq!(grouped(1_234_567), "1,234,567");
        let mut state = crate::state::State::default();
        let now = crate::automation::now();
        let mut snapshot = reporting::accounts::Snapshot {
            checked: now,
            plan: "Pro".into(),
            windows: vec![crate::usage::Window {
                name: "Weekly".into(),
                used: 25.,
                reset: Some(now + 3600),
            }],
            ..Default::default()
        };
        snapshot.daily.insert("2026-01-01".into(), 1024);
        state.reporting.accounts.insert("Codex".into(), snapshot);
        reporting::record(
            &mut state,
            "ergo:cloud",
            &crate::automation::Observation {
                input: 9_000,
                output: 700,
                cached_input: Some(5000),
                reported_usd: Some(0.02),
                ..Default::default()
            },
            None,
        );
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        for width in [320., 1024.] {
            for tab in 0..3 {
                let ctx = egui::Context::default();
                let mut panel = Panel {
                    tab,
                    ..Default::default()
                };
                let out = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 1024.),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            if tab == 0 {
                                limits(ui, &state);
                                account_history(ui, &state.reporting.accounts["Codex"].daily);
                            } else {
                                graph(&mut panel, &state, &[], ui, &tx);
                            }
                            assert!(
                                ui.min_rect().width() <= width,
                                "tab {tab} overflow at {width} px: {:?}",
                                ui.min_rect()
                            );
                        });
                    },
                );
                assert!(!out.shapes.is_empty());
            }
        }
        assert!(rx.try_recv().is_err());
    }
}
