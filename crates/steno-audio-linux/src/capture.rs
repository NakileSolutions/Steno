//! Session de capture : du `start` au `stop`. Port de `CaptureSession.swift`.
//!
//! Possède le flux du micro (canal « me »), les flux des apps captées (canal « them », un par
//! flux de lecture de l'app, mélangés) et l'annulation d'écho. Gère la recréation des flux (app
//! qui ouvre un nouveau flux, sortie changée, serveur son redémarré), le changement de micro en
//! cours de capture (`set_input`) et le micro débranché (repli sur le micro par défaut,
//! `device_missing`).
//!
//! The pipelines, files, levels, mixing and the aside, pause and mute switches do not depend on
//! the system: they are in `steno_audio_common::session`.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use crate::calls::PlaybackStream;
use crate::pulse::{DeviceSnapshot, Pulse, RecordSource};
use steno_audio_common::aec::EchoCanceller3;
use steno_audio_common::log;
use steno_audio_common::models::SpeechModels;
use steno_audio_common::protocol::Outgoing;
pub(crate) use steno_audio_common::session::{SessionConfig, SessionOutput};
use steno_audio_common::session::{SessionCore, lock};
use steno_protocol::ErrorCode;

/// Ce qu'il faut capter sur le canal « them ».
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct TapTargets {
    pub app_names: Vec<String>,
    pub streams: Vec<PlaybackStream>,
}

impl TapTargets {
    pub(crate) fn label(&self) -> String {
        if self.app_names.is_empty() { "aucune app".into() } else { self.app_names.join(", ") }
    }
}

/// Message of a failed app stream capture (retried later). Written in French, the source
/// language, with the same wording as the macOS sidecar, so the core translates it.
fn app_capture_failed(targets: &TapTargets, e: &anyhow::Error) -> String {
    format!("Capture du son de {} impossible ({e:#}). Nouvel essai en cours.", targets.label())
}

/// Plan B : tout le son de la sortie par défaut (`STENO_TAP_MODE=global`).
pub(crate) fn global_mode() -> bool {
    std::env::var("STENO_TAP_MODE").as_deref() == Ok("global")
}

// MARK: - Session

#[derive(Default)]
struct MicState {
    stream: Option<u64>,
    /// Micro demandé (`None` = défaut).
    wanted: Option<String>,
    /// Micro demandé introuvable : le défaut le remplace.
    fallback: bool,
    /// Prochain essai après une perte du flux.
    retry_at: Option<Instant>,
    failures: u32,
}

#[derive(Default)]
struct AppState {
    targets: TapTargets,
    streams: HashMap<PlaybackStream, u64>,
    global: Option<(u64, String)>,
    retry_at: HashMap<PlaybackStream, Instant>,
    global_retry: Option<(String, Instant)>,
    waiting: bool,
}

const APP_RETRY_DELAY: Duration = Duration::from_secs(5);

impl AppState {
    fn open_missing(&mut self, now: Instant, mut open: impl FnMut(PlaybackStream) -> anyhow::Result<u64>) -> Vec<anyhow::Error> {
        self.retry_at.retain(|target, _| self.targets.streams.contains(target));
        let mut errors = Vec::new();
        for &target in &self.targets.streams {
            if self.streams.contains_key(&target) || self.retry_at.get(&target).is_some_and(|at| now < *at) {
                continue;
            }
            // Keep the deadline after success too: a stream that immediately ends
            // must not trigger a tight reopen loop.
            self.retry_at.insert(target, now + APP_RETRY_DELAY);
            match open(target) {
                Ok(id) => {
                    self.streams.insert(target, id);
                }
                Err(e) => errors.push(e),
            }
        }
        errors
    }

    fn open_global(&mut self, now: Instant, monitor: &str, open: impl FnOnce() -> anyhow::Result<u64>) -> anyhow::Result<()> {
        if self.global.as_ref().is_some_and(|(_, name)| name == monitor)
            || self.global_retry.as_ref().is_some_and(|(name, at)| name == monitor && now < *at)
        {
            return Ok(());
        }
        self.global_retry = Some((monitor.to_owned(), now + APP_RETRY_DELAY));
        self.global = Some((open()?, monitor.to_owned()));
        Ok(())
    }

