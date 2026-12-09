use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

use crate::config::{
    Config, FileOperationPathIssue, FileOperationPathNormalization, FileOperationSettings,
    FileOperationSettingsInput, NormalizedFileOperationError, RawMetadataField,
    build_file_operation, effective_ignore_patterns, normalize_file_operation_settings,
};
use crate::context;
use crate::validation::validate_default_ignore;
use crate::{
    ActionPlan, ConfigRuntimeOptions, EnvironmentInput, Error, ExecuteOptions, Executor,
    FileOperation, FileOperationKind, MetadataField, OutputEvent, PlanOrigin, Reporter, Result,
    RuntimePolicy, SourceSpan, SymlinkMode, SyncCompare, Worktree, WorktreeOptions,
};

/// Options for building manual file operation specs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManualFileOperationOptions {
    /// File operation kind to build.
    pub operation: FileOperationKind,
    /// Source paths resolved from the root checkout.
    pub sources: Vec<PathBuf>,
    /// Optional target path resolved from the current worktree.
    pub target: Option<PathBuf>,
    /// Fails when a source is missing.
    pub required: bool,
    /// How copy and sync should treat source symlinks.
    pub symlinks: Option<SymlinkMode>,
    /// Sync comparison mode.
    pub compare: Option<SyncCompare>,
    /// Whether sync should delete target-only files.
    pub delete: Option<bool>,
    /// Source-relative path patterns that narrow copy and sync directory
    /// traversal to matching source paths. Empty means no include filtering.
    pub include: Vec<String>,
    /// Source-relative path patterns ignored by copy and sync.
    pub ignore: Vec<String>,
    /// Metadata fields ignored by copy and sync.
    pub ignore_metadata: Vec<MetadataField>,
}

impl Default for ManualFileOperationOptions {
    fn default() -> Self {
        Self {
            operation: FileOperationKind::Copy,
            sources: Vec::new(),
            target: None,
            required: false,
            symlinks: None,
            compare: None,
            delete: None,
            include: Vec::new(),
            ignore: Vec::new(),
            ignore_metadata: Vec::new(),
        }
    }
}

impl ManualFileOperationOptions {
    /// Creates manual copy operation options for the given sources.
    #[must_use]
    pub fn copy(sources: Vec<PathBuf>) -> Self {
        Self::new(FileOperationKind::Copy, sources)
    }

    /// Creates manual symlink operation options for the given sources.
    #[must_use]
    pub fn symlink(sources: Vec<PathBuf>) -> Self {
        Self::new(FileOperationKind::Symlink, sources)
    }

    /// Creates manual sync operation options for the given sources.
    #[must_use]
    pub fn sync(sources: Vec<PathBuf>) -> Self {
        Self::new(FileOperationKind::Sync, sources)
    }

    fn new(operation: FileOperationKind, sources: Vec<PathBuf>) -> Self {
        Self {
            operation,
            sources,
            ..Self::default()
        }
    }
}

impl FileOperation {
    /// Builds normalized manual file operation specs for an action plan.
    ///
    /// This applies the same target derivation and option validation used by
    /// `treeboot copy`, `treeboot symlink`, and `treeboot sync`.
    ///
    /// # Errors
    ///
    /// Returns an error when the manual operation has no sources, when an
    /// option is not valid for the selected operation kind, or when a target
    /// cannot be derived for an absolute source.
    pub fn from_manual_options(
        context: &Worktree,
        options: ManualFileOperationOptions,
    ) -> Result<Vec<Self>> {
        let settings = validate_manual_options(&options)?;
        manual_operations(options, context, settings)
    }
}

