//! Kept meeting audio (D-004, issue #943): when the user chose to keep the audio of a meeting, its
//! two recordings (`me.wav`, `them.wav`, 16 kHz mono PCM in the cache folder) are mixed into one
//! track once it ends, the asides cut out, and encoded compactly into the data folder's `audio/`:
//! AAC (`.m4a`) on macOS with the system's `afconvert`, Opus (`.ogg`) on Linux with GStreamer
//! (`gst-launch-1.0`), `ffmpeg` or `opusenc`, whichever is installed. Both are what the platform's
//! web view plays. Windows has none of these tools: the mixed track is kept as it is, 16 kHz mono
//! PCM WAV (about 115 MB an hour), which WebView2 plays and an extract cuts without decoding (no
//! new dependency, no `unsafe`). A compact format there (AAC through Media Foundation) is left for
//! later: it needs a Windows machine to check.
//!
//! Never for a confidential meeting or project; deleted with the meeting, by the transcript
//! retention, when the meeting becomes confidential and by « Supprimer l'audio ». Never part of an
//! export, a `.steno` file or the MCP server: only the interface reads it, through
//! [`Core::meeting_audio_chunk`] (the Tauri app's `stenoaudio:` scheme, and `steno serve`'s
//! token-protected `/api/audio/<id>`).

use crate::core::{Core, Inner};
use crate::events::CoreEvent;
use crate::model::{MeetingAudio, Segment};
use anyhow::{Context, Result, bail};
use std::collections::HashSet;
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

/// Sample rate of the recordings, and of the mixed track.
const RATE: f64 = 16_000.0;

/// Margin cut around an aside sentence, in seconds: its first and last syllables are not kept.
const ASIDE_MARGIN_S: f64 = 0.3;

/// Largest answer to a range request: the web view asks again for the rest.
const MAX_CHUNK: u64 = 4 * 1024 * 1024;

/// Extension and media type of the kept files on this platform.
#[cfg(not(any(test, windows)))]
const FORMAT: (&str, &str) = if cfg!(target_os = "macos") { ("m4a", "audio/mp4") } else { ("ogg", "audio/ogg") };
/// Windows keeps the mixed WAV as it is (no encoder on the system), and so do unit tests: no
/// encoder is needed to check what is kept.
#[cfg(any(test, windows))]
const FORMAT: (&str, &str) = ("wav", "audio/wav");

/// Every extension a kept file may have had, so that removing one never misses a file written by
/// another build.
const EXTENSIONS: [&str; 3] = ["m4a", "ogg", "wav"];

/// Meetings whose audio is being encoded: never twice at once (end of meeting and maintenance).
static ENCODING: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

/// The kept file's name for a meeting, in [`crate::paths::audio_dir`].
fn file_name(meeting_id: &str) -> String {
    format!("{meeting_id}.{}", FORMAT.0)
}

/// The kept file of a meeting, `None` for an id that cannot name one.
fn kept_path(file: &str) -> Option<PathBuf> {
    let (stem, ext) = file.rsplit_once('.')?;
    (crate::paths::valid_meeting_id(stem) && EXTENSIONS.contains(&ext)).then(|| crate::paths::audio_dir().join(file))
}

/// Removes the kept audio files of a meeting (every extension, and an interrupted encoding).
pub(crate) fn remove_files(meeting_id: &str) {
    if !crate::paths::valid_meeting_id(meeting_id) {
        return;
    }
    let dir = crate::paths::audio_dir();
    for ext in EXTENSIONS {
        for name in [format!("{meeting_id}.{ext}"), format!("{meeting_id}.tmp.{ext}")] {
            match std::fs::remove_file(dir.join(&name)) {
                Ok(()) => tracing::info!(meeting = meeting_id, "kept audio deleted"),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => tracing::warn!(meeting = meeting_id, "kept audio not deleted: {e}"),
            }
        }
    }
}

/// Spans of the recording to cut from the kept audio: each aside sentence with a small margin,
/// overlapping spans merged, in order.
pub(crate) fn aside_cuts(segments: &[Segment]) -> Vec<[f64; 2]> {
    let mut spans: Vec<[f64; 2]> = segments
        .iter()
        .filter(|s| s.private)
        .filter_map(|s| {
            let t0 = s.t0?;
            let t1 = s.t1.unwrap_or(t0).max(t0);
            (t0.is_finite() && t1.is_finite()).then(|| [(t0 - ASIDE_MARGIN_S).max(0.0), t1 + ASIDE_MARGIN_S])
        })
        .collect();
    merge_spans(&mut spans)
}

