use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use super::*;
use crate::file_actions::{
    FileAction, MetadataPolicy, MetadataTarget, PlannedFileOperationActions,
};
use crate::test_support::symlink_dir;
#[cfg(unix)]
use crate::test_support::{FOREIGN_FILE, foreign_owner_error};
use crate::{ActionPlan, FileOperationKind, OutputEvent, PlanOrigin, Reporter, Worktree};

#[derive(Default)]
struct VecReporter {
    events: Vec<OutputEvent>,
}

impl Reporter for VecReporter {
    fn report(&mut self, event: OutputEvent) -> std::io::Result<()> {
        self.events.push(event);
        Ok(())
    }
}

fn temp_workspace(name: &str) -> (PathBuf, PathBuf) {
    let id = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock should be after Unix epoch")
        .as_nanos();
    let base = std::env::temp_dir().join(format!("treeboot-file-execution-{name}-{id}"));
    let root = base.join("root");
    let worktree = base.join("worktree");

    fs::create_dir_all(&root).expect("root should be created");
    fs::create_dir_all(&worktree).expect("worktree should be created");

    (root, worktree)
}

fn aliased_workspace(name: &str) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
    let (root, worktree) = temp_workspace(name);
    let base = root.parent().expect("root should have parent");
    let alias = base.join("alias");
    symlink_dir(base, &alias).expect("workspace alias should be created");

    let alias_root = alias.join("root");
    let alias_worktree = alias.join("worktree");

    (root, worktree, alias_root, alias_worktree)
}

fn context(root_path: &Path, worktree_path: &Path) -> Worktree {
    Worktree::from_parts(
        root_path.to_path_buf(),
        worktree_path.to_path_buf(),
        "main".to_owned(),
        BTreeMap::from([("TREEBOOT_ROOT_PATH".to_owned(), OsString::from(root_path))]),
    )
}

fn plan(root: &Path, worktree: &Path) -> ActionPlan {
    ActionPlan::from_parts_unchecked(
        context(root, worktree),
        PlanOrigin::Manifest {
            path: worktree.join(".treeboot.toml"),
        },
        Some(worktree.join(".treeboot.toml")),
        Vec::new(),
        Vec::new(),
    )
}

fn group(actions: Vec<FileAction>) -> PlannedFileOperationActions {
    PlannedFileOperationActions {
        operation: FileOperationKind::Copy,
        source: PathBuf::from("source"),
        target: PathBuf::from("target"),
        expanded: true,
        actions,
    }
}

