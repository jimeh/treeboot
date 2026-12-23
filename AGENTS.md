# Agent Guide

## Project Purpose

`treeboot` is a Rust CLI and public core library for bootstrapping Git worktrees
from one repo-local setup contract.

The CLI implementation target is the language-agnostic behavior in
[crates/treeboot-spec/SPEC.md](crates/treeboot-spec/SPEC.md). The README is the
user-facing summary; the spec is the executable compatibility contract when they
differ. Rust API compatibility belongs to the core crate README, rustdoc, and
architecture documentation.

## Spec Discipline

Treat [crates/treeboot-spec/SPEC.md](crates/treeboot-spec/SPEC.md) as the source
of truth for observable behavior. If implementation behavior and the spec
disagree, fix the implementation to match the spec unless the task is explicitly
changing the contract. Do not leave drift between code, tests, CLI output, and
the spec.

Keep [crates/treeboot-spec/SPEC.md](crates/treeboot-spec/SPEC.md) complete
enough that a separate implementation, in another language or runtime, could
build a compatible `treeboot` from the spec alone. When planning uncovers
observable behavior, edge-case semantics, CLI output, validation rules, or
compatibility requirements, update the spec instead of leaving those details
only in implementation plans or roadmap notes. Keep implementation tactics in
`docs/agents/` planning docs.

Do not put Rust API compatibility, official packaging or release automation, or
implementation test-layer guidance in the portable spec. Keep the canonical JSON
Schema normative even while its current generation mechanism remains an
implementation detail.

Keep implementation plans focused on sequencing, placement, and behavior/test
closure. Link to settled behavior in
[crates/treeboot-spec/SPEC.md](crates/treeboot-spec/SPEC.md) and current
architecture in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) instead of
duplicating either contract in a planning document.

When changing the observable contract in
[crates/treeboot-spec/SPEC.md](crates/treeboot-spec/SPEC.md), bump the visible
spec version in that file and keep the README's referenced spec version in sync.

Before handoff on behavior changes, verify the implementation behavior matches
[crates/treeboot-spec/SPEC.md](crates/treeboot-spec/SPEC.md). For changes that
affect CLI behavior, config semantics, validation, filesystem effects, command
execution, output, or compatibility, update the spec in the same change unless
it already describes the final behavior.

## Architecture Discipline

Keep [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) accurate as the current
implementation architecture. Update it when crate/module responsibilities,
public core APIs, command flow, validation/planning/execution flow,
output/reporting architecture, or the documented "Current refactor pressure"
changes.

