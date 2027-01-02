use super::{Settings, egui};
use crate::privacy::custom::{self, Action, CustomRule, Match, Scope};
use std::path::Path;

#[derive(Default)]
pub(super) struct Editor {
    draft: Option<Draft>,
    error: String,
}

struct Draft {
    index: Option<usize>,
    original: CustomRule,
    rule: CustomRule,
    restore: bool,
    sample: String,
    preview: Option<String>,
}

impl Draft {
    fn new(index: Option<usize>, rule: CustomRule) -> Self {
        Self{index,original:rule.clone(),restore:rule.restore_id.is_some(),rule,
            sample:"Night Heron ships Friday. I practice Buddhism. The old church has a stained-glass window.".into(),
            preview:None}
    }
    fn candidate(&self, p: &Settings) -> anyhow::Result<Settings> {
        let mut next = p.clone();
        let mut r = self.rule.clone();
        if !matches!(r.kind, Match::Phrase | Match::Pattern) {
            r.value.clear();
        }
        if r.action != Action::Substitute {
            r.alias.clear();
        }
        r.value = r.value.trim().to_owned();
        r.alias = r.alias.trim().to_owned();
        if !self.restore || r.kind != Match::Phrase || r.action != Action::Substitute {
            r.restore_id = None;
        } else if r.restore_id.is_none() || r != self.original {
            let bytes = ring::rand::generate::<[u8; 8]>(&ring::rand::SystemRandom::new())
                .map_err(|_| anyhow::anyhow!("Could not create a local mapping."))?
                .expose();
            r.restore_id = Some(u64::from_le_bytes(bytes));
        }
        r.enabled = true;
        if let Some(i) = self.index {
            anyhow::ensure!(
                next.rules.get(i) == Some(&self.original),
                "Rules changed. Reopen this rule to edit it."
            );
            next.rules[i] = r;
        } else {
            next.rules.push(r);
        }
        custom::validate(&next.rules)?;
        Ok(next)
    }

    fn edit(&mut self, ui: &mut egui::Ui, chat: u64, project: Option<&Path>, provider: &str) {
        let before = self.rule.clone();
        let r = &mut self.rule;
        ui.strong(if self.index.is_some() {
            "Edit rule"
        } else {
            "New rule"
        });
        ui.label("Match");
        egui::ComboBox::from_id_salt("match")
            .selected_text(r.kind.label())
            .show_ui(ui, |ui| {
                for k in [
                    Match::Phrase,
                    Match::Pattern,
                    Match::PersonalFaith,
                    Match::ReligiousTopic,
                    Match::PoliticalAffiliation,
                    Match::HealthDisclosure,
                ] {
                    ui.selectable_value(&mut r.kind, k, k.label());
                }
            });
        match r.kind {
            Match::Phrase | Match::Pattern => {
                let phrase = r.kind == Match::Phrase;
                ui.add(
                    egui::TextEdit::singleline(&mut r.value)
                        .char_limit(512)
                        .hint_text(if phrase {
                            "Night Heron"
                        } else {
                            r"\bOPS-[0-9]{5}\b"
                        }),
                );
                ui.weak(if phrase {
                    "Finds the text anywhere, ignoring case."
                } else {
                    "Rust regex, case insensitive by default. Matches the entire pattern."
                });
            }
            Match::ReligiousTopic => {
                ui.weak("Matches common English religious terms, including general discussion and places of worship.");
            }
            _ => {
                ui.weak("English cues only. Hides a matching statement through the end of the sentence. Some wording can slip through.");
            }
        }
        ui.label("When matched");
        ui.horizontal_wrapped(|ui| {
            for a in [
                Action::Redact,
                Action::Mask,
                Action::Substitute,
                Action::Warn,
                Action::Block,
            ] {
                ui.selectable_value(&mut r.action, a, a.label());
            }
        });
        match r.action {
            Action::Substitute => {
                ui.add(
                    egui::TextEdit::singleline(&mut r.alias)
                        .hint_text("Project Alpha")
                        .char_limit(128),
                );
                if r.kind == Match::Phrase {
                    ui.checkbox(&mut self.restore, "Show the original in local replies");
                    ui.weak("Matching replies display as plain text. The saved response keeps the alias. Choose a unique alias.");
                } else {
                    ui.weak(
                        "Every match uses this same alias. Only literal phrases can be restored.",
                    );
                }
            }
            Action::Mask => {
                ui.weak("Keeps initials of longer words and shows word lengths.");
            }
            Action::Warn => {
                ui.weak("Review the assembled model input before sending. Replies and noninteractive requests redact automatically.");
            }
            Action::Block => {
                ui.weak("Stops the matching request or reply. No exception prompt.");
            }
            _ => {}
        }
        ui.label("Apply to");
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut r.scope, Scope::All, "Everywhere");
            if let Some(path) = project {
                ui.selectable_value(
                    &mut r.scope,
                    Scope::Project(path.to_owned()),
                    "Current project",
                );
            }
            ui.selectable_value(&mut r.scope, Scope::Chat(chat), "This conversation");
            ui.selectable_value(
                &mut r.scope,
                Scope::Provider(provider.into()),
                "Current provider",
            );
        });
        ui.weak(scope_label(&r.scope));
        if *r != before {
            self.preview = None;
        }
        ui.label("Try sample text locally");
        if ui
            .add(
                egui::TextEdit::multiline(&mut self.sample)
                    .desired_rows(2)
                    .char_limit(2048),
            )
            .changed()
        {
            self.preview = None;
        }
    }
}

