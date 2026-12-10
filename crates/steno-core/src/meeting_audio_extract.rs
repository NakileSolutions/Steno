//! Audio of an extract (#947, on top of the kept audio of D-004): the passage of an extract cut
//! from its meeting's kept audio into a short file of the same format, written only when the user
//! asks, where they choose ("Save as…" window). Never put in the extract's `.steno` file, an
//! export, the MCP server or the local API's data.
//!
//! The audio covers the extract's time range, from its first sentence to its last (with a small
//! margin), mapped onto the kept file with its cuts: asides are already cut from the kept audio, so
//! they are never in it. The time of a sentence the kept audio has nothing for (`no_audio`: merged
//! from a received `.steno` file, or outside the kept audio) is **cut out** of the range, so that
//! the file never plays the wrong speech for it; an extract made only of such sentences is refused.
//! Refused for a confidential meeting (it keeps no audio anyway, D-004).
//!
//! Tools, as for the kept audio: on macOS `avconvert` copies the range without re-encoding (one
//! piece), or cuts each piece that `afconvert` then decodes, joins and encodes again (several
//! pieces); on Linux the first of `ffmpeg`, GStreamer (`gst-launch-1.0`) and `opusdec` decodes the
//! range, and the kept audio's encoder writes it again. On Windows the kept audio is a WAV file:
//! the spans are copied from it, no tool is needed.

use super::{FORMAT, RATE, kept_path, wav_header};
use crate::core::Core;
use crate::model::Extract;
use anyhow::{Context, Result, bail};
use std::collections::HashSet;
use std::fs::File;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// Margin kept before the first sentence and after the last, in seconds: their first and last
/// syllables are not lost.
pub(crate) const PAD_S: f64 = 0.25;

/// Pieces shorter than this (seconds) are dropped: what is left of a range between two cuts.
const MIN_SPAN_S: f64 = 0.05;

/// `span` without the parts in `holes` (sorted, not overlapping).
fn subtract(span: [f64; 2], holes: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let mut out = vec![];
    let mut from = span[0];
    for h in holes {
        if h[1] <= from || h[0] >= span[1] {
            continue;
        }
        if h[0] > from {
            out.push([from, h[0]]);
        }
        from = from.max(h[1]);
    }
    if from < span[1] {
        out.push([from, span[1]]);
    }
    out
}

/// Spans of the kept file (its own clock, seconds) that hold an extract: from the first of
/// `sentences` (`[t0, t1]` on the recording's clock, those with audio) to the last, [`PAD_S`] on
/// each side, without the spans of the sentences that have no audio (`without`), mapped onto the
/// kept file through its `cuts` (asides) and bounded by its `duration`. In order, touching pieces
/// joined; empty when nothing is left.
pub(crate) fn extract_spans(sentences: &[[f64; 2]], without: &[[f64; 2]], cuts: &[[f64; 2]], duration: f64) -> Vec<[f64; 2]> {
    let finite = |s: &&[f64; 2]| s[0].is_finite() && s[1].is_finite();
    let start = sentences.iter().filter(finite).map(|s| s[0]).fold(f64::INFINITY, f64::min);
    let end = sentences.iter().filter(finite).map(|s| s[1].max(s[0])).fold(f64::NEG_INFINITY, f64::max);
    if !(start.is_finite() && end.is_finite()) {
        return vec![];
    }
    let mut holes: Vec<[f64; 2]> = without.iter().filter(finite).map(|s| [s[0], s[1].max(s[0])]).collect();
    let holes = super::merge_spans(&mut holes);
    let mut out: Vec<[f64; 2]> = vec![];
    for [a, b] in subtract([(start - PAD_S).max(0.0), end + PAD_S], &holes) {
        let (a, b) = (super::audio_time(a, cuts).min(duration), super::audio_time(b, cuts).min(duration));
        if b - a < MIN_SPAN_S {
            continue;
        }
        match out.last_mut() {
            Some(last) if a - last[1] < 1e-6 => last[1] = b,
            _ => out.push([a, b]),
        }
    }
    out
}

