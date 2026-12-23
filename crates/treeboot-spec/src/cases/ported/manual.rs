use std::ffi::OsStr;

use predicates::prelude::*;

use crate::cases::support::{
    GitWorktree, assert_diagnostic_names, assert_tree, canonical_path, display_path, git_repo,
    git_worktree, names_alias, symlink_dir, symlink_file, treeboot, write_file, write_tree,
};

#[cfg(target_os = "linux")]
use crate::cases::support::unreadable_file;
#[cfg(unix)]
use crate::cases::support::{assert_single_warning_line, skip, write_executable_script};

pub(crate) fn manual_commands_should_require_sources() {
    for command in ["copy", "symlink", "sync"] {
        treeboot()
            .arg(command)
            .assert()
            .code(2)
            .stderr(predicate::str::contains("required"));
    }
}

pub(crate) fn copy_should_create_files_and_directories_from_root() {
    let repo = git_worktree();
    write_file(&repo.root_path().join(".env"), "TOKEN=1\n");
    std::fs::create_dir_all(repo.root_path().join("shared/nested"))
        .expect("source directory should be created");
    write_file(&repo.root_path().join("shared/nested/config"), "value\n");

    treeboot()
        .args(["copy", ".env", "shared"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("treeboot: copy .env -> .env"))
        .stdout(predicate::str::contains("treeboot: copy shared -> shared"));

    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join(".env"))
            .expect("copied file should be readable"),
        "TOKEN=1\n"
    );
    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join("shared/nested/config"))
            .expect("copied nested file should be readable"),
        "value\n"
    );
}

pub(crate) fn copy_should_accept_absolute_source_and_target_inside_context() {
    let repo = git_worktree();
    let source = repo.root_path().join("shared/.env");
    let target = repo.worktree_path().join("local/.env");
    std::fs::create_dir_all(source.parent().expect("source should have parent"))
        .expect("source parent should be created");
    write_file(&source, "TOKEN=1\n");

    treeboot()
        .arg("copy")
        .arg(&source)
        .args(["--target"])
        .arg(&target)
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .stdout(predicate::str::contains("treeboot: copy"));

    let copied = std::fs::read_to_string(target).expect("absolute target should be copied");
    assert_eq!(copied, "TOKEN=1\n");
}

pub(crate) fn copy_should_apply_explicit_ignore_without_loading_gitignore() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared/vendor/keep"))
        .expect("source directory should be created");
    write_file(&repo.root_path().join(".gitignore"), "shared/config\n");
    write_file(&repo.root_path().join("shared/config"), "copy\n");
    write_file(&repo.root_path().join("shared/vendor/drop"), "skip\n");
    write_file(
        &repo.root_path().join("shared/vendor/keep/config"),
        "keep\n",
    );

    treeboot()
        .args([
            "copy",
            "shared",
            "--ignore",
            "**/vendor/**",
            "--ignore",
            "!**/vendor/keep/**",
        ])
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join("shared/config"))
            .expect("ambient gitignored target should be readable"),
        "copy\n"
    );
    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join("shared/vendor/keep/config"))
            .expect("re-included target should be readable"),
        "keep\n"
    );
    assert!(!repo.worktree_path().join("shared/vendor/drop").exists());
}

pub(crate) fn copy_should_reject_unknown_posix_class_ignore_before_side_effects() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("source directory should be created");
    write_file(&repo.root_path().join(".env"), "TOKEN=1\n");
    write_file(&repo.root_path().join("shared/config"), "copy\n");

    treeboot()
        .args(["copy", ".env", "shared", "--ignore", "x[[:bogus:]]"])
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("x[[:bogus:]]"));

    assert!(!repo.worktree_path().join(".env").exists());
    assert!(!repo.worktree_path().join("shared").exists());
}

pub(crate) fn copy_should_reject_unsupported_path_patterns_before_side_effects() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("source directory should be created");
    write_file(&repo.root_path().join(".env"), "TOKEN=1\n");
    write_file(&repo.root_path().join("shared/config"), "copy\n");

    // The error must name each entry, except `/`, which other output contains.
    for (flag, pattern, distinguishing) in [
        ("--ignore", "{a}", true),
        ("--ignore", "a**/b", true),
        ("--include", "x/a**", true),
        ("--include", "/", false),
    ] {
        let assert = treeboot()
            .args(["copy", ".env", "shared", flag, pattern])
            .current_dir(repo.worktree_path())
            .assert()
            .code(1);
        if distinguishing {
            assert.stderr(predicate::str::contains(pattern));
        }

        assert!(!repo.worktree_path().join(".env").exists(), "`{pattern}`");
        assert!(!repo.worktree_path().join("shared").exists(), "`{pattern}`");
    }
}

pub(crate) fn copy_and_sync_should_reject_invalid_config_default_ignore_before_side_effects() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("source directory should be created");
    write_file(&repo.root_path().join("shared/config"), "copy\n");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        "default_ignore = ['***/b']\n",
    );

    for command in ["copy", "sync"] {
        let assert = treeboot()
            .args([command, "shared"])
            .current_dir(repo.worktree_path())
            .assert()
            .code(1)
            .stderr(predicate::str::contains("***/b"));
        assert_diagnostic_names(
            &String::from_utf8_lossy(&assert.get_output().stderr),
            &[repo.root_path(), repo.worktree_path()],
            &["default_ignore"],
        );

        assert!(!repo.worktree_path().join("shared").exists(), "{command}");
    }

    // Symlink never applies `default_ignore`, so it does not validate it.
    treeboot()
        .args(["symlink", "shared"])
        .current_dir(repo.worktree_path())
        .assert()
        .success();
    assert!(
        std::fs::symlink_metadata(repo.worktree_path().join("shared"))
            .expect("symlink should exist")
            .file_type()
            .is_symlink()
    );
}

pub(crate) fn copy_should_name_cli_pattern_flags_in_errors() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("source directory should be created");
    write_file(&repo.root_path().join("shared/config"), "copy\n");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        "default_ignore = ['.DS_Store']\n",
    );

    for (flag, pattern) in [
        ("--ignore", "***/b"),
        ("--include", "{a,b"),
        ("--include", "!docs"),
    ] {
        let assert = treeboot()
            .args(["copy", "shared", flag, pattern])
            .current_dir(repo.worktree_path())
            .assert()
            .code(1)
            .stderr(predicate::str::contains(pattern));
        assert_diagnostic_names(
            &String::from_utf8_lossy(&assert.get_output().stderr),
            &[repo.root_path(), repo.worktree_path()],
            &[flag],
        );

        assert!(!repo.worktree_path().join("shared").exists(), "{flag}");
    }
}

pub(crate) fn copy_should_apply_config_default_ignore() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("source directory should be created");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"default_ignore = [".DS_Store"]"#,
    );
    write_file(&repo.root_path().join("shared/config"), "copy\n");
    write_file(&repo.root_path().join("shared/.DS_Store"), "skip\n");

    treeboot()
        .args(["copy", "shared"])
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join("shared/config"))
            .expect("target should be readable"),
        "copy\n"
    );
    assert!(!repo.worktree_path().join("shared/.DS_Store").exists());
}

pub(crate) fn copy_should_allow_cli_ignore_to_reinclude_config_default_ignore() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("source directory should be created");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"default_ignore = [".DS_Store"]"#,
    );
    write_file(&repo.root_path().join("shared/config"), "copy\n");
    write_file(&repo.root_path().join("shared/.DS_Store"), "keep\n");

    treeboot()
        .args(["copy", "shared", "--ignore", "!.DS_Store"])
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join("shared/.DS_Store"))
            .expect("re-included target should be readable"),
        "keep\n"
    );
}

pub(crate) fn copy_should_place_multiple_sources_under_target_prefix() {
    let repo = git_worktree();
    write_file(&repo.root_path().join("a"), "a\n");
    write_file(&repo.root_path().join("c"), "c\n");

    treeboot()
        .args(["copy", "a", "c", "--target", "local"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains(format!(
            "treeboot: copy a -> {}",
            display_path("local/a")
        )))
        .stdout(predicate::str::contains(format!(
            "treeboot: copy c -> {}",
            display_path("local/c")
        )));

    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join("local/a"))
            .expect("first target should be readable"),
        "a\n"
    );
    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join("local/c"))
            .expect("second target should be readable"),
        "c\n"
    );
}

pub(crate) fn symlink_should_create_relative_link() {
    let repo = git_worktree();
    write_file(&repo.root_path().join(".tool-versions"), "rust latest\n");

    treeboot()
        .args([
            "symlink",
            ".tool-versions",
            "--target",
            "config/tool-versions",
        ])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "treeboot: symlink .tool-versions -> config/tool-versions",
        ));

    let link = repo.worktree_path().join("config/tool-versions");
    let target = std::fs::read_link(&link).expect("target should be a symlink");
    assert!(target.is_relative());
    assert_eq!(
        canonical_path(&link),
        canonical_path(&repo.root_path().join(".tool-versions"))
    );
}

