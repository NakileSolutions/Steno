//! Emplacements des fichiers. `STENO_HOME` remplace tout (tests, Linux, dev).
//!
//! Also where the programs Sténo starts are looked up ([`effective_path`]): Sténo never writes
//! its own environment, it hands the completed `PATH` to each lookup and each child process.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

/// Dossier des données : `~/Library/Application Support/Steno` sur macOS,
/// `~/.local/share/Steno` sous Linux (`$XDG_DATA_HOME/Steno`), `%LOCALAPPDATA%\Steno` on Windows.
pub(crate) fn home() -> PathBuf {
    // Unit tests keep to their own folders, whatever the environment (see `user_dir`).
    if !cfg!(test)
        && let Ok(h) = std::env::var("STENO_HOME")
        && !h.is_empty()
    {
        return PathBuf::from(h);
    }
    user_dir("data", data_parent())
}

/// The user's folder that holds Sténo's data folder: `dirs::data_dir()` on macOS and Linux, the
/// local `%LOCALAPPDATA%` on Windows rather than the roaming `%APPDATA%` that `dirs::data_dir()`
/// names there: the database, the kept audio and the models (about 700 MB) belong to this
/// computer and must not follow a roaming profile to a server.
fn data_parent() -> Option<PathBuf> {
    if cfg!(windows) { dirs::data_local_dir() } else { dirs::data_dir() }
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

/// Tampons audio temporaires : `~/Library/Caches/Steno` sur macOS, `~/.cache/Steno` sous Linux,
/// `%LOCALAPPDATA%\Steno\cache` on Windows (the system's cache folder there is `%LOCALAPPDATA%`
/// itself, which already holds the data folder).
pub(crate) fn cache_dir() -> PathBuf {
    if !cfg!(test) && (cfg!(windows) || std::env::var("STENO_HOME").map(|h| !h.is_empty()).unwrap_or(false)) {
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
    models_dir_from(std::env::var("STENO_MODELS_DIR").ok().as_deref(), std::env::var("STENO_HOME").ok().as_deref(), data_parent())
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
    // The former name never shipped on Windows: a `Scribe` folder there belongs to another app.
    if cfg!(test) || cfg!(windows) || std::env::var("STENO_HOME").map(|h| !h.is_empty()).unwrap_or(false) {
        return Ok(());
    }
    for (base, new) in [(data_parent(), home()), (dirs::cache_dir(), cache_dir())] {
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
///
/// On Windows the folder gets a protected access list (nothing inherited from its parent) that
/// grants the user, `SYSTEM` and the administrators only, as the user's profile does, and that
/// every file and folder inside inherits: the same under `%LOCALAPPDATA%` and in a `STENO_HOME`
/// elsewhere. A folder whose list is already protected is left as it is (`win32::make_owner_only`).
/// A volume without access lists (FAT, some network shares) only gets a warning in the log.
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
    #[cfg(windows)]
    {
        std::fs::create_dir_all(dir)?;
        if let Err(e) = crate::win32::make_owner_only(dir) {
            tracing::warn!("{}: access list not restricted to the user: {e}", dir.display());
        }
        Ok(())
    }
    #[cfg(not(any(unix, windows)))]
    {
        std::fs::create_dir_all(dir)
    }
}

/// Writes a file readable by the user only (0600 on Unix), even if it already existed. On Windows
/// it inherits its folder's owner-only access list (see [`create_private_dir`]).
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
#[cfg_attr(windows, allow(dead_code, reason = "no login shell on Windows"))]
const PATH_MARKER: &str = "__STENO_PATH__";

/// Time the login shell gets to print its `PATH`: a profile that waits for a terminal must not
/// block every program lookup.
#[cfg_attr(windows, allow(dead_code, reason = "no login shell on Windows"))]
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
///    asked once per process, and only when it has no controlling terminal; on Windows, the
///    system and user `Path` of the registry instead, read once per process (a program installed
///    after the session started is found without logging out);
/// 3. the usual install directories (`~/.local/bin`, `~/.cargo/bin`, Homebrew, `/usr/local/bin`,
///    npm, Bun and Volta, Snap, `/usr/bin`, `/bin`; on Windows: npm, WinGet, Scoop, Cargo,
///    `~\.local\bin`, Node.js and `System32`).
pub fn effective_path() -> OsString {
    let current = std::env::var_os("PATH").unwrap_or_default();
    merge_paths(&[&current, login_shell_path()], &standard_dirs())
}

/// File name of the program `name` on this system: `name.exe` on Windows, `name` elsewhere. For
/// the programs installed with Sténo and looked up by path (the audio sidecar, `steno-llm`);
/// [`resolve_program`] adds the suffix by itself.
pub fn exe_name(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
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
    resolve_preferring(bin.as_ref(), path, std::env::consts::EXE_SUFFIX)
}

/// Looks `bin` up in `path`, a bare name first as `<bin><native>` in every directory of `path`.
///
/// On Windows (`native` = `.exe`), npm installs each CLI as a `.cmd` shim, which Windows runs
/// through `cmd.exe`: Rust then refuses the arguments it cannot quote safely for it, and the
/// shim adds a `cmd.exe` between Sténo and the agent. When the same CLI also has a native
/// `.exe` (Claude Code's installer, WinGet, Scoop), that one wins even when the shim's folder
/// comes first in the `PATH`. Elsewhere `native` is empty and this is a plain lookup.
fn resolve_preferring(bin: &OsStr, path: &OsStr, native: &str) -> Result<PathBuf, which::Error> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| std::env::temp_dir());
    if !native.is_empty() && Path::new(bin).components().count() == 1 {
        let mut name = bin.to_os_string();
        name.push(native);
        if let Ok(found) = which::which_in(&name, Some(path), &cwd) {
            return Ok(found);
        }
    }
    which::which_in(bin, Some(path), cwd)
}

/// Usual install directories of command-line tools on this system.
fn standard_dirs() -> Vec<PathBuf> {
    if cfg!(windows) {
        windows_standard_dirs(|name| std::env::var_os(name))
    } else {
        unix_standard_dirs(std::env::var_os("HOME").as_deref())
    }
}

/// Usual install directories of command-line tools on Windows, from the environment variables
/// `var` gives (`USERPROFILE`, `APPDATA`, `LOCALAPPDATA`, `ProgramFiles`, `SystemRoot`): the
/// native installers of the agent CLIs (`%USERPROFILE%\.local\bin`), Cargo, npm's global folder,
/// WinGet, Scoop, Bun, Volta, Node.js, then the system's own folders. A directory whose variable
/// is missing or not an absolute path is left out.
#[cfg_attr(not(windows), allow(dead_code, reason = "only used on Windows, tested everywhere"))]
fn windows_standard_dirs(var: impl Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    let under = |name: &str, parts: &[&str]| {
        let base = PathBuf::from(var(name)?);
        base.is_absolute().then(|| parts.iter().fold(base, |dir, part| dir.join(part)))
    };
    [
        under("USERPROFILE", &[".local", "bin"]),
        under("USERPROFILE", &[".cargo", "bin"]),
        under("APPDATA", &["npm"]),
        under("LOCALAPPDATA", &["Microsoft", "WinGet", "Links"]),
        under("USERPROFILE", &["scoop", "shims"]),
        under("USERPROFILE", &[".bun", "bin"]),
        under("LOCALAPPDATA", &["Volta", "bin"]),
        under("ProgramFiles", &["nodejs"]),
        under("SystemRoot", &["System32"]),
        under("SystemRoot", &[]),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Usual install directories of command-line tools on macOS and Linux. Those under `home` are
/// left out when it is missing or not an absolute path.
#[cfg_attr(windows, allow(dead_code, reason = "not used on Windows"))]
fn unix_standard_dirs(home: Option<&OsStr>) -> Vec<PathBuf> {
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
/// occurrence of each directory, with this system's separator (`:`, `;` on Windows). Empty
/// entries (the current directory, for a shell) and entries that a `PATH` cannot hold (a NUL
/// byte; a `:` on Unix, a `"` on Windows) are dropped. A `C:\…` entry is kept on Windows.
fn merge_paths(lists: &[&OsStr], extra: &[PathBuf]) -> OsString {
    let mut dirs: Vec<PathBuf> = vec![];
    for dir in lists.iter().flat_map(std::env::split_paths).chain(extra.iter().cloned()) {
        let bytes = dir.as_os_str().as_encoded_bytes();
        if !bytes.is_empty() && !bytes.contains(&0) && std::env::join_paths([&dir]).is_ok() && !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    // Cannot fail: every entry was checked above.
    std::env::join_paths(&dirs).unwrap_or_default()
}

/// `PATH` of the user's login shell, asked once per process (empty when the shell fails).
///
/// Not asked when the process has a controlling terminal: it was started from a shell, whose
/// `PATH` it already has, and an interactive shell would take over the terminal's foreground
/// process group (Ctrl-C would reach the shell, not Sténo).
fn login_shell_path() -> &'static OsStr {
    LOGIN_PATH.get_or_init(ask_login_shell)
}

#[cfg(not(windows))]
fn ask_login_shell() -> OsString {
    if has_controlling_terminal() { OsString::new() } else { probe_login_shell().unwrap_or_default() }
}

/// Windows has no login shell to ask: the session's `PATH` is built from the registry, the
/// system's `Path` then the user's, which is read again here (see [`registry`]).
#[cfg(windows)]
fn ask_login_shell() -> OsString {
    registry::session_path()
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

#[cfg(not(windows))]
fn has_controlling_terminal() -> bool {
    cfg!(unix) && std::fs::File::open("/dev/tty").is_ok()
}

/// Expands the `%NAME%` references of a registry value of type `REG_EXPAND_SZ` with `var`, as
/// Windows does when it builds a session's environment. An unknown variable, or a lone `%`, is
/// left as it is.
#[cfg_attr(not(windows), allow(dead_code, reason = "only used on Windows, tested everywhere"))]
fn expand_env_refs(value: &str, var: impl Fn(&str) -> Option<OsString>) -> OsString {
    let mut out = OsString::new();
    let mut rest = value;
    while let Some(start) = rest.find('%') {
        let (before, after) = rest.split_at(start);
        out.push(before);
        let after = after.get(1..).unwrap_or_default();
        match after.find('%') {
            Some(end) => {
                let name = after.get(..end).unwrap_or_default();
                match (!name.is_empty()).then(|| var(name)).flatten() {
                    Some(v) => out.push(v),
                    None => {
                        out.push("%");
                        out.push(name);
                        out.push("%");
                    }
                }
                rest = after.get(end + 1..).unwrap_or_default();
            }
            None => {
                out.push("%");
                rest = after;
            }
        }
    }
    out.push(rest);
    out
}

/// The `PATH` that Windows gives a new session, and other values, read from the registry.
#[cfg(windows)]
pub(crate) mod registry {
    use std::ffi::{OsStr, OsString};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_EXPAND_SZ, RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegGetValueW,
    };

    const SYSTEM_ENVIRONMENT: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment";

    /// The system's `Path`, then the user's, their `%NAME%` references expanded (empty when
    /// neither can be read).
    pub(super) fn session_path() -> OsString {
        let system = string_value(HKEY_LOCAL_MACHINE, SYSTEM_ENVIRONMENT, "Path").unwrap_or_default();
        let user = string_value(HKEY_CURRENT_USER, "Environment", "Path").unwrap_or_default();
        super::merge_paths(&[&system, &user], &[])
    }

    /// A string value under `HKEY_LOCAL_MACHINE` (`machine`) or `HKEY_CURRENT_USER`, `None` when
    /// missing or unreadable (Windows build, WebView2 version for `steno doctor`).
    pub(crate) fn read_string(machine: bool, key: &str, name: &str) -> Option<String> {
        let root = if machine { HKEY_LOCAL_MACHINE } else { HKEY_CURRENT_USER };
        string_value(root, key, name).map(|v| v.to_string_lossy().into_owned())
    }

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    /// A `REG_SZ` or `REG_EXPAND_SZ` value, expanded with this process's environment.
    fn string_value(root: HKEY, key: &str, name: &str) -> Option<OsString> {
        let (key, name) = (wide(key), wide(name));
        let mut buf: Vec<u16> = vec![0; 1024];
        for _ in 0..4 {
            let mut bytes = u32::try_from(buf.len() * 2).ok()?;
            let mut kind = 0u32;
            let status = get_value(root, &key, &name, &mut kind, &mut buf, &mut bytes);
            if status == ERROR_MORE_DATA {
                buf.resize(usize::try_from(bytes).ok()?.div_ceil(2) + 1, 0);
                continue;
            }
            if status != ERROR_SUCCESS {
                return None;
            }
            buf.truncate(usize::try_from(bytes).ok()? / 2);
            while buf.last() == Some(&0) {
                buf.pop();
            }
            let text = OsString::from_wide(&buf);
            if kind != REG_EXPAND_SZ {
                return Some(text);
            }
            return Some(super::expand_env_refs(&text.to_string_lossy(), |v| std::env::var_os(v)));
        }
        None
    }

    /// `RegGetValueW` for a string value, unexpanded; `bytes` holds the size of `buf` in bytes
    /// and receives the size of the value.
    #[expect(unsafe_code, reason = "reading the registry is a Win32 call; std has no API for it")]
    fn get_value(root: HKEY, key: &[u16], name: &[u16], kind: &mut u32, buf: &mut [u16], bytes: &mut u32) -> u32 {
        if key.last() != Some(&0) || name.last() != Some(&0) || usize::try_from(*bytes).map_or(true, |b| b > buf.len() * 2) {
            return u32::MAX;
        }
        // SAFETY: `key` and `name` are NUL-terminated UTF-16 strings (checked above) that outlive
        // the call; `buf` is writable for `*bytes` bytes (checked above), and `kind` and `bytes`
        // are valid for writes. `RegGetValueW` writes no more than `*bytes` bytes into `buf` and
        // returns `ERROR_MORE_DATA` when the value does not fit. A predefined root key needs no
        // closing.
        unsafe {
            RegGetValueW(
                root,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND,
                kind,
                buf.as_mut_ptr().cast(),
                bytes,
            )
        }
    }
}

#[cfg(not(windows))]
fn probe_login_shell() -> Option<OsString> {
    use std::io::Read;
    use std::process::Stdio;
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
#[cfg_attr(windows, allow(dead_code, reason = "no login shell on Windows"))]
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

    #[cfg(unix)]
    #[test]
    fn process_path_comes_first_then_login_shell_then_standard_dirs() {
        let merged = merge_paths(
            &[OsStr::new("/fake/bin::/usr/bin:"), OsStr::new("/login/bin:/fake/bin:/a\0b")],
            &[PathBuf::from("/usr/bin"), PathBuf::from("/opt/tools/bin"), PathBuf::from(""), PathBuf::from("/home/we:ird/.local/bin")],
        );
        assert_eq!(merged, "/fake/bin:/usr/bin:/login/bin:/opt/tools/bin");
        assert_eq!(merge_paths(&[OsStr::new("")], &[]), "");
    }

    /// Windows: entries are separated by `;` and every one holds a `:` after its drive letter.
    #[cfg(windows)]
    #[test]
    fn windows_entries_with_a_drive_letter_are_kept() {
        let merged = merge_paths(
            &[OsStr::new(r"C:\Fake\bin;;C:\Windows\System32;"), OsStr::new("C:\\Login\\bin;C:\\Fake\\bin;C:\\a\0b")],
            &[PathBuf::from(r"C:\Program Files\nodejs"), PathBuf::from(""), PathBuf::from(r#"C:\we"ird"#)],
        );
        assert_eq!(merged, r"C:\Fake\bin;C:\Windows\System32;C:\Login\bin;C:\Program Files\nodejs");
    }

    /// Whatever the system: a list built with its own separator comes back whole, in order and
    /// without duplicates, and an entry that cannot be written in a `PATH` is dropped.
    #[test]
    fn merged_path_uses_this_system_s_separator() {
        let root = if cfg!(windows) { r"C:\" } else { "/" };
        let dir = |name: &str| Path::new(root).join("made-up").join(name);
        let process = std::env::join_paths([dir("one"), dir("two")]).unwrap();
        let login = std::env::join_paths([dir("two"), dir("three")]).unwrap();
        let separator = if cfg!(windows) { "a;b" } else { "a:b" };
        let merged = merge_paths(&[&process, &login], &[dir("four"), dir("one"), PathBuf::from(format!("{root}{separator}"))]);
        let back: Vec<PathBuf> = std::env::split_paths(&merged).collect();
        if cfg!(windows) {
            // Windows quotes an entry that holds its separator, and keeps it.
            assert_eq!(back[..4], [dir("one"), dir("two"), dir("three"), dir("four")]);
        } else {
            assert_eq!(back, [dir("one"), dir("two"), dir("three"), dir("four")]);
        }
    }

    #[test]
    fn standard_dirs_depend_on_an_absolute_home() {
        // An absolute home on this system (`/home/…` is not one on Windows).
        let home = Path::new(if cfg!(windows) { r"C:\Users\ines" } else { "/home/ines" });
        let dirs = unix_standard_dirs(Some(home.as_os_str()));
        assert_eq!(dirs[..2], [home.join(".local/bin"), home.join(".cargo/bin")]);
        assert!(dirs.contains(&home.join(".volta/bin")));
        assert_eq!(dirs[dirs.len() - 2..], [PathBuf::from("/usr/bin"), PathBuf::from("/bin")]);
        let system_only = unix_standard_dirs(None);
        assert_eq!(system_only.len(), dirs.len() - 5);
        assert!(system_only.iter().all(|d| !d.starts_with(home)));
        // An absolute path on this system (`/…` is not one on Windows).
        if cfg!(unix) {
            assert_eq!(unix_standard_dirs(Some(OsStr::new(""))), system_only);
            assert_eq!(unix_standard_dirs(Some(OsStr::new("relative/home"))), system_only);
        }
    }

    #[test]
    fn windows_standard_dirs_come_from_the_user_s_folders() {
        let root = if cfg!(windows) { r"C:\" } else { "/" };
        let profile = Path::new(root).join("Users").join("ines");
        let env = |profile: &Path| {
            let profile = profile.to_path_buf();
            move |name: &str| -> Option<OsString> {
                Some(match name {
                    "USERPROFILE" => profile.clone().into(),
                    "APPDATA" => profile.join("AppData").join("Roaming").into(),
                    "LOCALAPPDATA" => profile.join("AppData").join("Local").into(),
                    "SystemRoot" => Path::new(root).join("Windows").into(),
                    _ => return None,
                })
            }
        };
        let dirs = windows_standard_dirs(env(&profile));
        assert_eq!(dirs[..2], [profile.join(".local").join("bin"), profile.join(".cargo").join("bin")]);
        assert!(dirs.contains(&profile.join("AppData").join("Roaming").join("npm")));
        assert!(dirs.contains(&profile.join("AppData").join("Local").join("Microsoft").join("WinGet").join("Links")));
        // `ProgramFiles` is missing: no Node.js folder.
        assert!(!dirs.iter().any(|d| d.ends_with("nodejs")));
        assert_eq!(dirs[dirs.len() - 2..], [Path::new(root).join("Windows").join("System32"), Path::new(root).join("Windows")]);
        // A relative variable is no folder.
        let relative = windows_standard_dirs(env(Path::new("relative")));
        assert!(relative.iter().all(|d| d.is_absolute()));
        assert_eq!(relative.len(), 2);
        assert!(windows_standard_dirs(|_| None).is_empty());
    }

    #[test]
    fn registry_values_expand_their_variables() {
        let var = |name: &str| match name {
            "SystemRoot" => Some(OsString::from(r"C:\Windows")),
            "USERPROFILE" => Some(OsString::from(r"C:\Users\ines")),
            _ => None,
        };
        assert_eq!(
            expand_env_refs(r"%SystemRoot%\system32;%USERPROFILE%\.local\bin", var),
            r"C:\Windows\system32;C:\Users\ines\.local\bin"
        );
        assert_eq!(expand_env_refs(r"%Unknown%\bin;50%;%%", var), r"%Unknown%\bin;50%;%%");
        assert_eq!(expand_env_refs(r"C:\Tools", var), r"C:\Tools");
        assert_eq!(expand_env_refs("", var), "");
    }

    #[test]
    fn program_file_names_have_this_system_s_suffix() {
        assert_eq!(exe_name("steno-audio"), if cfg!(windows) { "steno-audio.exe" } else { "steno-audio" });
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
        let system_dir = standard_dirs().pop().unwrap();
        assert!(effective.contains(&system_dir), "{}", system_dir.display());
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
        let path = merge_paths(&[dir.path().as_os_str(), &current], &unix_standard_dirs(None));
        assert!(resolve_in("steno-test-tool", &current).is_err());
        let found = resolve_in("steno-test-tool", &path).unwrap();
        assert_eq!(found, tool);
        let out = std::process::Command::new(&found).env("PATH", &path).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(String::from_utf8_lossy(&out.stdout), "interpreted steno-test-tool\n");
        assert_eq!(std::env::var_os("PATH"), before, "the process environment is never written");
    }

    /// Windows' `.exe` over an npm `.cmd` shim, played on Unix with a made-up suffix: the native
    /// program wins even in a later directory, the shim is the fallback, and a path is taken as
    /// it is.
    #[cfg(unix)]
    #[test]
    fn a_native_program_wins_over_a_shim_earlier_in_the_path() {
        use std::os::unix::fs::PermissionsExt;
        let (shims, native) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let program = |dir: &Path, name: &str| {
            let p = dir.join(name);
            std::fs::write(&p, "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            p
        };
        let shim = program(shims.path(), "made-up-agent");
        let exe = program(native.path(), "made-up-agent.native");
        let path = std::env::join_paths([shims.path(), native.path()]).unwrap();
        let find = |bin: &str, suffix: &str| resolve_preferring(OsStr::new(bin), &path, suffix).unwrap();
        assert_eq!(find("made-up-agent", ".native"), exe);
        assert_eq!(find("made-up-agent", ""), shim);
        std::fs::remove_file(&exe).unwrap();
        assert_eq!(find("made-up-agent", ".native"), shim);
        assert_eq!(find(shim.to_str().unwrap(), ".native"), shim);
    }
}