/// `spans` in order, overlapping ones merged.
fn merge_spans(spans: &mut Vec<[f64; 2]>) -> Vec<[f64; 2]> {
    spans.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let spans = std::mem::take(spans);
    let mut merged: Vec<[f64; 2]> = Vec::with_capacity(spans.len());
    for s in spans {
        match merged.last_mut() {
            Some(last) if s[0] <= last[1] => last[1] = last[1].max(s[1]),
            _ => merged.push(s),
        }
    }
    merged
}

/// Position in the kept audio of the moment `t` of the recording: `t` minus the time cut before it
/// (a moment inside a cut plays from where the cut was).
pub fn audio_time(t: f64, cuts: &[[f64; 2]]) -> f64 {
    let removed: f64 = cuts.iter().map(|c| (t.min(c[1]) - c[0]).max(0.0)).sum();
    (t - removed).max(0.0)
}

/// 44-byte header of a 16 kHz mono s16le PCM WAV holding `bytes` of samples.
fn wav_header(bytes: u32) -> [u8; 44] {
    let mut h = *b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\0\x7d\0\0\x02\0\x10\0data\0\0\0\0";
    h[4..8].copy_from_slice(&36u32.saturating_add(bytes).to_le_bytes());
    h[40..44].copy_from_slice(&bytes.to_le_bytes());
    h
}

/// One recording read sample by sample; silence once it ends (or when it is missing).
struct Channel {
    reader: Option<BufReader<File>>,
    left: u32,
}

impl Channel {
    fn open(path: &Path) -> Self {
        match crate::live::open_samples(path) {
            Some((file, samples)) => Channel { reader: Some(BufReader::with_capacity(1 << 16, file)), left: samples },
            None => Channel { reader: None, left: 0 },
        }
    }

    fn next(&mut self) -> i32 {
        if self.left == 0 {
            return 0;
        }
        self.left -= 1;
        let mut b = [0u8; 2];
        match self.reader.as_mut().map(|r| r.read_exact(&mut b)) {
            Some(Ok(())) => i32::from(i16::from_le_bytes(b)),
            _ => {
                self.left = 0;
                0
            }
        }
    }
}

/// Mixes the meeting's two recordings in `dir` into one 16 kHz mono WAV at `out`, without the
/// spans of `cuts` (removed, not muted). Returns the number of samples written; 0 when neither
/// recording holds a sample.
pub(crate) fn mix(dir: &Path, cuts: &[[f64; 2]], out: &Path) -> Result<u32> {
    let mut me = Channel::open(&dir.join("me.wav"));
    let mut them = Channel::open(&dir.join("them.wav"));
    let total = me.left.max(them.left);
    if total == 0 {
        return Ok(0);
    }
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "clamped to 0..=u32::MAX samples")]
    let at = |t: f64| (t * RATE).round().clamp(0.0, f64::from(u32::MAX)) as u32;
    let cuts: Vec<(u32, u32)> = cuts.iter().map(|c| (at(c[0]), at(c[1]))).collect();
    let mut w = BufWriter::new(File::create(out).context("création de l'audio mixé")?);
    w.write_all(&wav_header(0))?;
    let mut written: u32 = 0;
    let mut cut = cuts.iter().peekable();
    for i in 0..total {
        let sample = (me.next() + them.next()).clamp(i32::from(i16::MIN), i32::from(i16::MAX));
        while cut.peek().is_some_and(|c| c.1 <= i) {
            cut.next();
        }
        if cut.peek().is_some_and(|c| c.0 <= i && i < c.1) {
            continue;
        }
        #[expect(clippy::cast_possible_truncation, reason = "clamped to the i16 range above")]
        w.write_all(&(sample as i16).to_le_bytes())?;
        written += 1;
    }
    let mut f = w.into_inner().map_err(|e| e.into_error())?;
    f.seek(SeekFrom::Start(0))?;
    f.write_all(&wav_header(written.saturating_mul(2)))?;
    f.sync_all()?;
    Ok(written)
}