pub(crate) fn sync_should_update_changed_files() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("source directory should be created");
    std::fs::create_dir_all(repo.worktree_path().join("shared"))
        .expect("target directory should be created");
    write_file(&repo.root_path().join("shared/config"), "new\n");
    write_file(&repo.worktree_path().join("shared/config"), "old\n");

    treeboot()
        .args(["sync", "shared", "--compare", "checksum"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "treeboot: sync shared -> shared (1 changed)",
        ));

    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join("shared/config"))
            .expect("synced file should be readable"),
        "new\n"
    );
}

#[cfg(unix)]
pub(crate) fn sync_should_honor_ignore_metadata_permissions() {
    use std::os::unix::fs::PermissionsExt;

    let repo = git_worktree();
    let source = repo.root_path().join("config");
    let target = repo.worktree_path().join("config");
    write_file(&source, "value\n");
    write_file(&target, "value\n");
    let modified = std::fs::metadata(&source)
        .expect("source metadata should be readable")
        .modified()
        .expect("source mtime should be readable");
    std::fs::File::options()
        .write(true)
        .open(&target)
        .and_then(|file| file.set_times(std::fs::FileTimes::new().set_modified(modified)))
        .expect("target mtime should match source");
    let mut source_permissions = std::fs::metadata(&source)
        .expect("source metadata should be readable")
        .permissions();
    source_permissions.set_mode(0o600);
    std::fs::set_permissions(&source, source_permissions).expect("source mode should be set");
    let mut target_permissions = std::fs::metadata(&target)
        .expect("target metadata should be readable")
        .permissions();
    target_permissions.set_mode(0o644);
    std::fs::set_permissions(&target, target_permissions).expect("target mode should be set");

    treeboot()
        .args(["sync", "config", "--ignore-metadata", "permissions"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::is_empty());

    let mode = std::fs::metadata(&target)
        .expect("target metadata should be readable")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o644);
}

#[cfg(unix)]
pub(crate) fn new_file_should_get_source_or_default_mode() {
    use std::os::unix::fs::PermissionsExt;

    let mode = |path: &std::path::Path| {
        let metadata = std::fs::metadata(path).expect("metadata should be readable");
        metadata.permissions().mode() & 0o7777
    };

    for command in ["copy", "sync"] {
        let repo = git_worktree();
        let source = repo.root_path().join("secret");
        write_file(&source, "value\n");
        let default_mode = mode(&source);
        std::fs::set_permissions(&source, std::fs::Permissions::from_mode(0o600))
            .expect("source mode should be set");

        for (target, options, expected) in [
            ("preserved", &[][..], 0o600),
            (
                "ignored",
                &["--ignore-metadata", "permissions"][..],
                default_mode,
            ),
        ] {
            treeboot()
                .args([command, "secret", "--target", target])
                .args(options)
                .current_dir(repo.worktree_path())
                .assert()
                .success();

            assert_eq!(
                mode(&repo.worktree_path().join(target)),
                expected,
                "{command} {target}"
            );
        }
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn failed_copy_or_sync_should_not_leave_a_new_file() {
    let source = unreadable_file();

    for command in ["copy", "sync"] {
        for target in ["target", "new/nested/target"] {
            let repo = git_worktree();
            write_file(
                &repo.worktree_path().join(".treeboot.toml"),
                "dangerously_allow_sources_outside_root = true\n",
            );

            // An incomplete file would make a second `copy` skip the target.
            for attempt in 1..=2 {
                treeboot()
                    .arg(command)
                    .arg(source)
                    .args(["--target", target])
                    .current_dir(repo.worktree_path())
                    .assert()
                    .code(1)
                    .stderr(predicate::str::is_empty().not());

                assert!(
                    !repo.worktree_path().join(target).exists(),
                    "{command} {target}, attempt {attempt}"
                );
            }
            // Its parent shows that the operation got as far as the file.
            assert!(
                repo.worktree_path()
                    .join(target)
                    .parent()
                    .is_some_and(std::path::Path::is_dir),
                "{command} {target}"
            );
        }
    }
}

pub(crate) fn sync_should_repair_metadata_of_read_only_target() {
    let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_100_000_000);
    let new = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_200_000_000);
    let ignore_permissions: &[&str] = &["--ignore-metadata", "permissions"];

    for (source_read_only, options, target_read_only) in [
        (false, &[][..], false),
        (true, &[][..], true),
        (false, ignore_permissions, true),
    ] {
        let repo = git_worktree();
        let source = repo.root_path().join("config");
        let target = repo.worktree_path().join("config");
        for (file, modified) in [(&source, old), (&target, new)] {
            write_file(file, "value\n");
            set_modified(file, modified);
        }
        set_read_only(&target);
        if source_read_only {
            set_read_only(&source);
        }

        // Equal contents, so the target only needs the source's metadata.
        treeboot()
            .args(["sync", "config", "--compare", "checksum"])
            .args(options)
            .current_dir(repo.worktree_path())
            .assert()
            .success()
            .stdout("treeboot: sync metadata config -> config\n");

        let metadata = std::fs::metadata(&target).expect("target metadata should be readable");
        let modified = metadata
            .modified()
            .expect("target mtime should be readable");
        assert_eq!(modified, old);
        assert_eq!(metadata.permissions().readonly(), target_read_only);
    }
}

fn set_modified(file: &std::path::Path, modified: std::time::SystemTime) {
    std::fs::File::options()
        .write(true)
        .open(file)
        .and_then(|file| file.set_times(std::fs::FileTimes::new().set_modified(modified)))
        .expect("mtime should be set");
}

fn set_read_only(file: &std::path::Path) {
    let mut permissions = std::fs::metadata(file)
        .expect("metadata should be readable")
        .permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(file, permissions).expect("file should become read-only");
}

pub(crate) fn sync_should_replace_symlink_with_trailing_separator() {
    let repo = git_worktree();
    let target = repo.worktree_path().join("shared/link");
    for root in [repo.root_path(), repo.worktree_path()] {
        std::fs::create_dir_all(root.join("shared")).expect("directory should be created");
        write_file(&root.join("shared/file"), "value\n");
    }
    symlink_file("file", repo.root_path().join("shared/link"));
    // The separator breaks a link to a file.
    symlink_file(format!("file{}", std::path::MAIN_SEPARATOR), &target);
    assert!(std::fs::read_to_string(&target).is_err());

    sync_shared(&repo).stdout(predicate::str::contains(format!(
        "treeboot: sync {} -> {}",
        display_path("shared/link"),
        display_path("shared/link")
    )));

    let link = std::fs::read_link(&target).expect("target should be a symlink");
    assert_eq!(link.as_os_str(), "file");
    assert_eq!(
        std::fs::read_to_string(&target).expect("target link should resolve"),
        "value\n"
    );
    sync_shared(&repo).stdout(predicate::str::is_empty());
}

pub(crate) fn sync_should_preserve_equivalent_symlink_text() {
    let separator = std::path::MAIN_SEPARATOR;

    for text in [
        format!("dir{separator}"),
        format!(".{separator}dir"),
        format!("dir{separator}.{separator}sub"),
        format!("dir{separator}{separator}sub"),
    ] {
        let repo = git_worktree();
        let target = repo.worktree_path().join("shared/link");
        std::fs::create_dir_all(repo.root_path().join("shared/dir/sub"))
            .expect("source directory should be created");
        symlink_dir(&text, repo.root_path().join("shared/link"));

        // The new link gets the source's text, which then counts as unchanged.
        sync_shared(&repo).stdout(predicate::str::contains(display_path("shared/link")));

        let link = std::fs::read_link(&target).expect("target should be a symlink");
        assert_eq!(link.as_os_str(), text.as_str());
        assert!(target.is_dir());
        sync_shared(&repo).stdout(predicate::str::is_empty());
    }
}

pub(crate) fn copy_and_sync_should_reject_source_symlink_to_file_with_trailing_separator() {
    let repo = git_worktree();
    let source = repo.root_path().join("shared");
    write_tree(&source, &[("file", "new\n")]);
    symlink_file(
        format!("file{}", std::path::MAIN_SEPARATOR),
        source.join("broken"),
    );
    assert!(std::fs::read_to_string(source.join("broken")).is_err());
    let targets = ["shared", "nested/deep/shared"].map(|path| repo.worktree_path().join(path));
    let existing = [("file", "old\n"), ("broken", "keep\n")];
    for target in &targets {
        write_tree(target, &existing);
    }

    // Only a link at another depth needs a rewrite, which drops the separator.
    for paths in [
        &["shared"][..],
        &["shared", "--target", "nested/deep/shared"],
        &["shared/broken"],
        &["shared/broken", "--target", "nested/deep/shared/broken"],
        &["shared/file", "shared/broken"],
    ] {
        for command in [
            &["copy"][..],
            &["copy", "--force"],
            &["sync"],
            &["sync", "--dry-run"],
        ] {
            treeboot()
                .args(command)
                .args(paths)
                .current_dir(repo.worktree_path())
                .assert()
                .code(1)
                .stderr(predicate::str::contains("broken"));

            for target in &targets {
                assert_tree(target, &existing);
            }
        }
    }
}