Use [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for the current system map and
[crates/treeboot-spec/SPEC.md](crates/treeboot-spec/SPEC.md) for behavioral
truth. If those documents appear to conflict, preserve the spec as the behavior
contract and update architecture wording to describe how the implementation
currently satisfies it.

## Pull Request Titles

Pull request titles become changelog entries through release automation. Write
PR titles as concise, user-facing changelog lines, not just branch summaries.
Prefer conventional prefixes when they fit, and make the subject clear when read
in a release note.

## Pull Request Final Review

Choose review depth according to the change's scope and risk.

Substantial or risky changes require two reviewers who did not implement the
change to inspect it independently. This includes changes that materially affect
user-visible behavior, public contracts, architecture, security-sensitive
behavior or trust boundaries, concurrency, filesystem or command execution,
cross-platform behavior, or release correctness. Give both reviewers the same
requirements and candidate commit, keep their initial reviews separate, then
verify and reconcile their findings against the current code.

For minor, low-risk changes, one focused review plus proportionate validation is
sufficient. Routine dependency and tool updates, GitHub Actions pin refreshes,
documentation, tests, generated artifacts, and other mechanical maintenance
usually qualify when expected behavior is unchanged and repository checks cover
the risk. Escalate to two independent reviewers when an update is broad, changes
behavior, crosses a trust boundary, or leaves meaningful uncertainty.

After the required review, local validation, and all CI checks on the intended
final commit pass, mark the PR ready.

CodeRabbit reviews are opt-in. Request one for substantial or risky changes, as
defined above, and whenever the user asks; skip it for minor, low-risk changes.
Once the PR is ready, post `@coderabbitai review` as a PR comment. Agents must
not add the `coderabbit:review` label, because it makes CodeRabbit review every
later push.

A requested CodeRabbit review blocks the merge until its valid findings are
addressed and its review covers the exact final commit. A skipped or
rate-limited CodeRabbit check is not a review. If its findings require changes,
return the PR to draft while correcting them, repeat the affected validation and
review, mark the PR ready, and post the comment again; without the label, pushes
do not trigger a review. A PR that never requested a review does not wait for
CodeRabbit.

## Repo Shape

- `crates/treeboot` is the CLI package and should stay thin.
- `crates/treeboot-core` is the public library crate, exposed as
  `treeboot_core`.
- `crates/treeboot-spec` owns the portable specification, canonical schema,
  black-box conformance API, and `treeboot-spec` CLI. It must not depend on the
  reference implementation crates.
- `tools/release-helper` contains release workflow helper logic behind thin
  shell wrappers in `scripts/`.
- `docs/agents/` contains deeper guidance for future agent work.
- `mise.toml` is the canonical task and tool surface.

Useful deeper docs:

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)
- [docs/agents/implementation-guidance.md](docs/agents/implementation-guidance.md)
- [docs/agents/validation.md](docs/agents/validation.md)
- [docs/agents/roadmap.md](docs/agents/roadmap.md)
- [docs/agents/dependencies.md](docs/agents/dependencies.md)
- [docs/agents/release.md](docs/agents/release.md)

## Current Implementation State

The current code implements the milestone 1 foundation, milestone 2 config
parsing, milestone 3 declarative validation/planning, milestone 4 config runtime
options, milestone 5 file operations, milestone 6 command runtime, milestone 7
shell completions, milestone 8 manual file operations, and the first pass of
milestone 9 release packaging, plus milestone 10 inspection and metadata
commands:

- CLI parsing for `run`, `plan`, `status`, `config`, `check`, `doctor`, `env`,
  `schema`, `version`, `init`, `copy`, `symlink`, `sync`, `completions`, and the
  `worktree id`, `worktree slug`, `worktree path`, and `worktree list`
  inspection commands
- Git worktree/root/default-branch discovery
- treeboot environment aliases
- stable config-refined `TREEBOOT_WORKTREE_ID` and `TREEBOOT_WORKTREE_SLUG`
  command environments
- declarative TOML config parsing and normalization
- declarative TOML validation and action-plan construction
- config/env/CLI runtime option precedence for declarative validation
- manual root-to-worktree file operation planning and execution
- top-level and operation-local copy/sync path ignore rules, including `!`
  re-inclusion
- operation-local copy/sync path include rules with viability pruning, lazy
  directory materialization, and non-fatal zero-match warnings in check/config
- public Worktree/Manifest/ActionPlan/Executor and worktree-inspection API
  surfaces, with command-shaped workflow facades for full treeboot behavior
- view-only discovery status inspection
- view-only normalized config inspection
- side-effect-free check, doctor, config-aware env, exact-target worktree
  ID/slug, repository worktree path/list, schema, and version inspection
  commands
- generated JSON Schema for the config file format
- generated spec-version asset and embedded config schema accessors
- starter config generation
- shell completion generation with root-relative source completion for manual
  file operations
- release-please version/changelog automation
- tag-triggered and manual release asset packaging
- Node.js 22 npm facade with six `@treeboot-rs` desktop binary packages
- deterministic npm staging and Trusted Publishing release integration
- structured output events

Declarative TOML config execution currently applies `copy`, `symlink`, and
`sync` file operations, then runs configured commands unless `--skip-commands`
is set. Use `treeboot config` to inspect normalized config without execution; it
warns when run validation would fail.

## Commands

Use `mise` tasks unless a narrower raw Cargo command is clearly better.