/// Encodes the WAV at `wav` into the kept format at `out`.
#[cfg(not(any(test, windows)))]
fn encode(wav: &Path, out: &Path) -> Result<()> {
    encode_with_system(wav, out)
}

/// Windows and unit tests: the mixed WAV itself is kept.
#[cfg(any(test, windows))]
fn encode(wav: &Path, out: &Path) -> Result<()> {
    std::fs::copy(wav, out)?;
    Ok(())
}

/// Encodes with the platform's tools: `afconvert` (part of macOS) to AAC, or on Linux the first of
/// GStreamer, `ffmpeg` and `opusenc` found, to Opus in Ogg. Unit tests call it on macOS
/// (`macos_encodes_aac`) and, for an extract's audio, on Linux too.
#[cfg(not(windows))]
fn encode_with_system(wav: &Path, out: &Path) -> Result<()> {
    let attempts: Vec<(PathBuf, Vec<std::ffi::OsString>)> = if cfg!(target_os = "macos") {
        let args = ["-f", "m4af", "-d", "aac", "-b", "32000"].iter().map(Into::into).chain([wav.into(), out.into()]).collect();
        vec![(PathBuf::from("/usr/bin/afconvert"), args)]
    } else {
        let gst = |s: &str| std::ffi::OsString::from(s);
        let mut list = Vec::new();
        if let Ok(p) = crate::paths::resolve_program("gst-launch-1.0") {
            let mut src = gst("location=");
            src.push(wav);
            let mut sink = gst("location=");
            sink.push(out);
            let args = ["-q", "filesrc"].iter().map(|s| gst(s)).chain([src]).chain(
                [
                    "!",
                    "wavparse",
                    "!",
                    "audioconvert",
                    "!",
                    "audioresample",
                    "!",
                    "opusenc",
                    "bitrate=24000",
                    "!",
                    "oggmux",
                    "!",
                    "filesink",
                ]
                .iter()
                .map(|s| gst(s)),
            );
            list.push((p, args.chain([sink]).collect()));
        }
        if let Ok(p) = crate::paths::resolve_program("ffmpeg") {
            let args = ["-nostdin", "-loglevel", "error", "-y", "-i"].iter().map(|s| gst(s)).chain([wav.into()]);
            let args = args.chain(["-c:a", "libopus", "-b:a", "24k", "-f", "ogg"].iter().map(|s| gst(s))).chain([out.into()]);
            list.push((p, args.collect()));
        }
        if let Ok(p) = crate::paths::resolve_program("opusenc") {
            let args = ["--quiet", "--bitrate", "24"].iter().map(|s| gst(s)).chain([wav.into(), out.into()]);
            list.push((p, args.collect()));
        }
        list
    };
    if attempts.is_empty() {
        bail!("aucun encodeur audio trouvé (installez gstreamer1.0-tools, ffmpeg ou opus-tools)");
    }
    let mut last = String::new();
    for (program, args) in attempts {
        let name = program.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        match crate::paths::command(&program).args(&args).stdin(std::process::Stdio::null()).output() {
            Ok(o) if o.status.success() && std::fs::metadata(out).is_ok_and(|m| m.len() > 0) => return Ok(()),
            Ok(o) => last = format!("{name}: {} {}", o.status, String::from_utf8_lossy(&o.stderr).trim()),
            Err(e) => last = format!("{name}: {e}"),
        }
        tracing::warn!("audio encoder failed: {last}");
        let _ = std::fs::remove_file(out);
    }
    bail!("encodage de l'audio impossible : {last}")
}

/// Keeps the audio of an ended meeting, if keeping is on for it: mixes and cuts its recordings,
/// encodes them, and records the file. On failure, the reason is recorded and the recording is
/// released as usual. Then the recording may go ([`crate::maintenance::release_audio_if_done`]).
pub(crate) fn keep(inner: &Inner, meeting_id: &str) {
    if !ENCODING.lock().unwrap_or_else(|e| e.into_inner()).insert(meeting_id.to_string()) {
        return;
    }
    let outcome = encode_meeting(inner, meeting_id);
    ENCODING.lock().unwrap_or_else(|e| e.into_inner()).remove(meeting_id);
    match outcome {
        Ok(true) => {
            inner.emit(CoreEvent::MeetingsChanged);
        }
        Ok(false) => {}
        Err(e) => {
            tracing::warn!(meeting = meeting_id, "meeting audio not kept: {e:#}");
            if let Err(e2) = inner.db.set_meeting_audio_error(meeting_id, &format!("{e:#}")) {
                tracing::warn!(meeting = meeting_id, "failure to keep the audio not recorded: {e2:#}");
            }
            inner.emit(CoreEvent::MeetingsChanged);
        }
    }
    if let Err(e) = crate::maintenance::release_audio_if_done(inner, meeting_id) {
        tracing::warn!(meeting = meeting_id, "cannot tell whether the recording may be deleted: {e:#}");
    }
}

