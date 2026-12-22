use super::*;
use crate::desktop::transcript_tests::{fixture, visible_text};
use egui::{Event, Pos2, RawInput, Rect, Vec2, vec2};

fn draw(
    ctx: &egui::Context,
    app: &mut Desktop,
    size: Vec2,
    click: Option<Pos2>,
) -> egui::FullOutput {
    let mut events = vec![];
    if let Some(pos) = click {
        events.push(Event::PointerMoved(pos));
        for pressed in [true, false] {
            events.push(Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            });
        }
    }
    ctx.run(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            events,
            ..Default::default()
        },
        |ctx| app.sidebar(ctx),
    )
}

// Exercise the normal UI receive path without contacting GitHub or restarting a real workspace.
fn complete(app: &mut Desktop, ctx: &egui::Context, result: anyhow::Result<UpdateResult>) {
    let (tx, rx) = mpsc::channel();
    app.updates.job.as_mut().unwrap().incoming = Some(rx);
    assert!(tx.send(result).is_ok());
    app.tick_updates(ctx);
}

fn checked(page: u32, update: Option<Update>) -> anyhow::Result<UpdateResult> {
    Ok(UpdateResult::Checked(
        page,
        ReleasePage {
            notes: BTreeMap::new(),
            update,
            next_page: Some(page + 1),
        },
    ))
}

#[test]
fn checks_run_without_settings_and_respect_backoff_and_device_preferences() {
    let dir = tempfile::tempdir().unwrap();
    let (ctx, mut app) = fixture(dir.path(), 0);
    let (update, _) = updates::test_update(dir.path());
    let now = Instant::now();
    app.updates.next_check = Some(now + START_DELAY);
    app.updates.schedule(&ctx, now, true);
    app.updates.schedule(&ctx, now + START_DELAY, false);
    assert!(app.updates.job.is_none());
    app.updates.schedule(&ctx, now + START_DELAY, true);
    assert!(matches!(
        app.updates.job.as_ref().unwrap().work,
        UpdateWork::Check(1)
    ));
    complete(&mut app, &ctx, checked(1, Some(update.clone())));
    let next = app.updates.next_check.unwrap();
    assert!(next >= now + CHECK_INTERVAL);
    app.updates.run(UpdateWork::Check(2));
    app.updates.schedule(&ctx, next, true);
    assert!(matches!(
        app.updates.job.as_ref().unwrap().work,
        UpdateWork::Check(2)
    ));
    complete(&mut app, &ctx, checked(2, None));
    assert_eq!(app.updates.next_check, Some(next));
    assert_eq!(app.updates.available(), Some(&update.version));
    app.updates.schedule(&ctx, next, true);
    complete(&mut app, &ctx, Err(anyhow::anyhow!("offline")));
    assert!(app.toast.is_none());
    assert_eq!(app.updates.available(), Some(&update.version));
    assert!(app.updates.next_check.unwrap() <= Instant::now() + RETRY_DELAY);
    app.updates.run(UpdateWork::Check(1));
    complete(&mut app, &ctx, checked(1, None));
    assert!(app.updates.available().is_none());
}

#[test]
fn one_sidebar_click_downloads_verifies_and_requests_one_saved_restart() {
    for (size, compact) in [
        (vec2(1150., 760.), false),
        (vec2(360., 640.), false),
        (vec2(600., 320.), false),
        (vec2(1150., 760.), true),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut app) = fixture(dir.path(), 0);
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        app.tx = tx;
        let (update, verified) = updates::test_update(dir.path());
        let version = update.version.clone();
        app.view.state.preferences.compact_sidebar = compact;
        let label = format!("Update · {version}");
        let output = draw(&ctx, &mut app, size, None);
        assert!(visible_text(&output, &label).is_none());
        app.updates.run(UpdateWork::Check(1));
        complete(&mut app, &ctx, checked(1, Some(update)));
        draw(&ctx, &mut app, size, None);
        let output = draw(&ctx, &mut app, size, None);
        let pos = if compact {
            output
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Rect(r)
                        if r.fill == crate::widgets::highlight() && r.rect.height() == 35. =>
                    {
                        Some(r.rect.center())
                    }
                    _ => None,
                })
                .expect("highlighted update icon in the compact rail")
        } else {
            let button = visible_text(&output, &label).expect("update visible");
            assert!(button.y < visible_text(&output, "Settings").unwrap().y);
            button
        };
        draw(&ctx, &mut app, size, Some(pos));
        assert!(
            matches!(
                app.updates.job.as_ref().map(|j| &j.work),
                Some(UpdateWork::Download { install: true, .. })
            ),
            "{size:?} compact={compact}"
        );
        complete(&mut app, &ctx, Ok(UpdateResult::Downloaded(version, true)));
        assert!(matches!(
            app.updates.job.as_ref().unwrap().work,
            UpdateWork::Install {
                discard_drafts: false,
                ..
            }
        ));
        assert!(commands.try_recv().is_err());
        complete(&mut app, &ctx, Ok(UpdateResult::Verified(verified, false)));
        assert!(app.shutdown.restarting());
        assert_eq!(commands.try_recv().unwrap(), "/exit");
        assert!(commands.try_recv().is_err());
    }
}

#[test]
fn download_errors_are_retryable_and_new_work_blocks_restart() {
    let dir = tempfile::tempdir().unwrap();
    let (ctx, mut app) = fixture(dir.path(), 0);
    let (update, verified) = updates::test_update(dir.path());
    let version = update.version.clone();
    app.updates.update = Some(update.clone());
    app.updates.run(UpdateWork::Download {
        update: update.clone(),
        install: true,
    });
    complete(&mut app, &ctx, Err(anyhow::anyhow!("connection failed")));
    assert_eq!(app.updates.available(), Some(&version));
    assert!(app.notice.contains("connection failed"));
    app.updates.run(UpdateWork::Download {
        update,
        install: true,
    });
    app.view.busy = true;
    complete(
        &mut app,
        &ctx,
        Ok(UpdateResult::Downloaded(version.clone(), true)),
    );
    assert_eq!(app.updates.staged.as_ref(), Some(&version));
    assert!(app.updates.job.is_none());
    app.view.busy = false;
    app.begin_install();
    app.drafts_by_thread.insert(42, "keep me".into());
    complete(&mut app, &ctx, Ok(UpdateResult::Verified(verified, false)));
    assert!(!app.shutdown.restarting());
    assert_eq!(app.drafts_by_thread[&42], "keep me");
    assert!(app.notice.contains("drafts"));
    app.drafts_by_thread.clear();
    app.begin_install();
    complete(&mut app, &ctx, Err(anyhow::anyhow!("changed file")));
    assert!(app.updates.staged.is_none());
    assert_eq!(app.updates.available(), Some(&version));
}

#[test]
fn settings_download_alone_never_requests_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let (ctx, mut app) = fixture(dir.path(), 0);
    let (update, _) = updates::test_update(dir.path());
    let version = update.version.clone();
    app.updates.run(UpdateWork::Download {
        update,
        install: false,
    });
    complete(
        &mut app,
        &ctx,
        Ok(UpdateResult::Downloaded(version.clone(), false)),
    );
    assert!(app.updates.job.is_none());
    assert_eq!(app.updates.staged, Some(version));
    assert!(!app.shutdown.restarting());
}
