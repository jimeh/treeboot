use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};

use crate::file_actions::{
    FileAction, MetadataPolicy, MetadataTarget, PlannedFileOperationActions,
};
use crate::file_system::{
    conflict, ensure_target_ancestors, file_sync_changed, maybe_metadata, metadata,
    metadata_drifted, preserved_source_link, raw_source_path, relative_path,
};
use crate::path_filter::{
    PathIgnoreRules, PathIncludeRules, PatternListError, invalid_include_pattern,
    subtree_contains_included,
};
use crate::target_names::{SpelledPath, TargetNames, aliased_source_names, list_names};
use crate::validation::{OperationPatternList, include_issue_message};
use crate::{
    ActionPlan, Error, FileOperationKind, PlanOrigin, PlannedFileOperation, PlannedFileStatus,
    Result,
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct FilePlanningOptions {
    pub(crate) strict: bool,
    pub(crate) force: bool,
}

#[derive(Debug, Clone, Copy)]
struct CopyEntry<'a> {
    source_path: &'a Path,
    target_path: &'a Path,
    source: &'a Path,
    target: &'a Path,
    /// Whether this entry passes the include gate, either directly or through
    /// an included ancestor. Always true when no include rules are active.
    included: bool,
    /// Whether ignore rules exclude this entry under its source spelling. Its
    /// children inherit this unless a pattern matches them.
    ignored: bool,
    /// Whether the target ancestors of this entry's children still need a
    /// check, because the entry itself is ignored under either spelling.
    target_unchecked: bool,
}

/// A real target directory whose entries the target walk checks for deletion.
#[derive(Debug, Clone, Copy)]
struct TargetDirectory<'a> {
    /// The source directory whose path reaches this one, or `None` when nothing
    /// below this directory can have a source entry.
    source_path: Option<&'a Path>,
    target_path: &'a Path,
    target: &'a Path,
    source_spelling: &'a SpelledPath,
    target_spelling: &'a SpelledPath,
}

#[derive(Debug)]
struct TreeFilterContext<'a> {
    source_root_path: &'a Path,
    ignore: Option<&'a PathIgnoreRules>,
    include: Option<&'a PathIncludeRules>,
    /// Judges target spellings. Present exactly when `ignore` is.
    target_names: Option<TargetNames<'a>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SymlinkActionPlan {
    operation: FileOperationKind,
    source: PathBuf,
    target: PathBuf,
    target_path: PathBuf,
    preserved_source_path: Option<PathBuf>,
    link_target: PathBuf,
    final_target: PathBuf,
    target_is_dir: bool,
}