/// Keeps the audio of an ended meeting in the background (end of a meeting, crash recovery, switch
/// turned on after the end); at once in unit tests, whose folders belong to their own thread.
pub(crate) fn keep_in_background(inner: &std::sync::Arc<Inner>, meeting_id: &str) {
    if cfg!(test) {
        keep(inner, meeting_id);
        return;
    }
    let (inner, id) = (inner.clone(), meeting_id.to_string());
    if let Err(e) = std::thread::Builder::new().name("steno-keep-audio".into()).spawn(move || keep(&inner, &id)) {
        tracing::warn!(meeting = meeting_id, "meeting audio not encoded now, the maintenance will: {e}");
    }
}

/// `Ok(true)` when a file was written and recorded; `Ok(false)` when there was nothing to do.
fn encode_meeting(inner: &Inner, meeting_id: &str) -> Result<bool> {
    let Some(row) = inner.db.meeting_audio(meeting_id)? else { return Ok(false) };
    let Some(m) = inner.db.get_meeting(meeting_id)? else { return Ok(false) };
    if m.confidential || matches!(m.status.as_str(), "live" | "planned") {
        return Ok(false);
    }
    let dir = crate::paths::meeting_subdir(&crate::paths::cache_dir(), meeting_id).context("identifiant de réunion invalide")?;
    // Resumed after its recording was deleted: the recording only holds what followed, so the
    // audio kept before stays as it was.
    if row.file.is_some() && crate::live::recording_starts_at(&dir) > 0.0 {
        tracing::info!(meeting = meeting_id, "recording incomplete after a resume: the kept audio stays as it was");
        return Ok(false);
    }
    let mut cuts = aside_cuts(&inner.db.segments(meeting_id, true, true)?);
    // Resumed after its recording was deleted, with keeping turned on only then: what comes before
    // is silence in the recording (`recorded-from`), cut too; its sentences have no audio.
    let from = crate::live::recording_starts_at(&dir);
    if from > 0.0 {
        cuts.push([0.0, from]);
        cuts = merge_spans(&mut cuts);
    }
    let mixed = dir.join("kept-mix.wav");
    let samples = mix(&dir, &cuts, &mixed);
    let samples = match samples {
        Ok(0) => {
            let _ = std::fs::remove_file(&mixed);
            if row.file.is_some() {
                return Ok(false);
            }
            bail!("l'enregistrement de la réunion n'est plus disponible");
        }
        Ok(n) => n,
        Err(e) => {
            let _ = std::fs::remove_file(&mixed);
            return Err(e);
        }
    };
    let audio = crate::paths::audio_dir();
    crate::paths::create_private_dir(&audio)?;
    let name = file_name(meeting_id);
    let tmp = audio.join(format!("{meeting_id}.tmp.{}", FORMAT.0));
    let encoded = encode(&mixed, &tmp);
    let _ = std::fs::remove_file(&mixed);
    if let Err(e) = encoded {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    let bytes = std::fs::metadata(&tmp)?.len();
    std::fs::rename(&tmp, audio.join(&name))?;
    let duration = f64::from(samples) / RATE;
    if !inner.db.set_meeting_audio_file(meeting_id, &name, FORMAT.1, bytes, duration, &cuts)? {
        // Turned off, deleted or made confidential while it was being encoded.
        remove_files(meeting_id);
        return Ok(false);
    }
    tracing::info!(meeting = meeting_id, bytes, "meeting audio kept");
    Ok(true)
}

/// Maintenance: encodes what an interrupted end left to do, and removes the kept files no meeting
/// names any more (deleted while the app was not running, « Tout supprimer », a crash in between).
pub(crate) fn maintain(inner: &Inner) -> Result<()> {
    for id in inner.db.meeting_audio_to_encode()? {
        keep(inner, &id);
    }
    let named: HashSet<String> = inner.db.meeting_audio_files()?.into_iter().collect();
    let rd = match std::fs::read_dir(crate::paths::audio_dir()) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let id = name.split('.').next().unwrap_or_default().to_string();
        if named.contains(&name) || ENCODING.lock().unwrap_or_else(|e| e.into_inner()).contains(&id) {
            continue;
        }
        if let Err(err) = std::fs::remove_file(e.path()) {
            tracing::warn!("kept audio without a meeting not deleted: {err}");
        } else {
            tracing::info!(meeting = id, "kept audio without a meeting deleted");
        }
    }
    Ok(())
}