```sh
mise run setup      # install tools/deps and hooks
mise run check      # normal pre-handoff confidence and generated freshness
mise run verify     # broad local verification
mise run doctor     # local tool sanity check
mise run coverage   # coverage summary for test-gap work
mise run generate   # refresh checked-in generated artifacts
```

Targeted commands:

```sh
mise run format
mise run format:check
mise run format:rust
mise run format:rust:check
mise run format:markdown
mise run format:markdown:check
mise run generate
mise run generate:check
mise run generate:schema:check
mise run harness:check
mise run lint
mise run lint:fix
mise run lint:rust
mise run lint:markdown
mise run test
mise run test:core
mise run test:git-parity
mise run test:properties
mise run test:cli
mise run test:spec
mise run test:conformance
mise run test:spec:standalone
mise run test:release-helper
mise run npm:build
mise run npm:test
mise run npm:pack <version> <assets-dir> <output-dir>
mise run npm:pack:check <output-dir>
mise run release:check
mise run msrv
mise run actions:lint
mise run audit:deps
mise run clean
mise run coverage:missing
```

See [docs/agents/validation.md](docs/agents/validation.md) for validation tiers
and CI mapping.

## Markdown Conventions

Markdown files are formatted with oxfmt and linted with markdownlint-cli2.
`mise run format` and `mise run format:check` include Markdown alongside Rust.
Use `mise run format:markdown` and `mise run lint:markdown` for targeted docs
work. Lefthook checks staged Markdown files through
`mise run lint:markdown:files {staged_files}`.

## Rust Conventions

- Keep public `treeboot-core` APIs documented; the crate denies missing docs.
- Use typed errors in `treeboot-core`; keep `anyhow` out of the public library.
- When a fallible helper spans several inputs (e.g. source vs target file), keep
  it context-agnostic: return a typed error tagged with which input failed, then
  resolve that tag to the path and public `Error` at the caller boundary. If you
  are tempted to thread caller context into a helper only to preserve error
  attribution, treat that as the cue to reach for a tagged error instead.
- Manual file-operation construction intentionally preserves lexical context
  path identity. Do not canonicalize root or worktree aliases there; config and
  standalone public constructors retain their existing-aware normalization.
- Root-target checks use Git's discovered main-worktree identity, not the
  overridable file-operation source root. Shared planned commands retain their
  planning-time canonical worktree boundary and recheck it before every spawn.
- Keep `crates/treeboot/src/main.rs` focused on argument parsing, reporting, and
  exit-code mapping.
- Review [docs/agents/dependencies.md](docs/agents/dependencies.md) before
  adding dependencies.
- Prefer borrowing over cloning and avoid `unwrap`/`expect` outside tests.
- Follow existing `rustfmt.toml` width and workspace lint settings.

## Testing Expectations

- Treat tests as part of the implementation, not a follow-up. Do not hand off
  feature work until the new behavior has focused coverage at the right layer.
- For non-trivial behavior changes, treat the frozen plan's behavior/test matrix
  as a completion checklist. Before the initial push, map every specified happy,
  failure, boundary, regression, and platform case to a named test or explicit
  non-goal.
- For behavior changes, cover the happy path plus edge cases: missing optional
  and required inputs, strict/force/dry-run behavior, conflict handling,
  non-mutation on failure, user-visible output, and platform-specific paths when
  relevant.
- For inspection and reporting commands, cover text, JSON, and YAML output
  parity. Structured serialization failures must occur before stdout is written
  so automation never receives a partial document.
- For bug fixes, add a regression test that fails without the fix unless the
  scenario cannot be reproduced in the local harness.
- Put portable user-visible CLI behavior in `treeboot-spec` conformance cases.
  Those cases should assert exit status, durable output, side effects, and
  completion through installed shell scripts.
- Keep only reference-implementation details such as parser-library structure,
  direct completion helper protocols, generated Rust schema-model structure, and
  diagnostics intentionally more specific than the portable contract in
  `crates/treeboot/tests/` alongside the official conformance driver.
