//! steno-audio (Linux) — sidecar audio de Sténo : capture du micro et du son des apps de visio
//! (PulseAudio / PipeWire), VAD, transcription Parakeet (sherpa-onnx), diarisation et
//! retranscription de fin de réunion. Même protocole JSON lines que le sidecar Swift de macOS
//! (docs/contracts.md §2). Journaux sur stderr uniquement.
#![cfg_attr(
    all(test, not(target_os = "linux")),
    allow(dead_code, reason = "outside Linux only the unit tests use these modules: the capture code that calls them is compiled out")
)]

// Logique pure, testée sur toutes les plateformes.
#[cfg(all(unix, any(target_os = "linux", test)))]
mod filejob;
#[cfg(any(target_os = "linux", test))]
mod filters;
#[cfg(any(target_os = "linux", test))]
mod levels;
#[cfg(all(unix, any(target_os = "linux", test)))]
mod media;
#[cfg(any(target_os = "linux", test))]
mod post;
#[cfg(any(target_os = "linux", test))]
mod protocol;
#[cfg(any(target_os = "linux", test))]
mod resample;
#[cfg(any(target_os = "linux", test))]
mod segmenter;
#[cfg(any(target_os = "linux", test))]
mod text;
#[cfg(any(target_os = "linux", test))]
mod titles;
#[cfg(all(unix, any(target_os = "linux", test)))]
mod wav;

// Capture, modèles et fenêtres : Linux.
#[cfg(target_os = "linux")]
mod aec;
#[cfg(target_os = "linux")]
mod backlog;
#[cfg(target_os = "linux")]
mod calendar;
#[cfg(target_os = "linux")]
mod calls;
#[cfg(target_os = "linux")]
mod capture;
#[cfg(target_os = "linux")]
mod controller;
#[cfg(target_os = "linux")]
mod devices;
#[cfg(target_os = "linux")]
mod ical;
#[cfg(target_os = "linux")]
mod log;
#[cfg(target_os = "linux")]
mod models;
#[cfg(target_os = "linux")]
mod pipeline;
#[cfg(target_os = "linux")]
mod procinfo;
#[cfg(target_os = "linux")]
mod pulse;
#[cfg(target_os = "linux")]
mod x11;

#[cfg(all(not(target_os = "linux"), test))]
mod log {
    pub(crate) fn debug(_m: &str) {}
    pub(crate) fn warn(m: &str) {
        eprintln!("[steno-audio] WARN {m}");
    }
    pub(crate) fn info(m: &str) {
        eprintln!("[steno-audio] INFO {m}");
    }
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("steno-audio (Linux) : sur macOS, utilisez le sidecar Swift (audio/StenoAudio).");
    std::process::exit(2);
}

#[cfg(target_os = "linux")]
fn main() {
    linux::main();
}

#[cfg(target_os = "linux")]
mod linux {
    use std::io::BufRead;
    use std::path::PathBuf;

    use crate::protocol::{self, WatchedApp};

    const USAGE: &str = "steno-audio {VERSION} (Linux) — sidecar audio de Sténo

Usage :
  steno-audio                                   mode protocole (JSON lines sur stdin/stdout)
  steno-audio --spike-record <secondes> <dossier> [--apps teams,slack]
                                                 enregistre me.wav et them.wav (micro et son des apps)
  steno-audio --spike-transcribe <fichier.wav>  transcrit un fichier, temps par phrase
  steno-audio --list-audio-processes [--apps teams,slack]
                                                 liste les flux audio des applications et l'app reconnue
  steno-audio --list-devices                    liste les micros et sorties avec leur identifiant
                                                 (valeurs de input_device / set_input / play)
  steno-audio --prefetch-models                 télécharge et prépare les modèles (make install)
  steno-audio --version

Apps connues de --apps : {APPS} (par défaut : teams).
En mode protocole, la liste des apps vient du cœur (commande watch).

Variables d'environnement :
  STENO_TAP_MODE=global   capte tout le son de la sortie par défaut au lieu des apps de visio
  STENO_VAD=energy        VAD par énergie au lieu de Silero
  STENO_AEC=0             sans annulation d'écho sur le micro
  STENO_MODELS_DIR=<dir>  dossier des modèles (sinon $STENO_HOME/models ou ~/.local/share/Steno/models)
  STENO_PRELOAD_MODELS=1  charge le modèle de transcription dès le lancement
  STENO_MODELS_OFFLINE=1  never downloads a model: a missing one fails at once (tests)
  STENO_AUDIO_DEBUG=1     journaux détaillés sur stderr";

    fn usage() -> String {
        USAGE
            .replace("{VERSION}", protocol::VERSION)
            .replace("{APPS}", &WatchedApp::catalog().iter().map(|a| a.id.clone()).collect::<Vec<_>>().join(", "))
    }

