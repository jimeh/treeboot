//! Runs file operations from a root given relative to the working directory.
//!
//! This file holds one test because it changes the process's working directory.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use treeboot_core::{
    ActionPlan, ActionPlanOptions, ExecuteOptions, Executor, FileOperation, OutputEvent,
    PlanOrigin, Reporter, SourceSpan, Worktree,
};

struct Discard;

impl Reporter for Discard {
    fn report(&mut self, _: OutputEvent) -> std::io::Result<()> {
        Ok(())
    }
}

fn plan(context: &Worktree, operation: FileOperation, options: ActionPlanOptions) -> ActionPlan {
    let origin = PlanOrigin::Manual {
        operation: operation.operation,
    };
    ActionPlan::from_file_operations(context, origin, &[operation], options)
        .expect("plan should build")
}

fn execute(plan: &ActionPlan) -> treeboot_core::Result<()> {
    Executor::new(ExecuteOptions::default())
        .execute(plan, &mut Discard)
        .map(drop)
}

fn context(root: &str, worktree: PathBuf) -> Worktree {
    Worktree::from_parts(
        PathBuf::from(root),
        worktree,
        "main".to_owned(),
        BTreeMap::new(),
    )
}

/// With the working directory at `base/a/b`, the root `../../root` is
/// `base/root`. Dropping the `../..` would give the decoy `base/a/b/root`.
#[test]
fn file_operations_should_read_from_a_root_above_the_working_directory() {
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
    let original_cwd = std::env::current_dir().expect("working directory should be readable");
    std::env::set_current_dir(&cwd).expect("working directory should change");

    let two_up = context("../../root", PathBuf::from("worktree"));
    let span = SourceSpan::new(0, 0, 1, 1);
    let copy = FileOperation::copy(&two_up, ".env", ".env", span)
        .expect("copy operation should normalize");
    let sync = FileOperation::sync(&two_up, "shared", "shared", span)
        .and_then(|operation| operation.with_delete(true))
        .expect("sync operation should normalize");
    for operation in [copy, sync] {
        execute(&plan(&two_up, operation, ActionPlanOptions::default()))
            .expect("plan should execute");
    }
    let contents = [".env", "shared/file", "shared/kept", "shared/stale"]
        .map(|path| fs::read_to_string(worktree.join(path)).ok());
    assert_eq!(
        contents.each_ref().map(Option::as_deref),
        [Some("right"), Some("right"), Some("right"), None]
    );

    // Planning checks the target directories above a re-included path. The
    // second worktree spelling starts with `..`.
    let ignored = |target, worktree: &str| {
        let context = context("../../root", PathBuf::from(worktree));
        let operation = FileOperation::sync(&context, "tree", target, span)
            .and_then(|operation| operation.with_delete(true))
            .and_then(|operation| {
                operation.with_ignore(
                    ["vendor", "!vendor/keep", "cache"]
                        .map(str::to_owned)
                        .to_vec(),
                )
            })
            .expect("sync operation should normalize");
        plan(&context, operation, ActionPlanOptions::default())
    };
    fs::create_dir_all(base.join("root/tree/vendor")).expect("source should be created");
    for name in ["keep", "other"] {
        fs::write(base.join("root/tree/vendor").join(name), "right")
            .expect("source should be written");
    }
    // On a case-insensitive file system this reaches the ignored `cache/file`
    // in the target, which has to stay as it is on every file system.
    fs::create_dir(base.join("root/tree/Cache")).expect("source should be created");
    fs::write(base.join("root/tree/Cache/file"), "right").expect("source should be written");
    for (target, spelling) in [("tree-1", "worktree"), ("tree-2", "../b/worktree")] {
        let vendor = worktree.join(target).join("vendor");
        fs::create_dir_all(&vendor).expect("target should be created");
        fs::write(vendor.join("mine"), "mine").expect("target should be written");
        let cached = worktree.join(target).join("cache/file");
        fs::create_dir(worktree.join(target).join("cache")).expect("target should be created");
        fs::write(&cached, "mine").expect("target should be written");
        execute(&ignored(target, spelling)).expect("plan should execute");
        assert_eq!(
            ["keep", "other", "mine"]
                .map(|name| fs::read_to_string(vendor.join(name)).ok())
                .each_ref()
                .map(Option::as_deref),
            [Some("right"), None, Some("mine")],
            "worktree {spelling}"
        );
        assert_eq!(
            fs::read_to_string(cached).ok().as_deref(),
            Some("mine"),
            "worktree {spelling}"
        );
    }

    // The root `..` is `base/a`, so this allowed source is outside it even
    // though `../../root/.env` starts with `..`.
    let one_up = context("..", PathBuf::from("worktree"));
    let outside = FileOperation::copy(&one_up, "../root/.env", "outside", span)
        .expect("copy operation should normalize");
    let options = ActionPlanOptions {
        dangerously_allow_sources_outside_root: true,
        ..ActionPlanOptions::default()
    };
    execute(&plan(&one_up, outside, options)).expect("an allowed outside source should copy");
    assert_eq!(
        fs::read_to_string(worktree.join("outside")).expect("target should be written"),
        "right"
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;

        let two_up = context(
            "../../root",
            fs::canonicalize(&worktree).expect("worktree should canonicalize"),
        );
        symlink("../.env", base.join("root/shared/link"))
            .expect("source symlink should be created");
        let link = FileOperation::copy(&two_up, "shared/link", "nested/shared/link", span)
            .expect("copy operation should normalize");
        execute(&plan(&two_up, link, ActionPlanOptions::default())).expect("plan should execute");
        // The rewritten link leads to the worktree's `.env`.
        assert_eq!(
            fs::read_link(worktree.join("nested/shared/link")).expect("link should be created"),
            PathBuf::from("../../.env")
        );

        for (target, spelling) in [("tree-3", "worktree"), ("tree-4", "../b/worktree")] {
            let outside = base.join(target);
            fs::create_dir(&outside).expect("outside directory should be created");
            fs::create_dir(worktree.join(target)).expect("target should be created");
            symlink(&outside, worktree.join(target).join("vendor"))
                .expect("target symlink should be created");
            // A dry run only plans.
            let error = Executor::new(ExecuteOptions {
                dry_run: true,
                ..ExecuteOptions::default()
            })
            .execute(&ignored(target, spelling), &mut Discard)
            .expect_err("a linked target directory should be refused");
            assert!(
                error.to_string().contains("target parent is a symlink"),
                "unexpected error for worktree {spelling}: {error}"
            );
        }

        // Every spelling of a source that planning found inside the root is
        // refused once its directory becomes a link out of the root.
        fs::create_dir_all(base.join("a/shared")).expect("source should be created");
        fs::write(base.join("a/shared/file"), "right").expect("source should be written");
        symlink("a", base.join("alias")).expect("alias should be created");
        let cwd_two_up = base.file_name().expect("tempdir should have a name");
        let around = format!("../../{}/a/shared/file", cwd_two_up.display());
        let plans = [
            ("..", "shared/file"),
            ("..", "../a/shared/file"),
            ("..", "../alias/shared/file"),
            ("../../a", "shared/file"),
            ("../../a", around.as_str()),
            ("./..", "shared/file"),
        ]
        .map(|(root, source)| {
            let context = context(root, PathBuf::from("worktree"));
            let operation = FileOperation::copy(&context, source, "swapped", span)
                .expect("copy operation should normalize");
            let plan = plan(&context, operation, ActionPlanOptions::default());
            (root, source, plan)
        });
        fs::rename(base.join("a/shared"), base.join("moved")).expect("source should move");
        symlink("../moved", base.join("a/shared")).expect("link should be created");
        for (root, source, plan) in &plans {
            let error = execute(plan).expect_err("a source outside the root should be refused");
            assert!(
                error.to_string().contains("resolves outside root"),
                "unexpected error for {source} in {root}: {error}"
            );
        }
    }

    // Windows cannot remove the temporary directory while it is in use.
    std::env::set_current_dir(original_cwd).expect("working directory should be restored");
}
