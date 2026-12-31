use super::*;
use serde_json::json;

#[test]
fn open_webui_folder_ids_survive_mixed_exports_and_utf16() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("絵本.json");
    let chat = |id: &str, folder: Option<&str>| {
        json!({
            "id":id, "folder_id":folder, "title":id, "chat":{"messages":[
                {"role":"user","content":"A🫠𝄞字"}, {"role":"assistant","content":"☀️e\u{301}"}
            ]}
        })
    };
    let rows = json!([
        chat("1", Some("../../bad")),
        chat("2", Some("b")),
        chat("3", Some("../../bad")),
        chat("4", None)
    ]);
    for le in [true, false] {
        let mut buf = Vec::new();
        for word in format!("\u{feff}{rows}").encode_utf16() {
            buf.extend(if le {
                word.to_le_bytes()
            } else {
                word.to_be_bytes()
            });
        }
        fs::write(&path, buf)?;
        let book = Arc::new(inspect(&[("open-webui".into(), path.clone())], false)?);
        assert_eq!(book.groups.len(), 3);
        assert_eq!(book.groups[0].name, "絵本");
        assert_eq!(book.groups[0].chats.len(), 2);
        assert!(book.groups.iter().all(|g| g.folder.is_empty()));
        assert_eq!(book.groups[1].chats[0].title, "2");
        assert_eq!(book.groups[2].chats[0].title, "4");
        let folder = dir.path().join(if le { "le" } else { "be" });
        let ready = Plan {
            book,
            groups: vec![0],
            notes: vec![],
            name: "絵本".into(),
            folder: folder.clone(),
            existing: false,
            files: Files::default(),
        }
        .prepare()?;
        let mut state = State::default();
        attach(&mut state, ready)?;
        assert_eq!(state.chats.len(), 2);
        for chat in state.chats.values() {
            assert_eq!(chat.thread.project, Some(folder.canonicalize()?));
            assert_eq!(chat.history[0].content, "A🫠𝄞字");
            assert_eq!(chat.history[1].content, "☀️e\u{301}");
        }
    }
    Ok(())
}

#[test]
fn desktop_reader_uses_embedded_scanner_and_cross_machine_paths() -> Result<()> {
    if interpreter().is_none() {
        return Ok(());
    }
    let home = tempfile::tempdir()?;
    let codex = home.path().join("codex/sessions");
    fs::create_dir_all(&codex)?;
    fs::write(
        codex.join("fixture.jsonl"),
        concat!(
            "{\"type\":\"session_meta\",\"payload\":{\"id\":\"fixture\",\"cwd\":\"/srv/Field\"}}\n",
            "{\"type\":\"event_msg\",\"payload\":{\"type\":\"user_message\",\"message\":\"Review\"}}\n"
        ),
    )?;
    let opencode = home.path().join("opencode.json");
    fs::write(
        &opencode,
        serde_json::to_vec(&json!({
            "info":{"id":"fixture","directory":"/srv/Field"},
            "messages":[{"info":{"role":"user"},"parts":[{"type":"text","text":"Follow up"}]}]
        }))?,
    )?;
    let book = inspect(
        &[
            ("codex".into(), home.path().join("codex")),
            ("opencode".into(), opencode),
        ],
        false,
    )?;
    assert_eq!(book.groups.len(), 1);
    assert_eq!(book.groups[0].name, "Field");
    assert_eq!(book.groups[0].chats.len(), 2);
    assert_eq!(book.groups[0].chats[0].origin, "codex:fixture");
    Ok(())
}

fn fixture() -> serde_json::Value {
    json!({"format":"spindle-harness","version":1,"groups":[
        {"name":"Paper","folder":"Z:/old/Paper","chats":[
            {"origin":"codex:first","title":"Plan","model":"external","messages":[{"role":"user","content":"Outline"}],
             "usage":{"input":10,"seconds":9}},
            {"origin":"hermes:second","title":"Edit","archived":true,"messages":[{"role":"user","content":"Check it"}]}]}],
        "notes":[{"name":"../../.spindle/project.json","text":"Untrusted reference"}]})
}

