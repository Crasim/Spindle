use super::{ATTACHED_FILE, FileContext};
use crate::{generation, ollama::Message, state::Attachment};
use std::collections::BTreeMap;

const OMITTED: &str =
    "\n[… middle omitted to fit this request; use a narrower file read for missing lines …]\n";
const MESSAGE_TOKENS: u64 = 12;

enum Excerpt<'a> {
    Attachment(&'a Attachment),
    Read(&'a str),
}

impl<'a> Excerpt<'a> {
    fn parts(self) -> (String, &'a str) {
        match self {
            Self::Attachment(file) => (
                format!(
                    "{ATTACHED_FILE}{} ({} bytes):\n",
                    file.path,
                    file.text.len()
                ),
                &file.text,
            ),
            Self::Read(text) => {
                let end = text
                    .match_indices('\n')
                    .nth(1)
                    .map_or(text.len(), |(i, _)| i + 1);
                (text[..end].to_owned(), &text[end..])
            }
        }
    }
}

#[derive(Default)]
pub(super) struct WorkingFiles<'a>(BTreeMap<String, Vec<Excerpt<'a>>>);

impl<'a> WorkingFiles<'a> {
    pub fn add_attachment(&mut self, file: &'a Attachment) {
        self.0
            .entry(crate::engine::file_key(&file.path))
            .or_default()
            .push(Excerpt::Attachment(file));
    }

    pub fn add_read(&mut self, path: &str, text: &'a str) {
        let text = text.split("\nCorrection: ").next().unwrap_or(text);
        self.0
            .entry(crate::engine::file_key(path))
            .or_default()
            .push(Excerpt::Read(text));
    }

    pub fn select(self, budget: u64) -> (FileContext, Vec<Message>) {
        let files: Vec<_> = self
            .0
            .into_values()
            .map(|excerpts| excerpts.into_iter().map(Excerpt::parts).collect::<Vec<_>>())
            .collect();
        let mut demands: Vec<_> = files
            .iter()
            .enumerate()
            .map(|(index, excerpts)| {
                let tokens = excerpts
                    .iter()
                    .map(|(header, body)| text_cost(header.len() + body.len()))
                    .sum::<u64>();
                (tokens, index)
            })
            .collect();
        let wanted = demands.iter().map(|(tokens, _)| tokens).sum();
        // Give each file an equal share, recycling the part a smaller file doesn't need.
        demands.sort_unstable();
        let mut left = budget;
        let mut shares = vec![0; files.len()];
        for (i, (need, file)) in demands.into_iter().enumerate() {
            let share = need.min(left.div_ceil((files.len() - i) as u64));
            shares[file] = share;
            left -= share;
        }
        let mut messages = Vec::new();
        for (excerpts, mut share) in files.into_iter().zip(shares) {
            for (header, body) in excerpts {
                let max_bytes = share.saturating_sub(MESSAGE_TOKENS)
                    .saturating_mul(generation::TEXT_BYTES_PER_TOKEN) as usize;
                let mut text = header;
                if text.len() + body.len() <= max_bytes {
                    text.push_str(body);
                } else if let Some(remaining) = max_bytes.checked_sub(text.len() + OMITTED.len()) {
                    if remaining < 4 {
                        break;
                    }
                    let head = body.floor_char_boundary(remaining / 2);
                    let tail = body.ceil_char_boundary(body.len() - (remaining - remaining / 2));
                    text.push_str(&body[..head]);
                    text.push_str(OMITTED);
                    text.push_str(&body[tail..]);
                } else {
                    break;
                }
                share -= text_cost(text.len());
                messages.push(Message::new("user", text));
            }
        }
        let used = generation::message_tokens(&messages);
        (
            FileContext {
                budget,
                wanted,
                used,
                warning: None,
            },
            messages,
        )
    }
}

fn text_cost(bytes: usize) -> u64 {
    (bytes as u64).div_ceil(generation::TEXT_BYTES_PER_TOKEN) + MESSAGE_TOKENS
}

pub(super) fn read_reference(text: &str, released: bool) -> String {
    let (heading, body) = text.split_once('\n').unwrap_or((text, ""));
    let range = body.lines().next().unwrap_or("");
    let state = if released {
        "Excerpt released."
    } else {
        "Use the file context included with this request, or read a specific range if needed."
    };
    let mut note = format!("{heading}\n{range}\n{state}");
    if let Some((_, correction)) = text.split_once("\nCorrection: ") {
        note.push_str("\nCorrection: ");
        note.push_str(correction);
    }
    note
}
