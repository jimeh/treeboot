#!/usr/bin/env bash
# Runs scripts/check-bun-version-sync.sh against fixture repositories and checks
# its exit status and exact stderr.
set -euo pipefail

check="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/check-bun-version-sync.sh"
tmpdir="$(mktemp -d)"
trap 'rm -rf "${tmpdir}"' EXIT

failures=0
fixture=""

# Writes a fixture repository and sets $fixture to its directory. An empty
# package_manager omits the root packageManager key.
make_fixture() {
  local name="$1" package_manager="$2" toml_version="$3" lock_version="$4"

  fixture="${tmpdir}/${name}"
  mkdir "${fixture}"
  {
    printf '{\n  "name": "fixture",\n'
    if [[ -n "${package_manager}" ]]; then
      printf '  "packageManager": "%s",\n' "${package_manager}"
    fi
    printf '  "private": true\n}\n'
  } >"${fixture}/package.json"
  printf '[env]\nbun = "0.0.1"\n\n[tools]\nbun = "%s"\nlefthook = "2"\n' \
    "${toml_version}" >"${fixture}/mise.toml"
  printf '[[tools.bun]]\nversion = "%s"\nbackend = "core:bun"\n' \
    "${lock_version}" >"${fixture}/mise.lock"
}

# Appends comment lines until the file is far larger than a 64 KiB pipe buffer.
pad_file() {
  awk 'BEGIN {
    for (i = 0; i < 4096; i++) {
      printf "# padding %04d ................................................................\n", i
    }
  }' >>"$1"
}

to_crlf() {
  awk '{ printf "%s\r\n", $0 }' "$1" >"$1.crlf"
  mv "$1.crlf" "$1"
}

# Usage: expect NAME STATUS [STDERR_LINE...]
# Runs the check against $fixture and requires the given exit status, no stdout,
# and stderr equal to the given lines (empty when none are given).
expect() {
  local name="$1" expected_status="$2" status
  shift 2

  if [[ $# -gt 0 ]]; then
    printf '%s\n' "$@" >"${fixture}.expected"
  else
    : >"${fixture}.expected"
  fi

  if bash "${check}" "${fixture}" >"${fixture}.stdout" 2>"${fixture}.stderr"; then
    status=0
  else
    status=$?
  fi

  if [[ "${status}" != "${expected_status}" ]]; then
    printf 'not ok - %s: exit status %s, expected %s\n' \
      "${name}" "${status}" "${expected_status}"
  elif [[ -s "${fixture}.stdout" ]]; then
    printf 'not ok - %s: unexpected stdout\n' "${name}"
  elif ! cmp -s "${fixture}.expected" "${fixture}.stderr"; then
    printf 'not ok - %s: unexpected stderr\n' "${name}"
  else
    printf 'ok - %s\n' "${name}"
    return 0
  fi

  sed 's/^/#   stderr: /' "${fixture}.stderr"
  failures=$((failures + 1))
}

make_fixture matching bun@1.2.3 1.2.3 1.2.3
expect "matching versions" 0

make_fixture package-json-differs bun@1.2.4 1.2.3 1.2.3
expect "package.json differs from mise.toml and mise.lock" 1 \
  "treeboot harness: package.json packageManager bun@1.2.4 must match mise.toml bun '1.2.3'" \
  "treeboot harness: package.json packageManager bun@1.2.4 must match mise.lock [[tools.bun]] version '1.2.3'"

make_fixture mise-toml-differs bun@1.2.3 1.2.4 1.2.3
expect "mise.toml differs" 1 \
  "treeboot harness: package.json packageManager bun@1.2.3 must match mise.toml bun '1.2.4'"

make_fixture mise-lock-differs bun@1.2.3 1.2.3 1.2.4
expect "mise.lock differs" 1 \
  "treeboot harness: package.json packageManager bun@1.2.3 must match mise.lock [[tools.bun]] version '1.2.4'"

make_fixture missing "" 1.2.3 1.2.3
expect "packageManager missing" 1 \
  "treeboot harness: package.json packageManager '<missing>' must be bun@X.Y.Z matching mise.toml bun '1.2.3'"

make_fixture bun-latest bun@latest 1.2.3 1.2.3
expect "packageManager bun@latest" 1 \
  "treeboot harness: package.json packageManager 'bun@latest' must be bun@X.Y.Z matching mise.toml bun '1.2.3'"

make_fixture npm npm@10.0.0 1.2.3 1.2.3
expect "packageManager npm@10.0.0" 1 \
  "treeboot harness: package.json packageManager 'npm@10.0.0' must be bun@X.Y.Z matching mise.toml bun '1.2.3'"

make_fixture nested-decoy bun@1.2.3 1.2.3 1.2.3
printf '{\n  "scripts": {\n    "packageManager": "bun@9.9.9"\n  },\n  "packageManager": "bun@1.2.3"\n}\n' \
  >"${fixture}/package.json"
expect "nested packageManager ahead of the root key" 0

make_fixture crlf bun@1.2.3 1.2.3 1.2.3
for file in package.json mise.toml mise.lock; do
  to_crlf "${fixture}/${file}"
done
expect "CRLF line endings" 0

# Regression: piping a file into an awk that exits early SIGPIPEs the writer
# once the file outgrows the pipe buffer, which aborts the pipefail check.
make_fixture oversized-mise-toml bun@1.2.3 1.2.3 1.2.3
pad_file "${fixture}/mise.toml"
expect "oversized mise.toml" 0

make_fixture oversized-mise-lock bun@1.2.3 1.2.3 1.2.3
pad_file "${fixture}/mise.lock"
expect "oversized mise.lock" 0

if ((failures > 0)); then
  printf '%d check-bun-version-sync case(s) failed\n' "${failures}" >&2
  exit 1
fi
