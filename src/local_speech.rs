//! Built-in speech: listening and speaking on this computer, with nothing to set up but one
//! download. Spindle fetches the sherpa-onnx program (one engine for Whisper, Piper and
//! Kokoro, with ready-made Windows and Linux builds) and the chosen models into its data
//! folder, and runs them for each request. On Windows, speaking can also use the voices that
//! come with Windows, with no download at all.
//!
//! Android can't run a downloaded program, so phones use the system's own speech instead.

use anyhow::{Context, Result, ensure};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// The sherpa-onnx release Spindle downloads.
#[cfg_attr(target_os = "android", allow(dead_code))]
pub const SHERPA_VERSION: &str = "2.0.3";

/// Whisper sizes, smallest first: (id, label).
pub const WHISPER: [(&str, &str); 4] = [
    ("tiny", "Tiny · fastest, rough"),
    ("base", "Base · fast"),
    ("small", "Small · good for dictation"),
    ("medium", "Medium · best, needs a strong PC"),
];

/// Voices to download: (id, label, archive).
pub const VOICES: [(&str, &str, &str); 3] = [
    ("piper-en_US-amy-low", "Amy · Piper, US English, small", "vits-piper-en_US-amy-low"),
    ("piper-en_US-lessac-medium", "Lessac · Piper, US English", "vits-piper-en_US-lessac-medium"),
    ("kokoro-en", "Kokoro · more natural, larger", "kokoro-int8-en-v0_19"),
];

/// The voice that comes with the operating system.
pub const SYSTEM_VOICE: &str = "system";

/// Downloads of the speech program and models: Windows and Linux.
pub fn supported() -> bool {
    cfg!(any(windows, all(target_os = "linux", target_arch = "x86_64")))
}

/// Built-in speech of any kind: downloads on a desktop, the system's own on Android.
pub fn available() -> bool {
    supported() || cfg!(target_os = "android")
}

/// Android: use only on-device voices and recognition ("Keep my voice on this phone").
static PRIVATE: AtomicBool = AtomicBool::new(false);

pub fn set_private(private: bool) {
    PRIVATE.store(private, Ordering::Relaxed);
}

/// On Android with built-in speech: Some(private) to listen with Android's recognizer.
pub fn system_dictation(settings: &crate::speech::Settings) -> Option<bool> {
    (cfg!(target_os = "android") && settings.stt_local.as_deref() == Some(SYSTEM_VOICE))
        .then(|| PRIVATE.load(Ordering::Relaxed))
}

fn root() -> PathBuf {
    crate::runtime::data_dir().join("speech")
}

fn program_dir() -> PathBuf {
    root().join("sherpa-onnx")
}

fn program(name: &str) -> PathBuf {
    program_dir().join("bin").join(if cfg!(windows) { format!("{name}.exe") } else { name.to_owned() })
}

fn whisper_dir(size: &str) -> PathBuf {
    root().join(format!("whisper-{size}"))
}

fn voice_dir(id: &str) -> PathBuf {
    root().join("voices").join(id)
}

pub fn program_installed() -> bool {
    program("sherpa-onnx-offline").is_file() && program("sherpa-onnx-offline-tts").is_file()
}

pub fn whisper_installed(size: &str) -> bool {
    ["encoder.int8.onnx", "decoder.int8.onnx", "tokens.txt"]
        .iter()
        .all(|f| whisper_dir(size).join(format!("{size}-{f}")).is_file())
}

pub fn voice_installed(id: &str) -> bool {
    if id == SYSTEM_VOICE {
        return cfg!(any(windows, target_os = "android"));
    }
    voice_dir(id).join("tokens.txt").is_file()
}

/// Ready to listen with this Whisper size.
pub fn can_listen(size: &str) -> bool {
    supported() && program_installed() && whisper_installed(size)
}

/// Ready to speak with this voice.
pub fn can_speak(voice: &str) -> bool {
    voice == SYSTEM_VOICE && cfg!(any(windows, target_os = "android")) || supported() && program_installed() && voice_installed(voice)
}

