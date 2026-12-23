//! Copies and syncs sources that are reached through symlinks, with `..` after
//! them.
//!
//! On Unix, `..` applies after a symlink before it is followed. On Windows, it
//! is removed from the text first. Most tests ask the file system where a path
//! leads instead of repeating that rule.

use std::fs;
use std::path::{MAIN_SEPARATOR_STR, Path, PathBuf};

use tempfile::TempDir;
use treeboot_core::{
    ActionPlan, ActionPlanOptions, Environment, ExecuteOptions, Executor, FileOperation,
    ManualFileOperationOptions, OutputEvent, PlanOrigin, Reporter, SourceSpan, Worktree,
};

struct Discard;

impl Reporter for Discard {
    fn report(&mut self, _: OutputEvent) -> std::io::Result<()> {
        Ok(())
    }
}

/// A root whose `alias` leads to `other/sub`. Every path that `..` can lead to
/// after it holds its own location as content, on both ways to read `..`.
struct Fixture {
    base: PathBuf,
    _temp: TempDir,
}

impl Fixture {
    fn new() -> Self {
        let temp = TempDir::new().expect("tempdir should be created");
        // Temp paths are aliases on macOS and Windows.
        let base = dunce::canonicalize(temp.path()).expect("tempdir should canonicalize");
        let fixture = Self { base, _temp: temp };
        for file in [
            "root/data",
            "root/tree/file",
            "root/dir/file",
            "root/src/dir/file",
            "root/other/data",
            "root/other/tree/file",
            "root/other/dir/file",
            "root/other/sub/file",
            "root/other/sub/child/file",
            "ext/file",
        ] {
            let path = fixture.path(file);
            fs::create_dir_all(path.parent().expect("file should have a parent"))
                .expect("directory should be created");
            fs::write(path, file).expect("file should be written");
        }
        fs::create_dir(fixture.path("worktree")).expect("worktree should be created");
        fixture.link_dir("other/sub", "root/alias");
        fixture
    }

    fn path(&self, path: &str) -> PathBuf {
        self.base.join(path)
    }

    fn link_dir(&self, text: impl AsRef<Path>, link: &str) {
        symlink(&native(text), &self.path(link), true);
    }

    fn link_file(&self, text: impl AsRef<Path>, link: &str) {
        symlink(&native(text), &self.path(link), false);
    }

    fn context(&self, root: &str) -> Worktree {
        Worktree::from_parts(
            self.path(root),
            self.path("worktree"),
            "main".to_owned(),
            Environment::default(),
        )
    }

    /// Copies `source` to `target` and returns the target's path.
    fn copy(&self, source: &str, target: &str) -> PathBuf {
        let context = self.context("root");
        let operation = FileOperation::copy(&context, source, target, span())
            .expect("operation should normalize");
        execute(&plan(&context, operation, false).expect("plan should build"))
            .expect("copy should succeed");
        self.path("worktree").join(target)
    }

    fn copied_link(&self, source: &str, target: &str) -> PathBuf {
        fs::read_link(self.copy(source, target)).expect("target should be a link")
    }
}

/// Windows does not resolve a link whose text has forward slashes.
fn native(path: impl AsRef<Path>) -> PathBuf {
    let path = path.as_ref().to_str().expect("path should be UTF-8");
    path.replace('/', MAIN_SEPARATOR_STR).into()
}

#[cfg(unix)]
fn symlink(text: &Path, link: &Path, _directory: bool) {
    std::os::unix::fs::symlink(text, link).expect("link should be created");
}

#[cfg(windows)]
fn symlink(text: &Path, link: &Path, directory: bool) {
    if directory {
        std::os::windows::fs::symlink_dir(text, link)
    } else {
        std::os::windows::fs::symlink_file(text, link)
    }
    .expect("link should be created");
}

fn remove_link(link: &Path) {
    if cfg!(windows) {
        fs::remove_dir(link)
    } else {
        fs::remove_file(link)
    }
    .expect("link should be removed");
}

const fn span() -> SourceSpan {
    SourceSpan::new(0, 0, 1, 1)
}

fn plan(
    context: &Worktree,
    operation: FileOperation,
    allow_outside: bool,
) -> treeboot_core::Result<ActionPlan> {
    let origin = PlanOrigin::Manual {
        operation: operation.operation,
    };
    let options = ActionPlanOptions {
        dangerously_allow_sources_outside_root: allow_outside,
        ..ActionPlanOptions::default()
    };
    ActionPlan::from_file_operations(context, origin, &[operation], options)
}

fn execute(plan: &ActionPlan) -> treeboot_core::Result<()> {
    Executor::new(ExecuteOptions::default())
        .execute(plan, &mut Discard)
        .map(drop)
}

fn manual_operation(
    context: &Worktree,
    options: ManualFileOperationOptions,
    target: &str,
) -> treeboot_core::Result<FileOperation> {
    let options = ManualFileOperationOptions {
        target: Some(target.into()),
        ..options
    };
    FileOperation::from_manual_options(context, options).map(|mut operations| operations.remove(0))
}

