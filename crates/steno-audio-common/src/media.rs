//! Decoding of imported recordings (`transcribe_file`, docs/contracts.md §2, "Recording import"):
//! the file's first audio track becomes a 16 kHz mono WAV, written as it is decoded, so memory
//! stays flat whatever the length of the file. The original is only read.
//!
//! Symphonia (pure Rust) reads WAV, AIFF, CAF, MP3, AAC and ALAC in MP4/M4A/MOV, FLAC, and Vorbis
//! in Ogg or Matroska/WebM. What it cannot decode (Opus above all) goes to `ffmpeg` when the core
//! found one ([`steno_protocol::FFMPEG_ENV`]); otherwise the file is refused as unsupported.

use std::io::Read;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use steno_protocol::ErrorCode;

use crate::wav::WavWriter;

/// Rate of the decoded audio.
pub const RATE: u32 = 16_000;
/// Shortest audio worth transcribing, in seconds.
pub const MINIMUM_SECONDS: f64 = 0.5;

/// Why a file cannot be transcribed, with its protocol code.
#[derive(Debug, Clone, PartialEq)]
pub enum FileError {
    Unsupported(String),
    Damaged(String),
    Protected,
    Empty(String),
    Cancelled,
    Failed(String),
}

impl FileError {
    pub fn code(&self) -> ErrorCode {
        match self {
            FileError::Unsupported(_) => ErrorCode::FileUnsupported,
            FileError::Damaged(_) => ErrorCode::FileDamaged,
            FileError::Protected => ErrorCode::FileProtected,
            FileError::Empty(_) => ErrorCode::FileEmpty,
            FileError::Cancelled => ErrorCode::FileCancelled,
            FileError::Failed(_) => ErrorCode::FileFailed,
        }
    }

    /// Message for the log and the `error` event (the core shows its own text for each code).
    pub fn message(&self) -> String {
        match self {
            FileError::Unsupported(why) => format!("Format de fichier non pris en charge : {why}"),
            FileError::Damaged(why) => format!("Fichier endommagé ou incomplet : {why}"),
            FileError::Protected => "Fichier protégé (DRM) : son audio ne peut pas être lu.".into(),
            FileError::Empty(why) => format!("Aucun son exploitable : {why}"),
            FileError::Cancelled => "Transcription du fichier annulée.".into(),
            FileError::Failed(why) => format!("Transcription du fichier impossible : {why}"),
        }
    }
}

/// Cancellation flag shared by the controller and a running transcription.
#[derive(Debug, Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn check(&self) -> Result<(), FileError> {
        if self.0.load(Ordering::SeqCst) { Err(FileError::Cancelled) } else { Ok(()) }
    }
}

/// Mono samples at any rate in, 16 kHz out, one second of input at a time: each block gives
/// exactly its share of output samples, so no drift builds up over hours.
struct To16k {
    rate: u32,
    block: Vec<f32>,
}

impl To16k {
    fn new(rate: u32) -> Self {
        To16k { rate: rate.max(1), block: Vec::new() }
    }

    fn push(&mut self, mono: &[f32], out: &mut WavWriter) -> anyhow::Result<usize> {
        let mut written = 0;
        let size = self.rate as usize;
        for &s in mono {
            self.block.push(s);
            if self.block.len() == size {
                written += self.flush(out)?;
            }
        }
        Ok(written)
    }

    fn flush(&mut self, out: &mut WavWriter) -> anyhow::Result<usize> {
        if self.block.is_empty() {
            return Ok(0);
        }
        let samples = crate::resample::linear(&self.block, f64::from(self.rate), f64::from(RATE));
        self.block.clear();
        out.append(&samples)?;
        Ok(samples.len())
    }
}

/// What a decoder writes to: the WAV, the cancellation flag and the progress callback.
struct Sink<'a> {
    wav: WavWriter,
    cancel: &'a Cancel,
    progress: &'a mut dyn FnMut(f64, f64),
    total: f64,
    written: usize,
}

