//! Read-only overview. Use the engine snapshot without probing providers, sync paths or files.
use super::{
    Desktop, View, egui, route,
    tasks::{subtitle, tile},
};
use crate::automation::{RunStatus, local_time, now};

#[derive(Default, Debug, PartialEq, Eq)]
struct QueueHealth {
    waiting: usize,
    held: usize,
    timed: usize,
    oldest: Option<i64>,
    next_retry: Option<i64>,
}

fn queue_health(view: &View) -> QueueHealth {
    let mut summary = QueueHealth::default();
    let state = &view.state;
    for task in &state.queue {
        // An active model request remains in the queue until its reply arrives.
        if view.reply_in(task.origin.unwrap_or(state.chat_id)) == Some(task.id) {
            continue;
        }
        if let Some(at) = task.retry_at {
            summary.timed += 1;
            summary.next_retry = Some(summary.next_retry.map_or(at, |old| old.min(at)));
        } else if state.held || task.hold_reason.is_some() {
            summary.held += 1;
        } else {
            summary.waiting += 1;
            if let Some(at) = task.queued_at {
                summary.oldest = Some(summary.oldest.map_or(at, |old| old.min(at)));
            }
        }
    }
    summary
}

fn queue_panel(ui: &mut egui::Ui, view: &View, time: i64) {
    let q = queue_health(view);
    ui.strong("Work queue");
    ui.label(format!(
        "Responding · {}    Queued · {}    Held · {}    Timed · {}",
        view.replies.len(),
        q.waiting,
        q.held,
        q.timed
    ));
    if !view.sync_waiting.is_empty() {
        subtitle(
            ui,
            &format!(
                "Checking for newer chat history before sending · {}",
                view.sync_waiting.len()
            ),
        );
    }
    if let Some(at) = q.oldest {
        subtitle(
            ui,
            &format!("Oldest queued request arrived {}", local_time(at)),
        );
    }
    if let Some(at) = q.next_retry {
        let label = if at <= time {
            "Timed task due since"
        } else {
            "Next timed task"
        };
        subtitle(ui, &format!("{label} · {}", local_time(at)));
    }
    if view.state.held || q.held > 0 {
        subtitle(
            ui,
            "Review holds in Work queue. Resume a held task from its conversation.",
        );
    }
    let tools = view.searches.len() + usize::from(view.job.is_some());
    let reconnecting = view
        .remote_threads
        .values()
        .filter(|remote| remote.reconnecting)
        .count();
    if tools > 0 || !view.remote_threads.is_empty() {
        subtitle(
            ui,
            &format!(
                "Background tools and searches · {tools}    Remote chats · {}    Reconnecting · {reconnecting}",
                view.remote_threads.len()
            ),
        );
    }
}

fn attention_panel(ui: &mut egui::Ui, view: &View, time: i64) {
    let waiting = crate::attention::waiting(view);
    let count: usize = waiting.values().map(Vec::len).sum();
    let remote: usize = view
        .remote_threads
        .values()
        .map(|remote| remote.work.questions.len() + usize::from(remote.work.permission.is_some()))
        .sum();
    ui.strong("Decisions and schedules");
    if count == 0 && remote == 0 {
        ui.label("No pending decisions.");
    } else {
        if count > 0 {
            ui.label(format!(
                "Pending decisions · {count}    Chats · {}",
                waiting.len()
            ));
            subtitle(ui, "Open Needs attention to review requests.");
        }
        if remote > 0 {
            ui.label(format!("Reported by other devices · {remote}"));
        }
    }
    let auto = &view.state.automation;
    let enabled = auto.schedules.iter().filter(|schedule| schedule.enabled);
    let due = enabled
        .clone()
        .filter(|schedule| schedule.next <= time)
        .count();
    let next = enabled
        .clone()
        .filter(|schedule| schedule.next > time)
        .map(|schedule| schedule.next)
        .min();
    let active = auto.runs.values().filter(|run| run.status.active()).count();
    ui.label(format!(
        "Enabled schedules · {}    Due · {due}    Active runs · {active}",
        enabled.count()
    ));
    if let Some(next) = next {
        subtitle(ui, &format!("Next scheduled start · {}", local_time(next)));
    }
    let failed = auto
        .runs
        .values()
        .filter(|run| {
            matches!(run.status, RunStatus::Failed | RunStatus::Interrupted)
                && (time - 86_400..=time).contains(&run.finished.unwrap_or(run.started))
        })
        .count();
    if failed > 0 {
        subtitle(
            ui,
            &format!("Failed or interrupted in the past 24 hours · {failed}. Review them in Runs."),
        );
    }
}

fn providers_panel(ui: &mut egui::Ui, view: &View) {
    let state = &view.state;
    let sources = view
        .models
        .iter()
        .map(|model| route(model).0)
        .collect::<std::collections::BTreeSet<_>>()
        .len();
    ui.strong("Model catalog");
    ui.label(format!(
        "Models · {}    Sources · {}    With vision · {}",
        view.models.len(),
        sources,
        view.vision.len()
    ));
    let local_chat = !view.remote_threads.contains_key(&state.chat_id)
        && state.placement.host(state.chat_id).is_none();
    if view.connecting {
        subtitle(ui, "Checking a provider connection…");
    } else if view.models.is_empty() {
        subtitle(
            ui,
            "No models listed on this device. Check Settings › Model providers.",
        );
    } else if local_chat && !state.model.is_empty() && !view.models.contains(&state.model) {
        subtitle(
            ui,
            "The current chat’s model is missing from the catalog. Choose a model in the composer.",
        );
    }
    let auth = state
        .providers
        .iter()
        .filter(|provider| provider.needs_auth)
        .count();
    let empty = state
        .providers
        .iter()
        .filter(|provider| provider.models.is_empty() && !provider.needs_auth)
        .count()
        + usize::from(
            state.preferences.ollama_on
                && !view
                    .models
                    .iter()
                    .any(|model| matches!(route(model).0, "ollama" | "ollama-cloud")),
        );
    if auth > 0 || empty > 0 {
        subtitle(
            ui,
            &format!("Providers needing credentials · {auth}    Empty catalogs · {empty}"),
        );
    }
    subtitle(
        ui,
        "Catalogs may be cached. Refresh them in Settings › Model providers.",
    );
}