/// Whether the meeting's recording must stay for its kept audio: still to be encoded, or the
/// meeting may still be resumed (its audio is then encoded again over the whole meeting).
pub(crate) fn holds_recording(inner: &Inner, meeting_id: &str) -> Result<bool> {
    let Some(row) = inner.db.meeting_audio(meeting_id)? else { return Ok(false) };
    if row.pending() {
        return Ok(true);
    }
    match inner.db.get_meeting(meeting_id)? {
        Some(m) => Ok(inner.resumable_until(&m)?.is_some()),
        None => Ok(false),
    }
}

/// A piece of a kept file, answering a playback request with an HTTP `Range` (or without one).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioChunk {
    /// 200 (the whole file), 206 (a range) or 416 (a range outside the file: `body` empty).
    pub status: u16,
    pub mime: String,
    /// Size of the whole file.
    pub total: u64,
    /// Offset of `body` in the file.
    pub start: u64,
    pub body: Vec<u8>,
}

impl AudioChunk {
    /// `Content-Range` header of a 206 or 416 answer.
    pub fn content_range(&self) -> Option<String> {
        match self.status {
            206 => Some(format!("bytes {}-{}/{}", self.start, self.start + self.body.len() as u64 - 1, self.total)),
            416 => Some(format!("bytes */{}", self.total)),
            _ => None,
        }
    }
}

/// Byte range asked by an HTTP `Range` header (`bytes=a-b`, `bytes=a-`, `bytes=-n`), for a file of
/// `total` bytes: `Ok(None)` without a usable header (the whole file), `Err(())` when outside it.
fn parse_range(header: Option<&str>, total: u64) -> Result<Option<(u64, u64)>, ()> {
    let Some(spec) = header.and_then(|h| h.trim().strip_prefix("bytes=")) else { return Ok(None) };
    // Several ranges: only the first is answered.
    let spec = spec.split(',').next().unwrap_or_default().trim();
    let Some((a, b)) = spec.split_once('-') else { return Ok(None) };
    let (start, end) = match (a.trim().parse::<u64>().ok(), b.trim().parse::<u64>().ok()) {
        (Some(s), Some(e)) if s <= e => (s, e.min(total.saturating_sub(1))),
        (Some(s), None) if b.trim().is_empty() => (s, total.saturating_sub(1)),
        (None, Some(n)) if a.trim().is_empty() && n > 0 => (total.saturating_sub(n), total.saturating_sub(1)),
        _ => return Ok(None),
    };
    if total == 0 || start >= total {
        return Err(());
    }
    Ok(Some((start, end.min(start + MAX_CHUNK - 1))))
}

/// Reads what a playback request asks of the file at `path`.
fn read_chunk(path: &Path, mime: &str, range: Option<&str>) -> Result<AudioChunk> {
    let mut f = File::open(path)?;
    let total = f.metadata()?.len();
    let (status, start, len) = match parse_range(range, total) {
        Ok(None) => (200, 0, total),
        Ok(Some((s, e))) => (206, s, e - s + 1),
        Err(()) => return Ok(AudioChunk { status: 416, mime: mime.into(), total, start: 0, body: vec![] }),
    };
    f.seek(SeekFrom::Start(start))?;
    let mut body = Vec::with_capacity(usize::try_from(len).unwrap_or(0));
    f.take(len).read_to_end(&mut body)?;
    Ok(AudioChunk { status, mime: mime.into(), total, start, body })
}

