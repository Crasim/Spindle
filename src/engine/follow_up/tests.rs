use super::*;
use crate::engine::tests::fixture;
use axum::{
    Json,
    routing::{get, post},
};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot, watch};

#[tokio::test]
async fn followups_keep_arrival_order_and_owner_across_chat_switch_and_cancellation()
-> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut engine = fixture(dir.path());
    let (sent, mut requests) = mpsc::unbounded_channel();
    let app = axum::Router::new()
        .route("/models", get(|| async { Json(json!({"data":[{"id":"fixture"}]})) }))
        .route("/chat/completions", post(move |Json(body): Json<Value>| {
            let sent = sent.clone();
            async move {
                let (release, wait) = oneshot::channel::<String>();
                let decision: Value = serde_json::from_str(body["messages"][1]["content"].as_str().unwrap()).unwrap();
                sent.send((decision, release)).unwrap();
                let chunk = json!({"choices":[{"delta":{"content":wait.await.unwrap_or_default()},"finish_reason":"stop"}]});
                format!("data: {chunk}\n\ndata: [DONE]\n\n")
            }
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}", listener.local_addr()?);
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    engine.state.providers.push(serde_json::from_value(json!({
        "id":"mock","name":"Fixture","base":base,"protocol":"ChatCompletions","models":["fixture"]
    }))?);
    let model = "@mock/fixture";
    engine.state.preferences.enhancement_workflows = true;
    engine.state.model = model.into();
    engine.models = vec![model.into()];
    engine.state.tuning.entry(model.into()).or_default().context = Some(8192);
    engine.command("Calculate the temperature", false)?;
    let owner = engine.state.chat_id;
    let parent = engine.state.serial;
    let lead = tokio::spawn(std::future::pending::<()>());
    let mut active = Active::from([(
        owner,
        RunningReply {
            task: parent,
            preparing: false,
            consulting: false,
            enhancement_brief: None,
            handle: lead.abort_handle(),
            preview: watch::channel(Default::default()).1,
        },
    )]);
    let mut router = Router::default();
    let mut prepared = BTreeMap::new();
    router.submit(&mut engine, &active, "Use Celsius")?;
    let first = engine.state.serial;
    router.submit(&mut engine, &active, "Round to two decimals")?;
    let second = engine.state.serial;
    engine.command("/new", false)?;
    engine.command("Find a recipe", false)?;
    let other_chat = engine.state.chat_id;
    assert_ne!(other_chat, owner);

    let scenario = async {
        router.pump(&mut engine, &active, true);
        let (prompt, release) = requests.recv().await.unwrap();
        assert_eq!(router.jobs.len(), 1);
        assert_eq!(prompt["active_request"], "Calculate the temperature");
        assert_eq!(prompt["incoming"], "Use Celsius");
        release.send(r#"{"route":"now"}"#.into()).unwrap();
        let done = router.jobs.join_next_with_id().await.unwrap();
        assert_eq!(
            router
                .complete(done, &mut engine, &mut active, &mut prepared)
                .unwrap()
                .0,
            owner
        );
        assert!(!engine.state.queue.iter().any(|task| task.id == first));

        router.pump(&mut engine, &active, true);
        let (prompt, release) = requests.recv().await.unwrap();
        assert_eq!(prompt["incoming"], "Round to two decimals");
        assert_eq!(prompt["corrections"], json!(["Use Celsius"]));
        release.send(r#"{"route":"now"}"#.into()).unwrap();
        let late = router.jobs.join_next_with_id().await.unwrap();
        router.explicit_steer(other_chat);
        assert!(router.blocked(second));
        router.explicit_steer(owner);
        assert!(
            router
                .complete(late, &mut engine, &mut active, &mut prepared)
                .is_none()
        );
        assert!(!router.blocked(second));
        let pending = engine
            .state
            .queue
            .iter()
            .find(|task| task.id == second)
            .unwrap();
        assert_eq!(pending.origin, Some(owner));
        assert_eq!(pending.text, "Round to two decimals");
        assert_eq!(
            engine
                .state
                .queue
                .iter()
                .find(|task| task.id == parent)
                .unwrap()
                .steering,
            ["Use Celsius"]
        );
        assert!(
            engine
                .state
                .queue
                .iter()
                .filter(|task| task.origin == Some(other_chat))
                .all(|task| task.steering.is_empty())
        );
    };
    let result = tokio::time::timeout(std::time::Duration::from_secs(15), scenario).await;
    server.abort();
    lead.abort();
    result?;
    Ok(())
}
