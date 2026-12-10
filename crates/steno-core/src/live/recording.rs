//! Resume the two sidecar-owned PCM recordings at one exact sample boundary.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::i18n::tr;
use anyhow::{Context, Result, ensure};

const RATE: f64 = 16_000.0;
const MAX_SAMPLES: u32 = (u32::MAX - 64) / 2;
const CHANNELS: [&str; 2] = ["me.wav", "them.wav"];

fn header(bytes: u32) -> [u8; 44] {
    let mut h = *b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\0\x7d\0\0\x02\0\x10\0data\0\0\0\0";
    h[4..8].copy_from_slice(&(36 + bytes).to_le_bytes());
    h[40..44].copy_from_slice(&bytes.to_le_bytes());
    h
}

/// Whether `h` has the fixed fields of the 16 kHz mono s16le PCM header our writers use, whose
/// samples start right after it.
fn our_layout(h: &[u8; 44]) -> bool {
    let expected = header(0);
    h[..4] == expected[..4] && h[8..40] == expected[8..40]
}

/// Data bytes declared by our header `h` when its sizes fit a file of `len` bytes.
fn declared_size(h: &[u8; 44], len: u64) -> Option<u32> {
    let riff = u32::from_le_bytes([h[4], h[5], h[6], h[7]]);
    let declared = u32::from_le_bytes([h[40], h[41], h[42], h[43]]);
    (our_layout(h) && declared.is_multiple_of(2) && u64::from(declared) + 44 <= len && riff >= 36 && u64::from(riff) + 8 <= len)
        .then_some(declared)
}

/// Opens a recording without following a link in its last component, so nothing else is read or
/// rewritten as one of the meeting's recordings.
fn open_recording(path: &Path, write: bool) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(write);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        // Windows has no `O_NOFOLLOW`: `FILE_FLAG_OPEN_REPARSE_POINT` opens a link itself instead
        // of its target, and the link is then refused below, as `O_NOFOLLOW` refuses it (`ELOOP`).
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path)?;
    if cfg!(windows) && file.metadata()?.file_type().is_symlink() {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "a link, not one of the meeting's recordings"));
    }
    Ok(file)
}

/// Data bytes on disk and data bytes the header declares, for one of our recordings made of
/// whole samples; `None` for any other file.
fn data_sizes(file: &mut File) -> Result<Option<(u32, u32)>> {
    let len = file.metadata()?.len();
    let Some(bytes) = len.checked_sub(44).and_then(|n| u32::try_from(n).ok()) else { return Ok(None) };
    if !bytes.is_multiple_of(2) || bytes / 2 > MAX_SAMPLES {
        return Ok(None);
    }
    let mut h = [0; 44];
    file.read_exact(&mut h)?;
    Ok(declared_size(&h, len).map(|declared| (bytes, declared)))
}

/// Our writers use a fixed PCM header with the final data chunk extending to EOF.
/// A crash may leave stale size fields; recover every complete sample on disk.
fn sample_count(file: &mut File) -> Result<Option<u32>> {
    Ok(data_sizes(file)?.map(|(bytes, _)| bytes / 2))
}

/// `<meeting id>/<file>`: the log ends up in bug reports, so never the user's folders.
fn log_name(path: &Path) -> String {
    let name = |p: Option<&std::ffi::OsStr>| p.map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    format!("{}/{}", name(path.parent().and_then(Path::file_name)), name(path.file_name()))
}

/// Finalizes the recordings of a sidecar that never got its Stop (crash, forced quit, power
/// loss). Their samples are on disk, but the header still declares the sizes of its last refresh
/// (none for a capture of a few seconds, more than reached the disk after a power loss), so a
/// standard WAV reader (`AVAudioFile`) misses the end of the meeting, or all of it. A file that is
/// not one of our recordings is left as it is: [`has_readable_wav`] then reports it unreadable.
pub(super) fn repair_interrupted_recordings(dir: &Path) {
    for name in CHANNELS {
        let path = dir.join(name);
        let reason = match finalize_header(&path) {
            Ok(Finalized::Done) => continue,
            Ok(Finalized::LeftAsIs(reason)) => reason.to_string(),
            Err(e) => e.to_string(),
        };
        tracing::warn!("recording {} left by an interrupted capture not repaired: {reason}", log_name(&path));
    }
}

enum Finalized {
    /// Missing, already final, or now final.
    Done,
    LeftAsIs(&'static str),
}

fn finalize_header(path: &Path) -> std::io::Result<Finalized> {
    let mut file = match open_recording(path, true) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Finalized::Done),
        Err(e) => return Err(e),
    };
    let len = file.metadata()?.len();
    let Some(raw) = len.checked_sub(44) else { return Ok(Finalized::LeftAsIs("shorter than a WAV header")) };
    // A capture killed in the middle of a sample leaves one byte of it.
    let whole = raw & !1;
    let Some(bytes) = u32::try_from(whole).ok().filter(|b| b / 2 <= MAX_SAMPLES) else {
        return Ok(Finalized::LeftAsIs("beyond the PCM WAV size limit"));
    };
    let mut h = [0; 44];
    file.read_exact(&mut h)?;
    if !our_layout(&h) {
        return Ok(Finalized::LeftAsIs("not a 16 kHz mono PCM recording"));
    }
    if h == header(bytes) && raw == whole {
        return Ok(Finalized::Done);
    }
    if raw != whole {
        file.set_len(44 + whole)?;
    }
    file.seek(SeekFrom::Start(0))?;
    file.write_all(&header(bytes))?;
    file.sync_all()?;
    Ok(Finalized::Done)
}

