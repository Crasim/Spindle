use super::*;
use crate::engine::{SessionMode, View};
use anyhow::{Context, bail};
use std::{env, fs};

#[test]
fn exact_pages_and_one_empty_field_only() -> Result<()> {
    let policy = Policy {
        mode: browser_link::Mode::Allowlist,
        rules: vec!["https://example.org".into()],
    };
    assert!(
        pages(
            "https://example.org/one\nhttps://other.example.org",
            &policy
        )
        .is_err()
    );
    assert!(pages("https://example.org/path?data=1", &policy).is_err());
    let action = Action::Windows;
    let (ticket, _) = desktop::preview(&action, 38)?;
    let mut d = Draft {
        run: 17,
        model: "a".into(),
        identity: String::new(),
        ticket,
        created: Instant::now(),
        pages: pages("https://example.org/one", &policy)?,
        window: "Editor".into(),
        field: "Notes".into(),
        prompt: String::new(),
        read: Default::default(),
        attempted: false,
        written: false,
    };
    let permit = |a| Call::BrowserTab(browser_link::Action::Read { url: Some(a) });
    assert!(d.permits(38, &permit(d.pages[0].clone()), &policy));
    assert!(!d.permits(38, &permit("https://example.org/two".into()), &policy));
    assert!(!d.permits(
        38,
        &Call::DesktopControl(Action::Inspect {
            window: "Other".into()
        }),
        &policy
    ));
    assert!(!d.permits(38, &Call::DesktopControl(Action::Windows), &policy));
    assert!(!d.permits(
        38,
        &Call::BrowserTab(browser_link::Action::Fill {
            target: "1".into(),
            text: "hello".into()
        }),
        &policy
    ));
    let field = |value: &str, duplicate: bool| -> Result<Call> {
        let mut screen = background::Screen::default();
        for i in 0..if duplicate { 2 } else { 1 } {
            screen.line(
                i,
                1,
                "Edit",
                "Notes",
                Some((
                    format!("id{i}"),
                    (i, 1, 1, 1),
                    background::Value::text(value),
                )),
            );
        }
        let body = background::observe(38, &d.ticket, screen)?;
        let view = body.split_whitespace().nth(2).unwrap().to_string();
        Ok(Call::DesktopControl(Action::Background {
            window: "Editor".to_owned(),
            view,
            steps: vec![background::Step {
                element: 1,
                op: background::Op::SetValue,
                text: Some("Hi".into()),
                expect: None,
            }],
        }))
    };
    assert!(!d.permits(38, &field("", false)?, &policy));
    d.read.insert(d.pages[0].clone());
    assert!(!d.permits(38, &field("User draft", false)?, &policy));
    assert!(!d.permits(38, &field("", true)?, &policy));
    let call = field("", false)?;
    assert!(d.permits(38, &call, &policy));
    assert!(!d.permits(39, &call, &policy));
    d.attempted = true;
    assert!(!d.permits(38, &call, &policy));
    background::forget(Some(38));
    Ok(())
}

