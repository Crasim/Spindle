use super::*;
use crate::bobbins::{Draft, Picture, Status, continuity};
use serde_json::{Value, json};

mod lan;
mod workspace;

#[tokio::test]
async fn delegated_image_uses_backup_and_returns_one_receipt_to_home() -> Result<()> {
    use crate::sync::{
        adapter::SyncState,
        remote::{
            self,
            delegation::{self, Ability, Endpoint},
        },
        space::{Space, tests::joined},
        transport::{Hub, Transport, sync as exchange},
    };
    use axum::{Json, Router, routing::post};
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let hits = Arc::new(AtomicUsize::new(0));
    let seen = hits.clone();
    let mut png = std::io::Cursor::new(Vec::new());
    // A flat test image is rejected by the same media check as a blank render.
    image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(16, 24, |x,y| image::Rgb([x as u8, y as u8, 0])))
        .write_to(&mut png, image::ImageFormat::Png)?;
    let encoded = STANDARD.encode(png.into_inner());
    let router = Router::new().route(
        "/sdapi/v1/txt2img",
        post(move |Json(body): Json<Value>| async move {
            assert_eq!(body["prompt"], "landscape");
            seen.fetch_add(1, Ordering::SeqCst);
            Json(json!({"images":[encoded]}))
        }),
    );
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
    let address = listener.local_addr()?;
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let (left, right) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let mut e = tests::fixture(left.path());
    let mut executor = tests::fixture(right.path());
    let mut a = Space::create("Home", None)?;
    let mut b = joined(&mut a, "Studio");
    let hub = Transport::Memory(Hub::default());
    e.state.space = Some(SyncState::new(a.id.clone()));
    executor.state.space = Some(SyncState::new(b.id.clone()));
    executor.state.preferences.image_backend = crate::comfy::Backend::StableDiffusion;
    executor.state.preferences.sd_webui = format!("http://{address}");
    remote::export(e.state.space.as_ref().unwrap(), &mut a)?;
    exchange(&mut a, &hub, &mut Default::default()).await?;
    exchange(&mut b, &hub, &mut Default::default()).await?;
    let host = executor.state.space.as_mut().unwrap();
    remote::import(host, &b)?;
    host.device_rules
        .entry(a.id.device.id.clone())
        .or_default()
        .allow_host_jobs = true;
    executor.command(&format!("/remote share {} image", a.id.device.id), false)?;
    let host = executor.state.space.as_ref().unwrap();
    remote::export(host, &mut b)?;
    delegation::publish(host, &mut b, &executor.state.preferences)?;
    exchange(&mut b, &hub, &mut Default::default()).await?;
    exchange(&mut a, &hub, &mut Default::default()).await?;
    let home = e.state.space.as_mut().unwrap();
    remote::import(home, &a)?;
    let endpoint = delegation::candidates(home, Ability::Image).pop().unwrap();
    let unavailable = Endpoint {
        device: "offline".into(),
        grant: "1".repeat(32),
    };
    let id = create(&mut e, "Artist")?;
    e.state
        .bobbins
        .profiles
        .get_mut(&id)
        .unwrap()
        .draft
        .routes
        .insert(Ability::Image, vec![unavailable, endpoint]);
    e.state.tuning.entry("one".into()).or_default().trust_level = Some("high".into());
    let chat = send(&mut e, &id, "Make a landscape")?;
    complete(&mut e, r#"{"name":"image","args":{"prompt":"landscape"}}"#)?;
    let p = e.state.requests.first().context("Missing approval")?;
    assert_eq!(p.remote.as_ref().unwrap().destination(), b.id.device.id);
    assert!(p.preview.contains("Studio"));
    let approval = p.id;
    e.command(&format!("/approve {approval} once"), false)?;
    let home = e.state.space.as_ref().unwrap();
    assert!(home.remote.waiting_in(chat));
    remote::export(home, &mut a)?;
    exchange(&mut a, &hub, &mut Default::default()).await?;
    exchange(&mut b, &hub, &mut Default::default()).await?;
    remote::import(executor.state.space.as_mut().unwrap(), &b)?;
    executor.start_remote()?;
    let done = tokio::time::timeout(
        std::time::Duration::from_secs(8),
        executor.jobs.started.take().context("No executor job")?,
    )
    .await??;
    executor.finish_job(done);
    remote::export(executor.state.space.as_ref().unwrap(), &mut b)?;
    exchange(&mut b, &hub, &mut Default::default()).await?;
    exchange(&mut a, &hub, &mut Default::default()).await?;
    let mut home = e.state.space.take().unwrap();
    assert_eq!(remote::import(&mut home, &a)?, 1);
    assert!(
        home.remote.jobs()[0].output,
        "{:?}",
        home.remote.jobs()[0].detail
    );
    remote::deliver(&mut e.state, &mut home);
    remote::deliver(&mut e.state, &mut home);
    assert!(!home.remote.waiting_in(chat));
    assert_eq!(
        e.state
            .queue
            .iter()
            .filter(|q| q.origin == Some(chat))
            .count(),
        1
    );
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    server.abort();
    Ok(())
}

