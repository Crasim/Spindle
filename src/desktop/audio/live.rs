//! Temporary microphone captions. The complete recording remains the only
//! source for the final transcript, so an ASR revision never edits a draft.
use super::{Arc, Mutex, Result, background, egui, mpsc, to_wav};
use crate::speech::{self, LiveDictation, Settings};
use std::time::Duration;

#[cfg(test)]
mod tests;

#[derive(Default)]
pub(super) struct Preview {
    pub text: String,
    pending: Option<mpsc::Receiver<Result<String>>>,
    cancel: Option<tokio::sync::oneshot::Sender<()>>,
    sampled: usize,
    paused: bool,
}

impl Preview {
    pub fn stop(&mut self) {
        // Dropping the sender also closes the worker's cancellation channel.
        self.cancel = None;
        self.pending = None;
    }

    fn poll(&mut self) {
        let Some(rx) = &self.pending else { return };
        match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            Ok(Ok(text)) => {
                if !text.trim().is_empty() {
                    self.text = text;
                }
            }
            // Don't keep submitting clips if the service is unavailable.
            // Stop still tries the normal complete transcription.
            _ => self.paused = true,
        }
        self.stop();
    }

    pub fn update(
        &mut self,
        ctx: &egui::Context,
        settings: &Settings,
        samples: &Arc<Mutex<Vec<f32>>>,
        rate: u32,
        channels: u16,
    ) {
        self.poll();
        if self.paused || self.pending.is_some() {
            return;
        }
        let local = LiveDictation::Automatic.enabled(settings);
        let per_second = rate as usize * usize::from(channels);
        let interval = if local {
            per_second * 3 / 2
        } else {
            per_second * 4
        };
        // Read only the most recent window. Never queue old audio behind a
        // slow service, resample inside the audio callback, or resend a long take.
        let (audio, offset, fresh) = {
            let Ok(buf) = samples.try_lock() else { return };
            if per_second == 0 || buf.len().saturating_sub(self.sampled) < interval {
                return;
            }
            let offset = buf
                .len()
                .saturating_sub(per_second * if local { 9 } else { 5 });
            let fresh = self.sampled.saturating_sub(offset);
            self.sampled = buf.len();
            (buf[offset..].to_vec(), offset, fresh)
        };
        let (cancel, stop) = tokio::sync::oneshot::channel();
        self.cancel = Some(cancel);
        let settings = settings.clone();
        self.pending = Some(background(Some(ctx), async move {
            // Skip silent intervals, including silence after the last words.
            if !audio[fresh..].iter().any(|v| v.abs() > 0.005) {
                return Ok(String::new());
            }
            let wav = to_wav(&audio, rate, channels);
            let preview = async {
                let client = if settings.stt_local.is_none() && settings.stt_fish.is_none() {
                    Some(
                        reqwest::Client::builder()
                            .redirect(reqwest::redirect::Policy::none())
                            .build()?,
                    )
                } else {
                    None
                };
                speech::transcribe_with_client(&settings, wav, "preview.wav", client).await
            };
            tokio::select! {
                biased;
                _ = stop => Ok(String::new()),
                result = tokio::time::timeout(Duration::from_secs(20),preview) => {
                    let text = result??;
                    Ok(if offset>0 && !text.is_empty(){ format!("… {text}") } else {text})
                }
            }
        }));
    }

    pub fn show(&self, ui: &mut egui::Ui, finishing: bool) {
        let label = if finishing {
            "Finishing…"
        } else if self.paused {
            "Preview unavailable · Stop to transcribe"
        } else if self.text.is_empty() {
            "Listening…"
        } else {
            "Live"
        };
        ui.horizontal_top(|ui| {
            ui.label(egui::RichText::new(label).small().strong().color(crate::widgets::accent()));
            if !self.text.is_empty() && (finishing || !self.paused) {
                egui::ScrollArea::vertical()
                    .id_salt("live-dictation")
                    .max_height(ui.text_style_height(&egui::TextStyle::Body)*3.)
                    .stick_to_bottom(true)
                    .show(ui,|ui|{
                        ui.add(egui::Label::new(&self.text).wrap().selectable(true));
                    });
            }
        }).response.on_hover_text("Words can change as you speak. Stop to insert the complete transcript, or cancel to discard.");
    }
}