/// Options for running one manual file operation command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileOperationOptions {
    /// Directory from which the operation starts. Defaults to the process cwd.
    pub cwd: Option<PathBuf>,
    /// Overrides the root checkout used as the source base.
    pub root: Option<PathBuf>,
    /// Explicit environment input used for compatibility discovery and options.
    pub environment: EnvironmentInput,
    /// File operation kind to run.
    pub operation: FileOperationKind,
    /// Source paths resolved from the root checkout.
    pub sources: Vec<PathBuf>,
    /// Optional target path resolved from the current worktree.
    pub target: Option<PathBuf>,
    /// Fails when a source is missing.
    pub required: bool,
    /// How copy and sync should treat source symlinks.
    pub symlinks: Option<SymlinkMode>,
    /// Sync comparison mode.
    pub compare: Option<SyncCompare>,
    /// Whether sync should delete target-only files.
    pub delete: Option<bool>,
    /// Source-relative path patterns that narrow copy and sync directory
    /// traversal to matching source paths. Empty means no include filtering.
    pub include: Vec<String>,
    /// Source-relative path patterns ignored by copy and sync.
    pub ignore: Vec<String>,
    /// Metadata fields ignored by copy and sync.
    pub ignore_metadata: Vec<MetadataField>,
    /// Fails on stricter file-operation conflicts.
    pub strict: bool,
    /// Replaces existing file-operation targets where supported.
    pub force: bool,
    /// Prints planned work without changing files.
    pub dry_run: bool,
    /// Prints detailed file-operation actions instead of compact summaries.
    pub verbose: bool,
}

impl Default for FileOperationOptions {
    fn default() -> Self {
        Self {
            cwd: None,
            root: None,
            environment: EnvironmentInput::empty(),
            operation: FileOperationKind::Copy,
            sources: Vec::new(),
            target: None,
            required: false,
            symlinks: None,
            compare: None,
            delete: None,
            include: Vec::new(),
            ignore: Vec::new(),
            ignore_metadata: Vec::new(),
            strict: false,
            force: false,
            dry_run: false,
            verbose: false,
        }
    }
}

impl FileOperationOptions {
    /// Creates copy command options for the given sources.
    #[must_use]
    pub fn copy(sources: Vec<PathBuf>) -> Self {
        Self::new(FileOperationKind::Copy, sources)
    }

    /// Creates symlink command options for the given sources.
    #[must_use]
    pub fn symlink(sources: Vec<PathBuf>) -> Self {
        Self::new(FileOperationKind::Symlink, sources)
    }

    /// Creates sync command options for the given sources.
    #[must_use]
    pub fn sync(sources: Vec<PathBuf>) -> Self {
        Self::new(FileOperationKind::Sync, sources)
    }

    fn new(operation: FileOperationKind, sources: Vec<PathBuf>) -> Self {
        Self {
            operation,
            sources,
            ..Self::default()
        }
    }
}

/// Completed action for a manual file operation invocation.
///
/// New operation outcomes may be added in future releases. Downstream matches
/// must include a wildcard arm so they remain forward compatible.
///
/// ```compile_fail
/// use treeboot_core::FileOperationAction;
///
/// fn describe(action: FileOperationAction) -> &'static str {
///     match action {
///         FileOperationAction::RootWorktreeSkipped => "skipped",
///         FileOperationAction::Applied => "applied",
///     }
/// }
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FileOperationAction {
    /// The command started from the root checkout and had no work to do.
    RootWorktreeSkipped,
    /// File operations were planned and applied.
    Applied,
}

/// Result summary for a manual file operation invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileOperationReport {
    /// Runtime context used by the operation.
    pub context: Worktree,
    /// File operation kind that ran.
    pub operation: FileOperationKind,
    /// Completed action.
    pub action: FileOperationAction,
    /// Number of file actions that were applied or reported.
    pub action_count: usize,
}

/// Options for root-relative source completion.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileOperationCompletionOptions {
    /// Directory from which completion starts. Defaults to the process cwd.
    pub cwd: Option<PathBuf>,
    /// Overrides the root checkout used as the completion base.
    pub root: Option<PathBuf>,
    /// Explicit environment input used for compatibility discovery.
    pub environment: EnvironmentInput,
    /// Current partial value being completed.
    pub current: PathBuf,
}

