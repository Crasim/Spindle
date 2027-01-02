//! Keep mutable provider streams private until checked, including after retries.
use super::Settings;
use crate::ollama::{Ollama, ReplyPreview};
use std::{future::Future, time::Duration};
use tokio::sync::watch;

pub(crate) struct Preview<'a> {
    settings: &'a Settings,
    pipe: Option<(watch::Receiver<ReplyPreview>, watch::Sender<ReplyPreview>)>,
}

impl Settings {
    pub(crate) fn preview<'a>(&'a self, api: &mut Ollama) -> Preview<'a> {
        let pipe = if self.replies {
            api.1.take().and_then(|public| {
                if self.holds_preview() {
                    return None;
                }
                let initial = public.borrow().text.clone();
                let (private, rx) = watch::channel(ReplyPreview {
                    owner: None,
                    text: initial,
                });
                api.1 = Some(private);
                Some((rx, public))
            })
        } else {
            None
        };
        Preview {
            settings: self,
            pipe,
        }
    }

    pub(crate) fn checked_prefix(&self, text: &str) -> String {
        if !self.replies {
            return text.to_owned();
        }
        if self.holds_preview() {
            return String::new();
        }
        // Scan whole lines, including any open private-key block. Large prose
        // paragraphs can also release complete sentences with a lookahead buffer.
        // Hold structured payloads for the decoded tool check on completion.
        let mut keep = text.len();
        for marker in ["{", "\x60\x60\x60", "<tool_call", "<function_call"] {
            if let Some(i) = text.find(marker) {
                keep = keep.min(text[..i].rfind('\n').map_or(0, |n| n + 1));
            }
        }
        let safe = &text[..keep];
        let lines = safe.rfind('\n').map_or(0, |i| i + 1);
        if safe.len() - lines < 384 {
            return self.clean(&safe[..lines]).into_owned();
        }
        let scanned = self.clean(safe);
        let newline = scanned.rfind('\n').map_or(0, |i| i + 1);
        let before_tail = scanned.floor_char_boundary(scanned.len().saturating_sub(160));
        let sentence = [". ", "! ", "? ", "。"]
            .into_iter()
            .filter_map(|s| scanned[..before_tail].rfind(s).map(|i| i + s.len()))
            .max()
            .unwrap_or(0);
        scanned[..newline.max(sentence)].to_string()
    }
}

impl Preview<'_> {
    pub(crate) async fn run<T>(self, output: impl Future<Output = T>) -> T {
        let Some((mut private, public)) = self.pipe else {
            return output.await;
        };
        let mut next = tokio::time::Instant::now();
        tokio::pin!(output);
        loop {
            tokio::select! {
                biased;
                answer = &mut output => return answer,
                change = async {
                    private.changed().await.ok()?;
                    tokio::time::sleep_until(next).await;
                    let text = private.borrow_and_update().text.clone();
                    if self.settings.local {
                        let scanner = self.settings.clone();
                        tokio::task::spawn_blocking(move || scanner.checked_prefix(&text)).await.ok()
                    } else {
                        Some(self.settings.checked_prefix(&text))
                    }
                } => {
                    let Some(clean) = change else { return output.await; };
                    public.send_if_modified(|p| {
                        if p.text == clean { return false; }
                        p.text = clean;
                        true
                    });
                    next = tokio::time::Instant::now() + Duration::from_millis(100);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "manual preview latency measurement with synthetic fragments"]
    async fn privacy_stream_benchmark() -> anyhow::Result<()> {
        for mode in ["off", "rules", "nano"] {
            let mut api = Ollama::new()?;
            let (tx, mut ui) = watch::channel(ReplyPreview::default());
            api.1 = Some(tx);
            let p = Settings {
                replies: mode != "off",
                local: mode == "nano",
                ..Default::default()
            };
            let preview = p.preview(&mut api);
            let provider = api.1.as_ref().unwrap();
            let run = async {
                let mut times = Vec::new();
                let start = std::time::Instant::now();
                for i in 0..12 {
                    provider.send_modify(|v| v.text.push_str(&format!("Step {i} completed. ")));
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    if ui.has_changed().unwrap_or(false) {
                        ui.borrow_and_update();
                    }
                    let ready = std::time::Instant::now();
                    provider.send_modify(|v| v.text.push_str("Checked the plan.\n"));
                    ui.changed().await.unwrap();
                    assert!(ui.borrow_and_update().text.ends_with("plan.\n"));
                    times.push(ready.elapsed());
                    if i == 0 {
                        println!("{mode} first full line {:?}", start.elapsed());
                    }
                }
                times.sort();
                println!(
                    "{mode} line-ready to display median {:?}, max {:?}",
                    times[6], times[11]
                );
            };
            tokio::time::timeout(Duration::from_secs(20), preview.run(run)).await?;
        }
        Ok(())
    }
    #[tokio::test]
    async fn privacy_stream_handles_split_secret_retries_and_replacement() -> anyhow::Result<()> {
        let mut api = Ollama::new()?;
        let (tx, mut ui) = watch::channel(ReplyPreview {
            owner: Some((4, 2)),
            text: String::new(),
        });
        api.1 = Some(tx);
        let mut p = Settings {
            replies: true,
            ..Default::default()
        };
        let preview = p.preview(&mut api);
        let provider = api.1.as_ref().unwrap();
        let task = async {
            provider.send_modify(|v| v.text.push_str("First line\nPass"));
            ui.changed().await.unwrap();
            assert_eq!(ui.borrow_and_update().text, "First line\n");
            provider.send_modify(|v| v.text.push_str("word: dummy-"));
            provider.send_modify(|v| v.text.push_str("credential\n999-12-"));
            ui.changed().await.unwrap();
            assert_eq!(
                ui.borrow_and_update().text,
                "First line\nPassword: <Redacted secret>\n"
            );
            provider.send_modify(|v| v.text.push_str("3456\n"));
            ui.changed().await.unwrap();
            assert!(ui.borrow_and_update().text.ends_with("<Redacted SSN>\n"));
            provider.send_modify(|v| v.text = "Retry\nunfinished".into());
            ui.changed().await.unwrap();
            assert_eq!(ui.borrow().text, "Retry\n");
            assert_eq!(ui.borrow().owner, Some((4, 2)));
        };
        tokio::time::timeout(Duration::from_secs(4), preview.run(task)).await?;
        assert_eq!(
            p.checked_prefix("Start\n{\n\"password\":\"dummy\"\n"),
            "Start\n"
        );
        assert!(
            !p.checked_prefix("-----BEGIN PRIVATE KEY-----\ndummy\nmore")
                .contains("dummy")
        );
        let paragraph = format!("Check 999-12-3456. {}", "word ".repeat(100));
        assert_eq!(p.checked_prefix(&paragraph), "Check <Redacted SSN>. ");
        p.stream = false;
        assert_eq!(p.checked_prefix("A full line\n"), "");
        Ok(())
    }
}
