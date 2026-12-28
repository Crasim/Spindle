use super::*;

const NOTES: &str = "Mara is an adult lighthouse keeper with curly dark hair, an ochre coat and red scarf. Teal and amber gouache painting, one full-bleed illustration.";
const SERIES: [(Action, &str, u32); 6] = [
    (
        Action::Continue,
        "At the cabin window Mara studies a folded map by lantern light. Close portrait.",
        0,
    ),
    (
        Action::Continue,
        "Wide shot from behind. Mara walks down a long pier in the early fog, carrying her lantern.",
        1,
    ),
    (
        Action::Continue,
        "Mara kneels to untie a small green rowing boat. Overhead view.",
        2,
    ),
    (Action::Retry, "", 2),
    (
        Action::Branch(1),
        "Mara climbs a narrow stone spiral staircase with her brass lantern. Low angle.",
        1,
    ),
    (
        Action::Continue,
        "From high on the lighthouse balcony, Mara waves to a passing ship at sunrise. Wide shot.",
        5,
    ),
];

fn fake(s: &mut Story, n: u32) -> Result<()> {
    let mut prompt = s.plan()?;
    if prompt.first == 0 {
        prompt.first = n;
    }
    prompt.id = Some(format!("test-{n}"));
    s.current = n;
    s.takes.push(Take {
        n,
        prompt,
        image: Descriptor {
            filename: format!("scene_{n:05}_.png"),
            subfolder: format!("Stories/Story-{}", s.key),
            kind: "output".into(),
        },
    });
    Ok(())
}

#[test]
fn workflows_preserve_quality_and_validate_prerequisites() -> Result<()> {
    let dir = tempfile::tempdir()?;
    for w in [Workflow::Sdxl, Workflow::Flux3] {
        let mut story = Story::new(dir.path(), "Lamp", "", w)?;
        story.draft.notes = NOTES.into();
        story.draft.scene = SERIES[0].1.into();
        let p = story.plan()?;
        let g = story.graph(&p)?;
        let packaged = w.template()?;
        assert_eq!(g["6"], packaged["6"]);
        assert_eq!(g["7"]["inputs"]["steps"], packaged["7"]["inputs"]["steps"]);
        assert_eq!(g["20"]["inputs"]["story_name"], story.key);
        assert_eq!(g["20"]["inputs"]["story_notes"], NOTES);
        assert_eq!(g["7"]["inputs"]["seed"], p.seed);
        for (id, node) in packaged.as_object().unwrap() {
            if id != "7" && id != "20" {
                assert_eq!(node, &g[id]);
            }
        }
        let error = validate(&g, &json!({})).unwrap_err();
        assert!(error.to_string().contains("LocalStoryScene"));
    }
    Ok(())
}

#[test]
fn same_titles_do_not_share_stories_or_drafts() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path().join("chat1");
    let other = tmp.path().join("chat2");
    assert_ne!(library(tmp.path(), 1), library(tmp.path(), 2));
    let mut a = Story::new(&dir, "../Lamp", "", Workflow::Sdxl)?;
    let b = Story::new(&dir, "../Lamp", "", Workflow::Sdxl)?;
    assert_ne!(a.key, b.key);
    assert_eq!(list(&dir)?.len(), 2);
    assert!(selected(&other)?.is_none());
    let c = Story::new(&other, "../Lamp", "", Workflow::Sdxl)?;
    assert_ne!(a.key, c.key);
    assert!(c.takes.is_empty());
    assert!(Story::open(&dir, "../Lamp").is_err());
    assert!(Story::open(&other, &a.key).is_err());
    let mut stale = a.clone();
    a.draft.notes = NOTES.into();
    a.save(&dir)?;
    assert!(stale.save(&dir).is_err());
    assert!(Story::open(&dir, &b.key)?.draft.notes.is_empty());
    a.select(&dir)?;
    assert_eq!(selected(&dir)?.unwrap().draft.notes, NOTES);
    Ok(())
}

#[test]
fn variants_reopen_and_keep_the_anchor() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let mut s = Story::new(dir, "Lamp", "", Workflow::Flux3)?;
    s.draft.notes = NOTES.into();
    for (i, (action, scene, parent)) in SERIES.into_iter().enumerate() {
        s.draft.action = action;
        s.draft.scene = scene.into();
        fake(&mut s, i as u32 + 1)?;
        s.save(dir)?;
        s = selected(dir)?.unwrap();
        let p = &s.takes[i].prompt;
        assert_eq!((p.first, p.parent), (1, parent));
        if action == Action::Retry {
            assert_eq!(p.scene, SERIES[2].1);
            assert_ne!(p.seed, s.takes[i - 1].prompt.seed);
        }
    }
    s.draft.action = Action::Branch(123);
    assert!(s.plan().is_err());
    s.takes.truncate(1);
    s.draft.action = Action::Retry;
    s.draft.scene.clear();
    fake(&mut s, 2)?;
    assert_eq!(s.takes[1].prompt.first, 2);
    Ok(())
}

