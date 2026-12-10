//! Kept meeting audio (D-004): off by default, mixed and cut, deleted with the meeting, by the
//! retention and on a switch to confidential, absent from every export. Invented data only.

use super::*;
use crate::db::NewSegment;
use crate::model::{Meeting, ProjectSettings};

/// 16 kHz mono PCM recording made of `samples`, in our writers' layout.
fn write_wav(path: &Path, samples: &[i16]) {
    let mut bytes = wav_header(u32::try_from(samples.len() * 2).unwrap()).to_vec();
    for s in samples {
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn read_wav(path: &Path) -> Vec<i16> {
    let bytes = std::fs::read(path).unwrap();
    assert_eq!(&bytes[..4], b"RIFF");
    let declared = u32::from_le_bytes(bytes[40..44].try_into().unwrap()) as usize;
    assert_eq!(declared, bytes.len() - 44, "the header declares every sample written");
    bytes[44..].chunks(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect()
}

fn core() -> Core {
    Core::new(crate::Db::open_in_memory().unwrap(), Default::default()).unwrap()
}

fn add_meeting(core: &Core, id: &str, started_at: &str, status: &str) {
    core.db()
        .insert_meeting(&Meeting {
            id: id.into(),
            title: Some("Atelier des lutins".into()),
            title_source: Some("user".into()),
            started_at: started_at.into(),
            ended_at: None,
            status: status.into(),
            confidential: false,
            agent_provider: None,
            agent_session_id: None,
            correlation: None,
            call_app: None,
            project_id: None,
        })
        .unwrap();
}

fn add_sentence(core: &Core, id: &str, t0: f64, t1: f64, text: &str, private: bool) {
    core.db()
        .insert_segment(&NewSegment {
            meeting_id: id.into(),
            ts: "2026-11-20T10:00:00+01:00".into(),
            t0: Some(t0),
            t1: Some(t1),
            channel: "me".into(),
            speaker: "Moi".into(),
            text: text.into(),
            private,
            is_echo: false,
        })
        .unwrap();
}

/// An ended meeting of 4 s recorded on both channels, with an aside from 1.5 s to 2.0 s; its audio
/// kept (encoded at once in unit tests). Returns the kept file.
fn meeting_with_kept_audio(core: &Core, id: &str, started_at: &str) -> PathBuf {
    add_meeting(core, id, started_at, "done");
    add_sentence(core, id, 0.2, 1.2, "Le hibou compte les étoiles filantes", false);
    add_sentence(core, id, 1.5, 2.0, "Je reviens, on sonne à la porte de la forge", true);
    add_sentence(core, id, 2.6, 3.8, "La licorne a retrouvé son parapluie orange", false);
    let dir = crate::paths::cache_dir().join(id);
    write_wav(&dir.join("me.wav"), &[100; 64_000]);
    write_wav(&dir.join("them.wav"), &[20; 64_000]);
    let audio = core.set_keep_audio(id, true).unwrap();
    assert_eq!(audio.state, "kept", "{audio:?}");
    let file = crate::paths::audio_dir().join(file_name(id));
    assert!(file.exists());
    file
}

/// Keeping is off by default: in the settings, for a meeting, and nothing is written.
#[test]
fn off_by_default() {
    let core = core();
    assert!(!core.settings().privacy.keep_meeting_audio);
    assert!(!crate::settings::Settings::default().privacy.keep_meeting_audio);
    add_meeting(&core, "m-off", "2026-11-20T10:00:00+01:00", "done");
    let dir = crate::paths::cache_dir().join("m-off");
    write_wav(&dir.join("me.wav"), &[1; 16_000]);
    assert_eq!(core.meeting_audio("m-off").unwrap(), MeetingAudio::off("m-off"));
    maintain(&core.inner).unwrap();
    assert!(!crate::paths::audio_dir().join(file_name("m-off")).exists());
    assert!(!core.live_state().keep_audio);
}

/// One mixed track, the asides cut (removed, not muted): 4 s minus the 0.5 s aside and its two
/// margins of 0.3 s; the sentence times map onto the cut audio.
#[test]
fn keeps_one_mixed_track_without_the_asides() {
    let core = core();
    let file = meeting_with_kept_audio(&core, "m-kept", "2026-11-20T10:00:00+01:00");
    let audio = core.meeting_audio("m-kept").unwrap();
    assert_eq!(audio.cuts, vec![[1.2, 2.3]]);
    assert!((audio.duration_s - 2.9).abs() < 1e-6, "{audio:?}");
    assert_eq!(audio.mime.as_deref(), Some("audio/wav"));
    assert_eq!(audio.bytes, std::fs::metadata(&file).unwrap().len());
    let samples = read_wav(&file);
    assert_eq!(samples.len(), 46_400);
    assert!(samples.iter().all(|s| *s == 120), "both channels mixed, nothing muted is left");
    // The sentence after the aside plays 1.1 s earlier than it was said.
    assert!((audio_time(2.6, &audio.cuts) - 1.5).abs() < 1e-9);
    assert!((audio_time(0.2, &audio.cuts) - 0.2).abs() < 1e-9);
    assert!((audio_time(1.7, &audio.cuts) - 1.2).abs() < 1e-9, "inside the cut: where it was");
    // Mixed samples are clamped, never wrapped.
    let dir = tempfile::tempdir().unwrap();
    write_wav(&dir.path().join("me.wav"), &[30_000; 10]);
    write_wav(&dir.path().join("them.wav"), &[30_000; 5]);
    assert_eq!(mix(dir.path(), &[], &dir.path().join("out.wav")).unwrap(), 10);
    assert_eq!(read_wav(&dir.path().join("out.wav")), [[i16::MAX; 5], [30_000; 5]].concat());
}

#[test]
fn overlapping_asides_make_one_cut() {
    let seg = |t0: f64, t1: f64, private: bool| Segment {
        id: 0,
        meeting_id: "m".into(),
        seq: 0,
        ts: String::new(),
        t0: Some(t0),
        t1: Some(t1),
        channel: "me".into(),
        speaker: "Moi".into(),
        text: String::new(),
        private,
        is_echo: false,
        request_id: None,
    };
    let cuts = aside_cuts(&[seg(5.0, 6.0, true), seg(0.1, 0.5, true), seg(6.2, 7.0, true), seg(8.0, 9.0, false)]);
    assert_eq!(cuts, vec![[0.0, 0.8], [4.7, 7.3]]);
}

/// The player's range requests: the whole file, a range, the end of the file, a range outside it.
#[test]
fn serves_ranges_of_the_kept_file_only() {
    let core = core();
    let file = meeting_with_kept_audio(&core, "m-play", "2026-11-20T10:00:00+01:00");
    let bytes = std::fs::read(&file).unwrap();
    let total = bytes.len() as u64;
    let whole = core.meeting_audio_chunk("m-play", None).unwrap().unwrap();
    assert_eq!((whole.status, whole.body.len() as u64, whole.content_range()), (200, total, None));
    let part = core.meeting_audio_chunk("m-play", Some("bytes=10-19")).unwrap().unwrap();
    assert_eq!((part.status, &part.body[..]), (206, &bytes[10..20]));
    assert_eq!(part.content_range().unwrap(), format!("bytes 10-19/{total}"));
    let tail = core.meeting_audio_chunk("m-play", Some("bytes=-4")).unwrap().unwrap();
    assert_eq!(&tail.body[..], &bytes[bytes.len() - 4..]);
    let open = core.meeting_audio_chunk("m-play", Some("bytes=40-")).unwrap().unwrap();
    assert_eq!(open.body.len() as u64, total - 40);
    let outside = core.meeting_audio_chunk("m-play", Some(&format!("bytes={total}-"))).unwrap().unwrap();
    assert_eq!((outside.status, outside.content_range()), (416, Some(format!("bytes */{total}"))));
    add_meeting(&core, "m-none", "2026-11-20T10:00:00+01:00", "done");
    assert!(core.meeting_audio_chunk("m-none", None).unwrap().is_none());
    assert!(core.meeting_audio_chunk("../steno", None).unwrap().is_none());
}

/// Deleted with the meeting, and by « Supprimer l'audio » (the transcript stays).
#[test]
fn deleted_with_the_meeting_and_on_request() {
    let core = core();
    let file = meeting_with_kept_audio(&core, "m-gone", "2026-11-20T10:00:00+01:00");
    core.delete_meeting("m-gone").unwrap();
    assert!(!file.exists());
    assert!(core.db().meeting_audio("m-gone").unwrap().is_none());

    let file = meeting_with_kept_audio(&core, "m-asked", "2026-11-20T10:00:00+01:00");
    let audio = core.set_keep_audio("m-asked", false).unwrap();
    assert_eq!(audio.state, "off");
    assert!(!file.exists());
    assert_eq!(core.db().segments("m-asked", true, true).unwrap().len(), 3, "the transcript stays");

    let file = meeting_with_kept_audio(&core, "m-bulk", "2026-11-20T10:00:00+01:00");
    core.delete_meetings(&["m-bulk".into()]).unwrap();
    assert!(!file.exists());

    let file = meeting_with_kept_audio(&core, "m-all", "2026-11-20T10:00:00+01:00");
    core.delete_all_data().unwrap();
    assert!(!file.exists());
}

/// The transcript retention deletes the kept audio too, the settings' and a project's.
#[test]
fn deleted_by_the_transcript_retention() {
    let core = core();
    let old = meeting_with_kept_audio(&core, "m-old", "2020-01-06T10:00:00+01:00");
    let recent = meeting_with_kept_audio(&core, "m-recent", &steno_protocol::iso8601(&jiff::ZonedDateTime::now()));
    let mut s = core.settings();
    s.privacy.transcript_retention_days = Some(30);
    core.save_settings(s).unwrap();
    let failures = crate::maintenance::run_once(&core.inner);
    assert!(failures.iter().all(|(step, _)| !step.contains("retention") && step != "kept audio"), "{failures:?}");
    assert!(!old.exists());
    assert!(core.db().meeting_audio("m-old").unwrap().is_none());
    assert!(recent.exists(), "a recent meeting keeps its audio");

    let core2 = self::core();
    let project = core2.create_project("Forge des lutins").unwrap().project.id;
    let in_project = meeting_with_kept_audio(&core2, "m-project", "2026-01-05T10:00:00+01:00");
    core2.set_meeting_project("m-project", Some(project)).unwrap();
    core2.set_project_settings(project, &ProjectSettings { retention_days: Some(30), ..Default::default() }).unwrap();
    crate::maintenance::run_once(&core2.inner);
    assert!(!in_project.exists(), "the project's retention");
}

/// Never for a confidential meeting or project, and a meeting made confidential loses it at once.
#[test]
fn never_for_a_confidential_meeting() {
    let core = core();
    let file = meeting_with_kept_audio(&core, "m-secret", "2026-11-20T10:00:00+01:00");
    core.set_confidential("m-secret", true).unwrap();
    assert!(!file.exists());
    assert_eq!(core.meeting_audio("m-secret").unwrap().state, "off");
    let err = core.set_keep_audio("m-secret", true).unwrap_err().to_string();
    assert_eq!(err, "l'audio d'une réunion confidentielle n'est jamais conservé");
    core.set_confidential("m-secret", false).unwrap();
    assert_eq!(core.meeting_audio("m-secret").unwrap().state, "off", "not back on its own");

    let project = core.create_project("Entretiens annuels").unwrap().project.id;
    let file = meeting_with_kept_audio(&core, "m-moved", "2026-11-20T10:00:00+01:00");
    core.set_project_settings(project, &ProjectSettings { confidential: true, ..Default::default() }).unwrap();
    core.set_meeting_project("m-moved", Some(project)).unwrap();
    assert!(!file.exists(), "joining a confidential project");
    assert!(core.db().meeting_audio("m-moved").unwrap().is_none());
}

/// An encoding that finishes after the meeting became confidential keeps nothing.
#[test]
fn an_encoding_overtaken_by_confidentiality_keeps_nothing() {
    let core = core();
    add_meeting(&core, "m-race", "2026-11-20T10:00:00+01:00", "live");
    core.set_keep_audio("m-race", true).unwrap();
    core.db().set_meeting_status("m-race", "done").unwrap();
    // Made confidential straight in the database, as if during the encoding.
    core.db().with(|c| c.execute("UPDATE meetings SET confidential=1 WHERE id='m-race'", [])).unwrap();
    assert!(!core.db().set_meeting_audio_file("m-race", "m-race.wav", "audio/wav", 1, 1.0, &[]).unwrap());
}

/// Turned on before the end, it is kept at the end; a recording gone means it cannot be turned on.
#[test]
fn kept_at_the_end_or_refused_without_a_recording() {
    let core = core();
    add_meeting(&core, "m-late", "2026-11-20T10:00:00+01:00", "done");
    let err = core.set_keep_audio("m-late", true).unwrap_err().to_string();
    assert_eq!(err, "l'enregistrement de cette réunion n'est plus disponible");
    add_meeting(&core, "m-planned", "2026-11-20T10:00:00+01:00", "planned");
    assert_eq!(core.set_keep_audio("m-planned", true).unwrap().state, "on");
    // A recording that never came: the reason is shown and the recording is not held.
    core.db().set_meeting_status("m-planned", "done").unwrap();
    keep(&core.inner, "m-planned");
    let audio = core.meeting_audio("m-planned").unwrap();
    assert_eq!((audio.state.as_str(), audio.error.as_deref()), ("failed", Some("l'enregistrement de la réunion n'est plus disponible")));
    assert!(!holds_recording(&core.inner, "m-planned").unwrap());
}

/// The recording stays until the audio is kept, then goes with a 0-day audio retention.
#[test]
fn the_recording_waits_for_the_kept_audio() {
    let core = core();
    add_meeting(&core, "m-wait", "2026-11-20T10:00:00+01:00", "live");
    core.set_keep_audio("m-wait", true).unwrap();
    core.db().set_meeting_status("m-wait", "done").unwrap();
    let dir = crate::paths::cache_dir().join("m-wait");
    write_wav(&dir.join("me.wav"), &[7; 16_000]);
    crate::maintenance::release_audio_if_done(&core.inner, "m-wait").unwrap();
    assert!(dir.exists(), "held while the audio is still to keep");
    keep(&core.inner, "m-wait");
    assert_eq!(core.meeting_audio("m-wait").unwrap().state, "kept");
    assert!(!dir.exists(), "released once kept");
}

/// Maintenance encodes what an interrupted end left, and removes files no meeting names.
#[test]
fn maintenance_finishes_and_cleans_up() {
    let core = core();
    add_meeting(&core, "m-left", "2026-11-20T10:00:00+01:00", "live");
    core.set_keep_audio("m-left", true).unwrap();
    core.db().set_meeting_status("m-left", "done").unwrap();
    write_wav(&crate::paths::cache_dir().join("m-left").join("them.wav"), &[3; 8_000]);
    let stray = crate::paths::audio_dir().join("m-deleted-meanwhile.ogg");
    std::fs::create_dir_all(crate::paths::audio_dir()).unwrap();
    std::fs::write(&stray, b"made-up audio").unwrap();
    maintain(&core.inner).unwrap();
    assert_eq!(core.meeting_audio("m-left").unwrap().state, "kept");
    assert!(!stray.exists());
    assert!(crate::paths::audio_dir().join(file_name("m-left")).exists());
}

/// Never part of a `.steno` file nor of an export (Markdown).
#[test]
fn absent_from_every_export() {
    let core = core();
    let file = meeting_with_kept_audio(&core, "m-export", "2026-11-20T10:00:00+01:00");
    let kept = std::fs::read(&file).unwrap();
    let steno = core.export_meeting_file("m-export", true, None).unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&steno)).unwrap();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let name = entry.name().unwrap().to_string();
        assert!(!name.contains("audio") && !name.ends_with(".wav") && !name.ends_with(".m4a") && !name.ends_with(".ogg"), "{name}");
        let mut content = Vec::new();
        entry.read_to_end(&mut content).unwrap();
        assert!(!content.windows(4).any(|w| w == b"RIFF"), "{name} holds audio");
        assert!(!String::from_utf8_lossy(&content).contains("duration_s"), "{name} names the kept audio");
    }
    let shared = crate::share::read(&steno).unwrap();
    assert!(!serde_json::to_string(&shared.meetings).unwrap().contains("audio"));
    for format in ["md", "txt"] {
        if let Ok(text) = core.export_meeting_as("m-export", format) {
            assert!(!text.contains("audio") && !text.contains(".wav"), "{format}: {text}");
        }
    }
    // The automatic export, plain and note-vault (#949): text files only, no audio linked or attached.
    for vault in [false, true] {
        let out = tempfile::tempdir().unwrap();
        let style = crate::export::AutoExportStyle { vault, wikilinks: true, me: None };
        crate::export::auto_export_as(core.db(), "m-export", out.path(), "fr", &style).unwrap().unwrap();
        for entry in std::fs::read_dir(out.path()).unwrap() {
            let path = entry.unwrap().path();
            assert_eq!(path.extension().and_then(|e| e.to_str()), Some("md"), "{path:?}");
            let text = std::fs::read_to_string(&path).unwrap();
            assert!(
                !text.contains("audio") && !text.contains(".m4a") && !text.contains(".ogg") && !text.contains("![["),
                "vault {vault}: {text}"
            );
        }
    }
    let detail = serde_json::to_string(&core.meeting_detail("m-export").unwrap().unwrap()).unwrap();
    assert!(!detail.contains("duration_s") && !detail.contains("m-export.wav"), "the meeting's data names no audio");
    assert!(!kept.is_empty());
}

