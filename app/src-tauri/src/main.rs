// Pas de console sous Windows en version finale.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![forbid(unsafe_code)]

use std::ffi::OsString;

fn main() {
    // L'exécutable sert aussi de crochet « avant outil » pour les agents (politique lecture seule).
    let args: Vec<OsString> = std::env::args_os().collect();
    if is_version_request(&args) {
        println!("steno-app {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if args.get(1).map(|a| a == "policy-hook").unwrap_or(false) {
        let policy = args.get(2).map(std::path::PathBuf::from).unwrap_or_default();
        std::process::exit(steno_core::policy::hook_entry(&policy));
    }
    steno_app_lib::run();
}

/// `steno-app --version` (or `-V`) prints the version and exits before any window, tray or
/// webview starts, so it needs no display. The process still loads every shared library the
/// app links: the package smoke tests run it to catch a library the package does not pull in.
fn is_version_request(args: &[OsString]) -> bool {
    args.get(1).is_some_and(|a| a == "--version" || a == "-V")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    #[test]
    fn version_flag_is_recognised_as_the_first_argument() {
        assert!(is_version_request(&args(&["steno-app", "--version"])));
        assert!(is_version_request(&args(&["steno-app", "-V"])));
    }

    #[test]
    fn other_arguments_start_the_app() {
        assert!(!is_version_request(&args(&["steno-app"])));
        assert!(!is_version_request(&args(&["steno-app", "--toggle"])));
        assert!(!is_version_request(&args(&["steno-app", "policy-hook", "--version"])));
        assert!(!is_version_request(&args(&["steno-app", "/home/alice/notes.md", "--version"])));
    }
}