/// A Whisper size that suits this computer: tiny on a small machine, small on a roomy one.
pub fn suggested_whisper() -> &'static str {
    let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
    let memory = total_memory_gb();
    if cores < 4 || memory < 8 {
        "tiny"
    } else if memory < 16 {
        "base"
    } else {
        "small"
    }
}

/// The voice to suggest: Windows' own, or a small Piper voice.
pub fn suggested_voice() -> &'static str {
    if cfg!(any(windows, target_os = "android")) { SYSTEM_VOICE } else { VOICES[0].0 }
}

fn total_memory_gb() -> u64 {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        let mut status = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..unsafe { std::mem::zeroed() } };
        if unsafe { GlobalMemoryStatusEx(&mut status) } != 0 {
            return status.ullTotalPhys >> 30;
        }
        8
    }
    #[cfg(not(windows))]
    {
        std::fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|text| {
                let line = text.lines().find(|l| l.starts_with("MemTotal:"))?;
                line.split_whitespace().nth(1)?.parse::<u64>().ok()
            })
            .map_or(8, |kb| kb >> 20)
    }
}

/// What a download has done so far, for the progress bar.
#[derive(Default)]
pub struct Progress {
    pub done: AtomicU64,
    pub total: AtomicU64,
    pub cancel: AtomicBool,
}

impl Progress {
    pub fn fraction(&self) -> Option<f32> {
        let total = self.total.load(Ordering::Relaxed);
        (total > 0).then(|| (self.done.load(Ordering::Relaxed) as f32 / total as f32).min(1.))
    }
}

#[cfg(not(target_os = "android"))]
fn http() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::limited(10))
        .build()?)
}

#[cfg(not(target_os = "android"))]
/// Download a file to `to`, written in full before it appears.
async fn fetch(url: &str, to: &Path, progress: &Progress) -> Result<()> {
    let mut response = http()?.get(url).send().await.with_context(|| format!("Couldn't reach {url}"))?;
    ensure!(response.status().is_success(), "Download failed ({}) for {url}", response.status());
    if let Some(len) = response.content_length() {
        progress.total.fetch_add(len, Ordering::Relaxed);
    }
    let dir = to.parent().context("No folder to download into")?;
    std::fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    while let Some(chunk) = response.chunk().await? {
        ensure!(!progress.cancel.load(Ordering::Relaxed), "Download stopped");
        std::io::Write::write_all(tmp.as_file_mut(), &chunk)?;
        progress.done.fetch_add(chunk.len() as u64, Ordering::Relaxed);
    }
    tmp.as_file().sync_all()?;
    tmp.persist(to)?;
    Ok(())
}

#[cfg(not(target_os = "android"))]
/// Unpack a .tar.bz2 into `into`, dropping its top folder, safely.
fn unpack(archive: &Path, into: &Path) -> Result<()> {
    let staging = into.with_extension("unpacking");
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging)?;
    let reader = bzip2::read::BzDecoder::new(std::io::BufReader::new(std::fs::File::open(archive)?));
    let mut tar = tar::Archive::new(reader);
    for entry in tar.entries()? {
        let mut entry = entry?;
        let path = entry.path()?.into_owned();
        // Drop the archive's top folder; refuse anything that climbs out.
        let inner: PathBuf = path.components().skip(1).collect();
        if inner.as_os_str().is_empty() {
            continue;
        }
        ensure!(
            inner.components().all(|c| matches!(c, std::path::Component::Normal(_))),
            "The download holds an unsafe path"
        );
        match entry.header().entry_type() {
            tar::EntryType::Directory => std::fs::create_dir_all(staging.join(&inner))?,
            tar::EntryType::Regular => {
                let target = staging.join(&inner);
                std::fs::create_dir_all(target.parent().unwrap())?;
                entry.unpack(&target)?;
            }
            // Links and others aren't needed by the program or the models.
            _ => {}
        }
    }
    let _ = std::fs::remove_dir_all(into);
    std::fs::rename(&staging, into)?;
    Ok(())
}

#[cfg(not(target_os = "android"))]
async fn fetch_and_unpack(url: &str, into: &Path, progress: &Progress) -> Result<()> {
    let archive = root().join("download.tar.bz2");
    fetch(url, &archive, progress).await?;
    let (archive_path, into) = (archive.clone(), into.to_owned());
    tokio::task::spawn_blocking(move || unpack(&archive_path, &into)).await??;
    let _ = std::fs::remove_file(archive);
    Ok(())
}