#[test]
fn delegated_image_needs_fresh_approval_and_cannot_follow_a_changed_connection() -> Result<()> {
    use crate::sync::{
        adapter::SyncState,
        remote::delegation::{Ability, candidates},
        space::Space,
    };
    let tmp = tempfile::tempdir()?;
    let mut e = tests::fixture(tmp.path());
    e.state.space = Some(SyncState::new(Space::create("Home", None)?.id));
    e.state.preferences.comfyui = "http://localhost:9999".into();
    e.command("/remote share home image", false)?;
    let endpoint = candidates(e.state.space.as_ref().unwrap(), Ability::Image)
        .pop()
        .unwrap();
    let id = create(&mut e, "Artist")?;
    e.state
        .bobbins
        .profiles
        .get_mut(&id)
        .unwrap()
        .draft
        .routes
        .insert(Ability::Image, vec![endpoint]);
    e.state.tuning.entry("one".into()).or_default().trust_level = Some("high".into());
    let chat = send(&mut e, &id, "Make a landscape")?;
    assert!(
        request(&e.state, &e.state.queue[0])?.1[0]
            .content
            .contains("generate one image")
    );
    complete(&mut e, r#"{"name":"image","args":{"prompt":"landscape"}}"#)?;
    let p = e.state.requests.first().with_context(|| {
        format!(
            "Expected a route approval, next step {:?}",
            e.state.queue.front().map(|t| &t.text)
        )
    })?;
    assert!(p.remote.as_ref().is_some_and(|r| r.delegated()));
    assert!(!p.approved);
    assert!(p.preview.contains("landscape"));
    let approval = p.id;
    assert_eq!(
        p.offered(&e.state.preferences.approvals),
        vec![crate::policy::Level::Once]
    );
    assert!(
        e.command(&format!("/approve {approval} conversation"), false)
            .is_err()
    );
    e.state.preferences.comfyui = "http://localhost:9998".into();
    e.command(&format!("/approve {approval} once"), false)?;
    assert!(e.state.space.as_ref().unwrap().remote.jobs().is_empty());
    assert!(!e.state.space.as_ref().unwrap().remote.waiting_in(chat));
    Ok(())
}

/// Opt in explicitly. This exercises the real command queue, Ollama provider,
/// interview questions, approval and result chat in a disposable workspace.
#[tokio::test]
#[ignore = "Requires a local Ollama model and explicit SPINDLE_TEST_LOCAL_MODEL"]
async fn live_local_bobbin_interview_and_first_assignment() -> Result<()> {
    use std::time::{Duration, Instant};
    let start = Instant::now();
    let model = std::env::var("SPINDLE_TEST_LOCAL_MODEL")?;
    let server = "http://127.0.0.1:11434";
    ensure!(
        !model.contains("cloud") && !model.starts_with('@'),
        "Choose a local Ollama model"
    );
    let catalog: Value = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(8))
        .build()?
        .get(format!("{server}/api/tags"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    ensure!(
        catalog["models"]
            .as_array()
            .context("Ollama catalog")?
            .iter()
            .any(|t| t["name"] == model
                && t["size"].as_u64().unwrap_or_default() > 100_000_000
                && t["remote_host"].is_null()
                && t["remote_model"].is_null()),
        "Model is not an installed local model"
    );
    let tmp = tempfile::tempdir()?;
    let mut e = tests::fixture(tmp.path());
    e.state.model = model.clone();
    e.state.preferences.ollama_on = true;
    e.state.preferences.ollama = server.into();
    e.state.preferences.block_web = true;
    e.state.tuning.insert(
        model.clone(),
        Tuning {
            thinking: Thinking::Off,
            context: Some(8192),
            temperature: Some(0.),
            ..Default::default()
        },
    );
    e.models = vec![model.clone()];
    let (tx, input) = channel::unbounded_channel::<String>();
    let (out, views) = mpsc::channel::<View>();
    let opening = "Help me plan a one-time bolt packing job for my workshop. Please ask me about my inventory and tray sizes first.";
    let details = "I have 24 red bolts, 16 blue bolts and 8 green bolts. Each tray must contain 8 bolts, all one color. Use all bolts. Give me a short packing checklist with a table showing trays for each color, total trays and total bolts. Use numerals. No other constraints, tools or files. Please finish the interview and propose the brief now.";
    let command = crate::desktop::launch_test_forge(tmp.path(), &model, opening, 960.);
    println!("Local model: {model}\nForge created in the native Bobbin editor. Owner: {opening}");
    let scenario = async {
        let issue = |value: Value| tx.send(format!("/bobbin {value}"));
        tx.send(command)?;
        let mut answered = std::collections::BTreeSet::new();
        let mut approved = false;
        let mut notice = String::new();
        loop {
            while let Ok(view) = views.try_recv() {
                if view.notice != notice {
                    notice = view.notice;
                    if !notice.is_empty() {
                        println!(
                            "+{:.1}s {}",
                            start.elapsed().as_secs_f32(),
                            crate::bobbins::continuity::excerpt(&notice, 220)
                        );
                    }
                }
                ensure!(!notice.starts_with("Error:"), "{notice}");
                let state = &view.state;
                ensure!(state.requests.is_empty(), "Unexpected permission request");
                for (&chat, run) in &state.bobbins.runs {
                    ensure!(
                        run.configuration.model == model
                            && run.actual_model.as_ref().is_none_or(|m| m == &model),
                        "Unexpected route"
                    );
                    let (thread, history) = state.thread_data(chat).context("No run chat")?;
                    if let Some(q) = thread.questions.first() {
                        ensure!(
                            run.interview,
                            "The first assignment was missing information: {}",
                            q.prompt
                        );
                        if answered.insert(q.id) {
                            ensure!(
                                answered.len() == 1,
                                "Interview reopened after the final answer"
                            );
                            println!("Forge: {} {:?}\nOwner: {details}", q.prompt, q.choices);
                            issue(
                                json!({"action":"answer","id":run.bobbin,"chat":chat,"question":q.id,"value":details,"finish":true}),
                            )?;
                        }
                    }
                    if run.status.active() {
                        continue;
                    }
                    ensure!(
                        run.status == Status::Done,
                        "Run #{chat} stopped: {} {:?}",
                        run.outcome,
                        history.last().map(|m| &m.content)
                    );
                    ensure!(
                        run.actual_model.as_ref() == Some(&model),
                        "Missing actual model"
                    );
                    let reply = history.last().context("No result")?.content.trim();
                    if run.interview && !approved {
                        println!("Proposed brief #{chat}: {reply}");
                        ensure!(!answered.is_empty(), "Model skipped the interview");
                        ensure!(
                            ["24", "16", "8", "red", "blue", "green"]
                                .iter()
                                .all(|v| reply.to_lowercase().contains(v)),
                            "Proposal lost the owner's inventory"
                        );
                        let profile = &state.bobbins.profiles[&run.bobbin];
                        ensure!(
                            state.queue.is_empty()
                                && !profile.draft.web
                                && !profile.draft.output_files
                                && !profile.draft.read_project
                                && !profile.draft.check_back,
                            "Unexpected work or grants"
                        );
                        let lower = reply.to_lowercase();
                        let reviewed = if ["table", "checklist", "numeral"]
                            .iter()
                            .all(|word| lower.contains(word))
                        {
                            println!(
                                "Test owner approved the unchanged brief and requested one run."
                            );
                            reply.to_owned()
                        } else {
                            let format = "Give me a short packing checklist with a table showing trays for each color, total trays and total bolts. Use numerals.";
                            println!(
                                "Test owner restored the requested format before approving one run: {format}"
                            );
                            format!("{reply}\n\n{format}")
                        };
                        issue(
                            json!({"action":"agree","chat":chat,"revision":profile.revision,"text":reviewed,"start":true}),
                        )?;
                        approved = true;
                    } else if !run.interview {
                        println!(
                            "First delivery #{chat} after {:.1}s:\n{reply}",
                            start.elapsed().as_secs_f32()
                        );
                        ensure!(
                            approved && run.assignment.is_some(),
                            "Work started without an approved assignment"
                        );
                        let numbers = reply
                            .split(|c: char| !c.is_ascii_digit())
                            .collect::<Vec<_>>();
                        ensure!(
                            ["24", "16", "8", "48", "3", "2", "1", "6"]
                                .iter()
                                .all(|n| numbers.contains(n)),
                            "Review packing totals"
                        );
                        let rows = reply.to_lowercase();
                        for (color, bolts, trays) in
                            [("red", "24", "3"), ("blue", "16", "2"), ("green", "8", "1")]
                        {
                            ensure!(
                                rows.lines().any(|line| {
                                    let values = line
                                        .split(|c: char| !c.is_ascii_digit())
                                        .collect::<Vec<_>>();
                                    line.contains(color)
                                        && line.contains('|')
                                        && values.contains(&bolts)
                                        && values.contains(&trays)
                                }),
                                "Check {color} row in the packing table"
                            );
                        }
                        ensure!(
                            state.queue.is_empty()
                                && state.bobbins.runs.len() == 2
                                && state.bobbins.profiles[&run.bobbin]
                                    .assignments
                                    .values()
                                    .all(|a| a.schedule.is_none()),
                            "Unexpected extra work"
                        );
                        tx.send("/exit".into())?;
                        return Ok::<(), anyhow::Error>(());
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(300), async {
        tokio::try_join!(e.run(input, out, SessionMode::Headless), scenario)
    })
    .await??;
    Ok(())
}

fn action(e: &mut Engine, command: Value) -> Result<()> {
    e.command(&format!("/bobbin {command}"), false)?;
    Ok(())
}

fn create(e: &mut Engine, name: &str) -> Result<String> {
    let draft = Draft {
        name: name.into(),
        purpose: "Collect decisions".into(),
        model: "one".into(),
        continuity: true,
        picture: Picture::Companion,
        ..Default::default()
    };
    action(e, json!({"action":"save","draft":draft}))?;
    Ok(e.state
        .bobbins
        .profiles
        .iter()
        .find(|(_, p)| p.draft.name == name)
        .unwrap()
        .0
        .clone())
}

fn send(e: &mut Engine, id: &str, text: &str) -> Result<u64> {
    action(e, json!({"action":"run","id":id,"prompt":text}))?;
    Ok(e.state.queue.back().unwrap().origin.unwrap())
}

fn complete(e: &mut Engine, reply: &str) -> Result<()> {
    let chat = e.state.queue[0].origin.unwrap();
    crate::bobbins::start(&mut e.state, chat, "one");
    finish_turn(
        &mut e.state,
        reply.to_owned(),
        Turn::default(),
        Some(&e.root),
    )?;
    Ok(())
}

fn prompt(e: &Engine, index: usize) -> Result<String> {
    Ok(request(&e.state, &e.state.queue[index])?.1[1]
        .content
        .clone())
}

#[test]
fn repeated_interview_questions_finish_instead_of_reopening() -> Result<()> {
    for finish in [true, false] {
        let tmp = tempfile::tempdir()?;
        let mut e = tests::fixture(tmp.path());
        let id = create(&mut e, "Forge")?;
        action(
            &mut e,
            json!({"action":"interview","id":id,"text":"Help pack a bag"}),
        )?;
        let chat = e.state.queue[0].origin.unwrap();
        complete(&mut e, "Which day?")?;
        let q = e.state.thread_data(chat).unwrap().0.questions[0].id;
        action(
            &mut e,
            json!({"action":"answer","id":id,"chat":chat,"question":q,"value":"Wednesday","finish":finish}),
        )?;
        if !finish {
            complete(
                &mut e,
                r#"{"name":"ask_user","args":{"question":"Which day? I need to confirm.","choices":[]}}"#,
            )?;
            assert!(e.state.thread_data(chat).unwrap().0.questions.is_empty());
        }
        assert!(e.state.bobbins.runs[&chat].finish_interview);
        assert!(
            !request(&e.state, &e.state.queue[0])?.1[0]
                .content
                .contains("ask_user")
        );
        complete(&mut e, "Which day?")?;
        assert!(e.state.queue.is_empty());
        assert_eq!(e.state.bobbins.runs[&chat].status, Status::Done);
        let brief = continuity::exchange(&e.state, chat).unwrap().1;
        assert!(
            brief.contains("Wednesday") && brief.contains("pack a bag"),
            "{brief}"
        );
        assert!(e.state.bobbins.profiles[&id].assignments.is_empty());
    }
    Ok(())
}

#[test]
fn interview_is_conversational_scoped_and_requires_an_agreed_brief() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut e = tests::fixture(tmp.path());
    let mut draft = Draft {
        name: "Forge".into(),
        purpose: "Help plan the week".into(),
        model: "disconnected".into(),
        web: true,
        output_files: true,
        check_back: true,
        continuity: true,
        ..Default::default()
    };
    let begin = |d: &Draft| json!({"action":"save","draft":d,"interview":"Plan my week"});
    assert!(action(&mut e, begin(&draft)).is_err());
    assert!(e.state.bobbins.profiles.is_empty());
    draft.model = "one".into();
    action(&mut e, begin(&draft))?;
    let chat = e.state.queue[0].origin.unwrap();
    let run = &e.state.bobbins.runs[&chat];
    let id = run.bobbin.clone();
    assert!(run.interview && !run.may_check_back(&e.state));
    let scope = e.state.bobbins.scope(run, false).unwrap();
    assert!(!scope.web && !scope.output_files && !scope.read_project);
    assert!(
        request(&e.state, &e.state.queue[0])?.1[0]
            .content
            .contains("Interview")
    );
    complete(&mut e, "What is your biggest deadline?")?;
    assert!(e.state.queue.is_empty());
    e.state = serde_json::from_slice(&serde_json::to_vec(&e.state)?)?;
    crate::bobbins::recover(&mut e.state);
    let q = e.state.thread_data(chat).unwrap().0.questions[0].id;
    action(
        &mut e,
        json!({"action":"answer","id":id,"chat":chat,"question":q,"value":"Friday"}),
    )?;
    complete(
        &mut e,
        r#"{"name":"ask_user","args":{"question":"What should I deliver?","choices":["Calendar","Checklist"]}}"#,
    )?;
    let q = e.state.thread_data(chat).unwrap().0.questions[0].id;
    action(
        &mut e,
        json!({"action":"answer","id":id,"chat":chat,"question":q,"value":1}),
    )?;
    complete(&mut e, "Deliver a checklist by Friday.")?;
    assert!(e.state.bobbins.profiles[&id].desk.messages.is_empty());
    assert!(e.state.queue.is_empty() && e.state.bobbins.profiles[&id].assignments.is_empty());
    let agree = json!({"action":"agree","chat":chat,"revision":1,"text":"Use Thursday instead.","start":true});
    action(&mut e, agree.clone())?;
    assert_eq!(e.state.queue.len(), 1);
    assert_eq!(prompt(&e, 0)?, "Use Thursday instead.");
    assert!(action(&mut e, agree).is_err());
    assert!(
        e.state.bobbins.profiles[&id]
            .assignments
            .values()
            .next()
            .unwrap()
            .schedule
            .is_none()
    );
    Ok(())
}

#[test]
fn a_template_is_reviewed_before_install_and_never_starts_work() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut e = tests::fixture(tmp.path());
    let path = tmp.path().join("forge.bobbin.json");
    std::fs::write(
        &path,
        include_bytes!("../../docs/bobbin-kit/forge.bobbin.json"),
    )?;
    let (mut draft, mut tasks) = crate::bobbins::pack::import(&path)?;
    assert!(
        action(
            &mut e,
            json!({"action":"save","draft":draft,"assignments":tasks})
        )
        .is_err()
    );
    draft.model = "one".into();
    tasks.push(Default::default());
    assert!(
        action(
            &mut e,
            json!({"action":"save","draft":draft,"assignments":tasks})
        )
        .is_err()
    );
    assert!(e.state.bobbins.profiles.is_empty());
    tasks.pop();
    action(
        &mut e,
        json!({"action":"save","draft":draft,"assignments":tasks}),
    )?;
    let profile = e.state.bobbins.profiles.values().next().unwrap();
    assert_eq!(profile.assignments.len(), 1);
    assert!(profile.assignments.values().all(|a| a.schedule.is_none()));
    assert!(e.state.queue.is_empty() && e.state.bobbins.runs.is_empty());
    Ok(())
}

#[test]
fn private_history_survives_restart_and_resets_on_scope_changes() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut e = tests::fixture(tmp.path());
    let a = create(&mut e, "Pip")?;
    let b = create(&mut e, "Reed")?;
    action(
        &mut e,
        json!({"action":"notebook","id":a,"revision":1,"text":"Prefer millimetres"}),
    )?;
    let first = send(&mut e, &a, "Choose a length")?;
    assert!(prompt(&e, 0)?.contains("millimetres"));
    complete(&mut e, "Use 71 mm.")?;
    assert_eq!(e.state.bobbins.profiles[&a].desk.messages, vec![first]);
    e.state = serde_json::from_slice(&serde_json::to_vec(&e.state)?)?;
    send(&mut e, &b, "Which length?")?;
    assert_eq!(prompt(&e, 0)?, "Which length?");
    complete(&mut e, "Other private reply")?;
    send(&mut e, &a, "What about twice that?")?;
    let p = prompt(&e, 0)?;
    assert!(
        p.contains("71 mm.") && !p.contains("Other private reply"),
        "{p}"
    );
    complete(&mut e, "142 mm.")?;
    action(&mut e, json!({"action":"nearby","id":a,"show":true}))?;
    action(&mut e, json!({"action":"duplicate","id":a}))?;
    let copy = e
        .state
        .bobbins
        .profiles
        .values()
        .find(|p| p.draft.name == "Pip copy")
        .unwrap();
    assert!(!copy.nearby && copy.desk.note.is_empty() && copy.desk.messages.is_empty());
    let mut draft = e.state.bobbins.profiles[&a].draft.clone();
    draft.model = "two".into();
    action(
        &mut e,
        json!({"action":"save","id":a,"revision":2,"draft":draft}),
    )?;
    send(&mut e, &a, "New model")?;
    assert_eq!(prompt(&e, 0)?, "New model");
    assert!(e.state.thread_data(first).is_some());
    Ok(())
}

#[test]
fn handoff_transfers_only_the_reviewed_text_to_the_selected_profile() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut e = tests::fixture(tmp.path());
    let a = create(&mut e, "Pip")?;
    let b = create(&mut e, "Reed")?;
    action(
        &mut e,
        json!({"action":"notebook","id":a,"revision":1,"text":"Private preference"}),
    )?;
    let first = send(&mut e, &a, "Original request")?;
    let command =
        json!({"action":"handoff","from":first,"to":b,"revision":1,"text":"Review this excerpt"});
    assert!(action(&mut e, command.clone()).is_err());
    complete(&mut e, "Full original result")?;
    let mut stale = command.clone();
    stale["revision"] = json!(2);
    assert!(action(&mut e, stale).is_err());
    action(&mut e, command)?;
    assert_eq!(prompt(&e, 0)?, "Review this excerpt");
    let second = e.state.queue[0].origin.unwrap();
    let run = &e.state.bobbins.runs[&second];
    assert_eq!(run.handed_from, Some(first));
    assert_eq!(run.bobbin, b);
    complete(&mut e, "Reviewed")?;
    assert_eq!(e.state.bobbins.profiles[&a].desk.messages, vec![first]);
    assert_eq!(e.state.bobbins.profiles[&b].desk.messages, vec![second]);
    Ok(())
}

#[test]
fn unanswered_question_suspends_only_its_own_conversation() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut e = tests::fixture(tmp.path());
    let a = create(&mut e, "Tuft")?;
    let b = create(&mut e, "Reed")?;
    let chat = send(&mut e, &a, "Help me choose")?;
    let original = e.state.queue[0].run_id;
    complete(
        &mut e,
        r#"{"name":"ask_user","args":{"question":"Which day?","choices":["Monday","Tuesday"]}}"#,
    )?;
    assert!(e.state.queue.is_empty());
    let run = &e.state.bobbins.runs[&chat];
    assert_eq!(run.awaiting_answer, Some(1));
    assert!(run.status.active());
    e.state = serde_json::from_slice(&serde_json::to_vec(&e.state)?)?;
    crate::bobbins::recover(&mut e.state);
    assert!(e.state.bobbins.runs[&chat].status.active());
    let next = send(&mut e, &a, "Then draft an agenda")?;
    send(&mut e, &b, "Other independent assignment")?;
    let eligible =
        |e: &Engine| e.next_reply_task(&Default::default(), false, automation::now(), |_| false);
    assert_eq!(eligible(&e), Some(e.state.queue[1].id));
    let qid = e.state.thread_data(chat).unwrap().0.questions[0].id;
    e.command(&format!("/open {chat}"), false)?;
    e.command(&format!("/answer-question {chat} {qid} 1"), false)?;
    let answer = e.state.queue.back().unwrap();
    assert_eq!(answer.origin, Some(chat));
    assert_eq!(answer.model, "one");
    assert_eq!(answer.run_id, original);
    assert_eq!(answer.steps, 1);
    assert!(answer.text.contains("Tuesday"));
    assert!(
        e.command(&format!("/answer-question {chat} {qid} 0"), false)
            .is_err()
    );
    let answer = e.state.queue.pop_back().unwrap();
    e.state.queue.push_front(answer);
    complete(&mut e, "I chose Tuesday.")?;
    assert_eq!(e.state.bobbins.runs[&chat].status, Status::Done);
    assert_eq!(e.state.queue[0].origin, Some(next));
    assert_eq!(eligible(&e), Some(e.state.queue[0].id));
    assert!(prompt(&e, 0)?.contains("I chose Tuesday."));
    Ok(())
}

#[test]
fn inline_answer_is_bound_to_the_owner_run_and_question_without_switching_chats() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut e = tests::fixture(tmp.path());
    let original = e.state.chat_id;
    let a = create(&mut e, "Tuft")?;
    let b = create(&mut e, "Reed")?;
    let chat = send(&mut e, &a, "Help me choose")?;
    complete(
        &mut e,
        r#"{"name":"ask_user","args":{"question":"Which day?","choices":[]}}"#,
    )?;
    let q = e.state.thread_data(chat).unwrap().0.questions[0].id;
    let reply = |id: &str, question: u64| json!({"action":"answer","id":id,"chat":chat,"question":question,"value":"/clear"});
    assert!(action(&mut e, reply(&b, q)).is_err());
    assert!(action(&mut e, reply(&a, q + 1)).is_err());
    action(&mut e, reply(&a, q))?;
    assert!(action(&mut e, reply(&a, q)).is_err());
    assert_eq!(e.state.chat_id, original);
    assert_eq!(e.state.queue[0].origin, Some(chat));
    assert!(e.state.queue[0].text.ends_with("/clear"));
    assert!(e.state.thread_data(chat).unwrap().0.questions.is_empty());
    Ok(())
}

