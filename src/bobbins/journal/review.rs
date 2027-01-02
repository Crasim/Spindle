//! Tracked suggestions are based on the snapshot explicitly lent to the Bobbin.
//! Never replace that snapshot with a later, potentially private, editor buffer.
use super::{Change, Page, SIZE, valid_text};
use crate::{diff, notebook, tools::hash};
use anyhow::{Context, Result, ensure};
use std::{ops::Range, path::PathBuf};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Status {
    Clean,
    AlreadyApplied,
    Conflict,
    Manual,
}

pub(crate) struct Suggestion<'a> {
    pub line: usize,
    pub before: &'a str,
    pub after: &'a str,
    pub status: Status,
    base: Range<usize>,
    saved: Range<usize>,
    suggested: &'a str,
}

struct Edit<'a> {
    range: Range<usize>,
    replacement: &'a str,
}

// Keep line endings and byte offsets. Equal-length substitutions can be
// reviewed a line at a time, even when two changed lines are adjacent.
fn edits<'a>(base: &str, other: &'a str) -> Vec<Edit<'a>> {
    if base == other {
        return Vec::new();
    }
    let a: Vec<_> = base.split_inclusive('\n').collect();
    let b: Vec<_> = other.split_inclusive('\n').collect();
    let mut edits = Vec::new();
    let (mut start, mut end, mut new_start, mut new_end) = (0, 0, 0, 0);
    for line in diff::lines(&a, &b)
        .into_iter()
        .chain([diff::Line::Same("")])
    {
        match line {
            diff::Line::Removed(s) => end += s.len(),
            diff::Line::Added(s) => new_end += s.len(),
            diff::Line::Same(s) => {
                if end != start || new_end != new_start {
                    let old = &base[start..end];
                    let new = &other[new_start..new_end];
                    let old_lines = old.split_inclusive('\n');
                    let new_lines = new.split_inclusive('\n');
                    if old_lines.clone().count() == new_lines.clone().count() {
                        for (before, after) in old_lines.zip(new_lines) {
                            if before != after {
                                edits.push(Edit {
                                    range: start..start + before.len(),
                                    replacement: after,
                                });
                            }
                            start += before.len();
                        }
                    } else {
                        edits.push(Edit {
                            range: start..end,
                            replacement: new,
                        });
                    }
                }
                end += s.len();
                new_end += s.len();
                start = end;
                new_start = new_end;
            }
        }
    }
    edits
}

/// Trim shared text without splitting a Unicode scalar or double counting
/// common suffixes. Also used to emphasize the changed words in the UI.
pub(crate) fn changed_span(a: &str, b: &str) -> (Range<usize>, Range<usize>) {
    let prefix = a
        .chars()
        .zip(b.chars())
        .take_while(|(x, y)| x == y)
        .map(|(x, _)| x.len_utf8())
        .sum::<usize>();
    let suffix = a[prefix..]
        .chars()
        .rev()
        .zip(b[prefix..].chars().rev())
        .take_while(|(x, y)| x == y)
        .map(|(x, _)| x.len_utf8())
        .sum::<usize>();
    (prefix..a.len() - suffix, prefix..b.len() - suffix)
}

fn earlier(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.end <= b.start && a != b
}