/// On Unix, `..` applies to the directory that `alias` leads to. Windows removes
/// `alias/..` from the path before it opens anything.
pub(crate) fn copy_and_sync_should_use_the_source_that_the_platform_opens() {
    let repo = git_worktree();
    let content = |unix, windows| if cfg!(windows) { windows } else { unix };
    write_tree(
        repo.root_path(),
        &[
            ("other/sub/", ""),
            ("other/data", "followed\n"),
            ("other/tree/followed", ""),
            ("data", "textual\n"),
            ("tree/textual", ""),
        ],
    );
    symlink_dir(display_path("other/sub"), repo.root_path().join("alias"));

    for command in ["copy", "sync"] {
        let target = |name| format!("{command}/{name}");
        for (source, name) in [("alias/../data", "file"), ("alias/../tree", "directory")] {
            treeboot()
                .args([command, source, "--target", &target(name)])
                .current_dir(repo.worktree_path())
                .assert()
                .success();
        }

        assert_tree(
            &repo.worktree_path().join(command),
            &[
                ("file", content("followed\n", "textual\n")),
                ("directory/", ""),
                (content("directory/followed", "directory/textual"), ""),
            ],
        );
    }
}

/// The path that is left when `..` is removed from the text does not matter,
/// whatever is there.
#[cfg(unix)]
pub(crate) fn copy_and_sync_should_not_use_the_textual_source_path() {
    let repo = git_worktree();
    let root = repo.root_path();
    write_tree(
        root,
        &[
            ("other/sub/deep/", ""),
            ("other/data", "value\n"),
            ("top", "top\n"),
        ],
    );
    symlink_dir("other/sub", root.join("alias"));
    symlink_dir("other/sub/deep", root.join("deep"));
    let assert_copied = |source: &str, content: &str| {
        for command in ["copy", "sync"] {
            treeboot()
                .args([command, "--required", source, "--target", "out"])
                .current_dir(repo.worktree_path())
                .assert()
                .success();
            let target = repo.worktree_path().join("out");
            assert_eq!(
                std::fs::read_to_string(&target).expect("source should be copied"),
                content
            );
            std::fs::remove_file(target).expect("target should be removed");
        }
    };

    assert_copied("alias/../data", "value\n");
    for text in ["missing", "data", "/"] {
        symlink_file(text, root.join("data"));
        assert_copied("alias/../data", "value\n");
        std::fs::remove_file(root.join("data")).expect("link should be removed");
    }
    // Textually, this is outside the root.
    assert_copied("deep/../../../top", "top\n");
}

#[cfg(unix)]
pub(crate) fn copy_and_sync_should_handle_source_symlink_with_directory_suffix() {
    let repo = git_worktree();
    write_tree(
        repo.root_path(),
        &[("shared/file", "value\n"), ("shared/child/", "")],
    );
    symlink_dir("shared", repo.root_path().join("link"));
    symlink_file("./file", repo.root_path().join("shared/ref"));
    write_tree(repo.worktree_path(), &[("shared/file", "unrelated\n")]);
    let absolute = repo.root_path().join("link").display().to_string();

    for command in ["copy", "sync"] {
        for (index, suffix) in ["/", "/."].into_iter().enumerate() {
            let relative_target = format!("{command}-relative-{index}");
            let absolute_target = format!("{command}-absolute-{index}");
            for (source, target) in [("link", &relative_target), (&absolute, &absolute_target)] {
                treeboot()
                    .args([command, &format!("{source}{suffix}"), "--target", target])
                    .current_dir(repo.worktree_path())
                    .assert()
                    .success();
            }

            assert_eq!(
                std::fs::read_link(repo.worktree_path().join(relative_target))
                    .expect("relative source should be recreated as a symlink"),
                std::path::Path::new("shared")
            );
            let copied = repo.worktree_path().join(absolute_target);
            assert!(!copied.is_symlink(), "{command} {suffix}");
            assert_tree(
                &copied,
                &[("child/", ""), ("file", "value\n"), ("ref@", "")],
            );
        }

        for source in ["shared/file/.", "missing/../shared/file/."] {
            let source = repo.root_path().join(source);
            treeboot()
                .arg(command)
                .arg(&source)
                .args(["--target", "file"])
                .current_dir(repo.worktree_path())
                .assert()
                .failure();
            assert!(!repo.worktree_path().join("file").exists());
        }

        // A link in the directory leads to the copy next to it.
        for source in [
            format!("{absolute}/"),
            format!("{absolute}/."),
            format!("{absolute}/child/.."),
            format!("{absolute}/missing/.."),
            "link/child/..".to_owned(),
            "link/missing/..".to_owned(),
        ] {
            treeboot()
                .args([command, &source, "--target", "link"])
                .current_dir(repo.worktree_path())
                .assert()
                .success();
            let copied = repo.worktree_path().join("link");
            assert!(!copied.is_symlink(), "{command} {source}");
            assert_eq!(
                std::fs::read_link(copied.join("ref"))
                    .expect("nested link should be recreated")
                    .as_os_str(),
                "./file",
                "{command} {source}"
            );
            std::fs::remove_dir_all(copied).expect("target should be removed");
        }
    }
}

pub(crate) fn preserved_symlink_should_lead_to_the_path_its_source_leads_to() {
    let repo = git_worktree();
    let root = repo.root_path();
    write_tree(
        root,
        &[
            ("other/sub/name", ""),
            ("other/data", ""),
            ("other/dir/", ""),
            ("src/dir/", ""),
        ],
    );
    for (text, link) in [
        ("../other/sub", "src/detour"),
        ("detour/../dir", "src/link"),
        ("other/sub", "alias"),
    ] {
        symlink_dir(display_path(text), root.join(link));
    }
    symlink_file(display_path("../data"), root.join("other/sub/up"));
    symlink_file("name", root.join("other/sub/plain"));
    let linked = |unix, windows| if cfg!(windows) { windows } else { unix };

    for command in ["copy", "sync"] {
        for (source, target, expected) in [
            ("src", "src/link", linked("../other/dir", "dir")),
            (
                "src",
                "deep/moved/link",
                linked("../../other/dir", "../../src/dir"),
            ),
            // The text applies to the directory that holds the link.
            ("alias/up", "up", "other/data"),
            ("alias/up", "alias/up", "../other/data"),
            // This needs no rewrite.
            ("alias/plain", "alias/plain", "name"),
        ] {
            let repo_target = if source == "src" {
                target.trim_end_matches("/link")
            } else {
                target
            };
            treeboot()
                .args([command, source, "--target", repo_target])
                .current_dir(repo.worktree_path())
                .assert()
                .success();

            let link = std::fs::read_link(repo.worktree_path().join(target))
                .expect("target should be a symlink");
            assert_eq!(
                link.as_os_str(),
                display_path(expected).as_str(),
                "{target}"
            );
        }
        for path in ["src", "deep", "alias"] {
            std::fs::remove_dir_all(repo.worktree_path().join(path))
                .expect("target should be removed");
        }
        std::fs::remove_file(repo.worktree_path().join("up")).expect("target should be removed");
    }
}

pub(crate) fn copy_and_sync_should_not_look_behind_a_source_symlink() {
    let repo = git_worktree();
    let outside = tempfile::NamedTempFile::new().expect("outside file should be created");
    write_tree(repo.root_path(), &[("shared/dir/file", "")]);
    symlink_file(outside.path(), repo.root_path().join("shared/dir/unsafe"));
    symlink_dir(display_path("shared/dir"), repo.root_path().join("link"));

    for command in ["copy", "sync"] {
        for (target, filter, expected) in [
            ("link", &[][..], "shared/dir"),
            ("deep/link", &[], "../shared/dir"),
            ("filtered", &["--include", "missing"], "shared/dir"),
        ] {
            let target = format!("{command}-{target}");
            treeboot()
                .args([command, "link", "--target", &target])
                .args(filter)
                .current_dir(repo.worktree_path())
                .assert()
                .success();

            let link = std::fs::read_link(repo.worktree_path().join(&target))
                .expect("target should be a symlink");
            assert_eq!(link.as_os_str(), display_path(expected).as_str());
        }
    }
}

fn sync_shared(repo: &GitWorktree) -> assert_cmd::assert::Assert {
    treeboot()
        .args(["sync", "shared", "--compare", "checksum", "--verbose"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
}

pub(crate) fn sync_verbose_should_report_concrete_file_actions() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("source directory should be created");
    write_file(&repo.root_path().join("shared/config"), "new\n");

    treeboot()
        .args(["sync", "shared", "--verbose"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains(format!(
            "treeboot: sync {} -> {}",
            display_path("shared/config"),
            display_path("shared/config")
        )));
}

pub(crate) fn sync_delete_should_remove_target_only_files() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("source directory should be created");
    std::fs::create_dir_all(repo.worktree_path().join("shared"))
        .expect("target directory should be created");
    write_file(&repo.root_path().join("shared/config"), "value\n");
    write_file(&repo.worktree_path().join("shared/extra"), "remove\n");

    treeboot()
        .args(["sync", "shared", "--delete"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "treeboot: sync shared -> shared (1 changed, 1 deleted)",
        ));

    assert!(!repo.worktree_path().join("shared/extra").exists());
}

pub(crate) fn sync_delete_should_preserve_ignored_target_only_files() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("source directory should be created");
    std::fs::create_dir_all(repo.worktree_path().join("shared/vendor/keep"))
        .expect("target directory should be created");
    write_file(&repo.worktree_path().join("shared/stale"), "remove\n");
    write_file(&repo.worktree_path().join("shared/vendor/drop"), "keep\n");
    write_file(
        &repo.worktree_path().join("shared/vendor/keep/remove"),
        "remove\n",
    );

    treeboot()
        .args([
            "sync",
            "shared",
            "--delete",
            "--ignore",
            "**/vendor/**",
            "--ignore",
            "!**/vendor/keep/**",
        ])
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    assert!(!repo.worktree_path().join("shared/stale").exists());
    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join("shared/vendor/drop"))
            .expect("ignored target should be readable"),
        "keep\n"
    );
    assert!(
        !repo
            .worktree_path()
            .join("shared/vendor/keep/remove")
            .exists()
    );
}

