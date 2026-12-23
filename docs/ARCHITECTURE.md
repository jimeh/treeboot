# treeboot Implementation Architecture

`treeboot` is a Rust CLI and public core library for bootstrapping Git worktrees
and running explicit pre-removal teardown commands from a repo-local contract.
The binary crate owns argument parsing, teardown confirmation, and presentation;
the core crate owns discovery, normalization, validation, planning, and
execution.

**Tags:** CLI adapter, Public core library, Validated action plans, Structured
output, Git worktree anchored

## Workspace boundary: Crates And Responsibilities

The workspace has a thin binary crate, one reusable implementation library, and
one implementation-independent conformance crate. Keep product behavior in core
unless it is purely CLI presentation.

The high-level system map shows CLI arguments flowing into treeboot-core APIs.
Core modules call Git, filesystem, and shell process boundaries, then emit
output events.

```mermaid
flowchart LR
  CLI["crates/treeboot<br/>clap commands<br/>text/JSON/YAML output<br/>stdout/stderr reporting<br/>exit-code mapping"]
  API["treeboot_core public API<br/>plan / run / run_detailed<br/>prepare_teardown / execute_teardown<br/>inspect_* / check / diagnose<br/>init / run_file_operation<br/>Worktree / Config / plans<br/>OutputEvent / Reporter"]
  GIT["Git boundary<br/>native path bytes<br/>NUL-delimited worktree list<br/>origin/HEAD"]
  FS["Filesystem boundary<br/>copy / symlink / sync<br/>read config<br/>write init files"]
  PROC["Process boundary<br/>configured commands"]
  OUT["Structured output<br/>OutputEvent values<br/>Reporter trait<br/>CLI text presentation"]
  SPEC["treeboot-spec<br/>canonical spec and schema<br/>black-box conformance suite<br/>local and custom runners"]

  CLI --> API
  API -.-> GIT
  API -.-> FS
  API -.-> PROC
  API --> OUT
  OUT --> CLI
  SPEC -.-> CLI
```

_Core owns behavior and side effects. The CLI converts arguments into core
option structs and prints core output events._

### `treeboot` binary crate

- Defines `clap` commands and value enums.
- Converts CLI structs into core option structs.
- Prints durable `OutputEvent::message()` lines to stdout and handles
  structured-only lifecycle events for interactive file-operation progress.
- Renders inspection reports as text, JSON, or YAML.
- Prints errors to stderr and maps exit codes.
- Detects terminal stdin and owns teardown prompt I/O and refusal errors.
- Generates shell completion registration scripts.

### `treeboot-core` library crate

- Discovers Git worktree context and repo root source.
- Discovers config files.
- Parses and normalizes declarative TOML config.
- Builds separate validated bootstrap `ActionPlan` and command-only
  `TeardownPlan` values.
- Plans declarative bootstrap through a shared prepared-group boundary used by
  `plan`, dry-run, and execution reports.
- Executes bootstrap plans through `Executor` and both command phases through
  one shared command runtime.
- Prepares immutable teardown plans without reading stdin or deciding approval.
- Exposes command-shaped facades for view-only inspection and validation.
- Embeds generated schema and spec-version assets for installed binaries.
- Provides typed errors and structured output events.

### `treeboot-spec` conformance crate

- Owns the canonical language-agnostic specification and JSON Schema.
- Publishes stable case metadata, serializable reports, and embedded asset
  accessors.
- Separates functional compatibility from exact specification identity through
  explicit full and functional profiles. The official implementation always runs
  the full profile.
- Runs the same private black-box case bodies through a local process runner or
  a caller-provided `Runner` adapter.
- Emits synchronous, presentation-neutral suite and case progress events. The
  CLI turns them into a single terminal progress line without changing JSON
  reports.
- Bounds the CLI's best-effort candidate metadata probe by time and retained
  bytes. Local runner capture limits keep draining both process pipes and report
  excess output as a typed runner error.
- Completes a local invocation once the candidate has exited, any piped stdin
  writer has finished, and both output readers have reached end of file. The
  candidate has exited when its process-group leader exits on Unix, and when
  every process in its Job Object exits on Windows. On timeout, the runner kills
  the Unix process group or terminates the Windows job.
- Reports candidate assertion failures as failed cases, fixture subprocess
  failures as infrastructure errors prefixed with `fixture setup failed:`, and
  bounded process overruns as timed-out cases.
- Ships the `treeboot-spec` CLI for listing cases, printing canonical assets,
  and testing any candidate command without depending on `treeboot` or
  `treeboot-core`.

### npm distribution workspace

The private Bun workspace under `npm/` adapts the released CLI executable for
Node.js consumers. It does not bind to or reimplement `treeboot-core`.

- `npm/treeboot` owns the TypeScript resolver, process wrappers, and Node CLI
  shim. Bun builds ESM, CommonJS, and declarations for Node.js 22 or newer.
- `npm/platforms/*` contains private source manifests for six public binary
  packages. Their release contents come from the canonical raw executable assets
  produced by the Rust release helper.
- `npm/scripts/package-release.ts` copies built JavaScript and executables into
  isolated staging directories, stamps one release version, packs seven
  tarballs, and writes their SHA-512 integrity manifest.
- `npm/scripts/verify-package.ts` enforces package metadata, file allowlists,
  modes, and synchronized optional dependencies before publication.
- `npm/scripts/publish-packages.ts` publishes platforms before the facade and
  makes release reruns conditional on exact registry integrity.

Source manifests stay private at `0.0.0-development`; release automation never
publishes a workspace directory. `npm-dist/` is an ignored build boundary and
the workflow artifact is the only input to the npm publish step.

```mermaid
flowchart LR
  RUST["Rust target builds"] --> RAW["Canonical raw executables"]
  TS["TypeScript facade build"] --> STAGE["Isolated npm staging"]
  RAW --> STAGE
  STAGE --> VERIFY["Seven verified tarballs<br/>SHA-512 manifest"]
  VERIFY --> PLATFORMS["Six @treeboot-rs packages"]
  PLATFORMS --> FACADE["treeboot facade last"]
```

