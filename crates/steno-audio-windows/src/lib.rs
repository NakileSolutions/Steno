//! steno-audio for Windows: Sténo's audio sidecar. Captures the microphone and the call apps'
//! sound with WASAPI (process loopback per app, process tree included), then the shared
//! pipeline of `steno-audio-common`: VAD, Parakeet transcription (sherpa-onnx), diarization and
//! end-of-meeting retranscription. Same JSON lines protocol as the macOS and Linux sidecars
//! (docs/contracts.md §2); logs on stderr only.
//!
//! The pure logic below (call detection and titles included) is built and tested on every
//! system. The capture, the devices, the processes, the windows and the protocol controller
//! are Windows only (`cfg(windows)`).

pub mod calls;
pub mod convert;
pub mod endpoints;
pub mod fallback;
pub mod messages;
pub mod privacy;
pub mod targets;

#[cfg(windows)]
mod controller;
#[cfg(windows)]
mod devices;
#[cfg(windows)]
mod privacy_settings;
#[cfg(windows)]
mod processes;
#[cfg(windows)]
mod session;
#[cfg(windows)]
mod stream;
#[cfg(windows)]
mod tools;
#[cfg(windows)]
mod window_titles;

#[cfg(windows)]
mod cli {
    use std::io::BufRead;
    use std::path::PathBuf;

    use steno_audio_common::protocol::{self, WatchedApp};

    const USAGE: &str = "steno-audio {VERSION} (Windows): Sténo's audio sidecar

Usage:
  steno-audio                                   protocol mode (JSON lines on stdin/stdout)
  steno-audio --spike-record <seconds> <folder> [--apps teams,slack]
                                                 records me.wav and them.wav (microphone, apps' sound)
  steno-audio --spike-transcribe <file.wav>     transcribes a file, time per sentence
  steno-audio --list-audio-processes [--apps teams,slack]
                                                 the apps' root processes and the playing audio sessions
  steno-audio --list-calls [--apps teams,slack] the processes recording a microphone, the apps in a call,
                                                 their windows and the call title found (all known apps
                                                 by default)
  steno-audio --list-devices                    microphones and outputs with their id
                                                 (values of input_device / set_input / play)
  steno-audio --prefetch-models                 downloads and prepares the models
  steno-audio --version

Apps known to --apps: {APPS} (default: teams).
In protocol mode, the list of apps comes from the core (watch command).

Environment variables:
  STENO_TAP_MODE=global   captures everything the default output plays instead of the call apps
  STENO_VAD=energy        energy VAD instead of Silero
  STENO_MODELS_DIR=<dir>  models folder (otherwise $STENO_HOME/models or %LOCALAPPDATA%\\Steno\\models)
  STENO_PRELOAD_MODELS=1  loads the transcription model at launch
  STENO_MODELS_OFFLINE=1  never downloads a model: a missing one fails at once (tests)
  STENO_AUDIO_DEBUG=1     detailed logs on stderr";

    fn catalog_ids() -> String {
        WatchedApp::catalog().iter().map(|a| a.id.clone()).collect::<Vec<_>>().join(", ")
    }

    fn usage() -> String {
        USAGE.replace("{VERSION}", protocol::VERSION).replace("{APPS}", &catalog_ids())
    }

    /// `--apps teams,slack`, or the default list. `Err`: the exit code after a usage error.
    fn apps_option(rest: &[String]) -> Result<Vec<WatchedApp>, i32> {
        if rest.is_empty() {
            return Ok(WatchedApp::defaults());
        }
        if rest.len() != 2 || rest[0] != "--apps" {
            eprintln!("Unexpected arguments: {}\n\n{}", rest.join(" "), usage());
            return Err(64);
        }
        let (apps, unknown) = WatchedApp::from_catalog(&rest[1]);
        if !unknown.is_empty() {
            eprintln!("Unknown app(s): {}. Known apps: {}.", unknown.join(", "), catalog_ids());
            return Err(64);
        }
        Ok(apps)
    }

    pub(crate) fn main() -> i32 {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let with_apps = |rest: &[String], f: &dyn Fn(&[WatchedApp]) -> i32| apps_option(rest).map_or_else(|code| code, |apps| f(&apps));
        match args.first().map(String::as_str) {
            None => run_protocol(),
            Some("--version") => {
                println!("{}", protocol::VERSION);
                0
            }
            Some("--help" | "-h") => {
                println!("{}", usage());
                0
            }
            Some("--list-devices") => crate::tools::list_devices(),
            Some("--list-audio-processes") => with_apps(&args[1..], &crate::tools::list_audio_processes),
            // Every known app by default: the point is to see which one a call is found in.
            Some("--list-calls") if args.len() == 1 => crate::tools::list_calls(&WatchedApp::catalog()),
            Some("--list-calls") => with_apps(&args[1..], &crate::tools::list_calls),
            Some("--prefetch-models") => match steno_audio_common::models::prefetch() {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("ERROR: {e:#}");
                    1
                }
            },
            Some("--spike-transcribe") if args.len() == 2 => crate::tools::transcribe_file(&PathBuf::from(&args[1])),
            Some("--spike-record") if args.len() >= 3 => match args[1].parse::<f64>() {
                Ok(secs) if secs > 0.0 => {
                    let dir = PathBuf::from(&args[2]);
                    with_apps(&args[3..], &|apps| crate::tools::record(secs, &dir, apps))
                }
                _ => {
                    eprintln!("{}", usage());
                    64
                }
            },
            Some(other) => {
                eprintln!("Unknown argument: {other}\n\n{}", usage());
                64
            }
        }
    }

    /// The core stops the sidecar with `shutdown`, or by closing stdin.
    fn run_protocol() -> i32 {
        let controller = crate::controller::Controller::new();
        let (tx, rx) = crossbeam_channel::unbounded::<Option<String>>();
        let reader = std::thread::Builder::new().name("steno.stdin".into()).spawn(move || {
            let stdin = std::io::stdin();
            for line in stdin.lock().lines() {
                let Ok(line) = line else { break };
                let t = line.trim();
                if !t.is_empty() && tx.send(Some(t.to_string())).is_err() {
                    return;
                }
            }
            let _ = tx.send(None);
        });
        if let Err(e) = reader {
            eprintln!("ERROR: cannot read stdin: {e}");
            return 1;
        }
        controller.run(rx)
    }
}

/// Runs the sidecar (command line or protocol mode) and returns its exit code.
#[cfg(windows)]
pub fn main() -> i32 {
    cli::main()
}