/// Reads a file, or `file` in a directory.
fn content(path: &Path) -> String {
    if path.is_dir() {
        read(path.join("file"))
    } else {
        read(path)
    }
}

fn read(path: impl AsRef<Path>) -> String {
    let path = path.as_ref();
    fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

#[test]
fn copy_and_sync_should_use_the_source_that_the_platform_opens() {
    type Constructor =
        fn(&Worktree, &str, &str, SourceSpan) -> treeboot_core::Result<FileOperation>;
    type Options = fn(Vec<PathBuf>) -> ManualFileOperationOptions;
    let commands: [(Constructor, Options); 2] = [
        (
            |context, source, target, span| FileOperation::copy(context, source, target, span),
            ManualFileOperationOptions::copy,
        ),
        (
            |context, source, target, span| FileOperation::sync(context, source, target, span),
            ManualFileOperationOptions::sync,
        ),
    ];

    for (constructor, options) in commands {
        for source in ["alias/../data", "alias/../tree"] {
            let fixture = Fixture::new();
            let context = fixture.context("root");
            let config = constructor(&context, source, "config", span())
                .expect("operation should normalize");
            let manual = manual_operation(&context, options(vec![source.into()]), "manual")
                .expect("operation should normalize");
            let opened = content(&context.root_path.join(source));
            assert_eq!(opened.starts_with("root/other/"), cfg!(unix), "{opened}");

            for (operation, target) in [(config, "config"), (manual, "manual")] {
                execute(&plan(&context, operation, false).expect("plan should build"))
                    .expect("operation should succeed");
                assert_eq!(
                    content(&context.worktree_path.join(target)),
                    opened,
                    "{source}"
                );
            }
        }
    }
}

#[test]
fn link_text_should_apply_to_the_real_directory_of_the_link() {
    let fixture = Fixture::new();
    fixture.link_file("../data", "root/other/sub/up");

    // This holds on every platform, unlike for `alias/../data` itself.
    assert_eq!(read(fixture.path("root/alias/up")), "root/other/data");
    assert_eq!(fixture.copied_link("alias/up", "up"), native("other/data"));
    assert_eq!(
        fixture.copied_link("alias/up", "alias/up"),
        native("../other/data")
    );
}

#[test]
fn link_text_should_stay_when_no_link_precedes_a_parent_component() {
    let fixture = Fixture::new();
    fixture.link_file("file", "root/other/sub/name");

    assert_eq!(
        fixture.copied_link("alias/name", "alias/name").as_os_str(),
        "file"
    );
    if cfg!(unix) {
        fixture.link_dir(".", "root/other/sub/here");
        assert_eq!(
            fixture.copied_link("alias/here", "alias/here").as_os_str(),
            "."
        );
    }
}

#[test]
fn links_into_the_root_should_be_mapped_under_every_spelling() {
    let fixture = Fixture::new();
    fixture.link_dir("root", "root-alias");
    fixture.link_dir("root/other", "other-alias");
    for (link, text) in [
        ("whole", "root-alias/other/dir"),
        ("part", "other-alias/dir"),
        ("inner", "root-alias/alias/child"),
    ] {
        fixture.link_dir(fixture.path(text), &format!("root/src/{link}"));
    }

    assert_eq!(
        fixture.copied_link("src/whole", "deep/whole"),
        native("../other/dir")
    );
    assert_eq!(
        fixture.copied_link("src/part", "deep/part"),
        native("../other/dir")
    );
    // A link inside the root keeps its name.
    assert_eq!(
        fixture.copied_link("src/inner", "deep/inner"),
        native("../alias/child")
    );
}

#[test]
fn plan_should_resolve_the_source_again() {
    let fixture = Fixture::new();
    let context = fixture.context("root");
    let operation = FileOperation::copy(&context, "alias/file", "out", span())
        .expect("operation should normalize");
    remove_link(&fixture.path("root/alias"));
    fixture.link_dir("../ext", "root/alias");

    let error = plan(&context, operation, false)
        .expect_err("a source that now leads out of the root should be refused");

    assert!(
        error.to_string().contains("source resolves outside root"),
        "unexpected error: {error}"
    );
}

#[test]
fn copy_should_not_follow_a_changed_link_before_a_parent_component() {
    let fixture = Fixture::new();
    let context = fixture.context("root");
    let opened = read(context.root_path.join("alias/../data"));
    let plans = [
        PathBuf::from("alias/../data"),
        context.root_path.join("alias/../data"),
    ]
    .map(|source| {
        let target = if source.is_absolute() {
            "absolute"
        } else {
            "relative"
        };
        let operation = FileOperation::copy(&context, source, target, span())
            .expect("operation should normalize");
        (
            plan(&context, operation, false).expect("plan should build"),
            target,
        )
    });
    remove_link(&fixture.path("root/alias"));
    fixture.link_dir("src/dir", "root/alias");
    fs::write(fixture.path("root/src/data"), "changed").expect("file should be written");

    for (planned, target) in plans {
        execute(&planned).expect("copy should succeed");
        assert_eq!(
            read(fixture.path("worktree").join(target)),
            opened,
            "{target}"
        );
    }
}

#[test]
fn a_file_source_that_is_named_like_a_directory_should_be_refused() {
    let fixture = Fixture::new();
    let context = fixture.context("root");

    fixture.link_file("data", "root/data-link");

    for source in ["data/", "data/.", "data-link/", "data-link/."] {
        let options = ManualFileOperationOptions::copy(vec![source.into()]);
        let planned = manual_operation(&context, options, "out")
            .and_then(|operation| plan(&context, operation, false));

        // Windows removes the `.` and opens the file.
        let opens = fs::metadata(context.root_path.join(source)).is_ok();
        assert!(!opens || cfg!(windows), "{source} should not open");
        assert_eq!(planned.is_ok(), opens, "{source}");
    }

    // The missing name must not hide what follows the file.
    let root = context.root_path.display();
    for source in [
        "data/.",
        "data/child/..",
        "data-link/.",
        "data-link/child/..",
    ] {
        let source = format!("{root}{MAIN_SEPARATOR_STR}missing/../{source}");
        let operation = FileOperation::copy(&context, &source, "out", span())
            .expect("operation should normalize");

        assert_eq!(
            plan(&context, operation, false).is_ok(),
            cfg!(windows),
            "{source}"
        );
    }
}

#[cfg(unix)]
#[test]
fn a_link_to_a_directory_that_cannot_be_searched_should_not_replace_it() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new();
    let context = fixture.context("root");
    let directory = fixture.path("root/other/sub");
    let set_mode = |mode| {
        fs::set_permissions(&directory, fs::Permissions::from_mode(mode))
            .expect("mode should change");
    };
    set_mode(0o600);
    let searchable = directory.join("file").exists();
    let planned = ["alias/", "alias/."].map(|source| {
        let source = format!("{}/{source}", context.root_path.display());
        FileOperation::copy(&context, source, "out", span())
            .and_then(|operation| plan(&context, operation, false))
    });
    set_mode(0o700);

    // The superuser can search it.
    for planned in planned {
        assert_eq!(planned.is_ok(), searchable);
    }
}