/// The real encoder of macOS: an AAC file the web view plays.
#[cfg(target_os = "macos")]
#[test]
fn macos_encodes_aac() {
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("in.wav");
    #[expect(clippy::cast_possible_truncation, reason = "a sine of amplitude 8000 fits in i16")]
    let samples: Vec<i16> = (0..32_000).map(|i| ((f64::from(i) / 8.0).sin() * 8_000.0) as i16).collect();
    write_wav(&wav, &samples);
    let out = dir.path().join("out.m4a");
    encode_with_system(&wav, &out).unwrap();
    let bytes = std::fs::read(&out).unwrap();
    assert!(bytes.len() > 1_000 && bytes.len() < samples.len() * 2 / 4, "{} bytes", bytes.len());
    assert_eq!(&bytes[4..8], b"ftyp", "an MP4 container");
}

/// Ids of the meeting's sentences, by text.
fn ids_of(core: &Core, id: &str, texts: &[&str]) -> Vec<i64> {
    let segments = core.db().segments(id, true, false).unwrap();
    texts.iter().map(|t| segments.iter().find(|s| s.text == *t).unwrap().id).collect()
}

/// Resumed after a stop with its recording there (held while it may be resumed): the recording
/// goes on on the same timeline, and the next end keeps the whole meeting again: nothing of the
/// first part is lost and the second part plays at its own time.
#[test]
fn a_resumed_meeting_keeps_both_parts() {
    let core = core();
    meeting_with_kept_audio(&core, "m-resumed", "2026-11-20T10:00:00+01:00");
    add_sentence(&core, "m-resumed", 4.5, 5.5, "Le dragon a fini sa sieste", false);
    let dir = crate::paths::cache_dir().join("m-resumed");
    write_wav(&dir.join("me.wav"), &[100; 96_000]);
    write_wav(&dir.join("them.wav"), &[20; 96_000]);
    keep(&core.inner, "m-resumed");
    let audio = core.meeting_audio("m-resumed").unwrap();
    assert!((audio.duration_s - (6.0 - 1.1)).abs() < 1e-3, "{audio:?}");
    assert!(audio.no_audio.is_empty(), "every spoken sentence plays: {audio:?}");
    assert!((audio_time(4.5, &audio.cuts) - 3.4).abs() < 1e-3);
}

