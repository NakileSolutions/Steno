#!/bin/sh
# Installs a prebuilt Sténo release, after checking that it is the published package: its
# SHA-256 is listed in the release's SHA256SUMS, signed with the release key (ssh-keygen). The
# maintainer signs on their own computer (scripts/sign-release.sh), after checking that each
# package was built by this repository's Release workflow from the matching tag.
#
#   sh install.sh            # latest release
#   sh install.sh 0.4.1      # a given version
#
# macOS (Apple Silicon): Steno.app goes to /Applications (APP_DIR), and is signed on this Mac
# with the local "Steno Local Signing 2" identity, so macOS keeps its permissions across
# versions. The `steno` CLI goes to ~/.local/bin (BIN_DIR).
# Debian / Ubuntu (amd64): installs the .deb with apt (asks for sudo).
#
# Needs curl and ssh-keygen (OpenSSH, present on macOS, Debian and Ubuntu); no account. Nothing
# is installed if the verification fails. Versions released before signed checksums
# (< FIRST_SIGNED) are checked with their GitHub attestation instead, which needs the GitHub CLI.
set -eu

REPO=GetSteno/Steno
# Where Sténo was published up to 1.0.1 (docs/decisions.md, D-010): looked up when REPO does not
# have the release (before the move), and where the versions released before signed checksums
# (< FIRST_SIGNED) were built and attested.
LEGACY_REPO=NakileSolutions/Steno
APP_DIR=${APP_DIR:-/Applications}
BIN_DIR=${BIN_DIR:-$HOME/.local/bin}

# Release keys: the key lines of crates/steno-core/release-signers (a test keeps them identical).
RELEASE_SIGNERS='contact@getsteno.app namespaces="git,steno-release" ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMAIevH2R7H67cal0qhf8Mq2mCukK9br0G6TkfNgHbws'
# First version whose release carries SHA256SUMS.sig.
FIRST_SIGNED=0.7.1
# Oldest glibc the prebuilt .deb runs on: the libc6 dependency in app/src-tauri/tauri.conf.json
# (a test keeps them identical), set by the system the Release workflow builds it on.
MIN_GLIBC=2.35
# Oldest macOS the app runs on (system audio capture): minimumSystemVersion in
# app/src-tauri/tauri.conf.json (a test keeps them identical).
MIN_MACOS=14.2
# Linux: how to get root for apt (the app passes `pkexec`, which asks graphically).
SUDO=${STENO_SUDO:-sudo}

say() { printf '%s\n' "$*"; }
fail() { printf 'Error: %s\n' "$*" >&2; exit 1; }

command -v curl >/dev/null || fail "curl is missing."
command -v ssh-keygen >/dev/null || fail "ssh-keygen is needed to verify the download.
  Debian / Ubuntu: sudo apt install openssh-client"

# sha256 FILE: the file's SHA-256 in hexadecimal.
if command -v sha256sum >/dev/null; then
  sha256() { sha256sum "$1" | awk '{print $1}'; }
else
  sha256() { shasum -a 256 "$1" | awk '{print $1}'; }
fi

# older A B: version A (X.Y.Z) is older than B.
older() {
  a1=${1%%.*}; a=${1#*.}; a2=${a%%.*}; a3=${a#*.}
  b1=${2%%.*}; b=${2#*.}; b2=${b%%.*}; b3=${b#*.}
  [ "$a1" -lt "$b1" ] && return 0; [ "$a1" -gt "$b1" ] && return 1
  [ "$a2" -lt "$b2" ] && return 0; [ "$a2" -gt "$b2" ] && return 1
  [ "$a3" -lt "$b3" ]
}

# glibc_version: the system's glibc version (X.Y), empty when unknown (not a glibc system).
glibc_version() {
  v=$(getconf GNU_LIBC_VERSION 2>/dev/null | awk '{print $2}') || v=
  [ -n "$v" ] || v=$(ldd --version 2>/dev/null | awk 'NR == 1 {print $NF}') || v=
  printf '%s\n' "$v" | grep -Eo '^[0-9]+\.[0-9]+' || true
}

# macos_version: this Mac's macOS version (X.Y), empty when unknown.
macos_version() {
  sw_vers -productVersion 2>/dev/null | grep -Eo '^[0-9]+(\.[0-9]+)?' | awk -F. '{print $1 "." ($2 + 0)}' || true
}

# Version: argument, otherwise the latest published release.
VERSION=${1:-}
if [ -z "$VERSION" ]; then
  for R in "$REPO" "$LEGACY_REPO"; do
    VERSION=$(curl -fsSL -H "Accept: application/vnd.github+json" "https://api.github.com/repos/$R/releases/latest" 2>/dev/null \
      | sed -n 's/.*"tag_name": *"v\([^"]*\)".*/\1/p' | head -1)
    [ -z "$VERSION" ] || break
  done
  [ -n "$VERSION" ] || fail "could not find the latest release of $REPO."
fi
VERSION=${VERSION#v}
echo "$VERSION" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$' || fail "invalid version: $VERSION (expected X.Y.Z)"

OS=$(uname -s)
ARCH=$(uname -m)
case "$OS" in
  Darwin)
    [ "$ARCH" = arm64 ] || fail "prebuilt packages are for Apple Silicon Macs only; on this Mac, build from source (README)."
    # Checked before downloading: the app and its audio sidecar do not start on an older macOS.
    MACOS=$(macos_version)
    if [ -n "$MACOS" ] && older "$MACOS.0" "$MIN_MACOS.0"; then
      fail "macOS $MIN_MACOS or later is required (system audio capture), this Mac has macOS $MACOS.
  Update macOS first (System Settings, General, Software Update)."
    fi
    FILE="Steno-$VERSION-macos-arm64.tar.gz" ;;
  Linux)
    [ "$ARCH" = x86_64 ] || fail "prebuilt packages are for amd64 only; on this machine, build from source (README)."
    command -v apt-get >/dev/null || fail "the prebuilt package is a .deb (Debian / Ubuntu); on this system, build from source (README)."
    # Checked before downloading; apt would refuse the package anyway (libc6 dependency).
    GLIBC=$(glibc_version)
    if [ -n "$GLIBC" ] && older "$GLIBC.0" "$MIN_GLIBC.0"; then
      fail "the prebuilt package needs a newer system: glibc $MIN_GLIBC or later, this one has glibc $GLIBC.
  Update the system, or build from source (README)."
    fi
    FILE="steno_${VERSION}_amd64.deb" ;;
  *) fail "unsupported system: $OS" ;;
