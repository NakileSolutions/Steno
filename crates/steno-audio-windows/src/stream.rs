//! One WASAPI capture stream on a thread of its own: a microphone, the sound of a process tree
//! (process loopback) or everything an output plays (loopback). Delivers 16 kHz mono buffers to
//! its sink until dropped, or until Windows ends it (device unplugged, process gone), which is
//! reported on the `ended` channel.
//!
//! Each stream asks WASAPI for 16 kHz mono float with automatic conversion; a client that
//! refuses it is opened again in the device's mix format (or 48 kHz stereo for process
//! loopback, which has none) and converted by [`crate::convert::Converter`]. Event-driven, with
//! a 100 ms wait: a loopback that plays nothing signals no event, and packets are read after a
//! timeout too.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::{Context, anyhow};
use crossbeam_channel::Sender;
use wasapi::{AudioCaptureClient, AudioClient, DeviceEnumerator, Direction, Handle, SampleType, StreamMode, WaveFormat};

use crate::convert::{Converter, SampleFormat, TARGET_RATE};

/// What a stream captures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Source {
    /// A microphone by endpoint id, or the default one (`None`, following its changes).
    Microphone(Option<String>),
    /// The sound of a process and of every process it started.
    ProcessTree(u32),
    /// Everything an output plays, by endpoint id, or the default output (`None`, following its
    /// changes).
    Output(Option<String>),
}

pub(crate) type DataSink = Box<dyn FnMut(Vec<f32>) + Send>;

/// A stream that Windows ended, and why.
#[derive(Debug, Clone)]
pub(crate) struct Ended {
    pub id: u64,
    pub error: String,
}

/// A running capture; dropping it stops it.
#[derive(Debug)]
pub(crate) struct Stream {
    pub id: u64,
    /// What was opened, for the log (device name, process id).
    pub label: String,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// How long `open` waits for the stream's thread to set WASAPI up.
const SETUP_TIMEOUT: Duration = Duration::from_secs(5);
/// WASAPI buffer: 200 ms, in 100 ns units.
const BUFFER_HNS: i64 = 2_000_000;

/// Opens `source` and starts delivering to `sink`. Fails when WASAPI refuses it.
pub(crate) fn open(id: u64, source: Source, sink: DataSink, ended: Sender<Ended>) -> anyhow::Result<Stream> {
    let stop = Arc::new(AtomicBool::new(false));
    let (ready_tx, ready_rx) = crossbeam_channel::bounded::<Result<String, String>>(1);
    let thread_stop = stop.clone();
    let thread = std::thread::Builder::new()
        .name(format!("steno.wasapi.{id}"))
        .spawn(move || run(id, &source, sink, &thread_stop, &ready_tx, &ended))
        .context("capture thread")?;
    let mut stream = Stream { id, label: String::new(), stop, thread: Some(thread) };
    match ready_rx.recv_timeout(SETUP_TIMEOUT) {
        Ok(Ok(label)) => {
            stream.label = label;
            Ok(stream)
        }
        Ok(Err(e)) => Err(anyhow!(e)),
        // Dropping `stream` asks the thread to stop and waits for it.
        Err(_) => Err(anyhow!("WASAPI did not answer within {} s", SETUP_TIMEOUT.as_secs())),
    }
}

struct Opened {
    client: AudioClient,
    capture: AudioCaptureClient,
    event: Handle,
    converter: Converter,
    label: String,
}

fn run(id: u64, source: &Source, mut sink: DataSink, stop: &AtomicBool, ready: &Sender<Result<String, String>>, ended: &Sender<Ended>) {
    // Each capture thread joins the process's multithreaded apartment.
    let _ = wasapi::initialize_mta();
    let mut s = match setup(source) {
        Ok(s) => s,
        Err(e) => {
            let _ = ready.send(Err(format!("{e:#}")));
            return;
        }
    };
    if let Err(e) = s.client.start_stream() {
        let _ = ready.send(Err(format!("start: {e}")));
        return;
    }
    let _ = ready.send(Ok(s.label.clone()));
    let mut bytes: VecDeque<u8> = VecDeque::new();
    let mut packet = Vec::new();
    while !stop.load(Ordering::SeqCst) {
        // A timeout is not an error: a silent loopback signals nothing.
        let _ = s.event.wait_for_event(100);
        loop {
            match s.capture.get_next_packet_size() {
                Ok(Some(0) | None) => break,
                Ok(Some(_)) => {}
                Err(e) => return finish(id, &s, ended, &e.to_string()),
            }
            if let Err(e) = s.capture.read_from_device_to_deque(&mut bytes) {
                return finish(id, &s, ended, &e.to_string());
            }
        }
        if bytes.is_empty() {
            continue;
        }
        packet.clear();
        let (a, b) = bytes.as_slices();
        packet.extend_from_slice(a);
        packet.extend_from_slice(b);
        bytes.clear();
        let out = s.converter.push(&packet);
        if !out.is_empty() {
            sink(out);
        }
    }
    let _ = s.client.stop_stream();
}

fn finish(id: u64, s: &Opened, ended: &Sender<Ended>, error: &str) {
    let _ = s.client.stop_stream();
    let _ = ended.send(Ended { id, error: error.to_string() });
}

/// A new client for `source`, not initialised yet, and what it is for the log.
fn new_client(source: &Source) -> anyhow::Result<(AudioClient, String)> {
    Ok(match source {
        Source::Microphone(Some(id)) | Source::Output(Some(id)) => {
            let device = DeviceEnumerator::new()?.get_device(id).with_context(|| format!("device {id}"))?;
            let name = device.get_friendlyname().unwrap_or_else(|_| id.clone());
            (device.get_iaudioclient()?, name)
        }
        Source::Microphone(None) => {
            let name = DeviceEnumerator::new()
                .and_then(|e| e.get_default_device(Direction::Capture))
                .and_then(|d| d.get_friendlyname())
                .unwrap_or_else(|_| "default microphone".into());
            (AudioClient::new_default_device_client(Direction::Capture)?, format!("{name} (default)"))
        }
        Source::Output(None) => {
            let name = DeviceEnumerator::new()
                .and_then(|e| e.get_default_device(Direction::Render))
                .and_then(|d| d.get_friendlyname())
                .unwrap_or_else(|_| "default output".into());
            (AudioClient::new_default_device_client(Direction::Render)?, format!("everything played on {name} (default)"))
        }
        Source::ProcessTree(pid) => (AudioClient::new_application_loopback_client(*pid, true)?, format!("process tree {pid}")),
    })
}

fn sample_format(f: &WaveFormat) -> anyhow::Result<SampleFormat> {
    match (f.get_subformat()?, f.get_bitspersample()) {
        (SampleType::Float, 32) => Ok(SampleFormat::F32),
        (SampleType::Int, 16) => Ok(SampleFormat::I16),
        (SampleType::Int, 32) => Ok(SampleFormat::I32),
        (t, bits) => Err(anyhow!("unsupported sample format: {t:?} {bits} bits")),
    }
}

fn setup(source: &Source) -> anyhow::Result<Opened> {
    let mode = StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: BUFFER_HNS };
    let wanted = WaveFormat::new(32, 32, SampleType::Float, TARGET_RATE as usize, 1, None);
    let (mut client, label) = new_client(source)?;
    let format = match client.initialize_client(&wanted, Direction::Capture, mode, None) {
        Ok(()) => wanted,
        Err(first) => {
            // A client is initialised once: a new one, in the device's own format.
            let (mut again, _) = new_client(source)?;
            let format = again.get_mixformat().unwrap_or_else(|_| WaveFormat::new(32, 32, SampleType::Float, 48_000, 2, None));
            again
                .initialize_client(&format, Direction::Capture, mode, None)
                .with_context(|| format!("16 kHz mono refused ({first}), then"))?;
            client = again;
            format
        }
    };
    let converter = Converter::new(sample_format(&format)?, format.get_nchannels(), format.get_samplespersec())
        .ok_or_else(|| anyhow!("unusable format: {format:?}"))?;
    let event = client.set_get_eventhandle()?;
    let capture = client.get_audiocaptureclient()?;
    Ok(Opened { client, capture, event, converter, label })
}

