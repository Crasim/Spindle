use super::*;

pub(super) fn notebook(app: &mut Desktop, ui: &mut egui::Ui, id: &str, p: &Profile) {
    let book = &p.desk.book;
    let mut command = None;
    let mut open = None;
    ui.heading(format!("{}’s notebook", p.draft.name));
    ui.weak("Ask for a note in the main conversation. To share an existing note, open it in Notes and choose Share with a Bobbin. Changes wait for your review.");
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
                if page.source.is_some(){ui.weak("Shared snapshot · Accepting edits updates the original Spindle note.");}
                if suggestion.is_some() {ui.strong("Current");}
                ui.add(egui::Label::new(&page.text).wrap().selectable(true));
                if let Some(change)=suggestion {
                    ui.separator();
                    ui.colored_label(accent(),"Proposed");
                    ui.add(egui::Label::new(&change.text).wrap().selectable(true));
                    ui.horizontal_wrapped(|ui| {
                        for (accept,label) in [(true,"Accept change"),(false,"Reject")] {
                            if ui.button(label).clicked() {
                                command=Some(json!({"operation":"decide","page":key,"proposal":change.id,"accept":accept}));
                            }
                        }
                        if app.view.state.thread_data(change.chat).is_some() && ui.link("Open task").clicked() {open=Some(change.chat);}
                    });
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
}