pub(crate) fn sync_should_not_update_ignored_directory_contents_with_unrelated_negation() {
    let repo = git_worktree();
    write_tree(
        &repo.root_path().join("shared"),
        &[
            ("config", "root\n"),
            ("vendor/f", "root version\n"),
            ("vendor/nested/f", "root version\n"),
            ("vendor/new/f", "root version\n"),
        ],
    );
    let target = repo.worktree_path().join("shared");
    let ignored = [
        ("vendor/", ""),
        ("vendor/f", "local\n"),
        ("vendor/nested/", ""),
        ("vendor/nested/f", "local\n"),
    ];
    write_tree(&target, &ignored);

    treeboot()
        .args(["sync", "shared", "--ignore", "vendor", "--ignore", "!keep"])
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    let mut expected = ignored.to_vec();
    expected.push(("config", "root\n"));
    assert_tree(&target, &expected);
}

pub(crate) fn copy_should_not_create_ignored_directory_contents_with_unrelated_negation() {
    let repo = git_worktree();
    write_tree(
        &repo.root_path().join("shared"),
        &[
            ("config", "root\n"),
            ("vendor/f", "root\n"),
            ("vendor/nested/f", "root\n"),
        ],
    );

    treeboot()
        .args(["copy", "shared", "--ignore", "vendor", "--ignore", "!keep"])
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    assert_tree(
        &repo.worktree_path().join("shared"),
        &[("config", "root\n")],
    );
}

pub(crate) fn copy_force_should_not_replace_ignored_directory_contents_with_unrelated_negation() {
    let repo = git_worktree();
    write_tree(
        &repo.root_path().join("shared"),
        &[
            ("config", "root\n"),
            ("vendor/f", "root\n"),
            ("vendor/nested/f", "root\n"),
        ],
    );
    let target = repo.worktree_path().join("shared");
    write_tree(
        &target,
        &[
            ("config", "local\n"),
            ("vendor/f", "local\n"),
            ("vendor/nested/f", "local\n"),
        ],
    );

    treeboot()
        .args([
            "copy", "shared", "--force", "--ignore", "vendor", "--ignore", "!keep",
        ])
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    assert_tree(
        &target,
        &[
            ("config", "root\n"),
            ("vendor/", ""),
            ("vendor/f", "local\n"),
            ("vendor/nested/", ""),
            ("vendor/nested/f", "local\n"),
        ],
    );
}

/// Protects everything below `vendor` with a rule of its own, so that these
/// cases do not also depend on protection inherited from the directory.
const EXPLICIT_VENDOR_RULES: [&str; 3] = ["vendor", "vendor/**", "!vendor/keep"];

