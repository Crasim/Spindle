use super::*;

pub(in crate::desktop) struct Quote {
    pub(in crate::desktop) run: String,
    title: String,
    excerpt: String,
}

impl Quote {
    pub(in crate::desktop) fn with_reply(self, text: &str) -> String {
        let mut prompt = format!("> {}\n", self.title);
        for line in self.excerpt.lines() {
            prompt.push_str("> ");
            prompt.push_str(line);
            prompt.push('\n');
        }
        prompt.push('\n');
        prompt.push_str(text);
        prompt
    }
}

// Quote only the public answer. A tool request, raw tool input, work log or
// streaming fragment is never part of the reply sent to the parent.
pub(super) fn answer(run: &HelperRun) -> Option<String> {
    if run.status == HelperStatus::Running {
        return None;
    }
    let (text, call) = crate::tools::extract(&run.result);
    if matches!(call, Some(Err(_))) || text.trim().is_empty() {
        return None;
    }
    Some(text)
}

impl Desktop {
    pub(in crate::desktop) fn reply_to_helper(
        &mut self,
        ctx: &egui::Context,
        owner: u64,
        id: &str,
    ) {
        let state = &self.view.state;
        if state.chat_id != owner {
            return;
        }
        let runs = &state.thread.helper_runs;
        let Some(run) = runs.iter().find(|r| r.id == id) else {
            return;
        };
        let Some(text) = answer(run) else { return };
        let turn = 1 + runs
            .iter()
            .filter(|r| r.conversation_id() == run.conversation_id() && r.order() < run.order())
            .count();
        let name = &HelperRun::names(runs)[run.conversation_id()];
        let mut excerpt: String = text.trim().chars().take(700).collect();
        if excerpt.len() < text.trim().len() {
            excerpt.push('…');
        }
        self.helper_quotes.insert(
            owner,
            Quote {
                run: run.id.clone(),
                title: format!("Sub-agent {name} · Turn {turn} · Task #{}", run.task)
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" "),
                excerpt,
            },
        );
        self.navigate_to(Page::Chat);
        if narrow(ctx) {
            self.close_reader();
        }
        self.focus = true;
    }

    pub(in crate::desktop) fn helper_quote_chip(&mut self, ui: &mut egui::Ui) {
        let chat = self.view.state.chat_id;
        let Some(quote) = self.helper_quotes.get(&chat) else {
            return;
        };
        let mut remove = false;
        let popup = ui.make_persistent_id(("quote-preview", chat, &quote.run));
        ui.horizontal(|ui| {
            remove = crate::widgets::close_button(ui, "Remove quote").clicked();
            let label = format!(
                "{}  ·  {}",
                quote.title,
                quote.excerpt.lines().next().unwrap_or_default()
            );
            let preview = ui
                .add(
                    egui::Label::new(Text::new(label).color(accent()))
                        .truncate()
                        .sense(egui::Sense::click()),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("View the quoted text");
            if preview.clicked() {
                ui.memory_mut(|m| m.toggle_popup(popup));
            }
            egui::popup::popup_above_or_below_widget(
                ui,
                popup,
                &preview,
                egui::AboveOrBelow::Above,
                egui::PopupCloseBehavior::CloseOnClickOutside,
                |ui| {
                    ui.set_width((ui.ctx().screen_rect().width() - 56.).clamp(100., 340.));
                    ui.strong(&quote.title);
                    egui::ScrollArea::vertical()
                        .max_height(196.)
                        .show(ui, |ui| {
                            ui.label(&quote.excerpt);
                        });
                },
            );
        });
        if remove {
            self.helper_quotes.remove(&chat);
            self.focus = true;
        }
    }
}
