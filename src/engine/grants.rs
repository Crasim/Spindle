//! Session and conversation permissions for actions outside the working copy.
use super::*;
use crate::policy::{Grant, Holder, Risk};
use crate::tools::Call;

/// Kept only in process memory. A new request has a different run ID even in the same chat.
#[derive(Clone)]
pub(crate) struct Choice {
    pub chat: u64,
    pub run: u64,
    model: String,
    endpoint: String,
    level: String,
    root: PathBuf,
    scope: PathBuf,
    risk: Risk,
    key: Option<String>,
    pub allow: bool,
    created: std::time::Instant,
}

pub(super) fn choice(s: &State, p: &Pending, allow: bool) -> Option<Choice> {
    let run = run_limits::pending_id(s, p)?;
    let scope = if p.risk == Risk::ReadOutside && access(p).is_some() {
        p.target.clone()
    } else {
        crate::policy::scope_for(p.risk, p.permission_target(), Some(p.approval_root()))
    };
    let key = match p.call.call {
        Call::Search { ref query, .. } if query.starts_with("filename:") => {
            Some("filename only".to_owned())
        }
        Call::HostShell { .. } if allow => Some(access(p)?),
        Call::HostShell { .. } => Some("host shell".to_owned()),
        Call::Create { .. }
        | Call::Patch { .. }
        | Call::Read { .. }
        | Call::List { .. }
        | Call::Search { .. } => None,
        _ => Some(p.call.call.name().to_owned()),
    };
    Some(Choice {
        chat: p.chat,
        run,
        model: p.model.clone(),
        endpoint: supervision::identity(s, &p.model),
        level: p.level.clone(),
        root: p.approval_root().to_owned(),
        scope,
        risk: p.risk,
        key,
        allow,
        created: std::time::Instant::now(),
    })
}

pub(super) fn task_choice(s: &State, p: &Pending) -> Option<bool> {
    let run = run_limits::pending_id(s, p)?;
    for c in s
        .task_choices
        .iter()
        .rev()
        .filter(|c| c.run == run && c.chat == p.chat && c.risk == p.risk)
    {
        let candidate = choice(s, p, c.allow)?;
        if c.key != candidate.key || c.root != candidate.root || c.scope != candidate.scope {
            continue;
        }
        if !c.allow {
            return Some(false);
        }
        let parent = crate::trust::parent_at(s, p.chat, p.permission_row);
        let (current, _) =
            crate::trust::for_actor(s, &p.model, p.chat, p.project.as_deref(), parent);
        let capability = crate::trust::Capability::of(p.risk, &p.call.call);
        if c.model == p.model
            && c.endpoint == candidate.endpoint
            && parent.is_none()
            && !supervision::limited(s, &p.model)
            && local_host_access(s, p.chat)
            && s.thread_model(p.chat) == p.model
            && s.thread_data(p.chat)
                .is_some_and(|(t, _)| t.project == p.project)
            && current.name == p.level
            && current.permit(capability, &p.call.call) != crate::trust::Permit::Deny
            && c.level == p.level
            && p.remote.is_none()
            && c.created.elapsed() < std::time::Duration::from_secs(3600)
            && p.offered(&s.preferences.approvals)
                .contains(&crate::policy::Level::Task)
            && run_limits::expired(s, run, automation::now()).is_none()
        {
            return Some(true);
        }
    }
    None
}

pub(super) fn access(p: &Pending) -> Option<String> {
    if let Call::Search { query, .. } = &p.call.call
        && query.starts_with("filename:")
        && p.risk == Risk::ReadOutside
    {
        return Some(format!(
            "Filename lookup only · {} · {}",
            p.model,
            p.target.display()
        ));
    }
    let Call::HostShell { shell, command } = &p.call.call else {
        return None;
    };
    // Do not store shell contents, including possible secrets, in the permission list.
    // Bind the full command to the actual executable in the reviewed preview and the model.
    let bytes = serde_json::to_vec(&(shell, command, &p.preview, &p.model)).ok()?;
    let key = ring::digest::digest(&ring::digest::SHA256, &bytes);
    Some(format!(
        "Exact {} command · {} · {} · {}",
        shell.name(),
        p.model,
        crate::projects::display_path(&p.root),
        crate::sync::core::hex(&key.as_ref()[..])
    ))
}