## Entry points: Command Surface

Most commands map to a small public core API. The default `treeboot` invocation
is an alias for `treeboot run`. The core API has two layers: command-shaped
facade functions for full treeboot behavior, and composable primitives for
callers that want to discover a `Worktree`, load a `LoadedConfig`, build an
`ActionPlan`, and execute it themselves.

| CLI command                        | Core API                                                                                                 | Primary modules                                                                                         | Side effects                                                                                                         |
| ---------------------------------- | -------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------- |
| `treeboot`, `treeboot run`         | `run(RunOptions, Reporter)`; `run_detailed(...)` for structured reports                                  | `run`, `plan`, `runtime`, `context`, `discovery`, `config`, `validation`, `file_operations`, `commands` | May apply file operations and run configured bootstrap commands.                                                     |
| `treeboot plan`                    | `plan(PlanOptions, Reporter)`                                                                            | `plan`, `runtime`, `context`, `discovery`, `config`, `validation`, `file_operations`, `commands`        | View-only. Reports the current file decisions and configured commands without applying or spawning them.             |
| `treeboot teardown`                | `prepare_teardown(TeardownOptions, Reporter)` then `execute_teardown(...)`                               | `teardown`, `context`, `discovery`, `config`, `validation`, `commands`, `output`                        | Preparation is side-effect-free except reporting; execution may run teardown commands, but never removes a worktree. |
| `treeboot status`, `info`          | `inspect_status(StatusOptions)`; `inspect_status_snapshot(StatusOptions)` for serializable callers       | `status`, `context`, `discovery`, `config`                                                              | View-only. Reports worktree, root, and config discovery without parsing config.                                      |
| `treeboot version`                 | `treeboot_version_info()`, `version_info(...)`                                                           | `metadata`                                                                                              | View-only. Reports package and implemented spec versions.                                                            |
| `treeboot copy`, `symlink`, `sync` | `run_file_operation(FileOperationOptions, Reporter)`                                                     | `manual`, `runtime`, `context`, `config`, `validation`, `executor`, `file_operations`                   | Applies one manual file-operation batch. Skips configured actions, but loads config policy when present.             |
| `treeboot config`                  | `inspect_config(ConfigOptions)`                                                                          | `config`, `runtime`, `context`, `validation`                                                            | View-only. Prints normalized config and phase-labelled validation warnings.                                          |
| `treeboot check`                   | `check(CheckOptions)`                                                                                    | `check`, `runtime`, `context`, `discovery`, `config`, `validation`                                      | View-only. Validates bootstrap and teardown phases without applying effects.                                         |
| `treeboot init`                    | `init(InitOptions, Reporter)`                                                                            | `init`, `context`, `output`                                                                             | Writes a starter config.                                                                                             |
| `treeboot schema`                  | `config_schema_json()`                                                                                   | `metadata`                                                                                              | View-only unless `--output` is used. Prints or writes the bundled config schema.                                     |
| `treeboot doctor`                  | `diagnose(DoctorOptions)`                                                                                | `doctor`, `runtime`, `context`, `discovery`, `config`, `validation`                                     | View-only. Reports diagnostic statuses for discovery and validation, including strict diagnostics when requested.    |
| `treeboot env`                     | `inspect_env(EnvOptions)`                                                                                | `env`, `context`, `config`, `worktree_id`                                                               | View-only. Loads config to report the effective child environment passed to configured commands.                     |
| `treeboot worktree id/slug`        | `inspect_worktree_id(WorktreeIdentityOptions)`, `inspect_worktree_slug(...)`                             | `worktree`, `git`, `env`, `context`, `config`, `worktree_id`                                            | View-only. Derives one config-aware identity from implicit Git context or an exact explicit target.                  |
| `treeboot worktree path/list`      | `inspect_worktree_path(WorktreeInspectionOptions)`, `inspect_worktree_list(...)`                         | `worktree`, `git`, `env`, `context`, `config`, `worktree_id`                                            | View-only. Resolves candidate-local IDs, slugs, and canonical paths without changing Git metadata.                   |
| `treeboot completions`             | CLI-owned completion registration; `file_operation_source_candidates(...)` for dynamic source completion | `main.rs`, `commands/completions.rs`, `manual`                                                          | Prints shell registration. Dynamic source candidates delegate to core.                                               |

## Anchors: Runtime Context

Almost every core flow starts by resolving the Git worktree, root source
checkout, default branch, and treeboot-owned environment.

The worktree resolution graph shows how `cwd`, an optional root override,
environment aliases, and Git worktree queries build a `Worktree`.

```mermaid
flowchart LR
  OPT["RunOptions<br/>cwd<br/>root override"]
  ENV["Environment<br/>TREEBOOT_ROOT_PATH<br/>compat aliases"]
  RES["context::resolve<br/>normalize current + main worktrees<br/>discover root source<br/>build default environment map"]
  GIT["Git queries<br/>rev-parse --show-toplevel<br/>worktree list --porcelain -z<br/>origin/HEAD"]
  WT["Worktree<br/>root_path / worktree_path<br/>private main-worktree identity<br/>default_branch / environment"]

  OPT --> RES
  ENV --> RES
  RES --> GIT
  RES --> WT
```

_Root source precedence is explicit `--root`, then treeboot-compatible
environment aliases, then Git's main worktree. Git's actual main-worktree
identity is always discovered independently so source-root overrides cannot
change root-target classification._

`git.rs` keeps Git-discovered filesystem paths in platform-native form. On Unix,
path output remains raw bytes through parsing and conversion; only branch names
and diagnostic stderr use ergonomic lossy text conversion. Every worktree record
uses Git's NUL-delimited porcelain format so quoting, embedded newlines, unknown
fields, non-UTF-8 Unix paths, and bare records remain unambiguous.
Repository-wide inspection canonicalizes existing non-bare candidates, loads
each candidate's config through the same effective-context path as `env`, skips
stale not-found paths, and collects the complete report before CLI rendering.

