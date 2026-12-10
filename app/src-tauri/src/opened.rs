//! `.steno` files the OS asks Sténo to open: a double-click in the Finder or a file manager,
//! "Open with Sténo", or `steno-app <file.steno>`.
//!
//! macOS sends them as `file://` URLs (`RunEvent::Opened`, at launch too); Linux passes them as
//! arguments (`Exec=steno-app %f` in the desktop entry), and so does Windows (the NSIS file
//! association runs `steno-app.exe "%1"` with a `C:\…` path), to the new process or, through
//! `tauri-plugin-single-instance`, to the one already running. Either way, only the paths of
//! existing regular `*.steno` files are kept. They wait in [`OpenedFiles`] until the interface
//! takes them (`take_opened_files`, when its main screen starts and on `steno://opened-files`), so
//! a file opened at launch is not lost while the page loads. The interface then has the core read
//! each one (`open_meeting_file`: bounded read, the whole `.steno` check) and asks the user before
//! anything is imported.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager};

/// Files kept from one call: the OS never sends more at once for a double-click.
const MAX_FILES: usize = 16;

/// Event telling the main window that files wait (`take_opened_files`).
pub(crate) const EVENT: &str = "steno://opened-files";

/// `.steno` files received from the OS that the interface has not taken yet.
#[derive(Debug, Default)]
pub(crate) struct OpenedFiles(Mutex<Vec<PathBuf>>);

impl OpenedFiles {
    /// Adds `paths` after those already waiting, without repeats, [`MAX_FILES`] at most.
    fn push(&self, paths: Vec<PathBuf>) {
        let mut list = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        for p in paths {
            if list.len() < MAX_FILES && !list.contains(&p) {
                list.push(p);
            }
        }
    }

    /// The waiting files, oldest first; the list is emptied.
    pub(crate) fn take(&self) -> Vec<PathBuf> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
    }
}

/// The `.steno` files named by `items` (command-line arguments, program name left out, or URLs
/// from the OS): an existing regular file whose name ends in `.steno`, given as a path (a relative
/// one is taken from `cwd`) or as a `file://` URL. Everything else is ignored: options (`--toggle`),
/// other files, folders, devices, missing files, and URLs of any other scheme. At most
/// [`MAX_FILES`], without repeats. The files are not read here.
pub(crate) fn steno_paths<'a>(items: impl IntoIterator<Item = &'a str>, cwd: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = vec![];
    for item in items {
        if out.len() >= MAX_FILES {
            break;
        }
        let item = item.trim();
        if item.is_empty() || item.starts_with('-') {
            continue;
        }
        let Some(path) = item_path(item, cwd) else { continue };
        let regular = std::fs::metadata(&path).is_ok_and(|m| m.is_file());
        if steno_core::share::has_extension(&path) && regular && !out.contains(&path) {
            out.push(path);
        }
    }
    out
}

/// The path `item` names: a `file://` URL, or a path (a relative one is taken from `cwd`). `None`
/// for a URL of any other scheme, or a `file://` URL that is not a local path.
fn item_path(item: &str, cwd: &Path) -> Option<PathBuf> {
    match tauri::Url::parse(item) {
        // A Windows path (`C:\Users\…`, as Explorer passes an opened file) parses as a URL whose
        // scheme is the drive letter: no URL scheme has a single letter.
        Ok(url) if url.scheme().len() == 1 => Some(cwd.join(item)),
        Ok(url) if url.scheme() == "file" => url.to_file_path().ok(),
        // Any other scheme (`https:`, `steno:`…): never a file to open.
        Ok(_) => None,
        // Not a URL: a path.
        Err(_) => Some(cwd.join(item)),
    }
}

/// Keeps `paths` for the interface, then shows the main window and tells it they wait. Nothing
/// when there is none.
pub(crate) fn receive(app: &AppHandle, paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    tracing::info!("{} .steno file(s) to open", paths.len());
    if let Some(files) = app.try_state::<OpenedFiles>() {
        files.push(paths);
    }
    crate::tray::show_main(app, None);
    let _ = app.emit_to("main", EVENT, ());
}