#[test]
fn cancelling_a_waiting_run_retires_the_question() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut e = tests::fixture(tmp.path());
    let a = create(&mut e, "Pip")?;
    let chat = send(&mut e, &a, "Wait")?;
    complete(
        &mut e,
        r#"{"name":"ask_user","args":{"question":"Which project?","choices":[]}}"#,
    )?;
    assert!(e.state.bobbins.runs[&chat].awaiting_answer.is_some());
    action(&mut e, json!({"action":"cancel","chat":chat}))?;
    assert!(e.state.thread_data(chat).unwrap().0.questions.is_empty());
    assert!(e.state.bobbins.runs[&chat].awaiting_answer.is_none());
    assert!(e.state.bobbins.profiles[&a].desk.messages.is_empty());
    Ok(())
}

#[test]
fn a_single_opt_in_check_back_retains_its_run_and_can_be_revoked() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut e = tests::fixture(tmp.path());
    let a = create(&mut e, "Pip")?;
    let plan = r#"{"check_back_minutes":15,"reason":"Verify the release"}"#;
    let chat = send(&mut e, &a, "Check the release")?;
    assert!(
        e.state.bobbins.runs[&chat]
            .check_back(&e.state, plan)
            .is_none()
    );
    action(&mut e, json!({"action":"cancel","chat":chat}))?;
    let mut draft = e.state.bobbins.profiles[&a].draft.clone();
    draft.check_back = true;
    action(
        &mut e,
        json!({"action":"save","id":a,"revision":1,"draft":draft}),
    )?;
    let chat = send(&mut e, &a, "Check the release")?;
    let original = e.state.queue[0].run_id;
    let run = &e.state.bobbins.runs[&chat];
    for bad in [
        plan.replace("15", "1"),
        plan.replace("15", "1441"),
        plan.replace("15", "15,\"extra\":42"),
    ] {
        assert!(run.check_back(&e.state, &bad).is_none());
    }
    complete(&mut e, plan)?;
    let run = &e.state.bobbins.runs[&chat];
    assert!(run.sleeping(&e.state, chat));
    let when = run.check_back_at.unwrap();
    assert!(run.check_back(&e.state, plan).is_none());
    assert_eq!(e.state.queue[0].run_id, original);
    assert!(automation::background_run(&mut e.state, &e.models, when - 1).is_none());
    e.state.held = true;
    assert!(automation::background_run(&mut e.state, &e.models, when).is_none());
    assert!(e.state.held);
    e.state.held = false;
    let later = send(&mut e, &a, "A separate request while waiting")?;
    assert_eq!(
        e.next_reply_task(&Default::default(), false, when - 1, |_| false),
        Some(e.state.queue[1].id)
    );
    action(&mut e, json!({"action":"cancel","chat":later}))?;
    assert_eq!(
        automation::background_run(&mut e.state, &e.models, when),
        Some((original.unwrap(), chat))
    );
    action(&mut e, json!({"action":"pause","id":a,"stop":false}))?;
    assert!(e.state.queue.is_empty());
    draft.check_back = false;
    action(
        &mut e,
        json!({"action":"save","id":a,"revision":2,"draft":draft}),
    )?;
    action(&mut e, json!({"action":"resume","id":a}))?;
    assert!(e.state.queue.is_empty());
    assert_eq!(e.state.bobbins.runs[&chat].status, Status::Cancelled);
    Ok(())
}