### Source root

File operation sources are anchored to `root_path`, normally Git's main worktree
or an explicit override.

### Target worktree

File operation targets and command working directories are anchored to
`worktree_path`. `Worktree::is_root()` is the single root-checkout predicate
used by run, manual operations, check, doctor, and teardown. It compares the
target with Git's actual main-worktree identity, not the overridable source
root. Teardown rejects a root target in core preparation; inspection commands
retain their existing strict/non-strict root behavior.

### Environment aliases and identity

Configured commands receive treeboot variables plus compatibility aliases for
Codex, Conductor, and Superset flows. Context discovery derives both
`TREEBOOT_WORKTREE_ID` and `TREEBOOT_WORKTREE_SLUG` from the same normalized
exact target path. That path alone supplies the ID hash input and is never
replaced during explicit-target inspection. Git main-worktree data may supply
only a basename fallback for the slug's readable portion. After config
normalization, manifest plan constructors replace both entries from validated
`WorktreeIdConfig` and `WorktreeSlugConfig` values before command validation.
This keeps owned variable protection and the executed environment correct for
high-level flows and public `Worktree::from_parts` callers alike.

Single-target inspection uses `WorktreeIdentityOptions`. With no explicit path,
it follows the normal config-aware Git context. With a path, `worktree.rs`
normalizes that exact target, builds a synthetic non-Git context whose source
and target roots are the target itself, and optionally asks Git from the target
or nearest existing directory ancestor only for the main-worktree basename
fallback. Checked path resolution rejects ambiguous Windows-relative forms, and
filesystem metadata distinguishes nonexistent targets from dangling symlinks.
Repository inventory and reverse lookup remain separate behind
`WorktreeInspectionOptions`, preventing explicit-target inputs from leaking into
candidate scans.

## Primary orchestration: Plan and run flow

Plan and run first check for root-checkout no-op behavior, then discover config
before preparing file and command work. The prepared concrete groups produce the
public `BootstrapReport` and are either previewed or applied immediately.

```mermaid
flowchart TD
  CLI["CLI dispatch<br/>PlanOptions / RunOptions"] --> CTX["Resolve context<br/>context::resolve"]
  CTX --> ROOT{"Root checkout?<br/>Git main == worktree"}
  ROOT -->|no| CONFIG["Discover config<br/>requested or default path<br/>load TOML"]
  ROOT -->|yes| DONE["Report RootWorktreeDetected<br/>exit 0, or error under pre-config strict"]
  CONFIG --> PLAN["Plan config<br/>ActionPlan"]
  PLAN --> PREPARE["Prepare every file group<br/>cross-operation warnings<br/>BootstrapReport"]
  PREPARE --> MODE{"Plan, dry-run,<br/>or execute?"}
  MODE -->|plan / dry-run| PREVIEW["Report files and commands<br/>no effects"]
  MODE -->|execute| FILES["Apply prepared files<br/>copy / symlink / sync"]
  FILES --> CMDS["Run commands<br/>unless --skip-commands"]
```

_The root-checkout branch reports `RootWorktreeDetected` and only becomes an
error when pre-config strict mode is active._

## Teardown orchestration: Prepare, Confirm, Execute

Teardown separates reusable core preparation and execution from binary-owned
approval. Preparation discovers and validates once; execution consumes the
approved immutable plan without rereading config.

```mermaid
flowchart TD
  CLI["CLI dispatch<br/>TeardownOptions"] --> PREP["prepare_teardown<br/>resolve target + discover config"]
  PREP --> ROOT{"Root checkout?"}
  ROOT -->|yes| ERROR["Typed root-teardown error"]
  ROOT -->|no| LOAD["Load + normalize whole config"]
  LOAD --> PLAN["Build TeardownPlan<br/>teardown commands only"]
  PLAN --> ACTION{"TeardownAction"}
  ACTION -->|MissingConfig| NO_CONFIG["Report no config<br/>exit 0"]
  ACTION -->|NoCommands| NO_COMMANDS["Report no commands<br/>exit 0"]
  ACTION -->|Ready| CLI_APPROVAL["CLI: dry-run, --yes,<br/>or terminal prompt"]
  CLI_APPROVAL -->|declined/error| REFUSE["CLI-local error<br/>run nothing"]
  CLI_APPROVAL -->|approved/dry-run| EXECUTE["execute_teardown<br/>shared command runtime"]
```

_Core preparation emits discovery/no-op events. The binary alone detects a
terminal and reads confirmation. Core execution emits command lifecycle events
and never removes the worktree._

`PreparedTeardown` exposes the resolved context, `TeardownAction`, and a ready
plan when present. `TeardownAction` distinguishes `MissingConfig`, `NoCommands`,
and `Ready(Box<TeardownPlan>)`. `execute_teardown` accepts only a
`TeardownPlan`, so callers cannot accidentally execute a no-op preparation
result.

## Normalized data: Config And Manual Pipelines

Declarative config and manual file commands converge before file effects. Config
also carries separate bootstrap and teardown command collections.

The data model pipeline normalizes raw TOML and CLI options into `FileOperation`
and `CommandOperation` values. Validation builds the relevant phase plan;
`Executor` or teardown execution then emits `OutputEvent`.

```mermaid
flowchart LR
  TOML["Raw TOML<br/>RawConfig<br/>spanned entries"]
  CLI["Manual CLI args<br/>FileOperationOptions<br/>root source completion"]
  MODEL["Normalized model<br/>Config + ID/slug settings<br/>FileOperation<br/>CommandOperation"]
  VALID["Validation<br/>ActionPlan / TeardownPlan<br/>PlannedFileOperation<br/>PlannedCommands"]
  FILES["Files<br/>FileAction"]
  CMDS["Commands<br/>Command"]

  TOML --> MODEL
  CLI --> MODEL
  MODEL --> VALID
  VALID --> FILES
  VALID --> CMDS
```