- When executing generated PowerShell completion scripts, pass the script path
  through an environment variable and dot-source it with
  `-ExecutionPolicy Bypass`; trailing arguments after `-Command` do not portably
  populate `$args`.
- For portable run/config behavior inside Git, prefer `git_worktree()` so cases
  run from an actual linked worktree; reserve `git_repo()` for root-checkout
  cases.
- Use core unit tests for pure helpers, formatting, and validation logic.
- Unit-test chunked or buffered I/O through injected `Read`/`Write` adapters
  (short or staggered reads, `Interrupted`), not just real temp files, and size
  inputs past the internal buffer (8 KiB here) so multi-chunk refill paths run.
- For non-trivial features, run `mise run coverage:missing`, inspect uncovered
  lines in touched modules, and add high-value tests for reachable branches. Do
  not chase brittle coverage for OS permission quirks, platform-only code, or
  defensive I/O error arms unless the behavior is important and testable.
- Git on macOS rejects non-UTF-8 worktree administrative directory names with
  `Illegal byte sequence`; keep filesystem-backed non-UTF-8 worktree fixtures
  Linux-gated while retaining platform-independent native-path coverage.
- Put helpers needed by the retained reference-only integration tests in
  `crates/treeboot/tests/common/`; portable fixtures belong in `treeboot-spec`.
- Inventory checks must deduplicate generated registry source keys before
  counting them; `generated.rs` intentionally repeats keys across `cfg`-gated
  runnable and skipped definitions.
- Keep the official conformance-driver source-shape check in
  `scripts/check-spec-cases.sh` aligned with the supported `RunOptions`
  construction API; it verifies an explicit full-profile selection.
- Use affected targeted tasks during implementation and correction rounds; see
  the validation guide for correction and cross-platform preflight rules.
- Run `mise run check` on the intended handoff head for ordinary code changes.
- Run `mise run verify` on the intended final local head for broad harness, CI,
  release, or architecture changes. Rerun it only when later changes invalidate
  that broad evidence.

## Harness Notes

- `bunx --no-install` and `npx --no-install` can fall back to a globally
  available executable. The Bun and npm install smoke tests in
  `npm/scripts/smoke-host.ts` must assert the local shim exists and isolate the
  launcher so a missing or broken package-local `treeboot` cannot false-pass.
  The isolated `PATH` keeps the local `.bin` first and drops relative entries,
  Windows entries without a drive letter or UNC share, and every entry that
  holds a `treeboot` executable or wrapper. It probes each entry joined without
  normalization, so `link/..` resolves through the symlink as the launcher's
  shell resolves it. On POSIX, both launcher checks first require the local
  `.bin/treeboot` to resolve to the facade's declared `bin` entry. Because
  `node` and `npx` often share a directory with a global `treeboot`, the POSIX
  checks link the real `node` (from `node -p process.execPath`, which sees
  through version-manager shims) and, when present, the `npx` next to it into a
  private directory placed right after the local `.bin`. Windows cannot relink
  them, because `npx.cmd` finds `node` through its own directory. The npm check
  launches the `npx` found on the isolated `PATH` and fails when it or `node` is
  missing there. On POSIX, Bun 1.4.4 and later also run an installed package's
  `bin` entry when its `.bin` shim is missing, so the Bun negative check must
  hide the facade package directory as well as the shims. Bun also runs a
  `treeboot` that an earlier `bunx` left in its install cache or temp directory,
  so the launcher checks use private `BUN_INSTALL_CACHE_DIR` and temp
  directories. `npx` also checks the npm global prefix and its npx cache, and
  runs the bin through a shell that resolves the name from `PATH`, so the npm
  check uses private `npm_config_prefix` and `npm_config_cache` directories.
  Both launchers must print exactly the staged binary's `--version` output. That
  cannot tell a published binary of the same version from the staged one, so for
  each install the smoke test also requires the facade's ESM and CommonJS entry
  points to resolve the top-level platform package's binary, and its bytes to
  match the staged binary. When the version is published, a plain `bun add` of
  both tarballs also installs the registry platform package nested under the
  facade, which resolves it; the Bun consumer's `overrides` entry points the
  platform package at the staged tarball instead. Keep that `file:` reference
  relative with forward slashes so it works on Windows. Both launchers add every
  ancestor directory's `node_modules/.bin` to `PATH`, which isolation cannot
  remove, so the smoke test fails when an ancestor of its install directory,
  lexical or physical, holds a `treeboot` shim; npm walks the physical working
  directory, which differs under a symlinked temp directory. On POSIX, the npm
  negative check makes the local shim's target non-executable, puts a decoy
  `treeboot` ahead of the inherited `PATH`, and requires `npx` to fail; Windows
  has no executable bit to break the shim with.