/// Runs `sync shared --delete` with `ignore`, first as a dry run. Asserts that
/// the dry run reports exactly `deleted` and changes nothing, that the real run
/// reports as many deletions, and that it turns `before` into `after`.
#[track_caller]
fn assert_sync_delete(
    repo: &GitWorktree,
    ignore: &[&str],
    deleted: &[&str],
    before: &[(&str, &str)],
    after: &[(&str, &str)],
) {
    let target = repo.worktree_path().join("shared");
    let mut args = vec!["sync", "shared", "--delete"];
    args.extend(ignore.iter().flat_map(|pattern| ["--ignore", *pattern]));

    let output = treeboot()
        .args(&args)
        .args(["--dry-run", "--verbose"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let stdout = String::from_utf8(output).expect("dry-run output should be UTF-8");
    let reported = stdout
        .lines()
        .filter(|line| line.contains("delete"))
        .collect::<Vec<_>>();
    assert_eq!(
        reported.len(),
        deleted.len(),
        "dry run should report each deletion once: {reported:?}"
    );
    for path in deleted {
        let path = format!(" {}", display_path(path));
        // Where names differ only in case, output may use either spelling.
        assert!(
            reported
                .iter()
                .any(|line| line.to_lowercase().ends_with(&path.to_lowercase())),
            "dry run should report deleting{path}: {reported:?}"
        );
    }
    assert_tree(&target, before);

    let assert = treeboot()
        .args(&args)
        .current_dir(repo.worktree_path())
        .assert()
        .success();
    if deleted.is_empty() {
        assert.stdout(predicate::str::contains("deleted").not());
    } else {
        let count = deleted.len();
        assert.stdout(
            predicate::str::contains(format!("({count} deleted"))
                .or(predicate::str::contains(format!(", {count} deleted"))),
        );
    }
    assert_tree(&target, after);
}

pub(crate) fn sync_delete_should_preserve_ignored_directory_contents_with_unrelated_negation() {
    let repo = git_worktree();
    write_tree(
        &repo.root_path().join("shared"),
        &[
            ("config", "root\n"),
            ("vendor/f", "root version\n"),
            ("vendor/nested/f", "root version\n"),
        ],
    );
    let ignored = [
        ("vendor/", ""),
        ("vendor/f", "local\n"),
        ("vendor/mine", "local\n"),
        ("vendor/nested/", ""),
        ("vendor/nested/f", "local\n"),
        ("vendor/nested/mine", "local\n"),
        ("vendor/only/", ""),
        ("vendor/only/mine", "local\n"),
    ];
    let mut before = ignored.to_vec();
    before.push(("stale", "remove\n"));
    write_tree(&repo.worktree_path().join("shared"), &before);
    let mut after = ignored.to_vec();
    after.push(("config", "root\n"));

    assert_sync_delete(
        &repo,
        &["vendor", "!keep"],
        &["shared/stale"],
        &before,
        &after,
    );
}

/// Returns `kept` plus, where the file system keeps the source spelling apart
/// from the worktree's, the `separate` entries that the operation then creates.
fn tree_with_separate_names<'a>(
    kept: &[(&'a str, &'a str)],
    aliased: bool,
    separate: &[(&'a str, &'a str)],
) -> Vec<(&'a str, &'a str)> {
    let mut tree = kept.to_vec();
    if !aliased {
        tree.extend_from_slice(separate);
    }
    tree
}

/// Runs `args` on a tree whose ignored names differ in case between the source
/// and the worktree, and asserts that the worktree's ignored entries survive.
#[track_caller]
fn assert_ignored_target_aliases_kept(args: &[&str]) {
    let repo = git_worktree();
    let aliased = names_alias(repo.worktree_path(), "vendor", "Vendor");
    write_tree(
        &repo.root_path().join("shared"),
        &[
            ("config", "root version\n"),
            ("Local.env", "root version\n"),
            ("Vendor/f", "root version\n"),
            ("Vendor/new", "root version\n"),
        ],
    );
    let target = repo.worktree_path().join("shared");
    let ignored = [
        ("local.env", "local\n"),
        ("vendor/", ""),
        ("vendor/f", "local\n"),
        ("vendor/mine", "local\n"),
    ];
    write_tree(&target, &ignored);
    write_tree(&target, &[("config", "local\n")]);

    treeboot()
        .args(args)
        .args(["--ignore", "vendor/", "--ignore", "local.env"])
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    let mut expected = tree_with_separate_names(
        &ignored,
        aliased,
        &[
            ("Local.env", "root version\n"),
            ("Vendor/", ""),
            ("Vendor/f", "root version\n"),
            ("Vendor/new", "root version\n"),
        ],
    );
    expected.push(("config", "root version\n"));
    assert_tree(&target, &expected);
}

pub(crate) fn copy_force_should_keep_ignored_target_reached_by_another_spelling() {
    assert_ignored_target_aliases_kept(&["copy", "shared", "--force"]);
}

pub(crate) fn sync_should_keep_ignored_target_reached_by_another_spelling() {
    assert_ignored_target_aliases_kept(&["sync", "shared"]);
}

pub(crate) fn sync_delete_should_keep_ignored_target_reached_by_another_spelling() {
    let repo = git_worktree();
    let aliased = names_alias(repo.worktree_path(), "vendor", "Vendor");
    write_tree(
        &repo.root_path().join("shared"),
        &[("config", "root\n"), ("Vendor/f", "root version\n")],
    );
    let target = repo.worktree_path().join("shared");
    let ignored = [
        ("vendor/", ""),
        ("vendor/f", "local\n"),
        ("vendor/mine", "local\n"),
    ];
    let mut before = ignored.to_vec();
    before.push(("stale", "remove\n"));
    let mut after = tree_with_separate_names(
        &ignored,
        aliased,
        &[("Vendor/", ""), ("Vendor/f", "root version\n")],
    );
    after.push(("config", "root\n"));

    let mut ignore_lists = vec![vec!["vendor/"], vec!["vendor/**"], vec!["vendor/", "!keep"]];
    // The source spelling says nothing about a separate `vendor`.
    if aliased {
        ignore_lists.push(vec!["Vendor/"]);
    }
    for ignore in ignore_lists {
        write_tree(&target, &before);
        assert_sync_delete(&repo, &ignore, &["shared/stale"], &before, &after);
        std::fs::remove_dir_all(&target).expect("target should be removed");
    }
}

pub(crate) fn sync_delete_should_keep_anchored_ignored_path_below_another_spelling() {
    let repo = git_worktree();
    let aliased = names_alias(repo.worktree_path(), "vendor", "Vendor");
    write_tree(
        &repo.root_path().join("shared"),
        &[("Vendor/f", "root version\n")],
    );
    let target = repo.worktree_path().join("shared");
    let before = [
        ("vendor/", ""),
        ("vendor/cache/", ""),
        ("vendor/cache/mine", "local\n"),
        ("vendor/f", "local\n"),
        ("vendor/stale", "remove\n"),
    ];
    let cache = [
        ("vendor/", ""),
        ("vendor/cache/", ""),
        ("vendor/cache/mine", "local\n"),
    ];

    if !aliased {
        write_tree(&target, &before);
        assert_sync_delete(
            &repo,
            &["/vendor/cache"],
            &["shared/vendor/f", "shared/vendor/stale"],
            &before,
            &tree_with_separate_names(
                &cache,
                aliased,
                &[("Vendor/", ""), ("Vendor/f", "root version\n")],
            ),
        );
        return;
    }

    let mut after = cache.to_vec();
    after.push(("vendor/f", "root version\n"));
    for pattern in ["/vendor/cache", "/Vendor/cache"] {
        write_tree(&target, &before);
        assert_sync_delete(&repo, &[pattern], &["shared/Vendor/stale"], &before, &after);
        std::fs::remove_dir_all(&target).expect("target should be removed");
    }
}

pub(crate) fn sync_delete_should_reinclude_below_ignored_target_with_another_spelling() {
    let repo = git_worktree();
    let aliased = names_alias(repo.worktree_path(), "vendor", "Vendor");
    write_tree(
        &repo.root_path().join("shared"),
        &[
            ("Vendor/drop", "root version\n"),
            ("Vendor/keep", "root version\n"),
        ],
    );
    let separate = [
        ("Vendor/", ""),
        ("Vendor/drop", "root version\n"),
        ("Vendor/keep", "root version\n"),
    ];
    let target = repo.worktree_path().join("shared");
    let before = [
        ("vendor/", ""),
        ("vendor/drop", "local\n"),
        ("vendor/keep", "local\n"),
        ("vendor/stale", "remove\n"),
    ];

    // Only the worktree's spelling is ignored, so only a `!` pattern for that
    // spelling re-includes a path.
    write_tree(&target, &before);
    assert_sync_delete(
        &repo,
        &["vendor/", "!/Vendor/keep"],
        &[],
        &before,
        &tree_with_separate_names(&before, aliased, &separate),
    );
    std::fs::remove_dir_all(&target).expect("target should be removed");

    write_tree(&target, &before);
    let mut deleted = vec!["shared/vendor/stale"];
    let mut kept = vec![("vendor/", ""), ("vendor/drop", "local\n")];
    if aliased {
        kept.push(("vendor/keep", "root version\n"));
    } else {
        deleted.push("shared/vendor/keep");
    }
    assert_sync_delete(
        &repo,
        &["vendor/", "!/vendor/keep", "!/vendor/stale"],
        &deleted,
        &before,
        &tree_with_separate_names(&kept, aliased, &separate),
    );
}

pub(crate) fn ambiguous_target_spelling_should_fail_before_side_effects() {
    let repo = git_worktree();
    let aliased = names_alias(repo.worktree_path(), "vendor", "Vendor");
    write_tree(
        &repo.root_path().join("shared"),
        &[("Local.env", "root version\n"), ("config", "root\n")],
    );
    let target = repo.worktree_path().join("shared");
    let before = [("local.env", "local\n"), ("other.env", "local\n")];
    write_tree(&target, &before[..1]);
    std::fs::hard_link(target.join("local.env"), target.join("other.env"))
        .expect("hard link should be created");

    let assert = treeboot()
        .args(["sync", "shared", "--ignore", "local.env"])
        .current_dir(repo.worktree_path())
        .assert();

    if aliased {
        assert.failure();
        assert_tree(&target, &before);
    } else {
        assert.success();
    }
}

pub(crate) fn include_should_not_create_parents_of_path_ignored_under_target_spelling() {
    let repo = git_worktree();
    let aliased = names_alias(repo.worktree_path(), "vendor", "Vendor");
    write_tree(
        &repo.root_path().join("shared"),
        &[("Vendor/docs/guide.md", "root\n"), ("readme.md", "root\n")],
    );
    let target = repo.worktree_path().join("shared");
    let kept = [("vendor/", ""), ("vendor/mine", "local\n")];
    write_tree(&target, &kept);

    treeboot()
        .args(["sync", "shared", "--include", "**/*.md"])
        .args(["--ignore", "/vendor/docs/*"])
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    let mut expected = tree_with_separate_names(
        &kept,
        aliased,
        &[
            ("Vendor/", ""),
            ("Vendor/docs/", ""),
            ("Vendor/docs/guide.md", "root\n"),
        ],
    );
    expected.push(("readme.md", "root\n"));
    assert_tree(&target, &expected);
}

pub(crate) fn sync_delete_should_keep_ignored_target_with_another_unicode_form() {
    let repo = git_worktree();
    // The same name with a precomposed `é` and with `e` plus an accent.
    let aliased = names_alias(repo.worktree_path(), "cafe\u{301}", "caf\u{e9}");
    write_tree(
        &repo.root_path().join("shared"),
        &[("config", "root\n"), ("caf\u{e9}/f", "root version\n")],
    );
    let ignored = [
        ("cafe\u{301}/", ""),
        ("cafe\u{301}/f", "local\n"),
        ("cafe\u{301}/mine", "local\n"),
    ];
    let mut before = ignored.to_vec();
    before.push(("stale", "remove\n"));
    write_tree(&repo.worktree_path().join("shared"), &before);
    let mut after = tree_with_separate_names(
        &ignored,
        aliased,
        &[("caf\u{e9}/", ""), ("caf\u{e9}/f", "root version\n")],
    );
    after.push(("config", "root\n"));

    assert_sync_delete(&repo, &["cafe\u{301}/"], &["shared/stale"], &before, &after);
}

pub(crate) fn sync_delete_should_delete_reincluded_path_below_ignored_directory_once() {
    let repo = git_worktree();
    write_tree(
        &repo.root_path().join("shared"),
        &[("vendor/drop", "root version\n")],
    );
    let before = [
        ("vendor/", ""),
        ("vendor/drop", "local\n"),
        ("vendor/keep", "remove\n"),
    ];
    write_tree(&repo.worktree_path().join("shared"), &before);

    assert_sync_delete(
        &repo,
        &["vendor", "!vendor/keep"],
        &["shared/vendor/keep"],
        &before,
        &[("vendor/", ""), ("vendor/drop", "local\n")],
    );
}

pub(crate) fn sync_delete_should_delete_reincluded_path_where_ignored_source_is_file() {
    let repo = git_worktree();
    write_tree(&repo.root_path().join("shared"), &[("vendor", "root\n")]);
    let before = [
        ("vendor/", ""),
        ("vendor/drop", "local\n"),
        ("vendor/keep", "remove\n"),
    ];
    write_tree(&repo.worktree_path().join("shared"), &before);

    assert_sync_delete(
        &repo,
        &EXPLICIT_VENDOR_RULES,
        &["shared/vendor/keep"],
        &before,
        &[("vendor/", ""), ("vendor/drop", "local\n")],
    );
}

pub(crate) fn sync_delete_should_empty_reincluded_directory_where_ignored_source_is_file() {
    let repo = git_worktree();
    write_tree(&repo.root_path().join("shared"), &[("vendor", "root\n")]);
    let before = [("vendor/", ""), ("vendor/extra", "remove\n")];
    write_tree(&repo.worktree_path().join("shared"), &before);

    // `!vendor/` re-includes only the directory, so the source file stays
    // ignored and still keeps the directory itself from being target-only.
    assert_sync_delete(
        &repo,
        &["vendor", "!vendor/"],
        &["shared/vendor/extra"],
        &before,
        &[("vendor/", "")],
    );
}

pub(crate) fn sync_delete_should_keep_every_target_only_parent_of_ignored_path() {
    let repo = git_worktree();
    write_tree(repo.root_path(), &[("shared/", "")]);
    let before = [
        ("outer/", ""),
        ("outer/inner/", ""),
        ("outer/inner/junk", "remove\n"),
        ("outer/inner/secret", "local\n"),
    ];
    write_tree(&repo.worktree_path().join("shared"), &before);

    assert_sync_delete(
        &repo,
        &["secret"],
        &["shared/outer/inner/junk"],
        &before,
        &[
            ("outer/", ""),
            ("outer/inner/", ""),
            ("outer/inner/secret", "local\n"),
        ],
    );
}

pub(crate) fn sync_delete_should_keep_ignored_target_only_directory_with_only_reincluded_paths() {
    let repo = git_worktree();
    write_tree(repo.root_path(), &[("shared/", "")]);
    let before = [
        ("vendor/", ""),
        ("vendor/keep/", ""),
        ("vendor/keep/nested", "remove\n"),
    ];
    write_tree(&repo.worktree_path().join("shared"), &before);

    assert_sync_delete(
        &repo,
        &["vendor", "!vendor/keep"],
        &["shared/vendor/keep"],
        &before,
        &[("vendor/", "")],
    );
}

pub(crate) fn sync_delete_should_accept_ignored_target_file_where_source_is_directory() {
    let repo = git_worktree();
    write_tree(
        &repo.root_path().join("shared"),
        &[("vendor/nested/f", "root\n")],
    );
    let before = [("vendor", "local\n")];
    write_tree(&repo.worktree_path().join("shared"), &before);

    assert_sync_delete(&repo, &EXPLICIT_VENDOR_RULES, &[], &before, &before);
}

#[cfg(unix)]
pub(crate) fn sync_delete_should_not_follow_ignored_source_symlink() {
    let repo = git_worktree();
    write_tree(
        repo.root_path(),
        &[("shared/", ""), ("elsewhere/keep", "root\n")],
    );
    symlink_dir("../elsewhere", repo.root_path().join("shared/vendor"));
    let before = [
        ("vendor/", ""),
        ("vendor/drop", "local\n"),
        ("vendor/keep", "remove\n"),
    ];
    write_tree(&repo.worktree_path().join("shared"), &before);

    assert_sync_delete(
        &repo,
        &EXPLICIT_VENDOR_RULES,
        &["shared/vendor/keep"],
        &before,
        &[("vendor/", ""), ("vendor/drop", "local\n")],
    );
}

#[cfg(unix)]
pub(crate) fn sync_delete_should_not_look_behind_ignored_target_symlink() {
    let repo = git_worktree();
    write_tree(&repo.root_path().join("shared"), &[("vendor/a/", "")]);
    let linked = [("a/", ""), ("a/keep", "local\n")];
    write_tree(&repo.worktree_path().join("linked"), &linked);
    write_tree(repo.worktree_path(), &[("shared/", "")]);
    symlink_dir("../linked", repo.worktree_path().join("shared/vendor"));

    assert_sync_delete(
        &repo,
        &["vendor", "vendor/a", "!vendor/a/keep"],
        &[],
        &[("vendor@", "")],
        &[("vendor@", "")],
    );
    assert_tree(&repo.worktree_path().join("linked"), &linked);
}

pub(crate) fn reincluded_path_should_reject_target_parent_file() {
    for command in [
        &["copy"][..],
        &["copy", "--force"],
        &["sync"],
        &["sync", "--delete"],
    ] {
        let repo = git_worktree();
        write_tree(
            repo.root_path(),
            &[
                (".env", "TOKEN=1\n"),
                ("shared/vendor/nested/keep", "root\n"),
            ],
        );
        let blocked = [("vendor", "local\n")];
        write_tree(&repo.worktree_path().join("shared"), &blocked);

        for dry_run in [&["--dry-run"][..], &[]] {
            treeboot()
                .args(command)
                .args([".env", "shared"])
                .args(["--ignore", "vendor", "--ignore", "!vendor/nested/keep"])
                .args(dry_run)
                .current_dir(repo.worktree_path())
                .assert()
                .code(1);

            assert_tree(&repo.worktree_path().join("shared"), &blocked);
            assert!(
                !repo.worktree_path().join(".env").exists(),
                "an earlier operation should not be applied"
            );
        }
    }
}

/// `vendor/nested` is created only as the parent of a re-included path, and
/// `vendor/nest` is ignored and never created.
#[cfg(unix)]
pub(crate) fn symlink_warning_should_account_for_created_parents_of_reincluded_paths() {
    for (command, referent, is_created) in [
        ("copy", "vendor/nested", true),
        ("copy", "vendor/nest", false),
        ("sync", "vendor/nested", true),
        ("sync", "vendor/nest", false),
    ] {
        let repo = git_worktree();
        write_tree(
            &repo.root_path().join("shared"),
            &[
                ("vendor/nested/keep", "root\n"),
                ("vendor/nest/drop", "root\n"),
            ],
        );
        symlink_dir(referent, repo.root_path().join("shared/link"));

        for dry_run in [&["--dry-run"][..], &[]] {
            let assert = treeboot()
                .args([command, "shared", "--ignore", "vendor"])
                .args(["--ignore", "!vendor/nested/keep"])
                .args(dry_run)
                .current_dir(repo.worktree_path())
                .assert()
                .success();

            if is_created {
                assert
                    .stdout(predicate::str::contains("treeboot: warning: ").not())
                    .stderr(predicate::str::contains("treeboot: warning: ").not());
            } else {
                assert_single_warning_line(&assert.get_output().stdout, "stdout");
            }
        }

        assert_eq!(
            repo.worktree_path().join("shared/link").exists(),
            is_created,
            "{command} link to {referent}"
        );
    }
}

#[cfg(unix)]
#[track_caller]
fn assert_reincluded_path_rejects_target_parent_symlink(command: &[&str]) {
    let repo = git_worktree();
    write_tree(
        repo.root_path(),
        &[(".env", "TOKEN=1\n"), ("shared/vendor/keep", "root\n")],
    );
    let linked = [("keep", "local\n")];
    write_tree(&repo.worktree_path().join("linked"), &linked);
    write_tree(repo.worktree_path(), &[("shared/", "")]);
    symlink_dir("../linked", repo.worktree_path().join("shared/vendor"));

    for dry_run in [&["--dry-run"][..], &[]] {
        treeboot()
            .args(command)
            .args([".env", "shared"])
            .args(["--ignore", "vendor", "--ignore", "!vendor/keep"])
            .args(dry_run)
            .current_dir(repo.worktree_path())
            .assert()
            .code(1)
            .stderr(predicate::str::contains("symlink"));

        assert_tree(&repo.worktree_path().join("linked"), &linked);
        assert_tree(&repo.worktree_path().join("shared"), &[("vendor@", "")]);
        assert!(
            !repo.worktree_path().join(".env").exists(),
            "an earlier operation should not be applied"
        );
    }
}

#[cfg(unix)]
pub(crate) fn copy_should_reject_symlinked_target_parent_of_reincluded_path() {
    assert_reincluded_path_rejects_target_parent_symlink(&["copy"]);
    assert_reincluded_path_rejects_target_parent_symlink(&["copy", "--force"]);
}

#[cfg(unix)]
pub(crate) fn sync_should_reject_symlinked_target_parent_of_reincluded_path() {
    assert_reincluded_path_rejects_target_parent_symlink(&["sync"]);
    assert_reincluded_path_rejects_target_parent_symlink(&["sync", "--delete"]);
}

pub(crate) fn sync_delete_should_preserve_config_default_ignored_target_only_files() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("source directory should be created");
    std::fs::create_dir_all(repo.worktree_path().join("shared"))
        .expect("target directory should be created");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"default_ignore = [".DS_Store"]"#,
    );
    write_file(&repo.worktree_path().join("shared/stale"), "remove\n");
    write_file(&repo.worktree_path().join("shared/.DS_Store"), "keep\n");

    treeboot()
        .args(["sync", "shared", "--delete"])
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    assert!(!repo.worktree_path().join("shared/stale").exists());
    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join("shared/.DS_Store"))
            .expect("ignored target should be readable"),
        "keep\n"
    );
}

