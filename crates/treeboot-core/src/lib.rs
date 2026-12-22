//! Core library for `treeboot`.
//!
//! This crate contains the reusable worktree bootstrap logic. The `treeboot`
//! binary crate provides the command-line interface on top of this API.
//!
//! The crate's Rust API compatibility policy is separate from Treeboot's
//! language-agnostic CLI specification. Growth-oriented input and report
//! structs are non-exhaustive; downstream callers should use their documented
//! constructors or `Default` implementations.

#![deny(missing_docs)]

mod check;
mod commands;
mod config;
mod context;
mod discovery;
mod doctor;
mod env;
mod error;
mod executor;
mod file_actions;
mod file_execution;
mod file_identity;
mod file_operations;
mod file_planning;
mod file_system;
mod git;
mod init;
mod manual;
mod metadata;
mod output;
mod path_filter;
mod paths;
mod plan;
mod run;
mod runtime;
mod status;
mod target_names;
mod teardown;
#[cfg(test)]
mod test_support;
mod validation;
mod worktree;
mod worktree_id;

pub use check::{CheckAction, CheckOptions, CheckReport, WorktreeSnapshot, check};
pub use context::{Environment, EnvironmentInput, Worktree, WorktreeOptions};
pub use doctor::{Diagnostic, DiagnosticStatus, DoctorOptions, DoctorReport, diagnose};
pub use env::{EnvOptions, EnvReport, inspect_env};
pub use error::Error;
pub use executor::{ExecuteOptions, ExecutionReport, Executor};
pub use init::{InitOptions, InitReport, init};
pub use manual::{
    FileOperationAction, FileOperationCompletionOptions, FileOperationOptions, FileOperationReport,
    ManualFileOperationOptions, file_operation_source_candidates, run_file_operation,
};
pub use metadata::{
    SPEC_VERSION, TREEBOOT_PACKAGE, TREEBOOT_VERSION, VersionInfo, config_schema_json,
    treeboot_version_info, treeboot_version_summary, version_info,
};
pub use output::{FileOperationSummary, OutputEvent, Reporter};
pub use plan::{
    BootstrapAction, BootstrapCommand, BootstrapFileOperation, BootstrapFileOperationSummary,
    BootstrapFileSummary, BootstrapReport, BootstrapWarning, PlanOptions, plan,
};
pub use run::{RunAction, RunOptions, RunReport, run, run_detailed};
pub use runtime::{ResolvedRuntimePolicy, RuntimeOptionOverrides, RuntimePolicy};
pub use status::{
    StatusOptions, StatusReport, StatusSnapshotReport, inspect_status, inspect_status_snapshot,
};
pub use teardown::{
    PreparedTeardown, TeardownAction, TeardownExecuteOptions, TeardownOptions, TeardownReport,
    execute_teardown, prepare_teardown,
};
pub use validation::{
    ActionPlan, ActionPlanOptions, ConfigPhaseValidation, PlanOrigin, PlanWarning, PlannedCommand,
    PlannedFileOperation, PlannedFileStatus, TeardownPlan, validate_config_phases,
};
pub use worktree::{
    WorktreeEntry, WorktreeIdReport, WorktreeIdentityOptions, WorktreeInspectionOptions,
    WorktreeListReport, WorktreePathReport, WorktreeSlugReport, inspect_worktree_id,
    inspect_worktree_list, inspect_worktree_path, inspect_worktree_slug,
};

/// Convenient result type used by `treeboot-core`.
pub type Result<T> = std::result::Result<T, Error>;
pub use config::{
    CommandKind, CommandOperation, Config, ConfigOptions, ConfigReport, ConfigRuntimeOptions,
    FileOperation, FileOperationKind, LoadedConfig, MetadataField, SourceSpan, SymlinkMode,
    SyncCompare, WorktreeIdConfig, WorktreeIdConfigError, WorktreeSlugConfig,
    WorktreeSlugConfigError, inspect_config,
};

/// Parsed treeboot manifest.
pub type Manifest = Config;

/// Options for inspecting a treeboot manifest.
pub type ManifestOptions = ConfigOptions;

/// Result summary for manifest inspection.
pub type ManifestReport = LoadedConfig;

/// Raw file operation intent used to build an action plan.
pub type FileOperationSpec = FileOperation;

/// Raw command intent used to build an action plan.
pub type CommandSpec = CommandOperation;