/// Keeping turned on only for the part after a resume, the earlier recording gone: the silence the
/// recording holds before it is cut, the later sentences play at their time, and the earlier ones
/// are marked as having no audio rather than playing something else.
#[test]
fn a_resume_without_the_earlier_recording_keeps_only_what_follows() {
    let core = core();
    add_meeting(&core, "m-resumed-alone", "2026-11-20T10:00:00+01:00", "done");
    add_sentence(&core, "m-resumed-alone", 0.5, 1.5, "Le hibou compte les étoiles filantes", false);
    add_sentence(&core, "m-resumed-alone", 2.5, 3.5, "La licorne a retrouvé son parapluie orange", false);
    let dir = crate::paths::cache_dir().join("m-resumed-alone");
    let mut samples = vec![0; 32_000];
    samples.extend([300; 32_000]);
    write_wav(&dir.join("me.wav"), &samples);
    std::fs::write(dir.join("recorded-from"), "2").unwrap();
    let audio = core.set_keep_audio("m-resumed-alone", true).unwrap();
    assert_eq!(audio.state, "kept", "{audio:?}");
    assert_eq!(audio.cuts, vec![[0.0, 2.0]]);
    assert!((audio.duration_s - 2.0).abs() < 1e-9);
    assert!((audio_time(2.5, &audio.cuts) - 0.5).abs() < 1e-9);
    assert_eq!(audio.no_audio, ids_of(&core, "m-resumed-alone", &["Le hibou compte les étoiles filantes"]));
    assert!(read_wav(&crate::paths::audio_dir().join(file_name("m-resumed-alone"))).iter().all(|s| *s == 300), "no silence kept");
}