#[test]
#[ignore = "uses the disposable browser and Windows editor in tools/test-background-draft.py"]
fn one_prompt_background_draft() -> Result<()> {
    let root =
        PathBuf::from(env::var_os("SPINDLE_DRAFT_ROOT").context("trial folder")?).canonicalize()?;
    let mut form: Form = serde_json::from_slice(&fs::read(root.join("form.json"))?)?;
    let model = form.model.clone();
    let mut state = State {
        model: model.clone(),
        ..Default::default()
    };
    // Neither the model's reputation nor an "Allow all" profile decides access.
    let mut level = crate::trust::builtins().pop().unwrap();
    level.id = "draft-test".into();
    level.name = "Draft trial".into();
    level.based_on = "high".into();
    for (k, v) in &mut level.permits {
        *v = if matches!(k, Capability::Desktop | Capability::Browser) {
            Permit::Ask
        } else {
            Permit::Deny
        };
    }
    state.tuning.entry(model.clone()).or_default().trust_level = Some(level.id.clone());
    state.preferences.trust_levels.push(level);
    let origin = browser_link::page_url(form.pages.lines().next().unwrap())?
        .origin()
        .ascii_serialization();
    ensure!(
        origin.starts_with("http://127.0.0.1:"),
        "Use the loopback test pages only"
    );
    state.preferences.browser_allowlist = vec![origin];
    state.preferences.app_control.click = false;
    state.preferences.app_control.list = false;
    state.preferences.app_control.foreground = false;
    state.preferences.app_control.snapshot = false;
    state.preferences.ollama = env::var("SPINDLE_OLLAMA")?;
    crate::ollama::configure(true, &state.preferences.ollama);
    let (commands, input) = tokio::sync::mpsc::unbounded_channel();
    let (output, views) = std::sync::mpsc::channel::<View>();
    let engine = Engine {
        state,
        models: vec![],
        root: root.clone(),
        store: None,
        api: crate::ollama::Ollama::new()?,
        jobs: crate::execution::Jobs {
            web_region_ui: true,
            ..Default::default()
        },
    };
    let runner = std::thread::spawn(move || -> Result<()> {
        tokio::runtime::Runtime::new()?.block_on(engine.run(input, output, SessionMode::Window))
    });
    let measured = (|| -> Result<()> {
        let start = Instant::now();
        let mut submitted = false;
        let mut log = String::new();
        let mut last = String::new();
        while start.elapsed() < Duration::from_secs(320) {
            let v = match views.recv_timeout(Duration::from_secs(1)) {
                Ok(v) => v,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(e) => return Err(e.into()),
            };
            let s = &v.state;
            let status = format!(
                "{} · actions {} · messages {} · waiting pages {}",
                v.notice,
                s.actions.len(),
                s.history.len(),
                s.browser_reads.len()
            );
            if last != status {
                println!("+{}s {status}", start.elapsed().as_secs());
                last = status;
            }
            if !submitted {
                if !v.busy
                    && v.models.contains(&model)
                    && v.browser_clients.iter().any(|c| c.ready && c.guided)
                {
                    form.chat = s.chat_id;
                    fs::write(root.join("submitted"), b"1")?;
                    commands.send(format!("/background-draft {}", serde_json::json!(form)))?;
                    submitted = true;
                }
                continue;
            }
            let mut approvals = s
                .requests
                .iter()
                .filter(|r| !r.approved)
                .map(|r| r.call.call.summary())
                .collect::<Vec<_>>();
            if v.web_region_prompt.is_some() {
                approvals.push("Choose a location".into());
            }
            let answer = s
                .history
                .iter()
                .enumerate()
                .next_back()
                .filter(|(i, m)| {
                    m.role == "assistant" && s.thread.turns.get(i).is_some_and(|t| t.call.is_none())
                })
                .map(|(_, m)| m.content.as_str());
            let history = s
                .history
                .iter()
                .map(|m| serde_json::json!([m.role, m.content]))
                .collect::<Vec<_>>();
            let idle = !v.busy
                && v.job.is_none()
                && s.queue.is_empty()
                && s.browser_reads.is_empty()
                && s.requests.is_empty();
            let reason = if !approvals.is_empty() {
                "approval required"
            } else if v.notice.starts_with("Error:") && s.history.is_empty() {
                "setup error"
            } else if idle && answer.is_some() {
                "finished"
            } else {
                "running"
            };
            let report = serde_json::json!({"model":model,"seconds":start.elapsed().as_secs(),"reason":reason,
                "notice":v.notice,"approval_requests":approvals,"history":history,"actions":s.actions,"answer":answer});
            let body = serde_json::to_string_pretty(&report)?;
            if body != log {
                fs::write(root.join("report.json"), body.as_bytes())?;
                log = body;
            }
            if reason != "running" {
                return Ok(());
            }
        }
        bail!("Timed out. Last status {last}")
    })();
    let _ = commands.send("/exit".into());
    runner
        .join()
        .map_err(|_| anyhow::anyhow!("Engine stopped"))??;
    measured
}