pub(crate) fn plan<'a>(base: &'a str, proposed: &'a str, saved: &'a str) -> Vec<Suggestion<'a>> {
    let local = edits(base, saved);
    let mut ahead = local.iter().peekable();
    let mut delta: isize = 0;
    let mut result = Vec::new();
    let mut line = 1;
    let mut last = 0;
    for edit in edits(base, proposed) {
        let range = edit.range;
        line += base[last..range.start]
            .bytes()
            .filter(|&b| b == b'\n')
            .count();
        last = range.start;
        while let Some(other) = ahead.next_if(|x| earlier(&x.range, &range)) {
            delta += other.replacement.len() as isize - other.range.len() as isize;
        }
        let mut at = range.start.saturating_add_signed(delta);
        let mut before = &base[range.clone()];
        let mut after = edit.replacement;
        let mut status = Status::Clean;
        if let Some(other) = ahead.peek().filter(|x| !earlier(&range, &x.range)) {
            if other.range != range {
                // A differently sized overlapping edit may include unrelated
                // owner text. There is no safe automatic replacement range.
                status = Status::Manual;
            } else if other.replacement == after {
                status = Status::AlreadyApplied;
                before = other.replacement;
            } else if range.is_empty() {
                // Two insertions at the same boundary have no implied order.
                status = Status::Manual;
            } else {
                let (theirs, replacement) = changed_span(before, after);
                let (mine, current) = changed_span(before, other.replacement);
                if mine.end < theirs.start || theirs.end < mine.start {
                    // Independent edits to a single line can be merged too.
                    let offset = if earlier(&mine, &theirs) {
                        current.len() as isize - mine.len() as isize
                    } else {
                        0
                    };
                    at += theirs.start.saturating_add_signed(offset);
                    before = &before[theirs];
                    after = &after[replacement];
                } else {
                    status = Status::Conflict;
                    before = other.replacement;
                }
            }
        }
        result.push(Suggestion {
            line,
            before,
            after,
            status,
            base: range,
            saved: at..at + before.len(),
            suggested: edit.replacement,
        });
    }
    result
}