_The normalized model is intentionally separate from the validated plan.
Parsing/defaulting happens before path-boundary validation._

### Declarative config path

1. `Config::discover_path` finds or validates a config path.
2. `Config::load_discovered` returns a `LoadedConfig`.
3. `Config::parse` parses raw TOML internally and returns normalized `Config`
   plus source spans.
4. `ActionPlan::from_manifest` validates top-level `default_ignore` as its own
   pattern list, then files and bootstrap commands. The `default_ignore` check
   runs even when the config has no copy or sync operation.
5. `TeardownPlan::from_manifest` independently validates teardown commands and
   does not check `default_ignore`.

Both plans embed the same private `PlannedCommands` representation produced by
one command planner. `ActionPlan`, `TeardownPlan`, and planned operation entries
keep their fields private. External callers inspect validated plans through
accessors instead of constructing or mutating planned work directly.

Whole-config TOML parsing and normalized `Config` construction happen before
either semantic plan. Syntax, declaration-shape, unknown-field, and
normalization failures are shared fatal errors. Once `Config` exists, bootstrap
and teardown semantic planning are independent. One complete-config phase
validator evaluates both outcomes for `check`, `doctor`, and `config`, which
prevents each inspection path from duplicating aggregation, labels, or
precedence.

### Manual file path

1. CLI converts subcommand args to `FileOperationOptions`.
2. Config is loaded for top-level runtime policy when present. For copy and
   sync, its `default_ignore` is validated as its own pattern list with the
   config path, then prepended to the `--ignore` patterns. Symlink does not
   compile or validate its patterns, but whole-config parsing and normalization
   still reject a malformed `default_ignore` value.
3. `FileOperation::from_manual_options` validates operation-specific options,
   and sources and target prefix become `FileOperation`s.
4. `ActionPlan::from_file_operations` validates files.
5. `Executor::execute_files` applies or dry-runs effects.

Config declarations, manual options, and public operation-specific constructors
share one internal normalized file-operation builder. Each frontend supplies its
own defaults and error attribution, then common path resolution, operation
setting validation, and final assembly produce the `FileOperation`.

### Pattern list errors

`PathIgnoreRules::new` and `PathIncludeRules::new` compile a whole pattern list
and return a crate-private `PatternListError` tagged with the failing entry as
written. Each entry is scanned and added to the gitignore builder before the
next one, so the first entry in list order that the scanner or the glob
compiler's per-line parse rejects is reported as `InvalidEntry`. When every
entry passes those checks but the final build fails, for example because one
entry's brace expansions or the combined list exceed the regex size limit,
`path_filter.rs` binary-searches prefixes of whole entries and reports
`BuildFailed` at the first entry whose addition makes the list fail. The search
only runs on that failure path. `path_filter.rs` never learns which list it
compiled: `validation.rs` names `default_ignore`, `ignore`, `include`,
`--ignore`, or `--include` from the plan origin and adds the operation summary,
and `file_planning.rs` does the same at execution time. Include entries that are
not effective positive patterns (blank, `!` negation, `#` comment) are
`IncludePatternIssue`s whose messages take the list labels from the same
boundary: config parsing and the public `FileOperation` builders say `include`
and `ignore`, while manual option validation says `--include` and `--ignore`.
Because `default_ignore` is validated first as its own list, errors in an
operation's merged ignore list from parsed configs or the CLI land on an
operation-local entry.

## Core internals: Module Dependency Graph

The public API is re-exported from `lib.rs`; most implementation modules remain
private or crate-private.

The `treeboot-core` module graph shows public modules calling context and
discovery. Config feeds validation, and validated plans flow through the
executor before file operations and commands run.

```mermaid
flowchart LR
  RUN["run.rs<br/>orchestrator"]
  PLAN["plan.rs<br/>shared bootstrap preparation<br/>public reports"]
  TEARDOWN["teardown.rs<br/>prepare + execute"]
  STATUS["status.rs<br/>discovery reports"]
  CHECK["check.rs<br/>side-effect-free validation"]
  DOCTOR["doctor.rs<br/>diagnostics"]
  ENV["env.rs<br/>child environment"]
  WORKTREE["worktree.rs<br/>ID/slug/path/list inspection"]
  ID["worktree_id.rs<br/>path recognizers<br/>sanitization + SHA-256<br/>Crockford encoding"]
  MANUAL["manual.rs<br/>manual files"]
  CONFIG["config.rs<br/>parse + normalize"]
  RUNTIME["runtime.rs<br/>policy precedence"]
  INIT["init.rs<br/>starter config"]
  META["metadata.rs<br/>version + schema"]
  CONTEXT["context.rs<br/>Worktree"]
  DISC["discovery.rs<br/>config paths"]
  GIT["git.rs<br/>Git wrapper"]
  FILTER["path_filter.rs<br/>copy/sync include and<br/>ignore path rules"]
  EXEC["executor.rs<br/>plan execution"]
  VALID["validation.rs<br/>phase plans<br/>boundary checks"]
  FILE_ACTIONS["file_actions.rs<br/>FileAction groups"]
  FILE_OPS["file_operations.rs<br/>file operation facade"]
  FILE_PLANNING["file_planning.rs<br/>file planning"]
  FILE_EXECUTION["file_execution.rs<br/>file action execution"]
  TARGET_NAMES["target_names.rs<br/>target spellings"]
  FILE_IDENTITY["file_identity.rs<br/>file identity"]
  FILE_SYSTEM["file_system.rs<br/>filesystem helpers"]
  CMDS["commands.rs<br/>processes"]
  OUT["output.rs<br/>events"]

  RUN --> CONTEXT
  RUN --> PLAN
  PLAN --> CONTEXT
  PLAN --> RUNTIME
  PLAN --> DISC
  PLAN --> CONFIG
  PLAN --> VALID
  PLAN --> FILE_OPS
  PLAN --> CMDS
  RUN --> RUNTIME
  RUN --> DISC
  TEARDOWN --> CONTEXT
  TEARDOWN --> CONFIG
  TEARDOWN --> VALID
  TEARDOWN --> CMDS
  TEARDOWN -.-> OUT
  STATUS --> CONTEXT
  STATUS --> DISC
  CHECK --> CONTEXT
  CHECK --> RUNTIME
  CHECK --> DISC
  DOCTOR --> RUNTIME
  DOCTOR --> CONTEXT
  DOCTOR --> DISC
  DOCTOR --> CHECK
  ENV --> CONTEXT
  ENV --> CONFIG
  WORKTREE --> ENV
  WORKTREE --> GIT
  CONTEXT --> ID
  VALID --> ID
  MANUAL --> CONTEXT
  MANUAL --> RUNTIME
  CONFIG --> CONTEXT
  CONFIG -.-> RUNTIME
  CONTEXT -.-> VALID
  DISC -.-> VALID
  GIT -.-> VALID
  CONFIG --> VALID
  MANUAL --> VALID
  VALID --> FILTER
  FILE_OPS --> FILE_ACTIONS
  FILE_OPS --> FILE_PLANNING
  FILE_OPS --> FILE_EXECUTION
  FILE_PLANNING --> FILE_ACTIONS
  FILE_PLANNING --> FILE_SYSTEM
  FILE_PLANNING --> FILTER
  FILE_PLANNING --> TARGET_NAMES
  TARGET_NAMES --> FILTER
  TARGET_NAMES --> FILE_SYSTEM
  TARGET_NAMES --> FILE_IDENTITY
  FILE_SYSTEM --> FILE_IDENTITY
  FILE_EXECUTION --> FILE_ACTIONS
  FILE_EXECUTION --> FILE_SYSTEM
  VALID --> EXEC
  EXEC --> FILE_OPS
  EXEC --> CMDS
  INIT -.-> OUT
  FILE_OPS -.-> OUT
  CMDS -.-> OUT
```