pub(crate) fn sync_delete_should_allow_cli_ignore_to_reinclude_config_default_ignore() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("source directory should be created");
    std::fs::create_dir_all(repo.worktree_path().join("shared"))
        .expect("target directory should be created");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"default_ignore = [".DS_Store"]"#,
    );
    write_file(&repo.worktree_path().join("shared/stale"), "remove\n");
    write_file(&repo.worktree_path().join("shared/.DS_Store"), "remove\n");

    treeboot()
        .args(["sync", "shared", "--delete", "--ignore", "!.DS_Store"])
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    assert!(!repo.worktree_path().join("shared/stale").exists());
    assert!(!repo.worktree_path().join("shared/.DS_Store").exists());
}

pub(crate) fn sync_no_delete_should_preserve_target_only_files() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("source directory should be created");
    std::fs::create_dir_all(repo.worktree_path().join("shared"))
        .expect("target directory should be created");
    write_file(&repo.root_path().join("shared/config"), "value\n");
    write_file(&repo.worktree_path().join("shared/extra"), "keep\n");

    treeboot()
        .args(["sync", "shared", "--no-delete"])
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join("shared/extra"))
            .expect("extra file should remain"),
        "keep\n"
    );
}

pub(crate) fn dry_run_should_report_without_mutation() {
    let repo = git_worktree();
    write_file(&repo.root_path().join(".env"), "TOKEN=1\n");

    treeboot()
        .args(["copy", ".env", "--dry-run"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "treeboot: would copy .env -> .env",
        ));

    assert!(!repo.worktree_path().join(".env").exists());
}

pub(crate) fn force_should_replace_supported_targets() {
    let repo = git_worktree();
    write_file(&repo.root_path().join(".env"), "new\n");
    write_file(&repo.worktree_path().join(".env"), "old\n");

    treeboot()
        .args(["copy", ".env", "--force"])
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join(".env"))
            .expect("target should be readable"),
        "new\n"
    );
}