impl Sink<'_> {
    fn seconds(&self) -> f64 {
        self.written as f64 / f64::from(RATE)
    }

    fn add(&mut self, resampler: &mut To16k, mono: &[f32]) -> Result<(), FileError> {
        self.cancel.check()?;
        self.written += resampler.push(mono, &mut self.wav).map_err(write_error)?;
        let (done, total) = (self.seconds(), self.total);
        (self.progress)(done, total);
        Ok(())
    }

    fn finish(mut self, resampler: &mut To16k) -> Result<f64, FileError> {
        self.written += resampler.flush(&mut self.wav).map_err(write_error)?;
        self.wav.close().map_err(write_error)?;
        self.cancel.check()?;
        let seconds = self.seconds();
        (self.progress)(seconds, self.total.max(seconds));
        if seconds < MINIMUM_SECONDS {
            return Err(FileError::Empty("piste audio vide".into()));
        }
        Ok(seconds)
    }
}

fn write_error(e: anyhow::Error) -> FileError {
    FileError::Failed(format!("écriture de l'audio décodé impossible ({e:#})"))
}

/// Decodes the first audio track of `path` into a 16 kHz mono WAV at `out`, and returns its
/// length in seconds. `progress(done, total)` gets the seconds decoded and the file's length (0
/// when unknown). `ffmpeg`: the program tried when Symphonia cannot decode the file (`None`: none).
pub fn decode_to_wav(
    path: &Path,
    out: &Path,
    cancel: &Cancel,
    progress: &mut dyn FnMut(f64, f64),
    ffmpeg: Option<&str>,
) -> Result<f64, FileError> {
    if std::fs::File::open(path).is_err() {
        return Err(FileError::Failed("fichier introuvable ou illisible".into()));
    }
    // A malformed stream may panic inside the decoder: the file is then damaged, the sidecar lives.
    let decoded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| decode_with_symphonia(path, out, cancel, &mut *progress)))
        .unwrap_or_else(|_| Err(FileError::Damaged("le décodeur s'est arrêté sur ce fichier".into())));
    match decoded {
        Err(FileError::Unsupported(why)) => {
            if looks_protected(path) {
                return Err(FileError::Protected);
            }
            match ffmpeg {
                Some(program) => {
                    crate::log::info(&format!("file format not decoded natively ({why}): trying {program}"));
                    decode_with_ffmpeg(program, path, out, cancel, progress)
                }
                None => Err(FileError::Unsupported(format!("{why} (ffmpeg absent)"))),
            }
        }
        other => other,
    }
}

