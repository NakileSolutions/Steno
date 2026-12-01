#!/usr/bin/env bash
# Fails when a Linux binary can reach the network: an imported socket, resolver, TLS or curl
# function (versioned imports such as `socket@GLIBC_2.2.5` included), or libssl / libcurl among
# its libraries. Only a dynamically linked ELF with imports can be checked this way: anything
# else (a static binary, a script) fails. CI runs it on the local AI helper (`steno-llm-runner`).
#
# `check-no-network.sh --self-test` proves the check catches what it must: it has to fail on
# curl (libcurl) and on getent (getaddrinfo, without libcurl), with "Network code found".
set -euo pipefail

check() {
  local bin="$1" symbols libs found count
  echo "Checking $bin"
  if ! libs=$(ldd "$bin" 2>&1); then
    echo "Not a dynamically linked binary: its imports cannot be checked"
    printf '%s\n' "$libs"
    return 2
  fi
  symbols=$(nm -D --undefined-only "$bin" 2>/dev/null | grep -E ' U ' || true)
  count=$(printf '%s' "$symbols" | grep -c . || true)
  if [ "$count" -eq 0 ]; then
    echo "No undefined dynamic symbol: its imports cannot be checked"
    return 2
  fi
  echo "$count undefined dynamic symbols"
  found=$(printf '%s\n' "$symbols" | grep -E ' (socket|connect|getaddrinfo|gethostbyname|SSL_[A-Za-z_]+|curl_[a-z_]+)(@|$)' || true)
  libs=$(printf '%s\n' "$libs" | grep -E 'libssl|libcurl' || true)
  if [ -n "$found" ] || [ -n "$libs" ]; then
    echo "Network code found:"
    printf '%s\n' "$found" "$libs" | sed '/^$/d'
    return 1
  fi
  echo "No network symbol or library"
}

# The check must fail on `bin`, with exit code 1 and "Network code found".
must_catch() {
  local bin out code
  bin=$(command -v "$1") || { echo "Self-test: $1 is not installed"; exit 1; }
  set +e
  out=$(check "$bin")
  code=$?
  set -e
  printf '%s\n' "$out"
  if [ "$code" -ne 1 ] || ! grep -q '^Network code found' <<<"$out"; then
    echo "Self-test failed: the network code of $1 was not detected (exit $code)"
    exit 1
  fi
}

if [ "${1:-}" = "--self-test" ]; then
  must_catch curl
  must_catch getent
  echo "Self-test passed"
  exit 0
fi
check "${1:?usage: check-no-network.sh <binary> | --self-test}"
