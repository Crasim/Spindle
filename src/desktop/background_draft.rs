use super::*;
use crate::engine::background_draft::Form;

#[derive(Default)]
pub(super) struct Panel {
    pub open: bool,
    form: Form,
}

impl Desktop {
    pub(super) fn background_draft_panel(&mut self, ctx: &egui::Context) {
        if !self.draft_ui.open {
            return;
        }
        let s = &self.view.state;
        let form = &mut self.draft_ui.form;
        if form.chat != s.chat_id || form.model != s.model {
            *form = Form {
                chat: s.chat_id,
                model: s.model.clone(),
                ..Default::default()
            };
        }
        let mut submit = false;
        let screen = ctx.screen_rect();
        egui::Window::new("Background draft")
            .open(&mut self.draft_ui.open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER,egui::Vec2::ZERO)
            .show(ctx,|ui|{
                ui.set_width((screen.width()-48.).clamp(180.,440.));
                // Leave the authorization outside the scrolling fields.
                egui::ScrollArea::vertical().max_height((screen.height()-152.).max(80.)).show(ui,|ui|{
                    ui.label(format!("{}  ·  This device  ·  One task",form.model));
                    ui.label("What should the draft say?");
                    ui.add(egui::TextEdit::multiline(&mut form.prompt).hint_text("Compare these products and recommend one").desired_rows(3).desired_width(f32::INFINITY));
                    ui.label("Browser Link pages");
                    ui.add(egui::TextEdit::multiline(&mut form.pages).hint_text("One allowed address per line, up to six").desired_rows(3).desired_width(f32::INFINITY));
                    ui.label("Window");
                    ui.add(egui::TextEdit::singleline(&mut form.window).hint_text("Exact title").desired_width(f32::INFINITY));
                    ui.label("Empty field");
                    ui.add(egui::TextEdit::singleline(&mut form.field).hint_text("Exact accessible label").desired_width(f32::INFINITY));
                    ui.weak("Keep this chat selected in Spindle. Apps may save drafts automatically.");
                });
                ui.separator();
                ui.label("Share page text and window labels. Allow one line in the empty field within 10 minutes. No clicks or keyboard control.");
                let ready=[&form.prompt,&form.pages,&form.window,&form.field].iter().all(|v|!v.trim().is_empty())
                    && s.chat_host(s.chat_id).is_none() && !self.view.busy;
                submit=ui.add_enabled(ready,egui::Button::new("Allow and start draft")).clicked();
            });
        if submit {
            let line = format!("/background-draft {}", serde_json::json!(form));
            self.draft_ui.open = false;
            self.send(line);
        }
    }
}