/// Runs a manual copy, symlink, or sync file operation.
///
/// # Errors
///
/// Returns an error if context discovery fails, options are invalid,
/// validation rejects the operation, output reporting fails, or applying the
/// file operation fails.
pub fn run_file_operation(
    options: FileOperationOptions,
    reporter: &mut dyn Reporter,
) -> Result<FileOperationReport> {
    let FileOperationOptions {
        cwd,
        root,
        environment,
        operation,
        sources,
        target,
        required,
        symlinks,
        compare,
        delete,
        include,
        ignore,
        ignore_metadata,
        strict,
        force,
        dry_run,
        verbose,
    } = options;
    let mut manual_options = ManualFileOperationOptions {
        operation,
        sources,
        target,
        required,
        symlinks,
        compare,
        delete,
        include,
        ignore,
        ignore_metadata,
    };

    let runtime_policy = RuntimePolicy::from_environment(&environment, strict)?;
    let pre_config_strict = runtime_policy.pre_config_strict();
    let context = context::resolve(&WorktreeOptions {
        cwd,
        root,
        environment,
    })?;

    if context.is_root() {
        report(reporter, OutputEvent::RootWorktreeDetected)?;

        if pre_config_strict {
            return Err(Error::RootWorktreeStrict);
        }

        return Ok(FileOperationReport {
            context,
            operation,
            action: FileOperationAction::RootWorktreeSkipped,
            action_count: 0,
        });
    }

    let config_options = match Config::load_discovered(&context, None)? {
        Some(loaded) => {
            // Symlink never applies `default_ignore`, so only copy and sync
            // validate it.
            if operation != FileOperationKind::Symlink {
                validate_default_ignore(&loaded.path, &loaded.config.options.default_ignore)?;
            }
            loaded.config.options
        }
        None => ConfigRuntimeOptions::default(),
    };
    let plan_options = runtime_policy.resolve(&config_options);
    manual_options.ignore = effective_ignore_patterns(
        operation,
        plan_options.default_ignore(),
        manual_options.ignore,
    );
    let strict = plan_options.strict();
    let operations = FileOperation::from_manual_options(&context, manual_options)?;
    let plan = ActionPlan::from_file_operations(
        &context,
        PlanOrigin::Manual { operation },
        &operations,
        plan_options.into_action_plan_options(),
    )?;
    let report = Executor::new(ExecuteOptions {
        strict,
        force,
        dry_run,
        verbose,
        skip_commands: true,
    })
    .execute_files(&plan, reporter)?;
    let context = plan.context().clone();

    Ok(FileOperationReport {
        context,
        operation,
        action: FileOperationAction::Applied,
        action_count: report.file_action_count,
    })
}

/// Returns source completion candidates relative to the resolved root checkout.
///
/// Errors during context resolution or directory scanning are intentionally
/// quiet, making this suitable for shell completion hooks.
#[must_use]
pub fn file_operation_source_candidates(options: FileOperationCompletionOptions) -> Vec<String> {
    let Ok(context) = context::resolve(&WorktreeOptions {
        cwd: options.cwd,
        root: options.root,
        environment: options.environment,
    }) else {
        return Vec::new();
    };

    source_candidates(&context.root_path, &options.current)
}

fn validate_manual_options(options: &ManualFileOperationOptions) -> Result<FileOperationSettings> {
    if options.sources.is_empty() {
        return invalid_manual(options.operation, "at least one source is required");
    }

    let ignore_metadata = options
        .ignore_metadata
        .iter()
        .copied()
        .map(RawMetadataField::from)
        .collect();
    normalize_file_operation_settings(
        options.operation,
        FileOperationSettingsInput {
            compare: options.compare,
            delete: options.delete,
            symlinks: options.symlinks,
            include: options.include.clone(),
            ignore: options.ignore.clone(),
            ignore_metadata,
        },
    )
    .map_err(|invalid| Error::FileOperationInvalid {
        operation: options.operation.as_str(),
        message: invalid.manual_message(),
    })
}

fn manual_operations(
    options: ManualFileOperationOptions,
    context: &Worktree,
    settings: FileOperationSettings,
) -> Result<Vec<FileOperation>> {
    let ManualFileOperationOptions {
        operation,
        sources,
        target,
        required,
        include,
        ignore,
        ..
    } = options;
    let multiple_sources = sources.len() > 1;
    sources
        .into_iter()
        .map(|source| {
            let target = manual_target(operation, &source, target.as_deref(), multiple_sources)?;
            build_file_operation(
                operation,
                context,
                &source,
                &target,
                required,
                FileOperationSettings {
                    compare: settings.compare,
                    delete: settings.delete,
                    symlinks: settings.symlinks,
                    include: include.clone(),
                    ignore: ignore.clone(),
                    ignore_metadata: settings.ignore_metadata.clone(),
                },
                &[],
                manual_span(),
                FileOperationPathNormalization::PreserveIdentity,
            )
            .map_err(|error| Error::FileOperationInvalid {
                operation: operation.as_str(),
                message: manual_path_error_message(&error, &source, &target),
            })
        })
        .collect()
}

