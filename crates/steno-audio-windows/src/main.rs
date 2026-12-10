//! steno-audio for Windows (see the library). On other systems the binary only says which
//! sidecar to use: it exists so that `cargo build --workspace` builds everywhere.

#[cfg(windows)]
fn main() {
    std::process::exit(steno_audio_windows::main());
}

#[cfg(not(windows))]
fn main() {
    eprintln!("steno-audio (Windows): on macOS use the Swift sidecar (audio/StenoAudio), on Linux steno-audio-linux.");
    std::process::exit(2);
}