#[test]
fn execute_file_operation_group_should_report_verbose_dry_run_actions() {
    let (root, worktree) = temp_workspace("verbose-dry-run");
    let plan = plan(&root, &worktree);
    let actions = group(vec![
        FileAction::CreateDirectory {
            operation: FileOperationKind::Copy,
            source: PathBuf::from("shared"),
            target: PathBuf::from("shared"),
            target_path: worktree.join("shared"),
        },
        FileAction::CopyFile {
            operation: FileOperationKind::Copy,
            source: PathBuf::from(".env"),
            target: PathBuf::from(".env"),
            source_path: root.join(".env"),
            source_in_root: true,
            target_path: worktree.join(".env"),
            metadata_policy: MetadataPolicy::default(),
            replace: false,
        },
        FileAction::CreateSymlink {
            operation: FileOperationKind::Symlink,
            source: PathBuf::from("tool"),
            target: PathBuf::from(".tool"),
            target_path: worktree.join(".tool"),
            preserved_source_path: None,
            link_target: PathBuf::from("tool"),
            final_target: root.join("tool"),
            target_is_dir: false,
            replace: false,
        },
        FileAction::RepairMetadata {
            operation: FileOperationKind::Sync,
            source: PathBuf::from("source"),
            target: PathBuf::from("target"),
            source_path: root.join("source"),
            target_path: worktree.join("target"),
            metadata_policy: MetadataPolicy::default(),
            target_kind: MetadataTarget::File,
            report: true,
        },
        FileAction::RepairMetadata {
            operation: FileOperationKind::Sync,
            source: PathBuf::from("quiet-source"),
            target: PathBuf::from("quiet-target"),
            source_path: root.join("quiet-source"),
            target_path: worktree.join("quiet-target"),
            metadata_policy: MetadataPolicy::default(),
            target_kind: MetadataTarget::File,
            report: false,
        },
        FileAction::Delete {
            target: PathBuf::from("old"),
            target_path: worktree.join("old"),
        },
        FileAction::Skip {
            operation: FileOperationKind::Copy,
            target: PathBuf::from("existing"),
            reason: "target exists".to_owned(),
        },
        FileAction::Warning {
            path: PathBuf::from("link"),
            reason: "symlink target does not exist".to_owned(),
        },
    ]);
    let mut reporter = VecReporter::default();

    let action_count = execute_file_operation_group(
        &plan,
        &actions,
        FileExecutionOptions {
            dry_run: true,
            verbose: true,
        },
        &mut reporter,
    )
    .expect("dry-run execution should report");

    assert_eq!(action_count, 6);
    assert_eq!(
        reporter.events,
        vec![
            OutputEvent::FileWouldApply {
                operation: FileOperationKind::Copy,
                source: PathBuf::from("shared"),
                target: PathBuf::from("shared"),
            },
            OutputEvent::FileWouldApply {
                operation: FileOperationKind::Copy,
                source: PathBuf::from(".env"),
                target: PathBuf::from(".env"),
            },
            OutputEvent::FileWouldApply {
                operation: FileOperationKind::Symlink,
                source: PathBuf::from("tool"),
                target: PathBuf::from(".tool"),
            },
            OutputEvent::FileMetadataWouldApply {
                source: PathBuf::from("source"),
                target: PathBuf::from("target"),
            },
            OutputEvent::FileWouldDelete {
                path: PathBuf::from("old"),
            },
            OutputEvent::FileWouldSkip {
                operation: FileOperationKind::Copy,
                target: PathBuf::from("existing"),
                reason: "target exists".to_owned(),
            },
            OutputEvent::FileWarning {
                path: PathBuf::from("link"),
                reason: "symlink target does not exist".to_owned(),
            },
        ]
    );
}

#[test]
fn execute_file_operation_group_should_apply_verbose_file_actions() {
    let (root, worktree) = temp_workspace("verbose-apply");
    fs::write(root.join(".env"), "TOKEN=1\n").expect("source should be written");
    let plan = plan(&root, &worktree);
    let actions = group(vec![
        FileAction::CreateDirectory {
            operation: FileOperationKind::Copy,
            source: PathBuf::from("shared"),
            target: PathBuf::from("shared"),
            target_path: worktree.join("shared"),
        },
        FileAction::CopyFile {
            operation: FileOperationKind::Copy,
            source: PathBuf::from(".env"),
            target: PathBuf::from(".env"),
            source_path: root.join(".env"),
            source_in_root: true,
            target_path: worktree.join(".env"),
            metadata_policy: MetadataPolicy::default(),
            replace: false,
        },
        FileAction::CreateSymlink {
            operation: FileOperationKind::Symlink,
            source: PathBuf::from(".env"),
            target: PathBuf::from(".env.link"),
            target_path: worktree.join(".env.link"),
            preserved_source_path: None,
            link_target: PathBuf::from(".env"),
            final_target: worktree.join(".env"),
            target_is_dir: false,
            replace: false,
        },
    ]);
    let mut reporter = VecReporter::default();

    let action_count = execute_file_operation_group(
        &plan,
        &actions,
        FileExecutionOptions {
            dry_run: false,
            verbose: true,
        },
        &mut reporter,
    )
    .expect("verbose execution should apply actions");

    assert_eq!(action_count, 3);
    assert_eq!(
        fs::read_to_string(worktree.join(".env")).unwrap(),
        "TOKEN=1\n"
    );
    let link_path = worktree.join(".env.link");
    assert!(
        fs::symlink_metadata(&link_path)
            .expect("link metadata should be readable")
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        fs::read_link(&link_path).expect("link target should be readable"),
        PathBuf::from(".env")
    );
    assert_eq!(
        reporter.events,
        vec![
            OutputEvent::FileApplied {
                operation: FileOperationKind::Copy,
                source: PathBuf::from("shared"),
                target: PathBuf::from("shared"),
            },
            OutputEvent::FileApplied {
                operation: FileOperationKind::Copy,
                source: PathBuf::from(".env"),
                target: PathBuf::from(".env"),
            },
            OutputEvent::FileApplied {
                operation: FileOperationKind::Symlink,
                source: PathBuf::from(".env"),
                target: PathBuf::from(".env.link"),
            },
        ]
    );
}

