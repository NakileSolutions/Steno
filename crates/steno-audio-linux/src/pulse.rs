//! Accès au serveur son par l'API PulseAudio (servie aussi par PipeWire via pipewire-pulse,
//! le cas par défaut sur Ubuntu 22.04+ et Debian 12+).
//!
//! Un thread dédié possède la boucle PulseAudio et tous ses objets (non `Send`) ; le reste du
//! sidecar lui parle par un canal de requêtes ([`Pulse`]) et reçoit ses notifications par un
//! canal d'événements ([`PulseEvent`]). Il fournit :
//! - la liste des micros (sources hors moniteurs) et des sorties (puits), défauts compris ;
//! - la liste des flux des applications (lecture : sink inputs ; enregistrement : source outputs)
//!   avec leurs propriétés (PID, exécutable, nom, identifiant d'app) ;
//! - des flux d'enregistrement 16 kHz mono Float32 (le serveur rééchantillonne et mélange) : micro,
//!   moniteur d'**un seul flux d'application** (`pa_stream_set_monitor_stream`, l'équivalent du
//!   process tap de macOS) ou moniteur d'une sortie entière (plan B « global ») ;
//! - la lecture d'un court signal sur une sortie donnée.
//!
//! Si le serveur disparaît (redémarrage de PipeWire), le thread se reconnecte toutes les 2 s.
//!
//! Once connected, the thread sleeps in `poll` until the sound server or a request needs it: a
//! request wakes the main loop up through [`Waker`] (`pa_mainloop_wakeup`), so an idle sidecar
//! does not wake up every few milliseconds to look for requests.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use libpulse_binding as pa;
use pa::callbacks::ListResult;
use pa::context::subscribe::{Facility, InterestMaskSet};
use pa::context::{Context, FlagSet as CtxFlags, State as CtxState};
use pa::def::BufferAttr;
use pa::mainloop::api::{MainloopInner, MainloopInnerType};
use pa::mainloop::standard::{Mainloop, MainloopInternal};
use pa::proplist::Proplist;
use pa::sample::{Format, Spec};
use pa::stream::{FlagSet as StreamFlags, PeekResult, SeekMode, State as StreamState, Stream};
use pa::time::MicroSeconds;

use crate::devices::{NodeProps, transport};
use steno_protocol::AudioDevice;

pub(crate) const RATE: u32 = 16_000;