fn manual_path_error_message(
    error: &NormalizedFileOperationError,
    source: &Path,
    target: &Path,
) -> String {
    match error.issue() {
        FileOperationPathIssue::Unsupported(reason) => format!(
            "unsupported {} path `{}` for source `{}` target `{}`: {reason}",
            error.role().as_str(),
            error.path().display(),
            source.display(),
            target.display(),
        ),
        FileOperationPathIssue::Normalize(io_error) => format!(
            "failed to normalize {} path `{}` for source `{}` target `{}`: {io_error}",
            error.role().as_str(),
            error.path().display(),
            source.display(),
            target.display(),
        ),
    }
}

fn manual_target(
    operation: FileOperationKind,
    source: &Path,
    target: Option<&Path>,
    multiple_sources: bool,
) -> Result<PathBuf> {
    match (target, multiple_sources) {
        (None, _) => Ok(source.to_path_buf()),
        (Some(target), false) => Ok(target.to_path_buf()),
        (Some(target), true) => {
            if source.is_absolute() {
                let Some(name) = source.file_name() else {
                    return invalid_manual(
                        operation,
                        format!("cannot derive target for source {}", source.display()),
                    );
                };
                return Ok(target.join(name));
            }

            Ok(target.join(source))
        }
    }
}

fn source_candidates(root: &Path, current: &Path) -> Vec<String> {
    if current.is_absolute()
        || current.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Vec::new();
    }

    let (search_prefix, needle) = split_candidate(current);
    let search_root = root.join(search_prefix);
    let Ok(entries) = std::fs::read_dir(search_root) else {
        return Vec::new();
    };
    let needle = needle.to_string_lossy();
    let mut candidates = entries
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name();
            let name_lossy = name.to_string_lossy();
            if !name_lossy.starts_with(needle.as_ref()) {
                return None;
            }

            let mut candidate = search_prefix.to_path_buf();
            candidate.push(&name);
            let mut value = candidate.to_string_lossy().into_owned();
            if entry.file_type().ok()?.is_dir() {
                value.push(std::path::MAIN_SEPARATOR);
            }
            Some(value)
        })
        .collect::<Vec<_>>();

    candidates.sort();
    candidates
}

fn split_candidate(path: &Path) -> (&Path, &OsStr) {
    if path.as_os_str().is_empty() {
        return (Path::new(""), OsStr::new(""));
    }

    if has_trailing_separator(path) {
        return (path, OsStr::new(""));
    }

    (
        path.parent().unwrap_or_else(|| Path::new("")),
        path.file_name().unwrap_or_else(|| OsStr::new("")),
    )
}

fn has_trailing_separator(path: &Path) -> bool {
    path.as_os_str().to_string_lossy().ends_with(['/', '\\'])
}

impl From<MetadataField> for RawMetadataField {
    fn from(value: MetadataField) -> Self {
        match value {
            MetadataField::Permissions => Self::Permissions,
            MetadataField::Owner => Self::Owner,
            MetadataField::Group => Self::Group,
        }
    }
}

const fn manual_span() -> SourceSpan {
    SourceSpan::new(0, 0, 0, 0)
}

fn invalid_manual<T>(operation: FileOperationKind, message: impl Into<String>) -> Result<T> {
    Err(Error::FileOperationInvalid {
        operation: operation.as_str(),
        message: message.into(),
    })
}

