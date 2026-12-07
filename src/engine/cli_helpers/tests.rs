use super::*;
use serde_json::json;

#[test]
fn model_argument_and_identity_are_separate() -> Result<()> {
    for cli in Cli::ALL {
        for choice in [None, Some("default")] {
            assert!(!cli.launch_args(choice)?.contains(&"--model"));
        }
        let args = cli.launch_args(Some("test-model"))?;
        assert!(
            args.windows(2)
                .any(|pair| pair == ["--model", "test-model"])
        );
        if cli == Cli::Codex {
            assert_eq!(args.last(), Some(&"-"));
        }
        assert!(cli.launch_args(Some("--dangerous-option")).is_err());
    }
    assert_eq!(
        models::reported(
            Cli::Claude,
            &json!({"type":"assistant","message":{"model":"claude-sonnet-4-6"}})
        ),
        Some("claude-sonnet-4-6")
    );
    assert_eq!(
        models::reported(Cli::Claude, &json!({"type":"system","model":"opus"})),
        None
    );
    assert_eq!(
        models::reported(
            Cli::Claude,
            &json!({"type":"assistant","message":{"model":"<synthetic>"}})
        ),
        None
    );
    assert_eq!(
        models::reported(Cli::Codex, &json!({"type":"turn.completed","usage":{}})),
        None
    );
    Ok(())
}

#[test]
fn claude_log_is_public_and_final_receipt_is_authoritative() -> Result<()> {
    let mut stream = Stream::default();
    let mut usage = Observation::default();
    let update = json!({"type":"assistant","message":{"content":[
        {"type":"thinking","thinking":"omitted"},{"type":"tool_use","name":"Write",
        "input":{"file_path":"src/main.rs","content":"omitted"}},{"type":"text","text":"Draft ready"}]}});
    assert_eq!(
        stream.event(Cli::Claude, &update, &mut usage)?,
        vec!["Used Write src/main.rs", "Draft ready"]
    );
    let error =
        json!({"type":"result","is_error":true,"subtype":"error_max_turns","result":"Incomplete"});
    assert!(stream.event(Cli::Claude, &error, &mut usage).is_err());
    let ok = json!({"type":"result","is_error":false,"subtype":"success","result":"Checked","usage":{"input_tokens":10,"output_tokens":2}});
    stream.event(Cli::Claude, &ok, &mut usage)?;
    assert_eq!(stream.finish()?, "Checked");
    assert_eq!((usage.input, usage.output), (10, 2));
    Ok(())
}

#[test]
fn codex_distinguishes_command_failures_from_completed_turns() -> Result<()> {
    let mut stream = Stream::default();
    let mut usage = Observation::default();
    for ty in ["reasoning", "unknown"] {
        let event = json!({"type":"item.completed","item":{"type":ty,"text":"omitted"}});
        assert!(stream.event(Cli::Codex, &event, &mut usage)?.is_empty());
    }
    let command = json!({"type":"item.completed","item":{"type":"command_execution","command":"cargo check","exit_code":1,"aggregated_output":"omitted"}});
    assert_eq!(
        stream.event(Cli::Codex, &command, &mut usage)?,
        vec!["Ran cargo check (exit 1)"]
    );
    let reply = json!({"type":"item.completed","item":{"type":"agent_message","text":"<think>omitted</think>Draft"}});
    assert_eq!(stream.event(Cli::Codex, &reply, &mut usage)?, vec!["Draft"]);
    assert!(stream.finish().is_err());
    Ok(())
}