/// Arguments of a launch (`std::env::args`, or a second instance's): the `.steno` files they name.
pub(crate) fn from_args(args: &[String], cwd: &Path) -> Vec<PathBuf> {
    steno_paths(args.iter().skip(1).map(String::as_str), cwd)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    /// A folder of its own under the system's temporary folder, removed at the end of the test.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("steno-opened-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            TempDir(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn only_existing_steno_files_are_kept() {
        let dir = TempDir::new();
        let meeting = dir.path().join("2026-11-24-1000-synthetic-review.steno");
        std::fs::write(&meeting, b"PK").unwrap();
        let upper = dir.path().join("Synthetic Review.STENO");
        std::fs::write(&upper, b"PK").unwrap();
        let other = dir.path().join("notes.md");
        std::fs::write(&other, b"# Notes").unwrap();
        let folder = dir.path().join("folder.steno");
        std::fs::create_dir(&folder).unwrap();
        let s = |p: &Path| p.display().to_string();
        let got = from_args(
            &args(&[
                "steno-app",
                "--autostart",
                &s(&meeting),
                &s(&other),
                &s(&folder),
                &s(&dir.path().join("missing.steno")),
                &s(&upper),
                &s(&meeting),
                "",
            ]),
            dir.path(),
        );
        assert_eq!(got, vec![meeting.clone(), upper]);
        // The program name is never a file to open, even when it is one.
        assert!(from_args(&args(&[&s(&meeting)]), dir.path()).is_empty());
        assert!(from_args(&args(&["steno-app", "--toggle"]), dir.path()).is_empty());
        assert!(from_args(&[], dir.path()).is_empty());
    }

    #[test]
    fn a_relative_path_is_taken_from_the_working_directory() {
        let dir = TempDir::new();
        std::fs::write(dir.path().join("synthetic.steno"), b"PK").unwrap();
        assert_eq!(steno_paths(["synthetic.steno"], dir.path()), vec![dir.path().join("synthetic.steno")]);
        let elsewhere = TempDir::new();
        assert!(steno_paths(["synthetic.steno"], elsewhere.path()).is_empty());
    }

    #[test]
    fn only_file_urls_are_followed() {
        let dir = TempDir::new();
        let meeting = dir.path().join("synthetic review.steno");
        std::fs::write(&meeting, b"PK").unwrap();
        let url = tauri::Url::from_file_path(&meeting).unwrap();
        assert!(url.as_str().contains("%20"), "{url}");
        assert_eq!(steno_paths([url.as_str()], dir.path()), vec![meeting.clone()]);
        let path = meeting.display().to_string();
        for other in [
            format!("https://example.test{path}"),
            format!("http://example.test{path}"),
            format!("steno://open{path}"),
            "file://example.test/synthetic.steno".to_string(),
            "javascript:alert(1)//.steno".to_string(),
        ] {
            assert!(steno_paths([other.as_str()], dir.path()).is_empty(), "{other}");
        }
    }

    #[test]
    fn a_windows_path_is_a_path_not_a_url() {
        // Explorer passes `C:\…\meeting.steno` (the NSIS file association's `"%1"`), which
        // `Url::parse` reads as a URL of scheme `c`.
        let cwd = Path::new("synthetic-cwd");
        for item in [
            r"C:\Users\alice\Documents\synthetic review.steno",
            "D:/Meetings/synthetic.steno",
            r"c:\x.STENO",
            // Long and network paths are no URLs either.
            r"\\?\C:\Meetings\synthetic.steno",
            r"\\server\share\synthetic.steno",
        ] {
            assert_eq!(item_path(item, cwd), Some(cwd.join(item)), "{item}");
        }
        assert_eq!(item_path("steno://open/synthetic.steno", cwd), None);
        assert_eq!(item_path("https://example.test/synthetic.steno", cwd), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_device_or_a_link_to_one_is_not_a_file() {
        let dir = TempDir::new();
        let link = dir.path().join("endless.steno");
        std::os::unix::fs::symlink("/dev/zero", &link).unwrap();
        assert!(steno_paths([link.to_str().unwrap()], dir.path()).is_empty());
        // A link to a real `.steno` file is followed.
        let target = dir.path().join("target.steno");
        std::fs::write(&target, b"PK").unwrap();
        let alias = dir.path().join("alias.steno");
        std::os::unix::fs::symlink(&target, &alias).unwrap();
        assert_eq!(steno_paths([alias.to_str().unwrap()], dir.path()), vec![alias]);
    }

    #[test]
    fn at_most_a_few_files_wait_without_repeats() {
        let dir = TempDir::new();
        let paths: Vec<PathBuf> = (0..MAX_FILES + 4)
            .map(|i| {
                let p = dir.path().join(format!("synthetic-{i}.steno"));
                std::fs::write(&p, b"PK").unwrap();
                p
            })
            .collect();
        let names: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
        assert_eq!(steno_paths(names.iter().map(String::as_str), dir.path()).len(), MAX_FILES);

        let files = OpenedFiles::default();
        files.push(vec![paths[0].clone(), paths[1].clone()]);
        files.push(vec![paths[1].clone(), paths[2].clone()]);
        assert_eq!(files.take(), paths[..3].to_vec());
        assert!(files.take().is_empty(), "taken once");
        files.push(paths.clone());
        assert_eq!(files.take().len(), MAX_FILES);
    }
}