fn decode_with_symphonia(path: &Path, out: &Path, cancel: &Cancel, progress: &mut dyn FnMut(f64, f64)) -> Result<f64, FileError> {
    use symphonia::core::codecs::audio::AudioDecoderOptions;
    use symphonia::core::errors::Error;
    use symphonia::core::formats::probe::Hint;
    use symphonia::core::formats::{FormatOptions, TrackType};
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;

    let file = std::fs::File::open(path).map_err(|e| FileError::Failed(format!("ouverture impossible ({e})")))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let mut format =
        symphonia::default::get_probe().probe(&hint, mss, FormatOptions::default(), MetadataOptions::default()).map_err(|e| match e {
            Error::Unsupported(what) => FileError::Unsupported(what.to_string()),
            other => FileError::Damaged(other.to_string()),
        })?;
    let track = format
        .default_track(TrackType::Audio)
        .or_else(|| format.tracks().iter().find(|t| t.codec_params.as_ref().and_then(|p| p.audio()).is_some()))
        .ok_or_else(|| FileError::Empty("aucune piste audio".into()))?;
    let params = track.codec_params.as_ref().and_then(|p| p.audio()).ok_or_else(|| FileError::Empty("aucune piste audio".into()))?;
    let rate = params.sample_rate.unwrap_or(0);
    let total = match (track.num_frames, rate) {
        (Some(frames), r) if r > 0 => frames as f64 / f64::from(r),
        _ => 0.0,
    };
    let track_id = track.id;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .map_err(|e| FileError::Unsupported(format!("codec {e}")))?;

    let _ = std::fs::remove_file(out);
    let wav = WavWriter::create_new(out, RATE).map_err(write_error)?;
    let mut sink = Sink { wav, cancel, progress, total, written: 0 };
    (sink.progress)(0.0, total);
    let mut resampler: Option<To16k> = None;
    let (mut decoded_packets, mut failed_packets) = (0usize, 0usize);
    let mut interleaved: Vec<f32> = Vec::new();
    let mut mono: Vec<f32> = Vec::new();
    loop {
        cancel.check()?;
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) | Err(Error::ResetRequired) => break,
            // A file cut short ends where it is cut, like in a player: what came before is kept.
            Err(e) if decoded_packets > 0 => {
                crate::log::warn(&format!("file decoding stopped early ({e}): the rest of the file is unreadable"));
                break;
            }
            Err(e) => return Err(FileError::Damaged(e.to_string())),
        };
        if packet.track_id != track_id {
            continue;
        }
        let buf = match decoder.decode(&packet) {
            Ok(b) => b,
            Err(Error::DecodeError(_) | Error::IoError(_)) => {
                failed_packets += 1;
                continue;
            }
            Err(Error::Unsupported(what)) if decoded_packets == 0 => return Err(FileError::Unsupported(what.to_string())),
            Err(e) => return Err(FileError::Damaged(e.to_string())),
        };
        decoded_packets += 1;
        let channels = buf.spec().channels().count().max(1);
        let r = resampler.get_or_insert_with(|| To16k::new(buf.spec().rate()));
        interleaved.resize(buf.samples_interleaved(), 0.0);
        buf.copy_to_slice_interleaved(&mut interleaved[..]);
        mono.clear();
        mono.extend(interleaved.chunks_exact(channels).map(|frame| frame.iter().sum::<f32>() / channels as f32));
        sink.add(r, &mono)?;
    }
    if decoded_packets == 0 {
        return Err(if failed_packets > 0 {
            FileError::Damaged("aucun paquet audio lisible".into())
        } else {
            FileError::Empty("piste audio vide".into())
        });
    }
    if failed_packets > 0 {
        crate::log::warn(&format!("file decoding: {failed_packets} unreadable packets skipped of {}", failed_packets + decoded_packets));
    }
    let mut r = resampler.unwrap_or_else(|| To16k::new(RATE));
    sink.finish(&mut r)
}

/// Decodes with `ffmpeg`, which writes 16 kHz mono float samples on its standard output.
fn decode_with_ffmpeg(
    program: &str,
    path: &Path,
    out: &Path,
    cancel: &Cancel,
    progress: &mut dyn FnMut(f64, f64),
) -> Result<f64, FileError> {
    use std::process::{Command, Stdio};
    let mut child = Command::new(program)
        .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(path)
        .args(["-map", "0:a:0", "-vn", "-ac", "1", "-ar", "16000", "-f", "f32le", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| FileError::Unsupported(format!("{program} introuvable ({e})")))?;
    let mut stderr = child.stderr.take();
    // Its errors are read on the side, so a full pipe never blocks it.
    let errors = std::thread::spawn(move || {
        let mut text = String::new();
        if let Some(e) = stderr.as_mut() {
            let _ = e.take(64 * 1024).read_to_string(&mut text);
        }
        text
    });
    let result = match child.stdout.take() {
        Some(stdout) => pump_ffmpeg(stdout, out, cancel, progress),
        None => Err(FileError::Failed("sortie de ffmpeg indisponible".into())),
    };
    let sink = match result {
        Ok(sink) => sink,
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
    };
    let status = child.wait().map_err(|e| FileError::Failed(format!("ffmpeg ({e})")))?;
    let errors = errors.join().unwrap_or_default();
    if !status.success() {
        return Err(ffmpeg_error(&errors));
    }
    // `pump_ffmpeg` flushed its own resampler: this one is empty.
    sink.finish(&mut To16k::new(RATE))
}

/// The `ffmpeg` the core found (`steno_protocol::FFMPEG_ENV`): an absolute path to an existing
/// file, else none. The sidecar never looks programs up itself (the core does, with the PATH of the
/// user's login shell).
pub fn ffmpeg_from_core() -> Option<String> {
    std::env::var(steno_protocol::FFMPEG_ENV).ok().filter(|p| Path::new(p).is_absolute() && Path::new(p).is_file())
}

/// Reads ffmpeg's float samples into the WAV as they come.
fn pump_ffmpeg<'a>(
    mut stdout: impl Read,
    out: &Path,
    cancel: &'a Cancel,
    progress: &'a mut dyn FnMut(f64, f64),
) -> Result<Sink<'a>, FileError> {
    let _ = std::fs::remove_file(out);
    let wav = WavWriter::create_new(out, RATE).map_err(write_error)?;
    let mut sink = Sink { wav, cancel, progress, total: 0.0, written: 0 };
    let mut resampler = To16k::new(RATE);
    let mut bytes = vec![0u8; 64 * 1024];
    let mut carry: Vec<u8> = Vec::new();
    let mut samples: Vec<f32> = Vec::new();
    loop {
        let n = stdout.read(&mut bytes).map_err(|e| FileError::Damaged(format!("lecture de ffmpeg ({e})")))?;
        if n == 0 {
            break;
        }
        carry.extend_from_slice(&bytes[..n]);
        let whole = carry.len() / 4 * 4;
        samples.clear();
        samples.extend(carry[..whole].as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)));
        carry.drain(..whole);
        sink.total = sink.seconds();
        sink.add(&mut resampler, &samples)?;
    }
    sink.written += resampler.flush(&mut sink.wav).map_err(write_error)?;
    Ok(sink)
}