impl Page {
    pub(super) fn merge(
        &mut self,
        proposal: &str,
        selected: Option<&[usize]>,
        saved_hash: Option<&str>,
        root: impl FnOnce() -> Result<PathBuf>,
    ) -> Result<String> {
        let change = self
            .suggestion
            .as_ref()
            .filter(|s| s.id == proposal)
            .context("Review the current suggestion first.")?;
        let source = self
            .source
            .as_ref()
            .map(|path| -> Result<_> {
                let dir = root()?;
                notebook::tool_path(&dir, path)?;
                let saved = notebook::read(&dir, path)?;
                Ok((dir, path, saved))
            })
            .transpose()?;
        let saved = source
            .as_ref()
            .map_or(self.text.as_str(), |(_, _, s)| s.as_str());
        ensure!(
            saved_hash.is_none_or(|h| h == hash(saved.as_bytes())),
            "Your note changed again. Refresh Notes and review the latest changes."
        );
        let base = self.review_base(change);
        let items = plan(base, &change.text, saved);
        let mut chosen = vec![selected.is_none(); items.len()];
        for &i in selected.unwrap_or_default() {
            ensure!(i < items.len() && !chosen[i], "Review the latest changes.");
            chosen[i] = true;
        }
        let count = chosen.iter().filter(|&&yes| yes).count();
        ensure!(count > 0, "Select at least one change to merge.");
        let mut merged = saved.to_owned();
        let mut snapshot = base.to_owned();
        for (item, _) in items.iter().zip(&chosen).rev().filter(|(_, yes)| **yes) {
            ensure!(
                item.status != Status::Manual
                    && (item.status != Status::Conflict || saved_hash.is_some()),
                "You edited the same passage. Open Notes to compare the changes."
            );
            ensure!(
                saved.get(item.saved.clone()) == Some(item.before),
                "The note changed. Review the latest version."
            );
            merged.replace_range(item.saved.clone(), item.after);
            snapshot.replace_range(item.base.clone(), item.suggested);
        }
        ensure!(
            valid_text(&snapshot, SIZE, true)
                && !merged.trim().is_empty()
                && (source.is_some() || valid_text(&merged, SIZE, true)),
            "This selection leaves an empty or oversized snapshot. Choose a different combination."
        );
        let remaining = if snapshot == change.text {
            None
        } else {
            Some(Change {
                id: super::super::id()?,
                previous: source.is_none().then(|| snapshot.clone()),
                ..change.clone()
            })
        };
        if let Some((dir, path, current)) = &source
            && merged != *current
        {
            // Existing Notes save path checks the disk copy again and records history.
            notebook::save(dir, path, current, &merged)?;
        }
        self.text = if source.is_some() { snapshot } else { merged };
        self.updated = crate::automation::now();
        self.suggestion = remaining;
        Ok(if self.suggestion.is_some() {
            "Selected changes merged. Other suggestions are still pending."
        } else {
            "Changes merged."
        }
        .into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pending(base: &str, proposed: &str) -> Page {
        Page {
            title: "Directions".into(),
            text: base.into(),
            source: Some("Directions.md".into()),
            suggestion: Some(Change {
                id: "first".into(),
                chat: 5,
                text: proposed.into(),
                previous: None,
            }),
            updated: 0,
        }
    }

    #[test]
    fn selective_merges_keep_unshared_owner_edits_out_of_the_snapshot() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = || Ok(dir.path().to_owned());
        let file = dir.path().join("Directions.md");
        let mut page = pending("Sail east\r\nPier 5\r\n", "Sail west\r\nPier 9\r\n");
        let saved = "Private\r\nSail east\r\nPier 5\r\n";
        std::fs::write(&file, saved)?;
        assert!(page.merge("first", Some(&[0, 0]), None, root).is_err());
        assert!(page.merge("first", Some(&[2]), None, root).is_err());
        page.merge("first", Some(&[1]), None, root)?;
        assert_eq!(
            std::fs::read_to_string(&file)?,
            "Private\r\nSail east\r\nPier 9\r\n"
        );
        assert_eq!(page.text, "Sail east\r\nPier 9\r\n");
        assert!(page.merge("first", None, None, root).is_err());
        let mut page: Page = serde_json::from_slice(&serde_json::to_vec(&page)?)?;
        let next = page.suggestion.as_ref().unwrap().id.clone();
        page.merge(&next, Some(&[0]), None, root)?;
        assert_eq!(
            std::fs::read_to_string(file)?,
            "Private\r\nSail west\r\nPier 9\r\n"
        );
        assert_eq!(page.text, "Sail west\r\nPier 9\r\n");
        assert!(page.suggestion.is_none());
        Ok(())
    }

    #[test]
    fn same_line_changes_merge_only_when_independent_or_explicitly_reviewed() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = || Ok(dir.path().to_owned());
        let file = dir.path().join("Directions.md");
        let mut page = pending("🌊 blue boat", "🌊 gold boat");
        std::fs::write(&file, "🌊 blue yacht")?;
        page.merge("first", None, None, root)?;
        assert_eq!(std::fs::read_to_string(&file)?, "🌊 gold yacht");
        assert_eq!(page.text, "🌊 gold boat");
        let mut page = pending("🌊 blue boat", "🌊 gold boat");
        std::fs::write(&file, "🌊 red boat")?;
        let original = hash("🌊 red boat".as_bytes());
        assert!(page.merge("first", Some(&[0]), None, root).is_err());
        std::fs::write(&file, "🌊 pink boat")?;
        assert!(
            page.merge("first", Some(&[0]), Some(&original), root)
                .is_err()
        );
        assert_eq!(std::fs::read_to_string(&file)?, "🌊 pink boat");
        page.merge(
            "first",
            Some(&[0]),
            Some(&hash("🌊 pink boat".as_bytes())),
            root,
        )?;
        assert_eq!(std::fs::read_to_string(file)?, "🌊 gold boat");
        Ok(())
    }

    #[test]
    fn turn_insertions_deletions_and_unicode_into_exact_edits() {
        for (a, b) in [
            ("a\nb\nc\n", "a\nnew\nb\n"),
            ("α\nβ\n", "🙂\nα\nβ\nmore\n"),
            ("one\ntwo", "one\n"),
            ("one\n", "one"),
            ("a\nb\nc\n", "foo\ntwo\nthree\n"),
        ] {
            let mut copy = a.to_owned();
            for hunk in plan(a, b, a).iter().rev() {
                assert_eq!(hunk.status, Status::Clean);
                copy.replace_range(hunk.saved.clone(), hunk.after);
            }
            assert_eq!(copy, b);
            assert!(
                plan(a, b, b)
                    .iter()
                    .all(|h| h.status == Status::AlreadyApplied)
            );
        }
        assert_eq!(plan("a\n", "x\na\n", "y\na\n")[0].status, Status::Manual);
        assert_eq!(plan("red", "blue", "redder")[0].status, Status::Conflict);
    }
}