_`plan.rs` owns shared bootstrap preparation and report projection. `run.rs`
selects preview or execution after that boundary. Manual file commands load
top-level config policy when present, skip configured commands, and reuse
validation and file-operation execution._

| Module               | Owns                                                                                                                                                                                                                                                     | Does not own                                                                                                 |
| -------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------ |
| `check.rs`           | Side-effect-free complete-config phase validation.                                                                                                                                                                                                       | User-facing output formatting or execution.                                                                  |
| `context.rs`         | Git-derived root/worktree/default branch and env aliases.                                                                                                                                                                                                | Config parsing or side effects.                                                                              |
| `config.rs`          | TOML parsing, defaulting, normalized config data.                                                                                                                                                                                                        | Boundary validation or execution.                                                                            |
| `doctor.rs`          | Diagnostic aggregation across discovery and validation.                                                                                                                                                                                                  | Fixing problems or applying effects.                                                                         |
| `env.rs`             | Config-aware effective child environment inspection.                                                                                                                                                                                                     | File operations, command execution, or identity algorithms.                                                  |
| `plan.rs`            | Shared bootstrap discovery, validation, concrete file-action preparation, report projection, and structured-output path preflight.                                                                                                                       | Choosing CLI output modes or mutating the filesystem.                                                        |
| `run.rs`             | Bootstrap preview/execution dispatch and compatibility projection to `RunReport`.                                                                                                                                                                        | Discovery, validation, concrete file planning, or CLI presentation.                                          |
| `worktree.rs`        | Exact-target ID/slug inspection, candidate-local repository inventory ordering, stale filtering, and exact ID reverse lookup.                                                                                                                            | Git mutation, config parsing details, or CLI presentation.                                                   |
| `executor.rs`        | Sequencing validated bootstrap file and command execution.                                                                                                                                                                                               | Teardown dispatch, validation, or CLI policy.                                                                |
| `file_actions.rs`    | Concrete file action model, grouped operation actions, summary construction, and cross-action symlink warnings.                                                                                                                                          | Filesystem traversal or mutation.                                                                            |
| `file_operations.rs` | Operation-level preparation/execution facade, prepared-group ownership, apply options/report types, lifecycle events, and compatibility application sequencing.                                                                                          | Concrete planning decisions, action mutation details, or low-level filesystem helper implementation.         |
| `file_planning.rs`   | Planning concrete filesystem actions from validated file operations.                                                                                                                                                                                     | Config semantics, CLI argument validation, action summary modeling, output lifecycle, or mutation execution. |
| `file_execution.rs`  | Executing planned file-action groups and emitting compact/verbose file-operation output events.                                                                                                                                                          | Planning filesystem actions or low-level filesystem helper implementation.                                   |
| `file_system.rs`     | Low-level filesystem inspection, comparison, metadata, writable-parent, symlink, delete helpers, creation (`file_system/creation.rs`) and replacement (`file_system/replacement.rs`) of entries, and permission-denied ownership warnings.               | File-operation policy, action grouping, or output lifecycle.                                                 |
| `target_names.rs`    | Finding the names existing target entries have when a source name reaches them under another spelling, by file identity, and judging target spellings with the ignore rules.                                                                             | Pattern matching, traversal, include rules, or choosing actions.                                             |
| `file_identity.rs`   | Identifying a file system entry by path or by open handle, whatever name reaches it.                                                                                                                                                                     | Deciding what a match or mismatch means.                                                                     |
| `path_filter.rs`     | Compiling and matching copy/sync include and ignore path rules, expanding brace groups, rejecting pattern syntax Git reads differently, attributing compile failures to the failing entry, include viability pruning, and include-oriented source scans. | Config parsing, validation policy, naming the list or operation in errors, or filesystem mutation.           |
| `runtime.rs`         | Environment/config/CLI runtime policy precedence and conversion to validation options.                                                                                                                                                                   | Config parsing, Git discovery, or side effects.                                                              |
| `validation.rs`      | Bootstrap and teardown plans, shared command planning, complete-config phase validation, `default_ignore` validation, pattern-list error labels, path and environment boundary checks, and plan warnings.                                                | Parsing or filesystem mutation.                                                                              |
| `worktree_id.rs`     | Stable path-derived compact ID and readable slug derivation: recognizers, sanitization, SHA-256, Crockford encoding, and truncation.                                                                                                                     | Config parsing, Git discovery, or CLI presentation.                                                          |
| `commands.rs`        | Shared sequential bootstrap/teardown command spawning, execution-time cwd boundary enforcement, phase event selection, and dry-run output.                                                                                                               | Parsing command config or deciding phase contents.                                                           |
| `teardown.rs`        | Reporter-aware teardown preparation, no-op actions, and execution of validated teardown plans.                                                                                                                                                           | Terminal confirmation, worktree removal, or bootstrap execution.                                             |
| `metadata.rs`        | Embedded config schema, spec version, and version metadata helpers.                                                                                                                                                                                      | Generating source files or reading runtime files.                                                            |
| `output.rs`          | Structured output events and message formatting.                                                                                                                                                                                                         | Choosing when events happen.                                                                                 |