pub(crate) fn replacing_read_only_target_should_touch_only_its_own_entry() {
    for command in [&["copy", "--force"][..], &["sync"]] {
        let repo = git_worktree();
        let target = repo.worktree_path().join("shared");
        write_tree(repo.root_path(), &[("shared/config", "changed\n")]);
        write_tree(&target, &[("config", "old\n")]);
        std::fs::hard_link(target.join("config"), target.join("other"))
            .expect("hard link should be created");
        set_read_only(&target.join("config"));

        treeboot()
            .args(command)
            .arg("shared")
            .current_dir(repo.worktree_path())
            .assert()
            .success();

        assert_tree(&target, &[("config", "changed\n"), ("other", "old\n")]);
        let metadata =
            std::fs::metadata(target.join("config")).expect("target metadata should be readable");
        assert!(!metadata.permissions().readonly());
    }
}

pub(crate) fn replacing_links_and_files_should_not_write_through_links() {
    let names = [
        "file-link",
        "dir-link",
        "file",
        "dir-over-link",
        "dir-over-file",
    ];

    for command in [&["copy", "--force"][..], &["sync"], &["symlink", "--force"]] {
        let repo = git_worktree();
        let target = repo.worktree_path().join("shared");
        let outside = tempfile::TempDir::new().expect("outside directory should be created");
        write_tree(outside.path(), &[("dir/file", "outside\n")]);
        let outside_dir = outside.path().join("dir");
        for root in [repo.root_path(), repo.worktree_path()] {
            write_tree(root, &[("dir/file", "inside\n"), ("shared/", "")]);
        }
        for name in &names[..3] {
            write_file(&repo.root_path().join("shared").join(name), "changed\n");
        }
        for name in &names[3..] {
            symlink_dir(
                std::path::Path::new("..").join("dir"),
                repo.root_path().join("shared").join(name),
            );
        }
        symlink_file(outside_dir.join("file"), target.join("file-link"));
        symlink_dir(&outside_dir, target.join("dir-link"));
        write_file(&target.join("file"), "old\n");
        symlink_dir(&outside_dir, target.join("dir-over-link"));
        write_file(&target.join("dir-over-file"), "old\n");

        treeboot()
            .args(command)
            .args(names.map(|name| format!("shared/{name}")))
            .current_dir(repo.worktree_path())
            .assert()
            .success();

        if command[0] == "symlink" {
            let links = names.map(|name| format!("{name}@"));
            assert_tree(&target, &links.each_ref().map(|link| (link.as_str(), "")));
        } else {
            assert_tree(
                &target,
                &[
                    ("file-link", "changed\n"),
                    ("dir-link", "changed\n"),
                    ("file", "changed\n"),
                    ("dir-over-link@", ""),
                    ("dir-over-file@", ""),
                ],
            );
        }
        for (path, expected) in [
            ("file-link", "changed\n"),
            ("dir-link", "changed\n"),
            ("file", "changed\n"),
            ("dir-over-link/file", "inside\n"),
            ("dir-over-file/file", "inside\n"),
        ] {
            let content = std::fs::read_to_string(target.join(path))
                .unwrap_or_else(|error| panic!("{path} should be readable: {error}"));
            assert_eq!(content, expected, "{command:?} {path}");
        }
        assert_tree(outside.path(), &[("dir/", ""), ("dir/file", "outside\n")]);
    }
}

#[cfg(unix)]
pub(crate) fn force_should_keep_target_when_source_cannot_be_opened() {
    use std::os::unix::fs::PermissionsExt;

    let repo = git_worktree();
    let source = repo.root_path().join(".env");
    write_file(&source, "new\n");
    write_file(&repo.worktree_path().join(".env"), "old\n");
    std::fs::set_permissions(&source, std::fs::Permissions::from_mode(0o000))
        .expect("source mode should be set");
    if std::fs::File::open(&source).is_ok() {
        skip("requires a user that file permissions apply to");
    }

    treeboot()
        .args(["copy", ".env", "--force"])
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::is_empty().not());

    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join(".env"))
            .ok()
            .as_deref(),
        Some("old\n")
    );
}

pub(crate) fn root_checkout_should_skip_manual_file_operations() {
    let repo = git_repo();
    write_file(&repo.path().join(".env"), "TOKEN=1\n");

    treeboot()
        .args(["copy", ".env"])
        .current_dir(repo.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "treeboot: This is not a work tree",
        ))
        .stdout(predicate::str::contains("treeboot: copy").not());
}

pub(crate) fn root_checkout_should_skip_manual_config_parsing() {
    let repo = git_repo();
    write_file(&repo.path().join(".env"), "TOKEN=1\n");
    write_file(&repo.path().join(".treeboot.toml"), "invalid = [\n");

    treeboot()
        .args(["copy", ".env"])
        .current_dir(repo.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "treeboot: This is not a work tree",
        ))
        .stderr(predicate::str::contains("invalid config").not());
}

pub(crate) fn strict_root_checkout_should_fail_manual_file_operations() {
    let repo = git_repo();

    treeboot()
        .args(["copy", ".env", "--strict"])
        .current_dir(repo.path())
        .assert()
        .code(1)
        .stdout(predicate::str::contains(
            "treeboot: This is not a work tree",
        ))
        .stderr(predicate::str::contains(
            "treeboot: This is not a work tree",
        ));
}

pub(crate) fn invalid_operation_specific_flags_should_be_usage_errors() {
    treeboot()
        .args(["copy", ".env", "--compare", "checksum"])
        .assert()
        .code(2)
        .stderr(predicate::str::is_empty().not());

    treeboot()
        .args(["symlink", ".env", "--symlinks", "preserve"])
        .assert()
        .code(2)
        .stderr(predicate::str::is_empty().not());

    treeboot()
        .args(["symlink", ".env", "--ignore-metadata", "permissions"])
        .assert()
        .code(2)
        .stderr(predicate::str::is_empty().not());

    treeboot()
        .args(["symlink", ".env", "--ignore", "**/vendor/**"])
        .assert()
        .code(2)
        .stderr(predicate::str::is_empty().not());
}

pub(crate) fn required_missing_source_should_fail_without_config_locations() {
    let repo = git_worktree();

    treeboot()
        .args(["copy", "missing", "--required"])
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("invalid copy file operation"))
        .stderr(predicate::str::contains("required source does not exist"))
        .stderr(predicate::str::contains("invalid config").not())
        .stderr(predicate::str::contains("line").not());
}

pub(crate) fn duplicate_manual_targets_should_fail_before_side_effects() {
    let repo = git_worktree();
    write_file(&repo.root_path().join("a"), "value\n");

    treeboot()
        .args(["copy", "a", "./a"])
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("invalid copy file operation"))
        .stderr(predicate::str::contains("duplicate target"));

    assert!(!repo.worktree_path().join("a").exists());
}

pub(crate) fn overlapping_manual_sync_delete_targets_should_fail_before_side_effects() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared/nested"))
        .expect("nested source should be created");
    write_file(&repo.root_path().join("shared/nested/config"), "value\n");

    treeboot()
        .args(["sync", "--delete", "shared", "shared/nested"])
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("invalid sync file operation"))
        .stderr(predicate::str::contains("overlapping targets"));

    assert!(!repo.worktree_path().join("shared").exists());
}

pub(crate) fn unsafe_source_symlink_should_fail_before_side_effects() {
    let repo = git_worktree();
    let outside = repo
        .worktree_path()
        .parent()
        .expect("worktree should have parent")
        .join("outside-secret");
    write_file(&outside, "secret\n");
    std::fs::create_dir_all(repo.root_path().join("unsafe"))
        .expect("source directory should be created");
    symlink_file(&outside, repo.root_path().join("unsafe/link"));

    treeboot()
        .args(["copy", "unsafe"])
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("invalid copy file operation"))
        .stderr(predicate::str::contains("unsafe symlink"));

    assert!(!repo.worktree_path().join("unsafe").exists());
}

pub(crate) fn unsafe_source_symlink_below_ignored_directory_should_fail_only_when_reincluded() {
    let repo = git_worktree();
    let outside = repo
        .worktree_path()
        .parent()
        .expect("worktree should have parent")
        .join("outside-secret");
    write_file(&outside, "secret\n");
    write_tree(
        &repo.root_path().join("shared"),
        &[("config", "root\n"), ("vendor/", "")],
    );
    symlink_file(&outside, repo.root_path().join("shared/vendor/link"));

    treeboot()
        .args([
            "copy",
            "shared",
            "--ignore",
            "vendor",
            "--ignore",
            "!vendor/link",
        ])
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("unsafe symlink"));
    assert!(!repo.worktree_path().join("shared").exists());

    treeboot()
        .args(["copy", "shared", "--ignore", "vendor", "--ignore", "!keep"])
        .current_dir(repo.worktree_path())
        .assert()
        .success();
    assert_tree(
        &repo.worktree_path().join("shared"),
        &[("config", "root\n")],
    );
}

pub(crate) fn manual_commands_should_fail_on_invalid_config_before_side_effects() {
    let repo = git_worktree();
    write_file(&repo.root_path().join(".env"), "TOKEN=1\n");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        "invalid = [\n",
    );

    treeboot()
        .args(["copy", ".env"])
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("invalid config"));

    assert!(!repo.worktree_path().join(".env").exists());
}

