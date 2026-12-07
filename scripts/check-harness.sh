#!/usr/bin/env bash
set -euo pipefail

failures=0

fail() {
  printf 'treeboot harness: %s\n' "$*" >&2
  failures=$((failures + 1))
}

extract_readme_spec() {
  sed -nE 's/.*spec v([0-9]+\.[0-9]+\.[0-9]+).*/\1/p' "$@" |
    head -n 1
}

extract_spec_version() {
  sed -nE 's/.*Specification v([0-9]+\.[0-9]+\.[0-9]+).*/\1/p' "$@" |
    head -n 1
}

extract_package_version() {
  sed -nE 's/^version = "([0-9]+\.[0-9]+\.[0-9]+)"/\1/p' "$@" |
    head -n 1
}

git_path_exists() {
  git cat-file -e "$1:$2" 2>/dev/null
}

locked_tool_downloads_have_checksums() {
  local header="[[tools.\"$1\"]]"

  awk -v header="${header}" '
    function close_platform() {
      if (in_platform && has_url && !has_checksum) { missing = 1 }
      in_platform = 0
    }
    $0 == header { in_tool = 1; next }
    in_tool && /^\[\[tools\./ { exit }
    in_tool && /^\[tools\./ {
      close_platform()
      in_platform = ($0 ~ /"platforms\./)
      has_url = 0
      has_checksum = 0
      next
    }
    in_platform && /^url = "/ { has_url = 1 }
    # 84 = the 19-character prefix, 64 hex digits, and the closing quote.
    # Interval expressions such as {64} are not portable to older mawk.
    in_platform && /^checksum = "sha256:[0-9a-f]+"$/ && length($0) == 84 {
      has_checksum = 1
      found = 1
    }
    END { close_platform(); exit !(found && !missing) }
  ' mise.lock
}

normalize_legacy_spec_relocation() {
  sed 's#schemas/treeboot\.schema\.json#crates/treeboot-spec/assets/treeboot.schema.json#g' |
    awk -v schema_path='crates/treeboot-spec/assets/treeboot.schema.json' '
      BEGIN { RS = ""; ORS = "\n\n" }
      index($0, schema_path) { gsub(/\n/, " ") }
      { print }
    '
}

version_greater_than() {
  local current="$1"
  local base="$2"
  local current_major current_minor current_patch
  local base_major base_minor base_patch

  IFS=. read -r current_major current_minor current_patch <<<"${current}"
  IFS=. read -r base_major base_minor base_patch <<<"${base}"

  if ((current_major != base_major)); then
    ((current_major > base_major))
    return
  fi

  if ((current_minor != base_minor)); then
    ((current_minor > base_minor))
    return
  fi

  ((current_patch > base_patch))
}

resolve_spec_base_ref() {
  if [[ -n "${TREEBOOT_SPEC_BASE_REF:-}" ]]; then
    printf '%s\n' "${TREEBOOT_SPEC_BASE_REF}"
    return 0
  fi

  if [[ "${GITHUB_EVENT_NAME:-}" != pull_request* ||
    -z "${GITHUB_BASE_REF:-}" ]]; then
    return 1
  fi

  local base_ref="refs/remotes/origin/${GITHUB_BASE_REF}"
  if ! git rev-parse --verify --quiet "${base_ref}" >/dev/null; then
    git fetch --no-tags --depth=1 origin "${GITHUB_BASE_REF}:${base_ref}"
  fi

  printf '%s\n' "${base_ref}"
}

readme_spec="$(
  extract_readme_spec README.md
)"
spec_version="$(
  extract_spec_version crates/treeboot-spec/SPEC.md
)"
package_version="$(
  extract_package_version crates/treeboot/Cargo.toml
)"
spec_package_version="$(
  extract_package_version crates/treeboot-spec/Cargo.toml
)"
embedded_spec_version="$(
  sed -nE 's/^pub const SPEC_VERSION: &str = "([0-9]+\.[0-9]+\.[0-9]+)";/\1/p' \
    crates/treeboot-spec/src/lib.rs
)"
mise_cargo_audit_versions="$(
  sed -nE \
    's/^tools\."(cargo:cargo-audit|github:RustSec\/rustsec\[[^"]+\])" = "([0-9]+\.[0-9]+\.[0-9]+)"/\2/p' \
    mise.toml
)"
mise_cargo_audit_version="$(
  printf '%s\n' "${mise_cargo_audit_versions}" | sort -u
)"

if [[ -z "${readme_spec}" ]]; then
  fail "README.md must mention the current spec version as 'spec vX.Y.Z'"
fi

if [[ -z "${spec_version}" ]]; then
  fail "crates/treeboot-spec/SPEC.md must mention the current spec version as 'Specification vX.Y.Z'"
fi

if [[ -n "${readme_spec}" && -n "${spec_version}" && "${readme_spec}" != "${spec_version}" ]]; then
  fail "README.md spec v${readme_spec} does not match crates/treeboot-spec/SPEC.md v${spec_version}"
fi

