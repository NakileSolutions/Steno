//! System-independent code of Sténo's audio sidecars: the JSON lines protocol
//! (`docs/contracts.md` §2), logs, speech models (sherpa-onnx), the live pipeline (segmenter,
//! filters, post-processing), WAV files, recording import (`transcribe_file`), echo cancellation
//! (WebRTC AEC3), iCalendar expansion and the pure call heuristics (which app a process belongs
//! to, call start and end, window titles, device order).
//!
//! Used by the Linux sidecar (`crates/steno-audio-linux`), which adds what depends on the system:
//! PulseAudio / PipeWire capture and devices, `/proc`, X11 windows and the Evolution calendar;
//! and by the Windows sidecar (`crates/steno-audio-windows`): WASAPI capture and devices, the
//! process list and the privacy settings (`docs/spikes.md`, S6).
//!
//! Gates: no module depends on Linux, and every module builds on Unix and Windows. The `speech`
//! feature adds the models, the live pipeline and its backlog, the system-independent half of a
//! capture session (`session`) and of a controller (`jobs`); the `aec` feature the real echo
//! canceller (without it, [`aec::EchoCanceller3::new`] returns `None`). Both are off by default
//! so that this crate builds and tests on macOS without the native libraries only a sidecar
//! needs.
//!
//! Windows: the prebuilt sherpa-onnx libraries that `speech` links are built against the static
//! C runtime (`/MT`), so a sidecar that enables it must be built with
//! `-C target-feature=+crt-static` (otherwise the link mixes runtimes: `LNK4098`). Set it for
//! the sidecar's build only, for example
//! `RUSTFLAGS="-C target-feature=+crt-static" cargo build -p <sidecar> --target x86_64-pc-windows-msvc`
//! (with `--target`, the flags skip build scripts and procedural macros). Not in
//! `.cargo/config.toml`: a `[target.<windows triple>]` `rustflags` there would also apply to the
//! Tauri app, the CLI and the local AI helper (llama.cpp, built by CMake), and every native
//! library they build would then have to use the static runtime too, which nothing has tried.
//! A build without it stops here with that explanation.

#[cfg(all(feature = "speech", target_env = "msvc", not(target_feature = "crt-static")))]
compile_error!(
    "steno-audio-common's `speech` feature links sherpa-onnx's prebuilt Windows libraries, which \
     use the static C runtime: build the sidecar with RUSTFLAGS=\"-C target-feature=+crt-static\" \
     and an explicit --target (see the crate documentation)"
);

pub mod aec;
pub mod calls;
pub mod devices;
pub mod filejob;
pub mod filters;
pub mod ical;
pub mod levels;
pub mod log;
pub mod media;
pub mod post;
pub mod protocol;
pub mod resample;
pub mod segmenter;
pub mod text;
pub mod titles;
pub mod wav;

#[cfg(feature = "speech")]
pub mod backlog;
#[cfg(feature = "speech")]
pub mod jobs;
#[cfg(feature = "speech")]
pub mod models;
#[cfg(feature = "speech")]
pub mod pipeline;
#[cfg(feature = "speech")]
pub mod session;
