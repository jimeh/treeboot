# Validation Guide

Use this guide to pick the smallest useful feedback loop for a change.

## Tiers

### Targeted

Use while iterating on a narrow change:

```sh
mise run format
mise run format:check
mise run format:markdown
mise run lint:markdown
mise run test:core
mise run test:cli
mise run test:spec
mise run test:conformance
mise run test:release-helper
```

Use `test:core` for library behavior, `test:spec` for conformance-crate
self-tests, `test:conformance` for the official binary's portable contract, and
`test:cli` for adapter unit tests plus retained reference-only integration tests
and the official conformance driver. Use `test:release-helper` for release
workflow helper logic. Running `mise run test` executes the same packages
together. The aggregate and core test tasks also run doctests so compile-fail
public API contracts stay enforced. `format` applies Rust and Markdown
formatting, while `format:check` is non-mutating.

The official and standalone conformance drivers request the `full` profile
explicitly. For compatibility checks against another released implementation,
run `treeboot-spec test --profile functional -- <candidate>`. A green functional
run permits a different declared spec version and canonical schema; it does not
replace the full release gate.

Run `mise run audit:deps` after dependency changes to check `Cargo.lock` against
the current RustSec advisory database.

During a correction loop, classify the delta as production behavior, public
contract/API coverage, tests or CI fixtures, or documentation. Run the affected
targeted tasks and any mutation evidence required by the changed behavior.
Preserve prior broad validation when the correction cannot invalidate it; do not
restart `check` or `verify` after every narrow correction.

### Git pattern parity

On Linux, `test` and `test:core` include
`crates/treeboot-core/src/path_filter/git_parity.rs`. It generates short `copy`
and `sync` path patterns and compares treeboot with the `git` on `PATH`, which
must be installed. A failure lists each pattern and path with both answers. Fix
the difference or reject the pattern form; do not exclude it from the test.

The test also pins how many patterns it generates and how many treeboot accepts.
Update those counts only for a deliberate change to the generated patterns or to
which patterns are accepted, and check that the spec describes the latter.

After changing path matching or updating `ignore` or `globset`, also run the
slower comparison of longer patterns, which no other task runs:

```sh
mise run test:git-parity
```

Most of its time goes into creating small directories. Setting
`TMPDIR=/dev/shm`, where that is a large enough in-memory file system, makes it
several times faster.

### File operation properties

`test` and `test:core` include
`crates/treeboot-core/tests/file_operation_properties/`. It runs `sync` and
`copy` on small random source and target trees with random options, ignore
rules, and include patterns, and checks these properties:

- A second identical run changes nothing.
- A dry run touches nothing, fails when the run has to fail, and otherwise
  reports exactly what the run then does.
- `sync` never deletes or changes an ignored target path.
- Nothing outside the target changes.
- The operation fails without changing anything, or leaves exactly the target
  tree, as a model predicts. `sync` reports each deletion once.

The model in `model.rs` is written from the specification. When a test and
treeboot disagree, let the specification decide which one is wrong, and do not
copy behavior from the implementation into the model. Another test counts the
situations in the generated cases, such as ignored paths and conflicts, and
fails when a change to the generator makes one of them too rare. Prefer to make
such a situation more likely in the generator. If only a few rare ones are
missing, another `SEED` in `main.rs` may be enough.

`known_bugs.rs` skips the cases that hit a reported bug. Each test prints how
many cases it skipped, which `--nocapture` shows. Remove an entry together with
its fix.

The seed and the number of cases are fixed, so every run checks the same cases.
After changing how file operations are planned or executed, or how paths are
filtered, also run many more cases with a random seed, which takes about a
minute and which no other task does:

```sh
mise run test:properties
```

A failure shows the smallest failing case as a command with both trees, the
differences, and a POSIX shell command that reproduces it with the same
`PROPTEST_RNG_SEED` and `PROPTEST_CASES`. Both variables also work with the
other test tasks.

The tests do not save failing seeds, because a seed stops producing the same
case as soon as the generator changes. Instead, turn the smallest failing case
into an ordinary named regression test next to the code that it covers. Do not
commit `proptest-regressions` files.

### Check

Use once on the intended handoff head for most code changes:

```sh
mise run check
```

This runs formatting checks, generated-artifact freshness checks, clippy,
Markdown linting, and repo harness invariants, then tests.

### Verify

Use once on the intended final local head for broad, CI-facing, release-facing,
or harness changes:

```sh
mise run verify
```

This runs the local CI task set plus coverage. Coverage is not a required merge
gate; it is a sensor for finding untested behavior.

## CI Mapping

GitHub Actions runs these mise tasks:

- `mise run actions:lint`
- `mise run audit:deps:ci`
- `mise run format:check`
- `mise run generate:check`
  - currently wraps `mise run generate:schema:check`
- `mise run harness:check`
- `mise run lint`
- `mise run msrv`
- `mise run test`
- `mise run test:spec:standalone`

The full test suite runs once on each supported GitHub Actions host platform:
Linux x64/ARM64, macOS x64/ARM64, and Windows x64/ARM64. The local `mise run ci`
task mirrors the task set, but only on the current host platform.

The GitHub Actions audit job uses the prebuilt `cargo-audit` release through
Mise's `github:` backend. The local `audit:deps` task retains the `cargo:`
backend so developers on hosts without an upstream release asset can compile the
tool from source.

## Cross-platform Preflight

For filesystem, path, CLI-output, or platform-gated test changes:

- Audit `cfg` gates and fixture assumptions against every supported CI host.
- Do not assume a filesystem fixture constructible on Linux is constructible on
  macOS or Windows.
- Make path assertions match the production rendering contract, including the
  choice between `Display`, `Debug`, and structured serialization and the
  resulting Windows escaping.
- When a filesystem fixture is impossible on one platform, gate that fixture
  narrowly and retain platform-independent coverage of the underlying behavior.
- Treat local `mise run ci` as evidence for the current host only; use the final
  GitHub Actions matrix for cross-platform confirmation.

## Coverage

For quick coverage feedback:

```sh
mise run coverage
```

The coverage tasks install `cargo-llvm-cov` through task-scoped mise tooling
instead of the top-level tool set used by every CI job.

The current suite is intentionally strongest around config discovery and
execution, legacy init-script non-execution, config-only init output,
environment propagation, and output formatting.

Useful follow-up coverage areas:

- declarative validation before side effects
- file-operation validation before side effects
- command runtime sequencing and failure behavior
- sync conflict and explicit delete behavior
