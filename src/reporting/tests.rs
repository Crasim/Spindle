use super::*;
use crate::sync::{
    adapter::SyncState,
    space::{Space, tests::joined},
};
use serde_json::json;

#[test]
fn normalized_counters_and_costs_do_not_debit_budgets() {
    let mut state = State::default();
    let mut claude = Observation::default();
    counts(
        &mut claude,
        &json!({"input_tokens":100,"cache_read_input_tokens":800,"cache_creation_input_tokens":100}),
        true,
    );
    counts(
        &mut claude,
        &json!({"output_tokens":50,"output_tokens_details":{"thinking_tokens":20}}),
        true,
    );
    assert_eq!(claude.input, 1000);
    let mut codex = Observation::default();
    counts(
        &mut codex,
        &json!({"input_tokens":1000,"cached_input_tokens":800,"output_tokens":50,"reasoning_output_tokens":20}),
        false,
    );
    state
        .reporting
        .rates
        .insert("claude".into(), [3., 0.3, 4., 15.]);
    record(&mut state, "claude", &claude, Some(1));
    record(&mut state, "codex", &codex, Some(2));
    let a = &state.reporting.local[0].totals;
    let b = &state.reporting.local[1].totals;
    assert_eq!(a.tokens(), 1050);
    assert_eq!(b.tokens(), 1050);
    assert_eq!(a.parts(), [100, 800, 100, 50]);
    assert_eq!(b.parts(), [200, 800, 0, 50]);
    assert_eq!(b.reasoning, 20);
    assert!((a.estimated - 0.00169).abs() < 1e-10);
    assert!((a.savings - 0.00216).abs() < 1e-10);
    assert!(state.spend.is_empty());
    assert!(state.automation.activity.is_empty());
    record(&mut state, "missing", &Observation::default(), None);
    let t = &state.reporting.local[2].totals;
    assert_eq!((t.calls, t.metered, t.cache_reports), (1, 0, 0));
}

#[test]
fn paired_summary_is_opt_in_replaces_older_values_and_excludes_local_details() -> anyhow::Result<()>
{
    let mut desktop = Space::create("desktop", None)?;
    let mut phone = joined(&mut desktop, "phone");
    let (d, p) = (
        SyncState::new(desktop.id.clone()),
        SyncState::new(phone.id.clone()),
    );
    let host = d.identity.device.id.clone();
    let names = BTreeMap::from([(host.clone(), "desktop".to_owned())]);
    let mut state = State::default();
    let obs = Observation {
        input: 100,
        output: 30,
        ..Default::default()
    };
    record(&mut state, "ergo:cloud", &obs, Some(777));
    record(&mut state, "C:/Local/model.gguf", &obs, Some(777));
    let mut receiver = Reports::default();
    assert_eq!(publish(&state.reporting, &d, &mut desktop)?, 0);
    state.reporting.share = true;
    state.reporting.accounts.insert(
        "Claude".into(),
        accounts::Snapshot {
            account: "private-local-key".into(),
            daily: BTreeMap::from([("2030-01-01".into(), 999)]),
            checked: now(),
            ..Default::default()
        },
    );
    assert_eq!(publish(&state.reporting, &d, &mut desktop)?, 2);
    assert_eq!(publish(&state.reporting, &d, &mut desktop)?, 0);
    fn exchange(a: &Space, b: &mut Space) -> anyhow::Result<()> {
        b.receive(
            a.store
                .records
                .values()
                .map(|e| e.bytes().unwrap())
                .collect(),
        )?;
        Ok(())
    }
    exchange(&desktop, &mut phone)?;
    receive(&mut receiver, &p, &phone, &names);
    assert!(receiver.peers.is_empty());
    receiver.share = true;
    receive(&mut receiver, &p, &phone, &names);
    let s = &receiver.peers[&host];
    assert_eq!(s.rows[0].model, "ergo:cloud");
    assert_eq!(s.rows[0].totals.tokens(), 130);
    assert!(s.rows[0].chat.is_none());
    assert!(s.accounts["Claude"].daily.is_empty());
    assert_ne!(s.accounts["Claude"].account, "private-local-key");
    record(&mut state, "ergo:cloud", &obs, Some(778));
    assert_eq!(publish(&state.reporting, &d, &mut desktop)?, 1);
    exchange(&desktop, &mut phone)?;
    for _ in 0..2 {
        receive(&mut receiver, &p, &phone, &names);
    }
    assert_eq!(receiver.peers[&host].rows.len(), 1);
    assert_eq!(receiver.peers[&host].rows[0].totals.tokens(), 260);
    state.reporting.share = false;
    publish(&state.reporting, &d, &mut desktop)?;
    exchange(&desktop, &mut phone)?;
    receive(&mut receiver, &p, &phone, &names);
    assert!(receiver.peers.is_empty());
    Ok(())
}

#[test]
fn stale_limits_are_labelled_and_a_late_read_cannot_restore_a_disabled_source() {
    let mut r = Reports::default();
    let mut job = Refresh::default();
    job.command(&mut r, r#"["Codex",true]"#).unwrap();
    let mut s = accounts::Snapshot {
        checked: now(),
        windows: vec![crate::usage::Window {
            name: "Weekly".into(),
            used: 25.,
            reset: Some(now() + 120),
        }],
        ..Default::default()
    };
    assert!(s.fresh(now()));
    assert!(!s.fresh(now() + 121));
    s.error = Some("Offline".into());
    assert!(!s.fresh(now()));
    let readings = BTreeMap::from([("Codex".to_string(), s)]);
    job.finish(&mut r, Ok((readings.clone(), None)));
    assert_eq!(r.accounts["Codex"].windows[0].used, 25.);
    job.command(&mut r, r#"["Codex",false]"#).unwrap();
    job.finish(&mut r, Ok((readings, None)));
    assert!(r.accounts.is_empty());
}

#[tokio::test]
#[ignore = "Reads actual account quotas with installed CLIs. Does not submit a turn."]
async fn live_dashboard_refresh() {
    let mut r = Reports::default();
    let mut job = Refresh::default();
    for name in ["Codex", "Claude"] {
        job.command(&mut r, &json!([name, true]).to_string())
            .unwrap();
    }
    job.tick(&mut r);
    assert!(r.updating);
    let result = job.wait().await;
    job.finish(&mut r, result);
    assert!(!r.updating);
    for name in ["Codex", "Claude"] {
        let a = &r.accounts[name];
        assert!(a.fresh(now()), "{name} {:?}", a.error);
        for w in &a.windows {
            println!("{name} {} {}% used, reset {:?}", w.name, w.used, w.reset);
        }
        println!("{name} account history {} days", a.daily.len());
    }
    job.wake(false);
    job.tick(&mut r);
    assert!(!r.updating);
    let saved = serde_json::to_string(&r).unwrap();
    let restored: Reports = serde_json::from_str(&saved).unwrap();
    assert_eq!(restored.accounts.len(), 2);
}
