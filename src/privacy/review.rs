use super::{Message, Settings};
use crate::state::State;
use anyhow::{Result, bail};
use eframe::egui;
use std::{collections::VecDeque, sync::Mutex, time::Duration};
use tokio::sync::oneshot;

pub fn for_chat(state: &State, chat: u64, model: &str) -> Settings {
    let project = state
        .thread_data(chat)
        .and_then(|(t, _)| t.project.as_deref());
    state
        .preferences
        .privacy
        .scoped(Some(chat), project, Some(crate::providers::route(model).0))
}

enum Choice {
    Redact,
    AllowOnce,
    Cancel,
}
struct Review {
    model: String,
    kinds: String,
    decision: oneshot::Sender<Choice>,
}
#[derive(Default)]
struct Queue {
    ui: Option<egui::Context>,
    reviews: VecDeque<Review>,
}
static QUEUE: Mutex<Queue> = Mutex::new(Queue {
    ui: None,
    reviews: VecDeque::new(),
});

/// A single decision covers matches in this assembled input only. No raw text
/// is retained by the UI queue. Noninteractive callers keep automatic redaction.
impl Settings {
    pub async fn reviewed_input(
        &self,
        messages: &[Message],
        model: &str,
    ) -> Result<std::borrow::Cow<'_, Self>> {
        self.review_with(messages, model, &QUEUE).await
    }

    async fn review_with(
        &self,
        messages: &[Message],
        model: &str,
        queue: &Mutex<Queue>,
    ) -> Result<std::borrow::Cow<'_, Self>> {
        let hits = self.warning_matches(messages)?;
        let protected = std::borrow::Cow::Borrowed(self);
        if hits.is_empty() {
            return Ok(protected);
        }
        // Don't offer an exception when another control would block the request.
        self.messages(messages)?;
        let wait = {
            let mut queue = queue.lock().unwrap_or_else(|e| e.into_inner());
            let Some(ctx) = queue.ui.clone() else {
                return Ok(protected);
            };
            let (decision, wait) = oneshot::channel();
            queue.reviews.push_back(Review {
                model: model.into(),
                kinds: hits
                    .iter()
                    .map(|&i| self.rules[i].kind.label())
                    .collect::<Vec<_>>()
                    .join(", "),
                decision,
            });
            drop(queue);
            ctx.request_repaint();
            wait
        };
        match tokio::time::timeout(Duration::from_secs(120), wait).await {
            Ok(Ok(Choice::AllowOnce)) => {
                let mut copy = self.clone();
                for i in hits {
                    copy.rules[i].enabled = false;
                }
                Ok(std::borrow::Cow::Owned(copy))
            }
            Ok(Ok(Choice::Redact)) => Ok(protected),
            _ => bail!("Privacy review cancelled or expired. Nothing was sent."),
        }
    }
}

pub fn review_ui(ctx: &egui::Context) {
    let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    if queue.ui.is_none() {
        queue.ui = Some(ctx.clone());
    }
    queue.reviews.retain(|r| !r.decision.is_closed());
    let Some(next) = queue.reviews.front() else {
        return;
    };
    let mut choice = None;
    egui::Window::new("Review model input").collapsible(false).resizable(false)
        .default_width(340.).show(ctx,|ui|{
            ui.label(format!("Sending to {}",next.model));
            ui.strong(format!("Matched · {}",next.kinds));
            ui.label("This includes history and tool results. Send once reveals all warning matches for this call. Other protections stay on.");
            ui.horizontal_wrapped(|ui|{
                if ui.button("Redact and send").clicked(){choice=Some(Choice::Redact);}
                if ui.button("Send once").clicked(){choice=Some(Choice::AllowOnce);}
                if ui.button("Cancel").clicked(){choice=Some(Choice::Cancel);}
            });
        });
    if let Some(choice) = choice {
        let _ = queue.reviews.pop_front().unwrap().decision.send(choice);
    }
    ctx.request_repaint_after(Duration::from_secs(1));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::privacy::custom::{Action, CustomRule};

    #[tokio::test]
    async fn privacy_warning_allows_only_this_input_and_preserves_other_controls() -> Result<()> {
        let mut p = Settings::default();
        p.rules.push(CustomRule {
            value: "Night Heron".into(),
            action: Action::Warn,
            ..Default::default()
        });
        let input = [Message::new("user", "Night Heron\nPassword: example")];
        let queue = Mutex::new(Queue::default());
        assert_eq!(
            p.review_with(&input, "demo", &queue)
                .await?
                .messages(&input)?[0]
                .content,
            "<Redacted private text>\nPassword: <Redacted secret>"
        );
        queue.lock().unwrap().ui = Some(egui::Context::default());
        for (choice, allow) in [
            (Choice::AllowOnce, true),
            (Choice::Redact, false),
            (Choice::Cancel, false),
        ] {
            let cancelled = matches!(choice, Choice::Cancel);
            let pending = p.review_with(&input, "demo", &queue);
            tokio::pin!(pending);
            let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
            assert!(pending.as_mut().poll(&mut cx).is_pending());
            let review = queue.lock().unwrap().reviews.pop_front().unwrap();
            assert!(review.decision.send(choice).is_ok());
            if cancelled {
                assert!(pending.await.is_err());
                continue;
            }
            let current = pending.await?;
            let sent = current.messages(&input)?;
            assert_eq!(sent[0].content.contains("Night Heron"), allow);
            assert!(!sent[0].content.contains("example"));
            assert!(
                p.messages(&input)?[0]
                    .content
                    .contains("<Redacted private text>")
            );
        }
        Ok(())
    }
}