fn report(reporter: &mut dyn Reporter, event: OutputEvent) -> Result<()> {
    reporter
        .report(event)
        .map_err(|source| Error::Output { source })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::ffi::OsString;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;
    use crate::ActionPlanOptions;

    fn temp_workspace(name: &str) -> (PathBuf, PathBuf) {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock should be after Unix epoch")
            .as_nanos();
        let base = std::env::temp_dir().join(format!("treeboot-manual-{name}-{id}"));
        let root = base.join("root");
        let worktree = base.join("worktree");

        std::fs::create_dir_all(&root).expect("root should be created");
        std::fs::create_dir_all(&worktree).expect("worktree should be created");

        (root, worktree)
    }

    fn context(root_path: &Path, worktree_path: &Path) -> Worktree {
        Worktree::from_parts(
            root_path.to_path_buf(),
            worktree_path.to_path_buf(),
            "main".to_owned(),
            BTreeMap::from([("TREEBOOT_ROOT_PATH".to_owned(), OsString::from(root_path))]),
        )
    }

    fn options(operation: FileOperationKind, sources: &[&str]) -> ManualFileOperationOptions {
        ManualFileOperationOptions {
            operation,
            sources: sources.iter().map(PathBuf::from).collect(),
            target: None,
            required: false,
            symlinks: None,
            compare: None,
            delete: None,
            include: Vec::new(),
            ignore: Vec::new(),
            ignore_metadata: Vec::new(),
        }
    }

    #[test]
    fn manual_operations_should_map_single_source_to_same_target() {
        let (root, worktree) = temp_workspace("single-default-target");
        let context = context(&root, &worktree);
        let options = options(FileOperationKind::Copy, &[".env"]);
        let operations = FileOperation::from_manual_options(&context, options)
            .expect("operation should normalize");

        assert_eq!(operations[0].source, PathBuf::from(".env"));
        assert_eq!(operations[0].target, PathBuf::from(".env"));
        assert_eq!(operations[0].source_path, root.join(".env"));
        assert_eq!(operations[0].target_path, worktree.join(".env"));
    }

    #[cfg(unix)]
    #[test]
    fn manual_operations_should_preserve_context_path_aliases() {
        let (root, worktree) = temp_workspace("context-path-aliases");
        let root_alias = root.with_file_name("root-alias");
        let worktree_alias = worktree.with_file_name("worktree-alias");
        std::os::unix::fs::symlink(&root, &root_alias).expect("root alias should be created");
        std::os::unix::fs::symlink(&worktree, &worktree_alias)
            .expect("worktree alias should be created");
        let context = context(&root_alias, &worktree_alias);

        let operations = FileOperation::from_manual_options(
            &context,
            options(FileOperationKind::Copy, &[".env"]),
        )
        .expect("operation should preserve context path identity");

        assert_eq!(operations[0].source_path, root_alias.join(".env"));
        assert_eq!(operations[0].target_path, worktree_alias.join(".env"));
    }

    #[test]
    fn manual_operations_should_map_single_source_to_exact_target() {
        let (root, worktree) = temp_workspace("single-exact-target");
        let context = context(&root, &worktree);
        let mut options = options(FileOperationKind::Copy, &[".env"]);
        options.target = Some(PathBuf::from("local/.env"));

        let operations = FileOperation::from_manual_options(&context, options)
            .expect("operation should normalize");

        assert_eq!(operations[0].target, PathBuf::from("local/.env"));
        assert_eq!(operations[0].target_path, worktree.join("local/.env"));
    }

    #[test]
    fn manual_operations_should_map_multiple_sources_to_default_targets() {
        let (root, worktree) = temp_workspace("multi-default-target");
        let context = context(&root, &worktree);
        let options = options(FileOperationKind::Copy, &[".env", ".npmrc"]);
        let operations = FileOperation::from_manual_options(&context, options)
            .expect("operation should normalize");

        assert_eq!(operations[0].target_path, worktree.join(".env"));
        assert_eq!(operations[1].target_path, worktree.join(".npmrc"));
    }

    #[test]
    fn manual_operations_should_map_multiple_sources_under_target_prefix() {
        let (root, worktree) = temp_workspace("multi-target-prefix");
        let context = context(&root, &worktree);
        let mut options = options(FileOperationKind::Copy, &["a", "nested/c"]);
        options.target = Some(PathBuf::from("local"));

        let operations = FileOperation::from_manual_options(&context, options)
            .expect("operation should normalize");

        assert_eq!(operations[0].source_path, root.join("a"));
        assert_eq!(operations[0].target_path, worktree.join("local/a"));
        assert_eq!(operations[1].source_path, root.join("nested/c"));
        assert_eq!(operations[1].target_path, worktree.join("local/nested/c"));
    }

    #[test]
    fn manual_operations_should_map_multiple_absolute_sources_by_name() {
        let (root, worktree) = temp_workspace("multi-absolute-target-prefix");
        let context = context(&root, &worktree);
        let source = root.join("a");
        let mut options = ManualFileOperationOptions {
            operation: FileOperationKind::Copy,
            sources: vec![source.clone()],
            target: None,
            required: false,
            symlinks: None,
            compare: None,
            delete: None,
            include: Vec::new(),
            ignore: Vec::new(),
            ignore_metadata: Vec::new(),
        };
        options.sources.push(root.join("b"));
        options.target = Some(PathBuf::from("local"));

        let operations = FileOperation::from_manual_options(&context, options)
            .expect("operation should normalize");

        assert_eq!(operations[0].source_path, source);
        assert_eq!(operations[0].target_path, worktree.join("local/a"));
        assert_eq!(operations[1].target_path, worktree.join("local/b"));
    }

    #[cfg(windows)]
    #[test]
    fn manual_operations_should_reject_drive_relative_windows_sources() {
        let (root, worktree) = temp_workspace("drive-relative-source");
        let context = context(&root, &worktree);
        let options = options(FileOperationKind::Copy, &[r"C:shared\.env"]);

        let error = FileOperation::from_manual_options(&context, options)
            .expect_err("drive-relative source should fail");

        assert!(
            error
                .to_string()
                .contains("drive-relative paths are not supported")
        );
        assert!(error.to_string().contains("source `C:shared\\.env`"));
        assert!(error.to_string().contains("target `C:shared\\.env`"));
    }

    #[cfg(windows)]
    #[test]
    fn manual_operations_should_reject_drive_relative_windows_targets_with_context() {
        let (root, worktree) = temp_workspace("drive-relative-target");
        let context = context(&root, &worktree);
        let mut options = options(FileOperationKind::Copy, &[".env"]);
        options.target = Some(PathBuf::from(r"C:local\.env"));

        let error = FileOperation::from_manual_options(&context, options)
            .expect_err("drive-relative target should fail");

        let message = error.to_string();
        assert!(message.contains("drive-relative paths are not supported"));
        assert!(message.contains("source `.env`"));
        assert!(message.contains("target `C:local\\.env`"));
    }

    #[test]
    fn manual_target_should_reject_absolute_source_without_file_name() {
        let temp_dir = std::env::temp_dir();
        let root_source = temp_dir
            .ancestors()
            .last()
            .expect("temp dir should have a filesystem root");
        assert!(root_source.is_absolute());
        assert!(root_source.file_name().is_none());

        let error = manual_target(
            FileOperationKind::Copy,
            root_source,
            Some(Path::new("local")),
            true,
        )
        .expect_err("root path should not have a file name");

        assert!(error.to_string().contains("cannot derive target"));
    }

    #[test]
    fn validate_manual_options_should_reject_symlink_mode_for_symlink() {
        let mut options = options(FileOperationKind::Symlink, &["link"]);
        options.symlinks = Some(SymlinkMode::Preserve);

        let error = validate_manual_options(&options).expect_err("symlinks should fail");

        assert!(error.to_string().contains("invalid symlink file operation"));
        assert!(error.to_string().contains("only valid for copy and sync"));
    }

    #[test]
    fn validate_manual_options_should_reject_compare_for_copy() {
        let mut options = options(FileOperationKind::Copy, &["file"]);
        options.compare = Some(SyncCompare::Checksum);

        let error = validate_manual_options(&options).expect_err("compare should fail");

        assert!(
            error
                .to_string()
                .contains("`compare` is only valid for sync")
        );
    }

    #[test]
    fn validate_manual_options_should_reject_delete_for_copy() {
        let mut options = options(FileOperationKind::Copy, &["file"]);
        options.delete = Some(true);

        let error = validate_manual_options(&options).expect_err("delete should fail");

        assert!(
            error
                .to_string()
                .contains("`delete` is only valid for sync")
        );
    }

    #[test]
    fn validate_manual_options_should_reject_compare_for_symlink() {
        let mut options = options(FileOperationKind::Symlink, &["file"]);
        options.compare = Some(SyncCompare::Metadata);

        let error = validate_manual_options(&options).expect_err("compare should fail");

        assert!(
            error
                .to_string()
                .contains("`compare` is only valid for sync")
        );
    }

    #[test]
    fn validate_manual_options_should_reject_delete_for_symlink() {
        let mut options = options(FileOperationKind::Symlink, &["file"]);
        options.delete = Some(false);

        let error = validate_manual_options(&options).expect_err("delete should fail");

        assert!(
            error
                .to_string()
                .contains("`delete` is only valid for sync")
        );
    }

    #[test]
    fn validate_manual_options_should_reject_empty_sources() {
        let options = options(FileOperationKind::Copy, &[]);
        let error = validate_manual_options(&options).expect_err("empty sources should fail");

        assert!(
            error
                .to_string()
                .contains("at least one source is required")
        );
    }

    #[test]
    fn manual_operations_should_preserve_explicit_sync_options() {
        let (root, worktree) = temp_workspace("sync-options");
        let context = context(&root, &worktree);
        let mut options = options(FileOperationKind::Sync, &["shared"]);
        options.compare = Some(SyncCompare::Checksum);
        options.delete = Some(true);
        options.symlinks = Some(SymlinkMode::Preserve);
        options.ignore = vec!["**/vendor/**".to_owned(), "!**/vendor/keep/**".to_owned()];
        options.ignore_metadata = vec![MetadataField::Owner, MetadataField::Group];

        let operations = FileOperation::from_manual_options(&context, options)
            .expect("operation should normalize");

        assert_eq!(operations[0].compare, Some(SyncCompare::Checksum));
        assert_eq!(operations[0].delete, Some(true));
        assert_eq!(operations[0].symlinks, Some(SymlinkMode::Preserve));
        assert_eq!(
            operations[0].ignore,
            vec!["**/vendor/**", "!**/vendor/keep/**"]
        );
        assert_eq!(
            operations[0].ignore_metadata,
            vec![MetadataField::Owner, MetadataField::Group]
        );
    }

    #[test]
    fn validate_manual_options_should_reject_include_for_symlink() {
        let mut options = options(FileOperationKind::Symlink, &["file"]);
        options.include = vec!["docs/**".to_owned()];

        let error = validate_manual_options(&options).expect_err("include should fail");

        assert!(
            error
                .to_string()
                .contains("`include` is only valid for copy and sync")
        );
    }

    #[test]
    fn validate_manual_options_should_reject_include_with_sync_delete() {
        let mut options = options(FileOperationKind::Sync, &["shared"]);
        options.include = vec!["docs/**".to_owned()];
        options.delete = Some(true);

        let error = validate_manual_options(&options).expect_err("include with delete should fail");

        assert!(
            error
                .to_string()
                .contains("`include` cannot be combined with `delete = true`")
        );
    }

    #[test]
    fn validate_manual_options_should_allow_include_with_no_delete() {
        let mut options = options(FileOperationKind::Sync, &["shared"]);
        options.include = vec!["docs/**".to_owned()];
        options.delete = Some(false);

        let settings =
            validate_manual_options(&options).expect("include with delete = false should validate");

        assert_eq!(settings.include, vec!["docs/**"]);
    }

    #[test]
    fn validate_manual_options_should_reject_inert_include_patterns() {
        for (pattern, message) in [
            (
                "!docs",
                "--include pattern `!docs` uses `!` negation; use `--ignore` to exclude paths",
            ),
            ("", "--include pattern \"\" is blank"),
            ("\t", "--include pattern \"\\t\" is blank"),
            (
                "# docs",
                "--include pattern `# docs` is a gitignore comment",
            ),
        ] {
            let mut options = options(FileOperationKind::Copy, &["shared"]);
            options.include = vec![pattern.to_owned()];

            let error =
                validate_manual_options(&options).expect_err("inert include pattern should fail");

            assert!(
                error.to_string().contains(message),
                "pattern {pattern:?} should mention {message:?}: {error}"
            );
        }
    }

    #[test]
    fn validate_manual_options_should_reject_ignore_for_symlink() {
        let mut options = options(FileOperationKind::Symlink, &["file"]);
        options.ignore = vec!["**/tmp/**".to_owned()];

        let error = validate_manual_options(&options).expect_err("ignore should fail");

        assert!(
            error
                .to_string()
                .contains("`ignore` is only valid for copy and sync")
        );
    }

    #[test]
    fn validate_manual_options_should_reject_ignored_metadata_for_symlink() {
        let mut options = options(FileOperationKind::Symlink, &["file"]);
        options.ignore_metadata = vec![MetadataField::Permissions];

        let error = validate_manual_options(&options).expect_err("ignore_metadata should fail");

        assert!(
            error
                .to_string()
                .contains("`ignore_metadata` is only valid for copy and sync")
        );
    }

    #[test]
    fn source_candidates_should_list_root_relative_files_and_dirs() {
        let (root, _worktree) = temp_workspace("source-candidates");
        std::fs::write(root.join(".env"), "TOKEN=1\n").expect("file should be written");
        std::fs::create_dir_all(root.join("shared/nested")).expect("dir should be created");

        assert_eq!(
            source_candidates(&root, Path::new("")),
            vec![
                ".env".to_owned(),
                format!("shared{}", std::path::MAIN_SEPARATOR)
            ]
        );
        assert_eq!(
            source_candidates(&root, Path::new("shared/")),
            vec![format!("shared/nested{}", std::path::MAIN_SEPARATOR)]
        );
    }

    #[test]
    fn source_candidates_should_fail_quietly_for_missing_prefix() {
        let (root, _worktree) = temp_workspace("source-candidates-missing");

        assert!(source_candidates(&root, Path::new("missing/")).is_empty());
    }

    #[test]
    fn source_candidates_should_fail_quietly_for_absolute_current_value() {
        let (root, _worktree) = temp_workspace("source-candidates-absolute");

        assert!(source_candidates(&root, Path::new("/tmp")).is_empty());
    }

    #[test]
    fn source_candidates_should_not_escape_root_with_parent_segments() {
        let (root, _worktree) = temp_workspace("source-candidates-parent");
        std::fs::write(root.join("inside"), "ok\n").expect("file should be written");

        assert!(source_candidates(&root, Path::new("../")).is_empty());
        assert!(source_candidates(&root, Path::new("nested/../../")).is_empty());
    }

    #[test]
    fn file_operation_source_candidates_should_fail_quietly_outside_git() {
        let (root, _worktree) = temp_workspace("completion-outside-git");

        assert!(
            file_operation_source_candidates(FileOperationCompletionOptions {
                cwd: Some(root),
                root: None,
                environment: EnvironmentInput::empty(),
                current: PathBuf::new(),
            })
            .is_empty()
        );
    }

    #[test]
    fn manual_validation_error_should_not_look_like_config_error() {
        let (root, worktree) = temp_workspace("manual-error-origin");
        let error = ActionPlan::from_file_operations(
            &context(&root, &worktree),
            PlanOrigin::Manual {
                operation: FileOperationKind::Copy,
            },
            &[FileOperation {
                operation: FileOperationKind::Copy,
                source: PathBuf::from("../outside"),
                target: PathBuf::from("outside"),
                source_path: root.join("../outside"),
                target_path: worktree.join("outside"),
                required: false,
                compare: None,
                delete: None,
                symlinks: Some(SymlinkMode::Preserve),
                include: Vec::new(),
                ignore: Vec::new(),
                ignore_metadata: Vec::new(),
                declaration: manual_span(),
            }],
            ActionPlanOptions::default(),
        )
        .expect_err("outside source should fail");

        assert!(error.to_string().contains("invalid copy file operation"));
        assert!(!error.to_string().contains("invalid config"));
        assert!(!error.to_string().contains("line"));
        assert!(!error.to_string().contains(".treeboot.toml"));
    }

    #[test]
    fn strict_manual_sync_should_fail_before_side_effects() {
        let (root, worktree) = temp_workspace("strict-sync");
        std::fs::create_dir_all(root.join("shared")).expect("source should be created");
        let error = ActionPlan::from_file_operations(
            &context(&root, &worktree),
            PlanOrigin::Manual {
                operation: FileOperationKind::Sync,
            },
            &[FileOperation {
                operation: FileOperationKind::Sync,
                source: PathBuf::from("shared"),
                target: PathBuf::from("shared"),
                source_path: root.join("shared"),
                target_path: worktree.join("shared"),
                required: false,
                compare: Some(SyncCompare::Metadata),
                delete: Some(false),
                symlinks: Some(SymlinkMode::Preserve),
                include: Vec::new(),
                ignore: Vec::new(),
                ignore_metadata: Vec::new(),
                declaration: manual_span(),
            }],
            ActionPlanOptions {
                strict: true,
                ..ActionPlanOptions::default()
            },
        )
        .expect_err("strict sync should fail");

        assert!(error.to_string().contains("cannot be used with sync"));
        assert!(!worktree.join("shared").exists());
    }
}
