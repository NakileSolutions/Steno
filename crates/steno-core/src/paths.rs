//! Emplacements des fichiers. `STENO_HOME` remplace tout (tests, Linux, dev).
//!
//! Also where the programs Sténo starts are looked up ([`effective_path`]): Sténo never writes
//! its own environment, it hands the completed `PATH` to each lookup and each child process.

use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::OnceLock;
use std::time::Duration;

/// Dossier des données : `~/Library/Application Support/Steno` sur macOS,
/// `~/.local/share/Steno` sous Linux (`$XDG_DATA_HOME/Steno`).
pub(crate) fn home() -> PathBuf {
    // Unit tests keep to their own folders, whatever the environment (see `user_dir`).
    if !cfg!(test)
        && let Ok(h) = std::env::var("STENO_HOME")
        && !h.is_empty()
    {
        return PathBuf::from(h);
    }
    user_dir("data", dirs::data_dir())
}

/// Sténo's folder in one of the user's own (`kind`: `data` or `cache`).
#[cfg(not(test))]
fn user_dir(_kind: &str, parent: Option<PathBuf>) -> PathBuf {
    parent.unwrap_or_else(|| PathBuf::from(".")).join("Steno")
}

/// Unit tests never read, write or delete the user's own folders: each one has its own (it runs on
/// one thread), under the system's temporary folder. See [`test_dirs`].
#[cfg(test)]
fn user_dir(kind: &str, _parent: Option<PathBuf>) -> PathBuf {
    test_dirs::own().join(kind)
}

/// Folders of the unit tests: one per thread, inside a private folder new to this test run (never
/// one an earlier run left behind). A thread's folder is removed when the thread ends, a failed
/// test included (its panic ends the thread), and the run folder once no thread uses it.
#[cfg(test)]
mod test_dirs {
    use std::path::PathBuf;
    use std::sync::Mutex;

    /// The run folder and how many threads use it.
    static RUN: Mutex<Option<(PathBuf, usize)>> = Mutex::new(None);

    struct Own(PathBuf);

    impl Own {
        fn new() -> Own {
            let mut run = RUN.lock().unwrap_or_else(|e| e.into_inner());
            let (dir, users) = run.get_or_insert_with(|| {
                let mut new = tempfile::Builder::new();
                new.prefix("steno-unit-tests-");
                #[cfg(unix)]
                new.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700));
                (new.tempdir().expect("temporary folder for the unit tests").keep(), 0)
            });
            *users += 1;
            let thread: String = format!("{:?}", std::thread::current().id()).chars().filter(char::is_ascii_digit).collect();
            Own(dir.join(thread))
        }
    }

    impl Drop for Own {
        fn drop(&mut self) {
            let mut run = RUN.lock().unwrap_or_else(|e| e.into_inner());
            let _ = std::fs::remove_dir_all(&self.0);
            if let Some((dir, users)) = run.as_mut() {
                *users -= 1;
                if *users == 0 {
                    let _ = std::fs::remove_dir_all(dir);
                    *run = None;
                }
            }
        }
    }

    thread_local!(static OWN: Own = Own::new());

    /// This thread's folder.
    pub(super) fn own() -> PathBuf {
        OWN.with(|own| own.0.clone())
    }
}

pub fn db_path() -> PathBuf {
    home().join("steno.db")
}

/// Tampons audio temporaires : `~/Library/Caches/Steno` sur macOS, `~/.cache/Steno` sous Linux.
pub(crate) fn cache_dir() -> PathBuf {
    if !cfg!(test) && std::env::var("STENO_HOME").map(|h| !h.is_empty()).unwrap_or(false) {
        return home().join("cache");
    }
    user_dir("cache", dirs::cache_dir())
}

/// Dossiers d'exécution des agents (un par réunion, stable pour la reprise de session).
pub(crate) fn runs_dir() -> PathBuf {
    home().join("runs")
}