impl Core {
    /// Whether the meeting keeps its audio, and the kept file's size, length and cuts.
    pub fn meeting_audio(&self, id: &str) -> Result<MeetingAudio> {
        let mut audio = self.inner.db.meeting_audio(id)?.map_or_else(|| MeetingAudio::off(id), |r| r.view());
        if audio.state == "kept" {
            audio.no_audio = self.sentences_without_audio(id, &audio)?;
        }
        // Stored as written (French), shown in the interface's language.
        audio.error = audio.error.map(|e| crate::i18n_messages::localize(self.inner.lang(), &e));
        Ok(audio)
    }

    /// Sentences the kept audio has nothing for, in their order: those merged from a received `.steno`
    /// file (someone else's recording), and those outside the audio (in the silence cut before a
    /// resume whose earlier recording was gone, or after the end of the file when a resume could
    /// not be added to it). Asides are never playable anyway.
    fn sentences_without_audio(&self, id: &str, audio: &MeetingAudio) -> Result<Vec<i64>> {
        let merged = self.inner.db.segments_without_audio(id)?;
        let outside = |t0: f64| audio.cuts.iter().any(|c| c[0] <= t0 && t0 < c[1]) || audio_time(t0, &audio.cuts) >= audio.duration_s;
        Ok(self
            .inner
            .db
            .segments(id, true, false)?
            .into_iter()
            .filter(|s| merged.contains(&s.id) || (!s.private && s.t0.is_some_and(outside)))
            .map(|s| s.id)
            .collect())
    }

    /// Turns keeping the meeting's audio on or off (D-004). On: refused for a confidential meeting
    /// or project, and for a meeting whose recording is gone; a meeting already ended has its audio
    /// kept at once. Off: the kept audio is deleted at once (« Supprimer l'audio »), the transcript
    /// and summary stay.
    pub fn set_keep_audio(&self, id: &str, on: bool) -> Result<MeetingAudio> {
        let m = self.inner.db.get_meeting(id)?.context("réunion introuvable")?;
        if on {
            if m.confidential {
                bail!("l'audio d'une réunion confidentielle n'est jamais conservé");
            }
            let ended = !matches!(m.status.as_str(), "live" | "planned");
            let dir = crate::paths::meeting_subdir(&crate::paths::cache_dir(), id).context("identifiant de réunion invalide")?;
            let recorded = ["me.wav", "them.wav"].iter().any(|f| crate::live::open_samples(&dir.join(f)).is_some_and(|(_, n)| n > 0));
            if ended && self.inner.db.meeting_audio(id)?.is_none() && !recorded {
                bail!("l'enregistrement de cette réunion n'est plus disponible");
            }
            self.inner.db.keep_meeting_audio(id)?;
            if ended {
                keep_in_background(&self.inner, id);
            }
        } else {
            self.inner.db.forget_meeting_audio(id)?;
            remove_files(id);
            crate::maintenance::release_audio_if_done(&self.inner, id)?;
        }
        if m.status == "live" {
            self.inner.set_live_state(|s| {
                if s.meeting.as_ref().is_some_and(|lm| lm.id == id) {
                    s.keep_audio = on;
                }
            });
        }
        self.inner.emit(CoreEvent::MeetingsChanged);
        self.meeting_audio(id)
    }

    /// A piece of the meeting's kept audio, for the interface's player only (the Tauri app's
    /// `stenoaudio:` scheme, `steno serve`'s `/api/audio/<id>`): `range` is the request's `Range`
    /// header. `None` when the meeting keeps no audio, or is confidential.
    pub fn meeting_audio_chunk(&self, id: &str, range: Option<&str>) -> Result<Option<AudioChunk>> {
        let Some(row) = self.inner.db.meeting_audio(id)? else { return Ok(None) };
        let (Some(file), Some(mime)) = (&row.file, &row.mime) else { return Ok(None) };
        if self.inner.db.get_meeting(id)?.is_none_or(|m| m.confidential) {
            return Ok(None);
        }
        let Some(path) = kept_path(file) else { return Ok(None) };
        match read_chunk(&path, mime, range) {
            Ok(c) => Ok(Some(c)),
            Err(e) if e.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) => Ok(None),
            Err(e) => Err(e),
        }
    }
}

#[path = "meeting_audio_extract.rs"]
mod extract;

#[cfg(test)]
#[path = "meeting_audio_tests.rs"]
mod tests;