/// Plays `samples` (mono, `rate` Hz) on an output (`None`: the default one), on a thread of its
/// own; failures are logged only (the sound cue is a courtesy).
pub(crate) fn play(device: Option<String>, samples: Vec<f32>, rate: u32) {
    let spawned = std::thread::Builder::new().name("steno.play".into()).spawn(move || {
        let _ = wasapi::initialize_mta();
        if let Err(e) = play_now(device, &samples, rate) {
            steno_audio_common::log::warn(&format!("sound cue not played: {e:#}"));
        }
    });
    if let Err(e) = spawned {
        steno_audio_common::log::warn(&format!("sound cue not played: {e}"));
    }
}

fn play_now(device: Option<String>, samples: &[f32], rate: u32) -> anyhow::Result<()> {
    let mut client = match device {
        Some(id) => DeviceEnumerator::new()?.get_device(&id)?.get_iaudioclient()?,
        None => AudioClient::new_default_device_client(Direction::Render)?,
    };
    let format = WaveFormat::new(32, 32, SampleType::Float, rate as usize, 1, None);
    // One second of buffer: the whole cue (≈ 120 ms) is written at once.
    let mode = StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: 10_000_000 };
    client.initialize_client(&format, Direction::Render, mode, None)?;
    let _event = client.set_get_eventhandle()?;
    let render = client.get_audiorenderclient()?;
    let room = usize::try_from(client.get_available_space_in_frames()?).unwrap_or(0);
    let frames = &samples[..samples.len().min(room)];
    let bytes: Vec<u8> = frames.iter().flat_map(|s| s.to_le_bytes()).collect();
    render.write_to_device(&bytes, None)?;
    client.start_stream()?;
    std::thread::sleep(Duration::from_secs_f64(frames.len() as f64 / f64::from(rate.max(1))) + Duration::from_millis(100));
    client.stop_stream()?;
    Ok(())
}
