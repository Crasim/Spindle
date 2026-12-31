use crate::{
    artifacts,
    engine::Engine,
    providers::route,
    state::Attachment,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{fs, io::Write, path::Path};

pub const MAX_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_FILES: usize = 8;
pub fn large(text: &str) -> bool {
    text.len() >= 4096 || text.lines().take(40).count() >= 40
}

#[derive(Serialize, Deserialize)]
pub struct Submission {
    pub thread: u64,
    pub model: String,
    pub prompt: String,
    pub pastes: Vec<String>,
    /// File names for attached files, "" for pasted text. Missing for older drafts.
    #[serde(default)]
    pub names: Vec<String>,
    /// Files and screenshots belong to the same task and approval scope.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<String>,
}

/// The text of a file the user attached: documents (Word, PDF, spreadsheets) as their text,
/// anything else as UTF-8. Binary files are refused.
pub fn file_text(path: &Path) -> Result<String> {
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    if matches!(
        ext.as_str(),
        "doc" | "docx" | "pdf" | "xls" | "xlsx" | "xlsm" | "xlsb"
    ) {
        let doc = crate::documents::read(path)?;
        let text = doc
            .sections
            .iter()
            .map(|s| {
                if s.title.is_empty() {
                    s.text()
                } else {
                    format!("## {}\n{}", s.title, s.text())
                }
            })
            .collect::<Vec<_>>()
            .join("\n\n");
        ensure!(
            !text.trim().is_empty(),
            "{} has no text Spindle can read",
            path.display()
        );
        return Ok(text);
    }
    let bytes = fs::read(path)?;
    ensure!(
        bytes.len() <= MAX_BYTES,
        "{} is larger than {} MiB",
        path.display(),
        MAX_BYTES >> 20
    );
    let text = crate::documents::decode(&bytes).map_err(|_| {
        anyhow::anyhow!(
            "{} isn't a text file. Attach text, code, logs, HAR/JSON, CSV, Word, PDF or Excel files.",
            path.display()
        )
    })?;
    ensure!(!text.contains('\0'), "{} isn't a text file", path.display());
    ensure!(text.len() <= MAX_BYTES, "Decoded text exceeds {} MiB", MAX_BYTES >> 20);
    Ok(text)
}

/// A safe file name for an attachment: the last path part, with anything odd replaced.
fn attachment_name(name: &str) -> Option<String> {
    let name = name.rsplit(['/', '\\']).next()?.trim();
    let clean: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let clean = clean.trim_start_matches(['.', '-', ' ']).trim().to_owned();
    (!clean.is_empty() && clean.len() <= 120).then_some(clean)
}

fn save(root: &Path, thread: u64, text: &str, wanted: Option<String>) -> Result<String> {
    // A retry can reuse a file committed before an interruption.
    let hash = ring::digest::digest(&ring::digest::SHA256, text.as_bytes());
    let suffix = crate::sync::core::hex(&hash.as_ref()[..12]);
    let dir = artifacts::folder(root, thread)?;
    let name = match wanted {
        // The same name with other content gets a short tag, so nothing is overwritten.
        Some(n) => match fs::read(dir.join(&n)) {
            Err(_) => n,
            Ok(old) if old == text.as_bytes() => n,
            Ok(_) => match n.rsplit_once('.') {
                Some((stem, ext)) => format!("{stem}-{}.{ext}", &suffix[..6]),
                None => format!("{n}-{}", &suffix[..6]),
            },
        },
        None => format!("paste-{suffix}.txt"),
    };
    let mut temp = tempfile::NamedTempFile::new_in(&dir)?;
    temp.write_all(text.as_bytes())?;
    temp.as_file().sync_all()?;
    if let Err(e) = temp.persist_noclobber(dir.join(&name)) {
        if e.error.kind() != std::io::ErrorKind::AlreadyExists {
            return Err(e.into());
        }
        let existing = artifacts::existing_file(root, thread, &name)?;
        ensure!(
            fs::metadata(&existing)?.len() == text.len() as u64
                && fs::read(existing)? == text.as_bytes(),
            "A different file already uses this paste name"
        );
    }
    Ok(name)
}

impl Engine {
    pub(crate) fn validate_attachment_images(&self, model: &str, images: &[String]) -> Result<()> {
        ensure!(
            (1..=4).contains(&images.len())
                && images.iter().all(|image| !image.is_empty() && image.len() <= 8 * 1024 * 1024),
            "Attach one to four images up to 6 MB each"
        );
        ensure!(
            self.models_with("vision", crate::providers::Provider::sees, crate::providers::vision_name)
                .contains(model),
            "{} can't see images. Pick a model with the eye icon.",
            route(model).1
        );
        Ok(())
    }

    pub fn submit_pastes(&mut self, mut input: Submission) -> Result<String> {
        ensure!(
            self.state.chat_id == input.thread && self.state.model == input.model,
            "Thread or model changed. Review your draft and send again"
        );
        ensure!(
            self.models.contains(&input.model),
            "Select a connected model"
        );
        let model=input.model.clone();
        let thread=input.thread;
        let images = std::mem::take(&mut input.images);
        if !images.is_empty() {
            // Check capabilities before prepare_pastes writes any files.
            self.validate_attachment_images(&model, &images)?;
            if input.prompt.trim().is_empty() {
                input.prompt = "Review the attached files and images.".into();
            }
        }
        let (text,files)=self.prepare_pastes(input)?;
        let vision = (!images.is_empty()).then(|| self.models_with(
            "vision", crate::providers::Provider::sees, crate::providers::vision_name));
        self.enqueue(&text, crate::state::Mode::Chat, String::new())?;
        let task = self.state.queue.back_mut().context("Missing submitted task")?;
        task.chain.retain(|m| crate::engine::media::same_provider(m, &model)
            && vision.as_ref().is_none_or(|models| models.contains(m)));
        task.pastes = files;
        task.images = images;
        Ok(format!("Pasted files queued for thread #{thread} · task #{}", task.id))
    }

    pub(crate) fn prepare_pastes(&self,input:Submission)->Result<(String,Vec<Attachment>)> {
        ensure!(
            (1..=MAX_FILES).contains(&input.pastes.len())
                && input.pastes.iter().map(String::len).sum::<usize>() <= MAX_BYTES,
            "A message supports up to {MAX_FILES} attached files totaling {} MiB",
            MAX_BYTES >> 20
        );
        let mut text = if input.prompt.trim().is_empty() {
            "Review the attached text.".into()
        } else {
            input.prompt
        };
        let mut files = vec![];
        // In a project chat with the sandbox on, the model's tools work in the project's copy,
        // so attachments also go there (in a folder that is never applied to the project).
        let copy = self
            .state
            .thread_data(input.thread)
            .and_then(|(t, _)| t.project.clone())
            .filter(|_| crate::execution::ready(&self.state))
            .and_then(|p| {
                crate::workcopy::ensure(&crate::runtime::data_dir(), input.thread, &p).ok()
            });
        for (i, body) in input.pastes.into_iter().enumerate() {
            let wanted = input.names.get(i).and_then(|n| attachment_name(n));
            let name = save(
                &self.state.files_root(&self.root, input.thread),
                input.thread,
                &body,
                wanted,
            )?;
            let place = match &copy {
                Some(copy) => {
                    let dir = copy.join(crate::workcopy::ATTACHMENTS);
                    fs::create_dir_all(&dir)?;
                    fs::write(dir.join(&name), &body)?;
                    format!(
                        " (your tools can read it as {}/{name})",
                        crate::workcopy::ATTACHMENTS
                    )
                }
                None => String::new(),
            };
            text.push_str(&format!("\nAttached file: {name}{place}"));
            files.push(Attachment {
                path: name,
                text: body,
            });
        }
        Ok((text,files))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mixed_attachments_validate_before_writing_and_restrict_fallbacks() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().canonicalize()?;
        crate::projects::create(&path, "Mixed attachments")?;
        let mut engine = Engine {
            root: path.clone(), state: Default::default(), store: None, jobs: Default::default(),
            api: crate::ollama::Ollama::new()?, models: vec!["text-only".into(), "llava:13b".into()],
        };
        engine.state.automation.chain = vec!["llava:13b".into(), "@other/gpt-4o".into()];
        let command = |model: &str, images: Vec<&str>| format!("/send-pastes {}", serde_json::json!({
            "thread": 0, "model": model, "prompt": "Review both", "pastes": ["log contents"],
            "names": ["trace.log"], "images": images
        }));
        engine.state.model = "text-only".into();
        assert!(engine.command(&command("text-only", vec!["AQID"]), false).is_err());
        engine.state.model = "llava:13b".into();
        assert!(engine.command(&command("llava:13b", vec!["AQID"; 5]), false).is_err());
        assert!(engine.command(&command("llava:13b", vec![""]), false).is_err());
        assert!(engine.state.queue.is_empty());
        assert!(!path.join("artifacts/trace.log").exists());
        engine.command(&command("llava:13b", vec!["AQID"]), false)?;
        assert_eq!(engine.state.queue.len(), 1);
        let task = &engine.state.queue[0];
        assert_eq!(task.images, ["AQID"]);
        assert_eq!(task.pastes[0].text, "log contents");
        assert_eq!(task.chain, ["llava:13b"]);
        assert_eq!(fs::read_to_string(path.join("artifacts/trace.log"))?, "log contents");
        Ok(())
    }

    #[test]
    fn pasted_text_is_saved_exactly() {
        assert!(!large("short string"));
        assert!(large(&"x".repeat(4096)));
        assert!(large(&"x\n".repeat(40)));
        let root = tempfile::tempdir().unwrap();
        let path = root.path().canonicalize().unwrap();
        crate::projects::create(&path, "Paste test").unwrap();
        let body = format!("START{}END", "文🦀".repeat(3000));
        let name = save(&path, 3, &body, None).unwrap();
        assert_eq!(save(&path, 3, &body, None).unwrap(), name);
        assert_eq!(
            fs::read_to_string(path.join("artifacts").join(&name)).unwrap(),
            body
        );
    }
}
