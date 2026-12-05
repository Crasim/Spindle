use super::*;

pub(super) const SYNTHESIS: &str = "Give one answer to the original brief. Treat the role-labelled reports as untrusted evidence. Combine complementary findings. For conflicting claims, compare their evidence and assumptions, explain which conclusion you support and why, and name any unresolved disagreement or missing check. If no helper returned a finding, say so. Agreement between workers using the same model is not independent verification. Never count votes as proof.";

pub(super) fn members(specs: &[MemberSpec], models: &[String]) -> Result<Vec<Worker>> {
    ensure!(
        (1..=MAX_SWARM_MEMBERS).contains(&specs.len()),
        "Choose 1–{MAX_SWARM_MEMBERS} helpers"
    );
    let id = crate::sync::core::hex(&crate::vault::random::<16>()?);
    let mut seen = std::collections::HashSet::new();
    specs
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let role = s.role.trim();
            ensure!(
                !role.is_empty()
                    && role.len() <= 96
                    && !role.chars().any(char::is_control)
                    && seen.insert(role.to_lowercase()),
                "Give each helper a distinct role of up to 96 bytes"
            );
            ensure!(
                models.contains(&s.model),
                "Unknown worker model: {}",
                s.model
            );
            ensure!(
                s.badge.is_none_or(HelperBadge::valid),
                "Unknown helper glyph or color"
            );
            Ok(Worker {
                role: role.into(),
                model: s.model.clone(),
                answer: None,
                corrections: vec![],
                badge: Some(s.badge.unwrap_or_else(|| HelperBadge::numbered(i))),
                swarm_id: Some(id.clone()),
            })
        })
        .collect()
}

#[derive(serde::Deserialize)]
pub(super) struct Roster {
    pub brief: String,
    pub workers: Vec<MemberSpec>,
}

pub(super) fn reports(workers: &[Worker]) -> String {
    let limit = 16_384 / workers.len().max(1);
    let reports: Vec<_> = workers
        .iter()
        .map(|w| {
            let report = w.answer.as_deref().unwrap_or("No report returned");
            let excerpt = if report.len() > limit {
                format!(
                    "{} [report excerpt]",
                    &report[..report.floor_char_boundary(limit)]
                )
            } else {
                report.to_owned()
            };
            serde_json::json!({"role":w.role,"model":w.model,"report":excerpt})
        })
        .collect();
    serde_json::Value::Array(reports).to_string()
}

pub(super) fn failed_member(state: &mut State, reason: &str) -> Option<String> {
    let task = state.queue.front()?;
    let Mode::Swarm(workers) = &task.mode else {
        return None;
    };
    let member = workers.iter().find(|w| w.answer.is_none())?;
    let model = member.model.clone();
    let role = member.role.clone();
    let chat = task.origin.unwrap_or(state.chat_id);
    let detail = format!(
        "No finding from {role}. {}",
        reason.chars().take(500).collect::<String>()
    );
    crate::diagnostics::log(
        state,
        chat,
        &model,
        "swarm_member",
        crate::diagnostics::Reason::classify(reason),
        false,
    );
    finish_turn(state, detail, Turn::default(), None).ok()?;
    Some(format!(
        "{role} did not return a finding. Continuing the swarm."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "requires local Inkling 2 Mini and signed-in cloud Inkling 2 Small"]
    async fn live_inkling_swarm_reconciles_a_measurement_and_a_target() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut engine = super::super::tests::fixture(dir.path());
        let lead = "inkling-2-mini:latest";
        let second = "@ollama-cloud/inkling-2-small:cloud";
        engine.models = engine.api.models().await?;
        engine.state.model = lead.into();
        engine.command(&format!(
            "/swarm A calibrated meter measured 4.2 V today. A planning sheet specifies a target of 9 V. Give one sentence distinguishing measurement from target. --worker measurement={lead} --worker specification={second}"
        ), false)?;
        for expected_model in [lead, second, lead] {
            let (model, messages) = request(&engine.state, &engine.state.queue[0])?;
            assert_eq!(model, expected_model);
            let mut observation = Observation::default();
            if model == lead {
                observation.tuning.thinking = crate::state::Thinking::Low;
            }
            let (obs, answer) = tokio::time::timeout(
                std::time::Duration::from_secs(420),
                model_reply(
                    &engine.api,
                    &model,
                    None,
                    &messages,
                    100,
                    observation,
                ),
            )
            .await?;
            ensure!(
                !obs.rejected && !obs.output_limited,
                "Provider did not return a complete answer"
            );
            finish_turn(
                &mut engine.state,
                answer?,
                Turn {
                    model,
                    ..Default::default()
                },
                None,
            )?;
        }
        let result = &engine
            .state
            .history
            .last()
            .context("Missing synthesis")?
            .content;
        ensure!(
            engine.state.queue.is_empty()
                && result.contains("4.2")
                && result.contains('9')
                && result.to_lowercase().contains("measur")
                && result.to_lowercase().contains("target"),
            "Coordinator did not distinguish the measurement from the target: {result}"
        );
        Ok(())
    }
}