## Filesystem effects: File Operation Engine

File execution is grouped by top-level validated file operation.
`file_operations.rs` is the operation-level facade: it emits planning lifecycle
events, asks `file_planning.rs` to plan every operation group, asks
`file_actions.rs` to add cross-action warnings, and returns one owned
`PreparedFileOperations` value. Planning, reporting, and execution consume the
same concrete groups; execution does not re-plan. `file_execution.rs` delegates
low-level mutation helpers, including ownership-preservation warnings, to
`file_system.rs`. Compact mode reports lifecycle events and one summary per
group; verbose mode reports the concrete action stream.

### Planning inside `file_planning.rs`

- Skips optional missing sources before filesystem traversal.
- Reads `copy` and `sync` sources from the entry path that `validation.rs`
  resolved and validated. `validation.rs` derives it from the declared source
  text and does not use `FileOperation::source_path` for these operations. The
  entry path keeps the context's root spelling and does not follow a source that
  is a link.
- Resolves `..` after a link through `paths::follow_links_before_parents`, for
  the declared source and for the text of preserved links. It asks the file
  system whether the lexical path leads to the same place, so no code depends on
  the platform's rule.
- Plans copy and sync through shared tree traversal.
- Applies include and ignore gates independently during traversal: non-included
  files are skipped, and non-included directories only receive target actions
  when their subtree contains an included entry, keyed on included descendants
  rather than emitted actions so drifted ancestor metadata still repairs.
- Prunes directories that cannot contain include matches through
  `path_filter.rs` viability checks; unanchored include patterns fall back to
  the conservative full walk.
- Passes each directory's ignored state down to its children, because
  `PathIgnoreRules::is_ignored` falls back to the parent's state when no pattern
  matches a path itself. The symlink validation walk in `validation.rs` and the
  include scan in `path_filter.rs` do the same.
- Judges each path below a directory source under two spellings: the source's
  names and, through `TargetNames` in `target_names.rs`, the names the existing
  target entries have. The path is ignored when either spelling is. Each
  spelling inherits from its own parent, so the combined verdict is never passed
  down. With equal spellings both verdicts are the same.
- `TargetNames` caches one listing per target directory and reads it only when a
  source name reaches an entry there. It compares file identities only for a
  name that is not listed, and fails with a conflict when no single listed name
  matches. It looks nothing up below a target that is not a real directory.
- Asks for the target spelling last, for entries that pass the source spelling
  and the include gate. The include scan does the same before a match counts, so
  a protected match creates or repairs no parent. Without a `!` rule, it also
  asks before it enters a directory that is not itself included. The scan for
  the zero-match include warning uses the source spelling only.
- Traverses ignored source directories only when a `!` rule could re-include
  something below them, and creates or repairs nothing for the directories
  themselves. Before planning the first in-scope child of an ignored directory,
  it checks that directory's target chain below the operation target for
  symlinks and non-directories.
- Plans symlink creation and replacement separately.
- Plans sync delete actions for target-only paths, giving each target directory
  exactly one owner so that no deletion is planned twice. The source walk starts
  a target walk in each source directory that is not ignored and whose target
  already exists, after planning its children and before repairing its metadata.
  That target walk descends into ignored directories when a `!` rule exists, and
  into directories without a source directory at the same path. It leaves
  directories that are not ignored and exist on both sides to the source walk.
- Pairs each source name with the target entry it reaches before looking for
  target-only paths, with or without ignore rules. The target walk therefore
  judges the same two spellings as the source walk, which keeps the single
  owner, and never deletes an entry that a source name reaches.
- Keeps delete planning include-unaware because validation rejects `include`
  with `delete = true`.
- Delegates grouped action summaries and cross-action warning aggregation to
  `file_actions.rs`.
- Delegates filesystem inspection and comparison helpers to `file_system.rs`.

### Applying actions

- `dry_run` emits would-apply events only.
- `force` controls supported replacements.
- `strict` converts some default skips into conflicts.
- Actual filesystem mutations happen through `file_execution.rs` after all
  actions plan, with low-level operations delegated to `file_system.rs`.
- Planning records whether each operation's source resolves inside the root.
  Execution holds a regular file recorded that way, or one spelled inside an
  absolute root, to the root again. It checks the source, opens it, and compares
  the identity of the open file with the checked one before it changes anything.
  Content and metadata then come from the open file, never from the path.
- `file_system/creation.rs` creates files that do not exist yet, directly at the
  target. It also has the step that fills a new file, for the target itself and
  for a staged replacement: ownership, content, times, and permissions, in that
  order and all through the open file. When that fails for a new target, it
  re-checks the ancestors of a target inside the worktree and compares the
  identity of the entry at the target with the open file before it deletes the
  entry. This happens before `with_writable_parent` restores the parent's
  permissions.
- `file_system/replacement.rs` replaces existing files and links for `copy`,
  `sync`, and `symlink`. It completes the new entry under an exclusively created
  random name in the target's directory, then renames it over the target. A drop
  guard tries to remove the staged entry unless it was published, before
  `with_writable_parent` restores the parent's permissions.