fn scope_label(scope: &Scope) -> String {
    match scope {
        Scope::All => "All model requests on this device".into(),
        Scope::Chat(n) => format!("Conversation #{n}"),
        Scope::Provider(id) => format!("Provider · {id}"),
        Scope::Project(path) => format!("Project · {}", path.display()),
    }
}

impl Editor {
    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        p: &mut Settings,
        chat: u64,
        project: Option<&Path>,
        provider: &str,
    ) {
        if p.replies
            && p.stream
            && p.scoped(Some(chat), project, Some(provider))
                .holds_preview()
        {
            ui.weak("Active rules require the complete reply before display.");
        }
        egui::CollapsingHeader::new(format!("Custom privacy rules · {}",p.rules.len()))
            .id_salt("custom-privacy-rules").show(ui,|ui|{
            ui.weak("Saved in local settings. Use examples here, never passwords. Rules follow the sending and reply switches above. Requests with unknown scope use all potentially applicable rules.");
            if self.draft.is_none(){
                let mut remove=None;
                for (i,r) in p.rules.iter_mut().enumerate(){
                    ui.push_id(i,|ui|{
                        ui.horizontal_wrapped(|ui|{
                            ui.checkbox(&mut r.enabled,format!("{} · {}",r.kind.label(),r.action.label()));
                            if ui.small_button("Edit").clicked(){self.draft=Some(Draft::new(Some(i),r.clone()));}
                            if ui.small_button("Remove").clicked(){remove=Some(i);}
                        });
                        if matches!(r.kind,Match::Phrase|Match::Pattern) {ui.label(&r.value);}
                        if r.action==Action::Substitute {ui.label(format!("→ {}",r.alias));}
                        ui.weak(scope_label(&r.scope));
                        ui.separator();
                    });
                }
                if let Some(i)=remove {p.rules.remove(i);}
                if ui.add_enabled(p.rules.len()<custom::LIMIT, egui::Button::new("+ Add rule")).clicked(){
                    self.draft=Some(Draft::new(None,CustomRule::default()));
                }
            }
            let Some(draft)=&mut self.draft else{return};
            draft.edit(ui,chat,project,provider);
            let mut close=false;
            ui.horizontal_wrapped(|ui|{
                let preview=ui.button("Preview").clicked();
                let save=ui.button("Save and enable").clicked();
                if preview||save {
                    self.error.clear();
                    match draft.candidate(p) {
                        Ok(next) if save=>{ *p=next;close=true; }
                        Ok(mut next)=>{
                            let i=draft.index.unwrap_or(next.rules.len()-1);
                            // Test the draft even if its target is a different project.
                            next.rules[i].scope=Scope::All;
                            let mut active=next.scoped(Some(chat),project,Some(provider));
                            active.local=false;
                            draft.preview=Some(active.clean(&draft.sample).into_owned());
                        }
                        Err(e)=>{self.error=e.to_string();draft.preview=None;}
                    }
                }
                close|=ui.button("Cancel").clicked();
            });
            if let Some(result)=&draft.preview {
                ui.weak("Preview includes current text rules with automatic redaction for warnings. The optional name and address model is skipped.");
                ui.monospace(result);
            }
            if !self.error.is_empty(){ui.colored_label(ui.visuals().error_fg_color,&self.error);}
            if close {self.draft=None;self.error.clear();}
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn privacy_editor_drafts_preview_save_and_replace_only_the_selected_mapping()
    -> anyhow::Result<()> {
        let mut draft = Draft::new(None, CustomRule::default());
        let original = Settings::default();
        assert!(draft.candidate(&original).is_err());
        draft.rule.value = "Night Heron".into();
        draft.rule.action = Action::Substitute;
        draft.rule.alias = "Project Alpha".into();
        draft.restore = true;
        let p = draft.candidate(&original)?;
        let id = p.rules[0].restore_id.unwrap();
        assert_eq!(p.clean("Night Heron"), "Project Alpha");
        assert!(original.rules.is_empty());
        assert!(!serde_json::to_string(&p)?.contains("stained-glass"));
        let mut edit = Draft::new(Some(0), p.rules[0].clone());
        assert_eq!(edit.candidate(&p)?.rules[0].restore_id, Some(id));
        edit.rule.alias = "Project Beta".into();
        let changed = edit.candidate(&p)?;
        assert_eq!(changed.rules.len(), 1);
        assert_ne!(changed.rules[0].restore_id, Some(id));
        assert!(changed.local_display(&[id], "Project Beta").is_none());
        assert!(edit.candidate(&changed).is_err());
        Ok(())
    }
}