for implementation_heading in \
  "Public library compatibility" \
  "Distribution: Install and releases" \
  "Verification: Testing strategy"; do
  if grep -Fqx "## ${implementation_heading}" crates/treeboot-spec/SPEC.md; then
    fail "crates/treeboot-spec/SPEC.md must not own implementation-specific '${implementation_heading}' guidance"
  fi
done

for implementation_phrase in \
  "Rust executable" \
  "generated from the Rust schema model"; do
  if grep -Fq "${implementation_phrase}" crates/treeboot-spec/SPEC.md; then
    fail "crates/treeboot-spec/SPEC.md must remain language-agnostic; found '${implementation_phrase}'"
  fi
done

if [[ -z "${package_version}" ]]; then
  fail "crates/treeboot/Cargo.toml must expose package version X.Y.Z"
fi

if [[ "${spec_package_version}" != "${package_version}" ]]; then
  fail "treeboot-spec package v${spec_package_version} must match treeboot v${package_version}"
fi

if [[ "${embedded_spec_version}" != "${spec_version}" ]]; then
  fail "treeboot-spec SPEC_VERSION v${embedded_spec_version} must match canonical spec v${spec_version}"
fi

if [[ "$(printf '%s\n' "${mise_cargo_audit_versions}" | sed '/^$/d' | wc -l | tr -d ' ')" != "3" ]]; then
  fail "mise.toml must pin cargo-audit for local, CI, and doctor tasks"
elif [[ -z "${mise_cargo_audit_version}" || "${mise_cargo_audit_version}" == *$'\n'* ]]; then
  fail "mise.toml cargo-audit versions must match"
fi

if ! awk '$0 == "      - run: mise run audit:deps:ci" { found = 1 } END { exit !found }' \
  .github/workflows/ci.yml; then
  fail ".github/workflows/ci.yml must run the prebuilt cargo-audit task"
fi

