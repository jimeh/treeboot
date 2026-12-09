#!/usr/bin/env bash
# Usage: check-bun-version-sync.sh [ROOT]
#
# Checks that ROOT/package.json packageManager names the Bun that mise installs,
# as pinned in ROOT/mise.toml and locked in ROOT/mise.lock. ROOT defaults to the
# current directory. Prints each failure to stderr and exits 1 on any failure.
set -euo pipefail

root="${1:-.}"
failures=0

fail() {
  printf 'treeboot harness: %s\n' "$*" >&2
  failures=$((failures + 1))
}

# Only the root packageManager key, at the formatted two-space indent, counts;
# carriage returns are dropped so CRLF checkouts compare like LF ones. Each awk
# reads its file directly: an early exit on the read end of a pipe would SIGPIPE
# the writer and abort this pipefail script once a file outgrows the pipe
# buffer.
package_manager="$(
  awk '
    { sub(/\r$/, "") }
    /^  "packageManager":[[:space:]]*"/ {
      sub(/^  "packageManager":[[:space:]]*"/, "")
      sub(/".*/, "")
      print
      exit
    }
  ' "${root}/package.json"
)"
mise_bun_version="$(
  awk '
    { sub(/\r$/, "") }
    /^\[/ { in_tools = ($0 == "[tools]"); next }
    in_tools && /^bun[[:space:]]*=[[:space:]]*"/ {
      sub(/^bun[[:space:]]*=[[:space:]]*"/, "")
      sub(/".*/, "")
      print
      exit
    }
  ' "${root}/mise.toml"
)"
locked_bun_version="$(
  awk '
    { sub(/\r$/, "") }
    /^\[/ { in_bun = ($0 == "[[tools.bun]]"); next }
    in_bun && /^version = "/ {
      sub(/^version = "/, "")
      sub(/".*/, "")
      print
      exit
    }
  ' "${root}/mise.lock"
)"

if [[ ! "${package_manager}" =~ ^bun@([0-9]+\.[0-9]+\.[0-9]+)$ ]]; then
  fail "package.json packageManager '${package_manager:-<missing>}' must be bun@X.Y.Z matching mise.toml bun '${mise_bun_version}'"
else
  package_manager_bun_version="${BASH_REMATCH[1]}"
  if [[ "${package_manager_bun_version}" != "${mise_bun_version}" ]]; then
    fail "package.json packageManager bun@${package_manager_bun_version} must match mise.toml bun '${mise_bun_version}'"
  fi
  if [[ "${package_manager_bun_version}" != "${locked_bun_version}" ]]; then
    fail "package.json packageManager bun@${package_manager_bun_version} must match mise.lock [[tools.bun]] version '${locked_bun_version}'"
  fi
fi

if ((failures > 0)); then
  exit 1
fi
