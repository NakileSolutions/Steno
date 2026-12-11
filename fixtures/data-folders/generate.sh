#!/usr/bin/env bash
# Writes the data folder of a released version: builds that version's `steno` CLI from its tag
# and plays the same made-up scenario with it, then keeps what it wrote under
# `fixtures/data-folders/<tag>/`:
#
#   - `steno.db`: the sample daily (`steno simulate`, fake agent: transcript, report, decisions,
#     actions), one action marked done, a note, a named speaker, a second meeting marked
#     confidential, a project holding the daily (from v0.6.0), team settings changed from their
#     defaults (`team-settings.toml`);
#   - `daily.steno`: the daily exported as a `.steno` file with its transcript (from v0.9.0).
#
#   fixtures/data-folders/generate.sh v0.12.0 [v0.13.0 …]
#
# Run it for each release (RELEASING.md), from a clone that has the tag, on macOS or Linux, with
# `sqlite3`, `curl` and `python3`. A folder is written once and never regenerated: it stands for
# what users of that version have on disk. `crates/steno-cli/tests/data_folders.rs` opens every
# folder here with the current core.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
[ $# -gt 0 ] || { echo "usage: $0 <tag>…" >&2; exit 2; }
for tool in sqlite3 curl python3 cargo; do
  command -v "$tool" >/dev/null || { echo "$tool is needed" >&2; exit 1; }
done

work=$(mktemp -d "${TMPDIR:-/tmp}/steno-data-folders.XXXXXX")
# Builds of successive tags share their dependencies.
target="${CARGO_TARGET_DIR:-$work/target}"
server=""
cleanup() {
  [ -n "$server" ] && kill "$server" 2>/dev/null || true
  for wt in "$work"/src-*; do
    [ -d "$wt" ] && git -C "$root" worktree remove --force "$wt" >/dev/null 2>&1 || true
  done
  rm -rf "$work"
}
trap cleanup EXIT

token="data-folders-0123456789abcdef0123456789"

for tag in "$@"; do
  dest="$here/$tag"
  if [ -e "$dest" ]; then
    echo "$dest exists: a released version's folder is never regenerated" >&2
    exit 1
  fi
  git -C "$root" rev-parse -q --verify "refs/tags/${tag}^{commit}" >/dev/null \
    || { echo "no tag ${tag} in this clone (git fetch --tags)" >&2; exit 1; }

  src="$work/src-$tag"
  git -C "$root" worktree add --quiet --detach "$src" "refs/tags/${tag}"
  echo "building steno ${tag}…" >&2
  (cd "$src" && CARGO_TARGET_DIR="$target" cargo build --quiet -p steno-cli)

  home="$work/home-$tag"
  mkdir -p "$home"
  db="$home/steno.db"
  # The version's own fake agents, a PATH without any real agent CLI, French.
  run() {
    env -i HOME="$home" PATH="$src/fixtures/fake-bin:/usr/bin:/bin" STENO_HOME="$home" \
      STENO_SERVE_TOKEN="$token" LANGUAGE=fr LANG=C.UTF-8 RUST_LOG=warn "$target/debug/steno" "$@"
  }
  sql() { sqlite3 "$db" "$1"; }
  has_table() { [ "$(sql "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = '$1'")" = 1 ]; }

  run simulate "$src/fixtures/daily-45min.jsonl" --timeout 600 >/dev/null
  run simulate "$here/confidential-meeting.jsonl" --timeout 600 >/dev/null
  run settings import "$here/team-settings.toml" >/dev/null
  daily=$(sql "SELECT id FROM meetings WHERE title = 'Daily ORION'")
  other=$(sql "SELECT id FROM meetings WHERE title = 'Point budget Brindille'")
  [ -n "$daily" ] && [ -n "$other" ] || { echo "${tag}: the meetings were not recorded" >&2; exit 1; }

  # What the app does through its API, on the version's own HTTP server.
  port=$((20000 + RANDOM % 20000))
  run serve --port "$port" >"$work/serve-$tag.log" 2>&1 &
  server=$!
  api() {
    curl -sS --fail-with-body -H "x-steno-token: $token" -H 'content-type: application/json' \
      -d "$2" "http://127.0.0.1:$port/api/invoke/$1"
  }
  for _ in $(seq 100); do api list_meetings '{}' >/dev/null 2>&1 && break; sleep 0.2; done
  api set_confidential "{\"id\":\"$other\",\"on\":true}" >/dev/null
  action=$(sql "SELECT min(id) FROM actions WHERE meeting_id = '$daily'")
  api set_action_status "{\"id\":$action,\"status\":\"done\"}" >/dev/null
  api add_note "{\"meetingId\":\"$daily\",\"text\":\"Relancer Paul sur la reprise des données.\"}" >/dev/null
  api rename_speaker "{\"meetingId\":\"$daily\",\"label\":\"Eux\",\"displayName\":\"Marie\"}" >/dev/null
  if has_table projects; then
    project=$(api create_project '{"name":"Brindille"}' | python3 -c 'import json, sys; print(json.load(sys.stdin)["id"])')
    api set_meeting_project "{\"meetingId\":\"$daily\",\"projectId\":$project}" >/dev/null
  fi
  kill "$server"
  wait "$server" 2>/dev/null || true
  server=""

  mkdir -p "$dest"
  if run export --help | grep -q -- '--transcript'; then
    run export "$daily" --format steno --transcript --out "$work/export-$tag" >/dev/null
    mv "$work/export-$tag/$daily.steno" "$dest/daily.steno"
  fi
  # One file, without the write-ahead log, its free pages dropped.
  sqlite3 "$db" "VACUUM INTO '$dest/steno.db'"
  echo "$dest: schema $(sqlite3 "$dest/steno.db" 'PRAGMA user_version')" >&2
done