/// A 16 kHz mono s16le WAV being written; its header is right once [`WavOut::finish`] ran.
struct WavOut {
    w: BufWriter<File>,
    samples: u32,
}

/// Sample index of the moment `t` (seconds).
fn at(t: f64) -> u64 {
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "clamped to 0..=u32::MAX samples")]
    let n = (t * RATE).round().clamp(0.0, f64::from(u32::MAX)) as u64;
    n
}

/// Skips a WAV header at the start of `r` (16 kHz mono 16-bit only), up to its samples; a stream
/// without one is raw samples. Returns the stream from its first sample.
fn skip_wav_header(mut r: impl Read) -> Result<impl Read> {
    let mut head = [0u8; 12];
    let n = read_full(&mut r, &mut head)?;
    let mut prefix = head[..n].to_vec();
    if n == 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WAVE" {
        prefix.clear();
        loop {
            let mut chunk = [0u8; 8];
            if read_full(&mut r, &mut chunk)? < 8 {
                bail!("fichier audio décodé illisible");
            }
            let size = u64::from(u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]));
            match &chunk[..4] {
                b"data" => break,
                b"fmt " if (16..=1024).contains(&size) => {
                    let mut fmt = vec![0u8; usize::try_from(size + size % 2).unwrap_or(16)];
                    if read_full(&mut r, &mut fmt)? < fmt.len() {
                        bail!("fichier audio décodé illisible");
                    }
                    let channels = u16::from_le_bytes([fmt[2], fmt[3]]);
                    let rate = u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]]);
                    let bits = u16::from_le_bytes([fmt[14], fmt[15]]);
                    if (channels, rate, bits) != (1, 16_000, 16) {
                        bail!("fichier audio décodé illisible");
                    }
                }
                _ => {
                    let skip = size + size % 2;
                    if std::io::copy(&mut (&mut r).take(skip), &mut std::io::sink())? < skip {
                        bail!("fichier audio décodé illisible");
                    }
                }
            }
        }
    }
    Ok(std::io::Cursor::new(prefix).chain(r))
}

