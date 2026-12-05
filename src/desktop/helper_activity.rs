use super::*;
use crate::state::{HelperRun, HelperStatus};

pub(super) fn show(ui: &mut egui::Ui, chat: u64, runs: &[HelperRun]) {
    if runs.is_empty() {
        return;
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
                    for run in runs.iter().rev() {
                        ui.push_id((&run.id, chat), |ui| entry(ui, run));
                    }
                });
        });
}

fn entry(ui: &mut egui::Ui, run: &HelperRun) {
    let status = run.status.label();
    let first_line = run
        .assignment
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("Helper");
    let label = format!("{status} · {}", first_line.trim());
    tool_activity::row(
        ui,
        Icon::Swarm,
        &label,
        matches!(run.status, HelperStatus::Failed),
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
        },
    );
}