#[test]
fn whole_project_replay_and_optional_collection() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("first");
    let other = temp.path().join("second");
    let dest = temp.path().join("standard").join("Paper");
    for root in [&source, &other] {
        fs::create_dir_all(root.join("docs"))?;
        fs::write(root.join("README"), "identical")?;
    }
    fs::write(source.join("docs/plan.md"), "one")?;
    fs::write(other.join("docs/plan.md"), "two")?;
    fs::write(source.join("vault.KDBX"), "fake database")?;
    fs::write(other.join(".env.local"), "excluded")?;
    let snapshot = temp.path().join("portable.json");
    fs::write(&snapshot, serde_json::to_vec(&fixture())?)?;
    let book = Arc::new(inspect(&[("transfer".into(), snapshot)], false)?);
    let plan = |files, existing| Plan {
        book: book.clone(),
        name: "Paper".into(),
        folder: dest.clone(),
        groups: vec![0],
        notes: if existing { vec![0] } else { vec![] },
        existing,
        files,
    };
    assert!(!dest.exists());
    let mut state = State {
        model: "my-local-model".into(),
        ..Default::default()
    };
    let ready = plan(Files::default(), false).prepare()?;
    assert!(!dest.join("README").exists() && !dest.join("Imported references").exists());
    let command = issue(ready)?;
    let token = command.split_whitespace().last().unwrap();
    assert!(receive(&mut state, "unapproved").is_err());
    receive(&mut state, token)?;
    assert!(receive(&mut state, token).is_err());
    assert_eq!(state.chats.len(), 2);
    for chat in state.chats.values() {
        assert_eq!(
            chat.thread.project.as_deref(),
            Some(dest.canonicalize()?.as_path())
        );
        assert_eq!(chat.thread.model, "my-local-model");
        assert!(chat.thread.chat_permits.is_empty() && chat.thread.turns.is_empty());
    }
    assert_eq!(
        state.chats[&1]
            .thread
            .imported_usage
            .as_ref()
            .unwrap()
            .input,
        Some(10)
    );
    assert!(state.chats[&2].thread.archived);
    state.chats.get_mut(&1).unwrap().thread.title = "Local edit".into();
    let roots = [source.clone(), other.clone()];
    for pass in 0..2 {
        let files = Files::inspect(&roots)?;
        assert_eq!(files.skipped, 2);
        let ready = plan(files, true).prepare()?;
        assert_eq!(ready.written, if pass == 0 { 4 } else { 0 });
        attach(&mut state, ready)?;
        assert_eq!(state.chats.len(), 2);
        assert_eq!(state.chats[&1].thread.title, "Local edit");
    }
    assert_eq!(fs::read_to_string(dest.join("docs/plan.md"))?, "one");
    assert_eq!(
        fs::read_to_string(dest.join("docs/plan (import 2).md"))?,
        "two"
    );
    assert_eq!(fs::read_to_string(other.join("docs/plan.md"))?, "two");
    assert!(!dest.join("vault.KDBX").exists() && !dest.join(".env.local").exists());
    assert!(!source.join(".spindle").exists());
    assert!(projects::existing(&dest)?.unwrap().instructions.is_empty());
    Ok(())
}

#[test]
fn reject_untrusted_roles_versions_and_changed_files() -> Result<()> {
    let mut value = fixture();
    value["version"] = json!(2);
    assert!(parse(&serde_json::to_vec(&value)?).is_err());
    value["version"] = json!(1);
    value["groups"][0]["chats"][0]["messages"][0]["role"] = json!("system");
    assert!(parse(&serde_json::to_vec(&value)?).is_err());
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path().join("old");
    let target = tmp.path().join("new");
    fs::create_dir(&dir)?;
    fs::create_dir(&target)?;
    fs::write(dir.join("a"), "test")?;
    let files = Files::inspect(std::slice::from_ref(&dir))?;
    assert!(files.check_destination(&dir.join("nested")).is_err());
    fs::write(dir.join("a"), "edit")?;
    assert!(files.copy_into(&target.canonicalize()?).is_err());
    assert!(!target.join("a").exists());
    Ok(())
}