/// Reads until `buf` is full or the stream ends; the number of bytes read.
fn read_full(r: &mut impl Read, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

impl WavOut {
    fn create(path: &Path) -> Result<Self> {
        let mut w = BufWriter::new(File::create(path).context("création de l'audio de l'extrait")?);
        w.write_all(&wav_header(0))?;
        Ok(WavOut { w, samples: 0 })
    }

    /// Appends the `spans` (seconds of the kept file, in order) of the decoded stream `pcm`, whose
    /// first sample is the moment `from` of the kept file (a WAV header is skipped). Returns
    /// whether the stream reached the end of the last span (`false`: it ended before).
    fn copy_spans(&mut self, pcm: impl Read, from: f64, spans: &[[f64; 2]]) -> Result<bool> {
        let mut pcm = skip_wav_header(pcm)?;
        let mut pos = at(from);
        for s in spans {
            let (a, b) = (at(s[0]).max(pos), at(s[1]));
            if b <= a {
                continue;
            }
            let skip = (a - pos) * 2;
            if std::io::copy(&mut (&mut pcm).take(skip), &mut std::io::sink())? < skip {
                return Ok(false);
            }
            let want = (b - a) * 2;
            let copied = std::io::copy(&mut (&mut pcm).take(want), &mut self.w)?;
            self.samples = self.samples.saturating_add(u32::try_from(copied / 2).unwrap_or(u32::MAX));
            if copied % 2 == 1 {
                // Half a sample at the very end of the stream: completed with a zero byte.
                self.w.write_all(&[0])?;
            }
            pos = b;
            if copied < want {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Writes the header; the number of samples written.
    fn finish(self) -> Result<u32> {
        let mut f = self.w.into_inner().map_err(|e| e.into_error())?;
        f.seek(SeekFrom::Start(0))?;
        f.write_all(&wav_header(self.samples.saturating_mul(2)))?;
        f.sync_all()?;
        Ok(self.samples)
    }
}

/// Windows and unit tests: the kept file is the mixed WAV itself, cut here and kept as WAV.
#[cfg(any(test, windows))]
fn cut(kept: &Path, spans: &[[f64; 2]], out: &Path, _work: &Path) -> Result<()> {
    let mut w = WavOut::create(out)?;
    w.copy_spans(std::io::BufReader::new(File::open(kept)?), 0.0, spans)?;
    w.finish()?;
    Ok(())
}

#[cfg(not(any(test, windows)))]
fn cut(kept: &Path, spans: &[[f64; 2]], out: &Path, work: &Path) -> Result<()> {
    cut_with_system(kept, spans, out, work)
}

/// Cuts `spans` of the kept file `kept` into `out` (same format), with the platform's tools; `work`
/// is a private folder for the pieces. Unit tests call it on macOS and Linux only
/// (`system_tools_cut_the_kept_audio`).
#[cfg(not(windows))]
pub(super) fn cut_with_system(kept: &Path, spans: &[[f64; 2]], out: &Path, work: &Path) -> Result<()> {
    // macOS, one piece: copied as it is, without encoding it again.
    if cfg!(target_os = "macos") && spans.len() == 1 && avconvert(kept, spans[0], out).is_ok() {
        return Ok(());
    }
    let wav = work.join("extract-pcm.wav");
    let samples = decode_with_system(kept, spans, &wav, work)?;
    if samples == 0 {
        bail!("l'audio de cet extrait est vide");
    }
    let encoded = super::encode_with_system(&wav, out);
    let _ = std::fs::remove_file(&wav);
    encoded
}

/// `avconvert` (part of macOS): the span `s` of `kept` copied into `piece` (AAC in MP4) without
/// encoding it again, or encoded again when this macOS cannot copy it.
#[cfg(not(windows))]
fn avconvert(kept: &Path, s: [f64; 2], piece: &Path) -> Result<()> {
    let mut last = String::new();
    for preset in ["PresetPassthrough", "PresetAppleM4A"] {
        let args: Vec<std::ffi::OsString> = vec![
            "--preset".into(),
            preset.into(),
            "--source".into(),
            kept.into(),
            "--output".into(),
            piece.into(),
            "--start".into(),
            format!("{:.3}", s[0]).into(),
            "--duration".into(),
            format!("{:.3}", s[1] - s[0]).into(),
            "--replace".into(),
        ];
        match crate::paths::command(Path::new("/usr/bin/avconvert")).args(&args).stdin(std::process::Stdio::null()).output() {
            Ok(o) if o.status.success() && std::fs::metadata(piece).is_ok_and(|m| m.len() > 0) => return Ok(()),
            Ok(o) => last = format!("avconvert: {} {}", o.status, String::from_utf8_lossy(&o.stderr).trim()),
            Err(e) => last = format!("avconvert: {e}"),
        }
        tracing::warn!("extract audio cut failed: {last}");
        let _ = std::fs::remove_file(piece);
    }
    bail!("découpe de l'audio impossible : {last}")
}

/// Decodes the `spans` of `kept` into the 16 kHz mono WAV `wav`; the number of samples written.
#[cfg(not(windows))]
fn decode_with_system(kept: &Path, spans: &[[f64; 2]], wav: &Path, work: &Path) -> Result<u32> {
    if cfg!(target_os = "macos") {
        // Each piece cut by `avconvert`, then decoded by `afconvert` (neither reads a range alone).
        let mut w = WavOut::create(wav)?;
        for (i, s) in spans.iter().enumerate() {
            let piece = work.join(format!("piece-{i}.m4a"));
            let pcm = work.join(format!("piece-{i}.wav"));
            let done = avconvert(kept, *s, &piece).and_then(|()| {
                let args: Vec<std::ffi::OsString> = ["-f", "WAVE", "-d", "LEI16@16000", "-c", "1"]
                    .iter()
                    .map(Into::into)
                    .chain([piece.as_os_str().into(), pcm.as_os_str().into()])
                    .collect();
                let o = crate::paths::command(Path::new("/usr/bin/afconvert")).args(&args).stdin(std::process::Stdio::null()).output()?;
                if !o.status.success() {
                    bail!("décodage de l'audio impossible : afconvert: {} {}", o.status, String::from_utf8_lossy(&o.stderr).trim());
                }
                w.copy_spans(std::io::BufReader::new(File::open(&pcm)?), s[0], &[*s])?;
                Ok(())
            });
            let _ = std::fs::remove_file(&piece);
            let _ = std::fs::remove_file(&pcm);
            done?;
        }
        return w.finish();
    }
    // Linux: a decoder streams 16 kHz mono samples; only the spans are kept, and it is stopped
    // after the last one. `ffmpeg` starts at the first span, the others from the start of the file.
    let first = spans.first().map_or(0.0, |s| s[0]);
    let os = |s: &str| std::ffi::OsString::from(s);
    let mut attempts: Vec<(PathBuf, Vec<std::ffi::OsString>, f64)> = vec![];
    if let Ok(p) = crate::paths::resolve_program("ffmpeg") {
        let args =
            ["-nostdin", "-loglevel", "error", "-ss"].iter().map(|s| os(s)).chain([os(&format!("{first:.3}")), os("-i"), kept.into()]);
        let args = args.chain(["-f", "s16le", "-ac", "1", "-ar", "16000", "-"].iter().map(|s| os(s)));
        attempts.push((p, args.collect(), first));
    }
    if let Ok(p) = crate::paths::resolve_program("gst-launch-1.0") {
        let mut src = os("location=");
        src.push(kept);
        let args = ["-q", "filesrc"].iter().map(|s| os(s)).chain([src]).chain(
            [
                "!",
                "decodebin",
                "!",
                "audioconvert",
                "!",
                "audioresample",
                "!",
                "audio/x-raw,format=S16LE,rate=16000,channels=1",
                "!",
                "fdsink",
                "fd=1",
            ]
            .iter()
            .map(|s| os(s)),
        );
        attempts.push((p, args.collect(), 0.0));
    }
    if let Ok(p) = crate::paths::resolve_program("opusdec") {
        let args = ["--quiet", "--rate", "16000"].iter().map(|s| os(s)).chain([kept.into(), os("-")]);
        attempts.push((p, args.collect(), 0.0));
    }
    if attempts.is_empty() {
        bail!("aucun décodeur audio trouvé (installez ffmpeg, gstreamer1.0-tools ou opus-tools)");
    }
    let mut last = String::new();
    for (program, args, from) in attempts {
        let name = program.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let child = crate::paths::command(&program)
            .args(&args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn();
        let mut child = match child {
            Ok(c) => c,
            Err(e) => {
                last = format!("{name}: {e}");
                tracing::warn!("extract audio decoder failed: {last}");
                continue;
            }
        };
        let copied = (|| -> Result<(bool, u32)> {
            let mut w = WavOut::create(wav)?;
            let stdout = child.stdout.take().context("sortie du décodeur indisponible")?;
            let complete = w.copy_spans(std::io::BufReader::with_capacity(1 << 16, stdout), from, spans)?;
            Ok((complete, w.finish()?))
        })();
        // Stopped once the last span is read: the rest of the file is not decoded. A stream that
        // ended by itself (or a failure) waits for the decoder's own exit status.
        if matches!(copied, Ok((true, _))) {
            let _ = child.kill();
        }
        let status = child.wait();
        match copied {
            Ok((true, n)) if n > 0 => return Ok(n),
            Ok((false, n)) if n > 0 && status.as_ref().is_ok_and(std::process::ExitStatus::success) => return Ok(n),
            Ok(_) => last = format!("{name}: {}", status.map(|s| s.to_string()).unwrap_or_else(|e| e.to_string())),
            Err(e) => last = format!("{name}: {e:#}"),
        }
        tracing::warn!("extract audio decoder failed: {last}");
        let _ = std::fs::remove_file(wav);
    }
    bail!("décodage de l'audio impossible : {last}")
}

/// A private folder for the pieces of one export, removed with everything in it once dropped.
struct WorkDir(PathBuf);

impl WorkDir {
    fn new() -> Result<Self> {
        let dir = std::env::temp_dir().join(format!("steno-extract-audio-{}", uuid::Uuid::new_v4()));
        crate::paths::create_private_dir(&dir).context("création du dossier de travail")?;
        Ok(WorkDir(dir))
    }
}

impl Drop for WorkDir {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.0) {
            tracing::warn!("extract audio work folder not removed: {e}");
        }
    }
}

/// What an extract's audio is cut from: the extract, its meeting's kept file, and the spans.
struct Plan {
    extract: Extract,
    kept: PathBuf,
    spans: Vec<[f64; 2]>,
}

impl Core {
    /// Checks that an extract's audio can be written, and what it is cut from.
    fn extract_audio_plan(&self, id: i64) -> Result<Plan> {
        let db = &self.inner.db;
        let extract = db.extract(id)?.context("extrait introuvable")?;
        let m = db.get_meeting(&extract.meeting_id)?.context("réunion introuvable")?;
        // Defence in depth: a confidential meeting keeps no audio and has no extract (D-004).
        if m.confidential {
            bail!("réunion confidentielle : pas d'audio d'extrait");
        }
        let row = db.meeting_audio(&m.id)?;
        let Some(kept) = row.as_ref().and_then(|r| r.file.as_deref()).and_then(kept_path).filter(|p| p.is_file()) else {
            bail!("l'audio de cette réunion n'est pas conservé sur cet ordinateur");
        };
        if extract.sentences.is_empty() {
            bail!("ce passage n'est plus dans la transcription");
        }
        let audio = self.meeting_audio(&m.id)?;
        let none: HashSet<i64> = audio.no_audio.iter().copied().collect();
        let without: Vec<[f64; 2]> = db
            .segments(&m.id, false, false)?
            .iter()
            .filter(|s| none.contains(&s.id))
            .filter_map(|s| s.t0.map(|t0| [t0, s.t1.unwrap_or(t0)]))
            .collect();
        let with: Vec<[f64; 2]> = extract
            .sentences
            .iter()
            .filter(|s| !none.contains(&s.segment_id))
            .filter_map(|s| s.t0.map(|t0| [t0, s.t1.unwrap_or(t0)]))
            .collect();
        let spans = extract_spans(&with, &without, &audio.cuts, audio.duration_s);
        if spans.is_empty() {
            bail!("aucune phrase de cet extrait n'a d'audio sur cet ordinateur");
        }
        Ok(Plan { extract, kept, spans })
    }

    /// Name proposed when an extract's audio is saved: `2026-03-12-weekly-committee-extrait-1042.m4a`,
    /// in the kept audio's format (`.m4a` on macOS, `.ogg` on Linux, `.wav` on Windows).
    ///
    /// # Errors
    ///
    /// As [`Core::write_extract_audio`], before anything is written: said before the save window
    /// opens.
    pub fn extract_audio_file_name(&self, id: i64) -> Result<String> {
        let plan = self.extract_audio_plan(id)?;
        Ok(crate::export::extract_file_name(&plan.extract, FORMAT.0, self.inner.lang()))
    }

    /// Writes the audio of an extract at `path`, chosen by the user in the save window: its time
    /// range cut from its meeting's kept audio, same format; asides are never in it, and the time of
    /// sentences without audio (merged from a received file, outside the kept audio) is cut out.
    /// Only this explicit action writes it. Returns its length in seconds.
    ///
    /// # Errors
    ///
    /// Refused for an unknown extract, a confidential meeting (also when it becomes so while the
    /// file is cut), a meeting whose audio is not kept, an extract with no sentence left or none
    /// with audio; fails when no tool can cut the audio or the file cannot be written.
    pub fn write_extract_audio(&self, id: i64, path: &Path) -> Result<f64> {
        let plan = self.extract_audio_plan(id)?;
        let work = WorkDir::new()?;
        let out = work.0.join(format!("extract.{}", FORMAT.0));
        cut(&plan.kept, &plan.spans, &out, &work.0)?;
        // Made confidential, the extract or the kept audio deleted while it was being cut: nothing
        // is written.
        self.extract_audio_plan(id)?;
        std::fs::copy(&out, path).with_context(|| format!("écriture de {}", path.display()))?;
        Ok(plan.spans.iter().map(|s| s[1] - s[0]).sum())
    }
}

#[cfg(test)]
#[path = "meeting_audio_extract_tests.rs"]
mod tests;