    /// Whether a stream is waiting to be (re)opened at `now`: a wanted app stream that is not
    /// open and whose retry delay has passed, or, with `global` capture, the global stream.
    /// Healthy captures have nothing due, so `Session::tick` asks the sound server for nothing.
    fn retry_due(&self, now: Instant, global: bool) -> bool {
        if global {
            return self.global.is_none() && self.global_retry.as_ref().is_none_or(|(_, at)| now >= *at);
        }
        self.targets
            .streams
            .iter()
            .any(|target| !self.streams.contains_key(target) && self.retry_at.get(target).is_none_or(|at| now >= *at))
    }

    fn stream_ended(&mut self, id: u64) {
        self.streams.retain(|_, active| *active != id);
        if self.global.as_ref().is_some_and(|(active, _)| *active == id) {
            self.global = None;
        }
    }
}

pub(crate) struct Session {
    core: SessionCore,
    pulse: Pulse,
    mic: Mutex<MicState>,
    apps: Mutex<AppState>,
}

impl Session {
    pub(crate) fn start(
        cfg: SessionConfig,
        pulse: Pulse,
        models: SpeechModels,
        muted: bool,
        devices: &DeviceSnapshot,
        targets: TapTargets,
    ) -> Session {
        let aec =
            if !cfg.room && steno_audio_common::aec::wanted(devices.default_output_is_headphones()) { EchoCanceller3::new() } else { None };
        if !cfg.room {
            log::info(if aec.is_some() {
                "annulation d'écho active (WebRTC AEC3, sortie sur haut-parleurs)"
            } else {
                "annulation d'écho inactive (casque ou désactivée)"
            });
        }
        let core = SessionCore::start(cfg.clone(), models, muted, aec);
        let s = Session {
            core,
            pulse,
            mic: Mutex::new(MicState { wanted: cfg.input_device.clone(), ..Default::default() }),
            apps: Mutex::new(AppState { targets: targets.clone(), ..Default::default() }),
        };
        s.open_mic(devices);

        if cfg.room {
            log::info("réunion en présentiel : micro seul");
        } else {
            s.reconcile(devices);
            if !global_mode() && targets.streams.is_empty() {
                let message = if targets.app_names.is_empty() {
                    "Aucune app de visio n'est surveillée : seul le micro est capté, pas le son des participants.".to_string()
                } else {
                    let l = targets.label();
                    format!(
                        "Aucun flux audio de {l} : l'app n'est pas lancée ou n'a pas encore ouvert l'audio. Le micro est capté ; le son des participants le sera dès que {l} jouera du son."
                    )
                };
                lock(&s.apps).waiting = true;
                s.core.report(ErrorCode::TapFailed, message, true);
            }
        }
        s
    }

    // MARK: Micro

    fn mic_sink(&self) -> crate::pulse::DataSink {
        let shared = self.core.shared().clone();
        Box::new(move |samples: Vec<f32>| shared.on_mic(samples))
    }

    fn open_mic(&self, devices: &DeviceSnapshot) {
        let mut m = lock(&self.mic);
        if let Some(id) = m.stream.take() {
            self.pulse.close(id);
        }
        let mut device = m.wanted.clone();
        if let Some(uid) = &m.wanted {
            if !devices.inputs.iter().any(|d| &d.id == uid) {
                if !m.fallback {
                    log::send(&Outgoing::Error {
                        code: ErrorCode::DeviceMissing,
                        message: format!("Micro « {uid} » introuvable : micro par défaut utilisé."),
                        recoverable: true,
                    });
                }
                m.fallback = true;
                device = None;
            } else {
                m.fallback = false;
            }
        }
        match self.pulse.open(RecordSource::Source(device.clone()), self.mic_sink()) {
            Ok((id, name)) => {
                log::info(&format!("micro ouvert : {name}"));
                m.stream = Some(id);
                m.failures = 0;
                m.retry_at = None;
            }
            Err(e) => {
                m.failures += 1;
                m.retry_at = Some(Instant::now() + Duration::from_secs(5));
                self.core.report(
                    ErrorCode::DeviceChanged,
                    format!("Démarrage du micro impossible ({e:#}). Nouvel essai toutes les 5 s."),
                    true,
                );
            }
        }
    }

