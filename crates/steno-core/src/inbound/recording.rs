//! Recordings the user imports (`docs/contracts.md` §9, "Imported recordings"): an audio or video
//! file picked in the app, dropped on the Meetings window or passed to `steno import`. Only its
//! path, name, size and dates are read here; its content goes to the audio sidecar, which decodes it.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

/// Extensions accepted, lowercase. The sidecar tells whether it can decode the file
/// (`file_unsupported` otherwise): WebM and Matroska only on Linux, Opus on Linux only with ffmpeg.
pub(crate) const EXTENSIONS: &[&str] =
    &["wav", "wave", "mp3", "m4a", "m4b", "aac", "mp4", "m4v", "mov", "ogg", "oga", "opus", "flac", "aif", "aiff", "caf", "webm", "mkv"];

/// Largest file accepted (a 4-hour video weighs a few gigabytes).
pub(crate) const MAX_BYTES: u64 = 20 * 1024 * 1024 * 1024;

/// A recording accepted for import.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RecordingFile {
    /// Absolute path, symbolic links resolved.
    pub path: PathBuf,
    /// File name, as shown.
    pub name: String,
    pub size: u64,
    /// Lowercase extension.
    pub extension: String,
    /// When the file was created (else last modified), if the system tells.
    pub created: Option<jiff::Timestamp>,
}

/// Checks the path of a recording to import: absolute, an existing regular file, not empty, at most
/// [`MAX_BYTES`], with an extension of [`EXTENSIONS`].
///
/// # Errors
///
/// Each refusal says why, in French (translated at the boundary).
pub(crate) fn checked(path: &str) -> Result<RecordingFile> {
    let raw = Path::new(path.trim());
    if path.trim().is_empty() || !raw.is_absolute() {
        bail!("chemin de l'enregistrement invalide");
    }
    let path = raw.canonicalize().context("enregistrement introuvable")?;
    let meta = std::fs::metadata(&path).context("enregistrement introuvable")?;
    if !meta.is_file() {
        bail!("ce n'est pas un fichier audio ou vidéo");
    }
    let extension = path.extension().and_then(|e| e.to_str()).map(str::to_lowercase).unwrap_or_default();
    if !EXTENSIONS.contains(&extension.as_str()) {
        bail!("format de fichier non pris en charge");
    }
    if meta.len() == 0 {
        bail!("ce fichier est vide");
    }
    if meta.len() > MAX_BYTES {
        bail!("enregistrement trop volumineux (plus de 20 Go)");
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let created = meta.created().or_else(|_| meta.modified()).ok().and_then(|t| jiff::Timestamp::try_from(t).ok());
    Ok(RecordingFile { path, name, size: meta.len(), extension, created })
}

/// Title a recording gets from its file name: the name without its extension, `_` and runs of
/// spaces made single spaces, on one line and at most 200 characters; "Enregistrement importé"
/// when nothing is left.
pub(crate) fn title_from_name(name: &str) -> String {
    let stem = Path::new(name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let spaced: String = stem.replace('_', " ");
    let title = super::text::single_line(&spaced, 199);
    if title.is_empty() { "Enregistrement importé".into() } else { title }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recording_is_checked_before_anything_reads_it() {
        let dir = tempfile::tempdir().unwrap();
        let ok = dir.path().join("Atelier_Hublot.M4A");
        std::fs::write(&ok, b"pas vraiment de l'audio").unwrap();
        let r = checked(ok.to_str().unwrap()).unwrap();
        assert_eq!(r.extension, "m4a");
        assert_eq!(r.name, "Atelier_Hublot.M4A");
        assert_eq!(r.size, 23);
        assert!(r.created.is_some());

        let refused = |p: &str| format!("{:#}", checked(p).unwrap_err());
        assert!(refused("relatif.mp3").contains("invalide"));
        assert!(refused("").contains("invalide"));
        assert!(refused(dir.path().join("absent.mp3").to_str().unwrap()).contains("introuvable"));
        assert!(refused(dir.path().to_str().unwrap()).contains("fichier audio"));
        let text = dir.path().join("notes.txt");
        std::fs::write(&text, b"x").unwrap();
        assert!(refused(text.to_str().unwrap()).contains("non pris en charge"));
        let empty = dir.path().join("vide.wav");
        std::fs::write(&empty, b"").unwrap();
        assert!(refused(empty.to_str().unwrap()).contains("vide"));
    }

    #[test]
    fn the_title_comes_from_the_file_name() {
        assert_eq!(title_from_name("Atelier_Hublot  2026.m4a"), "Atelier Hublot 2026");
        assert_eq!(title_from_name("point.équipe.mp3"), "point.équipe");
        assert_eq!(title_from_name(".mp3"), ".mp3");
        assert_eq!(title_from_name("___.wav"), "Enregistrement importé");
        assert_eq!(title_from_name(&format!("{}.wav", "a".repeat(300))).chars().count(), 200);
    }
}
