//! Test support, never installed: starts a fake agent CLI of `fixtures/fake-bin` on Windows.
//!
//! The fakes are Python scripts, and Windows only starts programs (`.exe`). The tests copy this
//! program as `claude.exe`, `agy.exe`, `grok.exe`, `codex.exe` and `steno-llm.exe`
//! (`tests/support/fake_bin.rs`); each copy runs the script named after it with the same
//! arguments, stdin, stdout and stderr, and exits with its exit code. Sténo thus starts the fakes
//! as it starts the real agents' native `.exe` there, without a `cmd.exe` (`.cmd` wrapper) in
//! between. Python runs in UTF-8 mode (`-X utf8`): the fakes read and write French text, which
//! the code page of a Windows machine cannot always encode.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

/// The fake CLIs, found in the source tree: this program only ever runs from its own clone.
const SCRIPTS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/fake-bin");

/// Python interpreters to try, in order, with their arguments before the script's.
const PYTHONS: &[(&str, &[&str])] = if cfg!(windows) { &[("python", &[]), ("py", &["-3"])] } else { &[("python3", &[])] };

fn main() -> ExitCode {
    let Some(name) = std::env::current_exe().ok().and_then(|exe| exe.file_stem().map(PathBuf::from)) else {
        eprintln!("fake agent launcher: cannot read its own name");
        return ExitCode::from(127);
    };
    let script = Path::new(SCRIPTS).join(&name);
    if !script.is_file() {
        eprintln!("fake agent launcher: no {} in fixtures/fake-bin", name.display());
        return ExitCode::from(127);
    }
    for (python, before) in PYTHONS {
        match Command::new(python).args(*before).args(["-X", "utf8"]).arg(&script).args(std::env::args_os().skip(1)).status() {
            // Exit codes go beyond 255 on Windows: `exit` passes them on unchanged.
            Ok(status) => std::process::exit(status.code().unwrap_or(1)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                eprintln!("fake agent launcher: {python}: {e}");
                return ExitCode::from(127);
            }
        }
    }
    eprintln!("fake agent launcher: Python 3 not found in the PATH");
    ExitCode::from(127)
}