/// Meeting id usable as a folder name: 1 to 128 characters among `A-Z a-z 0-9 _ -`
/// (never `.`, `..` or `/`).
pub(crate) fn valid_meeting_id(id: &str) -> bool {
    (1..=128).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Folder of a meeting, direct child of `base` (`runs`, `cache`); `None` if the id cannot
/// name such a folder.
pub(crate) fn meeting_subdir(base: &Path, id: &str) -> Option<PathBuf> {
    if !valid_meeting_id(id) {
        return None;
    }
    let dir = base.join(id);
    (dir.parent() == Some(base) && dir.file_name().map(|n| n == id).unwrap_or(false)).then_some(dir)
}

/// Kept meeting audio (D-004), one file per meeting whose audio the user chose to keep.
pub(crate) fn audio_dir() -> PathBuf {
    home().join("audio")
}

pub(crate) fn backups_dir() -> PathBuf {
    home().join("backups")
}

pub fn logs_dir() -> PathBuf {
    home().join("logs")
}

/// Size above which a log file is rotated before it is opened ([`rotate_log`]): `steno.log` at
/// each start of the app, `update.log` at each update.
pub const LOG_ROTATE_BYTES: u64 = 10 * 1024 * 1024;

/// Keeps a log file bounded: when `path` is larger than `max_bytes`, it is renamed to
/// `<name>.1`, replacing the previous one, so at most two files are kept. Returns whether it was
/// rotated; a missing file is left alone.
pub fn rotate_log(path: &Path, max_bytes: u64) -> std::io::Result<bool> {
    let len = match std::fs::metadata(path) {
        Ok(m) => m.len(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    if len <= max_bytes {
        return Ok(false);
    }
    let mut previous = path.as_os_str().to_owned();
    previous.push(".1");
    std::fs::rename(path, previous)?;
    Ok(true)
}

/// Modèles audio du sidecar Linux (Parakeet, Silero…) : `STENO_MODELS_DIR`, sinon
/// `$STENO_HOME/models` si `STENO_HOME` est fixé, sinon `~/.local/share/Steno/models`.
/// (Sur macOS, le sidecar Swift range ses modèles lui-même, via FluidAudio.)
#[cfg_attr(not(target_os = "linux"), allow(dead_code, reason = "only the Linux sidecar has a models folder"))]
pub(crate) fn models_dir() -> PathBuf {
    models_dir_from(std::env::var("STENO_MODELS_DIR").ok().as_deref(), std::env::var("STENO_HOME").ok().as_deref(), dirs::data_dir())
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code, reason = "only the Linux sidecar has a models folder"))]
fn models_dir_from(models: Option<&str>, steno_home: Option<&str>, data: Option<PathBuf>) -> PathBuf {
    if let Some(m) = models.filter(|m| !m.is_empty()) {
        return PathBuf::from(m);
    }
    if let Some(h) = steno_home.filter(|h| !h.is_empty()) {
        return PathBuf::from(h).join("models");
    }
    data.unwrap_or_else(|| PathBuf::from(".")).join("Steno").join("models")
}

/// Reprend les données de l'ancien nom de l'app (« Scribe ») : dossiers des données et des
/// tampons, et base `scribe.db` → `steno.db` (avec ses fichiers WAL). Sans effet si les
/// nouveaux emplacements existent déjà ou si `STENO_HOME` est fixé.
pub fn migrate_legacy() -> std::io::Result<()> {
    // Unit tests never move the user's own folders (see `user_dir`).
    if cfg!(test) || std::env::var("STENO_HOME").map(|h| !h.is_empty()).unwrap_or(false) {
        return Ok(());
    }
    for (base, new) in [(dirs::data_dir(), home()), (dirs::cache_dir(), cache_dir())] {
        let Some(old) = base.map(|b| b.join("Scribe")) else { continue };
        if old.is_dir() && !new.exists() {
            std::fs::rename(&old, &new)?;
        }
    }
    migrate_db_file(&home())
}

fn migrate_db_file(dir: &Path) -> std::io::Result<()> {
    if dir.join("steno.db").exists() || !dir.join("scribe.db").exists() {
        return Ok(());
    }
    for suffix in ["", "-wal", "-shm"] {
        let old = dir.join(format!("scribe.db{suffix}"));
        if old.exists() {
            std::fs::rename(&old, dir.join(format!("steno.db{suffix}")))?;
        }
    }
    Ok(())
}

pub fn ensure_dirs() -> std::io::Result<()> {
    if let Err(e) = migrate_legacy() {
        tracing::warn!("data kept under the former name could not be taken over: {e}");
    }
    for d in [home(), cache_dir(), runs_dir(), backups_dir(), logs_dir()] {
        create_private_dir(&d)?;
    }
    Ok(())
}

/// Creates a folder (and its parents) readable by the user only (0700 on Unix); an existing
/// folder is brought back to 0700 when possible. Transcripts, prompts and logs are stored
/// there.
pub(crate) fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    if dir.as_os_str().is_empty() {
        return Ok(());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        Ok(())
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(dir)
    }
}