/// Recognize a deliberately tiny literal grammar. Never execute the supplied shell text.
pub(super) fn filename_lookup(call: &Call) -> Option<String> {
    let Call::HostShell {
        shell: crate::host_shell::Shell::PowerShell,
        command,
    } = call
    else {
        return None;
    };
    let words = command.split_ascii_whitespace().collect::<Vec<_>>();
    let name = match words.as_slice() {
        ["Get-ChildItem", "-Filter", name]
        | ["Get-ChildItem", "-Recurse", "-Filter", name]
        | ["Get-ChildItem", "-Force", "-Recurse", "-Filter", name]
        | [
            "Get-ChildItem",
            "-Force",
            "-Recurse",
            "-Filter",
            name,
            "-ErrorAction",
            "SilentlyContinue",
            "|",
            "Select-Object",
            "-First",
            "1",
        ] => *name,
        _ => return None,
    };
    (name.len() <= 120
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)))
    .then(|| format!("filename:{name}"))
}

pub(super) fn shell<'a>(state: &'a State, p: &Pending) -> Option<&'a Grant> {
    let key = access(p)?;
    if p.remote.is_some() || p.chat_read_only || state.preferences.approvals.manual(Risk::Native) {
        return None;
    }
    state.grants.iter().find(|g| {
        g.access.as_deref() == Some(&key)
            && g.scope == p.root
            && matches!(g.holder, Holder::Conversation(_) | Holder::Session(_))
            && g.covers(Risk::Native, &p.root, p.chat, Some(&p.root), p.trust)
    })
}

pub(super) fn apply<'a>(
    state: &'a State,
    chat: u64,
    project: &Path,
    copy: &Path,
) -> Option<&'a Grant> {
    if state.preferences.approvals.manual(Risk::Write) || crate::policy::protected(project) {
        return None;
    }
    let model = state.thread_model(chat);
    let level = crate::trust::effective(state, model, chat, Some(project)).0;
    if level.get(crate::trust::Capability::ChangeProject) == crate::trust::Permit::Deny {
        return None;
    }
    state.grants.iter().find(|g| {
        // Up to beta.150, project approvals were bound to the private copy.
        // Honour those for that copy only.
        (g.scope == project && g.covers(Risk::Write, project, chat, Some(project), level.trust()))
            || (g.scope == copy && g.covers(Risk::Write, copy, chat, Some(copy), level.trust()))
    })
}

