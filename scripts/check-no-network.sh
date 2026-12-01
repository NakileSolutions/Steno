#!/usr/bin/env bash
# Fails when a Linux binary can reach the network: an imported socket, resolver, TLS or curl
# function (versioned imports such as `socket@GLIBC_2.2.5` included), or libssl / libcurl among
# its libraries. CI runs it on the local AI helper (`steno-llm-runner`), and on curl to prove it
# fails on a binary that does use the network.
set -euo pipefail
bin="${1:?usage: check-no-network.sh <binary>}"
echo "Checking $bin"
symbols=$(nm -D --undefined-only "$bin")
echo "$(printf '%s\n' "$symbols" | wc -l) undefined dynamic symbols"
found=$(printf '%s\n' "$symbols" | grep -E ' (socket|connect|getaddrinfo|gethostbyname|SSL_[A-Za-z_]+|curl_[a-z_]+)(@|$)' || true)
libs=$(ldd "$bin" | grep -E 'libssl|libcurl' || true)
if [ -n "$found" ] || [ -n "$libs" ]; then
  echo "Network code found:"
  printf '%s\n' "$found" "$libs" | sed '/^$/d'
  exit 1
fi
echo "No network symbol or library"
