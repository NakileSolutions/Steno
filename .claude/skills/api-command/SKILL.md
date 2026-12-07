---
name: api-command
description: Add, rename or change a Sténo API command (UI ↔ core) while keeping the contract, the HTTP dispatcher, the Tauri app, the TypeScript client and the fake backend in sync. Use whenever a screen needs new data or a new action from the core.
---

# API command

Every command is exposed twice with the same list: by the Tauri app (`invoke`) and by
`steno serve` (HTTP, used by the e2e tests). Three tests check they match:
`api::tests::contract_table_lists_exactly_the_commands` (the §5 table lists exactly `COMMANDS`),
`api::tests::toutes_les_commandes_du_contrat_sont_connues` (the dispatcher knows each one), both in
steno-core, and `tests::commandes_tauri_conformes_au_contrat` (Tauri app).
On the interface side, `core-contract.test.ts` (Vitest) checks that `api.ts` and `mock.ts` have the
same commands, and that `types.ts` fits the samples of `fixtures/api/samples.json`, kept up to date
by `crates/steno-core/tests/api_samples.rs`. Every type exported by `types.ts` and every event of
`EventMap` needs a sample there (returned type, argument or event payload), built from the Rust type
the core or the app serializes: no `json!` payload on either side.

Reference example to follow: `start_meeting` (`grep -rn start_meeting crates app docs`).

## Steps

1. **Contract** — `docs/contracts.md` §5, "Commands" table: one row
   `| \`my_command\` | arguments | return type |`. New type → §5 "Types (TypeScript)".
   New event → §5 "Events".
2. **Core** — the logic in `crates/steno-core/src/` (an `async` method on `Core`). An argument
   that brings data from outside (a file, a long text, a link) is checked with the helpers of
   `crates/steno-core/src/inbound/`, and its contract goes in `docs/contracts.md` §9 (Inputs).
3. **Dispatcher** — `crates/steno-core/src/api.rs`: add the name to `COMMANDS` and an arm in
   `dispatch` (**camelCase** argument names, as Tauri sends them: `a.opt("meetingId")`; `a.opt(…)`
   for optional ones). If the command has side
   effects or required arguments, add it to the test's exclusion list.
4. **Tauri** — the domain's file in `app/src-tauri/src/commands/`: a
   `#[tauri::command] pub(crate) async fn` with the same name and arguments (`snake_case` Rust
   parameters: Tauri maps `meeting_id` to the `meetingId` key); register it in
   `generate_handler![…]` in `app/src-tauri/src/lib.rs`. Never a synchronous command that blocks the main thread:
   a command that calls the core is `async fn` or `#[tauri::command(async)]` (blocking work in
   `spawn_blocking`); `core_commands_run_off_the_main_thread` in `lib.rs` lists the few exceptions.
   A new command is for the main window only: the menu bar panel and the island are refused
   every command not listed for them in `app/src-tauri/src/window_commands.rs`. If their page
   calls it, add it to `TRAY` or `ISLAND` there and say why in the PR (`window-commands.test.ts`
   fails until the list matches what the page calls). A command that changes data also starts
   with `main_window_only(&window)?;`.
5. **Client** — `app/ui/src/lib/api.ts`: a typed method calling `call('my_command', {…})`
   (**camelCase** keys, e.g. `{ meetingId }`: a `snake_case` key is silently ignored by Tauri, and
   the e2e tests only catch it if `api.rs` reads the same name); types in `app/ui/src/lib/types.ts`.
6. **Fake backend** — `app/ui/src/lib/mock.ts`: a plausible handler (made-up data), otherwise
   the mock UI and the `maquette` Playwright tests break.
7. **Strings** — core error messages via `tr(fr, en)`; UI strings via `t('…')` plus the
   English translation in `app/ui/src/lib/i18n/en/`.
8. **Tests** — a Rust test for the behavior; if a screen uses it, a Vitest or Playwright test.
   Then `cargo test --workspace` and `cd app/ui && npm run check && npm run test:unit`.

Renaming or removing a command: the same six files, plus a global search
(`grep -rn old_command crates app docs`).
