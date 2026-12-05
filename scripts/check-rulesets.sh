#!/bin/sh
# Compares the rulesets GitHub enforces on the repository with the committed ones
# (.github/rulesets/*.json, the source of truth): prints each difference and exits 1 when there
# is any. Read-only: it never changes a ruleset. Needs jq and gh, signed in with read access to
# the repository's rulesets.
#
#   scripts/check-rulesets.sh                  # NakileSolutions/Steno
#   scripts/check-rulesets.sh owner/repo
#
# To apply a committed file (maintainer, after review):
#   gh api -X PUT repos/<owner/repo>/rulesets/<id> --input .github/rulesets/<file>.json
set -eu

REPO=${1:-NakileSolutions/Steno}
DIR="$(cd "$(dirname "$0")/.." && pwd)/.github/rulesets"

command -v jq >/dev/null || { echo "jq is missing." >&2; exit 2; }
command -v gh >/dev/null || { echo "gh (GitHub CLI) is missing." >&2; exit 2; }

# What a ruleset enforces, without what GitHub adds (id, dates, links): rules sorted by type,
# keys sorted.
NORMALIZE='{name, target, enforcement, conditions, bypass_actors, rules: (.rules | sort_by(.type))}'

TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT

gh api "repos/$REPO/rulesets" --jq '.[] | "\(.id)\t\(.name)"' > "$TMP/live"
status=0

for f in "$DIR"/*.json; do
  file=$(basename "$f")
  name=$(jq -r .name "$f")
  id=$(awk -F '\t' -v n="$name" '$2 == n {print $1}' "$TMP/live")
  if [ -z "$id" ]; then
    echo "$file: no live ruleset named \"$name\""
    status=1
    continue
  fi
  jq -S "$NORMALIZE" "$f" > "$TMP/committed.json"
  gh api "repos/$REPO/rulesets/$id" | jq -S "$NORMALIZE" > "$TMP/live.json"
  if diff -u -L "committed $file" -L "live ruleset $id" "$TMP/committed.json" "$TMP/live.json"; then
    echo "$file: same as live ruleset $id"
  else
    status=1
  fi
done

# A live ruleset that no file describes.
while IFS="$(printf '\t')" read -r id name; do
  if ! jq -e --arg n "$name" '.name == $n' "$DIR"/*.json | grep -q true; then
    echo "live ruleset $id (\"$name\"): no file in .github/rulesets"
    status=1
  fi
done < "$TMP/live"

exit "$status"
