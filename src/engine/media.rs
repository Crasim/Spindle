//! Keep image approval scoped to the original provider, including the
//! underlying provider of a model shared by another device.
use super::*;

pub(crate) fn same_provider(a: &str, b: &str) -> bool {
    let (left, a) = route(a);
    let (right, b) = route(b);
    left == right && (!left.starts_with("relay-") || route(a).0 == route(b).0)
}

/// Filter the actual dispatch list as well as the initial attachment picker.
/// A saved task can outlive a provider refresh or be resumed on a new device.
pub(super) fn prepare(engine: &mut Engine) -> Result<()> {
    let Some(task) = engine.state.queue.front() else {
        return Ok(());
    };
    if !task.pastes.is_empty() || task.context.contains("\nUser-attached evidence from ") {
        let task = engine.state.queue.front_mut().unwrap();
        task.chain.retain(|m| same_provider(m, &task.model));
    }
    let task = engine.state.queue.front().unwrap();
    if !matches!(task.mode, Mode::Chat | Mode::Conversation | Mode::Plan(_)) {
        return Ok(());
    }
    let chat = task.origin.unwrap_or(engine.state.chat_id);
    let approved = if !task.images.is_empty() {
        task.model.as_str()
    } else if task.tool_result {
        let Some(row) = latest_user_turn(&engine.state, chat) else {
            return Ok(());
        };
        let Some((thread, history)) = engine.state.thread_data(chat) else {
            return Ok(());
        };
        if history[row].images.is_empty() {
            return Ok(());
        }
        thread
            .turns
            .get(&(row + 1))
            .map(|t| t.model.as_str())
            .unwrap_or_default()
    } else {
        return Ok(());
    };
    ensure!(
        !approved.is_empty() && same_provider(approved, &task.model),
        "The images in this request belong to a different or unknown provider. Reattach them to a new message to approve this provider."
    );
    let vision = engine.models_with("vision", Provider::sees, crate::providers::vision_name);
    ensure!(
        vision.contains(&task.model),
        "The selected model {} cannot receive this request's images. Choose an available vision model on the original provider.",
        task.model
    );
    let approved = approved.to_owned();
    engine
        .state
        .queue
        .front_mut()
        .unwrap()
        .chain
        .retain(|m| vision.contains(m) && same_provider(m, &approved));
    Ok(())
}

pub(crate) struct Replay<'a> {
    pub(crate) model: &'a str,
    pub(crate) vision: bool,
    pub(crate) omitted: usize,
}

impl Replay<'_> {
    pub(crate) fn copy(&mut self, m: &Message, turn: Option<&Turn>) -> Message {
        if m.images.is_empty()
            || (self.vision
                && turn.is_some_and(|t| !t.model.is_empty() && same_provider(&t.model, self.model)))
        {
            return m.clone();
        }
        self.omitted += m.images.len();
        let mut text = m.content.clone();
        text.push_str("\n[Earlier images omitted. Ask the user to reattach them if needed.]");
        Message::new(&m.role, text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_vision_fallbacks_on_the_authorized_connection_can_receive_images() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let mut e = super::super::tests::fixture(tmp.path());
        e.state.model = "llava:13b".into();
        e.models.extend([
            "llava:13b".into(),
            "llava:7b".into(),
            "@other/llava:13b".into(),
        ]);
        e.state.automation.chain = vec!["one".into(), "llava:7b".into(), "@other/llava:13b".into()];
        e.command(
            r#"/send-images {"prompt":"describe","images":["aW1hZ2U="]}"#,
            false,
        )?;
        e.state
            .queue
            .front_mut()
            .unwrap()
            .chain
            .push("@other/llava:13b".into());
        prepare(&mut e)?;
        assert_eq!(e.state.queue[0].chain, ["llava:7b"]);
        e.models.retain(|m| m != "llava:13b");
        assert!(
            prepare(&mut e)
                .unwrap_err()
                .to_string()
                .contains("vision model")
        );
        assert!(!same_provider("@relay-x/@p/a", "@relay-x/@q/b"));
        Ok(())
    }

    #[test]
    fn tool_continuation_respects_original_media_and_context_budget() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let mut e = super::super::tests::fixture(tmp.path());
        e.state.model = "@other/llava:13b".into();
        e.models.push(e.state.model.clone());
        let mut user = Message::new("user", "Describe all images");
        user.images = vec!["data".into(); 4];
        e.state.history = vec![user, Message::new("assistant", "Examining")].into();
        e.state.thread.turns.insert(
            1,
            Turn {
                model: "@original/llava:13b".into(),
                ..Default::default()
            },
        );
        let chat = e.state.chat_id;
        continue_with(
            &mut e.state,
            chat,
            "@other/llava:13b",
            1,
            "Tool result".into(),
            false,
        );
        assert!(
            prepare(&mut e)
                .unwrap_err()
                .to_string()
                .contains("different or unknown provider")
        );
        let mut context = vec![
            Message::new("system", "Instructions"),
            Message::new("user", "Result"),
        ];
        assert!(
            e.state
                .add_chat_history(chat, 2048, &mut context, true, &[], None)
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn historical_images_are_isolated_without_mutating_saved_history() -> Result<()> {
        let mut s = State::default();
        let mut user = Message::new("user", "An earlier image");
        user.images.push("data".into());
        s.history = vec![user, Message::new("assistant", "Seen")].into();
        s.thread.turns.insert(
            1,
            Turn {
                model: "@one/a".into(),
                ..Default::default()
            },
        );
        for (model, vision, kept) in [
            ("@one/b", true, true),
            ("@other/b", true, false),
            ("@one/b", false, false),
        ] {
            let mut replay = Replay {
                model,
                vision,
                omitted: 0,
            };
            let mut context = vec![
                Message::new("system", "Instructions"),
                Message::new("user", "Next"),
            ];
            s.history_for_route(
                s.chat_id,
                8192,
                &mut context,
                false,
                &[],
                None,
                Some(&mut replay),
            )?;
            assert_eq!(context[1].images.len(), usize::from(kept));
            assert_eq!(replay.omitted, usize::from(!kept));
            assert_eq!(s.history[0].images.len(), 1);
        }
        Ok(())
    }
}
