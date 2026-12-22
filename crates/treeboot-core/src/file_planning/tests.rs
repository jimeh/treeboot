use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use super::*;
use crate::file_actions::FileAction;
use crate::test_support::{case_aliases, symlink_dir};
use crate::validation::PlannedFileOperationParts;
use crate::{
    ActionPlan, Error, FileOperationKind, PlanOrigin, PlannedFileOperation, PlannedFileStatus,
    SourceSpan, Worktree,
};

fn span() -> SourceSpan {
    SourceSpan {
        start: 0,
        end: 1,
        line: 1,
        column: 1,
    }
}

fn temp_workspace(name: &str) -> (PathBuf, PathBuf) {
    let id = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock should be after Unix epoch")
        .as_nanos();
    let base = std::env::temp_dir().join(format!("treeboot-file-planning-{name}-{id}"));
    let root = base.join("root");
    let worktree = base.join("worktree");

    fs::create_dir_all(&root).expect("root should be created");
    fs::create_dir_all(&worktree).expect("worktree should be created");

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

fn operation(
    operation: FileOperationKind,
    root: &Path,
    worktree: &Path,
    source: &str,
    target: &str,
) -> PlannedFileOperation {
    PlannedFileOperation::from_raw_parts_unchecked(PlannedFileOperationParts {
        operation,
        source: PathBuf::from(source),
        target: PathBuf::from(target),
        source_path: root.join(source),
        target_path: worktree.join(target),
        required: false,
        compare: None,
        delete: None,
        symlinks: None,
        include: Vec::new(),
        ignore: Vec::new(),
        ignore_metadata: Vec::new(),
        status: PlannedFileStatus::Ready,
        declaration: span(),
    })
}

fn plan(root: &Path, worktree: &Path, files: Vec<PlannedFileOperation>) -> ActionPlan {
    ActionPlan::from_parts_unchecked(
        context(root, worktree),
        PlanOrigin::Manifest {
            path: worktree.join(".treeboot.toml"),
        },
        Some(worktree.join(".treeboot.toml")),
        files,
        Vec::new(),
    )
}

#[test]
fn plan_file_operation_group_should_plan_copy_skip_for_existing_target() {
    let (root, worktree) = temp_workspace("copy-skip");
    fs::write(root.join(".env"), "new\n").expect("source should be written");
    fs::write(worktree.join(".env"), "old\n").expect("target should be written");
    let operation = operation(FileOperationKind::Copy, &root, &worktree, ".env", ".env");
    let plan = plan(&root, &worktree, vec![operation.clone()]);

    let group = plan_file_operation_group(&plan, &operation, FilePlanningOptions::default())
        .expect("copy should plan");

    assert_eq!(group.actions.len(), 1);
    assert!(matches!(
        &group.actions[0],
        FileAction::Skip { target, reason, .. }
            if target == Path::new(".env") && reason == "target exists"
    ));
    assert_eq!(fs::read_to_string(worktree.join(".env")).unwrap(), "old\n");
}

#[test]
fn plan_file_operation_group_should_plan_forced_copy_replacement() {
    let (root, worktree) = temp_workspace("copy-force");
    fs::write(root.join(".env"), "new\n").expect("source should be written");
    fs::write(worktree.join(".env"), "old\n").expect("target should be written");
    let operation = operation(FileOperationKind::Copy, &root, &worktree, ".env", ".env");
    let plan = plan(&root, &worktree, vec![operation.clone()]);

    let group = plan_file_operation_group(
        &plan,
        &operation,
        FilePlanningOptions {
            force: true,
            ..FilePlanningOptions::default()
        },
    )
    .expect("forced copy should plan");

    assert!(matches!(
        &group.actions[..],
        [FileAction::CopyFile { target, replace: true, .. }]
            if target == Path::new(".env")
    ));
    assert_eq!(fs::read_to_string(worktree.join(".env")).unwrap(), "old\n");
}

#[test]
fn plan_file_operation_group_should_reject_invalid_ignore_pattern() {
    let (root, worktree) = temp_workspace("invalid-ignore");
    fs::create_dir_all(root.join("shared")).expect("source dir should be created");
    let operation = operation(
        FileOperationKind::Copy,
        &root,
        &worktree,
        "shared",
        "shared",
    )
    .with_ignore(vec!["{a,b".to_owned()]);
    let plan = plan(&root, &worktree, vec![operation.clone()]);

    let error = plan_file_operation_group(&plan, &operation, FilePlanningOptions::default())
        .expect_err("invalid ignore pattern should fail planning");

    let Error::FileOperationInvalid { operation, message } = error else {
        panic!("expected an invalid file operation error, got {error:?}");
    };
    assert_eq!(operation, "copy");
    assert_eq!(
        message,
        "invalid ignore pattern `{a,b`: unclosed brace group; escape a literal `{` as `\\{`"
    );
}

fn action_targets(actions: &[FileAction]) -> Vec<String> {
    actions
        .iter()
        .map(|action| display_target(action).replace('\\', "/"))
        .collect()
}

fn display_target(action: &FileAction) -> String {
    match action {
        FileAction::CopyFile { target, .. } => format!("copy {}", target.display()),
        FileAction::CreateDirectory { target, .. } => format!("mkdir {}", target.display()),
        FileAction::CreateSymlink { target, .. } => format!("symlink {}", target.display()),
        FileAction::RepairMetadata { target, .. } => format!("metadata {}", target.display()),
        FileAction::Delete { target, .. } => format!("delete {}", target.display()),
        FileAction::Skip { target, .. } => format!("skip {}", target.display()),
        FileAction::Warning { path, .. } => format!("warning {}", path.display()),
    }
}

#[test]
fn include_should_narrow_directory_copy_to_matching_paths() {
    let (root, worktree) = temp_workspace("include-narrow");
    fs::create_dir_all(root.join("shared/docs")).expect("docs should be created");
    fs::create_dir_all(root.join("shared/src")).expect("src should be created");
    fs::write(root.join("shared/docs/guide.md"), "guide\n").expect("file should be written");
    fs::write(root.join("shared/src/main.rs"), "fn main() {}\n").expect("file should be written");
    fs::write(root.join("shared/README"), "readme\n").expect("file should be written");
    let operation = operation(
        FileOperationKind::Copy,
        &root,
        &worktree,
        "shared",
        "shared",
    )
    .with_include(vec!["docs/**".to_owned()]);
    let plan = plan(&root, &worktree, vec![operation.clone()]);

    let group = plan_file_operation_group(&plan, &operation, FilePlanningOptions::default())
        .expect("include copy should plan");

    let targets = action_targets(&group.actions);
    assert!(targets.contains(&"copy shared/docs/guide.md".to_owned()));
    assert!(targets.contains(&"mkdir shared/docs".to_owned()));
    assert!(targets.contains(&"mkdir shared".to_owned()));
    assert!(
        !targets
            .iter()
            .any(|t| t.contains("src") || t.contains("README")),
        "non-included paths should get no actions: {targets:?}"
    );
}

#[test]
fn include_directory_match_should_include_whole_subtree() {
    let (root, worktree) = temp_workspace("include-subtree");
    fs::create_dir_all(root.join("shared/docs/nested")).expect("nested should be created");
    fs::write(root.join("shared/docs/nested/deep.md"), "deep\n").expect("file should be written");
    let operation = operation(
        FileOperationKind::Copy,
        &root,
        &worktree,
        "shared",
        "shared",
    )
    .with_include(vec!["docs".to_owned()]);
    let plan = plan(&root, &worktree, vec![operation.clone()]);

    let group = plan_file_operation_group(&plan, &operation, FilePlanningOptions::default())
        .expect("include copy should plan");

    assert!(action_targets(&group.actions).contains(&"copy shared/docs/nested/deep.md".to_owned()));
}

#[test]
fn include_should_create_included_empty_directory() {
    let (root, worktree) = temp_workspace("include-empty-dir");
    fs::create_dir_all(root.join("shared/empty")).expect("empty dir should be created");
    fs::write(root.join("shared/other.txt"), "other\n").expect("file should be written");
    let operation = operation(
        FileOperationKind::Copy,
        &root,
        &worktree,
        "shared",
        "shared",
    )
    .with_include(vec!["empty/".to_owned()]);
    let plan = plan(&root, &worktree, vec![operation.clone()]);

    let group = plan_file_operation_group(&plan, &operation, FilePlanningOptions::default())
        .expect("include copy should plan");

    let targets = action_targets(&group.actions);
    assert!(targets.contains(&"mkdir shared/empty".to_owned()));
    assert!(!targets.iter().any(|t| t.contains("other.txt")));
}

#[test]
fn include_should_not_filter_top_level_file_source() {
    let (root, worktree) = temp_workspace("include-file-source");
    fs::write(root.join(".env"), "TOKEN=1\n").expect("source should be written");
    let operation = operation(FileOperationKind::Copy, &root, &worktree, ".env", ".env")
        .with_include(vec!["docs/**".to_owned()]);
    let plan = plan(&root, &worktree, vec![operation.clone()]);

    let group = plan_file_operation_group(&plan, &operation, FilePlanningOptions::default())
        .expect("file source copy should plan");

    assert!(matches!(
        &group.actions[..],
        [FileAction::CopyFile { target, .. }] if target == Path::new(".env")
    ));
}

#[test]
fn include_and_ignore_should_gate_independently() {
    let (root, worktree) = temp_workspace("include-ignore-gates");
    fs::create_dir_all(root.join("shared/docs")).expect("docs should be created");
    fs::create_dir_all(root.join("shared/src")).expect("src should be created");
    fs::write(root.join("shared/docs/keep.md"), "keep\n").expect("file should be written");
    fs::write(root.join("shared/docs/drop.log"), "drop\n").expect("file should be written");
    fs::write(root.join("shared/src/rescued.md"), "rescued\n").expect("file should be written");
    let operation = operation(
        FileOperationKind::Copy,
        &root,
        &worktree,
        "shared",
        "shared",
    )
    .with_include(vec!["docs/**".to_owned()])
    // The negation re-includes for the ignore gate, but src/rescued.md still
    // fails the include gate and must not be copied.
    .with_ignore(vec!["**/*.log".to_owned(), "!src/rescued.md".to_owned()]);
    let plan = plan(&root, &worktree, vec![operation.clone()]);

    let group = plan_file_operation_group(&plan, &operation, FilePlanningOptions::default())
        .expect("include copy should plan");

    let targets = action_targets(&group.actions);
    assert!(targets.contains(&"copy shared/docs/keep.md".to_owned()));
    assert!(!targets.iter().any(|t| t.contains("drop.log")));
    assert!(!targets.iter().any(|t| t.contains("rescued.md")));
}

#[test]
fn include_should_reject_invalid_glob_patterns() {
    let (root, worktree) = temp_workspace("include-invalid-glob");
    fs::create_dir_all(root.join("shared")).expect("source dir should be created");
    let operation = operation(
        FileOperationKind::Copy,
        &root,
        &worktree,
        "shared",
        "shared",
    )
    .with_include(vec!["{a,b".to_owned()]);
    let plan = plan(&root, &worktree, vec![operation.clone()]);

    let error = plan_file_operation_group(&plan, &operation, FilePlanningOptions::default())
        .expect_err("invalid include pattern should fail planning");

    assert!(
        error
            .to_string()
            .contains("invalid include pattern `{a,b`: unclosed brace group")
    );
}

#[test]
fn manual_plans_should_name_cli_flags_in_pattern_errors() {
    let (root, worktree) = temp_workspace("manual-invalid-patterns");
    fs::create_dir_all(root.join("shared")).expect("source dir should be created");
    let base = operation(
        FileOperationKind::Copy,
        &root,
        &worktree,
        "shared",
        "shared",
    );
    for (operation, expected) in [
        (
            base.clone()
                .with_ignore(vec!["tmp".to_owned(), "x[z-a]".to_owned()]),
            "invalid --ignore pattern `x[z-a]`: invalid range; 'z' > 'a'",
        ),
        (
            base.with_include(vec!["{a,b".to_owned()]),
            "invalid --include pattern `{a,b`: unclosed brace group",
        ),
    ] {
        let plan = ActionPlan::from_parts_unchecked(
            context(&root, &worktree),
            PlanOrigin::Manual {
                operation: FileOperationKind::Copy,
            },
            None,
            vec![operation.clone()],
            Vec::new(),
        );

        let error = plan_file_operation_group(&plan, &operation, FilePlanningOptions::default())
            .expect_err("invalid manual pattern should fail planning");

        assert!(error.to_string().contains(expected), "{error}");
    }
}

#[test]
fn include_should_reject_inert_patterns_during_planning() {
    let (root, worktree) = temp_workspace("include-inert-patterns");
    fs::create_dir_all(root.join("shared")).expect("source dir should be created");

    for (pattern, message) in [
        (
            "!docs",
            "include pattern `!docs` uses `!` negation; use `ignore` to exclude paths",
        ),
        ("", "include pattern \"\" is blank"),
        (
            "# comment",
            "include pattern `# comment` is a gitignore comment",
        ),
    ] {
        let operation = operation(
            FileOperationKind::Copy,
            &root,
            &worktree,
            "shared",
            "shared",
        )
        .with_include(vec![pattern.to_owned()]);
        let manifest_plan = plan(&root, &worktree, vec![operation.clone()]);
        let manual_plan = ActionPlan::from_parts_unchecked(
            context(&root, &worktree),
            PlanOrigin::Manual {
                operation: FileOperationKind::Copy,
            },
            None,
            vec![operation.clone()],
            Vec::new(),
        );

        for (plan, expected) in [
            (manifest_plan, format!("copy file operation: {message}")),
            (
                manual_plan,
                format!(
                    "copy file operation: --{}",
                    message.replace("`ignore`", "`--ignore`")
                ),
            ),
        ] {
            let error =
                plan_file_operation_group(&plan, &operation, FilePlanningOptions::default())
                    .expect_err("inert include pattern should fail planning");

            assert!(
                error.to_string().contains(&expected),
                "pattern {pattern:?} should mention {expected}: {error}"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn include_should_not_read_pruned_directories() {
    use std::os::unix::fs::PermissionsExt;

    let (root, worktree) = temp_workspace("include-pruned-unreadable");
    fs::create_dir_all(root.join("shared/docs")).expect("docs should be created");
    fs::create_dir_all(root.join("shared/secret")).expect("secret should be created");
    fs::write(root.join("shared/docs/guide.md"), "guide\n").expect("file should be written");
    fs::set_permissions(
        root.join("shared/secret"),
        fs::Permissions::from_mode(0o000),
    )
    .expect("permissions should change");

    let filtered = operation(
        FileOperationKind::Copy,
        &root,
        &worktree,
        "shared",
        "shared",
    )
    .with_include(vec!["docs/**".to_owned()]);
    let filtered_plan = plan(&root, &worktree, vec![filtered.clone()]);
    let result =
        plan_file_operation_group(&filtered_plan, &filtered, FilePlanningOptions::default());

    let unfiltered = operation(
        FileOperationKind::Copy,
        &root,
        &worktree,
        "shared",
        "shared",
    );
    let unfiltered_plan = plan(&root, &worktree, vec![unfiltered.clone()]);
    let unfiltered_result = plan_file_operation_group(
        &unfiltered_plan,
        &unfiltered,
        FilePlanningOptions::default(),
    );

    fs::set_permissions(
        root.join("shared/secret"),
        fs::Permissions::from_mode(0o755),
    )
    .expect("permissions should restore");

    let group = result.expect("plan should prune the unreadable non-viable directory");
    assert!(action_targets(&group.actions).contains(&"copy shared/docs/guide.md".to_owned()));
    unfiltered_result.expect_err("unfiltered plan should fail reading the directory");
}

#[cfg(unix)]
#[test]
fn sync_should_repair_drifted_ancestor_metadata_for_unchanged_included_descendant() {
    use std::os::unix::fs::PermissionsExt;

    let (root, worktree) = temp_workspace("include-ancestor-metadata");
    fs::create_dir_all(root.join("shared/a/b")).expect("source tree should be created");
    fs::write(root.join("shared/a/b/file"), "same\n").expect("source file should be written");
    fs::create_dir_all(worktree.join("shared/a/b")).expect("target tree should be created");
    fs::write(worktree.join("shared/a/b/file"), "same\n").expect("target file should be written");
    fs::set_permissions(root.join("shared/a"), fs::Permissions::from_mode(0o755))
        .expect("source permissions should change");
    fs::set_permissions(worktree.join("shared/a"), fs::Permissions::from_mode(0o777))
        .expect("target permissions should change");

    let operation = operation(
        FileOperationKind::Sync,
        &root,
        &worktree,
        "shared",
        "shared",
    )
    .with_compare(Some(crate::SyncCompare::Checksum))
    .with_include(vec!["a/b/file".to_owned()]);
    let plan = plan(&root, &worktree, vec![operation.clone()]);

    let group = plan_file_operation_group(&plan, &operation, FilePlanningOptions::default())
        .expect("include sync should plan");

    let targets = action_targets(&group.actions);
    assert!(
        targets.contains(&"metadata shared/a".to_owned()),
        "drifted ancestor should be repaired: {targets:?}"
    );
    assert!(!targets.iter().any(|t| t.starts_with("copy")));
}

#[test]
fn include_matched_but_ignored_files_should_not_materialize_parents() {
    let (root, worktree) = temp_workspace("include-ignored-no-scaffold");
    fs::create_dir_all(root.join("shared/data")).expect("data should be created");
    fs::create_dir_all(root.join("shared/docs")).expect("docs should be created");
    fs::write(root.join("shared/data/cache.log"), "log\n").expect("file should be written");
    fs::write(root.join("shared/docs/guide.md"), "guide\n").expect("file should be written");
    let operation = operation(
        FileOperationKind::Copy,
        &root,
        &worktree,
        "shared",
        "shared",
    )
    // cache.log matches include but is removed by ignore, so it is not in
    // scope and must not materialize its parent directory.
    .with_include(vec!["**/*.log".to_owned(), "docs/**".to_owned()])
    .with_ignore(vec!["**/*.log".to_owned()]);
    let plan = plan(&root, &worktree, vec![operation.clone()]);

    let group = plan_file_operation_group(&plan, &operation, FilePlanningOptions::default())
        .expect("include copy should plan");

    let targets = action_targets(&group.actions);
    assert!(targets.contains(&"copy shared/docs/guide.md".to_owned()));
    assert!(
        !targets.iter().any(|t| t.contains("shared/data")),
        "parent of an include-matched but ignored file should not be created: {targets:?}"
    );
}

#[cfg(unix)]
#[test]
fn include_should_not_traverse_non_viable_ignored_directories_with_negation() {
    use std::os::unix::fs::PermissionsExt;

    let (root, worktree) = temp_workspace("include-ignored-negation-pruned");
    fs::create_dir_all(root.join("shared/docs")).expect("docs should be created");
    fs::create_dir_all(root.join("shared/blocked")).expect("blocked should be created");
    fs::write(root.join("shared/docs/guide.md"), "guide\n").expect("file should be written");
    fs::set_permissions(
        root.join("shared/blocked"),
        fs::Permissions::from_mode(0o000),
    )
    .expect("permissions should change");

    let operation = operation(
        FileOperationKind::Copy,
        &root,
        &worktree,
        "shared",
        "shared",
    )
    .with_include(vec!["docs/**".to_owned()])
    // The negation forces conservative traversal of ignored directories, but
    // the include gate cannot pass under `blocked`, so it must stay pruned.
    .with_ignore(vec!["blocked/".to_owned(), "!blocked/keep".to_owned()]);
    let plan = plan(&root, &worktree, vec![operation.clone()]);

    let result = plan_file_operation_group(&plan, &operation, FilePlanningOptions::default());

    fs::set_permissions(
        root.join("shared/blocked"),
        fs::Permissions::from_mode(0o755),
    )
    .expect("permissions should restore");

    let group = result.expect("non-viable ignored directory should not be traversed");
    assert!(action_targets(&group.actions).contains(&"copy shared/docs/guide.md".to_owned()));
}

fn sync_delete_operation(root: &Path, worktree: &Path, ignore: &[&str]) -> PlannedFileOperation {
    operation(FileOperationKind::Sync, root, worktree, "shared", "shared")
        .with_compare(Some(crate::SyncCompare::Checksum))
        .with_delete(Some(true))
        .with_ignore(ignore.iter().map(ToString::to_string).collect())
}

fn write_files(root: &Path, files: &[&str]) {
    for file in files {
        let path = root.join(file);
        fs::create_dir_all(path.parent().expect("file should have a parent"))
            .expect("parent should be created");
        fs::write(path, "same\n").expect("file should be written");
    }
}

#[test]
fn sync_delete_should_plan_each_deletion_once_across_nested_ignored_directories() {
    let (root, worktree) = temp_workspace("delete-once");
    write_files(
        &root.join("shared"),
        &[
            "vendor/f",
            "vendor/keep/f",
            "vendor/keep/tmp/f",
            "vendor/keep/tmp/back/f",
        ],
    );
    write_files(
        &worktree.join("shared"),
        &[
            "extra/f",
            "mixed/f",
            "mixed/vendor/f",
            "vendor/f",
            "vendor/mine",
            "vendor/only/mine",
            "vendor/keep/extra",
            "vendor/keep/f",
            "vendor/keep/whole/f",
            "vendor/keep/tmp/f",
            "vendor/keep/tmp/mine",
            "vendor/keep/tmp/back/extra",
            "vendor/keep/tmp/back/f",
        ],
    );
    let operation = sync_delete_operation(
        &root,
        &worktree,
        &[
            "vendor",
            "!vendor/keep",
            "vendor/keep/tmp",
            "!vendor/keep/tmp/back",
        ],
    );
    let plan = plan(&root, &worktree, vec![operation.clone()]);

    let group = plan_file_operation_group(&plan, &operation, FilePlanningOptions::default())
        .expect("sync should plan");

    let mut deletions = action_targets(&group.actions)
        .into_iter()
        .filter(|target| target.starts_with("delete "))
        .collect::<Vec<_>>();
    deletions.sort_unstable();
    assert_eq!(
        deletions,
        [
            "delete shared/extra",
            "delete shared/mixed/f",
            "delete shared/vendor/keep/extra",
            "delete shared/vendor/keep/tmp/back/extra",
            "delete shared/vendor/keep/whole",
        ]
    );
}

#[cfg(unix)]
#[test]
fn sync_should_not_repair_metadata_below_ignored_directory_with_unrelated_negation() {
    use std::os::unix::fs::PermissionsExt;

    let (root, worktree) = temp_workspace("ignored-metadata");
    for base in [&root, &worktree] {
        write_files(&base.join("shared"), &["vendor/nested/f"]);
    }
    fs::set_permissions(
        worktree.join("shared/vendor/nested"),
        fs::Permissions::from_mode(0o700),
    )
    .expect("target directory permissions should change");
    fs::set_permissions(
        root.join("shared/vendor/nested"),
        fs::Permissions::from_mode(0o755),
    )
    .expect("source directory permissions should change");
    let operation = sync_delete_operation(&root, &worktree, &["vendor", "!keep"]);
    let plan = plan(&root, &worktree, vec![operation.clone()]);

    let group = plan_file_operation_group(&plan, &operation, FilePlanningOptions::default())
        .expect("sync should plan");

    assert_eq!(action_targets(&group.actions), Vec::<String>::new());
}

#[test]
fn include_should_not_materialize_parents_of_paths_ignored_through_their_directory() {
    let (root, worktree) = temp_workspace("include-inherited-ignore");
    write_files(
        &root.join("shared"),
        &["docs/guide.md", "package/vendor/guide.md"],
    );
    let operation = operation(
        FileOperationKind::Copy,
        &root,
        &worktree,
        "shared",
        "shared",
    )
    .with_include(vec!["**/*.md".to_owned()])
    .with_ignore(vec!["vendor".to_owned(), "!keep".to_owned()]);
    let plan = plan(&root, &worktree, vec![operation.clone()]);

    let group = plan_file_operation_group(&plan, &operation, FilePlanningOptions::default())
        .expect("include copy should plan");

    let targets = action_targets(&group.actions);
    assert!(targets.contains(&"copy shared/docs/guide.md".to_owned()));
    assert!(
        !targets.iter().any(|target| target.contains("package")),
        "parent of an ignored path should not be created: {targets:?}"
    );
}

#[cfg(unix)]
#[test]
fn copy_should_not_inspect_target_below_ignored_directory_without_in_scope_paths() {
    use std::os::unix::fs::PermissionsExt;

    let (root, worktree) = temp_workspace("ignored-unreadable-target");
    write_files(&root.join("shared"), &["vendor/nested/f"]);
    let blocked = worktree.join("shared/vendor");
    fs::create_dir_all(&blocked).expect("target directory should be created");
    fs::set_permissions(&blocked, fs::Permissions::from_mode(0o000))
        .expect("permissions should change");
    let operation = operation(
        FileOperationKind::Copy,
        &root,
        &worktree,
        "shared",
        "shared",
    )
    .with_ignore(vec!["vendor".to_owned(), "!keep".to_owned()]);
    let plan = plan(&root, &worktree, vec![operation.clone()]);

    let result = plan_file_operation_group(&plan, &operation, FilePlanningOptions::default());

    fs::set_permissions(&blocked, fs::Permissions::from_mode(0o755))
        .expect("permissions should restore");
    let group = result.expect("copy should not need the ignored target directory");
    assert_eq!(action_targets(&group.actions), Vec::<String>::new());
}

#[test]
fn reincluded_path_should_reject_ignored_target_parent_that_is_not_a_directory() {
    for (kind, expected) in [
        ("symlink", "target parent is a symlink"),
        ("file", "target parent is not a directory"),
    ] {
        let (root, worktree) = temp_workspace(&format!("ignored-target-parent-{kind}"));
        write_files(&root.join("shared"), &["vendor/nested/keep"]);
        let outside = worktree.with_file_name("outside");
        write_files(&outside, &["linked/nested/keep"]);
        let blocked = outside.join("shared/vendor");
        fs::create_dir(outside.join("shared")).expect("target directory should be created");
        if kind == "symlink" {
            symlink_dir(outside.join("linked"), &blocked).expect("symlink should be created");
        } else {
            fs::write(&blocked, "local\n").expect("target file should be written");
        }

        for operation_kind in [FileOperationKind::Copy, FileOperationKind::Sync] {
            // Validation allows a target outside the worktree when configured,
            // so the check must not depend on the worktree path.
            let target = outside.join("shared");
            let target = target.to_str().expect("target should be UTF-8");
            let operation = operation(operation_kind, &root, &worktree, "shared", target)
                .with_ignore(vec!["vendor".to_owned(), "!vendor/nested/keep".to_owned()]);
            let plan = plan(&root, &worktree, vec![operation.clone()]);

            let error =
                plan_file_operation_group(&plan, &operation, FilePlanningOptions::default())
                    .expect_err("target parent should be rejected");

            assert!(
                matches!(
                    &error,
                    Error::FileOperationConflict { path, message, .. }
                        if path == &blocked && message == expected
                ),
                "{operation_kind:?} below a {kind}: {error:?}"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn sync_should_not_repair_metadata_of_ignored_target_with_another_spelling() {
    use std::os::unix::fs::PermissionsExt;

    let (root, worktree) = temp_workspace("alias-metadata");
    if !case_aliases(&worktree) {
        return;
    }
    write_files(&root.join("shared"), &["Local.env", "Vendor/f"]);
    write_files(&worktree.join("shared"), &["local.env", "vendor/f"]);
    for (path, mode) in [
        (root.join("shared/Local.env"), 0o644),
        (root.join("shared/Vendor/f"), 0o644),
        (root.join("shared/Vendor"), 0o755),
        (worktree.join("shared/local.env"), 0o600),
        (worktree.join("shared/vendor/f"), 0o600),
        (worktree.join("shared/vendor"), 0o700),
    ] {
        fs::set_permissions(path, fs::Permissions::from_mode(mode))
            .expect("permissions should change");
    }
    let operation = sync_delete_operation(&root, &worktree, &["vendor", "local.env"]);
    let plan = plan(&root, &worktree, vec![operation.clone()]);

    let group = plan_file_operation_group(&plan, &operation, FilePlanningOptions::default())
        .expect("sync should plan");

    assert_eq!(action_targets(&group.actions), Vec::<String>::new());
}

#[test]
fn sync_delete_should_plan_each_deletion_once_across_nested_target_aliases() {
    let (root, worktree) = temp_workspace("alias-delete-once");
    if !case_aliases(&worktree) {
        return;
    }
    write_files(
        &root.join("shared"),
        &[
            "Vendor/f",
            "Vendor/Keep/f",
            "Vendor/Keep/Tmp/f",
            "Vendor/Keep/Tmp/Back/f",
        ],
    );
    write_files(
        &worktree.join("shared"),
        &[
            "extra/f",
            "vendor/f",
            "vendor/mine",
            "vendor/only/mine",
            "vendor/keep/extra",
            "vendor/keep/f",
            "vendor/keep/source-spelled",
            "vendor/keep/target-spelled",
            "vendor/keep/whole/f",
            "vendor/keep/tmp/f",
            "vendor/keep/tmp/gone",
            "vendor/keep/tmp/mine",
            "vendor/keep/tmp/back/extra",
            "vendor/keep/tmp/back/f",
        ],
    );
    let operation = sync_delete_operation(
        &root,
        &worktree,
        &[
            "vendor",
            "!vendor/keep",
            "vendor/keep/tmp",
            "!vendor/keep/tmp/back",
            "!vendor/keep/tmp/gone",
            "/Vendor/Keep/source-spelled",
            "/vendor/keep/target-spelled",
        ],
    );
    let plan = plan(&root, &worktree, vec![operation.clone()]);

    let group = plan_file_operation_group(&plan, &operation, FilePlanningOptions::default())
        .expect("sync should plan");

    let mut deletions = action_targets(&group.actions)
        .into_iter()
        .filter(|target| target.starts_with("delete "))
        .collect::<Vec<_>>();
    deletions.sort_unstable();
    assert_eq!(
        deletions,
        [
            "delete shared/Vendor/Keep/Tmp/Back/extra",
            "delete shared/Vendor/Keep/extra",
            "delete shared/Vendor/Keep/tmp/gone",
            "delete shared/Vendor/Keep/whole",
            "delete shared/extra",
        ]
    );
}

#[test]
fn include_should_not_materialize_parents_of_paths_ignored_under_the_target_spelling() {
    let (root, worktree) = temp_workspace("alias-include");
    if !case_aliases(&worktree) {
        return;
    }
    write_files(&root.join("shared"), &["Vendor/docs/guide.md"]);
    write_files(&worktree.join("shared"), &["vendor/mine"]);
    let operation = operation(
        FileOperationKind::Copy,
        &root,
        &worktree,
        "shared",
        "shared",
    )
    .with_include(vec!["**/*.md".to_owned()])
    // `docs` itself is not ignored, so only the scan for in-scope descendants
    // keeps it from being created.
    .with_ignore(vec![
        "vendor".to_owned(),
        "!vendor/docs".to_owned(),
        "/vendor/docs/*".to_owned(),
    ]);
    let plan = plan(&root, &worktree, vec![operation.clone()]);

    let group = plan_file_operation_group(&plan, &operation, FilePlanningOptions::default())
        .expect("include copy should plan");

    assert_eq!(action_targets(&group.actions), Vec::<String>::new());
}

#[cfg(unix)]
#[test]
fn include_should_not_look_below_directory_ignored_under_the_target_spelling() {
    use std::os::unix::fs::PermissionsExt;

    let (root, worktree) = temp_workspace("alias-include-scan");
    if !case_aliases(&worktree) {
        return;
    }
    write_files(&root.join("shared"), &["docs/Vendor/File.md"]);
    let docs = worktree.join("shared/docs");
    write_files(&docs, &["vendor/file.md"]);
    // The name that `File.md` reaches is ambiguous, but nothing needs it.
    fs::hard_link(docs.join("vendor/file.md"), docs.join("vendor/other"))
        .expect("hard link should be created");
    // Drifted metadata shows whether `docs` counts as a needed parent.
    for (path, mode) in [(root.join("shared/docs"), 0o755), (docs, 0o700)] {
        fs::set_permissions(path, fs::Permissions::from_mode(mode))
            .expect("permissions should change");
    }
    let operation = operation(
        FileOperationKind::Sync,
        &root,
        &worktree,
        "shared",
        "shared",
    )
    .with_include(vec!["**/*.md".to_owned()])
    .with_ignore(vec!["vendor/".to_owned()]);
    let plan = plan(&root, &worktree, vec![operation.clone()]);

    let group = plan_file_operation_group(&plan, &operation, FilePlanningOptions::default())
        .expect("sync should plan");

    assert_eq!(action_targets(&group.actions), Vec::<String>::new());
}

#[test]
fn ambiguous_target_alias_should_be_a_conflict() {
    let (root, worktree) = temp_workspace("alias-ambiguous");
    if !case_aliases(&worktree) {
        return;
    }
    write_files(&root.join("shared"), &["conf/Local.env"]);
    let target = worktree.join("shared/conf");
    write_files(&target, &["local.env"]);
    fs::hard_link(target.join("local.env"), target.join("other.env"))
        .expect("hard link should be created");
    let copy = operation(
        FileOperationKind::Copy,
        &root,
        &worktree,
        "shared",
        "shared",
    )
    .with_ignore(vec!["unrelated".to_owned()]);

    for operation in [
        copy.clone(),
        copy.with_include(vec!["**/Local.env".to_owned()]),
        // Without ignore rules, only the search for target-only paths needs the
        // name.
        sync_delete_operation(&root, &worktree, &[]),
    ] {
        let plan = plan(&root, &worktree, vec![operation.clone()]);

        let error = plan_file_operation_group(&plan, &operation, FilePlanningOptions::default())
            .expect_err("ambiguous name should be rejected");

        assert!(
            matches!(
                &error,
                Error::FileOperationConflict { path, message, .. }
                    if path == &target.join("Local.env")
                        && message == "target name is ambiguous between several hard links"
            ),
            "{error:?}"
        );
    }
}

#[test]
fn symlinked_target_parent_should_be_a_conflict_without_lookups_below_it() {
    let (root, worktree) = temp_workspace("symlink-loop-parent");
    write_files(&root.join("shared"), &["vendor/nested/keep"]);
    fs::create_dir(worktree.join("shared")).expect("target directory should be created");
    // Looking up any name below a symlink to itself is an I/O error.
    let looped = worktree.join("shared/vendor");
    symlink_dir("vendor", &looped).expect("symlink should be created");
    let operation = operation(
        FileOperationKind::Copy,
        &root,
        &worktree,
        "shared",
        "shared",
    )
    .with_ignore(vec!["vendor".to_owned(), "!vendor/nested/keep".to_owned()]);
    let plan = plan(&root, &worktree, vec![operation.clone()]);

    let error = plan_file_operation_group(&plan, &operation, FilePlanningOptions::default())
        .expect_err("symlinked target parent should be rejected");

    assert!(
        matches!(
            &error,
            Error::FileOperationConflict { path, message, .. }
                if path == &looped && message == "target parent is a symlink"
        ),
        "{error:?}"
    );
}
