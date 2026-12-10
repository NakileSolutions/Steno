#!/bin/sh
# Signs a release drafted by the Release workflow, then publishes it. Run it on the
# maintainer's computer, from a clone of the repository: the release key never goes to GitHub.
#
#   scripts/sign-release.sh 0.8.0                 # key: git's user.signingkey (the tag's key)
#   scripts/sign-release.sh 0.8.0 --key ~/.ssh/steno_release.pub
#   scripts/sign-release.sh 0.8.0 --yes           # publish without asking
#
# Steps (nothing is uploaded until every check passes):
#   1. the tag vX.Y.Z is signed by a key from crates/steno-core/release-signers (read from main);
#   2. the release is still a draft and holds both packages and their attestations (and the
#      Windows installer's, when the draft has it: repository variable WINDOWS_RELEASE);
#   3. each package was built by .github/workflows/release.yml from this tag (attestation);
#   4. SHA256SUMS lists the packages and install.sh (and install.ps1 with the Windows
#      installer), taken from the signed tag (not from main or the working tree), signed with
#      `ssh-keygen -Y sign -n steno-release`; the signature is checked against release-signers,
#      and against the keys that install.sh (and install.ps1) carry, before upload;
#   5. install.sh (install.ps1), SHA256SUMS and SHA256SUMS.sig go on the draft, then the release
#      is published (and becomes immutable).
#
# The key can be a private key file, or a public key whose private half is in the SSH agent
# (hardware key, Secretive, 1Password…). Needs gh (signed in), git, ssh-keygen, shasum or
# sha256sum. Works on macOS and Linux.
set -eu

REPO=NakileSolutions/Steno
NAMESPACE=steno-release

say() { printf '%s\n' "$*"; }
fail() { printf 'Error: %s\n' "$*" >&2; exit 1; }

