//! Bounded, local checks. A playable file is not evidence of the requested subject or words.
use anyhow::{Context, Result, ensure};
use image::GenericImageView;
use std::path::Path;

pub(crate) fn picture(image: &image::DynamicImage) -> Result<String> {
    let (w, h) = image.dimensions();
    ensure!(w > 0 && h > 0, "Image has no pixels");
    // Compare premultiplied pixels. Invisible RGB noise cannot rescue an empty alpha mask.
    let mut low = [u8::MAX; 4];
    let mut high = [0; 4];
    for (_, _, p) in image.pixels() {
        let [r, g, b, a] = p.0;
        let visible = |c| (u16::from(c) * u16::from(a) / 255) as u8;
        for (i, v) in [visible(r), visible(g), visible(b), a]
            .into_iter()
            .enumerate()
        {
            low[i] = low[i].min(v);
            high[i] = high[i].max(v);
        }
        if (0..4).any(|i| high[i] - low[i] > 4) {
            return Ok(format!("{w}×{h} decoded, visible variation"));
        }
    }
    ensure!(high[3] > 0, "Image is completely transparent");
    ensure!(low != high, "Image has a single flat color");
    Ok(format!(
        "{w}×{h} decoded, very low contrast. Check the image before use"
    ))
}

/// Inspect recognized files before the temporary download is published. Large video and
/// unsupported formats retain their existing streaming path without a false verification.
pub(crate) fn download(path: &Path, name: &str, size: u64) -> Result<Option<String>> {
    ensure!(size > 0, "Empty media output");
    let ext = Path::new(name)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if size > 128 << 20 {
        return Ok(None);
    }
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" => {
            let mut reader = image::ImageReader::open(path)?.with_guessed_format()?;
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(16384);
            limits.max_image_height = Some(16384);
            limits.max_alloc = Some(256 << 20);
            reader.limits(limits);
            let decoded = reader.decode().context("Unreadable image")?;
            Ok(Some(format!(
                "{}; subject and composition unverified",
                picture(&decoded)?
            )))
        }
        "wav" => {
            let w = crate::speech::parse_wav(&std::fs::read(path)?)?;
            Ok(Some(format!(
                "{:.1} s, {} Hz, signal present. Content unverified",
                signal(&w)?,
                w.rate
            )))
        }
        _ => Ok(None),
    }
}

pub(crate) fn signal(w: &crate::speech::Wav) -> Result<f64> {
    ensure!(
        (1..=32).contains(&w.channels)
            && (1000..=768000).contains(&w.rate)
            && matches!(w.bits, 8 | 16 | 24 | 32),
        "Unsupported WAV format"
    );
    let channels = w.channels as usize;
    let stride = w.bits as usize / 8;
    let frames = w.data.len() / (stride * channels);
    ensure!(
        frames > 0 && w.data.len() % (stride * channels) == 0,
        "Empty or incomplete WAV frames"
    );
    let first = &w.data[..stride * channels];
    ensure!(
        w.data.chunks_exact(first.len()).any(|frame| frame != first),
        "Audio is silent or contains only a constant signal"
    );
    Ok(frames as f64 / w.rate as f64)
}

/// Run a second pass only on the user's already configured offline recognizer.
/// Never upload a generated clip or start a fresh provider request to check it.
pub(crate) async fn check_words(
    settings: &crate::speech::Settings,
    text: &str,
    wav: &[u8],
) -> String {
    let unavailable = "Words unverified".to_owned();
    let Some(size) = settings.stt_local.as_ref().filter(|size| {
        size.as_str() != crate::local_speech::SYSTEM_VOICE && crate::local_speech::can_listen(size)
    }) else {
        return unavailable;
    };
    if wav.len() > 8 << 20 || text.len() > 4000 {
        return unavailable;
    }
    let (size, clip) = (size.clone(), wav.to_owned());
    let recognition =
        tokio::task::spawn_blocking(move || crate::local_speech::transcribe(&size, &clip));
    match tokio::time::timeout(std::time::Duration::from_secs(45), recognition).await {
        Ok(Ok(Ok(actual))) => compare_words(text, &actual).unwrap_or(unavailable),
        _ => unavailable,
    }
}

fn compare_words(reference: &str, heard: &str) -> Option<String> {
    let words = |s: &str| {
        s.split_whitespace()
            .map(|word| {
                word.chars()
                    .filter(|ch| ch.is_alphanumeric())
                    .flat_map(char::to_lowercase)
                    .collect::<String>()
            })
            .filter(|s| !s.is_empty())
            .take(513)
            .collect::<Vec<_>>()
    };
    let (a, b) = (words(reference), words(heard));
    if a.is_empty() || a.len().max(b.len()) > 512 {
        return None;
    }
    let mut row = (0..=b.len()).collect::<Vec<_>>();
    for (i, x) in a.iter().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let distance = (prev + usize::from(x != y)).min(1 + row[j].min(row[j + 1]));
            prev = std::mem::replace(&mut row[j + 1], distance);
        }
    }
    let edits = row[b.len()];
    let summary = if edits == 0 {
        "transcript matched"
    } else if edits * 5 > a.len() {
        "review wording"
    } else {
        "possible word differences"
    };
    let unit = if edits == 1 { "edit" } else { "edits" };
    Some(format!(
        "Local transcription · {summary} ({edits} {unit} for {} words)",
        a.len()
    ))
}

#[cfg(test)]
mod word_tests {
    use super::*;
    #[test]
    fn distinguishes_a_wording_check_from_a_signal_check() {
        assert!(
            compare_words("It's Ren!", "ITS Ren")
                .unwrap()
                .contains("matched")
        );
        assert!(
            compare_words("Ren found a map", "Ren saw a map")
                .unwrap()
                .contains("1 edit")
        );
        assert!(
            compare_words("Ren found a map", "")
                .unwrap()
                .contains("review wording")
        );
        assert!(compare_words("", "noise").is_none());
    }
}

pub(crate) fn visual_review(attached: bool, count: usize) -> &'static str {
    if !attached {
        "Pixels checked locally. No visual evidence reached the model. Report the scene and subject as unverified."
    } else if count > 1 {
        "Check the attached first image against the brief for subject, action, setting and required details. Report missing or unclear elements. Other images have only pixel checks. No automatic retakes."
    } else {
        "Inspect the attached result against the brief. Check subject, action, setting and required details. Report missing or unclear elements. No automatic retakes."
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invisible_noise_flat_images_and_missing_receipts() {
        let mut img = image::RgbaImage::new(48, 32);
        img.put_pixel(4, 8, image::Rgba([255, 0, 0, 0]));
        assert!(picture(&img.clone().into()).is_err());
        img.put_pixel(4, 8, image::Rgba([120, 90, 90, 255]));
        assert!(picture(&img.into()).unwrap().contains("48×32"));
        assert!(picture(&image::DynamicImage::new_rgb8(20, 20)).is_err());
        assert!(visual_review(false, 1).contains("unverified"));
        assert!(visual_review(true, 3).contains("first image"));
    }

    #[test]
    fn invalid_download_does_not_become_an_image() {
        let tmp = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(tmp.path(), b"bad data").unwrap();
        assert!(download(tmp.path(), "scene.png", 8).is_err());
        assert!(download(tmp.path(), "video.mp4", 8).unwrap().is_none());
    }
}