- GitHub Actions are pinned and checked with `pinact`. `.pinact.yaml` applies a
  7-day minimum release age to updates and API-backed checks. Pinact does not
  downgrade a current pin that is newer than the latest age-eligible release;
  restore that pin first when correcting an update made without the cooldown.
- Workflow syntax/security checks are wrapped by `mise run actions:lint`.
- Rust dependencies are checked against RustSec by `mise run audit:deps`.
- Repo harness invariants are wrapped by `mise run harness:check`; keep
  dependency-boundary and spec-version drift checks there when they can be
  expressed without heavyweight tooling.
- Harness scripts run in a minimal CI job and cannot assume `rg` is installed;
  use the existing POSIX shell tools unless the job's tool set changes.
- Do not require package-version literals in `crates/treeboot-spec/SPEC.md`
  examples to match Cargo package versions. Release-please does not update spec
  examples, and example version drift should not block release PRs.
- Dependabot Bun, Cargo, and GitHub Actions version updates use a 7-day
  cooldown. Security updates are not affected by Dependabot cooldown and should
  stay alert-driven.
- Renovate is scoped to monthly mise tool, lockfile, and Rust toolchain
  maintenance. It runs from `.github/workflows/renovate-mise.yml` with the
  release bot GitHub App token and uses `.github/renovate-mise.config.js` as
  self-hosted/global config. Mise tools use major-version constraints in
  `mise.toml`, while `mise.lock` records the exact resolved versions. Keep the
  `extractVersion` rule for every top-level `github:` tool in `mise.toml` that
  does not set `version_prefix`, so GitHub release tags do not reintroduce a `v`
  prefix there. `mise run harness:check` enforces the list. Keep
  `allowedUnsafeExecutions = ["mise"]` for mise lockfile refreshes. Keep exact
  allowlist entries for `mise trust mise.toml` and `mise lock rust` so Rust
  toolchain PRs can trust the temporary checkout before updating `mise.lock`
  with `rust-toolchain.toml`. Keep that package-rule task in
  `executionMode = "update"`; branch mode skips the task. Manual dispatch sets
  `RENOVATE_BYPASS_SCHEDULE` so emergency runs bypass the internal Renovate
  schedule as well as the GitHub Actions cron gate, and exposes an
  `info`/`debug` Renovate log-level choice for troubleshooting. Scheduled runs
  default to `info` and make three attempts within the monthly update window so
  a concurrent default-branch change does not delay maintenance for a month.
  Keep `:disableDependencyDashboard` in the Renovate preset list; with
  `config:recommended`, disabling `dependencyDashboard` alone can still produce
  a Dependency Dashboard issue in this self-hosted flow. Renovate PR creation is
  intentionally `immediate` so updates behave like Dependabot updates. The
  release bot token also needs commit-status write permission; otherwise
  Renovate aborts while setting `renovate/stability-days` and reports the
  misleading `repository-changed` branch error. A `custom.regex` manager keeps
  the workflow-level `CI_MISE_VERSION` pin in the monthly mise tools group, and
  a package rule disables updates for the `msrv` task's Rust so MSRV changes
  stay deliberate. Because that pin lives in `.github/workflows/`, the token
  also requests workflows write permission, which the release bot app and its
  installation must grant; GitHub rejects an app's commits to workflow files
  without it, and token creation fails if the installation lacks it.
