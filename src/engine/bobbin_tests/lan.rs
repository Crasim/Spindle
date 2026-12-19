//! Opt-in physical ComfyUI test. The two Spindle identities and TCP listener
//! are disposable and local. The primary GPU is on the network. Never use
//! anyone's paired space, credentials, saved chats or standing permissions.
use super::*;
use crate::sync::{
    adapter::SyncState,
    peer::{self, Client, Me},
    remote::{
        self,
        delegation::{self, Ability},
    },
    space::{Space, tests::joined},
    transport::{Transport, sync as exchange},
};
use std::{
    path::Path,
    time::{Duration, Instant},
};

const BACKUP: &str = "http://127.0.0.1:8188";
const OLLAMA: &str = "http://127.0.0.1:11434";

async fn idle(http: &reqwest::Client, server: &str) -> Result<()> {
    let queue: Value = http
        .get(format!("{server}/queue"))
        .timeout(Duration::from_secs(8))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    for name in ["queue_running", "queue_pending"] {
        ensure!(
            queue[name].as_array().is_some_and(Vec::is_empty),
            "Busy server {server}"
        );
    }
    Ok(())
}

// Only the two exact test prompts are eligible for the fixture owner's one-time approval.
async fn assignment(
    e: &mut Engine,
    id: &str,
    http: &reqwest::Client,
    prompt: &str,
) -> Result<(u64, u64, String)> {
    ensure!(
        e.state.queue.is_empty() && e.state.requests.is_empty(),
        "Previous work remains"
    );
    let chat = send(
        e,
        id,
        &format!(
            "Use image once. Return only the image tool call, with just the prompt argument set to this exact text: {prompt}"
        ),
    )?;
    let (model, messages) = request(&e.state, &e.state.queue[0])?;
    ensure!(
        model == e.state.model && messages[0].content.contains("generate one image"),
        "Wrong Bobbin model or scope"
    );
    crate::bobbins::start(&mut e.state, chat, &model);
    let schema = json!({"type":"object","properties":{
        "name":{"type":"string","enum":["image"]},
        "args":{"type":"object","properties":{"prompt":{"type":"string"}},"required":["prompt"],"additionalProperties":false}
    },"required":["name","args"],"additionalProperties":false});
    let reply: Value = http
        .post(format!("{OLLAMA}/api/chat"))
        .json(&json!({
            "model":model,"messages":messages,"format":schema,"think":false,"stream":false,
            "options":{"temperature":0,"num_ctx":8192,"num_predict":220},"keep_alive":0
        }))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let text = reply["message"]["content"]
        .as_str()
        .context("No local model reply")?;
    let actual: Value = serde_json::from_str(text)?;
    ensure!(
        actual == json!({"name":"image","args":{"prompt":prompt}}),
        "Unapproved model response: {text}"
    );
    finish_turn(&mut e.state, text.into(), Turn::default(), Some(&e.root))?;
    let p = e.state.requests.first().context("No image approval")?;
    ensure!(
        !p.approved && p.chat == chat && p.preview.contains(prompt),
        "Incorrect approval"
    );
    let dest = p
        .remote
        .as_ref()
        .context("No delegated step")?
        .destination()
        .to_owned();
    println!("Chat {chat}: {model} requested {text}");
    Ok((chat, p.id, dest))
}

fn authorize(e: &mut Engine, chat: u64, approval: u64) -> Result<String> {
    let outcome = e.command(&format!("/approve {approval} once"), false)?;
    let remote = &e.state.space.as_ref().unwrap().remote;
    ensure!(remote.waiting_in(chat), "No pending job: {outcome}");
    Ok(remote
        .jobs()
        .into_iter()
        .find(|j| j.status == "Waiting for host")
        .context("Missing job")?
        .id
        .to_owned())
}

async fn execute(e: &mut Engine) -> Result<()> {
    let now = Instant::now();
    e.start_remote()?;
    let job = e.jobs.started.take().context("No executor job")?;
    // The renderer already has a deadline and tracks the submitted prompt.
    // Dropping its join handle early can leave a render running unobserved.
    let done = job.await?;
    let notice = e.finish_job(done);
    println!("{notice}, {:.2}s", now.elapsed().as_secs_f64());
    Ok(())
}

