# Dependency Intake

Use dependencies when they simplify real behavior or reduce risk. Avoid adding
dependencies for small wrappers around the standard library.

## Current Choices

- `clap` belongs in the `treeboot` CLI crate for argument parsing.
- `indicatif` belongs in the `treeboot` CLI crate for interactive file operation
  progress. Keep progress rendering out of `treeboot-core`; core should emit
  structured output events instead.
- `console` belongs in the `treeboot` CLI crate when progress rendering needs
  terminal width or Unicode-aware text measurement. Keep terminal-specific
  formatting helpers out of `treeboot-core`.
- `thiserror` belongs in `treeboot-core` for public typed errors.
- `dunce` belongs in `treeboot-core` for path canonicalization. It wraps
  `std::fs::canonicalize` but strips Windows `\\?\` verbatim prefixes when the
  path can be represented safely in conventional form. Use the repo-local path
  helpers rather than calling it directly so output, environment variables, and
  boundary checks compare paths consistently across platforms.
- `serde` and `toml` belong in `treeboot-core` for declarative config parsing
  and normalized model serialization.
- `sha2` belongs in `treeboot-core` for the versioned `TREEBOOT_WORKTREE_ID`
  SHA-256 contract. A stable cross-implementation identifier cannot use Rust's
  non-contractual `DefaultHasher`; the small lowercase Crockford base32 encoder
  remains dependency-free.
- `ignore` belongs in `treeboot-core` for operation-local gitignore-style path
  matching. Use `ignore::gitignore::GitignoreBuilder` with explicit `add_line`
  patterns only; do not load ambient `.gitignore`, `.ignore`, `.rgignore`, Git
  exclude, or global ignore files for treeboot file operations.
- `winapi-util` belongs in `treeboot-core`, on Windows only, to read a file's
  volume serial number and file index. `file_identity.rs` needs them to tell
  file system entries apart, the standard library's accessors are unstable, and
  the workspace forbids `unsafe`. `ignore` already pulls the crate in on
  Windows.
- `serde_json` belongs in the `treeboot` CLI crate for
  `treeboot config --format json` and other JSON report rendering.
- `yaml_serde` belongs in the `treeboot` CLI crate for YAML report rendering. It
  is the maintained YAML organization fork of the deprecated `serde_yaml` crate.
- `schemars` and `serde_json` are dev-dependencies in `treeboot-core` for the
  JSON Schema generator example.
- `assert_cmd`, `predicates`, and `tempfile` support CLI integration tests.
- `proptest` is a dev-dependency in `treeboot-core` for the file operation
  property tests. It generates random file trees and shrinks a failing case to a
  small one. Only its `std` feature is enabled, which seeds random runs, reads
  the `PROPTEST_*` variables, and catches panics. Its default features would add
  process forking and timeouts that the tests do not use.
- `nix` gives `treeboot-spec`'s local runner a safe Unix process-group signal
  API, so invocation timeouts terminate descendants without calling an external
  `kill` executable.
- `process-wrap` gives `treeboot-spec`'s local runner a Windows Job Object child
  handle. Its `JobObject` wrapper suspends the candidate until assignment, then
  terminates the complete job on timeout even if the candidate's leader has
  already exited. Since process-wrap 11, its `try_wait` and `wait` report
  completion only after every process in the job has exited, so a Windows
  invocation stays running while descendants outlive the leader, until they exit
  or its deadline passes.
- `markdown` belongs in `tools/release-helper` so release-note extraction can
  identify changelog sections structurally while preserving source Markdown.
- `zip` belongs in `tools/release-helper` so Windows release archives do not
  depend on Python or platform-specific zip tools in CI.
- `cargo-llvm-cov` is a task-scoped mise development tool, not a Cargo
  dependency.
- `cargo-audit` is a task-scoped mise development tool used to reject known
  RustSec vulnerabilities in `Cargo.lock`. Local validation uses the portable
  `cargo:` backend, while GitHub Actions downloads the upstream release through
  the checksum-locked `github:` backend.
- `cross` is a task-scoped mise release tool. Release jobs download its upstream
  binary through the checksum-locked `github:` backend instead of a separate
  installer action.
- `arbitre` is the mise-managed GitHub Actions workflow linter. It is the
  maintained successor to `actionlint` and was called `jactionlint` before v3.
  `mise.toml` names the `github:jdx/arbitre` backend directly because the mise
  release that `CI_MISE_VERSION` pins does not know the `arbitre` registry name.
  The lint task passes `--shellcheck shellcheck` because `arbitre` then fails
  when `shellcheck` is missing, instead of skipping `run:` script checks with
  only a note.
- Mise-managed tools use a 7-day `minimum_release_age` cooldown and checked-in
  `mise.lock` to avoid adopting freshly published binaries by default. Pinact
  applies the same cooldown to GitHub Actions, and Bun applies it to new npm
  package resolutions. CI pins the mise binary itself through the workflow-level
  `CI_MISE_VERSION`, which Renovate updates under the same cooldown, instead of
  letting `jdx/mise-action` pick the newest release.
- Renovate owns Rust toolchain updates so each `rust-toolchain.toml` change is
  paired with the corresponding `mise lock rust` refresh.
- Bun is the npm workspace package manager and development runtime. Mise owns
  the locked Bun executable; `bun.lock` owns JavaScript dependency resolutions.
  `package.json` `packageManager` records the same Bun version, and Renovate
  updates it together with the mise Bun pin.
- TypeScript 7 and `@types/node` 22 define the Node.js 22 facade contract.
  `@types/bun` types the Bun-only build and release scripts, which are not
  shipped to consumers.
- Oxfmt, Oxlint, and `oxlint-tsgolint` are Bun dev dependencies so one install
  provides npm formatting, linting, and type-aware lint support. Do not add
  separate mise-managed Oxc versions.

## Guidelines

- Keep `treeboot-core` free of CLI-only dependencies such as `clap`.
- Keep `anyhow` out of `treeboot-core`; public library errors should stay typed.
- Prefer `std::path::Path` and `PathBuf` unless path handling needs a stronger
  abstraction.
- Prefer the Git CLI over a Git library unless the spec requires behavior that
  the CLI cannot provide reliably.
- Add a dependency only when the reason is clear in the surrounding change.
- For urgent security or CI-maintenance updates that must bypass the mise
  cooldown, use the narrowest one-off override and call it out in the PR.
- Cargo has no release-age setting. After `cargo update`, check the publish date
  of each changed crate and use `cargo update -p <crate> --precise <version>` to
  hold back versions published inside the 7-day cooldown.
- Refresh `@types/node` by raising its range, running `bun install`, and then
  restoring the `^22.0.0` range. With Bun 1.4, `bun update @types/node` resolves
  the `*` requirement in `bun-types` to the newest major and nests a second
  `@types/node` in `bun.lock` without failing the type check.

## Review Checklist

Before adding a new dependency:

```sh
cargo tree -p treeboot
cargo tree -p treeboot-core
mise run check
```

Check whether the dependency:

- belongs in the CLI crate, core crate, dev-dependencies, or mise tools
- affects MSRV
- pulls in surprising transitive dependencies
- duplicates an existing dependency or standard-library capability
- changes public API commitments for `treeboot-core`