pub(crate) fn manual_commands_should_use_config_runtime_policy() {
    let repo = git_worktree();
    let outside_parent =
        tempfile::TempDir::new_in(repo.root_path().parent().expect("root should have parent"))
            .expect("outside source parent should be created");
    let outside = outside_parent.path().join("outside.env");
    let relative_source = std::path::Path::new("..")
        .join(
            outside_parent
                .path()
                .file_name()
                .expect("outside source parent should have a name"),
        )
        .join("outside.env");
    write_file(&outside, "TOKEN=1\n");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        "dangerously_allow_sources_outside_root = true\n",
    );

    treeboot()
        .args(["copy", "--target", "copied.env"])
        .arg(&relative_source)
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains(format!(
            "treeboot: copy {} -> copied.env",
            relative_source.display()
        )));

    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join("copied.env"))
            .expect("outside source should be copied"),
        "TOKEN=1\n"
    );
}

pub(crate) fn manual_commands_should_reject_targets_outside_worktree_by_default() {
    let repo = git_worktree();
    let outside = repo
        .worktree_path()
        .parent()
        .expect("worktree should have parent")
        .join("outside-target.env");
    write_file(&repo.root_path().join(".env"), "TOKEN=1\n");

    treeboot()
        .args([
            OsStr::new("copy"),
            OsStr::new("--target"),
            outside.as_os_str(),
            OsStr::new(".env"),
        ])
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("invalid copy file operation"))
        .stderr(predicate::str::contains("target resolves outside worktree"));

    assert!(!outside.exists());
}

pub(crate) fn manual_commands_should_allow_configured_targets_outside_worktree() {
    let repo = git_worktree();
    let outside = repo
        .worktree_path()
        .parent()
        .expect("worktree should have parent")
        .join("outside-target.env");
    write_file(&repo.root_path().join(".env"), "TOKEN=1\n");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        "dangerously_allow_targets_outside_worktree = true\n",
    );

    treeboot()
        .args([
            OsStr::new("copy"),
            OsStr::new("--target"),
            outside.as_os_str(),
            OsStr::new(".env"),
        ])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("treeboot: copy .env ->"));

    assert_eq!(
        std::fs::read_to_string(&outside).expect("outside target should be copied"),
        "TOKEN=1\n"
    );
}

pub(crate) fn manual_config_strict_should_reject_sync_before_side_effects() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("source directory should be created");
    write_file(&repo.root_path().join("shared/config"), "value\n");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        "strict = true\n",
    );

    treeboot()
        .args(["sync", "shared"])
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("invalid sync file operation"))
        .stderr(predicate::str::contains("cannot be used with sync"));

    assert!(!repo.worktree_path().join("shared").exists());
}

pub(crate) fn manual_env_false_should_override_config_strict() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("source directory should be created");
    write_file(&repo.root_path().join("shared/config"), "value\n");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        "strict = true\n",
    );

    treeboot()
        .args(["sync", "shared"])
        .env("TREEBOOT_STRICT", "false")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::contains("invalid sync file operation").not());

    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join("shared/config"))
            .expect("synced file should be readable"),
        "value\n"
    );
}

pub(crate) fn manual_cli_strict_should_override_env_and_config_false() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("source directory should be created");
    write_file(&repo.root_path().join("shared/config"), "value\n");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        "strict = false\n",
    );

    treeboot()
        .args(["sync", "--strict", "shared"])
        .env("TREEBOOT_STRICT", "false")
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("invalid sync file operation"))
        .stderr(predicate::str::contains("cannot be used with sync"));

    assert!(!repo.worktree_path().join("shared").exists());
}

#[cfg(unix)]
pub(crate) fn manual_commands_should_ignore_executable_legacy_script() {
    let repo = git_worktree();
    let marker = repo.worktree_path().join("script.out");
    write_file(&repo.root_path().join(".env"), "TOKEN=1\n");
    write_executable_script(
        &repo.worktree_path().join(".treeboot.sh"),
        &format!("#!/bin/sh\nprintf 'ran\\n' > {}\n", marker.display()),
    );

    treeboot()
        .args(["copy", ".env"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("treeboot: run").not());

    assert!(!marker.exists());
    assert!(repo.worktree_path().join(".env").is_file());
}

pub(crate) fn copy_should_apply_include_patterns() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared/docs")).expect("docs should be created");
    std::fs::create_dir_all(repo.root_path().join("shared/src")).expect("src should be created");
    write_file(&repo.root_path().join("shared/docs/guide.md"), "guide\n");
    write_file(
        &repo.root_path().join("shared/src/main.rs"),
        "fn main() {}\n",
    );

    treeboot()
        .args(["copy", "shared", "--include", "docs/**"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("treeboot: copy shared -> shared"));

    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join("shared/docs/guide.md"))
            .expect("included file should be copied"),
        "guide\n"
    );
    assert!(
        !repo.worktree_path().join("shared/src").exists(),
        "non-included directory should not be created"
    );
}

pub(crate) fn copy_should_apply_brace_group_include() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared/src"))
        .expect("source directory should be created");
    write_file(&repo.root_path().join("shared/src/app.js"), "js\n");
    write_file(&repo.root_path().join("shared/src/app.ts"), "ts\n");
    write_file(&repo.root_path().join("shared/src/app.rs"), "rs\n");

    treeboot()
        .args(["copy", "shared", "--include", "*.{js,ts}"])
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    let target = repo.worktree_path().join("shared/src");
    assert!(target.join("app.js").is_file());
    assert!(target.join("app.ts").is_file());
    assert!(!target.join("app.rs").exists());
}

pub(crate) fn copy_include_should_trim_trailing_spaces_before_pruning() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared/x/a7"))
        .expect("source directory should be created");
    write_file(&repo.root_path().join("shared/x/a7/file"), "nested\n");
    write_file(&repo.root_path().join("shared/x/other"), "other\n");

    // Without its trailing space, `a7/` matches an `a7` directory at any depth.
    treeboot()
        .args(["copy", "shared", "--include", "a7/ "])
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join("shared/x/a7/file"))
            .expect("included directory contents should be copied"),
        "nested\n"
    );
    assert!(!repo.worktree_path().join("shared/x/other").exists());
}

pub(crate) fn copy_should_combine_repeated_include_flags_with_ignore() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared/docs")).expect("docs should be created");
    std::fs::create_dir_all(repo.root_path().join("shared/configs"))
        .expect("configs should be created");
    write_file(&repo.root_path().join("shared/docs/guide.md"), "guide\n");
    write_file(&repo.root_path().join("shared/docs/draft.log"), "draft\n");
    write_file(&repo.root_path().join("shared/configs/app.toml"), "[app]\n");

    treeboot()
        .args([
            "copy",
            "shared",
            "--include",
            "docs/**",
            "--include",
            "configs/**",
            "--ignore",
            "**/*.log",
        ])
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    assert!(repo.worktree_path().join("shared/docs/guide.md").exists());
    assert!(
        repo.worktree_path()
            .join("shared/configs/app.toml")
            .exists()
    );
    assert!(
        !repo.worktree_path().join("shared/docs/draft.log").exists(),
        "ignored file should not be copied despite matching include"
    );
}

pub(crate) fn include_should_never_filter_top_level_sources() {
    let repo = git_worktree();
    write_file(&repo.root_path().join(".env"), "TOKEN=1\n");
    write_file(&repo.root_path().join("README"), "readme\n");

    treeboot()
        .args(["copy", ".env", "README", "--include", "docs/**"])
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    assert!(repo.worktree_path().join(".env").exists());
    assert!(repo.worktree_path().join("README").exists());
}

pub(crate) fn sync_include_should_conflict_with_delete_flags() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared")).expect("source should be created");

    for delete_flag in ["--delete", "-D"] {
        treeboot()
            .args(["sync", "shared", "--include", "docs/**", delete_flag])
            .current_dir(repo.worktree_path())
            .assert()
            .code(2)
            .stderr(predicate::str::contains("--include"));
    }
}

pub(crate) fn sync_include_should_allow_no_delete() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared/docs"))
        .expect("source should be created");
    write_file(&repo.root_path().join("shared/docs/guide.md"), "guide\n");

    treeboot()
        .args(["sync", "shared", "--include", "docs/**", "--no-delete"])
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    assert!(repo.worktree_path().join("shared/docs/guide.md").exists());
}

pub(crate) fn copy_should_reject_inert_include_patterns() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared")).expect("source should be created");

    treeboot()
        .args(["copy", "shared", "--include", "!docs"])
        .current_dir(repo.worktree_path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("uses `!` negation"));

    treeboot()
        .args(["copy", "shared", "--include", "# docs"])
        .current_dir(repo.worktree_path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("is a gitignore comment"));
}

pub(crate) fn copy_should_accept_escaped_include_prefixes() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared")).expect("source should be created");
    write_file(&repo.root_path().join("shared/!literal"), "bang\n");
    write_file(&repo.root_path().join("shared/other"), "other\n");

    treeboot()
        .args(["copy", "shared", "--include", r"\!literal"])
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    assert!(repo.worktree_path().join("shared/!literal").exists());
    assert!(!repo.worktree_path().join("shared/other").exists());
}
