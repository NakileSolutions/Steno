//! The microphone permission read from the registry (`privacy.rs` decides), and the settings
//! page `request_permission` opens.

use steno_protocol::PermissionValue;
use windows_registry::{CURRENT_USER, Key, LOCAL_MACHINE};

use crate::privacy::{CONSENT_KEY, DESKTOP_APPS_SUBKEY, MICROPHONE_SETTINGS};

fn value(root: &Key, path: &str) -> Option<String> {
    root.open(path).ok()?.get_string("Value").ok()
}

/// `granted`, `denied` or `unknown` from the three privacy switches.
pub(crate) fn microphone() -> PermissionValue {
    crate::privacy::microphone(
        value(LOCAL_MACHINE, CONSENT_KEY).as_deref(),
        value(CURRENT_USER, CONSENT_KEY).as_deref(),
        value(CURRENT_USER, &format!(r"{CONSENT_KEY}\{DESKTOP_APPS_SUBKEY}")).as_deref(),
    )
}

/// Opens Settings › Privacy & security › Microphone, through Explorer (the `ms-settings:`
/// protocol handler), on a thread of its own: Explorer hands the page over and exits.
pub(crate) fn open_microphone_settings() {
    let explorer =
        std::env::var_os("SystemRoot").map_or_else(|| "explorer.exe".into(), |root| std::path::PathBuf::from(root).join("explorer.exe"));
    std::thread::spawn(move || match std::process::Command::new(explorer).arg(MICROPHONE_SETTINGS).status() {
        // Explorer's exit code says nothing about the page: it is 1 even when the page opens.
        Ok(_) => steno_audio_common::log::info("microphone privacy settings opened"),
        Err(e) => steno_audio_common::log::warn(&format!("cannot open the microphone privacy settings: {e}")),
    });
}