pub(super) fn mark_used(state: &mut State, p: &mut Pending, id: u64) {
    if let Some(saved) = state.grants.iter().find(|g| g.id == id) {
        let event = p.permission_event(PermissionDecision::UsedGrant {
            scope: saved.holder.level(),
            grant: id,
        });
        record_permission(state, p.chat, p.permission_row, event);
        p.approved = true;
        p.reason = format!("Allowed by permission #{id}");
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::fixture;
    use super::*;
    use crate::workcopy::Change;

    #[test]
    fn grant_task_never_widens_or_survives_new_request() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut e = fixture(dir.path());
        e.command("/trust model one low", false)?;
        let outside = tempfile::tempdir()?;
        std::fs::write(outside.path().join("test.txt"), "hidden content")?;
        let lookup = |query: &str| {
            serde_json::json!({"name":"search","args":{"query":query,"path":outside.path()}})
                .to_string()
        };
        e.command("Look up names", false)?;
        finish_turn(
            &mut e.state,
            lookup("filename:test"),
            Turn::default(),
            Some(dir.path()),
        )?;
        let id = e.state.requests[0].id;
        e.command(&format!("/approve {id} task"), false)?;
        assert!(e.state.queue[0].text.contains("test.txt"));
        assert!(!e.state.queue[0].text.contains("hidden content"));
        finish_turn(
            &mut e.state,
            lookup("filename:txt"),
            Turn::default(),
            Some(dir.path()),
        )?;
        assert!(e.state.requests[0].approved);
        e.command("/revoke-task", false)?;
        assert!(!e.state.requests[0].approved);
        assert!(e.state.task_choices.is_empty());
        let id = e.state.requests[0].id;
        e.command(&format!("/approve {id} task"), false)?;
        e.dispatch_ready(false)?;
        finish_turn(
            &mut e.state,
            lookup("hidden"),
            Turn::default(),
            Some(dir.path()),
        )?;
        assert!(!e.state.requests[0].approved);
        let id = e.state.requests[0].id;
        e.command(&format!("/deny {id}"), false)?;
        finish_turn(
            &mut e.state,
            lookup("content"),
            Turn::default(),
            Some(dir.path()),
        )?;
        assert!(e.state.requests.is_empty());
        assert!(!e.state.task_choices.is_empty());
        let restored: State = serde_json::from_slice(&serde_json::to_vec(&e.state)?)?;
        assert!(restored.task_choices.is_empty());
        if !e.state.queue.is_empty() {
            finish_turn(
                &mut e.state,
                "Finished.".into(),
                Turn::default(),
                Some(dir.path()),
            )?;
        }
        e.command("Try in a new task", false)?;
        finish_turn(
            &mut e.state,
            lookup("filename:test"),
            Turn::default(),
            Some(dir.path()),
        )?;
        assert!(!e.state.requests[0].approved);
        Ok(())
    }

    #[test]
    fn grant_filename_lookup_never_runs_a_mixed_shell_command() {
        let call = |s: &str| Call::HostShell {
            shell: crate::host_shell::Shell::PowerShell,
            command: s.into(),
        };
        assert_eq!(
            filename_lookup(&call("Get-ChildItem -Recurse -Filter project.godot")).as_deref(),
            Some("filename:project.godot")
        );
        for text in [
            "Get-ChildItem -Filter x;echo",
            "Get-ChildItem -Filter $env:X",
            "Get-ChildItem -Filter x | Set-Content y",
        ] {
            assert!(filename_lookup(&call(text)).is_none());
        }
    }

    #[test]
    fn grant_one_final_review_and_stale_apply_never_writes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let project = dir.path().canonicalize()?;
        let mut e = fixture(&project);
        let chat = e.state.chat_id;
        e.state.thread.project = Some(project.clone());
        e.command("/trust model one low", false)?;
        e.command("Make changes", false)?;
        let copy = crate::workcopy::ensure(&crate::runtime::data_dir(), chat, &project)?;
        for name in ["a.txt", "b.txt"] {
            std::fs::write(copy.join(name), "edit")?;
        }
        e.state.thread.sandbox_changes = vec!["new a.txt".into(), "new b.txt".into()];
        finish_turn(
            &mut e.state,
            "The edits are ready.".into(),
            Turn::default(),
            Some(&project),
        )?;
        assert_eq!(e.state.requests.len(), 1);
        let p = &e.state.requests[0];
        assert!(!p.approved && p.preview.contains("a.txt") && p.preview.contains("b.txt"));
        std::fs::write(copy.join("a.txt"), "different")?;
        e.command(&format!("/approve {} once", p.id), false)?;
        assert!(!project.join("a.txt").exists() && !project.join("b.txt").exists());
        Ok(())
    }

    #[test]
    fn grant_scopes_cover_a_second_batch_but_never_deletions() -> Result<()> {
        let root = tempfile::tempdir()?;
        let project = root.path().to_owned();
        let copy = project.join("copy");
        std::fs::create_dir(&copy)?;
        for holder in [
            Holder::Session(project.clone()),
            Holder::Conversation(1),
            Holder::Project(project.clone()),
        ] {
            let mut s = fixture(&project).state;
            s.chat_id = 1;
            s.thread.project = Some(project.clone());
            s.tuning.entry("one".into()).or_default().trust_level = Some("full".into());
            offer_sandbox_apply(
                &mut s,
                1,
                project.clone(),
                copy.clone(),
                &[Change::Added("export_presets.cfg".into())],
                false,
            );
            let p = s.requests.pop().unwrap();
            assert!(!p.approved);
            s.grants.push(Grant {
                id: 7,
                holder: holder.clone(),
                risk: p.risk,
                scope: p.target,
                trust: p.trust,
                created: 1,
                access: None,
            });
            offer_sandbox_apply(
                &mut s,
                1,
                project.clone(),
                copy.clone(),
                &[Change::Added("debug_topology.py".into())],
                false,
            );
            assert!(s.requests.pop().unwrap().approved, "{holder:?}");
            offer_sandbox_apply(
                &mut s,
                1,
                project.clone(),
                copy.clone(),
                &[Change::Deleted("main.gd".into())],
                true,
            );
            assert!(!s.requests.pop().unwrap().approved);
            let restored: State = serde_json::from_slice(&serde_json::to_vec(&s)?)?;
            assert_eq!(
                restored.grants.is_empty(),
                matches!(holder, Holder::Session(_))
            );
            s.grants.clear();
            assert!(apply(&s, 1, &project, &copy).is_none());
        }
        Ok(())
    }

    #[test]
    fn grant_shell_matches_only_the_reviewed_command_and_scope() -> Result<()> {
        let root = tempfile::tempdir()?;
        let dir = root.path().to_owned();
        let mut s = fixture(&dir).state;
        offer_sandbox_apply(&mut s, 1, dir.clone(), dir.clone(), &[], false);
        let mut p = s.requests.pop().unwrap();
        p.call.call = Call::HostShell {
            shell: crate::host_shell::Shell::PowerShell,
            command: "Get-ChildItem -Filter project.godot".into(),
        };
        p.risk = Risk::Native;
        p.preview = "PowerShell on this device".into();
        s.grants.push(Grant {
            id: 7,
            holder: Holder::Conversation(1),
            risk: p.risk,
            scope: dir.clone(),
            trust: p.trust,
            created: 1,
            access: access(&p),
        });
        assert!(shell(&s, &p).is_some());
        p.chat = 2;
        assert!(shell(&s, &p).is_none());
        p.chat = 1;
        p.root = dir.join("other");
        assert!(shell(&s, &p).is_none());
        p.root = dir;
        assert!(shell(&s, &p).is_some());
        if let Call::HostShell { command, .. } = &mut p.call.call {
            command.push_str(" | Set-Content tmp");
        }
        assert!(shell(&s, &p).is_none());
        Ok(())
    }

    #[test]
    fn tool_budget_only_continues_distinct_successful_work() -> Result<()> {
        let root = tempfile::tempdir()?;
        for (hard, repeated) in [(false, false), (true, false), (false, true)] {
            let mut e = fixture(root.path());
            e.state.preferences.tool_steps.conversation = 1;
            e.state.preferences.tool_steps.pause_at_limit = hard;
            e.command("Check the files", false)?;
            let first = r#"{"name":"list","args":{"path":"."}}"#;
            let next = r#"{"name":"read","args":{"path":"a.txt"}}"#;
            finish_turn(
                &mut e.state,
                first.into(),
                Turn::default(),
                Some(root.path()),
            )?;
            e.dispatch_ready(false)?;
            assert_eq!(e.state.queue[0].steps, 1);
            e.state.thread.sandbox_changes = (0..5).map(|n| format!("edit-{n}")).collect();
            finish_turn(
                &mut e.state,
                if repeated { first } else { next }.into(),
                Turn::default(),
                Some(root.path()),
            )?;
            assert_eq!(e.state.requests.len(), usize::from(!hard && !repeated));
            assert_eq!(e.state.thread.sandbox_changes.len(), 5);
            assert!(
                e.state
                    .requests
                    .iter()
                    .all(|r| matches!(r.call.call, Call::Read { .. }))
            );
            assert_eq!(
                e.state.thread.turns[&1].run_id,
                e.state.thread.turns[&3].run_id
            );
        }
        Ok(())
    }
}
