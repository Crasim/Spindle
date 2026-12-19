//! Disposable, in-memory message index. Each block maps hashed byte trigrams
//! to the 64 rows that might contain them. Verify every candidate against the
//! actual text, so hash collisions cannot introduce incorrect search results.
use super::*;
use crate::state::pages::MessageScan;
use crate::state::{History, ToolResults};
use std::sync::mpsc;

const ROWS: usize = 64;
const BINS: usize = 1024;
struct Block {
    rows: u64,
    posts: Box<[u64; BINS]>,
}

fn grams(s: &str) -> impl Iterator<Item = usize> + '_ {
    s.as_bytes().windows(3).map(|g| {
        let x = u32::from_le_bytes([g[0], g[1], g[2], 0]);
        (x.wrapping_mul(0x9e3779b1) >> (32 - BINS.trailing_zeros())) as usize
    })
}

pub(super) struct Needle {
    pub text: String,
    bins: Vec<usize>,
}

impl Needle {
    pub fn new(q: &str) -> Self {
        let text = q.trim().to_lowercase();
        let mut bins: Vec<_> = grams(&text).take(128).collect();
        bins.sort_unstable();
        bins.dedup();
        Self { text, bins }
    }
}

#[derive(Clone)]
pub(super) struct Index {
    history: History,
    tools: ToolResults,
    blocks: Vec<Arc<Block>>,
}
impl Index {
    fn current(&self, state: &State, id: u64) -> bool {
        state.thread_data(id).is_some_and(|(t, h)| {
            self.history.shares_storage(h) && self.tools.shares_storage(&t.tool_results)
        })
    }

    pub(super) fn start(t: &ThreadInfo, h: &History, old: Option<&Self>) -> Self {
        let mut blocks = vec![];
        if let Some(prev) = old {
            let unchanged = h
                .unchanged_before(&prev.history)
                .min(t.tool_results.unchanged_before(&prev.tools))
                .min(h.len())
                .min(prev.history.len());
            blocks.extend_from_slice(&prev.blocks[..unchanged / ROWS]);
        }
        Self {
            history: h.clone(),
            tools: t.tool_results.clone(),
            blocks,
        }
    }

    pub(super) fn build(&mut self, stop: &AtomicBool) -> anyhow::Result<()> {
        let mut scan = MessageScan::default();
        for start in (self.blocks.len() * ROWS..self.history.len()).step_by(ROWS) {
            if stop.load(Ordering::Relaxed) {
                anyhow::bail!("Search cancelled");
            }
            let mut block = Block {
                rows: 0,
                posts: Box::new([0; BINS]),
            };
            for i in start..(start + ROWS).min(self.history.len()) {
                if self.tools.contains(&i) {
                    continue;
                }
                let m = scan.read(&self.history[i])?;
                if !matches!(m.role.as_str(), "user" | "assistant") {
                    continue;
                }
                let bit = 1 << (i - start);
                block.rows |= bit;
                for bin in grams(&m.content.to_lowercase()) {
                    block.posts[bin] |= bit;
                }
            }
            self.blocks.push(Arc::new(block));
        }
        Ok(())
    }

    pub(super) fn rows<'a>(&'a self, q: &'a Needle) -> impl Iterator<Item = (usize, String)> + 'a {
        self.blocks
            .iter()
            .enumerate()
            .rev()
            .flat_map(move |(n, block)| {
                let mut bits = block.rows;
                for &bin in &q.bins {
                    bits &= block.posts[bin];
                    if bits == 0 {
                        break;
                    }
                }
                let mut scan = MessageScan::default();
                std::iter::from_fn(move || {
                    while bits != 0 {
                        let b = 63 - bits.leading_zeros() as usize;
                        bits &= !(1u64 << b);
                        let i = n * ROWS + b;
                        // Validate candidates without pinning pages on short
                        // queries or hash collisions. A read error also sets
                        // the session's persistent page failure notice.
                        let original = &scan.read(&self.history[i]).ok()?.content;
                        let lower = original.to_lowercase();
                        if let Some(at) = lower.find(&q.text) {
                            let start = if lower.len() == original.len() {
                                at
                            } else {
                                let mut count = 0;
                                original
                                    .char_indices()
                                    .find_map(|(i, c)| {
                                        count +=
                                            c.to_lowercase().map(char::len_utf8).sum::<usize>();
                                        (count > at).then_some(i)
                                    })
                                    .unwrap_or_default()
                            };
                            let from = original.floor_char_boundary(start.saturating_sub(45));
                            let end =
                                original.floor_char_boundary((start + 560).min(original.len()));
                            let snippet = original[from..end]
                                .split_whitespace()
                                .collect::<Vec<_>>()
                                .join(" ");
                            let snippet: String = snippet.chars().take(155).collect();
                            return Some((
                                i,
                                if from > 0 {
                                    format!("…{snippet}")
                                } else {
                                    snippet
                                },
                            ));
                        }
                    }
                    None
                })
            })
    }
}

struct Job {
    stop: Arc<AtomicBool>,
    rx: mpsc::Receiver<anyhow::Result<Vec<(u64, Index)>>>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
pub(super) struct Library {
    pub ready: BTreeMap<u64, Index>,
    job: Option<Job>,
    pub failed: bool,
}

impl Library {
    pub fn retain(&mut self, state: &State) {
        self.ready.retain(|id, _| state.thread_data(*id).is_some());
    }

    pub fn update(&mut self, state: &State, ctx: &egui::Context) -> bool {
        if let Some(job) = &self.job {
            match job.rx.try_recv() {
                Ok(Ok(built)) => {
                    self.ready.extend(
                        built
                            .into_iter()
                            .filter(|(id, index)| index.current(state, *id)),
                    );
                }
                Err(mpsc::TryRecvError::Empty) => return false,
                _ => self.failed = true,
            }
            self.job = None;
        }
        if self.failed {
            return false;
        }
        let mut work = Vec::new();
        for id in chats(state) {
            let prev = self.ready.get(&id);
            if prev.is_some_and(|i| i.current(state, id)) {
                continue;
            }
            if let Some((t, h)) = state.thread_data(id) {
                work.push((id, Index::start(t, h, prev)));
            }
        }
        if work.is_empty() {
            return true;
        }
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        self.job = Some(Job {
            stop: stop.clone(),
            rx,
        });
        let ctx = ctx.clone();
        let started = std::thread::Builder::new()
            .name("spindle-search".into())
            .spawn(move || {
                let result = work
                    .iter_mut()
                    .try_for_each(|(_, index)| index.build(&stop))
                    .map(|_| work);
                let _ = tx.send(result);
                ctx.request_repaint();
            });
        if started.is_err() {
            self.failed = true;
            self.job = None;
        }
        false
    }
}