/// Whether `path` is one of our recordings whose header declares at least one sample, so a
/// standard WAV reader gets audio from it. A missing file is not reported; any other failure is.
pub(super) fn has_readable_wav(path: &Path) -> bool {
    let mut file = match open_recording(path, false) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return false,
        Err(e) => {
            tracing::warn!("recording {} not opened: {e}", log_name(path));
            return false;
        }
    };
    match data_sizes(&mut file) {
        Ok(Some((_, declared))) => declared > 0,
        Ok(None) => {
            tracing::warn!("recording {} is not a complete 16 kHz mono PCM WAV: not used", log_name(path));
            false
        }
        Err(e) => {
            tracing::warn!("recording {} not read: {e:#}", log_name(path));
            false
        }
    }
}

/// Opens one of the meeting's recordings for reading: the file positioned on its first sample, and
/// how many samples its header declares. `None` when it is missing or not one of our recordings.
pub(crate) fn open_samples(path: &Path) -> Option<(File, u32)> {
    let mut file = open_recording(path, false).ok()?;
    let (_, declared) = data_sizes(&mut file).ok().flatten()?;
    file.seek(SeekFrom::Start(44)).ok()?;
    Some((file, declared / 2))
}

/// File of a meeting's audio folder saying from which second the recording holds real sound: what
/// comes before is silence, put there when a meeting is resumed after its audio was deleted.
const RECORDED_FROM: &str = "recorded-from";

pub(super) fn mark_recorded_from(dir: &Path, seconds: f64) -> std::io::Result<()> {
    std::fs::write(dir.join(RECORDED_FROM), seconds.to_string())
}

/// 0 unless [`mark_recorded_from`] said otherwise.
pub(crate) fn recorded_from(dir: &Path) -> f64 {
    std::fs::read_to_string(dir.join(RECORDED_FROM)).ok().and_then(|s| s.trim().parse().ok()).filter(|s: &f64| s.is_finite()).unwrap_or(0.0)
}

fn open_channel(path: &Path, lang: &str) -> Result<(File, u32)> {
    let mut options = OpenOptions::new();
    options.read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options.open(path) {
        Ok(mut file) => {
            if let Some(samples) = sample_count(&mut file)? {
                file.seek(SeekFrom::End(0))?;
                return Ok((file, samples));
            }
            drop(file);
            let backup = path.with_extension(format!("corrupt-{}.wav", uuid::Uuid::new_v4()));
            std::fs::rename(path, backup)
                .with_context(|| tr(lang, "préservation de l'enregistrement invalide", "preserve invalid recording"))?;
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e).with_context(|| tr(lang, "ouverture de l'enregistrement à reprendre", "open recording for resume")),
    }
    let mut file = options.create_new(true).open(path)?;
    file.write_all(&header(0))?;
    Ok((file, 0))
}

