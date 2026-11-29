// Pas de console sous Windows en version finale.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // L'exécutable sert aussi de crochet « avant outil » pour les agents (politique lecture seule).
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    if args.get(1).map(|a| a == "policy-hook").unwrap_or(false) {
        let policy = args.get(2).map(std::path::PathBuf::from).unwrap_or_default();
        std::process::exit(steno_core::policy::hook_entry(&policy));
    }
    // Before any thread starts: `run` completes PATH by writing the process environment.
    steno_app_lib::run()
}