fn collect(e: &mut Engine, chat: u64, id: &str, dest: &Path) -> Result<()> {
    let mut home = e.state.space.take().unwrap();
    remote::deliver(&mut e.state, &mut home);
    remote::deliver(&mut e.state, &mut home);
    let job = home
        .remote
        .jobs()
        .into_iter()
        .find(|j| j.id == id)
        .context("Unknown job")?;
    ensure!(
        job.output && job.status == "Completed",
        "Job {}: {:?}, check server before retry",
        job.status,
        job.detail
    );
    ensure!(
        !home.remote.waiting_in(chat)
            && e.state
                .queue
                .iter()
                .filter(|t| t.origin == Some(chat))
                .count()
                == 1,
        "Wrong delivery count"
    );
    e.state.space = Some(home);
    let (folder, _) =
        tool_folder(&e.state, e.state.chat_id, Some(&e.root)).context("No output directory")?;
    remote::command(&mut e.state, &e.root, &format!("save {id}"))?;
    let png = std::fs::read(folder.join(format!("remote-{}.png", &id[..16])))?;
    let image = image::load_from_memory_with_format(&png, image::ImageFormat::Png)?;
    ensure!(
        image.width() == 512 && image.height() == 512,
        "Incorrect dimensions"
    );
    ensure!(!dest.exists(), "Choose a new output folder");
    std::fs::write(dest, &png)?;
    println!(
        "{}: {} bytes, 512x512, one receipt, digest {}",
        dest.display(),
        png.len(),
        crate::sync::core::hex(&crate::sync::core::sha256(&png))
    );
    // Consume the follow-up turn without granting another tool action.
    finish_turn(
        &mut e.state,
        "Image available in Remote jobs.".into(),
        Turn::default(),
        Some(&e.root),
    )?;
    Ok(())
}

#[tokio::test]
#[ignore = "Opt in to two live ComfyUI renders and local Ollama. Requires a private test directory."]
async fn live_image_failover() -> Result<()> {
    run_scenario(true).await
}

/// A separate assignment after loss of the image peer. Never re-submit an
/// unconfirmed job or require the missing host's image service to be healthy.
#[tokio::test]
#[ignore = "Opt in to one desktop ComfyUI render after a test peer disconnects"]
async fn live_offline_image_fallback() -> Result<()> {
    run_scenario(false).await
}