/// Called only after the old sidecar has exited, before sending the next Start.
pub(super) fn prepare_resume(dir: &Path, last_segment_end: f64, lang: &str) -> Result<f64> {
    let samples = (last_segment_end * RATE).ceil();
    ensure!(
        samples.is_finite() && samples >= 0.0 && samples <= f64::from(MAX_SAMPLES),
        tr(lang, "la durée dépasse les limites du format WAV PCM", "recording timeline exceeds PCM WAV limits")
    );
    let mut channels = [open_channel(&dir.join("me.wav"), lang)?, open_channel(&dir.join("them.wav"), lang)?];
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "rounded up, and within 0..=MAX_SAMPLES as checked above")]
    let samples = samples as u32;
    let end = channels.iter().fold(samples, |end, (_, count)| end.max(*count));
    for (file, count) in &mut channels {
        // Extending a regular file adds zero bytes without allocating the whole gap.
        if *count < end {
            file.set_len(44 + u64::from(end) * 2)?;
        }
        file.seek(SeekFrom::Start(0))?;
        file.write_all(&header(end * 2))?;
        file.sync_all()?;
    }
    Ok(f64::from(end) / RATE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_aligns_channels_to_audio_beyond_the_last_segment() {
        let dir = tempfile::tempdir().unwrap();
        let me = dir.path().join("me.wav");
        let them = dir.path().join("them.wav");
        std::fs::write(&me, [header(0).as_slice(), &[1, 0, 2, 0, 3, 0]].concat()).unwrap();
        std::fs::write(&them, [header(2).as_slice(), &[4, 0]].concat()).unwrap();
        let offset = prepare_resume(dir.path(), 1.0 / RATE, "en").unwrap();
        assert_eq!(offset, 3.0 / RATE);
        assert_eq!(&std::fs::read(&me).unwrap()[44..], &[1, 0, 2, 0, 3, 0]);
        assert_eq!(&std::fs::read(&them).unwrap()[44..], &[4, 0, 0, 0, 0, 0]);
        assert_eq!(prepare_resume(dir.path(), 5.0 / RATE, "en").unwrap(), 5.0 / RATE);
        assert_eq!(std::fs::metadata(me).unwrap().len(), 54);
        assert_eq!(std::fs::metadata(them).unwrap().len(), 54);
    }

    #[test]
    fn corrupt_and_half_sample_recordings_are_preserved() {
        let dir = tempfile::tempdir().unwrap();
        let bytes = [header(0).as_slice(), &[1]].concat();
        std::fs::write(dir.path().join("me.wav"), &bytes).unwrap();
        prepare_resume(dir.path(), 0.0, "en").unwrap();
        let backup =
            std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().path()).find(|p| p.to_string_lossy().contains(".corrupt-")).unwrap();
        assert_eq!(std::fs::read(backup).unwrap(), bytes);
        assert!(prepare_resume(dir.path(), f64::INFINITY, "en").is_err());
    }

    #[test]
    fn crash_recording_is_finalized_without_its_half_sample() {
        let dir = tempfile::tempdir().unwrap();
        let them = dir.path().join("them.wav");
        std::fs::write(&them, [header(0).as_slice(), &[1, 0, 2, 0, 3, 0, 4]].concat()).unwrap();
        assert!(!has_readable_wav(&them), "the header written at Start declares no sample");
        repair_interrupted_recordings(dir.path());
        let repaired = std::fs::read(&them).unwrap();
        assert_eq!(repaired[..44], header(6));
        assert_eq!(u32::from_le_bytes([repaired[4], repaired[5], repaired[6], repaired[7]]), 36 + 6);
        assert_eq!(&repaired[44..], &[1, 0, 2, 0, 3, 0]);
        assert!(has_readable_wav(&them));
        repair_interrupted_recordings(dir.path());
        assert_eq!(std::fs::read(&them).unwrap(), repaired, "a finalized recording is left as it is");
        assert!(!dir.path().join("me.wav").exists(), "a missing channel is not created");
    }

    #[test]
    fn resumed_crash_recording_declares_every_sample() {
        let dir = tempfile::tempdir().unwrap();
        let me = dir.path().join("me.wav");
        std::fs::write(&me, [header(2).as_slice(), &[1, 0, 2, 0, 3, 0]].concat()).unwrap();
        assert!(has_readable_wav(&me), "samples written before the resume are readable");
        repair_interrupted_recordings(dir.path());
        assert_eq!(std::fs::read(&me).unwrap(), [header(6).as_slice(), &[1, 0, 2, 0, 3, 0]].concat());
    }

    #[test]
    fn header_ahead_of_the_samples_after_a_power_loss_is_repaired() {
        let dir = tempfile::tempdir().unwrap();
        let them = dir.path().join("them.wav");
        std::fs::write(&them, [header(8).as_slice(), &[5, 0]].concat()).unwrap();
        assert!(!has_readable_wav(&them), "declares samples that never reached the disk");
        repair_interrupted_recordings(dir.path());
        assert_eq!(std::fs::read(&them).unwrap(), [header(2).as_slice(), &[5, 0]].concat());
        assert!(has_readable_wav(&them));
    }

    #[test]
    fn empty_and_foreign_recordings_are_left_unreadable() {
        let dir = tempfile::tempdir().unwrap();
        let mut stereo = header(4);
        stereo[22] = 2;
        let cases: [Vec<u8>; 5] =
            [header(0).to_vec(), b"RIFF".to_vec(), b"not a wav".to_vec(), Vec::new(), [stereo.as_slice(), &[0; 4]].concat()];
        for case in cases {
            for name in CHANNELS {
                std::fs::write(dir.path().join(name), &case).unwrap();
            }
            repair_interrupted_recordings(dir.path());
            for name in CHANNELS {
                let path = dir.path().join(name);
                assert_eq!(std::fs::read(&path).unwrap(), case, "left as it is");
                assert!(!has_readable_wav(&path), "{case:?}");
            }
        }
        assert!(!has_readable_wav(&dir.path().join("missing.wav")));
    }

    /// Windows: creating a symbolic link needs developer mode or an administrator, which CI's
    /// runners have.
    #[test]
    fn a_linked_recording_is_not_rewritten() {
        let dir = tempfile::tempdir().unwrap();
        let elsewhere = dir.path().join("elsewhere.wav");
        let bytes = [header(0).as_slice(), &[1, 0, 2]].concat();
        std::fs::write(&elsewhere, &bytes).unwrap();
        let them = dir.path().join("them.wav");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&elsewhere, &them).unwrap();
        #[cfg(windows)]
        std::os::windows::fs::symlink_file(&elsewhere, &them).unwrap();
        repair_interrupted_recordings(dir.path());
        assert_eq!(std::fs::read(&elsewhere).unwrap(), bytes);
        std::fs::write(&elsewhere, [header(2).as_slice(), &[1, 0]].concat()).unwrap();
        assert!(!has_readable_wav(&them), "a readable target is not one of the meeting's recordings");
    }
}
