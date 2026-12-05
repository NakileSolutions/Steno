//! Guard for `capabilities/*.json`: the Tauri permissions each WebView holds (#416).
//!
//! A capability is the reviewable statement of what a window's web page may ask the Tauri
//! runtime for, on top of Sténo's own commands. It must describe what the interface really
//! does, no more: no `core:default` (it brings `emit` / `emit_to`, with which one window could
//! send another `steno://navigate` or a fake `steno://live`), no window control the page never
//! uses (showing, focusing and un-minimising the main window is done in Rust, `open_main`).
//!
//! What the interface uses, through `@tauri-apps/api` (`app/ui/src/lib/api.ts`, `main.ts`)
//! and the scripts Tauri injects itself:
//! - every window: `listen` / `unlisten` (`onEvent`); `core:webview:allow-internal-toggle-devtools`
//!   is the devtools shortcut Tauri adds to debug builds only;
//! - `main`: dragging and double-click zoom on the `data-tauri-drag-region` title bar, text
//!   zoom (`zoomHotkeysEnabled` in `tauri.conf.json`: Tauri's injected script calls
//!   `set_webview_zoom` on ⌘+ / ⌘- / ⌘0), and links opened in the browser (`openExternal`,
//!   `<a target="_blank">`);
//! - `tray`: hides itself (`openMain`, `hideCurrent`, Escape);
//! - `island`: nothing more (the core hides it when the main window comes forward).
//!
//! To grant a window a new permission: add it to its `capabilities/<window>.json` AND to
//! `expected()` below, in the same pull request, and say in the PR which interface call needs it.
//! Prefer one `allow-…` permission over a `…:default` set, and never give a window
//! `core:event:allow-emit` or `allow-emit-to`: events go from the core to the windows only.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Value, json};

/// Per capability file: the windows it applies to and its exact permission list.
fn expected() -> BTreeMap<&'static str, (Value, Value)> {
    BTreeMap::from([
        (
            "default.json",
            (
                json!(["main"]),
                json!([
                    "core:event:allow-listen",
                    "core:event:allow-unlisten",
                    "core:window:allow-start-dragging",
                    "core:window:allow-internal-toggle-maximize",
                    "core:webview:allow-set-webview-zoom",
                    "core:webview:allow-internal-toggle-devtools",
                    { "identifier": "opener:allow-open-url", "allow": [{ "url": "https://*" }, { "url": "http://*" }] }
                ]),
            ),
        ),
        (
            "tray.json",
            (
                json!(["tray"]),
                json!([
                    "core:event:allow-listen",
                    "core:event:allow-unlisten",
                    "core:window:allow-hide",
                    "core:webview:allow-internal-toggle-devtools"
                ]),
            ),
        ),
        (
            "island.json",
            (
                json!(["island"]),
                json!(["core:event:allow-listen", "core:event:allow-unlisten", "core:webview:allow-internal-toggle-devtools"]),
            ),
        ),
    ])
}

/// Fields a capability file may have. `remote`, `webviews`, `platforms`, `local`… would change
/// who gets the permissions: add them here only after review.
const ALLOWED_FIELDS: &[&str] = &["$schema", "identifier", "description", "windows", "permissions"];

fn capability_files() -> BTreeMap<String, Value> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("capabilities");
    let mut files = BTreeMap::new();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let text = std::fs::read_to_string(&path).unwrap();
        let value: Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
        files.insert(name, value);
    }
    files
}

#[test]
fn capabilities_grant_exactly_the_allowlist() {
    let files = capability_files();
    let expected = expected();
    assert_eq!(
        files.keys().map(String::as_str).collect::<Vec<_>>(),
        expected.keys().copied().collect::<Vec<_>>(),
        "capability files changed: update expected() in window_capabilities.rs"
    );
    for (name, (windows, permissions)) in &expected {
        let file = &files[*name];
        for field in file.as_object().unwrap().keys() {
            assert!(ALLOWED_FIELDS.contains(&field.as_str()), "{name}: unexpected field `{field}`");
        }
        assert_eq!(&file["windows"], windows, "{name}: windows");
        assert_eq!(&file["permissions"], permissions, "{name}: permissions differ from expected() (see the module doc)");
    }
}

/// Said separately so that a failure names the rule, not only a list difference.
#[test]
fn no_window_may_emit_events_or_take_a_default_set() {
    for (name, file) in capability_files() {
        for permission in file["permissions"].as_array().unwrap() {
            let id = permission.as_str().or_else(|| permission["identifier"].as_str()).unwrap();
            assert!(!id.starts_with("core:event:allow-emit"), "{name}: `{id}` lets this window send events to the others");
            assert!(!id.ends_with(":default"), "{name}: `{id}` grants a whole default set; list the permissions used instead");
        }
    }
}