#[cfg(not(target_os = "android"))]
/// Download what's needed to listen with `whisper` and speak with `voice` (either may be empty).
pub async fn install(whisper: &str, voice: &str, progress: Arc<Progress>) -> Result<()> {
    ensure!(supported(), "Built-in speech downloads are for Windows and Linux (x64)");
    std::fs::create_dir_all(root())?;
    if !program_installed() && (!whisper.is_empty() || !voice.is_empty() && voice != SYSTEM_VOICE) {
        let flavour = if cfg!(windows) { "win-x64-static-MT-Release" } else { "linux-x64-static" };
        let url = format!(
            "https://github.com/k2-fsa/sherpa-onnx/releases/download/v{SHERPA_VERSION}/sherpa-onnx-v{SHERPA_VERSION}-{flavour}.tar.bz2"
        );
        fetch_and_unpack(&url, &program_dir(), &progress).await?;
        #[cfg(unix)]
        for name in ["sherpa-onnx-offline", "sherpa-onnx-offline-tts"] {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(program(name), std::fs::Permissions::from_mode(0o755));
        }
        ensure!(program_installed(), "The speech program download didn't contain what Spindle needs");
    }
    if !whisper.is_empty() && !whisper_installed(whisper) {
        ensure!(WHISPER.iter().any(|(id, _)| *id == whisper), "Unknown Whisper size {whisper}");
        for file in ["encoder.int8.onnx", "decoder.int8.onnx", "tokens.txt"] {
            let name = format!("{whisper}-{file}");
            let url = format!("https://huggingface.co/csukuangfj/sherpa-onnx-whisper-{whisper}/resolve/main/{name}");
            fetch(&url, &whisper_dir(whisper).join(&name), &progress).await?;
        }
    }
    if !voice.is_empty() && voice != SYSTEM_VOICE && !voice_installed(voice) {
        let (_, _, archive) = VOICES.iter().find(|(id, ..)| *id == voice).with_context(|| format!("Unknown voice {voice}"))?;
        let url = format!("https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/{archive}.tar.bz2");
        fetch_and_unpack(&url, &voice_dir(voice), &progress).await?;
        ensure!(voice_installed(voice), "The voice download didn't contain what Spindle needs");
    }
    Ok(())
}

/// Phones use the system's speech: there's nothing to download.
#[cfg(target_os = "android")]
pub async fn install(_whisper: &str, _voice: &str, _progress: Arc<Progress>) -> Result<()> {
    anyhow::bail!("Android uses its own speech; there's nothing to download")
}

fn command(name: &str) -> std::process::Command {
    let mut command = std::process::Command::new(program(name));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command.current_dir(program_dir());
    command
}

fn threads() -> String {
    std::thread::available_parallelism().map_or(2, |n| n.get().clamp(1, 8)).to_string()
}

/// Whisper works on up to 30 seconds at a time: longer recordings go in pieces.
const PIECE_SECONDS: usize = 25;

/// Write down what is said in a WAV recording.
pub fn transcribe(size: &str, wav: &[u8]) -> Result<String> {
    ensure!(can_listen(size), "Download built-in speech in Settings › Model providers › Voice first");
    let parsed = crate::speech::parse_wav(wav)
        .context("Built-in speech reads WAV recordings. Use a speech server for other formats")?;
    let frame = usize::from(parsed.channels) * usize::from(parsed.bits / 8).max(1);
    let piece = PIECE_SECONDS * parsed.rate as usize * frame;
    let work = tempfile::tempdir()?;
    let mut files = vec![];
    for (i, chunk) in parsed.data.chunks(piece.max(frame)).enumerate() {
        let path = work.path().join(format!("{i:04}.wav"));
        std::fs::write(&path, wav_bytes(&parsed, chunk))?;
        files.push(path);
    }
    let dir = whisper_dir(size);
    let output = command("sherpa-onnx-offline")
        .arg(format!("--tokens={}", dir.join(format!("{size}-tokens.txt")).display()))
        .arg(format!("--whisper-encoder={}", dir.join(format!("{size}-encoder.int8.onnx")).display()))
        .arg(format!("--whisper-decoder={}", dir.join(format!("{size}-decoder.int8.onnx")).display()))
        .arg("--whisper-tail-paddings=500")
        .arg(format!("--num-threads={}", threads()))
        .args(&files)
        .output()
        .context("Couldn't run the built-in speech program")?;
    ensure!(
        output.status.success(),
        "Built-in transcription failed: {}",
        String::from_utf8_lossy(&output.stderr).lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("unknown error")
    );
    Ok(results(&String::from_utf8_lossy(&output.stdout)))
}

