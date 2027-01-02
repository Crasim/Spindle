use super::*;
use crate::bobbins::journal::{
    self,
    review::{self, Status},
};

fn tracked_text(ui: &mut egui::Ui, before: &str, after: &str) {
    let (old, new) = review::changed_span(before, after);
    let mut job = egui::text::LayoutJob::default();
    let font = egui::TextStyle::Body.resolve(ui.style());
    let body = egui::TextFormat::simple(font.clone(), ui.visuals().text_color());
    job.append(&before[..old.start], 0., body.clone());
    for (part, added) in [(&before[old.clone()], false), (&after[new], true)] {
        if part.is_empty() {
            continue;
        }
        let color = if added {
            crate::widgets::diff_added()
        } else {
            crate::widgets::diff_removed()
        };
        let mut style = egui::TextFormat::simple(font.clone(), color);
        let mark = egui::Stroke::new(1_f32, color);
        if added {
            style.underline = mark;
        } else {
            style.strikethrough = mark;
        }
        style.background = color.gamma_multiply(0.10);
        let text = part
            .replace('\r', "␍")
            .replace('\n', "↵\n")
            .replace('\t', "⇥");
        job.append(&text, 0., style);
    }
    job.append(before[old.end..].trim_end_matches(['\r', '\n']), 0., body);
    ui.add(egui::Label::new(job).wrap().selectable(true));
}

/// Both the note editor and the Bobbin show the same selectable changes.
/// Only the editor can offer replacing a conflicting saved line.
pub(in crate::desktop) fn review_suggestions(
    ui: &mut egui::Ui,
    key: &str,
    page: &journal::Page,
    change: &journal::Change,
    saved: Option<&str>,
    dirty: bool,
) -> Option<Value> {
    let current = saved.unwrap_or(&page.text);
    let items = review::plan(page.review_base(change), &change.text, current);
    let saved_hash = saved.map(|s| crate::tools::hash(s.as_bytes()));
    let id = ui.make_persistent_id(("suggestions", &change.id, &saved_hash));
    let mut selected = ui.data(|d| d.get_temp::<Vec<bool>>(id)).unwrap_or_else(|| {
        items
            .iter()
            .map(|item| matches!(item.status, Status::Clean | Status::AlreadyApplied))
            .collect()
    });
    let mut changed = false;
    let mut action = None;
    if dirty {
        ui.weak("Save your draft before merging.");
    }
    for (item, checked) in items.iter().zip(&mut selected) {
        ui.separator();
        let label = match item.status {
            Status::Conflict => "Replace my edit",
            Status::AlreadyApplied => "Already in your note",
            Status::Manual => "Overlapping edits · review manually in Notes",
            Status::Clean if item.before.is_empty() => "Insert",
            Status::Clean if item.after.is_empty() => "Remove",
            Status::Clean => "Change",
        };
        changed |= ui
            .add_enabled(
                item.status != Status::Manual,
                egui::Checkbox::new(checked, format!("{label} · Line {}", item.line)),
            )
            .changed();
        if item.status == Status::Manual {
            ui.weak("Showing the suggestion against the shared snapshot. Your current text will be kept.");
        }
        if item.status == Status::AlreadyApplied {
            ui.add(egui::Label::new(item.after).wrap().selectable(true));
        } else {
            tracked_text(ui, item.before, item.after);
        }
    }
    if changed {
        ui.data_mut(|d| d.insert_temp(id, selected.clone()));
    }
    let picks: Vec<_> = selected
        .iter()
        .enumerate()
        .filter_map(|(i, yes)| yes.then_some(i))
        .collect();
    ui.horizontal_wrapped(|ui| {
        let label = if items.len() > 1 {
            format!("Merge selected ({})", picks.len())
        } else {
            "Merge change".into()
        };
        if ui
            .add_enabled(!dirty && !picks.is_empty(), egui::Button::new(label))
            .clicked()
        {
            action = Some(json!({"operation":"merge","page":key,"proposal":change.id,
                "selected":picks,"saved_hash":saved_hash}));
        }
        if ui
            .button(if items.len() > 1 {
                "Dismiss all"
            } else {
                "Dismiss"
            })
            .on_hover_text("Keep your text and dismiss the pending suggestions on this page")
            .clicked()
        {
            action =
                Some(json!({"operation":"decide","page":key,"proposal":change.id,"accept":false}));
        }
    });
    if picks.len() < items.len() && !picks.is_empty() {
        ui.weak("Unchecked changes stay pending.");
    }
    action
}