esac

TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
say "Downloading Sténo ${VERSION}…"
URL=
for R in "$REPO" "$LEGACY_REPO"; do
  if curl -fL --retry 3 --progress-bar -o "$TMP/$FILE" "https://github.com/$R/releases/download/v$VERSION/$FILE"; then
    URL="https://github.com/$R/releases/download/v$VERSION"
    break
  fi
  [ "$R" = "$LEGACY_REPO" ] || say "Not found in $R, trying ${LEGACY_REPO}…"
done
[ -n "$URL" ] || fail "download failed: $FILE of v$VERSION (https://github.com/$REPO/releases)"
if older "$VERSION" "$FIRST_SIGNED"; then
  # Released before signed checksums: GitHub attestation, checked with the GitHub CLI.
  command -v gh >/dev/null || fail "Sténo $VERSION predates signed releases: the GitHub CLI (gh) is needed to verify it.
  macOS: brew install gh    Debian / Ubuntu: sudo apt install gh    Or install a recent version."
  curl -fsSL --retry 3 -o "$TMP/$FILE.sigstore.json" "$URL/$FILE.sigstore.json" \
    || fail "the attestation of $FILE is missing from the release: not installing."
  say "Verifying that it was built by $LEGACY_REPO's Release workflow from tag v${VERSION}…"
  gh attestation verify "$TMP/$FILE" --bundle "$TMP/$FILE.sigstore.json" --repo "$LEGACY_REPO" \
    --signer-workflow "$LEGACY_REPO/.github/workflows/release.yml" --source-ref "refs/tags/v$VERSION" >/dev/null \
    || fail "verification failed: this file does not come from the expected release. Nothing was installed."
else
  curl -fsSL --retry 3 -o "$TMP/SHA256SUMS" "$URL/SHA256SUMS" \
    && curl -fsSL --retry 3 -o "$TMP/SHA256SUMS.sig" "$URL/SHA256SUMS.sig" \
    || fail "the signature of v$VERSION is missing from the release: not installing."
  say "Verifying the release signature…"
  printf '%s\n' "$RELEASE_SIGNERS" > "$TMP/release-signers"
  SIGNED=0
  for P in $(printf '%s\n' "$RELEASE_SIGNERS" | awk 'NF {print $1}' | sort -u); do
    if ssh-keygen -Y verify -f "$TMP/release-signers" -I "$P" -n steno-release \
        -s "$TMP/SHA256SUMS.sig" < "$TMP/SHA256SUMS" >/dev/null 2>&1; then
      SIGNED=1
      break
    fi
  done
  [ "$SIGNED" = 1 ] || fail "verification failed: SHA256SUMS is not signed by the release key. Nothing was installed."
  # Exactly one line for this file name (it carries the version), and the same hash.
  EXPECTED=$(awk -v f="$FILE" '$2 == f {print $1}' "$TMP/SHA256SUMS")
  [ -n "$EXPECTED" ] && [ "$(printf '%s\n' "$EXPECTED" | wc -l | tr -d ' ')" = 1 ] \
    || fail "verification failed: $FILE is not listed in the signed SHA256SUMS. Nothing was installed."
  [ "$(sha256 "$TMP/$FILE")" = "$EXPECTED" ] \
    || fail "verification failed: $FILE does not match the signed SHA256SUMS. Nothing was installed."
fi
say "Verified."