- A Windows rename cannot replace a read-only file or a directory link, or put a
  directory link over a file. In those cases the target first moves into a new
  directory with a random name, and moves back if the staged entry cannot take
  its place. Tests run this path on every platform with an injected rename.
- Concurrent runs do not share staged entries, because each is created
  exclusively. When they replace the same target, the last rename wins with a
  complete entry.
- Reporter failures become typed output errors.

```text
ActionPlan::files()
  -> file_operations::prepare_file_operations
  -> file_planning::plan_file_operation_group
  -> plan_operation
  -> FileAction::{CreateDirectory, CopyFile, CreateSymlink, RepairMetadata, Delete, Skip, Warning}
  -> grouped PlannedFileOperationActions
  -> PreparedFileOperations
  -> file_operations::execute_prepared_file_operations
  -> file_execution applies each prepared group and returns action counts and warnings
  -> report OutputEvent file-operation lifecycle events
  -> report_dry_run(action) or apply_action(action)
  -> compact OutputEvent::FileOperationFinished summary
     or verbose OutputEvent::{FileWouldApply, FileApplied, FileMetadataApplied, FileWarning, ...}
```

## Process effects: Command Runtime

Bootstrap and teardown commands run sequentially in declaration order through
one phase-agnostic runtime. Parallel work is intentionally delegated to
project-local task runners.

### Planning

`validation.rs` uses one command-slice planner for both phases. It resolves
command cwd to the worktree, rejects cwd escapes, prevents command env entries
from overriding treeboot-owned environment variables, and retains declaration
attribution. The resulting `PlannedCommands` also retains the canonical worktree
boundary established at planning time. `ActionPlan` and `TeardownPlan` each
embed this private shared representation.

### Execution

`commands.rs` freshly resolves each command cwd and the live worktree root after
file operations for bootstrap and immediately before every spawn in both phases.
It requires the live root to equal the planning-time boundary and then rejects a
live cwd escape. This prevents a renamed worktree path replaced by an outside
symlink from redefining both sides of the containment check. The runtime then
builds either a shell process (`sh -c` or `cmd /C`) or a direct program
invocation and runs it in sequence.

`Executor` remains the bootstrap file-plus-command orchestrator and delegates
its command phase to this runtime. `teardown.rs` calls the same runtime directly
for an approved `TeardownPlan`; there is no second executor or mixed plan.
Central phase-to-`OutputEvent` selection keeps process spawning, environment,
cwd, and failure control flow single-source.

### Failure policy

`allow_failure` turns cwd resolution, cwd boundary, spawn, or non-zero exit
failures into phase-specific warning output. Otherwise failures become typed
command errors and stop the phase.

## Presentation: Output And Errors

Core reports structured events and typed errors. The CLI decides how those
become stdout, stderr, and process status.

| Surface          | Type         | Role                                                                                                                                                                                                                                                                   |
| ---------------- | ------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `OutputEvent`    | Public enum  | Captures non-error user-visible events such as config detected, file applied, bootstrap/teardown command started, teardown no-op, and init created.                                                                                                                    |
| `Reporter`       | Public trait | Lets CLI and tests receive events without hard-coding stdout into the core implementation.                                                                                                                                                                             |
| `Error`          | Public enum  | Represents typed failure categories for Git, config, planning, file operations, commands, init, output, and environment.                                                                                                                                               |
| `StdoutReporter` | CLI adapter  | Prints durable `OutputEvent::message()` lines, manages structured file-operation lifecycle events as interactive progress when stdout and stderr are both terminals, and suppresses blank lifecycle messages from log output. Errors are printed separately by `main`. |

`OutputEvent::message()` is the durable text-log representation. Some
file-operation lifecycle events intentionally return an empty message because
they are structured presentation hooks for reporters rather than log lines. CLI
JSON and YAML reports serialize completely into memory before stdout is touched,
so an unrepresentable native path or other serialization failure cannot leave a
partial document. Worktree text rendering writes Unix path bytes directly;
structured path strings require UTF-8.

### Public enum evolution

Public enums that represent extensible failures, lifecycle events, discovery
states, or command outcomes are `#[non_exhaustive]`. Downstream callers must use
wildcard match arms for `Error`, `OutputEvent`, `RunAction`, `CheckAction`,
`TeardownAction`, `FileOperationAction` and `PlanWarning`. Closed-domain
vocabularies remain exhaustive when enumerating the complete set is useful API
behavior: `FileOperationKind`, `SyncCompare`, `SymlinkMode`, `MetadataField`,
`CommandKind`, `DiagnosticStatus`, `PlanOrigin`, and `PlannedFileStatus`.

### Public struct evolution

Public structs in the normalized config graph, the resolved `Worktree` context
carried by `LoadedConfig`, and worktree inspection inputs and reports are
`#[non_exhaustive]`:

- `EnvOptions`
- `LoadedConfig`
- `Worktree`
- `Config`
- `ConfigRuntimeOptions`
- `WorktreeIdConfig`
- `WorktreeSlugConfig`
- `WorktreeIdentityOptions`
- `WorktreeInspectionOptions`
- `WorktreeIdReport`
- `WorktreeSlugReport`
- `WorktreeEntry`
- `WorktreePathReport`
- `WorktreeListReport`
- `FileOperation`
- `CommandOperation`
- `SourceSpan`

Downstream callers may read public fields but must use `..` when destructuring.
Stable constructors preserve programmatic creation without exposing exhaustive
struct literals: `EnvOptions::default()`, `Config::default()`,
`Worktree::from_parts`, `SourceSpan::new`, shell/direct `CommandOperation`
constructors, and operation-specific `FileOperation` constructors. Config
parsing, manual file operations, and public file constructors converge on one
normalized operation builder.

This policy makes future additive fields source-compatible. Removing fields,
changing field types, or expanding intentionally closed config vocabulary enums
remains a deliberate compatibility decision. Other command input and report
structs outside this set are not covered by this migration.