# Prints "<mise-action steps> <steps without the CI_MISE_VERSION pin>" for one
# workflow. A step spans its "- " line and every deeper-indented line after it;
# blank lines and comments are ignored. The pin counts only as a direct child of
# the step's own "with:" mapping, where mise-action reads its inputs.
count_unpinned_mise_action_steps() {
  awk -v quotes="\"'" '
    function finish_step() {
      if (in_step && is_mise) {
        steps++
        if (!pinned) { unpinned++ }
      }
      in_step = 0
      in_with = 0
      is_mise = 0
      pinned = 0
    }
    { sub(/\r$/, "") }
    /^[[:space:]]*#/ || /^[[:space:]]*$/ { next }
    {
      match($0, /^ */)
      indent = RLENGTH
      line = substr($0, indent + 1)
    }
    in_step && indent <= step_indent { finish_step() }
    !in_step && line ~ /^-( |$)/ {
      in_step = 1
      step_indent = indent
      # Step keys align with the first key, wherever it follows the dash. A
      # dash followed by only a comment leaves the first key on a later line.
      match(line, /^- */)
      line = substr(line, RLENGTH + 1)
      indent += RLENGTH
      if (line == "" || line ~ /^#/) {
        key_indent = -1
        next
      }
      key_indent = indent
    }
    !in_step { next }
    key_indent < 0 { key_indent = indent }
    in_with && indent <= with_indent { in_with = 0 }
    indent == key_indent {
      if (line ~ ("^uses:[[:space:]]*[" quotes "]?jdx/mise-action@")) { is_mise = 1 }
      if (line ~ /^with:[[:space:]]*(#.*)?$/) {
        in_with = 1
        with_indent = indent
        with_child_indent = 0
      }
      next
    }
    in_with {
      if (!with_child_indent) { with_child_indent = indent }
      if (indent == with_child_indent &&
        line ~ /^version: [$][{][{] env[.]CI_MISE_VERSION [}][}][[:space:]]*(#.*)?$/) {
        pinned = 1
      }
    }
    END {
      finish_step()
      printf "%d %d\n", steps, unpinned
    }
  ' "$1"
}

ci_mise_versions=""
for workflow in .github/workflows/*.yml .github/workflows/*.yaml; do
  if [[ ! -f "${workflow}" ]]; then
    continue
  fi
  # A separate assignment lets set -e stop on an awk failure instead of
  # treating the workflow as having no mise-action steps.
  mise_action_counts="$(count_unpinned_mise_action_steps "${workflow}")"
  read -r mise_action_steps unpinned_steps <<<"${mise_action_counts}"
  if [[ "${mise_action_steps}" -eq 0 ]]; then
    continue
  fi
  if [[ "${unpinned_steps}" -ne 0 ]]; then
    fail "${workflow} must pin every jdx/mise-action step to env.CI_MISE_VERSION"
  fi
  # Drop carriage returns so CRLF workflows match like the step counter does.
  workflow_text="$(tr -d '\r' <"${workflow}")"
  workflow_mise_version="$(
    printf '%s\n' "${workflow_text}" |
      sed -nE 's/^  CI_MISE_VERSION: "([0-9]+\.[0-9]+\.[0-9]+)"$/\1/p'
  )"
  if [[ -z "${workflow_mise_version}" ]]; then
    fail "${workflow} must set a workflow-level CI_MISE_VERSION: \"X.Y.Z\""
  fi
  ci_mise_versions+="${workflow_mise_version}"$'\n'
  if [[ $'\n'"${workflow_text}"$'\n' != *$'\n  MISE_LOCKED: "1"\n'* ]]; then
    fail "${workflow} must set a workflow-level MISE_LOCKED: \"1\""
  fi
done
if [[ "$(printf '%s' "${ci_mise_versions}" | sort -u | grep -c .)" -gt 1 ]]; then
  fail "workflows using jdx/mise-action must agree on CI_MISE_VERSION"
fi

for github_tool in RustSec/rustsec cross-rs/cross; do
  if ! locked_tool_downloads_have_checksums "github:${github_tool}"; then
    fail "mise.lock must checksum every github:${github_tool} download"
  fi
done

while IFS= read -r github_tool; do
  if ! grep -Fq "\"${github_tool}\"" .github/renovate-mise.config.js; then
    fail ".github/renovate-mise.config.js extractVersion rule must list ${github_tool}"
  fi
done < <(sed -nE '/version_prefix=/d; s/^"(github:[^"[]+)(\[[^"]*\])?" = .*/\1/p' mise.toml)

# package.json packageManager must name the Bun that mise installs. Only the
# root key, at the formatted two-space indent, counts; carriage returns are
# dropped so CRLF checkouts compare like LF ones. Each awk reads its file
# directly: an early exit on the read end of a pipe would SIGPIPE the writer and
# abort this pipefail script once a file outgrows the pipe buffer.
package_manager="$(
  awk '
    { sub(/\r$/, "") }
    /^  "packageManager":[[:space:]]*"/ {
      sub(/^  "packageManager":[[:space:]]*"/, "")
      sub(/".*/, "")
      print
      exit
    }
  ' package.json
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
  ' mise.toml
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
  ' mise.lock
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

for crate_license in crates/treeboot/LICENSE crates/treeboot-core/LICENSE crates/treeboot-spec/LICENSE; do
  if ! cmp -s LICENSE "${crate_license}"; then
    fail "${crate_license} must match root LICENSE"
  fi
done

spec_base_ref="$(resolve_spec_base_ref || true)"
if [[ -n "${spec_base_ref}" ]]; then
  if ! git rev-parse --verify --quiet "${spec_base_ref}" >/dev/null; then
    fail "spec version base ref '${spec_base_ref}' is not available"
  else
    base_spec_path=""
    for candidate in crates/treeboot-spec/SPEC.md docs/SPEC.md docs/SPEC.html; do
      if git_path_exists "${spec_base_ref}" "${candidate}"; then
        base_spec_path="${candidate}"
        break
      fi
    done

    if [[ -z "${base_spec_path}" ]]; then
      fail "base ref '${spec_base_ref}' has no canonical or legacy spec document"
    elif [[ "${base_spec_path}" == "docs/SPEC.md" ]] &&
      cmp -s \
        <(normalize_legacy_spec_relocation <crates/treeboot-spec/SPEC.md) \
        <(git show "${spec_base_ref}:${base_spec_path}" |
          normalize_legacy_spec_relocation); then
      :
    elif [[ "${base_spec_path}" != "docs/SPEC.md" ]] &&
      cmp -s crates/treeboot-spec/SPEC.md \
        <(git show "${spec_base_ref}:${base_spec_path}"); then
      :
    else
      base_spec="$(git show "${spec_base_ref}:${base_spec_path}" |
        extract_spec_version)"
      if [[ -z "${base_spec}" ]]; then
        fail "base spec '${base_spec_path}' must mention 'Specification vX.Y.Z'"
      elif [[ -z "${spec_version}" ]]; then
        :
      elif ! version_greater_than "${spec_version}" "${base_spec}"; then
        fail "crates/treeboot-spec/SPEC.md differs from '${base_spec_path}' without a strictly greater spec version"
        fail "base v${base_spec}, current v${spec_version}"
      fi
    fi
  fi
fi

core_tree="$(cargo tree -p treeboot-core --locked --prefix none)"
for package in clap clap_complete anyhow; do
  if printf '%s\n' "${core_tree}" | grep -Eq "^${package} v"; then
    fail "treeboot-core must not depend on CLI/error-boundary package '${package}'"
  fi
done

spec_tree="$(cargo tree -p treeboot-spec --locked --prefix none)"
for package in treeboot treeboot-core; do
  if printf '%s\n' "${spec_tree}" | grep -Eq "^${package} v"; then
    fail "treeboot-spec must not depend on reference package '${package}'"
  fi
done

if ! bash scripts/check-spec-cases.sh; then
  fail "treeboot-spec case inventory is out of sync"
fi

if ((failures > 0)); then
  exit 1
fi

printf 'treeboot harness: ok\n'
