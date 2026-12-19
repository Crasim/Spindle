use super::*;
use crate::sync::{
    space::tests::joined,
    transport::{Hub, Transport, sync as exchange},
};
fn new_request(from: &str, to: &str, step: Step) -> Result<Request> {
    Ok(Request {
        from: from.into(),
        to: to.into(),
        nonce: core::hex(&crate::vault::random::<16>()?),
        args: vec![],
        files: Default::default(),
        entry: String::new(),
        created: crate::automation::now(),
        operation: Operation::Delegate(Delegated {
            step,
            grant: "a".repeat(32),
        }),
    })
}
fn grant_image(s: &mut State, home: &str) -> Result<()> {
    let sync = s.space.as_mut().unwrap();
    sync.remote.platforms.insert(home.into(), "windows".into());
    sync.device_rules
        .entry(home.into())
        .or_default()
        .allow_host_jobs = true;
    s.preferences.comfyui = "http://localhost:9999".into();
    command(s, &format!("share {home} image"))?;
    Ok(())
}
#[tokio::test]
async fn signed_offer_approval_and_receipt_cross_two_devices() -> Result<()> {
    let mut a = Space::create("Home", None)?;
    let mut b = joined(&mut a, "Laptop");
    let mut sender = SyncState::new(a.id.clone());
    let mut state = State::default();
    state.space = Some(SyncState::new(b.id.clone()));
    let from = a.id.device.id.clone();
    let to = b.id.device.id.clone();
    grant_image(&mut state, &from)?;
    let host = state.space.as_mut().unwrap();
    let hub = Transport::Memory(Hub::default());
    super::super::export(&sender, &mut a)?;
    exchange(&mut a, &hub, &mut Default::default()).await?;
    exchange(&mut b, &hub, &mut Default::default()).await?;
    super::super::export(host, &mut b)?;
    publish(host, &mut b, &state.preferences)?;
    exchange(&mut b, &hub, &mut Default::default()).await?;
    exchange(&mut a, &hub, &mut Default::default()).await?;
    super::super::import(&mut sender, &a)?;
    let e = candidates(&sender, Ability::Image)
        .pop()
        .context("Expected image route")?;
    let now = crate::automation::now();
    assert!(eligible(
        &sender,
        Ability::Image,
        &e,
        now,
        &state.preferences
    ));
    assert!(!eligible(
        &sender,
        Ability::Image,
        &e,
        now + 301,
        &state.preferences
    ));
    let mut r = new_request(&from, &to, Step::Image("landscape".into()))?;
    let Operation::Delegate(d) = &mut r.operation else {
        unreachable!()
    };
    d.grant = e.grant;
    let id = signature(&r)?;
    assert!(!serde_json::to_string(&r)?.contains("localhost"));
    sender.remote.sent.insert(id.clone(), r);
    super::super::export(&sender, &mut a)?;
    exchange(&mut a, &hub, &mut Default::default()).await?;
    exchange(&mut b, &hub, &mut Default::default()).await?;
    super::super::import(host, &b)?;
    let job = host
        .remote
        .pending
        .remove(&id)
        .context("Job did not reach executor")?;
    let Operation::Delegate(d) = &job.operation else {
        unreachable!()
    };
    assert!(binding(host, &job, d, &state.preferences).is_ok());
    state.preferences.comfyui = "http://localhost:9998".into();
    assert!(binding(host, &job, d, &state.preferences).is_err());
    host.remote.claims.insert(id.clone(), job.created);
    super::super::import(host, &b)?;
    assert!(host.remote.pending.is_empty());
    assert!(host.remote.answers[&id].uncertain);
    super::super::export(host, &mut b)?;
    exchange(&mut b, &hub, &mut Default::default()).await?;
    exchange(&mut a, &hub, &mut Default::default()).await?;
    super::super::import(&mut sender, &a)?;
    assert!(uncertain(&sender, &id));
    assert!(unresolved(&sender, &d.step).is_some());
    Ok(())
}

#[test]
fn unconfirmed_send_blocks_other_executors_and_requires_host_review() -> Result<()> {
    let space = Space::create("Home", None)?;
    let mut sync = SyncState::new(space.id.clone());
    let step = Step::Message(Mail {
        service: Service::Gmail,
        operation: MailAction::Send {
            to: "owner@example.invalid".into(),
            subject: "Test".into(),
            body: "No delivery".into(),
        },
    });
    let r = new_request("home", "laptop", step.clone())?;
    let id = signature(&r)?;
    r.validate()?;
    assert!(!admitted(&sync.remote, &r));
    assert!(waiting_for_owner(&sync.remote, &id, &r));
    sync.remote.sent.insert(id.clone(), r);
    assert!(unresolved(&sync, &step).is_some());
    sync.remote.received.insert(
        id.clone(),
        Receipt {
            uncertain: true,
            ..Default::default()
        },
    );
    assert!(unresolved(&sync, &step).is_some());
    sync.remote.received.insert(
        id.clone(),
        Receipt {
            ok: true,
            ..Default::default()
        },
    );
    assert!(unresolved(&sync, &step).is_none());
    assert!(!sync.remote.jobs().is_empty());
    Ok(())
}
#[test]
fn stale_or_full_primary_is_skipped_but_no_unapproved_host_is_selected() -> Result<()> {
    let space = Space::create("Home", None)?;
    let mut sync = SyncState::new(space.id.clone());
    let mut list = vec![];
    for (host, seen) in [("desktop", 100), ("laptop", 500)] {
        let grant = "a".repeat(32);
        sync.remote.platforms.insert(host.into(), "windows".into());
        list.push(Endpoint {
            device: host.into(),
            grant: grant.clone(),
        });
        sync.remote.router.offers.insert(
            host.into(),
            Notice {
                seen,
                queue: 0,
                grants: [(Ability::Gmail, grant)].into(),
            },
        );
    }
    let p = Preferences::default();
    let pick = |sync: &SyncState| {
        list.iter()
            .find(|e| eligible(sync, Ability::Gmail, e, 500, &p))
            .map(|e| e.device.clone())
    };
    assert_eq!(pick(&sync).as_deref(), Some("laptop"));
    sync.remote.router.offers.get_mut("laptop").unwrap().queue = 8;
    assert!(pick(&sync).is_none());
    sync.remote.router.offers.get_mut("desktop").unwrap().seen = 500;
    assert_eq!(pick(&sync).as_deref(), Some("desktop"));
    sync.remote
        .router
        .offers
        .get_mut("desktop")
        .unwrap()
        .grants
        .insert(Ability::Gmail, "b".repeat(32));
    assert!(pick(&sync).is_none());
    Ok(())
}
