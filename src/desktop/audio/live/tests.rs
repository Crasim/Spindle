use super::*;
use crate::desktop::audio::Voice;

#[test]
fn automatic_previews_respect_speech_routing() {
    let mut s = Settings::default();
    assert!(!LiveDictation::Automatic.enabled(&s));
    s.stt_model = "test".into();
    s.url = "https://speech.example".into();
    assert!(!LiveDictation::Automatic.enabled(&s));
    assert!(LiveDictation::Provider.enabled(&s));
    s.url = "http://127.0.0.1:11434".into();
    assert!(LiveDictation::Automatic.enabled(&s));
    s.stt_model = "example:cloud".into();
    assert!(!LiveDictation::Automatic.enabled(&s));
    s.stt_model = "test".into();
    s.stt_fish = Some(speech::Fish {
        url: "https://speech.example".into(),
        key: String::new(),
    });
    assert!(!LiveDictation::Automatic.enabled(&s));
    s.stt_fish = None;
    s.stt_local = Some("small".into());
    assert!(LiveDictation::Automatic.enabled(&s));
    assert!(!LiveDictation::Off.enabled(&s));
}

#[test]
fn preview_is_revisable_and_cancellation_ignores_late_work() {
    let mut voice = Voice::default();
    let mut preview = Preview::default();
    for hypothesis in ["yes", "yesterday", "yesterday afternoon"] {
        let (tx, rx) = mpsc::channel();
        preview.pending = Some(rx);
        tx.send(Ok(hypothesis.to_owned())).unwrap();
        preview.poll();
        assert_eq!(preview.text, hypothesis);
    }
    let (tx, rx) = mpsc::channel();
    preview.pending = Some(rx);
    voice.preview = Some(preview);
    voice.cancel_recording();
    assert!(tx.send(Ok("late".into())).is_err());
    assert!(voice.poll(&egui::Context::default()).dictated.is_none());
}

#[test]
fn slow_recognition_never_queues_another_preview_and_errors_pause_only_previews() {
    let mut preview = Preview::default();
    let (tx, rx) = mpsc::channel();
    preview.pending = Some(rx);
    let samples = Arc::new(Mutex::new(vec![0.4; 16000 * 15]));
    let ctx = egui::Context::default();
    for _ in 0..5 {
        preview.update(&ctx, &Settings::default(), &samples, 16000, 1);
    }
    assert_eq!(preview.sampled, 0);
    tx.send(Err(anyhow::anyhow!("test failure"))).unwrap();
    preview.update(&ctx, &Settings::default(), &samples, 16000, 1);
    assert!(preview.paused && preview.pending.is_none());
}

#[test]
fn late_final_goes_to_the_original_chat_once() {
    let dir = tempfile::tempdir().unwrap();
    let (ctx, mut app) = crate::desktop::transcript_tests::fixture(dir.path(), 0);
    app.view.state.chat_id = 3;
    app.view.state.chats.insert(7, Default::default());
    app.draft = "current chat".into();
    app.drafts_by_thread.insert(7, "earlier draft".into());
    let (tx, rx) = mpsc::channel();
    app.voice.transcribing = Some(rx);
    app.voice.dictation_chat = Some(7);
    tx.send(Ok("finished".into())).unwrap();
    app.poll_voice(&ctx);
    app.poll_voice(&ctx);
    assert_eq!(app.draft, "current chat");
    assert_eq!(app.drafts_by_thread[&7], "earlier draft finished");
}

#[tokio::test]
async fn microphone_previews_use_bounded_windows_and_stop_uses_full_audio() {
    use axum::{Router, body::Bytes, routing::post};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let settings = Settings {
        url: format!("http://{}", listener.local_addr().unwrap()),
        stt_model: "fixture".into(),
        ..Default::default()
    };
    let (tx, rx) = mpsc::channel();
    let router=Router::new().route("/v1/audio/transcriptions",post(move |body:Bytes| {
        let tx=tx.clone();
        async move{
            let start=body.windows(4).position(|b|b==b"RIFF").unwrap();
            let size=u32::from_le_bytes(body[start+4..start+8].try_into().unwrap()) as usize+8;
            let wav=speech::parse_wav(&body[start..start+size]).unwrap();
            let final_take=body.windows(13).any(|b|b==b"recording.wav");
            tx.send((final_take,wav.data.len())).unwrap();
            axum::Json(serde_json::json!({"text":if final_take{"complete corrected sentence"}else{"unfinished"}}))
        }
    }));
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let ctx = egui::Context::default();
    let samples = Arc::new(Mutex::new(vec![0.1; 16000]));
    let mut preview = Preview::default();
    preview.update(&ctx, &settings, &samples, 16000, 1);
    assert!(preview.pending.is_none());
    for seconds in [2, 12] {
        samples.lock().unwrap().resize(seconds * 16000, 0.2);
        preview.update(&ctx, &settings, &samples, 16000, 1);
        tokio::time::timeout(Duration::from_secs(10), async {
            while preview.pending.is_some() {
                tokio::time::sleep(Duration::from_millis(10)).await;
                preview.poll();
            }
        })
        .await
        .unwrap();
        assert!(preview.text.ends_with("unfinished"));
        assert_eq!(rx.try_recv().unwrap(), (false, seconds.min(9) * 32000));
    }
    let mut voice = Voice::default();
    voice.preview = Some(preview);
    let full = std::mem::take(&mut *samples.lock().unwrap());
    voice.finish_audio(&ctx, settings, full, 16000, 1);
    let text = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let out = voice.poll(&ctx);
            assert!(out.error.is_none(), "{:?}", out.error);
            if let Some(text) = out.dictated {
                break text;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(text, "complete corrected sentence");
    assert_eq!(rx.try_recv().unwrap(), (true, 12 * 32000));
    assert!(voice.preview.is_none() && voice.poll(&ctx).dictated.is_none());
    server.abort();
}
