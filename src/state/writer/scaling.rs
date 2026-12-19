//! No real workspace or provider is used. Keep identical across both builds.
use crate::ollama::Message;
use crate::state::{State, Store, ToolNote, Turn};
use anyhow::Result;
use std::{hint::black_box, time::Instant};

fn add_exchange(state: &mut State) {
    let index = state.history.len();
    let call = index % 8 != 6;
    if index % 8 != 0 {
        state.thread.tool_results.insert(index);
    }
    state.history.push(Message::new(
        "user",
        format!("row {index} {}", "abcdefgh".repeat(96)),
    ));
    state.history.push(Message::new(
        "assistant",
        if call { "" } else { "Summary of the work." },
    ));
    state.thread.turns.insert(
        index + 1,
        Turn {
            model: "fixture".into(),
            tool: call.then(|| ToolNote {
                summary: "Read file".into(),
                status: "Done".into(),
            }),
            ..Default::default()
        },
    );
}
fn median(mut samples: Vec<f64>) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}
fn us(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e6
}

#[test]
#[ignore = "Local encrypted storage benchmark on an isolated temporary workspace"]
fn long_thread_disk() -> Result<()> {
    for count in [1_024, 20_000, 65_536] {
        let dir = tempfile::tempdir()?;
        let (store, mut state) = Store::open_directory(dir.path())?;
        for _ in 0..count / 2 {
            add_exchange(&mut state);
        }
        let t = Instant::now();
        store.save(&state)?;
        let initial = us(t);
        drop((store, state));
        let mut opens = vec![];
        let mut jumps = vec![];
        let mut appends = vec![];
        let mut same = vec![];
        let mut metadata = vec![];
        for n in 0..7 {
            let t = Instant::now();
            let (store, mut state) = Store::open_directory(dir.path())?;
            assert_eq!(state.history.len(), count + 2 * n);
            black_box(&state.history.last().unwrap().content);
            black_box(
                &state
                    .thread
                    .turns
                    .get(&(state.history.len() - 1))
                    .unwrap()
                    .model,
            );
            opens.push(us(t));
            let row = n * 64;
            let t = Instant::now();
            assert!(
                state.history[row]
                    .content
                    .starts_with(&format!("row {row} "))
            );
            assert_eq!(state.thread.turns.get(&(row + 1)).unwrap().model, "fixture");
            jumps.push(us(t));
            let t = Instant::now();
            store.save(&state)?;
            same.push(us(t));
            state.serial += 1;
            let t = Instant::now();
            store.save(&state)?;
            metadata.push(us(t));
            let t = Instant::now();
            add_exchange(&mut state);
            store.save(&state)?;
            appends.push(us(t));
        }
        let (_store, last) = Store::open_directory(dir.path())?;
        assert_eq!(last.history.len(), count + 14);
        println!(
            "rows={count} initial_us={initial:.2} reopen_us={:.2} jump_us={:.2} same_us={:.2} metadata_us={:.2} append_save_us={:.2}",
            median(opens),
            median(jumps),
            median(same),
            median(metadata),
            median(appends)
        );
    }
    Ok(())
}