/// Kept before, then resumed after its recording was deleted: the audio kept stays as it was, and
/// the sentences said after its end have no audio.
#[test]
fn a_resume_after_the_recording_was_deleted_keeps_the_first_part() {
    let core = core();
    meeting_with_kept_audio(&core, "m-resumed-late", "2026-11-20T10:00:00+01:00");
    let before = core.meeting_audio("m-resumed-late").unwrap();
    add_sentence(&core, "m-resumed-late", 6.0, 7.0, "Le dragon a fini sa sieste", false);
    let dir = crate::paths::cache_dir().join("m-resumed-late");
    let mut samples = vec![0; 96_000];
    samples.extend([300; 32_000]);
    write_wav(&dir.join("me.wav"), &samples);
    std::fs::write(dir.join("recorded-from"), "6").unwrap();
    keep(&core.inner, "m-resumed-late");
    let audio = core.meeting_audio("m-resumed-late").unwrap();
    assert_eq!((audio.bytes, audio.duration_s), (before.bytes, before.duration_s));
    assert_eq!(audio.no_audio, ids_of(&core, "m-resumed-late", &["Le dragon a fini sa sieste"]));
}

/// An imported recording (#952) has no kept audio: its file stays where the user keeps it, and the
/// import leaves no recording to keep. Keeping it is refused, and nothing is offered on its page.
#[test]
fn an_imported_recording_keeps_no_audio() {
    let core = core();
    let mut s = core.settings();
    s.privacy.keep_meeting_audio = true;
    core.save_settings(s).unwrap();
    let id = core
        .db()
        .insert_imported_recording(&crate::db::ImportedRecording {
            title: "Atelier des lutins".into(),
            started_at: "2026-10-05T14:00:00+02:00[Europe/Paris]".parse().unwrap(),
            duration: 12.5,
            project_id: None,
            confidential: false,
            correlation: crate::model::CorrelationMode::Auto,
            context: String::new(),
            sentences: vec![(1.0, 4.0, "Eux-1".into(), "Le hibou compte les étoiles filantes".into())],
        })
        .unwrap();
    assert_eq!(core.meeting_audio(&id).unwrap(), MeetingAudio::off(&id), "the default for new meetings is for listened ones");
    assert!(core.set_keep_audio(&id, true).is_err());
    assert_eq!(core.meeting_audio(&id).unwrap().state, "off");
}