async fn run_scenario(render_primary: bool) -> Result<()> {
    let primary = std::env::var("SPINDLE_TEST_IMAGE_PRIMARY")?;
    let model = std::env::var("SPINDLE_TEST_LOCAL_MODEL")?;
    let out = std::path::PathBuf::from(std::env::var("SPINDLE_TEST_OUTPUT")?);
    let root = std::env::current_dir()?.canonicalize()?.join("target");
    ensure!(
        out.canonicalize()?.starts_with(&root)
            && crate::runtime::data_dir()
                .canonicalize()?
                .starts_with(&root),
        "Use isolated test directories under target"
    );
    ensure!(
        !out.join("primary.png").exists() && !out.join("fallback.png").exists(),
        "Fresh output folder required"
    );
    let http = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(120))
        .build()?;
    let models: Value = http
        .get(format!("{OLLAMA}/api/tags"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    ensure!(
        !model.contains("cloud")
            && models["models"]
                .as_array()
                .context("Ollama models")?
                .iter()
                .any(|m| m["name"] == model
                    && m["remote_host"].is_null()
                    && m["remote_model"].is_null()
                    && m["size"].as_u64().unwrap_or_default() > 100_000_000),
        "Installed local model required"
    );
    if render_primary {
        idle(&http, &primary).await?;
    }
    idle(&http, BACKUP).await?;

    let work = tempfile::tempdir_in(&out)?;
    let server = tempfile::tempdir_in(&out)?;
    let mut home = tests::fixture(work.path());
    let mut executor = tests::fixture(server.path());
    let mut host = Space::create("LAN image test", Some(server.path().to_owned()))?;
    let mut desk = joined(&mut host, "Desktop test");
    host.save()?;
    let me = Me {
        identity: desk.id.clone(),
        members: host.members().into_iter().map(|m| m.id).collect(),
        port: 0,
    };
    let (addr, listener) = peer::loopback(&host.id, server.path(), me.members.clone()).await?;
    let host_id = host.id.device.id.clone();
    let link = || Transport::Peer(Client::new(me.clone(), &addr, Some(&host_id)));
    let workflow = out.join("workflow.json");
    ensure!(workflow.is_file(), "Missing image workflow");
    for (e, space, url) in [
        (&mut home, &desk, BACKUP),
        (&mut executor, &host, primary.as_str()),
    ] {
        e.state.space = Some(SyncState::new(space.id.clone()));
        let p = &mut e.state.preferences;
        p.comfyui = url.into();
        p.image_backend = crate::comfy::Backend::ComfyUi;
        p.comfy_workflow = workflow.to_string_lossy().into_owned();
        p.comfy_profile.clear();
        p.comfy_profiles.clear();
        p.comfy_checkpoint.clear();
    }
    home.state.model = model.clone();
    home.models = vec![model.clone()];
    home.state.preferences.ollama_on = true;
    home.state.preferences.ollama = OLLAMA.into();
    home.state.preferences.block_web = true;
    home.state
        .tuning
        .entry(model.clone())
        .or_default()
        .trust_level = Some("high".into());
    remote::export(home.state.space.as_ref().unwrap(), &mut desk)?;
    exchange(&mut desk, &link(), &mut Default::default()).await?;
    crate::sync::receive_test_inbox(server.path(), &mut host)?;
    let s = executor.state.space.as_mut().unwrap();
    remote::import(s, &host)?;
    s.device_rules
        .entry(desk.id.device.id.clone())
        .or_default()
        .allow_host_jobs = true;
    executor.command(&format!("/remote share {} image", desk.id.device.id), false)?;
    home.command("/remote share home image", false)?;
    let s = executor.state.space.as_ref().unwrap();
    remote::export(s, &mut host)?;
    delegation::publish(s, &mut host, &executor.state.preferences)?;
    host.save()?;
    exchange(&mut desk, &link(), &mut Default::default()).await?;
    let s = home.state.space.as_mut().unwrap();
    remote::import(s, &desk)?;
    let mut routes = delegation::candidates(s, Ability::Image);
    routes.sort_by_key(|r| r.device == desk.id.device.id);
    ensure!(
        routes.len() == 2
            && routes[0].device == host.id.device.id
            && routes[1].device == desk.id.device.id,
        "Missing route"
    );
    let mut draft = Draft {
        name: "Lumen".into(),
        purpose: "Make one icon per assignment".into(),
        model: model.clone(),
        picture: Picture::Companion,
        ..Default::default()
    };
    draft.routes.insert(Ability::Image, routes.clone());
    action(&mut home, json!({"action":"save","draft":draft}))?;
    let id = home.state.bobbins.profiles.keys().next().unwrap().clone();
    if render_primary {
        let blue = "A single cobalt blue ceramic spool of golden thread on pale ivory paper, soft studio light, no text";
        let (chat, approval, dest) = assignment(&mut home, &id, &http, blue).await?;
        ensure!(dest == host.id.device.id, "Primary was not selected");
        idle(&http, &primary).await?;
        let job = authorize(&mut home, chat, approval)?;
        println!("Primary: {primary}, job {job}");
        remote::export(home.state.space.as_ref().unwrap(), &mut desk)?;
        exchange(&mut desk, &link(), &mut Default::default()).await?;
        crate::sync::receive_test_inbox(server.path(), &mut host)?;
        remote::import(executor.state.space.as_mut().unwrap(), &host)?;
        execute(&mut executor).await?;
        remote::export(executor.state.space.as_ref().unwrap(), &mut host)?;
        host.save()?;
        exchange(&mut desk, &link(), &mut Default::default()).await?;
        remote::import(home.state.space.as_mut().unwrap(), &desk)?;
        collect(&mut home, chat, &job, &out.join("primary.png"))?;
    }

    // Keep the notice fresh up to the point at which the listener stops, even
    // if the first image took several minutes to finish.
    let s = executor.state.space.as_ref().unwrap();
    delegation::publish(s, &mut host, &executor.state.preferences)?;
    host.save()?;
    exchange(&mut desk, &link(), &mut Default::default()).await?;
    remote::import(home.state.space.as_mut().unwrap(), &desk)?;
    ensure!(
        delegation::describe(
            home.state.space.as_ref().unwrap(),
            Ability::Image,
            &routes[0]
        )
        .contains("Available ·"),
        "The primary route must be available before disconnect"
    );
    listener.abort();
    let _ = listener.await;
    ensure!(
        exchange(&mut desk, &link(), &mut Default::default())
            .await
            .is_err(),
        "Test peer still reachable"
    );
    let s = home.state.space.as_ref().unwrap();
    println!(
        "Test listener closed, new sync connection failed. Immediate status: {}",
        delegation::describe(s, Ability::Image, &routes[0])
    );
    let start = Instant::now();
    while delegation::describe(s, Ability::Image, &routes[0]).contains("Available ·") {
        ensure!(
            start.elapsed() < Duration::from_secs(315),
            "Stale offer did not expire"
        );
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    ensure!(
        delegation::describe(s, Ability::Image, &routes[0]).contains("Offline or stale"),
        "Expected a stale offer"
    );
    println!(
        "After {:.1}s: {}",
        start.elapsed().as_secs_f32(),
        delegation::describe(s, Ability::Image, &routes[0])
    );
    let amber = "A single amber ceramic spool of teal thread on pale ivory paper, soft studio light, no text";
    let (chat, approval, dest) = assignment(&mut home, &id, &http, amber).await?;
    ensure!(dest == desk.id.device.id, "Did not fail over to desktop");
    idle(&http, BACKUP).await?;
    let job = authorize(&mut home, chat, approval)?;
    println!("Fallback: {BACKUP}, job {job}");
    execute(&mut home).await?;
    collect(&mut home, chat, &job, &out.join("fallback.png"))?;
    ensure!(
        home.state.space.as_ref().unwrap().remote.jobs().len() == 1 + usize::from(render_primary),
        "Unexpected job"
    );
    Ok(())
}