    /// SIGTERM/SIGINT handler. Async-signal-safe: it only stores to an `AtomicBool`, a lock-free
    /// atomic on every Linux target, without allocating, locking or touching errno.
    extern "C" fn on_signal(_: libc::c_int) {
        crate::controller::SHUTDOWN.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// What to do with a signal. Closed on purpose: a safe function cannot check that an arbitrary
    /// handler is async-signal-safe, so `on_signal` is the only handler that can be installed.
    #[derive(Debug, Clone, Copy)]
    enum SignalAction {
        Ignore,
        /// Run `on_signal`, which asks the controller to shut down.
        RequestShutdown,
    }

    /// Installs `action` for `signal` with `sigaction`, restarting interrupted system calls.
    #[expect(unsafe_code, reason = "installing a signal handler with sigaction has no safe std equivalent")]
    fn install_handler(signal: libc::c_int, action: SignalAction) -> std::io::Result<()> {
        let handler = match action {
            SignalAction::Ignore => libc::SIG_IGN,
            // The handler's address crosses into C as an integer, as `sighandler_t` requires.
            SignalAction::RequestShutdown => (on_signal as extern "C" fn(libc::c_int) as *const ()).expose_provenance(),
        };
        // SAFETY: `libc::sigaction` is a plain C struct of integers, a signal set and, depending on
        // the target, an optional function pointer: all zeroes is a valid value for every field.
        let mut sa: libc::sigaction = unsafe { std::mem::zeroed() };
        sa.sa_sigaction = handler;
        sa.sa_flags = libc::SA_RESTART;
        // SAFETY: the pointer is to `sa.sa_mask`, a live and writable `sigset_t` owned here.
        if unsafe { libc::sigemptyset(&raw mut sa.sa_mask) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: `sa` is fully initialized and outlives the call, and a null `oldact` is allowed.
        // `sa_sigaction` is `SIG_IGN` or the address of `on_signal`: without `SA_SIGINFO` the
        // kernel calls the handler as `void (*)(int)`, exactly the `extern "C" fn(c_int)` ABI of
        // `on_signal`, which is async-signal-safe (see its documentation). An invalid or
        // uncatchable `signal` makes the call fail with EINVAL, reported below, not misbehave.
        if unsafe { libc::sigaction(signal, &sa, std::ptr::null_mut()) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }

    fn apps_option(rest: &[String]) -> Vec<WatchedApp> {
        if rest.is_empty() {
            return WatchedApp::defaults();
        }
        if rest.len() != 2 || rest[0] != "--apps" {
            eprintln!("Arguments inattendus : {}\n\n{}", rest.join(" "), usage());
            std::process::exit(64);
        }
        let (apps, unknown) = WatchedApp::from_catalog(&rest[1]);
        if !unknown.is_empty() {
            eprintln!(
                "App(s) inconnue(s) : {}. Apps connues : {}.",
                unknown.join(", "),
                WatchedApp::catalog().iter().map(|a| a.id.clone()).collect::<Vec<_>>().join(", ")
            );
            std::process::exit(64);
        }
        apps
    }

    fn expand(p: &str) -> PathBuf {
        match p.strip_prefix("~/") {
            Some(rest) => dirs::home_dir().unwrap_or_default().join(rest),
            None => PathBuf::from(p),
        }
    }

    pub(crate) fn main() {
        // If the core goes away, write(2) returns EPIPE instead of killing the process.
        let actions = [
            (libc::SIGPIPE, SignalAction::Ignore),
            (libc::SIGTERM, SignalAction::RequestShutdown),
            (libc::SIGINT, SignalAction::RequestShutdown),
        ];
        for (signal, action) in actions {
            if let Err(e) = install_handler(signal, action) {
                eprintln!("cannot install the handler for signal {signal}: {e}");
            }
        }
        let args: Vec<String> = std::env::args().skip(1).collect();
        let code = match args.first().map(String::as_str) {
            None => run_protocol(),
            Some("--version") => {
                println!("{}", protocol::VERSION);
                0
            }
            Some("--help") | Some("-h") => {
                println!("{}", usage());
                0
            }
            Some("--list-devices") => crate::tools::list_devices(),
            Some("--list-audio-processes") => crate::tools::list_audio_processes(&apps_option(&args[1..])),
            Some("--prefetch-models") => match crate::models::prefetch() {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("ERREUR : {e:#}");
                    1
                }
            },
            Some("--spike-transcribe") if args.len() == 2 => crate::tools::transcribe_file(&expand(&args[1])),
            Some("--spike-record") if args.len() >= 3 => match args[1].parse::<f64>() {
                Ok(secs) if secs > 0.0 => crate::tools::record(secs, &expand(&args[2]), &apps_option(&args[3..])),
                _ => {
                    eprintln!("{}", usage());
                    64
                }
            },
            Some(other) => {
                eprintln!("Argument inconnu : {other}\n\n{}", usage());
                64
            }
        };
        std::process::exit(code);
    }

    fn run_protocol() -> i32 {
        let controller = crate::controller::Controller::new();
        let (tx, rx) = crossbeam_channel::unbounded::<Option<String>>();
        #[expect(
            clippy::expect_used,
            reason = "the stdin reader starts once at startup; spawning a thread only fails when the OS is out of threads or memory"
        )]
        std::thread::Builder::new()
            .name("steno.stdin".into())
            .spawn(move || {
                let stdin = std::io::stdin();
                for line in stdin.lock().lines() {
                    let Ok(line) = line else { break };
                    let t = line.trim();
                    if !t.is_empty() && tx.send(Some(t.to_string())).is_err() {
                        return;
                    }
                }
                let _ = tx.send(None);
            })
            .expect("thread stdin");
        controller.run(rx)
    }
}

#[cfg(target_os = "linux")]
mod tools;