fn sync_panel(ui: &mut egui::Ui, view: &View) {
    ui.strong("Device sync");
    let Some(sync) = &view.state.space else {
        subtitle(ui, "Sync is not configured on this device.");
        return;
    };
    let status = &sync.status;
    let label = if sync.paused {
        "Paused"
    } else if status.syncing {
        "Syncing"
    } else if status.error.is_some() {
        "Last sync failed"
    } else if !status.waiting.is_empty() {
        "Waiting for devices"
    } else if sync.wanted.is_some() {
        "Sync requested"
    } else {
        "Idle"
    };
    let paired = view
        .sync_devices
        .iter()
        .filter(|(_, _, own, removed)| !own && !removed)
        .count();
    let background = if sync.switches.background {
        "on"
    } else {
        "off"
    };
    ui.label(format!(
        "{label}    Other devices · {paired}    Background sync {background}"
    ));
    match status.last_ok {
        Some(at) => subtitle(ui, &format!("Last successful sync · {}", local_time(at))),
        None => subtitle(ui, "No successful sync recorded yet."),
    }
    if !status.waiting.is_empty() {
        subtitle(
            ui,
            &format!(
                "Unreachable devices · {}. They can catch up when available.",
                status.waiting.len()
            ),
        );
    }
    if status.error.is_some() || sync.paused {
        subtitle(ui, "Open Settings › Sync for details and recovery options.");
    }
}

fn timing_panel(ui: &mut egui::Ui, view: &View, time: i64) {
    let last_day = time - 86_400..=time;
    let samples = view
        .state
        .slow_operations
        .iter()
        .filter(|event| last_day.contains(&event.time));
    ui.strong("Performance and failures · Last 24 hours");
    if let Some(worst) = samples.clone().max_by_key(|event| event.millis) {
        ui.label(format!(
            "Longest sample · {} ms · {}",
            worst.millis, worst.phase
        ));
        subtitle(
            ui,
            &format!(
                "Slow samples · {}. Operations under 250 ms and some repeats are omitted.",
                samples.clone().count()
            ),
        );
        ui.collapsing("Recent slow operations", |ui| {
            for event in samples.rev().take(8) {
                ui.label(format!(
                    "{} · {} ms · {}",
                    local_time(event.time),
                    event.millis,
                    event.phase
                ));
            }
        });
    } else {
        subtitle(ui, "No operations of 250 ms or longer were recorded.");
    }
    let failures = view
        .state
        .failures
        .iter()
        .filter(|event| last_day.contains(&event.time));
    if let Some(last) = failures.clone().next_back() {
        ui.label(format!(
            "Recorded failures · {}    Latest · {} · {}",
            failures.count(),
            last.reason.label(),
            local_time(last.time)
        ));
        subtitle(
            ui,
            "Open Settings › Troubleshooting to review the affected chats.",
        );
    } else {
        subtitle(ui, "No model or tool failures recorded.");
    }
}

impl Desktop {
    pub(super) fn workspace_health(&mut self, ui: &mut egui::Ui) {
        let time = now();
        ui.heading("Workspace health");
        subtitle(
            ui,
            "Local times · Based on recorded activity on this device.",
        );
        tile(ui, |ui| queue_panel(ui, &self.view, time));
        tile(ui, |ui| attention_panel(ui, &self.view, time));
        tile(ui, |ui| providers_panel(ui, &self.view));
        tile(ui, |ui| sync_panel(ui, &self.view));
        tile(ui, |ui| timing_panel(ui, &self.view, time));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_health_counts_active_replies_holds_and_timers_only_once() {
        let mut engine = crate::engine::Engine {
            root: ".".into(),
            state: Default::default(),
            store: None,
            jobs: Default::default(),
            api: crate::ollama::Ollama::new().unwrap(),
            models: vec!["one".into()],
        };
        engine.state.model = "one".into();
        for text in ["active", "paused", "retry", "waiting"] {
            engine.command(text, false).unwrap();
        }
        let mut view = View {
            state: engine.state,
            ..View::default()
        };
        let queue = &mut view.state.queue;
        let (_, stream) = tokio::sync::watch::channel(Default::default());
        view.replies
            .insert(view.state.chat_id, (queue[0].id, stream));
        queue[1].hold_reason = Some("Paused".into());
        queue[2].hold_reason = Some("Try later".into());
        queue[2].retry_at = Some(100);
        queue[3].queued_at = Some(75);
        assert_eq!(
            queue_health(&view),
            QueueHealth {
                waiting: 1,
                held: 1,
                timed: 1,
                next_retry: Some(100),
                oldest: Some(75),
            }
        );
        view.state.held = true;
        assert_eq!(
            queue_health(&view),
            QueueHealth {
                waiting: 0,
                held: 2,
                timed: 1,
                next_retry: Some(100),
                oldest: None,
            }
        );
    }
}