pub(super) fn notebook(app: &mut Desktop, ui: &mut egui::Ui, id: &str, p: &Profile) {
    let book = &p.desk.book;
    let mut command = None;
    let mut open = None;
    let mut open_note = None;
    ui.heading(format!("{}’s notebook", p.draft.name));
    ui.weak("This Bobbin writes its own pages directly. Edits to notes you share are suggestions for you to merge.");
    let mut enabled = !book.disabled && p.draft.continuity;
    if ui
        .add_enabled(
            p.draft.continuity && !p.archived,
            egui::Checkbox::new(&mut enabled, "Use this notebook during work"),
        )
        .on_disabled_hover_text("Enable Remember recent work in Settings first")
        .changed()
    {
        command = Some(json!({"operation":"enable","enabled":enabled}));
    }
    ui.weak(format!(
        "{} of 32 pages · Up to 8,192 bytes each",
        book.pages.len()
    ));
    let mut pages = book.pages.iter().collect::<Vec<_>>();
    pages.sort_by_key(|(_, page)| (page.suggestion.is_none(), std::cmp::Reverse(page.updated)));
    for (key, page) in pages {
        ui.push_id(key,|ui| {
            let suggestion=page.suggestion.as_ref();
            let title=if suggestion.is_some(){format!("Review · {}",page.title)} else {page.title.clone()};
            egui::CollapsingHeader::new(title).id_salt(("page",suggestion.map(|s|&s.id))).default_open(suggestion.is_some()).show(ui,|ui|{
                if let Some(path) = &page.source {
                    ui.horizontal_wrapped(|ui| {
                        ui.weak("Your note · Shared snapshot");
                        if ui.link("Open in Notes").clicked() { open_note = Some(path.clone()); }
                    });
                }
                if let Some(change)=suggestion {
                    let dirty = page.source.as_deref().is_some_and(|path|app.notebook.editing_unsaved(path));
                    let own = page.source.is_none().then_some(page.text.as_str());
                    if let Some(edit) = review_suggestions(ui,key,page,change,own,dirty) {
                        command = Some(edit);
                    }
                    if app.view.state.thread_data(change.chat).is_some() && ui.link("Open task").clicked() {open=Some(change.chat);}
                    ui.collapsing("Full snapshot", |ui| {
                        ui.add(egui::Label::new(&page.text).wrap().selectable(true));
                    });
                } else {
                    ui.add(egui::Label::new(&page.text).wrap().selectable(true));
                }
                ui.horizontal_wrapped(|ui| {
                    if page.source.is_none() && ui.small_button("Copy to Notes").clicked() {
                        command=Some(json!({"operation":"copy","page":key}));
                    }
                    ui.menu_button("Remove…",|ui| {
                        ui.weak("Removes this page and any suggestion from the notebook. Original files stay in Notes.");
                        if ui.button("Remove page").clicked() {command=Some(json!({"operation":"remove","page":key}));}
                    });
                });
            });
        });
    }
    if let Some(edit) = command {
        send(app, json!({"action":"journal","id":id,"edit":edit}));
    }
    if let Some(chat) = open {
        desk::open_run(app, chat);
    }
    if let Some(path) = open_note {
        app.notebook.open_shared_note(ui.ctx(), path);
        app.navigate_to(Page::Notes);
    }
}