VERSION=""
KEY=${STENO_RELEASE_KEY:-}
YES=0
while [ $# -gt 0 ]; do
  case "$1" in
    --key) [ $# -ge 2 ] || fail "--key needs a path"; KEY=$2; shift 2 ;;
    --yes) YES=1; shift ;;
    -h|--help) sed -n '2,23p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    -*) fail "unknown option: $1" ;;
    *) [ -z "$VERSION" ] || fail "one version only"; VERSION=${1#v}; shift ;;
  esac
done
[ -n "$VERSION" ] || fail "usage: scripts/sign-release.sh X.Y.Z [--key path] [--yes]"
echo "$VERSION" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$' || fail "invalid version: $VERSION (expected X.Y.Z)"
TAG="v$VERSION"

for tool in gh git ssh-keygen; do
  command -v "$tool" >/dev/null || fail "$tool is missing."
done
if command -v sha256sum >/dev/null; then
  sha256() { sha256sum "$1" | awk '{print $1}'; }
elif command -v shasum >/dev/null; then
  sha256() { shasum -a 256 "$1" | awk '{print $1}'; }
else
  fail "sha256sum or shasum is missing."
fi
gh auth status >/dev/null 2>&1 || fail "gh is not signed in: run gh auth login."

ROOT=$(git -C "$(dirname "$0")" rev-parse --show-toplevel) || fail "run this script from a clone of $REPO."
cd "$ROOT"
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT

# 1. Keys from main, never from the tagged commit or the working tree (same rule as the
# workflow and the app).
say "Fetching main and ${TAG}…"
git fetch --quiet --force origin "+refs/heads/main:refs/remotes/origin/main" "refs/tags/$TAG:refs/tags/$TAG" \
  || fail "could not fetch main and $TAG from origin."
git show origin/main:crates/steno-core/release-signers > "$TMP/release-signers"
grep -v '^#' "$TMP/release-signers" | grep "namespaces=" | grep -q "$NAMESPACE" \
  || fail "crates/steno-core/release-signers on main does not allow the \"$NAMESPACE\" namespace."
git -c gpg.format=ssh -c gpg.ssh.program=ssh-keygen \
    -c gpg.ssh.allowedSignersFile="$TMP/release-signers" -c gpg.ssh.revocationFile= \
    -c gpg.program=/usr/bin/false -c gpg.openpgp.program=/usr/bin/false -c gpg.x509.program=/usr/bin/false \
    verify-tag "refs/tags/$TAG" 2>/dev/null \
  || fail "$TAG is not signed by a release key."
git merge-base --is-ancestor "refs/tags/$TAG^{commit}" origin/main || fail "$TAG is not on main."
say "Tag $TAG: signed by a release key, on main."

# 2. Still a draft: a published release is immutable, nothing can be added to it.
DRAFT=$(gh release view "$TAG" -R "$REPO" --json isDraft --jq .isDraft 2>/dev/null) \
  || fail "no release $TAG on GitHub (has the Release workflow run?)."
[ "$DRAFT" = true ] || fail "release $TAG is already published: it cannot be signed any more. Release the next version."
PACKAGES="Steno-$VERSION-macos-arm64.tar.gz steno_${VERSION}_amd64.deb"
ASSETS=$(gh release view "$TAG" -R "$REPO" --json assets --jq '.assets[].name')
# The Windows installer, when the workflow built it (repository variable WINDOWS_RELEASE,
# RELEASING.md): signed with the rest, and install.ps1 with it. It is checked like the others.
WINDOWS=0
if echo "$ASSETS" | grep -qxF "Steno-$VERSION-windows-x64-setup.exe"; then
  WINDOWS=1
  PACKAGES="$PACKAGES Steno-$VERSION-windows-x64-setup.exe"
fi
for f in $PACKAGES; do
  for a in "$f" "$f.sigstore.json"; do
    echo "$ASSETS" | grep -qxF "$a" || fail "$a is missing from the draft: wait for the workflow, or re-run its failed jobs."
  done
done

# 3. Download and check where each package comes from.
say "Downloading the packages…"
for f in $PACKAGES; do
  gh release download "$TAG" -R "$REPO" -D "$TMP" -p "$f" -p "$f.sigstore.json"
done
: > "$TMP/SHA256SUMS"
for f in $PACKAGES; do
  gh attestation verify "$TMP/$f" --bundle "$TMP/$f.sigstore.json" --repo "$REPO" \
    --signer-workflow "$REPO/.github/workflows/release.yml" --source-ref "refs/tags/$TAG" >/dev/null \
    || fail "$f was not built by the Release workflow from $TAG: not signing."
  say "Attestation OK: $f"
  printf '%s  %s\n' "$(sha256 "$TMP/$f")" "$f" >> "$TMP/SHA256SUMS"
done
# The installer of this version, served by the release itself: from the tag verified above.
git show "refs/tags/$TAG:scripts/install.sh" > "$TMP/install.sh" || fail "$TAG has no scripts/install.sh."
printf '%s  %s\n' "$(sha256 "$TMP/install.sh")" install.sh >> "$TMP/SHA256SUMS"
# The quoted value of RELEASE_SIGNERS, on one line or several.
awk '/^RELEASE_SIGNERS=\047/ { on = 1; sub(/^RELEASE_SIGNERS=\047/, "") }
  on { last = sub(/\047$/, ""); print; if (last) exit }' "$TMP/install.sh" > "$TMP/installer-signers"
[ -s "$TMP/installer-signers" ] || fail "no RELEASE_SIGNERS in the install.sh of $TAG."
if [ "$WINDOWS" = 1 ]; then
  # The Windows installer script of this version, from the same tag, and the keys it carries.
  git show "refs/tags/$TAG:scripts/install.ps1" > "$TMP/install.ps1" || fail "$TAG has no scripts/install.ps1."
  printf '%s  %s\n' "$(sha256 "$TMP/install.ps1")" install.ps1 >> "$TMP/SHA256SUMS"
  sed -n "s/^\$ReleaseSigners = '\(.*\)'\$/\1/p" "$TMP/install.ps1" > "$TMP/ps1-signers"
  [ -s "$TMP/ps1-signers" ] || fail "no \$ReleaseSigners in the install.ps1 of $TAG."
fi

# 4. Sign. A literal key in git's config (`key::ssh-…` or `ssh-…`) is written to a file:
# ssh-keygen then signs with the agent.
if [ -z "$KEY" ]; then
  KEY=$(git config --get user.signingkey || true)
  [ -n "$KEY" ] || fail "no key: pass --key, set STENO_RELEASE_KEY, or git config user.signingkey."
fi
case "$KEY" in
  key::*) printf '%s\n' "${KEY#key::}" > "$TMP/key.pub"; KEY="$TMP/key.pub" ;;
  ssh-*|sk-ssh-*|ecdsa-*|sk-ecdsa-*) printf '%s\n' "$KEY" > "$TMP/key.pub"; KEY="$TMP/key.pub" ;;
  # A literal "~/": git config and --key values are not expanded by a shell.
  \~/*) KEY="$HOME/${KEY#\~/}" ;;
esac
[ -f "$KEY" ] || fail "key not found: $KEY"

say ""
say "SHA256SUMS for Sténo $VERSION:"
sed 's/^/  /' "$TMP/SHA256SUMS"
say "Signing with $KEY (namespace $NAMESPACE)…"
ssh-keygen -Y sign -q -f "$KEY" -n "$NAMESPACE" "$TMP/SHA256SUMS" \
  || fail "signing failed (key unlocked, or in the SSH agent?)."

# Same check as the installers. signed_by FILE: the signature matches a key of that signers file.
signed_by() {
  for p in $(grep -v '^#' "$1" | awk 'NF {print $1}' | sort -u); do
    if ssh-keygen -Y verify -f "$1" -I "$p" -n "$NAMESPACE" \
        -s "$TMP/SHA256SUMS.sig" < "$TMP/SHA256SUMS" >/dev/null 2>&1; then
      return 0
    fi
  done
  return 1
}
# Against the keys on main: a wrong key is caught here.
signed_by "$TMP/release-signers" || fail "the signature does not match any key in release-signers: wrong key? Nothing was uploaded."
# Against the keys this release's installer carries: otherwise it could not install it.
signed_by "$TMP/installer-signers" || fail "the install.sh of $TAG does not trust this key: nothing was uploaded."
if [ "$WINDOWS" = 1 ]; then
  signed_by "$TMP/ps1-signers" || fail "the install.ps1 of $TAG does not trust this key: nothing was uploaded."
  say "Signature OK. The install.ps1 of this release trusts:"
  grep -v '^#' "$TMP/ps1-signers" | awk 'NF' | sed 's/^/  /'
fi
say "Signature OK. The install.sh of this release trusts:"
grep -v '^#' "$TMP/installer-signers" | awk 'NF' | sed 's/^/  /'

# 5. Upload, then publish.
set -- "$TMP/install.sh"
[ "$WINDOWS" = 1 ] && set -- "$@" "$TMP/install.ps1"
gh release upload --clobber "$TAG" -R "$REPO" "$@" "$TMP/SHA256SUMS" "$TMP/SHA256SUMS.sig"
if [ "$WINDOWS" = 1 ]; then
  say "install.sh, install.ps1, SHA256SUMS and SHA256SUMS.sig are on the draft."
else
  say "install.sh, SHA256SUMS and SHA256SUMS.sig are on the draft."
fi
if [ "$YES" != 1 ]; then
  printf 'Publish Sténo %s now? The release becomes immutable. [y/N] ' "$VERSION"
  read -r answer < /dev/tty || answer=""
  case "$answer" in
    y|Y|yes|o|O|oui) ;;
    *) say "Not published. Run again with --yes, or publish the draft on GitHub."; exit 0 ;;
  esac
fi
gh release edit "$TAG" -R "$REPO" --draft=false >/dev/null
say "✅ Sténo $VERSION is published: https://github.com/$REPO/releases/tag/$TAG"
