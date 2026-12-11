//! The fake agent CLIs of `fixtures/fake-bin`, as the tests put them in the `PATH` or name them
//! by path (`STENO_LLM`).
//!
//! On macOS and Linux, the scripts themselves (their shebang starts Python). On Windows, which
//! only starts programs, copies of the `steno-test-fake-agent` launcher named after each script
//! (`tests/support/fake_agent.rs`), in a folder of the target directory.
#![cfg(test)]
#![allow(dead_code, reason = "each test file uses only some of these helpers")]

use std::ffi::OsString;
use std::path::PathBuf;

/// Folder of the fake CLIs, to put first in the `PATH`.
pub(crate) fn dir() -> PathBuf {
    #[cfg(windows)]
    {
        launchers().clone()
    }
    #[cfg(not(windows))]
    {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/fake-bin").canonicalize().unwrap()
    }
}

/// Path of the fake `name` (`steno-llm`, `claude`…), for a test that names it by path.
pub(crate) fn program(name: &str) -> PathBuf {
    dir().join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
}

/// `PATH` with the fake CLIs first, then the inherited one.
pub(crate) fn path() -> OsString {
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    std::env::join_paths(std::iter::once(dir()).chain(std::env::split_paths(&inherited))).unwrap()
}

/// Names of the fake CLIs (files of `fixtures/fake-bin`).
#[cfg(windows)]
const FAKES: &[&str] = &["agy", "claude", "codex", "grok", "steno-llm"];

/// Writes the launchers once per test process. A copy that is already identical is left alone:
/// it may be running (started by another test), and Windows cannot replace a running program.
#[cfg(windows)]
fn launchers() -> &'static PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("fake-bin");
        std::fs::create_dir_all(&dir).unwrap();
        let launcher = std::fs::read(env!("CARGO_BIN_EXE_steno-test-fake-agent")).unwrap();
        for name in FAKES {
            let exe = dir.join(format!("{name}.exe"));
            if std::fs::read(&exe).is_ok_and(|old| old == launcher) {
                continue;
            }
            let tmp = dir.join(format!("{name}.{}.tmp", std::process::id()));
            std::fs::write(&tmp, &launcher).unwrap();
            std::fs::rename(&tmp, &exe).unwrap_or_else(|e| panic!("{}: {e} (still running since an earlier test run?)", exe.display()));
        }
        dir
    })
}
