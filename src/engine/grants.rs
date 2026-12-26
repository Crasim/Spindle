//! Session and conversation permissions for actions outside the working copy.
use super::*;
use crate::policy::{Grant, Holder, Risk};
use crate::tools::Call;

pub(super) fn access(p: &Pending) -> Option<String> {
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
    let level = crate::trust::effective(state, model, chat, None).0;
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
