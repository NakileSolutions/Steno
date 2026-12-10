//! Command-line diagnostics: the devices, the call apps' processes and audio sessions, call
//! detection and titles (`--list-calls`, issue #962), and a
//! recording of both channels (`--spike-record`), to check capture on a real machine (issue
//! #958) without the app.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use steno_audio_common::protocol::WatchedApp;

use crate::stream::{self, Source};
use crate::{calls, targets};

pub(crate) fn list_devices() -> i32 {
    let _ = wasapi::initialize_mta();
    match crate::devices::snapshot() {
        Ok(d) => {
            println!("Microphones (input_device / set_input):");
            for i in &d.inputs {
                println!("  {} {:<40} {:<10} {}", if i.default { "*" } else { " " }, i.name, i.transport, i.id);
            }
            println!("Outputs (play.device):");
            for o in &d.outputs {
                println!("  {} {:<40} {:<10} {}", if o.default { "*" } else { " " }, o.name, o.transport, o.id);
            }
            println!(
                "Default output: {}",
                match d.default_output_headphones {
                    Some(true) => "headphones or headset (no echo cancellation)",
                    Some(false) => "loudspeakers",
                    None => "unknown type (treated as loudspeakers)",
                }
            );
            0
        }
        Err(e) => {
            eprintln!("ERROR: {e:#}");
            1
        }
    }
}

pub(crate) fn list_audio_processes(apps: &[WatchedApp]) -> i32 {
    let _ = wasapi::initialize_mta();
    let procs = match crate::processes::snapshot() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("ERROR: process list: {e:#}");
            return 1;
        }
    };
    println!("Root processes captured (process tree included):");
    let roots = targets::roots(&procs, apps);
    if roots.is_empty() {
        println!("  none: no watched app runs");
    }
    for t in &roots {
        let exe = procs.iter().find(|p| p.pid == t.pid).map_or("?", |p| p.exe.as_str());
        println!("  {:<10} {:<8} {}", t.app_id, t.pid, exe);
    }
    let table = targets::proc_table(&procs);
    println!("Active playback sessions (peak right now, 0 to 1):");
    match crate::devices::meters() {
        Ok((sessions, _)) => {
            for s in sessions {
                let exe = procs.iter().find(|p| p.pid == s.pid).map_or("?", |p| p.exe.as_str());
                let app = targets::session_owner(s.pid, &table, apps).map_or("-", |a| a.id.as_str());
                println!("  {:<8} {:<32} peak {:.3}  app {:<10} output {}", s.pid, exe, s.peak, app, s.device_id);
            }
        }
        Err(e) => eprintln!("ERROR: audio sessions: {e:#}"),
    }
    0
}

/// What call detection sees right now: the processes that record a microphone and their app,
/// each watched app's state, its windows and the title the heuristics pick. Prints window
/// titles, so only on this terminal: they never go to the log.
pub(crate) fn list_calls(apps: &[WatchedApp]) -> i32 {
    let _ = wasapi::initialize_mta();
    let procs = match crate::processes::snapshot() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("ERROR: process list: {e:#}");
            return 1;
        }
    };
    let sessions = crate::devices::recording_sessions().unwrap_or_else(|e| {
        eprintln!("ERROR: microphone sessions: {e:#}");
        vec![]
    });
    let exe = |pid: u32| procs.iter().find(|p| p.pid == pid).map_or("?", |p| p.exe.as_str());
    let table = targets::proc_table(&procs);
    println!("Processes recording a microphone:");
    if sessions.is_empty() {
        println!("  none");
    }
    for s in &sessions {
        let app = targets::session_owner(s.pid, &table, apps).map_or("-", |a| a.id.as_str());
        println!("  {:<8} {:<32} app {:<10} microphone {}", s.pid, exe(s.pid), app, s.device);
    }
    let recording: Vec<u32> = sessions.iter().map(|s| s.pid).collect();
    let windows = crate::window_titles::top_level_windows();
    for a in calls::activity(&recording, &procs, apps, std::process::id()) {
        println!(
            "{} ({}): {}, {} process(es)",
            a.app.name,
            a.app.id,
            if a.input_active { "in a call (records the microphone)" } else { "no call" },
            a.pids.len()
        );
        for w in calls::candidates(&windows, &a.pids) {
            println!(
                "  window{}{} « {} »",
                if w.is_main { " [main]" } else { "" },
                if w.is_focused { " [foreground]" } else { "" },
                w.title
            );
        }
        match calls::call_title(&a, &windows) {
            Some(t) => println!("  call title: « {t} »"),
            None => println!("  call title: none found"),
        }
    }
    0
}

