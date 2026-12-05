use super::*;
use crate::state::{HelperRun, HelperStatus};

pub(super) fn show(ui: &mut egui::Ui, chat: u64, runs: &[HelperRun]) -> Option<String> {
    if runs.is_empty() {
        return None;
    }
    let running = runs
        .iter()
        .filter(|run| matches!(run.status, HelperStatus::Running))
        .count();
    let title = if running > 0 {
        format!("Helper activity · {running} running")
    } else {
        format!("Helper activity · {}", runs.len())
    };
    let mut change = None;
    egui::CollapsingHeader::new(title)
        .id_salt(("helper-activity", chat))
        .default_open(running > 0)
        .show_unindented(ui, |ui| {
            let height = (ui.available_height() * 0.36).clamp(48., 320.);
            egui::ScrollArea::vertical()
                .id_salt(("helper-list", chat))
                .max_height(height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    let mut groups = std::collections::HashMap::<&str, Vec<&HelperRun>>::new();
                    for run in runs {
                        if let Some(s) = &run.swarm { groups.entry(&s.id).or_default().push(run); }
                    }
                    for run in runs.iter().rev() {
                        if let Some(s) = &run.swarm {
                            if let Some(members) = groups.remove(s.id.as_str()) {
                                egui::CollapsingHeader::new(format!("Swarm · {}", s.coordinator))
                                    .id_salt(("swarm", &s.id)).default_open(true).show(ui, |ui| {
                                        for member in members { ui.push_id(&member.id, |ui| entry(ui, member, chat, &mut change)); }
                                    });
                            }
                        } else { ui.push_id((&run.id, chat), |ui| entry(ui, run, chat, &mut change)); }
                    }
                });
        });
    change
}

fn entry(ui: &mut egui::Ui, run: &HelperRun, chat: u64, change: &mut Option<String>) {
    let status = run.status.label();
    let first_line = run
        .assignment
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("Helper");
    let label = format!("{status} · {}", first_line.trim());
    let mut badge = run.glyph();
    tool_activity::row_with(
        ui,
        &label,
        matches!(run.status, HelperStatus::Failed),
        |ui, _| helper_badges::symbol(ui, run.glyph()),
        |ui| {
            ui.add(egui::Label::new(Text::new(&run.assignment).strong()).wrap());
            ui.add(egui::Label::new(format!("{} · Task #{}", run.model, run.task)).wrap());
            if let Some(trust) = &run.trust {
                ui.weak(format!("Trust ceiling · {} · Called by {}", trust.level, trust.caller));
            }
            for (label, stamp) in [("Started", Some(run.started)), ("Finished", run.finished)] {
                if let Some(time) =
                    stamp.and_then(|stamp| chrono::DateTime::from_timestamp(stamp, 0))
                {
                    ui.weak(format!(
                        "{label} {}",
                        time.with_timezone(&chrono::Local)
                            .format("%b %d, %Y %H:%M:%S")
                    ));
                }
            }
            if !run.result.is_empty() {
                ui.separator();
                ui.add(egui::Label::new(&run.result).wrap().selectable(true));
            }
            ui.horizontal(|ui| {
                if helper_badges::picker(ui, &mut badge) {
                    *change = Some(format!("/helper-glyph {chat} {} {} {}", run.id, badge.shape, badge.color));
                }
                ui.label("Helper glyph");
            });
        },
    );
}
