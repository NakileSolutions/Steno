//! Which window may call which of Sténo's own commands (#410): one table, checked once for every
//! call before the command runs.
//!
//! The main window may call every command of `generate_handler!`. The other windows may only call
//! the commands listed for them below: a command that is not listed is refused, so a new command
//! is reserved to the main window until it is added here on purpose. Their web pages render
//! request text and answers; this keeps what a script injected there could reach to what the page
//! needs.
//!
//! `main_window_only` in the commands stays as a second line of defence, and so do the finer
//! rules inside a listed command (`ask` only on the live meeting, `get_transcript` without the
//! private sentences).
//!
//! To let the panel or the island call a command: add it to its list, in the same pull request
//! as the interface code that calls it, and say in the PR why that window needs it. The test
//! `window-commands.test.ts` (Vitest) checks each list against the commands the window's page can
//! call; the tests below check that each listed command exists and is not reserved to the main
//! window.

use tauri::ipc::Invoke;

/// Menu bar panel (`#/tray`, `Tray.svelte`): listening, the live meeting, its requests and the
/// project picker. `agent_capabilities`, `get_permissions`, `get_settings`, `live_state` and
/// `log_ui_error` come from the code every window shares (`live.svelte.ts`, `prefs.svelte.ts`,
/// `capabilities.svelte.ts`, `main.ts`).
pub(crate) const TRAY: &[&str] = &[
    "agent_capabilities",
    "ask",
    "get_permissions",
    "get_settings",
    "list_projects",
    "live_state",
    "log_ui_error",
    "open_main",
    "pause_meeting",
    "recent_requests",
    "resume_meeting",
    "set_live_confidential",
    "set_mic_muted",
    "start_meeting",
    "stop_meeting",
    "suggest_project",
];

/// Island at the top centre of the screen while listening (`#/island`, `Island.svelte`, macOS):
/// the live state and public transcript, Stop, a question about the live meeting, a note or a
/// marked moment for the live meeting (#944), and opening the live transcript in the main window.
pub(crate) const ISLAND: &[&str] = &[
    "add_note",
    "agent_capabilities",
    "ask",
    "get_permissions",
    "get_settings",
    "get_transcript",
    "live_state",
    "log_ui_error",
    "mark_moment",
    "open_main",
    "stop_meeting",
];

/// Whether the window labelled `window` may call `command`. Unknown windows may call nothing.
pub(crate) fn allowed(window: &str, command: &str) -> bool {
    match window {
        "main" => true,
        "tray" => TRAY.contains(&command),
        "island" => ISLAND.contains(&command),
        _ => false,
    }
}

/// Wraps `handler` (the `generate_handler!` dispatcher): the calls the table allows run, the
/// others are refused without running the command.
pub(crate) fn guarded<R: tauri::Runtime>(
    handler: impl Fn(Invoke<R>) -> bool + Send + Sync + 'static,
) -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    move |invoke| {
        let window = invoke.message.webview_ref().label().to_owned();
        if allowed(&window, invoke.message.command()) {
            return handler(invoke);
        }
        tracing::warn!(window, command = invoke.message.command(), "command refused: not allowed for this window");
        invoke.resolver.reject(crate::commands::reserved_to_main_window());
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The commands of `generate_handler!` in `lib.rs`.
    fn registered() -> Vec<&'static str> {
        let src = include_str!("lib.rs");
        let start = src.find("generate_handler![").unwrap();
        let end = start + src[start..].find(']').unwrap();
        src[start..end].split("commands::").skip(1).map(|s| s.trim().trim_end_matches(',').trim()).collect()
    }

    /// Commands whose body starts by refusing every window but the main one.
    fn reserved_to_main() -> Vec<String> {
        let sources = [
            include_str!("commands/live.rs"),
            include_str!("commands/meetings.rs"),
            include_str!("commands/projects.rs"),
            include_str!("commands/settings.rs"),
            include_str!("commands/system.rs"),
        ];
        let mut out = Vec::new();
        for src in sources {
            for item in src.split("#[tauri::command").skip(1) {
                let fn_at = item.find("fn ").unwrap();
                let name = item[fn_at + 3..].split(['(', '<']).next().unwrap().trim();
                let body = &item[fn_at + item[fn_at..].find('{').unwrap() + 1..];
                if body.trim_start().starts_with("main_window_only(&window)?;") {
                    out.push(name.to_owned());
                }
            }
        }
        out
    }

    #[test]
    fn listed_commands_exist_and_are_listed_once() {
        let registered = registered();
        for (window, list) in [("tray", TRAY), ("island", ISLAND)] {
            let mut sorted = list.to_vec();
            sorted.sort_unstable();
            sorted.dedup();
            assert_eq!(sorted, list, "{window}: keep the list sorted, without duplicates");
            for command in list {
                assert!(registered.contains(command), "{window}: `{command}` is not a command of generate_handler!");
            }
        }
    }

    #[test]
    fn listed_commands_are_not_reserved_to_the_main_window() {
        let reserved = reserved_to_main();
        assert!(reserved.len() > 50, "the scan of commands/*.rs found too few reserved commands: {}", reserved.len());
        for (window, list) in [("tray", TRAY), ("island", ISLAND)] {
            for command in list {
                assert!(!reserved.iter().any(|r| r == command), "{window}: `{command}` starts with main_window_only");
            }
        }
    }

    #[test]
    fn the_main_window_calls_everything_the_others_only_their_list() {
        for command in registered() {
            assert!(allowed("main", command));
            assert_eq!(allowed("tray", command), TRAY.contains(&command), "{command}");
            assert_eq!(allowed("island", command), ISLAND.contains(&command), "{command}");
            assert!(!allowed("onboarding", command), "an unknown window may call nothing");
        }
        // Read before running anything: administration, agent CLIs, network, other meetings.
        for command in ["doctor", "detect_agents", "list_models", "check_update", "export_meeting", "list_repos", "get_meeting"] {
            assert!(!allowed("tray", command), "{command}");
            assert!(!allowed("island", command), "{command}");
        }
    }
}