#[test]
fn the_root_itself_should_stay_a_link_when_its_path_is_one() {
    let fixture = Fixture::new();
    fixture.link_dir("root", "root-alias");
    let context = fixture.context("root-alias");
    let operation =
        FileOperation::copy(&context, ".", "out", span()).expect("operation should normalize");

    execute(&plan(&context, operation, false).expect("plan should build"))
        .expect("copy should succeed");

    assert!(fixture.path("worktree/out").is_symlink());
}

#[test]
fn an_allowed_outside_source_should_be_copied_under_every_spelling() {
    let fixture = Fixture::new();
    fixture.link_dir("../ext", "root/out");
    let context = fixture.context("root");

    for (source, target) in [
        ("../ext/file".into(), "relative"),
        (context.root_path.join("../ext/file"), "absolute"),
        ("out/file".into(), "relative-link"),
        (context.root_path.join("out/file"), "absolute-link"),
    ] {
        let operation = FileOperation::copy(&context, &source, target, span())
            .expect("operation should normalize");
        execute(&plan(&context, operation, true).expect("plan should build"))
            .unwrap_or_else(|error| panic!("{}: {error}", source.display()));
        assert_eq!(read(context.worktree_path.join(target)), "ext/file");
    }
}

#[test]
fn the_end_of_a_source_should_decide_between_a_link_and_its_directory() {
    let fixture = Fixture::new();
    let root = fixture.path("root");
    fixture.link_file("file", "root/other/sub/ref");
    fs::create_dir_all(fixture.path("worktree/other/sub")).expect("directory should be created");
    fs::write(fixture.path("worktree/other/sub/file"), "unrelated")
        .expect("file should be written");

    // Whether a relative and an absolute source name the directory on Unix.
    // Windows drops everything after `alias`.
    for (source, relative, absolute) in [
        ("alias", false, false),
        ("alias/", false, true),
        ("alias/.", false, true),
        ("alias/child/..", true, true),
        ("alias/missing/..", true, true),
        ("missing/../alias", false, false),
        ("missing/../alias/", false, true),
        ("missing/../alias/.", false, true),
    ] {
        let spelled = format!("{}{MAIN_SEPARATOR_STR}{source}", root.display());
        for (source, is_directory) in [(source, relative), (&spelled, absolute)] {
            let copied = fixture.copy(source, "alias");

            assert_eq!(
                copied.is_symlink(),
                cfg!(windows) || !is_directory,
                "{source}"
            );
            if copied.is_symlink() {
                remove_link(&copied);
                continue;
            }
            assert_eq!(read(copied.join("ref")), "root/other/sub/file", "{source}");
            let text = fs::read_link(copied.join("ref")).expect("link should be recreated");
            assert_eq!(text.as_os_str(), "file", "{source}");
            fs::remove_dir_all(copied).expect("target should be removed");
        }
    }
}