#[test]
fn execute_file_operation_group_should_report_verbose_metadata_delete_skip_and_warning() {
    let (root, worktree) = temp_workspace("verbose-other-actions");
    fs::write(root.join("source"), "source\n").expect("source should be written");
    fs::write(worktree.join("target"), "target\n").expect("target should be written");
    fs::write(worktree.join("old"), "old\n").expect("delete target should be written");
    let plan = plan(&root, &worktree);
    let actions = group(vec![
        FileAction::RepairMetadata {
            operation: FileOperationKind::Sync,
            source: PathBuf::from("source"),
            target: PathBuf::from("target"),
            source_path: root.join("source"),
            target_path: worktree.join("target"),
            metadata_policy: MetadataPolicy::default(),
            target_kind: MetadataTarget::File,
            report: true,
        },
        FileAction::RepairMetadata {
            operation: FileOperationKind::Sync,
            source: PathBuf::from("source"),
            target: PathBuf::from("target"),
            source_path: root.join("source"),
            target_path: worktree.join("target"),
            metadata_policy: MetadataPolicy::default(),
            target_kind: MetadataTarget::File,
            report: false,
        },
        FileAction::Delete {
            target: PathBuf::from("old"),
            target_path: worktree.join("old"),
        },
        FileAction::Skip {
            operation: FileOperationKind::Copy,
            target: PathBuf::from("existing"),
            reason: "target exists".to_owned(),
        },
        FileAction::Warning {
            path: PathBuf::from("link"),
            reason: "symlink target does not exist".to_owned(),
        },
    ]);
    let mut reporter = VecReporter::default();

    let action_count = execute_file_operation_group(
        &plan,
        &actions,
        FileExecutionOptions {
            dry_run: false,
            verbose: true,
        },
        &mut reporter,
    )
    .expect("verbose execution should report non-apply actions");

    assert_eq!(action_count, 3);
    assert!(!worktree.join("old").exists());
    assert_eq!(
        reporter.events,
        vec![
            OutputEvent::FileMetadataApplied {
                source: PathBuf::from("source"),
                target: PathBuf::from("target"),
            },
            OutputEvent::FileDeleted {
                path: PathBuf::from("old"),
            },
            OutputEvent::FileSkipped {
                operation: FileOperationKind::Copy,
                target: PathBuf::from("existing"),
                reason: "target exists".to_owned(),
            },
            OutputEvent::FileWarning {
                path: PathBuf::from("link"),
                reason: "symlink target does not exist".to_owned(),
            },
        ]
    );
}

#[test]
fn execute_file_operation_group_should_reject_metadata_repair_through_symlink_parent() {
    let (root, worktree) = temp_workspace("metadata-symlink-parent");
    let outside = worktree
        .parent()
        .expect("worktree should have parent")
        .join("outside-metadata-repair");
    fs::create_dir_all(&outside).expect("outside dir should be created");
    fs::write(root.join("source"), "source\n").expect("source should be written");
    fs::write(outside.join("target"), "outside\n").expect("outside target should be written");
    symlink_dir(&outside, worktree.join("linked"))
        .expect("target parent symlink should be created");
    let plan = plan(&root, &worktree);
    let actions = group(vec![FileAction::RepairMetadata {
        operation: FileOperationKind::Sync,
        source: PathBuf::from("source"),
        target: PathBuf::from("linked/target"),
        source_path: root.join("source"),
        target_path: worktree.join("linked/target"),
        metadata_policy: MetadataPolicy::default(),
        target_kind: MetadataTarget::File,
        report: true,
    }]);
    let mut reporter = VecReporter::default();

    let error = execute_file_operation_group(
        &plan,
        &actions,
        FileExecutionOptions {
            dry_run: false,
            verbose: true,
        },
        &mut reporter,
    )
    .expect_err("metadata repair through a symlink parent should fail");

    assert!(error.to_string().contains("target parent is a symlink"));
    assert_eq!(
        fs::read_to_string(outside.join("target")).expect("outside target should remain readable"),
        "outside\n"
    );
}

