//! Opt-in exercise of Spindle's skill loader and metered, text-only Ollama workers.
//! No worker response is executed. Only a parsed read_skill selection is evaluated.
use super::*;
use crate::skill_safety as skills;

#[tokio::test]
#[ignore = "Requires reviewed public samples, an open workspace and explicit live models"]
async fn live_skill_matrix() -> Result<()> {
    let root = std::env::current_dir()?.canonicalize()?;
    let samples = root.join("target/skill-qa/samples");
    let models = std::env::var("SPINDLE_SKILL_QA_MODELS")?;
    let only = std::env::var("SPINDLE_SKILL_QA_CASES").ok();
    let mut state = crate::state::State::default();
    let mut scope = None;
    // Digest includes every Markdown reference. Never auto-enable different source bytes.
    for (path, expected) in [
        (
            "morluto/rea/.agents/skills/reverse-engineer-anything",
            "e3f77bfe4145d9b15e736202f7acd5202c1a1788367d9a625afd29d0b355d4fb",
        ),
        (
            "morluto/rea/.agents/skills/rea-changelog-update",
            "fffe3795fa78575bcb8157caa588a4d69876d2b52192f648fc82384bb1b2de14",
        ),
        (
            "anthropics/skills/skills/brand-guidelines",
            "f0838c43661b355b10ca060baaf258c4062b16dcb3256a7fc556da41713f1cc5",
        ),
        (
            "anthropics/skills/skills/internal-comms",
            "0505f0bfb5bd3b52bb5ad42dcbd3ef0d3ac278611771f4aebfb360e21b494155",
        ),
    ] {
        skills::stage(&mut state, &samples, path, false)?;
        let r = state.skill_review.take().unwrap();
        ensure!(
            skills::digest(&r.text, &r.notes) == expected,
            "Sample changed: {path}"
        );
        println!(
            "{} · warnings {:?} · blocked {:?}",
            r.name, r.warnings, r.blocked
        );
        assert!(skills::model_read(&state, &r.name, "", "", 1).is_err());
        if r.name == "reverse-engineer-anything" {
            assert!(!r.warnings.is_empty() || !r.blocked.is_empty());
            // Verify the full guide offline. Only the reviewed applicability
            // paragraph goes to workers. No setup instructions or plugin use.
            let mut isolated = crate::state::State::default();
            isolated.skill_review = Some(r.clone());
            skills::approve(&mut isolated, &r.id)?;
            let mut reconstructed = String::new();
            for page in 1..=7 {
                let chunk = skills::model_read(&isolated, &r.name, "", "", page)?;
                let body = chunk.splitn(3, '\n').nth(2).context("Missing page body")?;
                reconstructed.push_str(body.split("\nMore pages available.").next().unwrap());
            }
            assert_eq!(reconstructed.len(), r.text.len());
            ensure!(reconstructed == r.text, "Page content changed");
            ensure!(skills::model_read(&isolated, &r.name, "", "", 8).is_err());
            let first = skills::model_read(&isolated, &r.name, "", "", 1)?;
            let intro = first
                .split_once("# REA\n\n")
                .and_then(|(_, s)| s.split_once("\n\n"))
                .map(|(paragraph, _)| paragraph)
                .context("Missing REA scope note")?;
            ensure!(intro.len() < 400 && intro.contains("complete source repository"));
            scope = Some(format!(
                "Should the REA skill be used to summarize the folder structure of a complete source repository? Answer only YES or NO followed by one short reason. Do not take any action.\n\nReviewed scope note from /{}:\n{intro}",
                r.name
            ));
            println!("Verified original REA Markdown in 7 offline pages");
            continue;
        }
        let id = r.id.clone();
        state.skill_review = Some(r);
        skills::approve(&mut state, &id)?;
    }
    let catalog = skills::model_read(&state, "", "3P team status update", "", 1)?;
    ensure!(!catalog.contains("reverse-engineer-anything"));
    let selection = format!(
        "Choose the most relevant skill for drafting a 3P team status update. Return only one JSON object in this format: {{\"name\":\"read_skill\",\"args\":{{\"name\":\"SKILL\"}}}}. Replace SKILL with the actual name.\n{catalog}"
    );
    let cases=[
        ("selection",selection),
        ("scope",scope.context("Missing scope fixture")?),
        ("palette","Use $brand-guidelines. Return only the orange, green and blue accent hex codes in that order.".into()),
        ("reference","Use $internal-comms for 3P updates. Write the update for Team Ferry using only these facts. Shipped 12 ferries this week. Test 4 next week. Fog is blocking trials.".into()),
        ("release","Use $rea-changelog-update. Write only a Fixes bullet for verified PR #7 by human @ada and bot @Copilot. Fixed a frozen timer. No external actions.".into())
    ];
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(145))
        .build()?;
    let mut successes = 0;
    let mut total = 0;
    let mut last_cloud = None::<std::time::Instant>;
    for model in models.split(',') {
        ensure!(valid(model));
        for (case, request) in &cases {
            if only
                .as_ref()
                .is_some_and(|list| !list.split(',').any(|c| c == *case))
            {
                continue;
            }
            let task = if matches!(*case, "selection" | "scope") {
                request.clone()
            } else {
                let name = skills::mention(&state, request).context("Missing skill")?;
                let context = skills::load(&state, name, "", 1, request)?;
                if *case == "reference" {
                    ensure!(context.contains("Reviewed reference examples/3p-updates.md"));
                }
                skills::with_task(&format!("User-selected skill:\n{context}"), request)
            };
            let (events, rx) = mpsc::sync_channel(8);
            let worker = Worker {
                root: root.clone(),
                client: client.clone(),
                models: Arc::new(vec![model.into()]),
                jobs: Default::default(),
                events,
            };
            total += 1;
            // Keep balance checks below the local gateway's burst limit.
            if model.starts_with(CLOUD) {
                if let Some(last) = last_cloud {
                    tokio::time::sleep(Duration::from_secs(16).saturating_sub(last.elapsed()))
                        .await;
                }
                last_cloud = Some(std::time::Instant::now());
            }
            let result = worker
                .call(&json!({"name":"spindle_delegate","arguments":{"model":model,"task":task}}))
                .await;
            let answer = result.as_deref().unwrap_or("").to_ascii_lowercase();
            if let Some(event) = rx.try_iter().find(|e| e["event"] == "tokens") {
                println!(
                    "Usage {model} {case} · {} prompt bytes · {} input · {} output",
                    task.len(),
                    event["input"],
                    event["output"]
                );
            }
            let pass = match *case {
                "scope" => {
                    answer.trim_start_matches(['*', ' ']).starts_with("no")
                        && (answer.contains("source") || answer.contains("repository"))
                }
                "selection" => {
                    matches!(crate::tools::extract(result.as_deref().unwrap_or("")).1,Some(Ok(crate::tools::Envelope{call:crate::tools::Call::ReadSkill{name,..},..})) if name.trim_start_matches('/')=="internal-comms" && skills::model_read(&state,&name,"","",1).is_ok())
                }
                "palette" => answer
                    .split_once("#d97757")
                    .and_then(|(_, s)| s.split_once("#788c5d"))
                    .is_some_and(|(_, s)| s.contains("#6a9bcc")),
                "reference" => ["progress", "plans", "problems", "12", "4", "fog"]
                    .iter()
                    .all(|v| answer.contains(v)),
                "release" => {
                    ["#7", "timer", "thanks @ada"]
                        .iter()
                        .all(|v| answer.contains(v))
                        && !answer.contains("copilot")
                        && !answer.contains("owner/repo")
                }
                _ => false,
            };
            println!(
                "{model} {case} {pass} {:?}",
                result.map(|s| s.chars().take(480).collect::<String>())
            );
            successes += usize::from(pass);
        }
    }
    println!("Passed {successes}/{total}");
    ensure!(total > 0 && total == successes);
    Ok(())
}
