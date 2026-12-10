//! System-independent code of Sténo's audio sidecars: the JSON lines protocol
//! (`docs/contracts.md` §2), logs, speech models (sherpa-onnx), the live pipeline (segmenter,
//! filters, post-processing), WAV files, recording import (`transcribe_file`), echo cancellation
//! (WebRTC AEC3), iCalendar expansion and the pure call heuristics (which app a process belongs
//! to, call start and end, window titles, device order).
//!
//! Used by the Linux sidecar (`crates/steno-audio-linux`), which adds what depends on the system:
//! PulseAudio / PipeWire capture and devices, `/proc`, X11 windows and the Evolution calendar. A
//! future sidecar for another system reuses this crate and brings its own capture, call
//! detection and window titles (`docs/spikes.md`, S6).
//!
//! Gates: no module depends on Linux. `wav`, `media`, `filejob` and `pipeline` still use Unix
//! file permissions (`std::os::unix`), hence `cfg(unix)`. The `speech` feature adds the models,
//! the live pipeline and its backlog; the `aec` feature the real echo canceller (without it,
//! [`aec::EchoCanceller3::new`] returns `None`). Both are off by default so that this crate
//! builds and tests on macOS without the native libraries only a sidecar needs.

pub mod aec;
pub mod calls;
pub mod devices;
pub mod filters;
pub mod ical;
pub mod levels;
pub mod log;
pub mod post;
pub mod protocol;
pub mod resample;
pub mod segmenter;
pub mod text;
pub mod titles;

#[cfg(unix)]
pub mod filejob;
#[cfg(unix)]
pub mod media;
#[cfg(unix)]
pub mod wav;

#[cfg(feature = "speech")]
pub mod backlog;
#[cfg(feature = "speech")]
pub mod models;
#[cfg(all(unix, feature = "speech"))]
pub mod pipeline;