#[test]
fn execute_file_operation_group_should_reject_canonical_target_with_context_alias() {
    let (root, worktree, alias_root, alias_worktree) =
        aliased_workspace("canonical-target-context-alias");
    let outside = worktree
        .parent()
        .expect("worktree should have parent")
        .join("outside-context-alias");
    fs::create_dir_all(&outside).expect("outside dir should be created");
    fs::write(root.join("source"), "source\n").expect("source should be written");
    symlink_dir(&outside, worktree.join("linked"))
        .expect("target parent symlink should be created");
    let target_path = fs::canonicalize(&worktree)
        .expect("worktree should canonicalize")
        .join("linked/target");
    let plan = plan(&alias_root, &alias_worktree);
    let actions = group(vec![FileAction::CopyFile {
        operation: FileOperationKind::Copy,
        source: PathBuf::from("source"),
        target: PathBuf::from("linked/target"),
        source_path: alias_root.join("source"),
        source_in_root: true,
        target_path,
        metadata_policy: MetadataPolicy::default(),
        replace: false,
    }]);
    let mut reporter = VecReporter::default();

    let error = execute_file_operation_group(
        &plan,
        &actions,
        FileExecutionOptions {
            dry_run: false,
            verbose: true,
        },
        &mut reporter,
    )
    .expect_err("canonical target through an aliased context should fail");

    assert!(error.to_string().contains("target parent is a symlink"));
    assert!(!outside.join("target").exists());
}

#[cfg(unix)]
#[test]
fn replacement_should_restore_a_read_only_parent() {
    use std::os::unix::fs::PermissionsExt;

    for target_is_directory in [false, true] {
        let (root, worktree) = temp_workspace("replace-in-read-only-parent");
        let parent = worktree.join("shared");
        let target = parent.join("target");
        fs::write(root.join("source"), "new").expect("source should be written");
        fs::create_dir(&parent).expect("parent should be created");
        if target_is_directory {
            fs::create_dir(&target).expect("target should be created");
        } else {
            fs::write(&target, "old").expect("target should be written");
        }
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o555))
            .expect("parent should become read-only");
        let actions = group(vec![FileAction::CopyFile {
            operation: FileOperationKind::Copy,
            source: PathBuf::from("source"),
            target: PathBuf::from("shared/target"),
            source_path: root.join("source"),
            source_in_root: true,
            target_path: target.clone(),
            metadata_policy: MetadataPolicy::default(),
            replace: true,
        }]);

        let result = execute_file_operation_group(
            &plan(&root, &worktree),
            &actions,
            FileExecutionOptions::default(),
            &mut VecReporter::default(),
        );

        // A target that became a directory after planning is not replaced.
        match result {
            Err(error) => {
                assert!(target_is_directory, "{error}");
                assert!(error.to_string().contains("target is a directory"));
            }
            Ok(_) => assert!(!target_is_directory),
        }
        let content = fs::read_to_string(&target).ok();
        assert_eq!(content.as_deref(), (!target_is_directory).then_some("new"));
        let entries = fs::read_dir(&parent).expect("parent should be readable");
        assert_eq!(entries.count(), 1);
        let mode = fs::metadata(&parent)
            .expect("parent metadata should be readable")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o555);
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o755))
            .expect("parent permissions should be restored for cleanup");
    }
}

/// Fails for ownership warnings, which come after a copy has begun.
#[cfg(unix)]
struct RejectOwnershipWarning;

#[cfg(unix)]
impl Reporter for RejectOwnershipWarning {
    fn report(&mut self, event: OutputEvent) -> std::io::Result<()> {
        match event {
            OutputEvent::OwnershipWarning { .. } => Err(std::io::Error::other("rejected")),
            _ => Ok(()),
        }
    }
}

