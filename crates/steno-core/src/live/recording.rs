//! Resume the two sidecar-owned PCM recordings at one exact sample boundary.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::i18n::tr;
use anyhow::{Context, Result, ensure};

const RATE: f64 = 16_000.0;
const MAX_SAMPLES: u32 = (u32::MAX - 64) / 2;

fn header(bytes: u32) -> [u8; 44] {
    let mut h = *b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\0\x7d\0\0\x02\0\x10\0data\0\0\0\0";
    h[4..8].copy_from_slice(&(36 + bytes).to_le_bytes());
    h[40..44].copy_from_slice(&bytes.to_le_bytes());
    h
}

/// Our writers use a fixed PCM header with the final data chunk extending to EOF.
/// A crash may leave stale size fields; recover every complete sample on disk.
fn sample_count(file: &mut File) -> Result<Option<u32>> {
    let len = file.metadata()?.len();
    let Some(bytes) = len.checked_sub(44).and_then(|n| u32::try_from(n).ok()) else { return Ok(None) };
    if bytes % 2 != 0 || bytes / 2 > MAX_SAMPLES {
        return Ok(None);
    }
    let mut h = [0; 44];
    file.read_exact(&mut h)?;
    let declared = u32::from_le_bytes([h[40], h[41], h[42], h[43]]);
    let riff = u32::from_le_bytes([h[4], h[5], h[6], h[7]]);
    let expected = header(bytes);
    Ok((h[..4] == expected[..4]
        && h[8..40] == expected[8..40]
        && declared % 2 == 0
        && declared <= bytes
        && riff >= 36
        && u64::from(riff) + 8 <= len)
        .then_some(bytes / 2))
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
}