if [ "$OS" = Linux ]; then
  say "Installing the package ($SUDO)…"
  $SUDO apt-get install -y "$TMP/$FILE"
  # A previous build from source (`make install`) lives in ~/.local: remove it, otherwise the
  # menu shows two Sténo and ~/.local/bin/steno shadows the packaged CLI. Your data
  # (~/.local/share/Steno: meetings, settings, models) is kept.
  if [ -e "$HOME/.local/lib/steno/steno-app" ]; then
    say "Removing the previous build from source in ~/.local (your data is kept)…"
    rm -rf "$HOME/.local/lib/steno"
    rm -f "$HOME/.local/bin/steno" "$HOME/.local/bin/steno-app" "$HOME/.local/share/applications/steno.desktop"
    for s in 32x32 128x128 256x256; do rm -f "$HOME/.local/share/icons/hicolor/$s/apps/steno.png"; done
    # Its `.steno` MIME type: the package installs its own in /usr/share/mime.
    if [ -e "$HOME/.local/share/mime/packages/steno.xml" ]; then
      rm -f "$HOME/.local/share/mime/packages/steno.xml"
      command -v update-mime-database >/dev/null && update-mime-database "$HOME/.local/share/mime" || true
    fi
    command -v update-desktop-database >/dev/null && update-desktop-database -q "$HOME/.local/share/applications" || true
  fi
  # As on macOS: the speech models now (as this user, into ~/.local/share/Steno/models), not at
  # the first meeting, which would transcribe nothing for minutes. Quick when already there.
  AUDIO=/usr/bin/steno-audio
  if "$AUDIO" --version >/dev/null 2>&1; then
    say "Downloading the speech models (first install only, about 700 MB, a few minutes)…"
    "$AUDIO" --prefetch-models \
      || say "Model download failed: Sténo will retry at the first meeting (or run: $AUDIO --prefetch-models)."
  fi
  say ""
  say "✅ Sténo $VERSION is installed. Launch it from your applications, then check with: steno doctor"
  exit 0
fi

# macOS
mkdir -p "$TMP/pkg"
tar -xzf "$TMP/$FILE" -C "$TMP/pkg"
[ -d "$TMP/pkg/Steno.app" ] && [ -f "$TMP/pkg/steno" ] || fail "unexpected archive content."

mkdir -p "$APP_DIR" "$BIN_DIR"
NEW="$APP_DIR/.Steno.app.new"
rm -rf "$NEW"
cp -R "$TMP/pkg/Steno.app" "$NEW"
# Verified above: drop the "downloaded from the Internet" flag a browser may have set.
xattr -dr com.apple.quarantine "$NEW" 2>/dev/null || true
# Same signature as `make install`: the stable local identity, otherwise ad hoc.
# The signing script of older versions imports its key with `-T /usr/bin/codesign`, which lets
# any program of the user sign as Sténo without a prompt: never run it, sign ad hoc instead.
if grep -q -- '-T /usr/bin/codesign' "$TMP/pkg/local-signing.sh"; then
  say "This version's signing script pre-authorizes codesign: signing ad hoc instead."
  ID=-
else
  ID=$(sh "$TMP/pkg/local-signing.sh") || ID=-
fi
# Hardened runtime (another program cannot load its code into Sténo and use its permissions),
# with the entitlements the package ships. Older packages have none: signed as before.
if [ -f "$TMP/pkg/Steno.entitlements" ]; then
  set -- --options runtime --entitlements "$TMP/pkg/Steno.entitlements"
else
  set --
fi
if ! codesign --force --deep "$@" --sign "$ID" "$NEW" 2>/dev/null; then
  ID=-
  codesign --force --deep "$@" --sign - "$NEW"
fi
rm -rf "$APP_DIR/Steno.app"
mv "$NEW" "$APP_DIR/Steno.app"
install -m 755 "$TMP/pkg/steno" "$BIN_DIR/steno"

if [ "$ID" = "-" ]; then
  say "Ad hoc signature (macOS will ask for permissions again after each update)."
else
  say "Signed with $ID: permissions are kept across versions."
fi

AUDIO="$APP_DIR/Steno.app/Contents/MacOS/steno-audio"
AUDIO_OK=1
if ! "$AUDIO" --version >/dev/null; then
  # When steno-audio refuses to run (exit 2, e.g. macOS too old), its message above says why.
  # If the system stops it instead (signature, loader), there may be no message: steno doctor checks it.
  # A model download would fail the same way, so skip it.
  AUDIO_OK=0
else
  say "Downloading the speech models (first install only, a few minutes)…"
  "$AUDIO" --prefetch-models \
    || say "Model download failed: Sténo will retry on first use."
fi

say ""
if [ "$AUDIO_OK" = 1 ]; then
  say "✅ Sténo $VERSION is installed. CLI: $BIN_DIR/steno (add this directory to your PATH if needed)."
  say "   Launch Sténo from $APP_DIR, then check with: steno doctor"
else
  # Exit 0 on purpose: the app is already replaced, and the in-app updater reports any
  # non-zero exit as a failed install (updates/install.rs, run_prebuilt).
  say "⚠️  Sténo $VERSION is installed, but its audio component (steno-audio) could not start: recording will not work and the speech models were not downloaded."
  say "   Check with: $BIN_DIR/steno doctor"
fi