/// The cause ffmpeg gives, in protocol terms.
fn ffmpeg_error(stderr: &str) -> FileError {
    let first = stderr.lines().find(|l| !l.trim().is_empty()).unwrap_or("échec de ffmpeg").trim();
    let why: String = first.chars().take(200).collect();
    let lower = stderr.to_lowercase();
    if lower.contains("matches no streams") || lower.contains("does not contain any stream") {
        FileError::Empty("aucune piste audio".into())
    } else if lower.contains("decoder") && (lower.contains("not found") || lower.contains("unknown")) {
        FileError::Unsupported(why)
    } else {
        FileError::Damaged(why)
    }
}

/// An MP4-family file with a protection scheme box (`sinf`, FairPlay or Common Encryption), looked
/// for in its first 64 MiB.
fn looks_protected(path: &Path) -> bool {
    let Ok(file) = std::fs::File::open(path) else { return false };
    let mut reader = file.take(64 * 1024 * 1024);
    let mut buf = vec![0u8; 256 * 1024];
    let mut tail: Vec<u8> = Vec::new();
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) | Err(_) => return false,
            Ok(n) => n,
        };
        tail.extend_from_slice(&buf[..n]);
        if tail.windows(4).any(|w| w == b"sinf" || w == b"drms") {
            return true;
        }
        let keep = tail.len().saturating_sub(3);
        tail.drain(..keep);
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::post::ClipSource;

    /// Bursts of a 220 Hz tone (`seconds` each) separated by `gap` seconds of silence, at `rate`.
    #[expect(clippy::cast_possible_truncation, reason = "samples within [-0.3, 0.3]")]
    pub fn bursts(count: usize, seconds: f64, gap: f64, rate: u32) -> Vec<f32> {
        let r = f64::from(rate);
        let silence = |s: f64| vec![0.0f32; crate::resample::samples(s * r)];
        let mut out = silence(gap);
        for _ in 0..count {
            out.extend(
                (0..crate::resample::samples(seconds * r))
                    .map(|i| (0.3 * (2.0 * std::f64::consts::PI * 220.0 * i as f64 / r).sin()) as f32),
            );
            out.extend(silence(gap));
        }
        out
    }

    /// A PCM WAV of `channels` interleaved 16-bit channels at `rate` (the same signal in each).
    #[expect(clippy::cast_possible_truncation, reason = "samples clamped to [-1, 1] before the 16-bit scale")]
    pub fn wav_bytes(samples: &[f32], rate: u32, channels: u16) -> Vec<u8> {
        let data_len = u32::try_from(samples.len() * 2 * usize::from(channels)).unwrap();
        let mut v = Vec::new();
        v.extend_from_slice(b"RIFF");
        v.extend_from_slice(&(36 + data_len).to_le_bytes());
        v.extend_from_slice(b"WAVEfmt ");
        v.extend_from_slice(&16u32.to_le_bytes());
        v.extend_from_slice(&1u16.to_le_bytes());
        v.extend_from_slice(&channels.to_le_bytes());
        v.extend_from_slice(&rate.to_le_bytes());
        v.extend_from_slice(&(rate * 2 * u32::from(channels)).to_le_bytes());
        v.extend_from_slice(&(2 * channels).to_le_bytes());
        v.extend_from_slice(&16u16.to_le_bytes());
        v.extend_from_slice(b"data");
        v.extend_from_slice(&data_len.to_le_bytes());
        for s in samples {
            let x = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
            for _ in 0..channels {
                v.extend_from_slice(&x.to_le_bytes());
            }
        }
        v
    }

    fn decode(path: &Path, dir: &Path, ffmpeg: Option<&str>) -> (Result<f64, FileError>, Vec<(f64, f64)>) {
        let mut seen = vec![];
        let out = dir.join(steno_protocol::DECODED_FILE);
        let r = decode_to_wav(path, &out, &Cancel::default(), &mut |d, t| seen.push((d, t)), ffmpeg);
        (r, seen)
    }

    /// A 44.1 kHz stereo WAV becomes a 16 kHz mono WAV of the same length, its bursts at their place.
    #[test]
    fn a_stereo_44k_wav_becomes_16k_mono() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("atelier.wav");
        let signal = bursts(2, 2.0, 1.5, 44_100);
        std::fs::write(&path, wav_bytes(&signal, 44_100, 2)).unwrap();
        let (r, progress) = decode(&path, dir.path(), None);
        let seconds = r.unwrap();
        assert!((seconds - signal.len() as f64 / 44_100.0).abs() < 0.01, "{seconds}");
        assert_eq!(progress.first().map(|p| p.0), Some(0.0));
        assert!((progress.last().unwrap().0 - seconds).abs() < 1e-9);
        let mut reader = crate::wav::WavClipReader::open(&dir.path().join(steno_protocol::DECODED_FILE)).unwrap();
        assert!((reader.length() as f64 / 16_000.0 - seconds).abs() < 0.01);
        let burst = reader.read(32_000..48_000).unwrap();
        assert!(crate::levels::dbfs(&burst) > -20.0);
        let silence = reader.read(0..16_000).unwrap();
        assert!(crate::levels::dbfs(&silence) < -40.0);
    }

    #[test]
    fn text_is_not_audio() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("faux.mp3");
        std::fs::write(&path, "ceci n'est pas de l'audio, seulement du texte ".repeat(50)).unwrap();
        let (r, _) = decode(&path, dir.path(), None);
        assert!(matches!(r, Err(FileError::Unsupported(_) | FileError::Damaged(_))), "{r:?}");
    }

    #[test]
    fn a_tenth_of_a_second_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("court.wav");
        std::fs::write(&path, wav_bytes(&[0.0; 1_600], 16_000, 1)).unwrap();
        assert!(matches!(decode(&path, dir.path(), None).0, Err(FileError::Empty(_))));
    }

    #[test]
    fn a_missing_file_fails() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(decode(&dir.path().join("absent.wav"), dir.path(), None).0, Err(FileError::Failed(_))));
    }

    #[test]
    fn a_cancelled_decode_stops() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("long.wav");
        std::fs::write(&path, wav_bytes(&bursts(3, 2.0, 1.0, 16_000), 16_000, 1)).unwrap();
        let cancel = Cancel::default();
        cancel.cancel();
        let r = decode_to_wav(&path, &dir.path().join("decoded.wav"), &cancel, &mut |_, _| {}, None);
        assert_eq!(r, Err(FileError::Cancelled));
    }

    /// A file Symphonia does not know goes to ffmpeg when there is one; a missing ffmpeg says what
    /// to install.
    #[test]
    fn unknown_formats_go_to_ffmpeg() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("faux.opus");
        std::fs::write(&path, "rien qu’un texte inventé ".repeat(50)).unwrap();
        let (r, _) = decode(&path, dir.path(), Some("/nonexistent/steno-no-ffmpeg"));
        assert!(matches!(&r, Err(FileError::Unsupported(why)) if why.contains("introuvable")), "{r:?}");
    }

    #[test]
    fn a_protection_box_means_protected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("titre.m4p");
        let mut bytes = b"\0\0\0\x20ftypM4P ".to_vec();
        bytes.extend_from_slice(&[0u8; 1000]);
        bytes.extend_from_slice(b"\0\0\0\x40sinf\0\0\0\x0cfrma");
        std::fs::write(&path, &bytes).unwrap();
        assert!(looks_protected(&path));
        let (r, _) = decode(&path, dir.path(), None);
        assert!(matches!(r, Err(FileError::Protected) | Err(FileError::Damaged(_))), "{r:?}");
    }

    /// The test machine's ffmpeg (the tests have no core to find it for them).
    fn test_ffmpeg() -> Option<String> {
        let path = std::env::var_os("PATH").unwrap_or_default();
        std::env::split_paths(&path)
            .chain(["/usr/bin", "/usr/local/bin", "/opt/homebrew/bin"].map(std::path::PathBuf::from))
            .map(|dir| dir.join(format!("ffmpeg{}", std::env::consts::EXE_SUFFIX)))
            .find(|p| p.is_file())
            .map(|p| p.to_string_lossy().into_owned())
    }

    /// Real compressed files, made at test time by an installed ffmpeg (skipped without one, a
    /// failure on CI, which installs it): each
    /// format the import promises decodes to the length of the original. Opus goes through ffmpeg.
    #[test]
    fn compressed_formats_made_by_ffmpeg_decode() {
        // CI installs ffmpeg: there, a missing one fails rather than leaving the fallback untested.
        let Some(ffmpeg) = test_ffmpeg() else {
            // Windows runners have none, and no Windows sidecar imports recordings yet.
            assert!(std::env::var_os("CI").is_none() || cfg!(windows), "ffmpeg missing on CI: compressed formats untested");
            eprintln!("ffmpeg missing: compressed formats not tested");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.wav");
        let signal = bursts(2, 2.0, 1.5, 44_100);
        let seconds = signal.len() as f64 / 44_100.0;
        std::fs::write(&source, wav_bytes(&signal, 44_100, 2)).unwrap();
        // Native: decoded without ffmpeg. The others may need it.
        let cases: [(&str, &[&str]); 8] = [
            ("point.mp3", &["-c:a", "libmp3lame"]),
            ("point.m4a", &["-c:a", "aac"]),
            ("point.flac", &["-c:a", "flac"]),
            ("point.ogg", &["-c:a", "vorbis", "-strict", "-2", "-ac", "2"]),
            ("point.opus", &["-c:a", "libopus"]),
            ("point.mp4", &["-f", "lavfi", "-i", "color=c=blue:s=64x64:d=8.5", "-c:v", "mpeg4", "-c:a", "aac", "-shortest"]),
            ("point.mov", &["-c:a", "aac"]),
            ("point-alac.m4a", &["-c:a", "alac"]),
        ];
        let native = ["point.mp3", "point.m4a", "point.flac", "point.ogg", "point.mp4", "point.mov"];
        for (name, args) in cases {
            let out = dir.path().join(name);
            let made = std::process::Command::new(&ffmpeg)
                .args(["-nostdin", "-loglevel", "error", "-y", "-i"])
                .arg(&source)
                .args(args)
                .arg(&out)
                .stdin(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            if !made {
                eprintln!("{name}: this ffmpeg cannot write it, skipped");
                continue;
            }
            let natively = decode(&out, dir.path(), None).0;
            let decoded = match natively {
                Ok(s) => s,
                Err(FileError::Unsupported(why)) if !native.contains(&name) => {
                    eprintln!("{name}: not decoded natively ({why}), through ffmpeg");
                    decode(&out, dir.path(), Some(&ffmpeg)).0.unwrap()
                }
                Err(e) => panic!("{name}: {e:?}"),
            };
            assert!((decoded - seconds).abs() < 0.15, "{name}: {decoded} s instead of {seconds}");
        }
    }

    #[test]
    fn ffmpeg_errors_are_classified() {
        assert!(matches!(ffmpeg_error("Stream map '0:a:0' matches no streams."), FileError::Empty(_)));
        assert!(matches!(ffmpeg_error("x.ogg: Invalid data found when processing input"), FileError::Damaged(_)));
        assert!(matches!(ffmpeg_error("Decoder (codec opus) not found for input stream #0:0"), FileError::Unsupported(_)));
    }
}