    /// Change de micro sans interrompre la capture. `None` = micro par défaut.
    pub(crate) fn set_input(&self, uid: Option<String>, devices: &DeviceSnapshot) {
        {
            let mut m = lock(&self.mic);
            m.wanted = uid;
            m.fallback = false;
        }
        self.open_mic(devices);
    }

    // MARK: Apps captées

    fn app_sink(&self, id_cell: std::sync::Arc<std::sync::atomic::AtomicU64>) -> crate::pulse::DataSink {
        let shared = self.core.shared().clone();
        Box::new(move |samples: Vec<f32>| shared.on_app(id_cell.load(Ordering::SeqCst), samples))
    }

    fn open_app_stream(&self, source: RecordSource) -> anyhow::Result<u64> {
        // L'identifiant n'est connu qu'après l'ouverture : le rappel le lit dans une cellule.
        let cell = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(u64::MAX));
        let (id, _) = self.pulse.open(source, self.app_sink(cell.clone()))?;
        cell.store(id, Ordering::SeqCst);
        Ok(id)
    }

    /// Nouvelles cibles (relevé du moniteur toutes les 2 s, ou `watch`).
    pub(crate) fn update_targets(&self, targets: TapTargets, devices: &DeviceSnapshot) {
        {
            let mut a = lock(&self.apps);
            if a.targets.app_names != targets.app_names {
                log::info(&format!("apps captées : {}", targets.label()));
            }
            a.targets = targets;
        }
        self.reconcile(devices);
    }

    /// Ouvre les flux voulus, ferme les autres.
    pub(crate) fn reconcile(&self, devices: &DeviceSnapshot) {
        if self.core.cfg.room {
            return;
        }
        let mut a = lock(&self.apps);
        if global_mode() {
            let Some(sink) = devices.default_sink.as_ref().and_then(|n| devices.sinks.iter().find(|s| &s.name == n)) else { return };
            if a.global.as_ref().map(|g| g.1 == sink.monitor_source).unwrap_or(false) {
                return;
            }
            if let Some((id, _)) = a.global.take() {
                self.pulse.close(id);
                self.core.shared().remove_stream(id);
            }
            if let Err(e) = a.open_global(Instant::now(), &sink.monitor_source, || {
                self.open_app_stream(RecordSource::Monitor(sink.monitor_source.clone()))
            }) {
                self.core.report(
                    ErrorCode::TapFailed,
                    format!("Capture du son du système impossible ({e:#}). Nouvel essai en cours."),
                    true,
                );
            }
            return;
        }
        let desired = a.targets.streams.clone();
        let stale: Vec<PlaybackStream> = a.streams.keys().filter(|k| !desired.contains(k)).copied().collect();
        for k in stale {
            if let Some(id) = a.streams.remove(&k) {
                self.pulse.close(id);
                self.core.shared().remove_stream(id);
            }
        }
        for e in a.open_missing(Instant::now(), |(index, sink)| {
            let monitor = devices
                .sinks
                .iter()
                .find(|s| s.index == sink)
                .map(|s| s.monitor_source.clone())
                .ok_or_else(|| anyhow::anyhow!("capture sink is unavailable"))?;
            self.open_app_stream(RecordSource::SinkInput { index, monitor_source: monitor })
        }) {
            self.core.report(ErrorCode::TapFailed, app_capture_failed(&a.targets, &e), true);
        }
        if a.waiting && !a.streams.is_empty() {
            a.waiting = false;
            log::info(&format!("flux audio de {} apparus : capture du son des participants démarrée", a.targets.label()));
        }
    }

    // MARK: Événements du serveur son

    /// Flux terminé par le serveur (micro débranché, flux d'app fermé…).
    pub(crate) fn stream_ended(&self, id: u64, devices: &DeviceSnapshot) {
        let mic_lost = {
            let mut m = lock(&self.mic);
            if m.stream == Some(id) {
                m.stream = None;
                true
            } else {
                false
            }
        };
        if mic_lost {
            log::info("flux du micro terminé : reprise");
            self.open_mic(devices);
            return;
        }
        let mut a = lock(&self.apps);
        a.stream_ended(id);
        self.core.shared().remove_stream(id);
    }

    /// Annulation d'écho selon la sortie : casque branché → inutile, haut-parleurs → nécessaire.
    fn update_aec(&self, devices: &DeviceSnapshot) {
        if self.core.cfg.room {
            return;
        }
        let wanted = steno_audio_common::aec::wanted(devices.default_output_is_headphones());
        let shared = self.core.shared();
        if wanted && !shared.has_aec() {
            shared.set_aec(EchoCanceller3::new());
            log::info("sortie sur haut-parleurs : annulation d'écho activée");
        } else if !wanted && shared.has_aec() {
            shared.set_aec(None);
            log::info("sortie sur casque : annulation d'écho désactivée");
        }
    }

    /// Liste des périphériques modifiée : micro demandé revenu, sortie par défaut changée…
    pub(crate) fn devices_changed(&self, devices: &DeviceSnapshot) {
        self.update_aec(devices);
        let reopen = {
            let m = lock(&self.mic);
            m.fallback && m.wanted.as_ref().map(|u| devices.inputs.iter().any(|d| &d.id == u)).unwrap_or(false)
        };
        if reopen {
            log::info("micro demandé revenu : reprise");
            self.open_mic(devices);
        }
        self.reconcile(devices);
    }

    /// Connexion au serveur son rétablie : tout est rouvert.
    pub(crate) fn reconnected(&self, devices: &DeviceSnapshot) {
        lock(&self.mic).stream = None;
        {
            let mut a = lock(&self.apps);
            a.streams.clear();
            a.global = None;
            a.retry_at.clear();
            a.global_retry = None;
        }
        self.core.shared().reset_mixer();
        self.open_mic(devices);
        self.reconcile(devices);
    }

    /// Retry missing microphone and app streams; healthy streams stay open. `devices` (a round
    /// trip to the sound server) is only called when a retry is due, never for a healthy or
    /// `room` session.
    pub(crate) fn tick(&self, devices: impl FnOnce() -> Option<DeviceSnapshot>) {
        let now = Instant::now();
        let due = {
            let m = lock(&self.mic);
            m.stream.is_none() && m.retry_at.map(|t| now >= t).unwrap_or(false)
        };
        let apps_due = !self.core.cfg.room && lock(&self.apps).retry_due(now, global_mode());
        if !due && !apps_due {
            return;
        }
        if let Some(d) = devices() {
            if due {
                self.open_mic(&d);
            }
            self.reconcile(&d);
        }
    }

    // MARK: Aparté, pause, micro coupé

    pub(crate) fn set_aside(&self, on: bool) {
        self.core.set_aside(on);
    }

    pub(crate) fn set_paused(&self, on: bool) {
        self.core.set_paused(on);
    }

    pub(crate) fn set_muted(&self, on: bool) {
        self.core.set_muted(on);
    }

    /// Enregistre `seconds` secondes du micro déjà ouvert (test du mot d'appel en réunion).
    pub(crate) fn collector_start(&self) -> u64 {
        self.core.collector_start()
    }

    pub(crate) fn collector_take(&self, id: u64) -> Vec<f32> {
        self.core.collector_take(id)
    }

    // MARK: Arrêt

    pub(crate) fn output(&self) -> SessionOutput {
        self.core.output()
    }

    /// Arrête la capture puis vide les segments en cours (attend leur transcription).
    pub(crate) fn stop(self) {
        if let Some(id) = lock(&self.mic).stream.take() {
            self.pulse.close(id);
        }
        {
            let mut a = lock(&self.apps);
            for (_, id) in a.streams.drain() {
                self.pulse.close(id);
            }
            if let Some((id, _)) = a.global.take() {
                self.pulse.close(id);
            }
        }
        // Plus aucun échantillon : les entrées des canaux sont fermées, ce qui termine leurs boucles.
        self.core.finish();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_capture_failure_is_written_in_the_source_language() {
        let targets = TapTargets { app_names: vec!["Teams".into(), "Slack".into()], streams: vec![(42, 7)] };
        let e = anyhow::anyhow!("capture sink is unavailable");
        // The pattern the core translates (`steno-core`, i18n_messages.rs).
        assert_eq!(
            app_capture_failed(&targets, &e),
            "Capture du son de Teams, Slack impossible (capture sink is unavailable). Nouvel essai en cours."
        );
    }

    #[test]
    fn unchanged_targets_retry_failures_and_ended_streams_without_reopening_healthy_ones() {
        let now = Instant::now();
        let mut apps = AppState { targets: TapTargets { streams: vec![(42, 7), (43, 7)], ..Default::default() }, ..Default::default() };
        let mut attempts = Vec::new();
        assert_eq!(
            apps.open_missing(now, |target| {
                attempts.push(target);
                if target.0 == 42 {
                    anyhow::bail!("simulated open failure")
                }
                Ok(2)
            })
            .len(),
            1
        );
        apps.open_missing(now + Duration::from_secs(1), |_| panic!("retry before deadline"));
        assert!(
            apps.open_missing(now + APP_RETRY_DELAY, |target| {
                attempts.push(target);
                Ok(3)
            })
            .is_empty()
        );
        assert_eq!(attempts, [(42, 7), (43, 7), (42, 7)]);
        apps.stream_ended(3);
        apps.open_missing(now + APP_RETRY_DELAY, |_| panic!("ended stream must back off"));
        apps.open_missing(now + APP_RETRY_DELAY * 2, |target| {
            attempts.push(target);
            Ok(4)
        });
        assert_eq!(apps.streams[&(42, 7)], 4);
        assert_eq!(apps.streams[&(43, 7)], 2);
        assert_eq!(attempts.len(), 4);
    }

    #[test]
    fn a_retry_is_due_only_for_missing_streams_past_their_delay() {
        let now = Instant::now();
        let mut apps = AppState { targets: TapTargets { streams: vec![(42, 7), (43, 7)], ..Default::default() }, ..Default::default() };
        assert!(apps.retry_due(now, false), "streams never opened");
        let mut fail_42 = |target: PlaybackStream| if target.0 == 42 { anyhow::bail!("simulated open failure") } else { Ok(2) };
        apps.open_missing(now, &mut fail_42);
        assert!(!apps.retry_due(now + Duration::from_secs(1), false), "the failed stream waits for its delay");
        assert!(apps.retry_due(now + APP_RETRY_DELAY, false));
        apps.open_missing(now + APP_RETRY_DELAY, |_| Ok(3));
        // Every target open: nothing due, however much time passes.
        assert!(!apps.retry_due(now + APP_RETRY_DELAY * 10, false));
        apps.stream_ended(3);
        assert!(apps.retry_due(now + APP_RETRY_DELAY * 10, false), "an ended stream is reopened");
        // No target (the app plays nothing yet): nothing to open.
        assert!(!AppState::default().retry_due(now, false));

        let mut global = AppState::default();
        assert!(global.retry_due(now, true));
        global.open_global(now, "monitor", || Ok(1)).unwrap();
        assert!(!global.retry_due(now + APP_RETRY_DELAY * 10, true));
        global.stream_ended(1);
        assert!(global.retry_due(now + APP_RETRY_DELAY, true));
        assert!(global.open_global(now + APP_RETRY_DELAY, "monitor", || anyhow::bail!("simulated open failure")).is_err());
        assert!(!global.retry_due(now + APP_RETRY_DELAY + Duration::from_secs(1), true));
        assert!(global.retry_due(now + APP_RETRY_DELAY * 2, true));
    }

    #[test]
    fn global_capture_retries_failures_and_ended_streams() {
        let now = Instant::now();
        let mut apps = AppState::default();
        assert!(apps.open_global(now, "monitor", || anyhow::bail!("simulated open failure")).is_err());
        apps.open_global(now, "monitor", || panic!("retry before deadline")).unwrap();
        apps.open_global(now + APP_RETRY_DELAY, "monitor", || Ok(1)).unwrap();
        apps.open_global(now + APP_RETRY_DELAY * 2, "monitor", || panic!("healthy stream")).unwrap();
        apps.stream_ended(1);
        apps.open_global(now + APP_RETRY_DELAY * 2, "monitor", || Ok(2)).unwrap();
        assert_eq!(apps.global, Some((2, "monitor".into())));
    }
}