/// Records `seconds` of the microphone (`me.wav`) and of the apps' sound (`them.wav`, or the
/// default output with `STENO_TAP_MODE=global`) into `dir`, printing both levels every second.
pub(crate) fn record(seconds: f64, dir: &Path, apps: &[WatchedApp]) -> i32 {
    let _ = wasapi::initialize_mta();
    let (ended_tx, ended_rx) = crossbeam_channel::unbounded();
    let me = Arc::new(Mutex::new(Vec::<f32>::new()));
    let them = Arc::new(Mutex::new(Vec::<f32>::new()));
    let sink = |buf: &Arc<Mutex<Vec<f32>>>| -> stream::DataSink {
        let b = buf.clone();
        Box::new(move |s: Vec<f32>| b.lock().unwrap_or_else(|e| e.into_inner()).extend_from_slice(&s))
    };
    let mut streams = Vec::new();
    match stream::open(1, Source::Microphone(None), sink(&me), ended_tx.clone()) {
        Ok(s) => {
            println!("microphone: {}", s.label);
            streams.push(s);
        }
        Err(e) => eprintln!("microphone: {e:#}"),
    }
    // Several apps are mixed as in protocol mode.
    let mixer = Arc::new(Mutex::new(steno_audio_common::session::Mixer::default()));
    let app_sink = |id: u64| -> stream::DataSink {
        let (m, b) = (mixer.clone(), them.clone());
        Box::new(move |s: Vec<f32>| {
            let mixed = m.lock().unwrap_or_else(|e| e.into_inner()).push(id, s);
            b.lock().unwrap_or_else(|e| e.into_inner()).extend_from_slice(&mixed);
        })
    };
    let sources: Vec<Source> = if crate::session::global_mode() {
        vec![Source::Output(None)]
    } else {
        let procs = crate::processes::snapshot().unwrap_or_default();
        let roots = targets::roots(&procs, apps);
        if roots.is_empty() {
            println!(
                "no process of {}: only the microphone is recorded",
                apps.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ")
            );
        }
        roots.into_iter().map(|t| Source::ProcessTree(t.pid)).collect()
    };
    for (id, source) in (2u64..).zip(sources) {
        match stream::open(id, source.clone(), app_sink(id), ended_tx.clone()) {
            Ok(s) => {
                println!("captured: {}", s.label);
                streams.push(s);
            }
            Err(e) => eprintln!("{source:?}: {e:#}"),
        }
    }
    let start = Instant::now();
    while start.elapsed().as_secs_f64() < seconds {
        std::thread::sleep(Duration::from_secs(1));
        for e in ended_rx.try_iter() {
            eprintln!("stream {} ended: {}", e.id, e.error);
        }
        let level = |b: &Arc<Mutex<Vec<f32>>>| {
            let v = b.lock().unwrap_or_else(|e| e.into_inner());
            steno_audio_common::levels::dbfs(&v[v.len().saturating_sub(16_000)..])
        };
        println!("{:>4.0} s  me {:>6.1} dBFS  them {:>6.1} dBFS", start.elapsed().as_secs_f64(), level(&me), level(&them));
    }
    drop(streams);
    for (name, buf) in [("me.wav", &me), ("them.wav", &them)] {
        let path = dir.join(name);
        match steno_audio_common::wav::WavWriter::create(&path, 16_000).and_then(|mut w| {
            w.append(&buf.lock().unwrap_or_else(|e| e.into_inner()))?;
            w.close()
        }) {
            Ok(()) => println!("{}", path.display()),
            Err(e) => eprintln!("{name}: {e:#}"),
        }
    }
    0
}

/// Transcribes a WAV file as the live pipeline would (Silero VAD, segmenter, Parakeet), with
/// the time each sentence took.
pub(crate) fn transcribe_file(path: &Path) -> i32 {
    use steno_audio_common::models::{self, ChannelVad, Recognizer, VAD_FRAME};
    let run = || -> anyhow::Result<()> {
        let samples = steno_audio_common::wav::load_mono_16k(path)?;
        let t = Instant::now();
        let r = Recognizer::load()?;
        println!("{} loaded in {:.1} s", models::ASR_NAME, t.elapsed().as_secs_f64());
        models::fetch_vad_model();
        let mut vad = ChannelVad::make();
        let mut seg = steno_audio_common::segmenter::UtteranceSegmenter::new(Default::default());
        let mut utterances = vec![];
        for frame in samples.chunks(VAD_FRAME) {
            let mut f = frame.to_vec();
            f.resize(VAD_FRAME, 0.0);
            let p = vad.probability(&f);
            utterances.extend(seg.push(&f, p));
        }
        utterances.extend(seg.flush());
        let mut total = 0.0;
        for u in &utterances {
            let s = Instant::now();
            let text = r.transcribe(&u.samples).unwrap_or_default();
            let el = s.elapsed().as_secs_f64();
            total += el;
            println!("[{:>7.2} – {:>7.2}] ({el:.2} s) {text}", u.t0(), u.t1());
        }
        let duration = samples.len() as f64 / 16_000.0;
        println!(
            "{} sentences, {duration:.1} s of audio transcribed in {total:.1} s (real-time factor {:.2})",
            utterances.len(),
            total / duration.max(0.001)
        );
        Ok(())
    };
    match run() {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("ERROR: {e:#}");
            1
        }
    }
}
