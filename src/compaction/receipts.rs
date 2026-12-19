//! Temporary request projections. The original recorded message stays available
//! through its shared handle in the inspector. No transcript rows are edited.
use super::*;
use std::collections::{BTreeMap, HashMap};

pub(super) type Shortened = BTreeMap<usize, Reduction>;
pub(super) struct Reduction {
    pub text: String,
    pub report: Receipt,
}
pub(crate) struct Receipt {
    pub row: usize,
    pub kind: String,
    pub saved: u64,
    pub repeated: bool,
    pub original: Message,
}

fn cost(text: &str) -> u64 {
    (text.len() as u64).div_ceil(generation::TEXT_BYTES_PER_TOKEN)
}

pub(super) fn project(
    thread: &ThreadInfo,
    history: &crate::state::History,
    end: usize,
    gate: u64,
) -> Shortened {
    let mut out = Shortened::new();
    if thread.tool_results.is_empty() || end == 0 {
        return out;
    }
    let covered = thread
        .summary
        .as_ref()
        .filter(|s| s.covered <= end && s.covered % 2 == 0)
        .map_or(0, |s| s.covered);
    let mut latest = HashMap::new();
    // Bound the scan, even for old imports with millions of rows. Don't pull
    // old message bodies in just to decide whether a tool is eligible.
    let mut inspected = 0;
    for &row in thread.tool_results.range(covered..end).rev().take(256) {
        // The page index knows the body size. Skip tiny results and stop at
        // the scan budget before faulting in a turn or a large output.
        let size = history[row].body_len();
        if size < 768 {
            continue;
        }
        if inspected + size > 8 * 1024 * 1024 {
            break;
        }
        inspected += size;
        let Some(turn) = row.checked_sub(1).and_then(|i| thread.turns.get(&i)) else {
            continue;
        };
        if turn.read_span.is_some() || turn.failed || turn.verification.is_some() {
            continue;
        }
        let Some(kind) = turn
            .call
            .as_deref()
            .and_then(|s| s.strip_prefix(r#"{"name":""#))
            .and_then(|s| s.split_once('"'))
            .map(|(s, _)| s)
        else {
            continue;
        };
        if !matches!(
            kind,
            "host_shell"
                | "shell"
                | "run"
                | "search"
                | "list"
                | "web_search"
                | "web_open"
                | "browser_tab"
                | "search_notes"
        ) {
            continue;
        }
        let m = &history[row];
        let text = m.content.as_str();
        if m.role != "user" || !m.images.is_empty() || text.contains("\nCorrection: ") {
            continue;
        }
        let (head, body) = text
            .split_once('\n')
            .filter(|(h, _)| h.starts_with("Tool result ") && h.len() <= 256)
            .unwrap_or(("", text));
        let duplicate = latest.get(&(kind, body)).copied();
        let short = if let Some(index) = duplicate {
            out.remove(&index);
            format!(
                "{head}\n[Same {kind} output as transcript row {}. The later copy follows.]",
                index + 1
            )
        } else {
            latest.insert((kind, body), row);
            // Keep unique results verbatim unless one older body alone uses a
            // material fraction of the context and newer work has intervened.
            if body.len() < 12_288 || cost(body) < gate / 5 || end - row < 8 {
                continue;
            }
            let begin = body.floor_char_boundary(1536);
            let tail = body.ceil_char_boundary(body.len() - 1536);
            format!(
                "{head}\n{}\n[Older {kind} output shortened. Full text in transcript row {}.]\n{}",
                &body[..begin],
                row + 1,
                &body[tail..]
            )
        };
        let saved = cost(text).saturating_sub(cost(&short));
        if saved > 0 {
            out.insert(
                row,
                Reduction {
                    text: short,
                    report: Receipt {
                        row,
                        kind: kind.into(),
                        saved,
                        repeated: duplicate.is_some(),
                        original: m.clone(),
                    },
                },
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn add_output(state: &mut State, kind: &str, text: &str) {
        let row = state.history.len();
        state.thread.turns.entry(row - 1).or_default().call =
            Some(format!(r#"{{"name":"{kind}","args":{{}}}}"#));
        state.thread.tool_results.insert(row);
        state.history.extend([
            Message::new("user", format!("Tool result {row} · {kind}\n{text}")),
            Message::new("assistant", "Checked"),
        ]);
    }

    #[test]
    fn repeated_outputs_are_shortened_before_summarizing_a_goal() -> Result<()> {
        let mut s = State::default();
        s.history.extend([
            Message::new("user", "Keep the original goal"),
            Message::new("assistant", "Checking"),
        ]);
        let body = "diagnostic line 界\n".repeat(290);
        for _ in 0..6 {
            add_output(&mut s, "host_shell", &body);
        }
        let mut request = vec![
            Message::new("system", "Policy"),
            Message::new("user", "What next?"),
        ];
        let raw = generation::token_sum(s.history.iter());
        let projection = s.add_chat_history(0, 12_000, &mut request, false, &[], None)?;
        let captured = PromptSnapshot::capture(1, 1, "one", Some(12_000), &request);
        assert_eq!(projection.shortened.len(), 5);
        assert!(captured.tokens * 2 < raw);
        assert!(s.thread.summary.is_none());
        assert_eq!(request[1].content, "Keep the original goal");
        assert_eq!(
            request.iter().filter(|m| m.content.contains(&body)).count(),
            1
        );
        for item in &projection.shortened {
            assert_eq!(s.history[item.row].content, item.original.content);
            assert!(item.original.content.contains(&body));
        }
        let mut replay = vec![
            Message::new("system", "Policy"),
            Message::new("user", "What next?"),
        ];
        s.add_chat_history(0, 12_000, &mut replay, false, &[], None)?;
        assert_eq!(request, replay);
        println!(
            "Noisy thread · {raw} original history tokens · {} captured request tokens · {} estimated tokens removed",
            captured.tokens,
            projection.shortened.iter().map(|r| r.saved).sum::<u64>()
        );
        Ok(())
    }

    #[test]
    fn active_tool_pairs_corrections_and_distinct_tools_stay_intact() -> Result<()> {
        let mut s = State::default();
        s.history.extend([
            Message::new("user", "Current goal"),
            Message::new("assistant", "Reading"),
        ]);
        let text = "result".repeat(250);
        add_output(&mut s, "web_open", &text);
        add_output(&mut s, "web_open", &text);
        add_output(&mut s, "search", &text);
        add_output(
            &mut s,
            "web_open",
            &format!("{text}\nCorrection: keep this"),
        );
        let mut request = vec![
            Message::new("system", "Policy"),
            Message::new("user", "Current result"),
        ];
        let projection = s.add_chat_history(0, 32_000, &mut request, true, &[], None)?;
        assert!(projection.shortened.is_empty());
        assert_eq!(
            request.iter().filter(|m| m.content.contains(&text)).count(),
            4
        );
        let projected = project(&s.thread, &s.history, s.history.len(), 32_000);
        assert_eq!(projected.len(), 1);
        assert!(projected.contains_key(&2));
        Ok(())
    }
}