#[test]
fn only_finished_scene_images_from_this_story_are_accepted() {
    let mut row = json!({"status":{"completed":true,"status_str":"success"},"outputs":{"21":{"text":["preview"]}}});
    assert!(output("k", &row).is_err());
    row["outputs"]["9"] = json!({"images":[{"filename":"scene_00003_.png","subfolder":"Stories\\Story-k","type":"output"}]});
    assert_eq!(output("k", &row).unwrap().0, 3);
    assert!(output("other", &row).is_err());
    row["status"]["status_str"] = json!("error");
    assert!(output("k", &row).is_err());
    row["status"]["status_str"] = json!("success");
    row["outputs"]["9"]["images"][0]["filename"] = json!("../scene_00003_.png");
    assert!(output("k", &row).is_err());
    assert!(decode(b"not a png").is_err());
}

#[test]
fn reconcile_submission_by_story_and_seed_only() {
    let item = json!([0,"one",{"7":{"inputs":{"seed":72}},"20":{"inputs":{"story_name":"a"}}}]);
    let queue = json!({"queue_running":[item]});
    assert_eq!(
        recover_id("a", 72, &Value::Null, &queue).as_deref(),
        Some("one")
    );
    assert!(recover_id("a", 73, &Value::Null, &queue).is_none());
    assert!(recover_id("b", 72, &Value::Null, &queue).is_none());
    let mut hist = json!({"two":{"prompt":item}});
    hist["two"]["prompt"][1] = json!("two");
    assert!(recover_id("a", 72, &hist, &queue).is_none());
    assert_eq!(
        recover_id("a", 72, &hist, &Value::Null).as_deref(),
        Some("two")
    );
}

#[tokio::test]
async fn interrupted_poll_reopens_without_post_and_recap_cannot_advance() -> Result<()> {
    use axum::{Json, Router, routing::get};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let count = Arc::new(AtomicUsize::new(0));
    let polls = count.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}", listener.local_addr()?);
    let app=Router::new()
        .route("/system_stats",get(||async {Json(json!({"system":{}}))}))
        .route("/history/test",get(move || {
            let n=polls.fetch_add(1,Ordering::SeqCst);
            async move {
                if n==0 {return Err(axum::http::StatusCode::SERVICE_UNAVAILABLE);}
                Ok(Json(json!({"test":{"status":{"completed":true,"status_str":"success"},"outputs":{"21":{"text":["recap"]}}}})))
            }
        }));
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let mut s = Story::new(dir, "Lamp", &base, Workflow::Sdxl)?;
    s.draft.scene = SERIES[0].1.into();
    fake(&mut s, 1)?;
    s.draft.scene = SERIES[1].1.into();
    let mut p = s.plan()?;
    p.id = Some("test".into());
    s.pending = Some(p);
    s.save(dir)?;
    assert!(s.run(dir, &base, true).await.is_err());
    let mut s = selected(dir)?.unwrap();
    assert!(s.pending.is_some());
    assert!(s.run(dir, &base, false).await.is_err());
    assert!(s.run(dir, "http://127.0.0.1:42", true).await.is_err());
    assert!(
        s.run(dir, &base, true)
            .await
            .unwrap_err()
            .to_string()
            .contains("recap")
    );
    let s = selected(dir)?.unwrap();
    assert!(s.pending.is_none());
    assert_eq!(s.current, 1);
    assert_eq!(s.draft.scene, SERIES[1].1);
    assert_eq!(count.load(Ordering::SeqCst), 2);
    server.abort();
    Ok(())
}

#[tokio::test]
#[ignore = "submits 12 reduced-size jobs to the selected local ComfyUI server"]
async fn live() -> Result<()> {
    let base = std::env::var("SPINDLE_STORY_SERVER")?;
    let root = PathBuf::from(std::env::var("SPINDLE_STORY_QA")?);
    let mut failures = Vec::new();
    for (w, name) in [(Workflow::Sdxl, "sdxl"), (Workflow::Flux3, "flux3")] {
        if let Err(e) = trial(w, &root.join(name), &base).await {
            eprintln!("{name} failed {e:#}");
            failures.push(name);
        }
    }
    ensure!(failures.is_empty(), "Unfinished trials {failures:?}");
    Ok(())
}

async fn trial(w: Workflow, dir: &Path, base: &str) -> Result<()> {
    if selected(dir)?.is_none() {
        Story::new(dir, "The lantern keeper", base, w)?;
    }
    for (i, (action, scene, parent)) in SERIES.into_iter().enumerate() {
        let mut s = selected(dir)?.unwrap();
        if s.takes.len() <= i {
            let resume = s.pending.is_some();
            if !resume {
                s.draft = Draft {
                    action,
                    scene: scene.into(),
                    notes: if i == 0 { NOTES.into() } else { String::new() },
                };
                s.save(dir)?;
            }
            println!("Rendering {} take {} using {}", w.title(), i + 1, s.key);
            s.run_at_quality(dir, base, resume, true).await?;
        }
        let saved = selected(dir)?.unwrap();
        let take = &saved.takes[i];
        assert_eq!(take.n, i as u32 + 1);
        assert_eq!((take.prompt.first, take.prompt.parent), (1, parent));
        assert_eq!(take.prompt.notes, NOTES);
        assert_eq!(saved.draft.action, Action::Continue);
        let path = saved.image_path(dir, take.n);
        assert_eq!(image::image_dimensions(&path)?, (512, 512));
        fs::copy(path, dir.join(format!("scene-{}.png", i + 1)))?;
        println!(
            "{} take {} parent {} anchor {} saved",
            w.title(),
            take.n,
            parent,
            take.prompt.first
        );
    }
    Ok(())
}