#[test]
fn assignments_keep_separate_bounded_context_and_skip_receipts() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut e = tests::fixture(tmp.path());
    let a = create(&mut e, "Pip")?;
    action(
        &mut e,
        json!({"action":"assign","id":a,"revision":1,"draft":{"title":"Brief","prompt":"Report","done":"Be brief"}}),
    )?;
    let key = e.state.bobbins.profiles[&a]
        .assignments
        .keys()
        .next()
        .unwrap()
        .clone();
    let routine = json!({"action":"run","id":a,"assignment":key,"prompt":""});
    action(&mut e, routine.clone())?;
    complete(&mut e, "Private brief")?;
    for i in 0..8 {
        send(&mut e, &a, &format!("request {i}"))?;
        assert!(!prompt(&e, 0)?.contains("Private brief"));
        if i == 2 {
            let next = prompt(&e, 0)?;
            assert!(next.contains("reply 1") && !next.contains("private sentinel"));
        }
        if i == 1 {
            complete(
                &mut e,
                r#"{"name":"host_shell","args":{"shell":"powershell","command":"private sentinel"}}"#,
            )?;
            assert!(e.state.queue[0].tool_result);
        }
        complete(&mut e, &format!("reply {i}"))?;
    }
    assert_eq!(e.state.bobbins.profiles[&a].desk.messages.len(), 6);
    action(&mut e, routine.clone())?;
    let p = prompt(&e, 0)?;
    assert!(p.contains("Private brief") && !p.contains("reply 7"));
    complete(&mut e, "New brief")?;
    let last = send(&mut e, &a, "One more")?;
    let p = prompt(&e, 0)?;
    assert!(p.contains("reply 7") && !p.contains("reply 0") && !p.contains("private sentinel"));
    let context = continuity::context(&e.state, &e.state.bobbins.runs[&last], 1024);
    assert!(context.len() <= 512);
    action(
        &mut e,
        json!({"action":"reset_context","id":a,"revision":2}),
    )?;
    complete(&mut e, "Old generation reply")?;
    assert!(e.state.bobbins.profiles[&a].desk.messages.is_empty());
    assert!(e.state.bobbins.profiles[&a].desk.routines.is_empty());
    Ok(())
}