/// Writes a file readable by the user only (0600 on Unix), even if it already existed.
pub(crate) fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        opts.mode(0o600);
        let mut f = opts.open(path)?;
        f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        f.write_all(data)
    }
    #[cfg(not(unix))]
    {
        opts.open(path)?.write_all(data)
    }
}

// MARK: - Programs

/// Marks the `PATH` printed by the login shell, so whatever its profile prints is ignored.
const PATH_MARKER: &str = "__STENO_PATH__";

/// Time the login shell gets to print its `PATH`: a profile that waits for a terminal must not
/// block every program lookup.
const LOGIN_SHELL_TIMEOUT: Duration = Duration::from_secs(10);

/// `PATH` for the programs Sténo looks up and starts (agent CLIs, document converters, build
/// tools, the sidecar).
///
/// Started from the Finder, the Dock, a desktop shortcut or the session (launchd on macOS, the
/// applications menu or autostart on Linux), the app inherits a minimal `PATH` without the agent
/// CLIs (`~/.local/bin/claude`, Homebrew, nvm…). In order, without duplicates or empty entries:
/// 1. the process `PATH`, read on every call, so an explicit `PATH` (a terminal, the tests, the
///    fake agents of `fixtures/fake-bin`) always wins;
/// 2. the `PATH` of the user's login shell (rustup, asdf, mise, nvm… set up in the profile),
///    asked once per process, and only when it has no controlling terminal;
/// 3. the usual install directories (`~/.local/bin`, `~/.cargo/bin`, Homebrew, `/usr/local/bin`,
///    npm, Bun and Volta, Snap, `/usr/bin`, `/bin`).
pub fn effective_path() -> OsString {
    let current = std::env::var_os("PATH").unwrap_or_default();
    let home = std::env::var_os("HOME");
    merge_paths(&[&current, login_shell_path()], &standard_dirs(home.as_deref()))
}

/// Full path of `bin`, searched in [`effective_path`]; a name with a `/` is taken as a path
/// relative to the current directory.
pub fn resolve_program(bin: impl AsRef<OsStr>) -> Result<PathBuf, which::Error> {
    resolve_in(bin, &effective_path())
}

/// `std::process::Command` for `program`, whose `PATH` is [`effective_path`]: a script it runs
/// (`#!/usr/bin/env node`) finds its interpreter the same way Sténo found the script.
pub fn command(program: impl AsRef<OsStr>) -> std::process::Command {
    let mut cmd = std::process::Command::new(program);
    cmd.env("PATH", effective_path());
    cmd
}

/// Tokio version of [`command`].
pub(crate) fn async_command(program: impl AsRef<OsStr>) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(program);
    cmd.env("PATH", effective_path());
    cmd
}

fn resolve_in(bin: impl AsRef<OsStr>, path: &OsStr) -> Result<PathBuf, which::Error> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| std::env::temp_dir());
    which::which_in(bin, Some(path), cwd)
}