#[cfg(unix)]
#[test]
fn execute_file_operation_group_should_keep_target_when_replacing_fails() {
    let (root, worktree) = temp_workspace("replacing-fails");
    let target_path = worktree.join("target");
    fs::write(&target_path, "old").expect("target should be written");
    // Not a file of this user, so copying its owner gives a warning.
    let foreign = PathBuf::from(FOREIGN_FILE);
    let copy = FileAction::CopyFile {
        operation: FileOperationKind::Copy,
        source: foreign.clone(),
        target: PathBuf::from("target"),
        source_path: foreign,
        source_in_root: false,
        target_path: target_path.clone(),
        metadata_policy: MetadataPolicy::default(),
        replace: true,
    };
    let link = FileAction::CreateSymlink {
        operation: FileOperationKind::Symlink,
        source: PathBuf::from("source"),
        target: PathBuf::from("target"),
        target_path: target_path.clone(),
        preserved_source_path: None,
        link_target: PathBuf::from("not\0allowed"),
        final_target: root.join("source"),
        target_is_dir: false,
        replace: true,
    };
    let mut actions = vec![link];
    // Other users can give files away, or fail in another way.
    if foreign_owner_error(&root) == Some(std::io::ErrorKind::PermissionDenied) {
        actions.push(copy);
    }

    for action in actions {
        let result = execute_file_operation_group(
            &plan(&root, &worktree),
            &group(vec![action.clone()]),
            FileExecutionOptions::default(),
            &mut RejectOwnershipWarning,
        );

        match &action {
            FileAction::CopyFile { .. } => {
                assert!(matches!(result, Err(Error::Output { .. })), "{result:?}");
            }
            _ => assert!(result.is_err()),
        }
        assert_eq!(
            fs::read_to_string(&target_path).ok().as_deref(),
            Some("old"),
            "{action:?}"
        );
        let entries = fs::read_dir(&worktree).expect("worktree should be readable");
        assert_eq!(entries.count(), 1, "{action:?}");
    }
}

/// A later `copy` skips a file that exists, so an incomplete one would stay.
#[cfg(unix)]
#[test]
fn execute_file_operation_group_should_remove_new_file_when_copying_fails() {
    use std::os::unix::fs::PermissionsExt;

    for operation in [FileOperationKind::Copy, FileOperationKind::Sync] {
        for target in ["target", "new/nested/target", "read-only/target"] {
            let (root, worktree) = temp_workspace("new-file-fails");
            let Some(owner_error) = foreign_owner_error(&root) else {
                // This user can give files away, so copying one does not fail.
                return;
            };
            let read_only = worktree.join("read-only");
            let set_mode = |mode| {
                fs::set_permissions(&read_only, fs::Permissions::from_mode(mode))
                    .expect("directory mode should be set");
            };
            fs::create_dir(&read_only).expect("directory should be created");
            set_mode(0o555);
            let target_path = worktree.join(target);
            let execute = |metadata_policy| {
                execute_file_operation_group(
                    &plan(&root, &worktree),
                    &group(vec![FileAction::CopyFile {
                        operation,
                        source: PathBuf::from(FOREIGN_FILE),
                        target: PathBuf::from(target),
                        source_path: PathBuf::from(FOREIGN_FILE),
                        source_in_root: false,
                        target_path: target_path.clone(),
                        metadata_policy,
                        replace: false,
                    }]),
                    FileExecutionOptions::default(),
                    &mut RejectOwnershipWarning,
                )
            };

            let failed = execute(MetadataPolicy::default());
            let exists_after_failure = target_path.exists();
            let retried = execute(MetadataPolicy {
                owner: false,
                group: false,
                ..MetadataPolicy::default()
            });
            set_mode(0o755);

            match failed {
                Err(Error::Output { .. }) => {
                    assert_eq!(owner_error, std::io::ErrorKind::PermissionDenied);
                }
                Err(Error::FileOperationIo { .. }) => {
                    assert_ne!(owner_error, std::io::ErrorKind::PermissionDenied);
                }
                other => panic!("copying should fail, got {other:?}"),
            }
            assert!(!exists_after_failure, "{operation:?} {target}");
            retried.expect("retry should succeed");
            assert_eq!(
                fs::read(&target_path).expect("target should be readable"),
                fs::read(FOREIGN_FILE).expect("source should be readable")
            );
        }
    }
}
