use super::*;
use crate::state::{History, ToolResults, Turn, Turns};

fn message(i: usize) -> Message {
    Message::new("user", i.to_string())
}

#[test]
fn append_edit_and_truncate_detach_only_touched_pages() {
    for len in [0, 1, ROWS - 1, ROWS, ROWS + 1, 2 * ROWS - 1, 4 * ROWS] {
        let original: History = (0..len).map(message).collect();
        let mut edited = original.clone();
        edited.extend([message(len), message(len + 1)]);
        assert_eq!(edited.unchanged_before(&original), len);
        assert_eq!(edited.common_prefix(&original, 0), len);
        for (i, (a, b)) in original.pages.iter().zip(&edited.pages).enumerate() {
            assert_eq!(Arc::ptr_eq(a, b), i < len / ROWS);
        }
        assert_eq!(edited.iter().rev().nth(1), Some(&message(len)));
        edited[0].content.clear();
        if len > 0 {
            assert_eq!(original[0].content, "0");
            assert_eq!(edited.common_prefix(&original, 0), 0);
        }
        let snapshot = edited.clone();
        edited.truncate(len);
        edited.push(message(99));
        assert_eq!(snapshot.len(), len + 2);
        assert_eq!(edited.last(), Some(&message(99)));
        assert_eq!(edited.common_prefix(&snapshot, 0), len);
        assert_eq!(
            edited.clone().into_iter().collect::<Vec<_>>(),
            edited.to_vec()
        );
    }
}

#[test]
fn forward_and_reverse_seeks_preserve_exact_length_at_page_edges() {
    let rows: History = (0..3 * ROWS + 1).map(message).collect();
    let mut iter = rows.iter();
    assert_eq!(iter.nth(ROWS), Some(&message(ROWS)));
    assert_eq!(iter.nth_back(ROWS - 1), Some(&message(2 * ROWS + 1)));
    assert_eq!(iter.len(), ROWS);
    assert_eq!(iter.next(), Some(&message(ROWS + 1)));
    assert_eq!(iter.next_back(), Some(&message(2 * ROWS)));
    assert!(iter.nth(usize::MAX).is_none());
    assert_eq!(iter.len(), 0);
    let map: RowMap<_> = [(1, 2), (SPAN, 7), (0, 8), (1, 9)].into_iter().collect();
    assert_eq!(
        map.into_iter().collect::<Vec<_>>(),
        [(0, 8), (1, 9), (SPAN, 7)]
    );
}

#[test]
fn metadata_ranges_stay_ordered_across_sparse_blocks_and_forks() {
    let keys = [0, SPAN - 1, SPAN, SPAN + 1, 4 * SPAN, usize::MAX];
    let mut turns = Turns::default();
    for i in keys {
        turns.insert(i, Turn::default());
    }
    let mut results: ToolResults = keys.into_iter().rev().collect();
    let prior = turns.clone();
    let old = results.clone();
    turns.entry(SPAN + 2).or_default().model = "new".into();
    results.remove(&SPAN);
    fn shared<V>(a: &RowMap<V>, b: &RowMap<V>, page: usize) -> bool {
        Arc::ptr_eq(&a.0[&page], &b.0[&page])
    }
    assert!(shared(&turns, &prior, 0));
    assert!(!shared(&turns, &prior, 1));
    assert!(shared(&results.0.as_ref().0, &old.0.as_ref().0, 0));
    assert!(!shared(&results.0.as_ref().0, &old.0.as_ref().0, 1));
    assert_eq!(
        results
            .range(SPAN - 1..=SPAN + 1)
            .rev()
            .copied()
            .collect::<Vec<_>>(),
        [SPAN + 1, SPAN - 1]
    );
    for (&i, t) in turns.range_mut(SPAN - 1..=SPAN) {
        t.model = i.to_string();
    }
    assert_eq!(turns[&SPAN].model, SPAN.to_string());
    assert!(prior[&SPAN].model.is_empty());
    assert_eq!(turns.last_key_value().unwrap().0, &usize::MAX);
    assert!(turns.range(..0).next().is_none());
    turns.retain(|&i, _| i < SPAN);
    assert_eq!(turns.keys().copied().collect::<Vec<_>>(), [0, SPAN - 1]);
    assert!(old.contains(&SPAN));
}

#[test]
fn legacy_flat_arrays_maps_and_prefixes_round_trip() {
    let rows: Vec<_> = (0..SPAN + 1).map(message).collect();
    let flat = serde_json::to_string(&rows).unwrap();
    let mut history: History = serde_json::from_str(&flat).unwrap();
    assert_eq!(serde_json::to_string(&history).unwrap(), flat);
    let original = history.clone();
    history[ROWS + 1].content.push('!');
    assert_eq!(history.common_prefix(&original, ROWS - 1), ROWS + 1);
    let map = BTreeMap::from([(0, Turn::default()), (SPAN, Turn::default())]);
    let turns: Turns = serde_json::from_str(&serde_json::to_string(&map).unwrap()).unwrap();
    assert_eq!(
        serde_json::to_value(turns).unwrap(),
        serde_json::to_value(map).unwrap()
    );
    let markers: ToolResults = serde_json::from_str("[512,0,512,255]").unwrap();
    assert_eq!(serde_json::to_string(&markers).unwrap(), "[0,255,512]");
}
