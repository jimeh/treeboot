//! Runs file operations from a root given relative to the working directory.
//!
//! This file holds one test because it changes the process's working directory.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use treeboot_core::{
    ActionPlan, ActionPlanOptions, ExecuteOptions, Executor, FileOperation, FileOperationKind,
    OutputEvent, PlanOrigin, Reporter, SourceSpan, Worktree,
};

struct Discard;

impl Reporter for Discard {
    fn report(&mut self, _: OutputEvent) -> std::io::Result<()> {
        Ok(())
    }
}

fn apply(context: &Worktree, kind: FileOperationKind, operation: FileOperation) {
    let plan = ActionPlan::from_file_operations(
        context,
        PlanOrigin::Manual { operation: kind },
        &[operation],
        ActionPlanOptions::default(),
    )
    .expect("plan should build");
    Executor::new(ExecuteOptions::default())
        .execute(&plan, &mut Discard)
        .expect("plan should execute");
}

/// With the working directory at `base/a/b`, the root `../../root` is
/// `base/root`. Dropping the `../..` would give the decoy `base/a/b/root`.
#[test]
fn file_operations_should_read_from_a_root_two_levels_up() {
    let temp = tempfile::TempDir::new().expect("tempdir should be created");
    let base = temp.path();
    let cwd = base.join("a/b");
    for (root, content) in [(base.join("root"), "right"), (cwd.join("root"), "WRONG")] {
        fs::create_dir_all(root.join("shared")).expect("root should be created");
        fs::write(root.join(".env"), content).expect("source should be written");
        fs::write(root.join("shared/file"), content).expect("source should be written");
    }
    // Only the real root has this file, so sync would delete it from the target
    // if it compared with the decoy.
    fs::write(base.join("root/shared/kept"), "right").expect("source should be written");
    let worktree = cwd.join("worktree");
    fs::create_dir_all(worktree.join("shared")).expect("target should be created");
    fs::write(worktree.join("shared/kept"), "right").expect("target should be written");
    fs::write(worktree.join("shared/stale"), "").expect("target should be written");
    std::env::set_current_dir(&cwd).expect("working directory should change");

    let context = Worktree::from_parts(
        PathBuf::from("../../root"),
        PathBuf::from("worktree"),
        "main".to_owned(),
        BTreeMap::new(),
    );
    let span = SourceSpan::new(0, 0, 1, 1);
    let copy = FileOperation::copy(&context, ".env", ".env", span)
        .expect("copy operation should normalize");
    let sync = FileOperation::sync(&context, "shared", "shared", span)
        .and_then(|operation| operation.with_delete(true))
        .expect("sync operation should normalize");
    apply(&context, FileOperationKind::Copy, copy);
    apply(&context, FileOperationKind::Sync, sync);

    let contents = [".env", "shared/file", "shared/kept", "shared/stale"]
        .map(|path| fs::read_to_string(worktree.join(path)).ok());
    assert_eq!(
        contents.each_ref().map(Option::as_deref),
        [Some("right"), Some("right"), Some("right"), None]
    );

    #[cfg(unix)]
    {
        let context = Worktree::from_parts(
            PathBuf::from("../../root"),
            fs::canonicalize(&worktree).expect("worktree should canonicalize"),
            "main".to_owned(),
            BTreeMap::new(),
        );
        std::os::unix::fs::symlink("../.env", base.join("root/shared/link"))
            .expect("source symlink should be created");
        let link = FileOperation::copy(&context, "shared/link", "nested/shared/link", span)
            .expect("copy operation should normalize");
        apply(&context, FileOperationKind::Copy, link);

        // The rewritten link leads to the worktree's `.env`.
        assert_eq!(
            fs::read_link(worktree.join("nested/shared/link")).expect("link should be created"),
            PathBuf::from("../../.env")
        );
    }
}