- `package.json` `packageManager` must name the exact Bun version in `mise.toml`
  and `mise.lock`, so keep `bun` pinned exactly in `mise.toml`;
  `mise run harness:check` enforces the match through
  `scripts/check-bun-version-sync.sh` and runs its fixture test,
  `scripts/test-check-bun-version-sync.sh`. A Renovate `custom.regex` manager
  bumps `packageManager` with the same `oven-sh/bun` release lookup as the mise
  manager, so a Bun update lands in the mise tools group with `mise.toml` and
  `mise.lock`. The harness check and the Renovate pattern read only the root
  `packageManager` key at the formatted two-space indent. Dependabot's Bun
  ecosystem updates only dependency declarations and does not edit
  `packageManager`, so `.github/dependabot.yml` needs no matching rule.
- Mise-managed tools use a 7-day release-age cooldown and checked-in
  `mise.lock`; use a narrow override only for urgent security or CI-maintenance
  updates.
- Every workflow that uses `jdx/mise-action` pins mise with a workflow-level
  `CI_MISE_VERSION` and sets `MISE_LOCKED: "1"`; `mise run harness:check`
  enforces both. Without the pin, the action installs the newest mise, and mise
  2026.10.19 broke CI by rejecting the `exe` tool option. Locked mode makes CI
  installs read only `mise.lock`, so a job never re-resolves or rewrites it.
  Avoid `MISE_*` and `TREEBOOT_*` names for such workflow variables; mise and
  treeboot read those prefixes.
- Every `mise.lock` tool, including task-scoped ones, must resolve on all
  lockfile platforms. A full `mise lock`, and the lock pass mise runs after a
  fresh install outside locked mode, re-resolve every tool for every platform
  and fail on the first missing asset. Restrict a tool whose releases lack some
  platforms with the `os` option, as `os=linux/x64` does for the `RustSec` and
  `cross` tools. The `msrv` task declares Rust 1.96.0 as a task-scoped tool so
  the MSRV toolchain is locked and works under `MISE_LOCKED`.
- Keep `ACTIONS_CACHE_SERVICE_V2` enabled with sccache's GitHub Actions backend.
  Without it, the v2 results URL accepts reads but every cache write fails while
  jobs remain green.
- Limit sccache write mode to one CI job per host/toolchain; duplicate consumers
  should be read-only because concurrent uploads race on identical cache
  objects.
- `mise run treeboot` is the repo-local bootstrap entrypoint. The released
  `treeboot` binary is a project-wide mise tool so it is available to direct
  commands and other tasks; the task runs the declarative `.treeboot.toml` setup
  contract.
- Coverage uses `cargo-llvm-cov` through `mise run coverage`; the first run may
  install `llvm-tools-preview` for the active Rust toolchain.
- Keep optional heavyweight tools task-scoped in `mise.toml`; GitHub Actions
  installs top-level mise tools in every job.
- Keep task-scoped GitHub release tools in `mise.lock` with artifact checksums.
  After changing one, verify that `mise lock` includes its task declaration.
  `mise lock` records a URL without a checksum for platform entries whose
  release predates GitHub asset digests, such as cross 0.2.5.
  `mise run harness:check` rejects those entries. Verify the archive hash and
  copy the checksum from the entry that shares the URL; later `mise lock` runs
  keep it.
- Give task-scoped Cargo tools concrete versions such as `0.22.2`; an `=0.22.2`
  requirement makes Mise warn that the semver range is unsupported.
- Leave `settings.lockfile_platforms` unset. Dev-tool artifact coverage is
  independent of the GitHub Actions hosts and release targets the project builds
  and tests.
- Pre-commit hooks are managed by Lefthook and installed by `mise run setup`.
- `mise.toml` manages `sccache` and sets `RUSTC_WRAPPER=sccache` so Cargo tasks
  use the project-managed compiler cache instead of relying on global shell
  setup.