This Rust API compatibility policy belongs to `treeboot-core`. It is recorded
here, in the crate README, and in rustdoc rather than the language-agnostic CLI
specification.

## Verification boundaries: Testing Architecture

Tests are split by behavior layer. Use core unit tests for pure helpers,
`treeboot-spec` for portable user-visible CLI behavior, and reference-only
integration tests for implementation details outside the portable contract.

### Core unit tests

- Config parsing and normalization.
- Bootstrap `ActionPlan`, `TeardownPlan`, and complete-config phase validation.
- File action planning and application.
- Shared command labels, phase events, live cwd checks, and failure policy.
- Non-exhaustive construction replacements and source policy.
- Output event formatting.
- Inspection report construction and metadata helpers.

### Reference-only CLI integration tests

- Clap command and flag structure, parser wording, and embedded version linkage.
- Direct completion-helper protocol behavior and candidate generation.
- Generated-script markers plus Bash and Zsh helper behavior specific to the
  reference scripts.
- Generated Rust schema-model structure that is not part of the portable JSON
  Schema contract.
- Output-error wording and diagnostic normalization choices that the portable
  specification intentionally leaves implementation-defined.

### CLI conformance suite

`treeboot-spec` owns all portable observable CLI tests together with the
canonical specification, schema, fixtures, and stable case registry. Its Rust
API and CLI run the same case functions against an arbitrary candidate base
command. The driver in the `treeboot` package runs that suite against
`CARGO_BIN_EXE_treeboot`, so the official binary must satisfy the same contract
available to independent implementations.

The functional profile selects behavior cases before execution and omits exact
specification-version and canonical-schema identity cases. The full profile adds
those exact cases. Execution is serial by default, while Rust API callers can
opt into bounded case-level concurrency. Both profiles preserve stable registry
order in reports. Observers receive the selected total before any case starts;
case events may interleave during concurrent runs but remain on the suite
thread. Human CLI reports omit passing cases unless `--verbose` is set, group
skips and failures at the end, and keep schema mismatch diagnostics to bounded
JSON-pointer differences.

### Generated artifacts

- JSON Schema is generated by a core example.
- The embedded config schema asset is copied from the checked-in schema.
- The embedded spec-version asset is generated from
  `crates/treeboot-spec/SPEC.md`.
- `mise run generate:check` guards freshness.
- `mise run check` is normal handoff validation.
- `mise run verify` adds broader CI/coverage checks.
- npm release tarballs and their integrity manifest are generated under
  `npm-dist/` and remain untracked. The manual release workflow retains them as
  an inspectable artifact without publishing.

## Change guide: Extension Points And Invariants

These are the boundaries to preserve when adding new behavior or refactoring
existing modules.

| If changing                   | Touch                                                                                                                                                                                      | Keep invariant                                                                                                                                                                                         |
| ----------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Config file format            | `crates/treeboot-spec/SPEC.md`, `config.rs`, schema generator, schema file, parser tests.                                                                                                  | The spec is the contract; generated schema must be fresh.                                                                                                                                              |
| Worktree identity contract    | `worktree_id.rs`, `worktree.rs`, `context.rs`, `config.rs`, `validation.rs`, `env.rs`, CLI reporting, spec, schema, and cross-phase tests.                                                 | Hash input and encoding stay path-only and versioned; plans refine both owned variables before validation; bootstrap and teardown agree.                                                               |
| Runtime policy semantics      | `runtime.rs`, command facade modules, core tests, portable conformance cases, and spec when observable.                                                                                    | Config/env/CLI precedence must stay centralized and consistent across run-like commands.                                                                                                               |
| File operation behavior       | `config.rs`, `manual.rs`, `validation.rs`, `file_actions.rs`, `file_operations.rs`, `file_planning.rs`, `file_execution.rs`, `file_system.rs`, core tests, and portable conformance cases. | Declarative config and manual commands must share planning and file execution semantics; keep policy, planning, action modeling, execution, and low-level filesystem helpers separated by module role. |
| Command runtime               | `config.rs`, `validation.rs`, `commands.rs`, `executor.rs`, `teardown.rs`, phase tests, spec.                                                                                              | Bootstrap and teardown share one planner/runtime; plans and output events stay phase-specific.                                                                                                         |
| Teardown workflow             | `teardown.rs`, CLI adapter, `validation.rs`, `commands.rs`, output/error types, spec.                                                                                                      | Prepare once, confirm only in the binary, execute the approved plan, and never remove the worktree.                                                                                                    |
| Public non-exhaustive structs | `config.rs`, `context.rs`, `env.rs`, rustdoc and public API policy tests, crate README, architecture policy.                                                                               | Growth-prone structs remain non-exhaustive and retain stable construction paths; closed-domain enums remain exhaustive.                                                                                |
| Inspection/reporting commands | core command facade module, CLI command adapter, portable conformance cases, spec.                                                                                                         | Core owns report data; CLI owns text/JSON/YAML rendering.                                                                                                                                              |
| Metadata and generated assets | `crates/treeboot-spec/SPEC.md`, `metadata.rs`, `scripts/generate-metadata.sh`, schema generator, asset files.                                                                              | Canonical assets stay in `treeboot-spec`; generated implementation copies must remain fresh for installed binaries.                                                                                    |
| CLI-only surface              | `crates/treeboot/src/main.rs`, `crates/treeboot/src/commands/`, portable conformance cases, and reference-only tests where applicable.                                                     | CLI stays an adapter. Core owns reusable behavior and typed semantics.                                                                                                                                 |
| Output wording                | `output.rs`, portable conformance cases, spec if contractual.                                                                                                                              | Structured events stay separate from command-line formatting decisions where practical.                                                                                                                |

This document describes the current implementation architecture. It is not a
replacement for [crates/treeboot-spec/SPEC.md](../crates/treeboot-spec/SPEC.md),
which remains the user-visible compatibility contract.