/// Sortie (puits) : son moniteur sert à capter un flux d'application qui y joue.
#[derive(Debug, Clone)]
pub(crate) struct SinkLite {
    pub index: u32,
    pub name: String,
    pub monitor_source: String,
    /// Casque ou écouteurs (port actif, type d'appareil, Bluetooth).
    pub headphones: bool,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct DeviceSnapshot {
    pub inputs: Vec<AudioDevice>,
    pub outputs: Vec<AudioDevice>,
    pub sinks: Vec<SinkLite>,
    pub default_source: Option<String>,
    pub default_sink: Option<String>,
}

impl DeviceSnapshot {
    /// La sortie par défaut est-elle un casque ? `None` si elle est inconnue.
    pub(crate) fn default_output_is_headphones(&self) -> Option<bool> {
        let name = self.default_sink.as_ref()?;
        self.sinks.iter().find(|s| &s.name == name).map(|s| s.headphones)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ClientKind {
    /// Flux de lecture (sink input) : l'app joue du son.
    Playback,
    /// Flux d'enregistrement (source output) sur un vrai micro : l'app écoute.
    Record,
}

/// Flux audio d'une application.
#[derive(Debug, Clone)]
pub(crate) struct AudioClient {
    pub kind: ClientKind,
    pub index: u32,
    pub pid: Option<u32>,
    pub binary: Option<String>,
    pub app_name: Option<String>,
    /// `application.id`, identifiant de portail Flatpak, etc.
    pub app_ids: Vec<String>,
    /// Lecture : index du puits où joue le flux.
    pub sink: Option<u32>,
    pub corked: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PulseEvent {
    /// Connexion établie (ou rétablie).
    Connected,
    /// Serveur perdu : tous les flux sont fermés, reconnexion en cours.
    Disconnected,
    DevicesChanged,
    ClientsChanged,
    /// Flux d'enregistrement terminé par le serveur (périphérique débranché, flux suivi fermé…).
    StreamEnded(u64),
}

/// Ce qu'enregistre un flux.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum RecordSource {
    /// Micro (`None` = source par défaut, suivie par le serveur).
    Source(Option<String>),
    /// Un flux d'application précis, via le moniteur de la sortie où il joue.
    SinkInput { index: u32, monitor_source: String },
    /// Tout le son d'une sortie (moniteur).
    Monitor(String),
}

/// Reçoit les échantillons d'un flux d'enregistrement (appelé sur le thread PulseAudio : ne doit pas bloquer).
pub(crate) type DataSink = Box<dyn FnMut(Vec<f32>) + Send>;

enum Req {
    Devices(Sender<Result<DeviceSnapshot>>),
    Clients(Sender<Result<Vec<AudioClient>>>),
    Open { id: u64, source: RecordSource, data: DataSink, reply: Sender<Result<String>> },
    Close(u64),
    Play { device: Option<String>, samples: Vec<f32>, rate: u32 },
}

/// Poignée vers le thread PulseAudio (clonable, `Send`).
#[derive(Clone)]
pub(crate) struct Pulse {
    // Declared before `_last`: the last handle drops its sender first, then wakes the thread,
    // which then finds the request channel closed and disconnects.
    tx: Sender<Req>,
    next_id: Arc<std::sync::atomic::AtomicU64>,
    waker: Waker,
    _last: Arc<WakeOnDrop>,
}

/// Wakes the PulseAudio thread up when the last [`Pulse`] handle is dropped.
struct WakeOnDrop(Waker);

impl Drop for WakeOnDrop {
    fn drop(&mut self) {
        self.0.wake();
    }
}

// The one libpulse function the binding offers only on `&mut Mainloop` (owned by the PulseAudio
// thread), declared here to call it from the other threads.
// SAFETY: the signature is the one of `<pulse/mainloop.h>`: `void pa_mainloop_wakeup(pa_mainloop *m)`,
// with `MainloopInternal` being libpulse-sys's `pa_mainloop` as the binding re-exports it.
#[expect(unsafe_code, reason = "declares pa_mainloop_wakeup, from the libpulse that libpulse-binding already links")]
unsafe extern "C" {
    fn pa_mainloop_wakeup(m: *mut MainloopInternal);
}

/// The main loop of the current connection, as a raw pointer other threads can wake up.
struct LoopPtr(*mut MainloopInternal);

// SAFETY: the pointer is only ever passed to `pa_mainloop_wakeup`, which libpulse provides to
// interrupt a poll from another thread: it writes one byte to the loop's wakeup pipe, whose file
// descriptor is set when the loop is created and never changes. It is only used under the
// `Waker` mutex while it is set, and `LoopGuard` withdraws it before the main loop can be freed.
#[expect(unsafe_code, reason = "a raw main loop pointer is not Send; only pa_mainloop_wakeup, made for other threads, uses it")]
unsafe impl Send for LoopPtr {}

/// Wakes the main loop of the current connection, from any thread; does nothing while there is
/// none (connecting, or waiting to reconnect: the thread then waits on its request channel).
#[derive(Clone, Default)]
pub(crate) struct Waker(Arc<Mutex<Option<LoopPtr>>>);

impl Waker {
    pub(crate) fn wake(&self) {
        let slot = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(ptr) = slot.as_ref() {
            ptr.wake();
        }
    }
}

impl LoopPtr {
    #[expect(unsafe_code, reason = "calls pa_mainloop_wakeup, the libpulse call meant for other threads")]
    fn wake(&self) {
        // SAFETY: `self.0` is a live main loop: a `LoopPtr` only exists in the `Waker` slot
        // between `LoopGuard::new` and its drop, which hold an `Rc` of the loop, and this runs
        // with the slot's mutex held (see `Waker::wake`), so the guard cannot withdraw it and
        // the loop cannot be freed meanwhile. `pa_mainloop_wakeup` may be called from any thread.
        unsafe { pa_mainloop_wakeup(self.0) }
    }
}

/// Publishes the main loop of a connection to the [`Waker`] for as long as it lives.
struct LoopGuard {
    waker: Waker,
    /// Keeps the main loop alive until the pointer is withdrawn (fields drop after `drop`).
    _inner: Rc<MainloopInner<MainloopInternal>>,
}

impl LoopGuard {
    fn new(waker: &Waker, ml: &Mainloop) -> LoopGuard {
        *waker.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(LoopPtr(ml._inner.get_ptr()));
        LoopGuard { waker: waker.clone(), _inner: Rc::clone(&ml._inner) }
    }
}

impl Drop for LoopGuard {
    fn drop(&mut self) {
        *self.waker.0.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

const TIMEOUT: Duration = Duration::from_secs(5);

impl Pulse {
    /// Lance le thread ; les événements arrivent sur le récepteur renvoyé.
    pub(crate) fn start() -> (Pulse, Receiver<PulseEvent>) {
        let (tx, rx) = unbounded();
        let (ev_tx, ev_rx) = unbounded();
        let waker = Waker::default();
        let thread_waker = waker.clone();
        #[expect(
            clippy::expect_used,
            reason = "spawning a thread only fails when the OS is out of threads or memory; `std::thread::spawn` panics in that case too"
        )]
        std::thread::Builder::new().name("steno.pulse".into()).spawn(move || run(rx, ev_tx, thread_waker)).expect("thread PulseAudio");
        (Pulse::new(tx, waker), ev_rx)
    }

    fn new(tx: Sender<Req>, waker: Waker) -> Pulse {
        Pulse { tx, next_id: Default::default(), _last: Arc::new(WakeOnDrop(waker.clone())), waker }
    }

    fn send(&self, req: Req) -> Result<()> {
        if self.tx.send(req).is_err() {
            bail!("thread PulseAudio arrêté");
        }
        self.waker.wake();
        Ok(())
    }

    /// Asks the PulseAudio thread, and waits for its answer.
    fn ask<T>(&self, req: impl FnOnce(Sender<Result<T>>) -> Req) -> Result<T> {
        let (tx, rx) = bounded(1);
        self.send(req(tx))?;
        let Ok(answer) = rx.recv_timeout(TIMEOUT) else { bail!("serveur son injoignable") };
        answer
    }

    pub(crate) fn devices(&self) -> Result<DeviceSnapshot> {
        self.ask(Req::Devices)
    }

    pub(crate) fn clients(&self) -> Result<Vec<AudioClient>> {
        self.ask(Req::Clients)
    }

    /// Ouvre un flux d'enregistrement ; renvoie son identifiant et le nom du périphérique réel.
    pub(crate) fn open(&self, source: RecordSource, data: DataSink) -> Result<(u64, String)> {
        self.open_within(source, data, TIMEOUT)
    }

    fn open_within(&self, source: RecordSource, data: DataSink, timeout: Duration) -> Result<(u64, String)> {
        let id = self.next_id.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        let (tx, rx) = bounded(1);
        self.send(Req::Open { id, source, data, reply: tx })?;
        let Ok(device) = rx.recv_timeout(timeout) else {
            // The thread may still serve the request later (e.g. after a slow reconnection).
            // Requests are served in order, so this close reaches it after the open: the
            // stream is never left running with nobody holding its id.
            self.close(id);
            bail!("serveur son injoignable");
        };
        let device = device?;
        Ok((id, device))
    }

    pub(crate) fn close(&self, id: u64) {
        let _ = self.send(Req::Close(id));
    }

    /// Joue des échantillons mono sur une sortie (`None` = défaut). Ne bloque pas.
    pub(crate) fn play(&self, device: Option<String>, samples: Vec<f32>, rate: u32) {
        let _ = self.send(Req::Play { device, samples, rate });
    }
}

// MARK: - Thread

struct Open {
    stream: Rc<RefCell<Stream>>,
}

fn prop(p: &Proplist, k: &str) -> Option<String> {
    p.get_str(k).filter(|s| !s.trim().is_empty())
}

fn node_props(name: &str, p: &Proplist, driver: Option<&str>) -> NodeProps {
    NodeProps {
        name: name.to_string(),
        bus: prop(p, "device.bus"),
        api: prop(p, "device.api"),
        // PipeWire spells the key with a hyphen; pipewire-pulse may pass it through as is.
        form_factor: prop(p, "device.form_factor").or_else(|| prop(p, "device.form-factor")),
        class: prop(p, "device.class"),
        driver: driver.map(String::from).or_else(|| prop(p, "node.driver")),
        profile: prop(p, "device.profile.name"),
    }
}

fn client_props(p: &Proplist) -> (Option<u32>, Option<String>, Option<String>, Vec<String>) {
    let pid = prop(p, "application.process.id").and_then(|s| s.trim().parse().ok());
    let binary = prop(p, "application.process.binary");
    let name = prop(p, "application.name");
    let ids = ["application.id", "pipewire.access.portal.app_id", "application.flatpak.id", "application.icon_name"]
        .iter()
        .filter_map(|k| prop(p, k))
        .collect();
    (pid, binary, name, ids)
}

fn run(rx: Receiver<Req>, events: Sender<PulseEvent>, waker: Waker) {
    let mut announced_down = false;
    loop {
        let mut connected = false;
        let result = session(&rx, &events, &waker, &mut connected);
        if connected {
            announced_down = false;
        }
        match result {
            Ok(()) => return, // canal de requêtes fermé : arrêt
            Err(e) => {
                if !announced_down {
                    steno_audio_common::log::warn(&format!("serveur son : {e:#} ; nouvel essai toutes les 2 s"));
                    announced_down = true;
                }
                let _ = events.send(PulseEvent::Disconnected);
            }
        }
        // En attendant : répondre aux requêtes par une erreur, sans bloquer les appelants.
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) {
            match rx.recv_timeout(left) {
                Ok(req) => fail(req),
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => break,
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

fn fail(req: Req) {
    let e = || anyhow!("serveur son indisponible (PulseAudio / PipeWire)");
    match req {
        Req::Devices(r) => drop(r.send(Err(e()))),
        Req::Clients(r) => drop(r.send(Err(e()))),
        Req::Open { reply, .. } => drop(reply.send(Err(e()))),
        Req::Close(_) | Req::Play { .. } => {}
    }
}

/// Une connexion : renvoie `Ok` quand le canal de requêtes est fermé, `Err` si le serveur est perdu.
fn session(rx: &Receiver<Req>, events: &Sender<PulseEvent>, waker: &Waker, connected: &mut bool) -> Result<()> {
    let mut ml = Mainloop::new().ok_or_else(|| anyhow!("boucle PulseAudio"))?;
    // Requests are answered with an error until the connection is ready (`run` does the same
    // between connections), so the thread does not need waking up before.
    let mut pl = Proplist::new().ok_or_else(|| anyhow!("proplist"))?;
    let _ = pl.set_str("application.name", "Sténo");
    let _ = pl.set_str("application.id", "app.getsteno.steno");
    let _ = pl.set_str("application.icon_name", "steno");
    let ctx = Rc::new(RefCell::new(Context::new_with_proplist(&ml, "Sténo", &pl).ok_or_else(|| anyhow!("contexte PulseAudio"))?));
    ctx.borrow_mut().connect(None, CtxFlags::NOFLAGS, None).map_err(|e| anyhow!("connexion : {e}"))?;
    let started = std::time::Instant::now();
    loop {
        // Connecting (10 s at most): the state is checked every 20 ms.
        iterate(&mut ml, Some(MicroSeconds(20_000)))?;
        match ctx.borrow().get_state() {
            CtxState::Ready => break,
            CtxState::Failed | CtxState::Terminated => return Err(anyhow!("connexion refusée")),
            _ => {}
        }
        if started.elapsed() > Duration::from_secs(10) {
            return Err(anyhow!("délai de connexion dépassé"));
        }
    }
    *connected = true;
    steno_audio_common::log::info("serveur son connecté");
    let _ = events.send(PulseEvent::Connected);

    {
        let ev = events.clone();
        ctx.borrow_mut().set_subscribe_callback(Some(Box::new(move |facility, _op, _idx| {
            let e = match facility {
                Some(Facility::Sink) | Some(Facility::Source) | Some(Facility::Server) | Some(Facility::Card) => PulseEvent::DevicesChanged,
                Some(Facility::SinkInput) | Some(Facility::SourceOutput) => PulseEvent::ClientsChanged,
                _ => return,
            };
            let _ = ev.send(e);
        })));
        let mask = InterestMaskSet::SINK
            | InterestMaskSet::SOURCE
            | InterestMaskSet::SINK_INPUT
            | InterestMaskSet::SOURCE_OUTPUT
            | InterestMaskSet::SERVER
            | InterestMaskSet::CARD;
        ctx.borrow_mut().subscribe(mask, |_| {});
    }

    let mut streams: HashMap<u64, Open> = HashMap::new();
    let ended: Rc<RefCell<Vec<u64>>> = Rc::new(RefCell::new(vec![]));
    let mut players: Vec<Rc<RefCell<Stream>>> = vec![];
    let _guard = LoopGuard::new(waker, &ml);

    loop {
        wait_for_work(&mut ml, rx)?;
        if !matches!(ctx.borrow().get_state(), CtxState::Ready) {
            for id in streams.keys() {
                let _ = events.send(PulseEvent::StreamEnded(*id));
            }
            return Err(anyhow!("connexion perdue"));
        }
        for id in ended.borrow_mut().drain(..) {
            if let Some(o) = streams.remove(&id) {
                let _ = o.stream.borrow_mut().disconnect();
                let _ = events.send(PulseEvent::StreamEnded(id));
            }
        }
        players.retain(|p| !matches!(p.borrow().get_state(), StreamState::Terminated | StreamState::Failed));
        loop {
            let req = match rx.try_recv() {
                Ok(r) => r,
                Err(crossbeam_channel::TryRecvError::Empty) => break,
                Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    for (_, o) in streams.drain() {
                        let _ = o.stream.borrow_mut().disconnect();
                    }
                    ctx.borrow_mut().disconnect();
                    return Ok(());
                }
            };
            serve(&mut Live { ctx: &ctx, ended: &ended, players: &mut players }, &mut streams, req);
        }
    }
}

/// What serving a request needs from the sound server: [`Live`] drives PulseAudio, the tests
/// use a fake that needs no sound server.
trait Server {
    /// An open recording stream.
    type Stream;
    fn devices(&mut self, reply: Sender<Result<DeviceSnapshot>>);
    fn clients(&mut self, reply: Sender<Result<Vec<AudioClient>>>);
    fn open(&mut self, id: u64, source: &RecordSource, data: DataSink) -> Result<(Self::Stream, String)>;
    /// Stops a recording stream: its data sink is not called any more.
    fn close(&mut self, stream: Self::Stream);
    fn play(&mut self, device: Option<&str>, samples: Vec<f32>, rate: u32);
}

/// Serves one request; `streams` holds the open recording streams, by id.
fn serve<S: Server>(server: &mut S, streams: &mut HashMap<u64, S::Stream>, req: Req) {
    match req {
        Req::Devices(reply) => server.devices(reply),
        Req::Clients(reply) => server.clients(reply),
        Req::Open { id, source, data, reply } => match server.open(id, &source, data) {
            Ok((stream, device)) => {
                if reply.send(Ok(device)).is_ok() {
                    streams.insert(id, stream);
                } else {
                    // The caller stopped waiting (timeout) and never learned this id: nothing
                    // would ever close the stream, so close it now.
                    steno_audio_common::log::warn(&format!("recording stream {id} opened after its caller gave up; closing it"));
                    server.close(stream);
                }
            }
            Err(e) => drop(reply.send(Err(e))),
        },
        Req::Close(id) => {
            if let Some(stream) = streams.remove(&id) {
                server.close(stream);
            }
        }
        Req::Play { device, samples, rate } => server.play(device.as_deref(), samples, rate),
    }
}

/// The PulseAudio connection of a [`session`].
struct Live<'a> {
    ctx: &'a Rc<RefCell<Context>>,
    ended: &'a Rc<RefCell<Vec<u64>>>,
    players: &'a mut Vec<Rc<RefCell<Stream>>>,
}

impl Server for Live<'_> {
    type Stream = Open;

    fn devices(&mut self, reply: Sender<Result<DeviceSnapshot>>) {
        list_devices(self.ctx, reply);
    }

    fn clients(&mut self, reply: Sender<Result<Vec<AudioClient>>>) {
        list_clients(self.ctx, reply);
    }

    fn open(&mut self, id: u64, source: &RecordSource, data: DataSink) -> Result<(Open, String)> {
        let (stream, device) = open_record(self.ctx, id, source, data, self.ended.clone())?;
        Ok((Open { stream }, device))
    }

    fn close(&mut self, stream: Open) {
        let mut s = stream.stream.borrow_mut();
        s.set_read_callback(None);
        s.set_state_callback(None);
        let _ = s.disconnect();
    }

    fn play(&mut self, device: Option<&str>, samples: Vec<f32>, rate: u32) {
        match play(self.ctx, device, samples, rate) {
            Ok(s) => self.players.push(s),
            Err(e) => steno_audio_common::log::warn(&format!("signal sonore : {e:#}")),
        }
    }
}

/// One main loop iteration, polling at most `timeout` (`None`: until an event or a wakeup).
fn iterate(ml: &mut Mainloop, timeout: Option<MicroSeconds>) -> Result<()> {
    ml.prepare(timeout).map_err(|e| anyhow!("boucle PulseAudio : {e}"))?;
    ml.poll().map_err(|e| anyhow!("boucle PulseAudio : {e}"))?;
    ml.dispatch().map_err(|e| anyhow!("boucle PulseAudio : {e}"))?;
    Ok(())
}

/// One main loop iteration that sleeps until the sound server sends something or a request
/// arrives (the sender wakes the loop up, [`Waker`]).
fn wait_for_work(ml: &mut Mainloop, rx: &Receiver<Req>) -> Result<()> {
    ml.prepare(None).map_err(|e| anyhow!("boucle PulseAudio : {e}"))?;
    // A request sent since the channel was last emptied may have had its wakeup cleared by
    // `prepare`: wake the loop up again so `poll` returns at once. A later one wakes it itself.
    if !rx.is_empty() {
        ml.wakeup();
    }
    ml.poll().map_err(|e| anyhow!("boucle PulseAudio : {e}"))?;
    ml.dispatch().map_err(|e| anyhow!("boucle PulseAudio : {e}"))?;
    Ok(())
}

#[derive(Default)]
struct DevAcc {
    snap: DeviceSnapshot,
    pending: u8,
    error: Option<String>,
}

fn list_devices(ctx: &Rc<RefCell<Context>>, reply: Sender<Result<DeviceSnapshot>>) {
    let acc = Rc::new(RefCell::new(DevAcc { pending: 3, ..Default::default() }));
    let reply = Rc::new(reply);
    let finish = {
        let acc = acc.clone();
        let reply = reply.clone();
        move || {
            let mut a = acc.borrow_mut();
            a.pending -= 1;
            if a.pending == 0 {
                if let Some(e) = a.error.take() {
                    let _ = reply.send(Err(anyhow!(e)));
                    return;
                }
                let mut snap = std::mem::take(&mut a.snap);
                let ds = snap.default_source.clone();
                let dk = snap.default_sink.clone();
                for d in snap.inputs.iter_mut() {
                    d.default = Some(&d.id) == ds.as_ref();
                }
                for d in snap.outputs.iter_mut() {
                    d.default = Some(&d.id) == dk.as_ref();
                }
                snap.inputs = crate::devices::cleaned(snap.inputs);
                snap.outputs = crate::devices::cleaned(snap.outputs);
                let _ = reply.send(Ok(snap));
            }
        }
    };
    let finish = Rc::new(finish);
    let intro = ctx.borrow().introspect();
    {
        let (acc, finish) = (acc.clone(), finish.clone());
        intro.get_server_info(move |info| {
            {
                let mut a = acc.borrow_mut();
                a.snap.default_source = info.default_source_name.as_ref().map(|s| s.to_string());
                a.snap.default_sink = info.default_sink_name.as_ref().map(|s| s.to_string());
            }
            finish();
        });
    }
    {
        let (acc, finish) = (acc.clone(), finish.clone());
        intro.get_source_info_list(move |r| match r {
            ListResult::Item(s) => {
                // Les moniteurs (son d'une sortie) ne sont pas des micros.
                if s.monitor_of_sink.is_some() {
                    return;
                }
                let name = s.name.as_deref().unwrap_or("").to_string();
                let props = node_props(&name, &s.proplist, s.driver.as_deref());
                acc.borrow_mut().snap.inputs.push(AudioDevice {
                    id: name.clone(),
                    name: s.description.as_deref().unwrap_or(&name).to_string(),
                    default: false,
                    transport: transport(&props).into(),
                });
            }
            ListResult::End => finish(),
            ListResult::Error => {
                acc.borrow_mut().error = Some("liste des micros".into());
                finish();
            }
        });
    }
    {
        let (acc, finish) = (acc.clone(), finish.clone());
        intro.get_sink_info_list(move |r| match r {
            ListResult::Item(s) => {
                let name = s.name.as_deref().unwrap_or("").to_string();
                let props = node_props(&name, &s.proplist, s.driver.as_deref());
                let mut a = acc.borrow_mut();
                let port = s.active_port.as_ref().and_then(|p| p.name.as_deref().map(String::from));
                let headphones = crate::devices::is_headphones(&props, port.as_deref());
                a.snap.sinks.push(SinkLite {
                    index: s.index,
                    name: name.clone(),
                    monitor_source: s.monitor_source_name.as_deref().unwrap_or("").to_string(),
                    headphones,
                });
                a.snap.outputs.push(AudioDevice {
                    id: name.clone(),
                    name: s.description.as_deref().unwrap_or(&name).to_string(),
                    default: false,
                    transport: transport(&props).into(),
                });
            }
            ListResult::End => finish(),
            ListResult::Error => {
                acc.borrow_mut().error = Some("liste des sorties".into());
                finish();
            }
        });
    }
}

#[derive(Default)]
struct CliAcc {
    clients: Vec<AudioClient>,
    /// Source outputs : (client, index de la source).
    records: Vec<(AudioClient, u32)>,
    monitor_sources: Vec<u32>,
    pending: u8,
    error: Option<String>,
}

fn list_clients(ctx: &Rc<RefCell<Context>>, reply: Sender<Result<Vec<AudioClient>>>) {
    let acc = Rc::new(RefCell::new(CliAcc { pending: 3, ..Default::default() }));
    let finish = {
        let acc = acc.clone();
        Rc::new(move || {
            let mut a = acc.borrow_mut();
            a.pending -= 1;
            if a.pending == 0 {
                if let Some(e) = a.error.take() {
                    let _ = reply.send(Err(anyhow!(e)));
                    return;
                }
                let mut out = std::mem::take(&mut a.clients);
                let monitors = std::mem::take(&mut a.monitor_sources);
                // Un enregistrement du moniteur d'une sortie (capture d'écran, autre outil de
                // transcription…) n'est pas un usage du micro.
                out.extend(std::mem::take(&mut a.records).into_iter().filter(|(_, src)| !monitors.contains(src)).map(|(c, _)| c));
                let _ = reply.send(Ok(out));
            }
        })
    };
    let intro = ctx.borrow().introspect();
    {
        let (acc, finish) = (acc.clone(), finish.clone());
        intro.get_sink_input_info_list(move |r| match r {
            ListResult::Item(i) => {
                let (pid, binary, app_name, app_ids) = client_props(&i.proplist);
                acc.borrow_mut().clients.push(AudioClient {
                    kind: ClientKind::Playback,
                    index: i.index,
                    pid,
                    binary,
                    app_name,
                    app_ids,
                    sink: Some(i.sink),
                    corked: i.corked,
                });
            }
            ListResult::End => finish(),
            ListResult::Error => {
                acc.borrow_mut().error = Some("liste des flux de lecture".into());
                finish();
            }
        });
    }
    {
        let (acc, finish) = (acc.clone(), finish.clone());
        intro.get_source_output_info_list(move |r| match r {
            ListResult::Item(o) => {
                let (pid, binary, app_name, app_ids) = client_props(&o.proplist);
                acc.borrow_mut().records.push((
                    AudioClient { kind: ClientKind::Record, index: o.index, pid, binary, app_name, app_ids, sink: None, corked: o.corked },
                    o.source,
                ));
            }
            ListResult::End => finish(),
            ListResult::Error => {
                acc.borrow_mut().error = Some("liste des flux d'enregistrement".into());
                finish();
            }
        });
    }
    {
        let (acc, finish) = (acc.clone(), finish.clone());
        intro.get_source_info_list(move |r| match r {
            ListResult::Item(s) => {
                if s.monitor_of_sink.is_some() {
                    acc.borrow_mut().monitor_sources.push(s.index);
                }
            }
            ListResult::End => finish(),
            ListResult::Error => {
                acc.borrow_mut().error = Some("liste des sources".into());
                finish();
            }
        });
    }
}

fn spec(rate: u32) -> Spec {
    Spec { format: Format::F32le, rate, channels: 1 }
}

fn open_record(
    ctx: &Rc<RefCell<Context>>,
    id: u64,
    source: &RecordSource,
    mut data: DataSink,
    ended: Rc<RefCell<Vec<u64>>>,
) -> Result<(Rc<RefCell<Stream>>, String)> {
    let name = match source {
        RecordSource::Source(_) => "Sténo — micro",
        RecordSource::SinkInput { .. } => "Sténo — son de l'appel",
        RecordSource::Monitor(_) => "Sténo — son du système",
    };
    let mut pl = Proplist::new().ok_or_else(|| anyhow!("proplist"))?;
    let _ = pl.set_str("media.role", "phone");
    // Les flux de capture du son des apps ne doivent jamais apparaître comme un usage du micro.
    if !matches!(source, RecordSource::Source(_)) {
        let _ = pl.set_str("stream.monitor", "true");
    }
    let stream =
        Stream::new_with_proplist(&mut ctx.borrow_mut(), name, &spec(RATE), None, &mut pl).ok_or_else(|| anyhow!("création du flux"))?;
    let stream = Rc::new(RefCell::new(stream));
    let device: Option<String> = match source {
        RecordSource::Source(d) => d.clone(),
        RecordSource::SinkInput { index, monitor_source } => {
            stream.borrow_mut().set_monitor_stream(*index).map_err(|e| anyhow!("flux suivi : {e}"))?;
            Some(monitor_source.clone())
        }
        RecordSource::Monitor(m) => Some(m.clone()),
    };
    // Fragments de 20 ms : latence faible, réveils raisonnables.
    let attr = BufferAttr { maxlength: u32::MAX, tlength: u32::MAX, prebuf: u32::MAX, minreq: u32::MAX, fragsize: RATE / 50 * 4 };
    let mut flags = StreamFlags::ADJUST_LATENCY;
    if !matches!(source, RecordSource::Source(None)) {
        flags |= StreamFlags::DONT_MOVE;
    }
    stream.borrow_mut().connect_record(device.as_deref(), Some(&attr), flags).map_err(|e| anyhow!("connexion du flux : {e}"))?;
    {
        let weak = Rc::downgrade(&stream);
        stream.borrow_mut().set_read_callback(Some(Box::new(move |_n| {
            let Some(s) = weak.upgrade() else { return };
            // Rappel appelé depuis la boucle : le flux n'est pas emprunté ailleurs à ce moment.
            let Ok(mut s) = s.try_borrow_mut() else { return };
            loop {
                match s.peek() {
                    Ok(PeekResult::Data(bytes)) => {
                        let samples: Vec<f32> = bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
                        data(samples);
                        let _ = s.discard();
                    }
                    Ok(PeekResult::Hole(_)) => {
                        let _ = s.discard();
                    }
                    Ok(PeekResult::Empty) | Err(_) => break,
                }
            }
        })));
    }
    {
        let weak = Rc::downgrade(&stream);
        stream.borrow_mut().set_state_callback(Some(Box::new(move || {
            let Some(s) = weak.upgrade() else { return };
            let Ok(s) = s.try_borrow() else { return };
            if matches!(s.get_state(), StreamState::Failed | StreamState::Terminated) {
                ended.borrow_mut().push(id);
            }
        })));
    }
    let label = device.clone().unwrap_or_else(|| "défaut".into());
    Ok((stream, label))
}

fn play(ctx: &Rc<RefCell<Context>>, device: Option<&str>, samples: Vec<f32>, rate: u32) -> Result<Rc<RefCell<Stream>>> {
    let mut pl = Proplist::new().ok_or_else(|| anyhow!("proplist"))?;
    let _ = pl.set_str("media.role", "event");
    let stream = Stream::new_with_proplist(&mut ctx.borrow_mut(), "Sténo — signal", &spec(rate), None, &mut pl)
        .ok_or_else(|| anyhow!("création du flux"))?;
    let stream = Rc::new(RefCell::new(stream));
    let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    let pending = Rc::new(RefCell::new(Some(bytes)));
    {
        let weak = Rc::downgrade(&stream);
        let pending = pending.clone();
        stream.borrow_mut().set_write_callback(Some(Box::new(move |_n| {
            let Some(s) = weak.upgrade() else { return };
            let Ok(mut s) = s.try_borrow_mut() else { return };
            if let Some(data) = pending.borrow_mut().take() {
                let _ = s.write_copy(&data, 0, SeekMode::Relative);
                let w2 = weak.clone();
                let _ = s.drain(Some(Box::new(move |_ok| {
                    if let Some(s) = w2.upgrade()
                        && let Ok(mut s) = s.try_borrow_mut()
                    {
                        let _ = s.disconnect();
                    }
                })));
            }
        })));
    }
    stream.borrow_mut().connect_playback(device, None, StreamFlags::NOFLAGS, None, None).map_err(|e| anyhow!("lecture : {e}"))?;
    Ok(stream)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex, Weak};

    /// Runs [`wait_for_work`] once on a fresh main loop (no sound server needed) in a thread, with
    /// the loop published to `waker`, after `before` ran there; the receiver gets `()` once
    /// `wait_for_work` returns. Answers `ready` once the thread is about to wait.
    fn waiting_loop(waker: Waker, rx: Receiver<Req>, before: impl FnOnce() + Send + 'static) -> (Receiver<()>, Receiver<()>) {
        let (ready_tx, ready) = bounded(1);
        let (done_tx, done) = bounded(1);
        std::thread::spawn(move || {
            let mut ml = Mainloop::new().unwrap();
            let _guard = LoopGuard::new(&waker, &ml);
            before();
            ready_tx.send(()).unwrap();
            wait_for_work(&mut ml, &rx).unwrap();
            let _ = done_tx.send(());
        });
        (ready, done)
    }

    #[test]
    fn a_request_wakes_the_idle_main_loop_up() {
        let waker = Waker::default();
        let (tx, rx) = unbounded();
        let pulse = Pulse::new(tx, waker.clone());
        let (ready, done) = waiting_loop(waker, rx.clone(), || {});
        ready.recv().unwrap();
        // The loop sleeps without a timeout: only the request's wakeup ends its poll.
        std::thread::sleep(Duration::from_millis(200));
        assert!(done.try_recv().is_err(), "the idle loop woke up on its own");
        pulse.close(7);
        assert!(done.recv_timeout(Duration::from_secs(5)).is_ok(), "the request did not wake the loop up");
        assert!(matches!(rx.try_recv(), Ok(Req::Close(7))));
    }

    #[test]
    fn a_request_queued_before_the_wait_does_not_wait() {
        let (tx, rx) = unbounded();
        // Queued without any wakeup (no loop published yet): the wait must notice it.
        let pulse = Pulse::new(tx, Waker::default());
        pulse.close(3);
        let (_ready, done) = waiting_loop(Waker::default(), rx, || {});
        assert!(done.recv_timeout(Duration::from_secs(5)).is_ok(), "a queued request waited for a sound server event");
    }

    #[test]
    fn dropping_the_last_handle_wakes_the_loop_up_to_disconnect() {
        let waker = Waker::default();
        let (tx, rx) = unbounded();
        let pulse = Pulse::new(tx, waker.clone());
        let copy = pulse.clone();
        let (ready, done) = waiting_loop(waker, rx.clone(), || {});
        ready.recv().unwrap();
        drop(copy);
        std::thread::sleep(Duration::from_millis(100));
        assert!(done.try_recv().is_err(), "a handle is left: nothing to do");
        drop(pulse);
        assert!(done.recv_timeout(Duration::from_secs(5)).is_ok());
        assert!(matches!(rx.try_recv(), Err(crossbeam_channel::TryRecvError::Disconnected)));
    }

    #[test]
    fn the_waker_forgets_a_main_loop_that_is_gone() {
        let waker = Waker::default();
        waker.wake(); // no loop yet: nothing happens
        {
            let ml = Mainloop::new().unwrap();
            let _guard = LoopGuard::new(&waker, &ml);
            assert!(waker.0.lock().unwrap().is_some());
            waker.wake();
        }
        assert!(waker.0.lock().unwrap().is_none());
        waker.wake();
    }

    /// A recording stream of [`FakeServer`]: like a real stream keeps its read callback, it
    /// keeps the data sink until it is closed.
    struct FakeStream {
        id: u64,
        _data: DataSink,
    }

    /// A sound server that opens every stream and records which ones were closed.
    #[derive(Default)]
    struct FakeServer {
        opened: Vec<u64>,
        closed: Vec<u64>,
    }

    impl Server for FakeServer {
        type Stream = FakeStream;

        fn devices(&mut self, reply: Sender<Result<DeviceSnapshot>>) {
            let _ = reply.send(Ok(DeviceSnapshot::default()));
        }

        fn clients(&mut self, reply: Sender<Result<Vec<AudioClient>>>) {
            let _ = reply.send(Ok(vec![]));
        }

        fn open(&mut self, id: u64, _source: &RecordSource, data: DataSink) -> Result<(FakeStream, String)> {
            self.opened.push(id);
            Ok((FakeStream { id, _data: data }, "fake-mic".into()))
        }

        fn close(&mut self, stream: FakeStream) {
            self.closed.push(stream.id);
        }

        fn play(&mut self, _device: Option<&str>, _samples: Vec<f32>, _rate: u32) {}
    }

    /// A data sink filling a buffer, and a handle telling whether the sink is still alive
    /// (held by an open stream).
    fn sink() -> (DataSink, Weak<Mutex<Vec<f32>>>) {
        let buf = Arc::new(Mutex::new(vec![]));
        let alive = Arc::downgrade(&buf);
        (Box::new(move |s: Vec<f32>| buf.lock().unwrap().extend(s)), alive)
    }

    #[test]
    fn open_whose_caller_gave_up_is_closed_at_once() {
        let mut server = FakeServer::default();
        let mut streams = HashMap::new();
        let (data, alive) = sink();
        let (reply, rx) = bounded(1);
        drop(rx); // the caller timed out before the request was served
        serve(&mut server, &mut streams, Req::Open { id: 7, source: RecordSource::Source(None), data, reply });
        assert_eq!(server.opened, vec![7]);
        assert_eq!(server.closed, vec![7]);
        assert!(streams.is_empty());
        assert!(alive.upgrade().is_none(), "the data sink must be dropped with the stream");
    }

    #[test]
    fn open_with_a_waiting_caller_is_kept_until_closed() {
        let mut server = FakeServer::default();
        let mut streams = HashMap::new();
        let (data, alive) = sink();
        let (reply, rx) = bounded(1);
        serve(&mut server, &mut streams, Req::Open { id: 3, source: RecordSource::Monitor("fake-monitor".into()), data, reply });
        assert_eq!(rx.try_recv().unwrap().unwrap(), "fake-mic");
        assert!(streams.contains_key(&3));
        assert!(server.closed.is_empty());
        assert!(alive.upgrade().is_some());

        serve(&mut server, &mut streams, Req::Close(3));
        assert_eq!(server.closed, vec![3]);
        assert!(streams.is_empty());
        assert!(alive.upgrade().is_none());
    }

    #[test]
    fn open_that_times_out_queues_a_close_for_its_id() {
        let (tx, rx) = unbounded();
        let pulse = Pulse::new(tx, Waker::default());
        let (data, _alive) = sink();
        assert!(pulse.open_within(RecordSource::Source(None), data, Duration::from_millis(10)).is_err());

        // The thread serves both requests late, in order: the stream ends up closed even if the
        // reply could still be delivered (caller dropping its receiver just after the timeout).
        let mut server = FakeServer::default();
        let mut streams = HashMap::new();
        let mut seen = vec![];
        while let Ok(req) = rx.try_recv() {
            match &req {
                Req::Open { id, .. } => seen.push(("open", *id)),
                Req::Close(id) => seen.push(("close", *id)),
                _ => {}
            }
            serve(&mut server, &mut streams, req);
        }
        assert_eq!(seen, vec![("open", 1), ("close", 1)]);
        assert_eq!(server.closed, vec![1]);
        assert!(streams.is_empty());
    }
}