- Rust toolchain version and components live in `rust-toolchain.toml` so Rustup
  and mise consume the same source. Mise exports that version through
  `RUSTUP_TOOLCHAIN`; CI install steps rely on it instead of duplicating the
  version in workflow YAML. Renovate updates the toolchain and runs
  `mise lock rust` in the same branch so locked installs remain usable.
- CI sets `MISE_RUSTUP_HOME` so `mise-action` caches the rustup toolchains and
  components declared by the project; cross-OS test jobs use a workspace-local
  path instead of the Ubuntu-only default.
- Runner-dependent contexts such as `github.workspace` are empty while matrix
  values are expanded. Compute workspace-derived paths in job or step
  expressions instead.
- CI test jobs install the configured Rust toolchain in one serial step before
  `mise run test`; the aggregate test task uses one Cargo invocation so shared
  test-profile compilation is not split across parallel package tasks.
- CI runs Rust linting on both Ubuntu and Windows so platform-gated code is
  checked with warnings denied.
- Release-please and Renovate must use the repo's `RELEASE_BOT_CLIENT_ID`
  variable and `RELEASE_BOT_PRIVATE_KEY` secret so automation-created commits
  and PRs trigger the expected follow-up workflows.
- Android release targets use the hosted runner's Android NDK clang linkers
  instead of `cross`; the cross Android images fail with Rust 1.96 due to
  missing `libunwind` during binary linking.
- Musl release smoke tests run the `cli` integration test under `cross` instead
  of forwarding `--version` through `cross run`. Cross 0.2.5 drops the binary
  arguments in this path, causing treeboot's default command to run against the
  image's unsupported Git 2.25.1.
- When validating multiple `cross` targets locally, give each target a distinct
  `CARGO_TARGET_DIR`. Reused host build scripts can require newer glibc than the
  Ubuntu 20.04 cross images provide.
- Android release asset names intentionally omit the Rust target triple's
  `linux` segment (`x86_64-android`, not `x86_64-linux-android`) so desktop
  Linux GitHub release installers such as mise do not pick Android archives.
- Release-please intentionally uses one root Rust release unit without the
  `cargo-workspace` plugin. The root `treeboot-workspace` package exists only so
  release-please can update the root manifest and all workspace member versions
  together while creating the single `vX.Y.Z` product tag. Keep
  `workspace.default-members` aligned with the real build/test packages so the
  inert root package does not replace the normal default Cargo task surface.
- For crates.io publishing, keep `treeboot`'s dependency on `treeboot-core` as
  both `path = "../treeboot-core"` and the matching registry `version`; Cargo
  rejects publishable packages with path-only normal dependencies. Member crates
  need crate-local READMEs or explicit readme metadata, otherwise Cargo packages
  them with `readme = false`. Keep the crate-local `LICENSE` copies in sync with
  the root `LICENSE` so published crate tarballs include the license text.
- crates.io Trusted Publishing is bound to `.github/workflows/release.yml` and
  the GitHub Actions `release` environment for `treeboot-spec`, `treeboot-core`,
  and `treeboot`. Keep the crates.io Trusted Publisher settings in sync if any
  package name changes.
- npm source workspaces are always private and use `0.0.0-development`. Publish
  only verified tarballs staged under the ignored `npm-dist/` boundary; never
  publish from a source workspace.
- All seven npm packages use the Cargo/tag version. The release publishes the
  six `@treeboot-rs` platform packages first and the unscoped `treeboot` facade
  last. Existing versions may be skipped only when npm registry integrity
  matches the staged tarball.
- npm Trusted Publishing is bound to `.github/workflows/release.yml` and the
  GitHub Actions `release` environment for all seven packages. Do not add an
  `NPM_TOKEN`. Update every npm and crates.io relationship if the workflow file
  or environment changes.
- Bun is mise-managed, while TypeScript, Oxfmt, Oxlint, and their type packages
  are Bun dev dependencies locked in `bun.lock`. Keep the existing mise task
  names as the repository entrypoints.