impl SymlinkActionPlan {
    fn into_action(self, replace: bool) -> FileAction {
        FileAction::CreateSymlink {
            operation: self.operation,
            source: self.source,
            target: self.target,
            target_path: self.target_path,
            preserved_source_path: self.preserved_source_path,
            link_target: self.link_target,
            final_target: self.final_target,
            target_is_dir: self.target_is_dir,
            replace,
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum TreePlanMode {
    Copy { options: FilePlanningOptions },
    Sync,
}

pub(crate) fn plan_file_operation_group(
    plan: &ActionPlan,
    operation: &PlannedFileOperation,
    options: FilePlanningOptions,
) -> Result<PlannedFileOperationActions> {
    let mut actions = Vec::new();
    plan_operation(plan, operation, options, &mut actions)?;

    Ok(PlannedFileOperationActions {
        operation: operation.operation(),
        source: operation.source().to_path_buf(),
        target: operation.target().to_path_buf(),
        expanded: operation_source_is_directory(plan, operation),
        actions,
    })
}

fn operation_source_is_directory(plan: &ActionPlan, operation: &PlannedFileOperation) -> bool {
    if operation.status() == PlannedFileStatus::SkippedMissingSource {
        return false;
    }

    raw_source_path(plan, operation)
        .symlink_metadata()
        .map(|metadata| metadata.is_dir())
        .unwrap_or(false)
}

fn plan_operation(
    plan: &ActionPlan,
    operation: &PlannedFileOperation,
    options: FilePlanningOptions,
    actions: &mut Vec<FileAction>,
) -> Result<()> {
    if operation.status() == PlannedFileStatus::SkippedMissingSource {
        actions.push(FileAction::Skip {
            operation: operation.operation(),
            target: operation.target().to_path_buf(),
            reason: "missing source".to_owned(),
        });
        return Ok(());
    }

    match operation.operation() {
        FileOperationKind::Copy => {
            plan_tree(plan, operation, TreePlanMode::Copy { options }, actions)
        }
        FileOperationKind::Symlink => plan_symlink(operation, options, actions),
        FileOperationKind::Sync => plan_tree(plan, operation, TreePlanMode::Sync, actions),
    }
}

fn plan_tree(
    plan: &ActionPlan,
    operation: &PlannedFileOperation,
    mode: TreePlanMode,
    actions: &mut Vec<FileAction>,
) -> Result<()> {
    let source_path = raw_source_path(plan, operation);
    let metadata = metadata(&source_path, operation.operation())?;
    let ignore_rules = operation_ignore_rules(plan, operation, &source_path)?;
    let include_rules = operation_include_rules(plan, operation, &source_path)?;
    let mut filter = TreeFilterContext {
        source_root_path: &source_path,
        ignore: ignore_rules.as_ref(),
        include: include_rules.as_ref(),
        target_names: ignore_rules
            .as_ref()
            .map(|rules| TargetNames::new(operation.operation(), operation.target_path(), rules)),
    };
    // The top-level operation source is never filtered by include or ignore
    // rules; the gates apply only to paths inside a directory source.
    plan_tree_entry(
        plan,
        operation,
        &mut filter,
        CopyEntry {
            source_path: &source_path,
            target_path: operation.target_path(),
            source: operation.source(),
            target: operation.target(),
            included: false,
            ignored: false,
            target_unchecked: false,
        },
        &metadata,
        mode,
        actions,
    )
}

fn operation_ignore_rules(
    plan: &ActionPlan,
    operation: &PlannedFileOperation,
    source_path: &Path,
) -> Result<Option<PathIgnoreRules>> {
    if operation.ignore().is_empty() {
        return Ok(None);
    }

    PathIgnoreRules::new(source_path, operation.ignore())
        .map(Some)
        .map_err(|error| pattern_list_error(plan, operation, OperationPatternList::Ignore, &error))
}

fn operation_include_rules(
    plan: &ActionPlan,
    operation: &PlannedFileOperation,
    source_path: &Path,
) -> Result<Option<PathIncludeRules>> {
    if operation.include().is_empty() {
        return Ok(None);
    }

    for pattern in operation.include() {
        if let Some(issue) = invalid_include_pattern(pattern) {
            return Err(Error::FileOperationInvalid {
                operation: operation.operation().as_str(),
                message: include_issue_message(issue, pattern, is_manual_plan(plan)),
            });
        }
    }

    PathIncludeRules::new(source_path, operation.include())
        .map(Some)
        .map_err(|error| pattern_list_error(plan, operation, OperationPatternList::Include, &error))
}

fn pattern_list_error(
    plan: &ActionPlan,
    operation: &PlannedFileOperation,
    list: OperationPatternList,
    error: &PatternListError,
) -> Error {
    Error::FileOperationInvalid {
        operation: operation.operation().as_str(),
        message: format!(
            "invalid {} pattern `{}`: {}",
            list.label(is_manual_plan(plan)),
            error.entry(),
            error.kind()
        ),
    }
}

const fn is_manual_plan(plan: &ActionPlan) -> bool {
    matches!(plan.origin(), PlanOrigin::Manual { .. })
}

fn plan_tree_entry(
    plan: &ActionPlan,
    operation: &PlannedFileOperation,
    filter: &mut TreeFilterContext<'_>,
    entry: CopyEntry<'_>,
    source_metadata: &Metadata,
    mode: TreePlanMode,
    actions: &mut Vec<FileAction>,
) -> Result<()> {
    if source_metadata.file_type().is_symlink() {
        return plan_tree_symlink(plan, operation, entry, mode, actions);
    }
    if source_metadata.is_file() {
        return plan_tree_file(operation, entry, mode, actions);
    }
    if source_metadata.is_dir() {
        return plan_tree_directory(plan, operation, filter, entry, mode, actions);
    }

    conflict(
        operation.operation(),
        entry.source_path.to_path_buf(),
        "source file type is unsupported",
    )
}

fn plan_tree_directory(
    plan: &ActionPlan,
    operation: &PlannedFileOperation,
    filter: &mut TreeFilterContext<'_>,
    entry: CopyEntry<'_>,
    mode: TreePlanMode,
    actions: &mut Vec<FileAction>,
) -> Result<()> {
    let mut directory_metadata = None;
    let mut target_exists = false;
    match maybe_metadata(entry.target_path, operation.operation())? {
        Some(metadata) if metadata.file_type().is_symlink() || metadata.is_file() => {
            return conflict(
                operation.operation(),
                entry.target_path.to_path_buf(),
                "target is a file or symlink",
            );
        }
        Some(metadata) if metadata.is_dir() => {
            target_exists = true;
            if let TreePlanMode::Copy { options } = mode
                && options.strict
            {
                return conflict(
                    operation.operation(),
                    entry.target_path.to_path_buf(),
                    "target directory exists",
                );
            }
            if matches!(mode, TreePlanMode::Sync)
                && metadata_drifted(
                    operation.operation(),
                    entry.source_path,
                    entry.target_path,
                    &metadata,
                    MetadataTarget::Directory,
                    MetadataPolicy::from_ignored(operation.ignore_metadata()),
                )?
            {
                directory_metadata = Some(FileAction::RepairMetadata {
                    operation: operation.operation(),
                    source: entry.source.to_path_buf(),
                    target: entry.target.to_path_buf(),
                    source_path: entry.source_path.to_path_buf(),
                    target_path: entry.target_path.to_path_buf(),
                    metadata_policy: MetadataPolicy::from_ignored(operation.ignore_metadata()),
                    target_kind: MetadataTarget::Directory,
                    report: true,
                });
            }
        }
        Some(_) => {
            return conflict(
                operation.operation(),
                entry.target_path.to_path_buf(),
                "target file type is unsupported",
            );
        }
        None => {
            actions.push(FileAction::CreateDirectory {
                operation: operation.operation(),
                source: entry.source.to_path_buf(),
                target: entry.target.to_path_buf(),
                target_path: entry.target_path.to_path_buf(),
            });
            directory_metadata = Some(FileAction::RepairMetadata {
                operation: operation.operation(),
                source: entry.source.to_path_buf(),
                target: entry.target.to_path_buf(),
                source_path: entry.source_path.to_path_buf(),
                target_path: entry.target_path.to_path_buf(),
                metadata_policy: MetadataPolicy::from_ignored(operation.ignore_metadata()),
                target_kind: MetadataTarget::Directory,
                report: false,
            });
        }
    }

    plan_tree_directory_children(plan, operation, filter, entry, mode, actions)?;

    // Include cannot be combined with sync delete, so delete planning stays
    // include-unaware.
    if target_exists && matches!(mode, TreePlanMode::Sync) && operation.delete().unwrap_or(false) {
        let (source_spelling, target_spelling) = directory_spellings(filter, entry)?;
        plan_target_deletes(
            operation,
            TargetDirectory {
                source_path: Some(entry.source_path),
                target_path: entry.target_path,
                target: entry.target,
                source_spelling: &source_spelling,
                target_spelling: &target_spelling,
            },
            filter.ignore,
            actions,
        )?;
    }

    if let Some(action) = directory_metadata {
        actions.push(action);
    }

    Ok(())
}

fn plan_tree_directory_children(
    plan: &ActionPlan,
    operation: &PlannedFileOperation,
    filter: &mut TreeFilterContext<'_>,
    entry: CopyEntry<'_>,
    mode: TreePlanMode,
    actions: &mut Vec<FileAction>,
) -> Result<()> {
    let ancestor_included = entry.included;
    // `plan_tree_directory` has already checked the target of any other entry.
    let mut target_unchecked = entry.target_unchecked;
    for child in fs::read_dir(entry.source_path).map_err(|source| Error::FileOperationIo {
        operation: operation.operation().as_str(),
        path: entry.source_path.to_path_buf(),
        source,
    })? {
        let child = child.map_err(|source| Error::FileOperationIo {
            operation: operation.operation().as_str(),
            path: entry.source_path.to_path_buf(),
            source,
        })?;
        let child_source_path = child.path();
        let child_target_path = entry.target_path.join(child.file_name());
        let child_source = entry.source.join(child.file_name());
        let child_target = entry.target.join(child.file_name());
        let child_metadata = metadata(&child_source_path, operation.operation())?;
        let child_included =
            ancestor_included || included_source_entry(filter, &child_source_path, &child_metadata);

        let source_ignored = ignored_entry(
            filter.ignore,
            filter.source_root_path,
            &child_source_path,
            &child_metadata,
            entry.ignored,
        );

        // Include gate: non-included files are skipped; non-included
        // directories only get target actions when their subtree contains an
        // included entry, and are pruned when no descendant can match.
        if !source_ignored
            && filter.include.is_some()
            && !child_included
            && (!child_metadata.is_dir()
                || !included_descendants_possible(filter, &child_source_path))
        {
            continue;
        }

        if source_ignored || target_ignored(filter, &child_source_path, &child_metadata)? {
            // Ignored directories are only traversed for re-included
            // descendants, and only when the include gate could still pass
            // somewhere underneath. Their own target is not inspected here:
            // it only matters once a descendant is in scope.
            if child_metadata.is_dir()
                && filter
                    .ignore
                    .map(PathIgnoreRules::has_negation)
                    .unwrap_or(false)
                && (child_included || include_viable_dir(filter, &child_source_path))
            {
                plan_tree_directory_children(
                    plan,
                    operation,
                    filter,
                    CopyEntry {
                        source_path: &child_source_path,
                        target_path: &child_target_path,
                        source: &child_source,
                        target: &child_target,
                        included: child_included,
                        ignored: source_ignored,
                        target_unchecked: true,
                    },
                    mode,
                    actions,
                )?;
            }
            continue;
        }

        if target_unchecked {
            ensure_target_ancestors(
                operation.operation(),
                entry.target_path,
                operation.target_path(),
                false,
            )?;
            target_unchecked = false;
        }

        plan_tree_entry(
            plan,
            operation,
            filter,
            CopyEntry {
                source_path: &child_source_path,
                target_path: &child_target_path,
                source: &child_source,
                target: &child_target,
                included: child_included,
                ignored: false,
                target_unchecked: false,
            },
            &child_metadata,
            mode,
            actions,
        )?;
    }

    Ok(())
}

/// Returns whether `path`, an entry of the source tree below
/// `source_root_path`, is ignored under its source spelling.
fn ignored_entry(
    ignore_rules: Option<&PathIgnoreRules>,
    source_root_path: &Path,
    path: &Path,
    metadata: &Metadata,
    parent_ignored: bool,
) -> bool {
    ignore_rules
        .zip(path.strip_prefix(source_root_path).ok())
        .is_some_and(|(rules, relative)| {
            rules.is_ignored(relative, metadata.is_dir(), parent_ignored)
        })
}

/// Returns whether the source entry at `source_path` is ignored under its
/// target spelling.
fn target_ignored(
    filter: &mut TreeFilterContext<'_>,
    source_path: &Path,
    metadata: &Metadata,
) -> Result<bool> {
    match (
        &mut filter.target_names,
        source_path.strip_prefix(filter.source_root_path),
    ) {
        (Some(names), Ok(relative)) => names.is_ignored(relative, metadata.is_dir()),
        _ => Ok(false),
    }
}

/// Returns the source and target spelling of the source directory `entry`.
fn directory_spellings(
    filter: &mut TreeFilterContext<'_>,
    entry: CopyEntry<'_>,
) -> Result<(SpelledPath, SpelledPath)> {
    match (
        &mut filter.target_names,
        entry.source_path.strip_prefix(filter.source_root_path),
    ) {
        (Some(names), Ok(relative)) => Ok((
            SpelledPath::new(relative, entry.ignored),
            names.spelled(relative, true)?,
        )),
        // Without ignore rules, spellings are never judged.
        _ => Ok(Default::default()),
    }
}

fn included_source_entry(
    filter: &TreeFilterContext<'_>,
    source_path: &Path,
    metadata: &Metadata,
) -> bool {
    match filter.include {
        None => true,
        Some(include) => source_path
            .strip_prefix(filter.source_root_path)
            .is_ok_and(|relative| include.is_included(relative, metadata.is_dir())),
    }
}

fn include_viable_dir(filter: &TreeFilterContext<'_>, source_path: &Path) -> bool {
    let Some(include) = filter.include else {
        return true;
    };
    let Ok(relative) = source_path.strip_prefix(filter.source_root_path) else {
        return true;
    };

    include.dir_may_contain_matches(relative)
}

fn included_descendants_possible(filter: &mut TreeFilterContext<'_>, source_path: &Path) -> bool {
    let Some(include) = filter.include else {
        return true;
    };
    if !include_viable_dir(filter, source_path) {
        return false;
    }

    let target_names = &mut filter.target_names;
    subtree_contains_included(
        filter.source_root_path,
        source_path,
        include,
        filter.ignore,
        // A failed lookup counts as a match, so planning reports it.
        &mut |relative, is_dir| {
            target_names
                .as_mut()
                .is_some_and(|names| names.is_ignored(relative, is_dir).unwrap_or(false))
        },
    )
}

fn plan_tree_file(
    operation: &PlannedFileOperation,
    entry: CopyEntry<'_>,
    mode: TreePlanMode,
    actions: &mut Vec<FileAction>,
) -> Result<()> {
    match maybe_metadata(entry.target_path, operation.operation())? {
        Some(metadata) if metadata.is_dir() => conflict(
            operation.operation(),
            entry.target_path.to_path_buf(),
            "target is a directory",
        ),
        Some(metadata) => match mode {
            TreePlanMode::Copy { options } if options.strict => conflict(
                operation.operation(),
                entry.target_path.to_path_buf(),
                "target exists",
            ),
            TreePlanMode::Copy { options } if options.force => {
                actions.push(FileAction::CopyFile {
                    operation: operation.operation(),
                    source: entry.source.to_path_buf(),
                    target: entry.target.to_path_buf(),
                    source_path: entry.source_path.to_path_buf(),
                    source_in_root: operation.source_in_root(),
                    target_path: entry.target_path.to_path_buf(),
                    metadata_policy: MetadataPolicy::from_ignored(operation.ignore_metadata()),
                    replace: true,
                });
                Ok(())
            }
            TreePlanMode::Copy { .. } => {
                actions.push(FileAction::Skip {
                    operation: operation.operation(),
                    target: entry.target.to_path_buf(),
                    reason: "target exists".to_owned(),
                });
                Ok(())
            }
            TreePlanMode::Sync if !metadata.is_file() && !metadata.file_type().is_symlink() => {
                conflict(
                    operation.operation(),
                    entry.target_path.to_path_buf(),
                    "target file type is unsupported",
                )
            }
            TreePlanMode::Sync
                if file_sync_changed(
                    operation,
                    entry.source_path,
                    entry.target_path,
                    &metadata,
                )? =>
            {
                actions.push(FileAction::CopyFile {
                    operation: operation.operation(),
                    source: entry.source.to_path_buf(),
                    target: entry.target.to_path_buf(),
                    source_path: entry.source_path.to_path_buf(),
                    source_in_root: operation.source_in_root(),
                    target_path: entry.target_path.to_path_buf(),
                    metadata_policy: MetadataPolicy::from_ignored(operation.ignore_metadata()),
                    replace: true,
                });
                Ok(())
            }
            TreePlanMode::Sync
                if metadata_drifted(
                    operation.operation(),
                    entry.source_path,
                    entry.target_path,
                    &metadata,
                    MetadataTarget::File,
                    MetadataPolicy::from_ignored(operation.ignore_metadata()),
                )? =>
            {
                actions.push(FileAction::RepairMetadata {
                    operation: operation.operation(),
                    source: entry.source.to_path_buf(),
                    target: entry.target.to_path_buf(),
                    source_path: entry.source_path.to_path_buf(),
                    target_path: entry.target_path.to_path_buf(),
                    metadata_policy: MetadataPolicy::from_ignored(operation.ignore_metadata()),
                    target_kind: MetadataTarget::File,
                    report: true,
                });
                Ok(())
            }
            TreePlanMode::Sync => Ok(()),
        },
        None => {
            actions.push(FileAction::CopyFile {
                operation: operation.operation(),
                source: entry.source.to_path_buf(),
                target: entry.target.to_path_buf(),
                source_path: entry.source_path.to_path_buf(),
                source_in_root: operation.source_in_root(),
                target_path: entry.target_path.to_path_buf(),
                metadata_policy: MetadataPolicy::from_ignored(operation.ignore_metadata()),
                replace: false,
            });
            Ok(())
        }
    }
}

fn plan_tree_symlink(
    plan: &ActionPlan,
    operation: &PlannedFileOperation,
    entry: CopyEntry<'_>,
    mode: TreePlanMode,
    actions: &mut Vec<FileAction>,
) -> Result<()> {
    let (link_target, final_target, target_is_dir) = preserved_source_link(
        plan,
        operation.operation(),
        entry.source_path,
        entry.target_path,
    )?;
    let symlink_plan = SymlinkActionPlan {
        operation: operation.operation(),
        source: entry.source.to_path_buf(),
        target: entry.target.to_path_buf(),
        target_path: entry.target_path.to_path_buf(),
        preserved_source_path: Some(entry.source_path.to_path_buf()),
        link_target,
        final_target,
        target_is_dir,
    };

    match mode {
        TreePlanMode::Copy { options } => plan_symlink_action(symlink_plan, options, actions),
        TreePlanMode::Sync => plan_sync_symlink_action(symlink_plan, actions),
    }
}

fn plan_sync_symlink_action(plan: SymlinkActionPlan, actions: &mut Vec<FileAction>) -> Result<()> {
    match maybe_metadata(&plan.target_path, plan.operation)? {
        Some(metadata) if metadata.is_dir() => {
            conflict(plan.operation, plan.target_path, "target is a directory")
        }
        Some(metadata) if metadata.file_type().is_symlink() => {
            let existing =
                fs::read_link(&plan.target_path).map_err(|source| Error::FileOperationIo {
                    operation: plan.operation.as_str(),
                    path: plan.target_path.clone(),
                    source,
                })?;
            // Paths compare equal with and without a trailing separator, which
            // breaks a link to a file.
            if existing.as_os_str() != plan.link_target.as_os_str() {
                actions.push(plan.into_action(true));
            }
            Ok(())
        }
        Some(_) => {
            actions.push(plan.into_action(true));
            Ok(())
        }
        None => {
            actions.push(plan.into_action(false));
            Ok(())
        }
    }
}

fn plan_symlink(
    operation: &PlannedFileOperation,
    options: FilePlanningOptions,
    actions: &mut Vec<FileAction>,
) -> Result<()> {
    let target_parent = operation
        .target_path()
        .parent()
        .unwrap_or_else(|| Path::new("."));
    let link_target = relative_path(target_parent, operation.source_path())
        .unwrap_or_else(|| operation.source_path().to_path_buf());

    plan_symlink_action(
        SymlinkActionPlan {
            operation: operation.operation(),
            source: operation.source().to_path_buf(),
            target: operation.target().to_path_buf(),
            target_path: operation.target_path().to_path_buf(),
            preserved_source_path: None,
            link_target,
            final_target: operation.source_path().to_path_buf(),
            target_is_dir: operation.source_path().is_dir(),
        },
        options,
        actions,
    )
}

fn plan_symlink_action(
    plan: SymlinkActionPlan,
    options: FilePlanningOptions,
    actions: &mut Vec<FileAction>,
) -> Result<()> {
    match maybe_metadata(&plan.target_path, plan.operation)? {
        Some(metadata) if metadata.is_dir() => {
            conflict(plan.operation, plan.target_path, "target is a directory")
        }
        Some(_) if options.strict => conflict(plan.operation, plan.target_path, "target exists"),
        Some(_) if options.force => {
            actions.push(plan.into_action(true));
            Ok(())
        }
        Some(_) => {
            actions.push(FileAction::Skip {
                operation: plan.operation,
                target: plan.target,
                reason: "target exists".to_owned(),
            });
            Ok(())
        }
        None => {
            actions.push(plan.into_action(false));
            Ok(())
        }
    }
}

/// Plans the deletion of target-only paths below `directory`, and returns
/// whether an ignored path below it has to stay.
///
/// A path is judged under its own name and under the source name that reaches
/// it, and an entry that a source name reaches is never target-only.
///
/// Every target directory is walked once. `plan_tree_directory` starts a walk in
/// each existing target of a source directory that is not ignored. That walk
/// also covers the directories below it that `plan_tree_directory` does not
/// handle: ignored ones, and those without a source directory at the same path.
fn plan_target_deletes(
    operation: &PlannedFileOperation,
    directory: TargetDirectory<'_>,
    ignore_rules: Option<&PathIgnoreRules>,
    actions: &mut Vec<FileAction>,
) -> Result<bool> {
    let has_negation = ignore_rules.is_some_and(PathIgnoreRules::has_negation);
    let target_names = list_names(directory.target_path, operation.operation())?;
    let source_names = directory
        .source_path
        .map(|source_path| {
            aliased_source_names(
                operation.operation(),
                source_path,
                directory.target_path,
                &target_names,
            )
        })
        .transpose()?
        .unwrap_or_default();
    let mut preserves_ignored = false;
    for target_name in target_names {
        let child_target_path = directory.target_path.join(&target_name);
        let child_target = directory.target.join(&target_name);
        let child_metadata = metadata(&child_target_path, operation.operation())?;
        let source_name = source_names.get(&target_name).unwrap_or(&target_name);
        let child_source_spelling =
            directory
                .source_spelling
                .child(source_name, child_metadata.is_dir(), ignore_rules);
        let child_target_spelling =
            directory
                .target_spelling
                .child(&target_name, child_metadata.is_dir(), ignore_rules);
        let child_ignored =
            child_source_spelling.is_ignored() || child_target_spelling.is_ignored();
        preserves_ignored |= child_ignored;
        // An ignored path stays, and without a negation so does everything
        // below it.
        if child_ignored && !(child_metadata.is_dir() && has_negation) {
            continue;
        }

        let child_source_path = directory
            .source_path
            .map(|source_path| source_path.join(source_name));
        let child_source_metadata = child_source_path
            .as_deref()
            .map(|path| maybe_metadata(path, operation.operation()))
            .transpose()?
            .flatten();
        let source_is_dir = child_source_metadata.as_ref().is_some_and(Metadata::is_dir);
        let child_directory = TargetDirectory {
            source_path: child_source_path.as_deref().filter(|_| source_is_dir),
            target_path: &child_target_path,
            target: &child_target,
            source_spelling: &child_source_spelling,
            target_spelling: &child_target_spelling,
        };

        if child_ignored || child_source_metadata.is_some() {
            let walked_by_source = source_is_dir && !child_ignored;
            if child_metadata.is_dir() && !walked_by_source {
                plan_target_deletes(operation, child_directory, ignore_rules, actions)?;
            }
            continue;
        }

        // The child is target-only. It goes as a whole unless something ignored
        // below it has to stay.
        if child_metadata.is_dir() && ignore_rules.is_some() {
            let mut child_actions = Vec::new();
            if plan_target_deletes(operation, child_directory, ignore_rules, &mut child_actions)? {
                preserves_ignored = true;
                actions.extend(child_actions);
                continue;
            }
        }
        actions.push(FileAction::Delete {
            target: child_target,
            target_path: child_target_path,
        });
    }

    Ok(preserves_ignored)
}

#[cfg(test)]
mod tests;