/// Usual install directories of command-line tools on macOS and Linux. Those under `home` are
/// left out when it is missing or not an absolute path.
fn standard_dirs(home: Option<&OsStr>) -> Vec<PathBuf> {
    let home = home.map(Path::new).filter(|h| h.is_absolute());
    let in_home = |dir: &str| home.map(|h| h.join(dir));
    let system = |dir: &str| Some(PathBuf::from(dir));
    [
        in_home(".local/bin"),
        in_home(".cargo/bin"),
        system("/opt/homebrew/bin"),
        // Rust installed by Homebrew (rustup is keg-only): needed by updates built from source.
        system("/opt/homebrew/opt/rustup/bin"),
        system("/opt/homebrew/sbin"),
        system("/usr/local/bin"),
        in_home(".npm-global/bin"),
        in_home(".bun/bin"),
        in_home(".volta/bin"),
        system("/snap/bin"),
        system("/home/linuxbrew/.linuxbrew/bin"),
        system("/usr/bin"),
        system("/bin"),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Joins the `PATH` lists in `lists`, then the directories of `extra`, keeping the first
/// occurrence of each directory. Empty entries (the current directory, for a shell) and entries
/// that a `PATH` cannot hold (a NUL byte, a `:`) are dropped.
fn merge_paths(lists: &[&OsStr], extra: &[PathBuf]) -> OsString {
    let mut dirs: Vec<PathBuf> = vec![];
    for dir in lists.iter().flat_map(std::env::split_paths).chain(extra.iter().cloned()) {
        let bytes = dir.as_os_str().as_encoded_bytes();
        if !bytes.is_empty() && !bytes.contains(&0) && !bytes.contains(&b':') && !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    let mut path = OsString::new();
    for (i, dir) in dirs.iter().enumerate() {
        if i > 0 {
            path.push(":");
        }
        path.push(dir);
    }
    path
}

/// `PATH` of the user's login shell, asked once per process (empty when the shell fails).
///
/// Not asked when the process has a controlling terminal: it was started from a shell, whose
/// `PATH` it already has, and an interactive shell would take over the terminal's foreground
/// process group (Ctrl-C would reach the shell, not Sténo).
fn login_shell_path() -> &'static OsStr {
    LOGIN_PATH.get_or_init(ask_login_shell)
}

fn ask_login_shell() -> OsString {
    if has_controlling_terminal() { OsString::new() } else { probe_login_shell().unwrap_or_default() }
}

static LOGIN_PATH: OnceLock<OsString> = OnceLock::new();

/// Asks the login shell for its `PATH` now, on a thread of its own, rather than at the first
/// program lookup: `steno serve` and the app call it as they start (#375).
pub fn warm_up_program_lookup() {
    let spawned = std::thread::Builder::new().name("login-shell-path".into()).spawn(|| {
        tracing::debug!("PATH: {} directories", std::env::split_paths(&effective_path()).count());
    });
    if let Err(e) = spawned {
        tracing::debug!("login shell PATH asked at the first lookup: {e}");
    }
}

/// Waits, off the async runtime, until the login shell's `PATH` is known. The probe can take up
/// to [`LOGIN_SHELL_TIMEOUT`]: an async function about to look a program up calls this first,
/// so the probe (or a wait for the one [`warm_up_program_lookup`] started) never holds a Tokio
/// worker that sidecar events and agent output share (#375). Immediate once it is known.
pub(crate) async fn program_lookup_ready() {
    init_off_runtime(&LOGIN_PATH, ask_login_shell).await;
}

/// Fills `cell` with `init` on Tokio's blocking pool, unless it is already filled.
async fn init_off_runtime(cell: &'static OnceLock<OsString>, init: fn() -> OsString) {
    if cell.get().is_none()
        && let Err(e) = tokio::task::spawn_blocking(move || {
            cell.get_or_init(init);
        })
        .await
    {
        tracing::debug!("login shell PATH: {e}");
    }
}

fn has_controlling_terminal() -> bool {
    cfg!(unix) && std::fs::File::open("/dev/tty").is_ok()
}

fn probe_login_shell() -> Option<OsString> {
    let default_shell = if cfg!(target_os = "macos") { "/bin/zsh" } else { "/bin/bash" };
    let shell = std::env::var_os("SHELL").filter(|s| !s.is_empty()).unwrap_or_else(|| default_shell.into());
    let mut child = match std::process::Command::new(&shell)
        .args(["-ilc", &format!("printf '{PATH_MARKER}%s{PATH_MARKER}' \"$PATH\"")])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(e) => {
            tracing::warn!("login shell PATH unavailable ({}): {e}", Path::new(&shell).display());
            return None;
        }
    };
    let mut stdout = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        // Up to the closing marker only: a process the profile left running in the background
        // may keep the pipe open long after the shell exited.
        let mut out = Vec::new();
        let mut chunk = [0u8; 4096];
        let read = loop {
            match stdout.read(&mut chunk) {
                Ok(0) => break Ok(out),
                Ok(n) => {
                    out.extend_from_slice(chunk.get(..n).unwrap_or_default());
                    if marked_path(&out).is_some() {
                        break Ok(out);
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => break Err(e),
            }
        };
        // Nobody listens any more once the probe timed out.
        let _ = tx.send(read);
    });
    let received = rx.recv_timeout(LOGIN_SHELL_TIMEOUT);
    // The shell exits right after printing; give it a moment before stopping it.
    for _ in 0..50 {
        if !matches!(child.try_wait(), Ok(None)) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    // Answered or not, the shell does not outlive the probe.
    if matches!(child.try_wait(), Ok(None))
        && let Err(e) = child.kill()
    {
        tracing::debug!("login shell: {e}");
    }
    if let Err(e) = child.wait() {
        tracing::debug!("login shell: {e}");
    }
    match received {
        Ok(Ok(out)) => marked_path(&out),
        Ok(Err(e)) => {
            tracing::warn!("login shell PATH unreadable: {e}");
            None
        }
        Err(_) => {
            tracing::warn!("login shell PATH: no answer within {} s", LOGIN_SHELL_TIMEOUT.as_secs());
            None
        }
    }
}

/// The text between the first two [`PATH_MARKER`]s of `out`.
fn marked_path(out: &[u8]) -> Option<OsString> {
    let out = String::from_utf8_lossy(out);
    let (_, rest) = out.split_once(PATH_MARKER)?;
    let (path, _) = rest.split_once(PATH_MARKER)?;
    Some(path.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dossier_des_modeles() {
        let data = Some(PathBuf::from("/home/u/.local/share"));
        assert_eq!(models_dir_from(Some("/m"), Some("/h"), data.clone()), PathBuf::from("/m"));
        assert_eq!(models_dir_from(Some(""), Some("/h"), data.clone()), PathBuf::from("/h/models"));
        assert_eq!(models_dir_from(None, None, data), PathBuf::from("/home/u/.local/share/Steno/models"));
    }

    #[test]
    fn reprise_de_la_base_de_l_ancien_nom() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("scribe.db"), b"db").unwrap();
        std::fs::write(d.path().join("scribe.db-wal"), b"wal").unwrap();
        migrate_db_file(d.path()).unwrap();
        assert_eq!(std::fs::read(d.path().join("steno.db")).unwrap(), b"db");
        assert_eq!(std::fs::read(d.path().join("steno.db-wal")).unwrap(), b"wal");
        assert!(!d.path().join("scribe.db").exists());
        // Déjà migrée : rien ne bouge.
        std::fs::write(d.path().join("scribe.db"), b"ancienne").unwrap();
        migrate_db_file(d.path()).unwrap();
        assert_eq!(std::fs::read(d.path().join("steno.db")).unwrap(), b"db");
    }

    #[test]
    fn a_log_over_the_limit_is_rotated_and_only_two_files_are_kept() {
        let d = tempfile::tempdir().unwrap();
        let log = d.path().join("steno.log");
        let old = d.path().join("steno.log.1");
        std::fs::write(&old, b"oldest").unwrap();
        std::fs::write(&log, b"0123456789").unwrap();
        assert!(rotate_log(&log, 9).unwrap());
        assert!(!log.exists());
        assert_eq!(std::fs::read(&old).unwrap(), b"0123456789");
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_log_within_the_limit_or_missing_is_left_alone() {
        let d = tempfile::tempdir().unwrap();
        let log = d.path().join("update.log");
        assert!(!rotate_log(&log, 10).unwrap());
        assert!(!log.exists());
        std::fs::write(&log, b"0123456789").unwrap();
        assert!(!rotate_log(&log, 10).unwrap());
        assert_eq!(std::fs::read(&log).unwrap(), b"0123456789");
        assert!(!d.path().join("update.log.1").exists());
    }

    #[test]
    fn meeting_ids_without_traversal() {
        let base = Path::new("/donnees/runs");
        for id in ["2026-11-27-1030-daily-orion", "_global", "_test", "m1", "a_b-C9"] {
            assert_eq!(meeting_subdir(base, id), Some(base.join(id)), "{id}");
        }
        for id in ["", ".", "..", "../..", "../steno.db", "a/b", "/etc", "a\\b", "réunion", "a b", "x\0y", "x".repeat(129).as_str()] {
            assert!(meeting_subdir(base, id).is_none(), "{id:?}");
        }
    }

    /// A unit test's data and cache folders go when its thread ends, even when it fails: nothing
    /// piles up in the temporary folder and no later test sees what an earlier one left.
    #[test]
    fn a_test_s_own_folders_go_when_it_ends_even_on_failure() {
        let write_in_own_folders = || {
            let (data, cache) = (home(), cache_dir());
            for dir in [&data, &cache] {
                std::fs::create_dir_all(dir.join("m1")).unwrap();
                std::fs::write(dir.join("m1/me.wav"), b"RIFF").unwrap();
            }
            (data, cache)
        };
        let (data, cache) = std::thread::spawn(write_in_own_folders).join().unwrap();
        assert_ne!(data, home(), "each thread has its own folders");
        for dir in [&data, &cache] {
            assert!(!dir.exists(), "{} left behind", dir.display());
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let failed = std::thread::spawn(move || {
            tx.send(write_in_own_folders()).unwrap();
            panic!("made-up test failure");
        })
        .join();
        assert!(failed.is_err());
        let (data, cache) = rx.recv().unwrap();
        for dir in [&data, &cache] {
            assert!(!dir.exists(), "{} left behind by a failed test", dir.display());
        }
    }

    /// The folder that holds them is new and private to this test run: never one an earlier run
    /// with the same process id left behind.
    #[cfg(unix)]
    #[test]
    fn the_test_run_folder_is_new_and_private() {
        use std::os::unix::fs::PermissionsExt;
        let own = home();
        let run = own.parent().and_then(Path::parent).unwrap();
        assert!(run.starts_with(std::env::temp_dir()), "{}", run.display());
        assert_ne!(run, std::env::temp_dir().join(format!("steno-unit-tests-{}", std::process::id())));
        assert_eq!(std::fs::metadata(run).unwrap().permissions().mode() & 0o777, 0o700);
    }

    #[cfg(unix)]
    #[test]
    fn private_folders_and_files() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("runs/reunion");
        create_private_dir(&dir).unwrap();
        assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        create_private_dir(&dir).unwrap();
        assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700, "existing folder tightened");
        let f = dir.join("prompt.md");
        std::fs::write(&f, "ancien").unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
        write_private(&f, b"transcription").unwrap();
        assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::read(&f).unwrap(), b"transcription");
    }

    #[test]
    fn process_path_comes_first_then_login_shell_then_standard_dirs() {
        let merged = merge_paths(
            &[OsStr::new("/fake/bin::/usr/bin:"), OsStr::new("/login/bin:/fake/bin:/a\0b")],
            &[PathBuf::from("/usr/bin"), PathBuf::from("/opt/tools/bin"), PathBuf::from(""), PathBuf::from("/home/we:ird/.local/bin")],
        );
        assert_eq!(merged, "/fake/bin:/usr/bin:/login/bin:/opt/tools/bin");
        assert_eq!(merge_paths(&[OsStr::new("")], &[]), "");
    }

    #[test]
    fn standard_dirs_depend_on_an_absolute_home() {
        let dirs = standard_dirs(Some(OsStr::new("/home/ines")));
        assert_eq!(dirs[..2], [PathBuf::from("/home/ines/.local/bin"), PathBuf::from("/home/ines/.cargo/bin")]);
        assert!(dirs.contains(&PathBuf::from("/home/ines/.volta/bin")));
        assert_eq!(dirs[dirs.len() - 2..], [PathBuf::from("/usr/bin"), PathBuf::from("/bin")]);
        let system_only = standard_dirs(None);
        assert_eq!(system_only.len(), dirs.len() - 5);
        assert!(system_only.iter().all(|d| !d.starts_with("/home/ines")));
        assert_eq!(standard_dirs(Some(OsStr::new(""))), system_only);
        assert_eq!(standard_dirs(Some(OsStr::new("relative/home"))), system_only);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn program_lookup_waits_off_the_async_runtime() {
        // A slow login shell (up to 10 s) must not stall the runtime the live session and agent
        // output share: on a single-threaded one, another task keeps running meanwhile (#375).
        static SLOW: OnceLock<OsString> = OnceLock::new();
        let ticks = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
        let counter = ticks.clone();
        let ticker = tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(10)).await;
                counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
        });
        init_off_runtime(&SLOW, || {
            std::thread::sleep(Duration::from_millis(300));
            "/opt/made-up/bin".into()
        })
        .await;
        assert_eq!(SLOW.get().map(OsString::as_os_str), Some(OsStr::new("/opt/made-up/bin")));
        assert!(ticks.load(std::sync::atomic::Ordering::SeqCst) >= 5, "the runtime stalled during the probe");
        // Known: no second probe.
        init_off_runtime(&SLOW, || unreachable!("asked twice")).await;
        ticker.abort();
        // The real one: known once it returns.
        program_lookup_ready().await;
        assert!(LOGIN_PATH.get().is_some());
    }

    #[test]
    fn effective_path_starts_with_the_process_path() {
        let current = std::env::var_os("PATH").unwrap_or_default();
        let mut expected: Vec<PathBuf> = vec![];
        for d in std::env::split_paths(&current) {
            if !d.as_os_str().is_empty() && !expected.contains(&d) {
                expected.push(d);
            }
        }
        let effective: Vec<PathBuf> = std::env::split_paths(&effective_path()).collect();
        assert_eq!(effective[..expected.len()], expected[..]);
        assert!(effective.contains(&PathBuf::from("/usr/bin")));
        assert_eq!(command("true").get_envs().find(|(k, _)| *k == "PATH").and_then(|(_, v)| v), Some(effective_path().as_os_str()));
        let tokio_cmd = async_command("true");
        assert_eq!(tokio_cmd.as_std().get_envs().find(|(k, _)| *k == "PATH").and_then(|(_, v)| v), Some(effective_path().as_os_str()));
    }

    #[test]
    fn login_shell_output_is_read_between_markers() {
        assert_eq!(marked_path(b"motd\n__STENO_PATH__/a:/b__STENO_PATH__trailer"), Some("/a:/b".into()));
        assert_eq!(marked_path(b"__STENO_PATH____STENO_PATH__"), Some("".into()));
        assert_eq!(marked_path(b"__STENO_PATH__/a:/b"), None);
        assert_eq!(marked_path(b""), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_script_found_in_an_extra_dir_finds_its_interpreter_there() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let script = |name: &str, body: &str| {
            let p = dir.path().join(name);
            std::fs::write(&p, body).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            p
        };
        script("steno-test-interpreter", "#!/bin/sh\necho \"interpreted $(basename \"$1\")\"\n");
        let tool = script("steno-test-tool", "#!/usr/bin/env steno-test-interpreter\n");
        let before = std::env::var_os("PATH");
        let current = before.clone().unwrap_or_default();
        let path = merge_paths(&[dir.path().as_os_str(), &current], &standard_dirs(None));
        assert!(resolve_in("steno-test-tool", &current).is_err());
        let found = resolve_in("steno-test-tool", &path).unwrap();
        assert_eq!(found, tool);
        let out = std::process::Command::new(&found).env("PATH", &path).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(String::from_utf8_lossy(&out.stdout), "interpreted steno-test-tool\n");
        assert_eq!(std::env::var_os("PATH"), before, "the process environment is never written");
    }
}
