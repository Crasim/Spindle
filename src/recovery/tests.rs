use super::*;
use crate::ollama::Message;
fn setup() -> Result<(tempfile::TempDir, State, PathBuf)> {
    let tmp = tempfile::tempdir()?;
    let project =
        crate::projects::create_described(&tmp.path().join("sample"), "Example", "")?.path;
    let mut s = State::default();
    s.chat_id = 7;
    s.serial = 7;
    s.thread.project = Some(project.clone());
    let file = project.join("notes.txt");
    fs::write(&file, "first\n")?;
    let copy = workcopy::ensure(tmp.path(), 7, &project)?;
    for (row, text) in [(1, "second\n"), (3, "third\n")] {
        s.history.push(Message::new("user", "write notes"));
        s.history.push(Message::new("assistant", "done"));
        fs::write(copy.join("notes.txt"), text)?;
        let cp = tmp.path().join(format!("checkpoints/7-{row}"));
        let note = workcopy::apply_approved(&copy, None, &cp)?;
        s.thread.turns.entry(row).or_default().applied = Some(note);
    }
    Ok((tmp, s, file))
}
#[test]
fn restores_both_and_keeps_original() -> Result<()> {
    let (dir, mut s, file) = setup()?;
    let p = build(&s, 2, Mode::Both, dir.path())?;
    assert!(p.diffs[0].contains("second"));
    assert_eq!(fs::read_to_string(&file)?, "third\n");
    apply_at(&mut s, dir.path(), p.ticket, dir.path())?;
    assert_eq!(fs::read_to_string(file)?, "second\n");
    assert_eq!(s.history.len(), 2);
    assert_eq!(s.chats[&7].history.len(), 4);
    assert_eq!(s.thread.forked_from, Some((7, 2)));
    Ok(())
}
#[test]
fn collapsed_file_recovery_and_cancel() -> Result<()> {
    let (dir, mut s, file) = setup()?;
    drop(build(&s, 0, Mode::Files, dir.path())?);
    assert_eq!(fs::read_to_string(&file)?, "third\n");
    let p = build(&s, 0, Mode::Files, dir.path())?;
    assert_eq!(p.diffs.len(), 1);
    apply_at(&mut s, dir.path(), p.ticket, dir.path())?;
    assert_eq!(fs::read_to_string(file)?, "first\n");
    assert_eq!((s.chat_id, s.history.len()), (7, 4));
    Ok(())
}
#[test]
fn changed_branch_external_write_and_missing_snapshot_fail_closed() -> Result<()> {
    let (dir, mut s, file) = setup()?;
    let p = build(&s, 0, Mode::Both, dir.path())?;
    s.chat_id = 8;
    assert!(apply_at(&mut s, dir.path(), p.ticket, dir.path()).is_err());
    s.chat_id = 7;
    let p = build(&s, 0, Mode::Both, dir.path())?;
    fs::write(&file, "external")?;
    assert!(apply_at(&mut s, dir.path(), p.ticket, dir.path()).is_err());
    fs::write(&file, "third\n")?;
    fs::remove_file(dir.path().join("checkpoints/7-1/checkpoint.json"))?;
    assert!(build(&s, 0, Mode::Both, dir.path()).is_err());
    let p = build(&s, 2, Mode::Conversation, dir.path())?;
    apply_at(&mut s, dir.path(), p.ticket, dir.path())?;
    assert_eq!(s.history.len(), 2);
    assert_eq!(fs::read_to_string(file)?, "third\n");
    Ok(())
}
