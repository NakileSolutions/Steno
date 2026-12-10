//! Audio of an extract (#947): its time range mapped onto the kept audio across the aside cuts,
//! the time of sentences without audio cut out, only the range written, refused without kept audio
//! and for a confidential meeting; the real tools of macOS and Linux. Invented data only.

use super::*;
use crate::db::NewSegment;
use crate::model::{Meeting, Segment};

const ID: &str = "2026-11-24-1000-atelier-des-lutins";

fn core() -> Core {
    Core::new(crate::Db::open_in_memory().unwrap(), Default::default()).unwrap()
}

fn say(core: &Core, t0: f64, t1: f64, text: &str, private: bool) -> Segment {
    core.db()
        .insert_segment(&NewSegment {
            meeting_id: ID.into(),
            ts: "2026-11-24T10:00:00+01:00".into(),
            t0: Some(t0),
            t1: Some(t1),
            channel: "them".into(),
            speaker: "Eux-1".into(),
            text: text.into(),
            private,
            is_echo: false,
        })
        .unwrap()
}

/// A 16 kHz mono WAV whose every sample says when it is in the file: tenths of a second.
fn write_timed_wav(path: &Path, seconds: f64) {
    let n = at(seconds);
    let mut bytes = wav_header(u32::try_from(n * 2).unwrap()).to_vec();
    for i in 0..n {
        bytes.extend_from_slice(&i16::try_from(i / 1_600).unwrap().to_le_bytes());
    }
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn read_samples(path: &Path) -> Vec<i16> {
    let bytes = std::fs::read(path).unwrap();
    let declared = u32::from_le_bytes(bytes[40..44].try_into().unwrap()) as usize;
    assert_eq!(declared, bytes.len() - 44, "the header declares every sample written");
    bytes[44..].chunks(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect()
}

/// The tenths of the kept file found in an exported extract, in order, each once.
fn tenths(samples: &[i16]) -> Vec<i16> {
    let mut out: Vec<i16> = samples.to_vec();
    out.dedup();
    out
}

/// A meeting of 60 s whose audio is kept: sentences at 10 s, 15 s (aside), 20 s, 25 s (merged from a
/// received file: no audio), 30 s and 40 s. The kept file is the recording minus the aside's cut.
fn meeting_with_kept_audio(core: &Core) -> Vec<Segment> {
    core.db()
        .insert_meeting(&Meeting {
            id: ID.into(),
            title: Some("Atelier des lutins".into()),
            title_source: Some("user".into()),
            started_at: "2026-11-24T10:00:00+01:00".into(),
            ended_at: Some("2026-11-24T10:01:00+01:00".into()),
            status: "done".into(),
            confidential: false,
            agent_provider: None,
            agent_session_id: None,
            correlation: None,
            call_app: None,
            project_id: None,
        })
        .unwrap();
    let s = vec![
        say(core, 10.0, 14.0, "Le hibou compte les étoiles filantes.", false),
        say(core, 15.0, 18.0, "Entre nous, la forge ferme lundi.", true),
        say(core, 20.0, 24.0, "La licorne a retrouvé son parapluie orange.", false),
        say(core, 25.0, 28.0, "Phrase reçue d'un autre ordinateur.", false),
        say(core, 30.0, 34.0, "On repeint le moulin en vert.", false),
        say(core, 40.0, 44.0, "Point suivant : la fête des lanternes.", false),
    ];
    let merged = s[3].id;
    core.db().with(|c| c.execute("UPDATE segments SET merged_from='partage-lutins' WHERE id=?1", [merged])).unwrap();
    let cuts = super::super::aside_cuts(&core.db().segments(ID, true, true).unwrap());
    assert_eq!(cuts, vec![[14.7, 18.3]]);
    let duration = 60.0 - 3.6;
    let file = crate::paths::audio_dir().join(format!("{ID}.wav"));
    write_timed_wav(&file, duration);
    assert!(core.db().keep_meeting_audio(ID).unwrap());
    let bytes = std::fs::metadata(&file).unwrap().len();
    assert!(core.db().set_meeting_audio_file(ID, &format!("{ID}.wav"), "audio/wav", bytes, duration, &cuts).unwrap());
    assert_eq!(core.meeting_audio(ID).unwrap().no_audio, vec![merged]);
    s
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn spans_are_mapped_across_the_aside_cuts() {
    let cuts = [[14.7, 18.3]];
    // Before the aside: as said, with the margins.
    let s = extract_spans(&[[10.0, 14.0]], &[], &cuts, 56.4);
    assert_eq!(s.len(), 1);
    assert!(close(s[0][0], 9.75) && close(s[0][1], 14.25), "{s:?}");
    // Across it: one piece, the aside's time already gone from the kept file.
    let s = extract_spans(&[[10.0, 14.0], [20.0, 24.0]], &[], &cuts, 56.4);
    assert_eq!(s.len(), 1, "{s:?}");
    assert!(close(s[0][0], 9.75) && close(s[0][1], 24.25 - 3.6), "{s:?}");
    // After it: shifted by the cut.
    let s = extract_spans(&[[20.0, 24.0]], &[], &cuts, 56.4);
    assert!(close(s[0][0], 19.75 - 3.6) && close(s[0][1], 24.25 - 3.6), "{s:?}");
    // A sentence without audio inside the range: its time is cut out.
    let s = extract_spans(&[[20.0, 24.0], [30.0, 34.0]], &[[25.0, 28.0]], &cuts, 56.4);
    assert_eq!(s.len(), 2, "{s:?}");
    assert!(close(s[0][1], 25.0 - 3.6) && close(s[1][0], 28.0 - 3.6), "{s:?}");
    // Bounded by the kept file; nothing when the sentences are past its end or have no time.
    let s = extract_spans(&[[50.0, 59.9]], &[], &cuts, 56.4);
    assert!(close(s[0][1], 56.4), "{s:?}");
    assert!(extract_spans(&[[70.0, 74.0]], &[], &cuts, 56.4).is_empty());
    assert!(extract_spans(&[], &[], &cuts, 56.4).is_empty());
    assert!(extract_spans(&[[f64::NAN, 3.0]], &[], &[], 56.4).is_empty());
    // A range entirely within a sentence without audio: nothing.
    assert!(extract_spans(&[[25.5, 27.0]], &[[25.0, 28.0]], &cuts, 56.4).is_empty());
}

/// The file covers the extract's range only, across the aside (never in it), and the time of a
/// merged sentence is cut out.
#[test]
fn only_the_range_is_written_without_asides_nor_sentences_without_audio() {
    let core = core();
    let s = meeting_with_kept_audio(&core);
    let out_dir = tempfile::tempdir().unwrap();

    let e = core.create_extract(ID, &[s[0].id, s[2].id], None, Some("Le parapluie")).unwrap();
    let name = core.extract_audio_file_name(e.id).unwrap();
    assert!(name.starts_with("2026-11-24-atelier-des-lutins-extrait-") && name.ends_with(".wav"), "{name}");
    let out = out_dir.path().join(&name);
    let seconds = core.write_extract_audio(e.id, &out).unwrap();
    assert!(close(seconds, 24.25 - 3.6 - 9.75), "{seconds}");
    let samples = read_samples(&out);
    assert_eq!(samples.len(), 174_400, "9.75 s to 20.65 s of the kept file");
    assert_eq!(tenths(&samples), (97..=206).collect::<Vec<i16>>(), "one continuous range, the aside already cut");

    // The merged sentence between two others: its 3 s are cut out.
    let e = core.create_extract(ID, &[s[2].id, s[3].id, s[4].id], None, None).unwrap();
    core.write_extract_audio(e.id, &out).unwrap();
    let found = tenths(&read_samples(&out));
    assert_eq!(found, (161..=213).chain(244..=306).collect::<Vec<i16>>());

    // Only sentences without audio: refused, nothing written.
    let e = core.create_extract(ID, &[s[3].id], None, None).unwrap();
    let lone = out_dir.path().join("seul.wav");
    let err = core.write_extract_audio(e.id, &lone).unwrap_err().to_string();
    assert_eq!(err, "aucune phrase de cet extrait n'a d'audio sur cet ordinateur");
    assert!(core.extract_audio_file_name(e.id).is_err());
    assert!(!lone.exists());
    // The work folder is gone.
    let left = std::fs::read_dir(std::env::temp_dir())
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("steno-extract-audio-"))
        .filter(|e| e.path().join("extract.wav").exists())
        .count();
    assert_eq!(left, 0);
}

/// No kept audio: refused, before the save window and when writing.
#[test]
fn refused_without_kept_audio() {
    let core = core();
    let s = meeting_with_kept_audio(&core);
    let e = core.create_extract(ID, &[s[0].id], None, None).unwrap();
    let out = tempfile::tempdir().unwrap();
    core.set_keep_audio(ID, false).unwrap();
    for err in [core.extract_audio_file_name(e.id).unwrap_err(), core.write_extract_audio(e.id, &out.path().join("x.wav")).unwrap_err()] {
        assert_eq!(err.to_string(), "l'audio de cette réunion n'est pas conservé sur cet ordinateur");
    }
    // Kept, but the file is missing.
    assert!(core.db().keep_meeting_audio(ID).unwrap());
    assert!(core.db().set_meeting_audio_file(ID, &format!("{ID}.wav"), "audio/wav", 10, 56.4, &[]).unwrap());
    assert!(core.extract_audio_file_name(e.id).is_err());
    assert!(core.write_extract_audio(999, &out.path().join("x.wav")).unwrap_err().to_string() == "extrait introuvable");
}

/// A confidential meeting keeps no audio and no extract (D-004); the core refuses anyway, even if
/// both were somehow left.
#[test]
fn refused_for_a_confidential_meeting() {
    let core = core();
    let s = meeting_with_kept_audio(&core);
    let e = core.create_extract(ID, &[s[0].id], None, None).unwrap();
    let out = tempfile::tempdir().unwrap();
    let file = out.path().join("secret.wav");
    // Flagged without the cascade that deletes both.
    core.db().with(|c| c.execute("UPDATE meetings SET confidential=1 WHERE id=?1", [ID])).unwrap();
    assert!(core.extract_audio_file_name(e.id).is_err());
    let err = core.write_extract_audio(e.id, &file).unwrap_err().to_string();
    assert_eq!(err, "réunion confidentielle : pas d'audio d'extrait");
    assert!(!file.exists());
    // The normal way: the extract and the kept audio are gone with it.
    core.db().with(|c| c.execute("UPDATE meetings SET confidential=0 WHERE id=?1", [ID])).unwrap();
    core.set_confidential(ID, true).unwrap();
    assert_eq!(core.write_extract_audio(e.id, &file).unwrap_err().to_string(), "extrait introuvable");
    assert!(!file.exists());
}

#[test]
fn extract_audio_errors_are_translated() {
    for fr in [
        "réunion confidentielle : pas d'audio d'extrait",
        "l'audio de cette réunion n'est pas conservé sur cet ordinateur",
        "aucune phrase de cet extrait n'a d'audio sur cet ordinateur",
        "l'audio de cet extrait est vide",
        "aucun décodeur audio trouvé (installez ffmpeg, gstreamer1.0-tools ou opus-tools)",
        "décodage de l'audio impossible : ffmpeg: exit status: 1",
        "découpe de l'audio impossible : avconvert: exit status: 1",
    ] {
        let en = crate::i18n_messages::localize("en", fr);
        assert_ne!(en, fr);
    }
}

/// The real tools: the kept format cut into a file of the same format, holding the range only.
/// macOS: `avconvert` and `afconvert`, always there. Linux: needs `ffmpeg` (or GStreamer, or
/// opus-tools); skipped without one, except on CI, which installs ffmpeg.
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn system_tools_cut_the_kept_audio() {
    let has_decoder = ["ffmpeg", "gst-launch-1.0", "opusdec"].iter().any(|p| crate::paths::resolve_program(p).is_ok());
    if cfg!(target_os = "linux") && !has_decoder {
        assert!(std::env::var_os("CI").is_none(), "ffmpeg missing on CI: the audio of an extract is untested");
        return;
    }
    let ext = if cfg!(target_os = "macos") { "m4a" } else { "ogg" };
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("in.wav");
    #[expect(clippy::cast_possible_truncation, reason = "a sine of amplitude 8000 fits in i16")]
    let samples: Vec<i16> = (0..96_000).map(|i| ((f64::from(i) / 8.0).sin() * 8_000.0) as i16).collect();
    let mut bytes = wav_header(u32::try_from(samples.len() * 2).unwrap()).to_vec();
    for s in &samples {
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    std::fs::write(&wav, bytes).unwrap();
    let kept = dir.path().join(format!("kept.{ext}"));
    super::super::encode_with_system(&wav, &kept).unwrap();

    let length = |file: &Path| {
        let pcm = dir.path().join("measure.wav");
        let n = decode_with_system(file, &[[0.0, 100.0]], &pcm, dir.path()).unwrap();
        f64::from(n) / RATE
    };
    let whole = length(&kept);
    assert!((whole - 6.0).abs() < 0.2, "kept file of {whole} s");
    for (spans, expected) in [(vec![[1.0, 3.0]], 2.0), (vec![[0.5, 1.5], [3.0, 4.0]], 2.0)] {
        let out = dir.path().join(format!("extract.{ext}"));
        let _ = std::fs::remove_file(&out);
        cut_with_system(&kept, &spans, &out, dir.path()).unwrap();
        let head = std::fs::read(&out).unwrap();
        if cfg!(target_os = "macos") {
            assert_eq!(&head[4..8], b"ftyp", "an MP4 container");
        } else {
            assert_eq!(&head[..4], b"OggS", "an Ogg container");
        }
        let got = length(&out);
        assert!((got - expected).abs() < 0.2, "{spans:?}: {got} s instead of {expected} s");
    }
    let left: Vec<_> = std::fs::read_dir(dir.path()).unwrap().flatten().map(|e| e.file_name()).collect();
    assert!(!left.iter().any(|n| n.to_string_lossy().starts_with("piece-")), "{left:?}");
}
