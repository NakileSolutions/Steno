#!/bin/sh
# Regenerates the SSH signature fixtures of the Rust release-signature verifier
# (crates/steno-core/src/updates/sshsig.rs). Every key is a throwaway made here and deleted at
# the end: only public keys and signatures are committed, never the release key.
#   sh fixtures/release-signatures/generate.sh
set -eu
cd "$(dirname "$0")"
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
key() { ssh-keygen -q -t "$1" -b "$2" -N "" -C "$3" -f "$TMP/$3"; }
key ed25519 256 release
key ed25519 256 stranger
key ecdsa 256 ecdsa
key rsa 3072 rsa

printf '%s  %s\n' \
  0f343b0931126a20f133d67c2b018a3b5c8e0f3e0d8a5f37b0b4c1f4f1b2e6a1 Steno-9.9.9-macos-arm64.tar.gz \
  7d0f5c1e3a2b4c6d8e9f0a1b2c3d4e5f60718293a4b5c6d7e8f9a0b1c2d3e4f5 steno_9.9.9_amd64.deb \
  > SHA256SUMS

pub() { cut -d' ' -f1,2 "$TMP/$1.pub"; }
{
  echo "# Throwaway test keys (fixtures/release-signatures/generate.sh), never a real release key."
  echo "release@test namespaces=\"git,steno-release\" $(pub release)"
  echo "ecdsa@test namespaces=\"steno-release\" $(pub ecdsa)"
  echo "rsa@test namespaces=\"steno-release\" $(pub rsa)"
} > allowed_signers
pub stranger > stranger.pub
ssh-keygen -lf stranger.pub | cut -d' ' -f2 > stranger.fingerprint

sign() { ssh-keygen -q -Y sign -f "$TMP/$1" -n "$2" < SHA256SUMS > "$3"; }
sign release steno-release valid.sig
sign release git namespace-git.sig
sign release file wrong-namespace.sig
sign stranger steno-release unknown-key.sig
sign ecdsa steno-release ecdsa.sig
sign rsa steno-release rsa.sig

# ssh-keygen itself accepts the valid signature and the ECDSA and RSA ones (the Rust verifier
# refuses the last two: Ed25519 only).
ssh-keygen -Y verify -f allowed_signers -I release@test -n steno-release -s valid.sig < SHA256SUMS > /dev/null
ssh-keygen -Y verify -f allowed_signers -I ecdsa@test -n steno-release -s ecdsa.sig < SHA256SUMS > /dev/null
ssh-keygen -Y verify -f allowed_signers -I rsa@test -n steno-release -s rsa.sig < SHA256SUMS > /dev/null
echo "fixtures regenerated"