/// The transcript from the program's output: one JSON object per file, in order.
fn results(stdout: &str) -> String {
    stdout
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line.trim()).ok())
        .filter_map(|v| v["text"].as_str().map(|t| t.trim().to_owned()))
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn wav_bytes(format: &crate::speech::Wav, data: &[u8]) -> Vec<u8> {
    let block = format.channels * (format.bits / 8).max(1);
    let mut out = Vec::with_capacity(44 + data.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&format.channels.to_le_bytes());
    out.extend_from_slice(&format.rate.to_le_bytes());
    out.extend_from_slice(&(format.rate * u32::from(block)).to_le_bytes());
    out.extend_from_slice(&block.to_le_bytes());
    out.extend_from_slice(&format.bits.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    out
}

/// Read text aloud with a downloaded voice, or Windows' own: a WAV file.
pub fn speak(voice: &str, text: &str) -> Result<Vec<u8>> {
    if voice == SYSTEM_VOICE {
        return system_speak(text);
    }
    ensure!(can_speak(voice), "Download built-in speech in Settings › Model providers › Voice first");
    let dir = voice_dir(voice);
    let work = tempfile::tempdir()?;
    let out = work.path().join("speech.wav");
    let mut cmd = command("sherpa-onnx-offline-tts");
    let model = find(&dir, |name| name.ends_with(".onnx") && name.contains("int8"))
        .or_else(|| find(&dir, |name| name.ends_with(".onnx")))
        .context("The voice has no model file")?;
    let data = dir.join("espeak-ng-data");
    if voice.starts_with("kokoro") {
        cmd.arg(format!("--kokoro-model={}", model.display()))
            .arg(format!("--kokoro-voices={}", dir.join("voices.bin").display()))
            .arg(format!("--kokoro-tokens={}", dir.join("tokens.txt").display()))
            .arg(format!("--kokoro-data-dir={}", data.display()));
    } else {
        cmd.arg(format!("--vits-model={}", model.display()))
            .arg(format!("--vits-tokens={}", dir.join("tokens.txt").display()))
            .arg(format!("--vits-data-dir={}", data.display()));
    }
    let output = cmd
        .arg(format!("--num-threads={}", threads()))
        .arg(format!("--output-filename={}", out.display()))
        .arg(text)
        .output()
        .context("Couldn't run the built-in speech program")?;
    ensure!(
        output.status.success() && out.is_file(),
        "Built-in speech failed: {}",
        String::from_utf8_lossy(&output.stderr).lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("unknown error")
    );
    Ok(std::fs::read(out)?)
}

fn find(dir: &Path, wanted: impl Fn(&str) -> bool) -> Option<PathBuf> {
    std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find(|p| {
        p.is_file() && p.file_name().and_then(|n| n.to_str()).is_some_and(&wanted)
    })
}

/// Windows' own voices, through Windows' speech synthesis: no download.
#[cfg(windows)]
fn system_speak(text: &str) -> Result<Vec<u8>> {
    use windows::Media::SpeechSynthesis::SpeechSynthesizer;
    use windows::Storage::Streams::DataReader;
    unsafe {
        let _ = windows::Win32::System::WinRT::RoInitialize(windows::Win32::System::WinRT::RO_INIT_MULTITHREADED);
    }
    let synth = SpeechSynthesizer::new()?;
    let stream = synth.SynthesizeTextToStreamAsync(&windows::core::HSTRING::from(text))?.get()?;
    let size = u32::try_from(stream.Size()?).context("The speech is too long")?;
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
    reader.LoadAsync(size)?.get()?;
    let mut bytes = vec![0u8; size as usize];
    reader.ReadBytes(&mut bytes)?;
    Ok(bytes)
}

/// Android's own voices: only ones that work offline when the private switch is on.
#[cfg(target_os = "android")]
fn system_speak(text: &str) -> Result<Vec<u8>> {
    let app = crate::android::APP.get().context("Android isn't ready")?;
    let dir = app.internal_data_path().context("Android app storage is unavailable")?;
    let path = dir.join(format!("speech-{}.wav", std::process::id()));
    crate::android::speak_to_file(text, &path, PRIVATE.load(Ordering::Relaxed)).map_err(anyhow::Error::msg)?;
    let bytes = std::fs::read(&path).context("Android made no audio")?;
    let _ = std::fs::remove_file(&path);
    Ok(bytes)
}

#[cfg(not(any(windows, target_os = "android")))]
fn system_speak(_text: &str) -> Result<Vec<u8>> {
    anyhow::bail!("This computer has no built-in voice Spindle can use. Download a voice in Settings › Model providers › Voice")
}

#[cfg(all(test, not(target_os = "android")))]
mod tests {
    use super::*;

    #[test]
    fn transcripts_join_the_pieces_in_order() {
        let out = "{\"lang\": \"\", \"text\": \" Hello there.\", \"timestamps\": []}\nnoise\n{\"text\": \"General Kenobi.\"}\n";
        assert_eq!(results(out), "Hello there. General Kenobi.");
    }

    #[test]
    fn archives_unpack_without_their_top_folder_and_refuse_escapes() {
        let dir = tempfile::tempdir().unwrap();
        let make = |entries: &[(&str, &[u8])]| {
            let path = dir.path().join("a.tar.bz2");
            let file = std::fs::File::create(&path).unwrap();
            let mut tar = tar::Builder::new(bzip2::write::BzEncoder::new(file, bzip2::Compression::fast()));
            for (name, data) in entries {
                let mut header = tar::Header::new_gnu();
                header.set_size(data.len() as u64);
                header.set_mode(0o644);
                header.set_cksum();
                tar.append_data(&mut header, name, *data).unwrap();
            }
            tar.into_inner().unwrap().finish().unwrap();
            path
        };
        let good = make(&[("vits-piper-x/tokens.txt", b"a"), ("vits-piper-x/espeak-ng-data/phon", b"b")]);
        let into = dir.path().join("voice");
        unpack(&good, &into).unwrap();
        assert_eq!(std::fs::read(into.join("tokens.txt")).unwrap(), b"a");
        assert!(into.join("espeak-ng-data/phon").is_file());
        // tar refuses to write "..", so build a raw header by hand for the escape check.
        let path = dir.path().join("bad.tar.bz2");
        {
            let file = std::fs::File::create(&path).unwrap();
            let mut encoder = bzip2::write::BzEncoder::new(file, bzip2::Compression::fast());
            let mut header = tar::Header::new_old();
            let name = b"top/../../escape.txt";
            header.as_old_mut().name[..name.len()].copy_from_slice(name);
            header.set_size(1);
            header.set_entry_type(tar::EntryType::Regular);
            header.set_cksum();
            std::io::Write::write_all(&mut encoder, header.as_bytes()).unwrap();
            std::io::Write::write_all(&mut encoder, &[b'x'; 512]).unwrap();
            std::io::Write::write_all(&mut encoder, &[0; 1024]).unwrap();
            encoder.finish().unwrap();
        }
        assert!(unpack(&path, &dir.path().join("bad")).is_err());
        assert!(!dir.path().join("escape.txt").exists());
    }

    #[test]
    fn long_recordings_are_cut_into_whisper_sized_pieces() {
        let wav = crate::speech::parse_wav(&wav_bytes(
            &crate::speech::Wav { channels: 1, rate: 16_000, bits: 16, data: vec![] },
            &vec![0u8; 16_000 * 2 * 60],
        ))
        .unwrap();
        let piece = PIECE_SECONDS * 16_000 * 2;
        assert_eq!(wav.data.chunks(piece).count(), 3, "60 s → 25 + 25 + 10");
        assert!(["tiny", "base", "small"].contains(&suggested_whisper()));
    }
}
