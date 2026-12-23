use predicates::prelude::*;
use tempfile::TempDir;

use crate::cases::support::{
    assert_diagnostic_names, assert_single_warning_line, assert_single_warning_string, assert_tree,
    canonical_path, display_path, git_repo, git_worktree, symlink_dir, symlink_file,
    toml_string_path, treeboot, write_file, write_tree,
};

#[cfg(target_os = "linux")]
use crate::cases::support::unreadable_file;
#[cfg(unix)]
use crate::cases::support::write_executable_script;

pub(crate) fn no_args_should_report_root_checkout_noop() {
    let repo = git_repo();

    treeboot()
        .current_dir(repo.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "treeboot: This is not a work tree",
        ));
}

pub(crate) fn run_should_report_root_checkout_noop_like_no_args() {
    let repo = git_repo();

    treeboot()
        .arg("run")
        .current_dir(repo.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "treeboot: This is not a work tree",
        ));
}

pub(crate) fn skip_commands_should_be_accepted_for_run() {
    let repo = git_repo();

    treeboot()
        .args(["run", "--skip-commands"])
        .current_dir(repo.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "treeboot: This is not a work tree",
        ));
}

pub(crate) fn strict_missing_config_should_exit_with_runtime_failure() {
    let repo = git_worktree();

    treeboot()
        .arg("-S")
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stdout(predicate::str::contains("treeboot: no config detected"))
        .stderr(predicate::str::contains("treeboot: no config detected"));
}

pub(crate) fn env_strict_missing_config_should_exit_with_runtime_failure() {
    let repo = git_worktree();

    treeboot()
        .env("TREEBOOT_STRICT", "yes")
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stdout(predicate::str::contains("treeboot: no config detected"))
        .stderr(predicate::str::contains("treeboot: no config detected"));
}

pub(crate) fn strict_root_checkout_should_exit_with_runtime_failure() {
    let repo = git_repo();

    treeboot()
        .arg("--strict")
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

pub(crate) fn env_strict_root_checkout_should_exit_with_runtime_failure() {
    let repo = git_repo();

    treeboot()
        .env("TREEBOOT_STRICT", "on")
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

pub(crate) fn root_checkout_should_skip_config_detection() {
    let repo = git_repo();
    let config = repo.path().join(".treeboot.toml");
    write_file(&config, "commands = [\"mise install\"]\n");

    treeboot()
        .current_dir(repo.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "treeboot: This is not a work tree",
        ))
        .stdout(predicate::str::contains("treeboot: config detected").not());
}

#[cfg(unix)]
pub(crate) fn root_checkout_should_ignore_legacy_scripts_and_skip_config() {
    let repo = git_repo();
    let script_output = repo.path().join("script.out");
    let command_output = repo.path().join("command.out");
    for relative in [".treeboot.sh", ".treebootrc", ".config/treeboot/init"] {
        let script = repo.path().join(relative);
        let parent = script.parent().expect("legacy script should have a parent");
        std::fs::create_dir_all(parent).expect("legacy script parent should be created");
        write_executable_script(
            &script,
            &format!(
                "#!/bin/sh\nprintf 'script\\n' > {}\n",
                script_output.display()
            ),
        );
    }
    write_file(
        &repo.path().join(".treeboot.toml"),
        &format!(
            "commands = [{{ run = \"printf 'command\\n' > {}\" }}]\n",
            toml_string_path(&command_output)
        ),
    );

    treeboot()
        .current_dir(repo.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "treeboot: This is not a work tree",
        ))
        .stdout(predicate::str::contains("treeboot: config detected").not())
        .stdout(predicate::str::contains(".treeboot.sh").not());

    assert!(!script_output.exists());
    assert!(!command_output.exists());
}

pub(crate) fn run_outside_git_worktree_should_exit_with_runtime_failure() {
    let dir = TempDir::new().expect("tempdir should be created");

    treeboot()
        .current_dir(dir.path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("not inside a Git worktree"));
}

#[cfg(unix)]
pub(crate) fn run_command_only_config_should_execute_from_worktree() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    let marker = repo.worktree_path().join("pwd.out");
    write_file(
        &config,
        &format!(
            r#"commands = [{{ program = "sh", args = ["-c", "pwd > {}"] }}]"#,
            toml_string_path(&marker),
        ),
    );

    treeboot()
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("treeboot: config detected"))
        .stdout(predicate::str::contains("treeboot: run sh -c"));

    let pwd = std::fs::read_to_string(marker).expect("pwd marker should be readable");
    let worktree = canonical_path(repo.worktree_path()).display().to_string();
    assert_eq!(pwd.trim(), worktree);
}

#[cfg(unix)]
pub(crate) fn run_should_reject_command_cwd_escaped_by_preceding_symlink() {
    let repo = git_worktree();
    let shared = repo.root_path().join("shared");
    let marker = shared.join("command-pwd");
    std::fs::create_dir_all(&shared).expect("shared directory should be created");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"
symlink = [{ source = "shared", target = "escape" }]
commands = [{ program = "sh", args = ["-c", "pwd > command-pwd"], cwd = "escape" }]
"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains(
            "command cwd resolves outside worktree",
        ));

    assert!(!marker.exists());
}

pub(crate) fn run_should_reject_command_cwd_symlink_retargeted_after_planning() {
    let repo = git_worktree();
    let safe = repo.worktree_path().join("safe");
    let escape = repo.worktree_path().join("escape");
    let shared = repo.root_path().join("shared");
    let marker = shared.join("command-marker");
    std::fs::create_dir_all(&safe).expect("safe directory should be created");
    std::fs::create_dir_all(&shared).expect("shared directory should be created");
    symlink_dir(&safe, &escape);
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"
symlink = [{ source = "shared", target = "escape" }]
commands = [{ run = "echo ran > command-marker", cwd = "escape" }]
"#,
    );

    treeboot()
        .args(["run", "--force"])
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains(
            "command cwd resolves outside worktree",
        ));

    assert!(!marker.exists());
}

pub(crate) fn run_should_apply_configured_file_ignore_patterns() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared/vendor/keep"))
        .expect("source directory should be created");
    write_file(&repo.root_path().join("shared/config"), "copy\n");
    write_file(&repo.root_path().join("shared/.DS_Store"), "keep\n");
    write_file(&repo.root_path().join("shared/vendor/drop"), "skip\n");
    write_file(
        &repo.root_path().join("shared/vendor/keep/config"),
        "keep\n",
    );
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"
default_ignore = [".DS_Store"]
copy = [{ source = "shared", ignore = ["!.DS_Store", "**/vendor/**", "!**/vendor/keep/**"] }]
"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("treeboot: copy shared -> shared"));

    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join("shared/config"))
            .expect("target should be readable"),
        "copy\n"
    );
    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join("shared/vendor/keep/config"))
            .expect("re-included target should be readable"),
        "keep\n"
    );
    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join("shared/.DS_Store"))
            .expect("default re-included target should be readable"),
        "keep\n"
    );
    assert!(!repo.worktree_path().join("shared/vendor/drop").exists());
}

pub(crate) fn run_invalid_config_should_exit_with_config_error() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(
        &config,
        "commands = [{ run = \"npm\", program = \"npm\" }]\n",
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stdout(predicate::str::contains("treeboot: config detected"))
        .stderr(predicate::str::contains("invalid config"))
        .stderr(predicate::str::contains("mutually exclusive"));
}

pub(crate) fn run_should_reject_invalid_default_ignore_before_commands() {
    let repo = git_worktree();
    let marker = repo.worktree_path().join("bootstrap-marker");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        "default_ignore = ['***/b']\ncommands = ['echo ran > bootstrap-marker']\n",
    );

    let assert = treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("***/b"));
    assert_diagnostic_names(
        &String::from_utf8_lossy(&assert.get_output().stderr),
        &[repo.root_path(), repo.worktree_path()],
        &["default_ignore"],
    );

    assert!(!marker.exists());
}

pub(crate) fn plan_should_reject_invalid_default_ignore() {
    let repo = git_worktree();
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        "default_ignore = ['{a,b']\n",
    );

    let assert = treeboot()
        .args(["plan", "--json"])
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::contains("{a,b"));
    assert_diagnostic_names(
        &String::from_utf8_lossy(&assert.get_output().stderr),
        &[repo.root_path(), repo.worktree_path()],
        &["default_ignore"],
    );
}

pub(crate) fn run_duplicate_file_targets_should_exit_with_config_error() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(
        &config,
        r#"
copy = [
  { source = "a", target = ".env" },
  { source = "b", target = "./.env" },
]
"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("invalid config"))
        .stderr(predicate::str::contains("duplicate configured target"));
}

pub(crate) fn run_overlapping_sync_delete_targets_should_fail_before_side_effects() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(&repo.root_path().join("child"), "copied\n");
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("sync source should be created");
    write_file(
        &config,
        r#"
copy = [
  { source = "child", target = "shared/child" },
]
sync = [
  { source = "shared", target = "shared", delete = true },
]
"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("invalid config"))
        .stderr(predicate::str::contains("overlapping configured targets"));

    assert!(!repo.worktree_path().join("shared").exists());
    assert!(!repo.worktree_path().join("shared/child").exists());
}

pub(crate) fn run_target_outside_worktree_should_exit_with_config_error() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(&config, r#"copy = [{ source = "a", target = "../.env" }]"#);

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("invalid config"))
        .stderr(predicate::str::contains("target resolves outside worktree"));
}

pub(crate) fn run_source_outside_root_should_exit_with_config_error() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(
        &config,
        r#"copy = [{ source = "../shared", target = "shared" }]"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("invalid config"))
        .stderr(predicate::str::contains("source resolves outside root"));
}

pub(crate) fn run_required_missing_source_should_exit_with_config_error() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(&config, r#"copy = [{ source = ".env", required = true }]"#);

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("invalid config"))
        .stderr(predicate::str::contains("required source does not exist"));
}

pub(crate) fn run_strict_sync_should_exit_with_config_error() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(&config, r#"sync = ["shared"]"#);

    treeboot()
        .args(["run", "--strict"])
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("invalid config"))
        .stderr(predicate::str::contains("cannot be used with sync"));
}

pub(crate) fn run_config_strict_sync_should_exit_with_config_error() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(
        &config,
        r#"
strict = true
sync = ["shared"]
"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("invalid config"))
        .stderr(predicate::str::contains("cannot be used with sync"));
}

pub(crate) fn run_env_false_should_override_config_strict() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("sync source should be created");
    write_file(
        &config,
        r#"
strict = true
sync = ["shared"]
"#,
    );

    treeboot()
        .arg("run")
        .env("TREEBOOT_STRICT", "off")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("treeboot: sync shared -> shared"))
        .stderr(predicate::str::contains("invalid config").not());

    assert!(repo.worktree_path().join("shared").is_dir());
}

pub(crate) fn run_cli_strict_should_override_env_false() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(
        &config,
        r#"
strict = false
sync = ["shared"]
"#,
    );

    treeboot()
        .args(["run", "--strict"])
        .env("TREEBOOT_STRICT", "false")
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("invalid config"))
        .stderr(predicate::str::contains("cannot be used with sync"));
}

pub(crate) fn run_config_dangerous_source_option_should_allow_outside_source() {
    let repo = git_worktree();
    let outside = tempfile::NamedTempFile::new().expect("outside source should be created");
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(
        &config,
        &format!(
            r#"
dangerously_allow_sources_outside_root = true
copy = [{{ source = "{}", target = "outside" }}]
"#,
            toml_string_path(outside.path())
        ),
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("treeboot: copy"))
        .stderr(predicate::str::contains("invalid config").not());

    let copied = std::fs::read_to_string(repo.worktree_path().join("outside"))
        .expect("outside source should be copied");
    let source = std::fs::read_to_string(outside.path()).expect("source should be readable");
    assert_eq!(copied, source);
}

pub(crate) fn run_env_dangerous_target_option_should_allow_outside_target() {
    let repo = git_worktree();
    let outside = TempDir::new().expect("outside target parent should be created");
    let source = repo.root_path().join("source");
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(&source, "value\n");
    write_file(
        &config,
        &format!(
            r#"
copy = [{{ source = "source", target = "{}" }}]
"#,
            toml_string_path(&outside.path().join("target"))
        ),
    );

    treeboot()
        .arg("run")
        .env("TREEBOOT_DANGEROUSLY_ALLOW_TARGETS_OUTSIDE_WORKTREE", "1")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("treeboot: copy"))
        .stderr(predicate::str::contains("invalid config").not());

    let copied = std::fs::read_to_string(outside.path().join("target"))
        .expect("outside target should be copied");
    assert_eq!(copied, "value\n");
}

pub(crate) fn run_should_accept_absolute_paths_inside_root_and_worktree() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    let source = repo.root_path().join("shared/.env");
    let target = repo.worktree_path().join("local/.env");
    let app = repo.worktree_path().join("app");
    std::fs::create_dir_all(source.parent().expect("source should have parent"))
        .expect("source parent should be created");
    std::fs::create_dir_all(&app).expect("app dir should be created");
    write_file(&source, "TOKEN=1\n");
    write_file(
        &config,
        &format!(
            r#"
copy = [{{ source = "{}", target = "{}" }}]
commands = [{{ program = "git", args = ["rev-parse", "--show-prefix"], cwd = "{}" }}]
"#,
            toml_string_path(&source),
            toml_string_path(&target),
            toml_string_path(&app),
        ),
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .stdout(predicate::str::contains("treeboot: copy"))
        .stdout(predicate::str::contains("app/"));

    let copied = std::fs::read_to_string(target).expect("absolute target should be copied");
    assert_eq!(copied, "TOKEN=1\n");
}

pub(crate) fn run_dangerous_source_option_should_allow_symlink_to_outside_source() {
    let repo = git_worktree();
    let outside = tempfile::NamedTempFile::new().expect("outside source should be created");
    let config = repo.worktree_path().join(".treeboot.toml");
    let target = repo.worktree_path().join("outside.link");
    write_file(outside.path(), "value\n");
    write_file(
        &config,
        &format!(
            r#"
dangerously_allow_sources_outside_root = true
symlink = [{{ source = "{}", target = "outside.link" }}]
"#,
            toml_string_path(outside.path())
        ),
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("treeboot: symlink"))
        .stderr(predicate::str::contains("invalid config").not());

    assert!(
        std::fs::symlink_metadata(&target)
            .expect("target metadata should be readable")
            .file_type()
            .is_symlink()
    );
    assert_eq!(canonical_path(&target), canonical_path(outside.path()));
}

pub(crate) fn run_dangerous_source_option_should_allow_existing_symlink_to_outside_source() {
    let repo = git_worktree();
    let outside = tempfile::NamedTempFile::new().expect("outside source should be created");
    let config = repo.worktree_path().join(".treeboot.toml");
    let target = repo.worktree_path().join("outside.link");
    write_file(outside.path(), "value\n");
    symlink_file(outside.path(), &target);
    write_file(
        &config,
        &format!(
            r#"
dangerously_allow_sources_outside_root = true
symlink = [{{ source = "{}", target = "outside.link" }}]
"#,
            toml_string_path(outside.path())
        ),
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "treeboot: skip symlink outside.link; target exists",
        ))
        .stderr(predicate::str::contains("invalid config").not());

    assert_eq!(canonical_path(&target), canonical_path(outside.path()));
}

pub(crate) fn run_dangerous_target_option_should_allow_symlink_outside_worktree() {
    let repo = git_worktree();
    let outside = TempDir::new().expect("outside target parent should be created");
    let source = repo.root_path().join("source");
    let target = outside.path().join("source.link");
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(&source, "value\n");
    write_file(
        &config,
        &format!(
            r#"
dangerously_allow_targets_outside_worktree = true
symlink = [{{ source = "source", target = "{}" }}]
"#,
            toml_string_path(&target)
        ),
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("treeboot: symlink source ->"))
        .stderr(predicate::str::contains("invalid config").not());

    assert!(
        std::fs::symlink_metadata(&target)
            .expect("target metadata should be readable")
            .file_type()
            .is_symlink()
    );
    assert_eq!(canonical_path(&target), canonical_path(&source));
}

pub(crate) fn run_dangerous_target_option_should_allow_existing_symlink_outside_worktree() {
    let repo = git_worktree();
    let outside = TempDir::new().expect("outside target parent should be created");
    let source = repo.root_path().join("source");
    let target = outside.path().join("source.link");
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(&source, "value\n");
    symlink_file(&source, &target);
    write_file(
        &config,
        &format!(
            r#"
dangerously_allow_targets_outside_worktree = true
symlink = [{{ source = "source", target = "{}" }}]
"#,
            toml_string_path(&target)
        ),
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("treeboot: skip symlink"))
        .stdout(predicate::str::contains("target exists"))
        .stderr(predicate::str::contains("invalid config").not());

    assert_eq!(canonical_path(&target), canonical_path(&source));
}

pub(crate) fn run_symlink_should_reject_target_parent_symlink_to_root_subdirectory() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    let source_dir = repo.root_path().join("config");
    std::fs::create_dir_all(&source_dir).expect("source dir should be created");
    write_file(&source_dir.join("master.key"), "secret\n");
    symlink_dir(&source_dir, repo.worktree_path().join("config"));
    write_file(&config, r#"symlink = ["config/master.key"]"#);

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("invalid config"))
        .stderr(predicate::str::contains(
            "target resolves outside worktree for symlink",
        ));
}

pub(crate) fn run_symlink_should_reject_target_parent_file_in_subdirectory() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    let source = repo.root_path().join("config/master.key");
    std::fs::create_dir_all(source.parent().unwrap()).expect("source dir should be created");
    write_file(&source, "secret\n");
    write_file(&repo.worktree_path().join("config"), "not a directory\n");
    write_file(&config, r#"symlink = ["config/master.key"]"#);

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("invalid config"))
        .stderr(predicate::str::contains("cannot create target for symlink"))
        .stderr(predicate::str::contains("target parent"))
        .stderr(predicate::str::contains("is not a directory"));
}

pub(crate) fn run_copy_should_reject_target_parent_symlink_to_root_subdirectory() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    let source_dir = repo.root_path().join("config");
    std::fs::create_dir_all(&source_dir).expect("source dir should be created");
    write_file(&source_dir.join("master.key"), "secret\n");
    symlink_dir(&source_dir, repo.worktree_path().join("config"));
    write_file(&config, r#"copy = ["config/master.key"]"#);

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("invalid config"))
        .stderr(predicate::str::contains(
            "target resolves outside worktree for copy",
        ));
}

pub(crate) fn run_copy_should_reject_target_parent_file_in_subdirectory() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    let source = repo.root_path().join("config/master.key");
    std::fs::create_dir_all(source.parent().unwrap()).expect("source dir should be created");
    write_file(&source, "secret\n");
    write_file(&repo.worktree_path().join("config"), "not a directory\n");
    write_file(&config, r#"copy = ["config/master.key"]"#);

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("invalid config"))
        .stderr(predicate::str::contains("cannot create target for copy"))
        .stderr(predicate::str::contains("target parent"))
        .stderr(predicate::str::contains("is not a directory"));
}

pub(crate) fn run_sync_should_reject_target_parent_symlink_to_root_subdirectory() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    let source = repo.root_path().join("templates/config");
    let linked = repo.root_path().join("config");
    std::fs::create_dir_all(&source).expect("source dir should be created");
    std::fs::create_dir_all(&linked).expect("linked dir should be created");
    write_file(&source.join("master.key"), "secret\n");
    symlink_dir(&linked, repo.worktree_path().join("config"));
    write_file(
        &config,
        r#"sync = [{ source = "templates/config", target = "config/app" }]"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("invalid config"))
        .stderr(predicate::str::contains(
            "target resolves outside worktree for sync",
        ));
}

pub(crate) fn run_sync_should_reject_target_parent_file_in_subdirectory() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    let source = repo.root_path().join("templates/config");
    std::fs::create_dir_all(&source).expect("source dir should be created");
    write_file(&source.join("master.key"), "secret\n");
    write_file(&repo.worktree_path().join("config"), "not a directory\n");
    write_file(
        &config,
        r#"sync = [{ source = "templates/config", target = "config/app" }]"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("invalid config"))
        .stderr(predicate::str::contains("cannot create target for sync"))
        .stderr(predicate::str::contains("target parent"))
        .stderr(predicate::str::contains("is not a directory"));
}

pub(crate) fn run_default_symlink_should_skip_existing_mismatched_subdirectory_symlink() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    let source = repo.root_path().join("config/master.key");
    let target = repo.worktree_path().join("config/master.key");
    std::fs::create_dir_all(source.parent().unwrap()).expect("source dir should be created");
    std::fs::create_dir_all(target.parent().unwrap()).expect("target dir should be created");
    write_file(&source, "new\n");
    write_file(&repo.worktree_path().join("config/old.key"), "old\n");
    symlink_file("old.key", &target);
    write_file(&config, r#"symlink = ["config/master.key"]"#);

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "treeboot: skip symlink config/master.key; target exists",
        ));

    assert_eq!(
        std::fs::read_link(&target).expect("target symlink should be readable"),
        std::path::PathBuf::from("old.key")
    );
}

pub(crate) fn run_strict_existing_subdirectory_symlink_should_fail_before_mutation() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    let source = repo.root_path().join("config/master.key");
    let target = repo.worktree_path().join("config/master.key");
    std::fs::create_dir_all(source.parent().unwrap()).expect("source dir should be created");
    std::fs::create_dir_all(target.parent().unwrap()).expect("target dir should be created");
    write_file(&source, "new\n");
    write_file(&repo.worktree_path().join("config/old.key"), "old\n");
    symlink_file("old.key", &target);
    write_file(&config, r#"symlink = ["config/master.key"]"#);

    treeboot()
        .args(["run", "--strict"])
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("target exists"));

    assert_eq!(
        std::fs::read_link(&target).expect("target symlink should be readable"),
        std::path::PathBuf::from("old.key")
    );
}

pub(crate) fn run_force_should_replace_existing_subdirectory_symlink() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    let source = repo.root_path().join("config/master.key");
    let target = repo.worktree_path().join("config/master.key");
    std::fs::create_dir_all(source.parent().unwrap()).expect("source dir should be created");
    std::fs::create_dir_all(target.parent().unwrap()).expect("target dir should be created");
    write_file(&source, "new\n");
    write_file(&repo.worktree_path().join("config/old.key"), "old\n");
    symlink_file("old.key", &target);
    write_file(&config, r#"symlink = ["config/master.key"]"#);

    treeboot()
        .args(["run", "--force"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "treeboot: symlink config/master.key -> config/master.key",
        ));

    assert_eq!(canonical_path(&target), canonical_path(&source));
}

pub(crate) fn run_default_symlink_should_skip_broken_existing_subdirectory_symlink() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    let source = repo.root_path().join("config/master.key");
    let target = repo.worktree_path().join("config/master.key");
    std::fs::create_dir_all(source.parent().unwrap()).expect("source dir should be created");
    std::fs::create_dir_all(target.parent().unwrap()).expect("target dir should be created");
    write_file(&source, "new\n");
    symlink_file("missing.key", &target);
    write_file(&config, r#"symlink = ["config/master.key"]"#);

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "treeboot: skip symlink config/master.key; target exists",
        ));

    assert_eq!(
        std::fs::read_link(&target).expect("target symlink should be readable"),
        std::path::PathBuf::from("missing.key")
    );
}

pub(crate) fn run_dry_run_symlink_should_handle_existing_and_missing_subdirectory_targets() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    let existing_source = repo.root_path().join("config/master.key");
    let missing_target_source = repo.root_path().join("config/other.key");
    let existing_target = repo.worktree_path().join("config/master.key");
    let missing_target = repo.worktree_path().join("config/other.key");
    std::fs::create_dir_all(existing_source.parent().unwrap())
        .expect("source dir should be created");
    std::fs::create_dir_all(existing_target.parent().unwrap())
        .expect("target dir should be created");
    write_file(&existing_source, "secret\n");
    write_file(&missing_target_source, "other\n");
    symlink_file(&existing_source, &existing_target);
    write_file(
        &config,
        r#"symlink = ["config/master.key", "config/other.key"]"#,
    );

    treeboot()
        .args(["run", "--dry-run"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "treeboot: would skip symlink config/master.key; target exists",
        ))
        .stdout(predicate::str::contains(
            "treeboot: would symlink config/other.key -> config/other.key",
        ));

    assert_eq!(
        canonical_path(&existing_target),
        canonical_path(&existing_source)
    );
    assert!(std::fs::symlink_metadata(missing_target).is_err());
}

pub(crate) fn run_dangerous_source_option_should_skip_optional_missing_outside_symlink_source() {
    let repo = git_worktree();
    let outside = TempDir::new().expect("outside source parent should be created");
    let missing = outside.path().join("missing.key");
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(
        &config,
        &format!(
            r#"
dangerously_allow_sources_outside_root = true
symlink = [{{ source = "{}", target = "outside.link" }}]
"#,
            toml_string_path(&missing)
        ),
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "treeboot: skip symlink outside.link; missing source",
        ));

    assert!(std::fs::symlink_metadata(repo.worktree_path().join("outside.link")).is_err());
}

pub(crate) fn run_dangerous_source_option_should_reject_required_missing_outside_symlink_source() {
    let repo = git_worktree();
    let outside = TempDir::new().expect("outside source parent should be created");
    let missing = outside.path().join("missing.key");
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(
        &config,
        &format!(
            r#"
dangerously_allow_sources_outside_root = true
symlink = [{{ source = "{}", target = "outside.link", required = true }}]
"#,
            toml_string_path(&missing)
        ),
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("required source does not exist"));

    assert!(std::fs::symlink_metadata(repo.worktree_path().join("outside.link")).is_err());
}

pub(crate) fn run_dangerous_target_option_should_create_nested_parent_dirs_outside_worktree() {
    let repo = git_worktree();
    let outside = TempDir::new().expect("outside target parent should be created");
    let source = repo.root_path().join("source");
    let target = outside.path().join("nested/links/source.link");
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(&source, "value\n");
    write_file(
        &config,
        &format!(
            r#"
dangerously_allow_targets_outside_worktree = true
symlink = [{{ source = "source", target = "{}" }}]
"#,
            toml_string_path(&target)
        ),
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("treeboot: symlink source ->"));

    assert_eq!(canonical_path(&target), canonical_path(&source));
}

pub(crate) fn run_dangerous_target_option_should_reject_existing_directory_target_outside_worktree()
{
    let repo = git_worktree();
    let outside = TempDir::new().expect("outside target parent should be created");
    let source = repo.root_path().join("source");
    let target = outside.path().join("source.link");
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(&source, "value\n");
    std::fs::create_dir_all(&target).expect("outside target dir should be created");
    write_file(
        &config,
        &format!(
            r#"
dangerously_allow_targets_outside_worktree = true
symlink = [{{ source = "source", target = "{}" }}]
"#,
            toml_string_path(&target)
        ),
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("target is a directory"));

    assert!(target.is_dir());
}

pub(crate) fn run_invalid_boolean_env_should_fail_before_config_discovery() {
    let repo = git_worktree();

    treeboot()
        .env("TREEBOOT_STRICT", "sometimes")
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains(
            "invalid boolean environment value for TREEBOOT_STRICT",
        ));
}

pub(crate) fn run_command_cwd_outside_worktree_should_exit_with_config_error() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(
        &config,
        r#"commands = [{ run = "pwd", cwd = "../outside" }]"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("invalid config"))
        .stderr(predicate::str::contains(
            "command cwd resolves outside worktree",
        ));
}

pub(crate) fn run_command_env_owned_override_should_exit_with_config_error() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(
        &config,
        r#"commands = [{ run = "pwd", env = { TREEBOOT_ROOT_PATH = "/tmp" } }]"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("invalid config"))
        .stderr(predicate::str::contains(
            "overrides treeboot-owned variable",
        ));
}

pub(crate) fn run_worktree_identity_overrides_should_fail_before_file_effects() {
    for variable in ["TREEBOOT_WORKTREE_ID", "TREEBOOT_WORKTREE_SLUG"] {
        let repo = git_worktree();
        let config = repo.worktree_path().join(".treeboot.toml");
        write_file(&repo.root_path().join(".env"), "TOKEN=1\n");
        write_file(
            &config,
            &format!(
                r#"
copy = [".env"]
commands = [{{ run = "pwd", env = {{ {variable} = "override" }} }}]
"#,
            ),
        );

        treeboot()
            .arg("run")
            .current_dir(repo.worktree_path())
            .assert()
            .code(1)
            .stderr(predicate::str::contains(variable))
            .stderr(predicate::str::contains(
                "overrides treeboot-owned variable",
            ));

        assert!(!repo.worktree_path().join(".env").exists());
    }
}

pub(crate) fn run_should_reject_source_symlink_to_file_with_trailing_separator() {
    let repo = git_worktree();
    let source = repo.root_path().join("shared");
    write_tree(&source, &[("file", "new\n")]);
    symlink_file(
        format!("file{}", std::path::MAIN_SEPARATOR),
        source.join("broken"),
    );
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        "copy = [\"shared/file\", \"shared/broken\"]\ncommands = [\"mkdir ran\"]\n",
    );

    for command in [&["check"][..], &["plan"], &["run", "--force"]] {
        treeboot()
            .args(command)
            .current_dir(repo.worktree_path())
            .assert()
            .code(1)
            .stderr(predicate::str::contains("broken"));

        assert!(!repo.worktree_path().join("shared").exists());
        assert!(!repo.worktree_path().join("ran").exists());
    }
}

/// `alias/..` is `other` on Unix, and the root on Windows.
pub(crate) fn run_should_use_the_source_that_check_validates() {
    let repo = git_worktree();
    let outside = tempfile::NamedTempFile::new().expect("outside file should be created");
    write_tree(
        repo.root_path(),
        &[
            ("other/sub/", ""),
            ("other/data", "followed\n"),
            ("other/tree/file", "followed\n"),
            ("data", "textual\n"),
            ("tree/file", "textual\n"),
        ],
    );
    symlink_dir(display_path("other/sub"), repo.root_path().join("alias"));
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"
copy = [
  { source = "alias/../data", target = "copied/file" },
  { source = "alias/../tree", target = "copied/tree" },
]
sync = [
  { source = "alias/../data", target = "synced/file" },
  { source = "alias/../tree", target = "synced/tree" },
]
"#,
    );
    let (used, unused, content) = if cfg!(windows) {
        ("tree", "other/tree", "textual\n")
    } else {
        ("other/tree", "tree", "followed\n")
    };

    // An unsafe symlink shows which directory is validated.
    let unsafe_link = |directory| repo.root_path().join(directory).join("unsafe");
    symlink_file(outside.path(), unsafe_link(used));
    for command in ["check", "plan", "run"] {
        treeboot()
            .arg(command)
            .current_dir(repo.worktree_path())
            .assert()
            .code(1)
            .stderr(predicate::str::contains("unsafe"));
        assert!(!repo.worktree_path().join("copied").exists());
    }
    std::fs::remove_file(unsafe_link(used)).expect("link should be removed");
    symlink_file(outside.path(), unsafe_link(unused));
    for command in ["check", "plan", "run"] {
        treeboot()
            .arg(command)
            .current_dir(repo.worktree_path())
            .assert()
            .success();
    }

    for target in ["copied", "synced"] {
        assert_tree(
            &repo.worktree_path().join(target),
            &[("file", content), ("tree/", ""), ("tree/file", content)],
        );
    }
}

/// Nothing exists at `missing`, but the rest of the path leads out of the root.
/// An empty source directory makes `sync` delete everything in the target.
pub(crate) fn sources_after_a_missing_component_should_stay_inside_root() {
    let repo = git_worktree();
    let outside = tempfile::TempDir::new().expect("outside directory should be created");
    std::fs::create_dir(outside.path().join("empty")).expect("source should be created");
    symlink_dir(outside.path(), repo.root_path().join("alias"));
    write_file(&repo.root_path().join("first"), "first\n");
    let kept = repo.worktree_path().join("out/kept");
    write_tree(repo.worktree_path(), &[("out/kept", "kept\n")]);
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"
copy = ["first"]
sync = [{ source = "missing/../alias/empty", target = "out", delete = true }]
"#,
    );

    for arguments in [
        &["check"][..],
        &["plan"],
        &["run"],
        &[
            "sync",
            "missing/../alias/empty",
            "--target",
            "out",
            "--delete",
        ],
    ] {
        treeboot()
            .args(arguments)
            .current_dir(repo.worktree_path())
            .assert()
            .code(1)
            .stderr(predicate::str::contains("source resolves outside root"));
        assert!(kept.exists());
        assert!(!repo.worktree_path().join("first").exists());
    }
}

pub(crate) fn run_should_copy_allowed_source_through_symlink_out_of_root() {
    let repo = git_worktree();
    let outside = tempfile::TempDir::new().expect("outside directory should be created");
    write_tree(
        outside.path(),
        &[("file", "file\n"), ("tree/file", "tree\n")],
    );
    symlink_dir(outside.path(), repo.root_path().join("alias"));
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"
dangerously_allow_sources_outside_root = true
copy = [
  { source = "alias/file", target = "out/file" },
  { source = "alias/tree", target = "out/tree" },
]
"#,
    );

    for command in ["check", "plan", "run"] {
        treeboot()
            .arg(command)
            .current_dir(repo.worktree_path())
            .assert()
            .success();
    }

    assert_tree(
        &repo.worktree_path().join("out"),
        &[("file", "file\n"), ("tree/", ""), ("tree/file", "tree\n")],
    );
}

/// Allowing outside sources does not make a symlink out of the root safe.
pub(crate) fn check_and_run_should_reject_source_symlink_out_of_root() {
    let repo = git_worktree();
    let outside = tempfile::NamedTempFile::new().expect("outside file should be created");
    symlink_file(outside.path(), repo.root_path().join("outside"));

    for operation in ["copy", "sync"] {
        write_file(
            &repo.worktree_path().join(".treeboot.toml"),
            &format!("dangerously_allow_sources_outside_root = true\n{operation} = [\"outside\"]"),
        );
        for command in ["check", "plan", "run"] {
            treeboot()
                .arg(command)
                .current_dir(repo.worktree_path())
                .assert()
                .code(1)
                .stderr(predicate::str::contains("outside"));
            assert!(!repo.worktree_path().join("outside").exists());
        }
    }
}

pub(crate) fn run_unsafe_source_symlink_should_exit_with_config_error() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    let source_dir = repo.root_path().join("shared");
    let outside = tempfile::NamedTempFile::new().expect("outside file should be created");
    std::fs::create_dir_all(&source_dir).expect("source dir should be created");
    symlink_file(outside.path(), source_dir.join("outside"));
    write_file(
        &config,
        r#"copy = [{ source = "shared", target = "shared" }]"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("invalid config"))
        .stderr(predicate::str::contains("unsafe symlink"));
}

pub(crate) fn run_file_only_config_should_copy_file() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(&repo.root_path().join(".env"), "TOKEN=1\n");
    write_file(&config, r#"copy = [".env"]"#);

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("treeboot: copy .env -> .env"));

    let copied = std::fs::read_to_string(repo.worktree_path().join(".env"))
        .expect("copied file should be readable");
    assert_eq!(copied, "TOKEN=1\n");
}

pub(crate) fn run_optional_missing_source_should_report_skip() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(&config, r#"copy = [".env.local"]"#);

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "treeboot: skip copy .env.local; missing source",
        ));

    assert!(!repo.worktree_path().join(".env.local").exists());
}

#[cfg(unix)]
pub(crate) fn run_config_with_commands_should_apply_files_before_commands() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    let marker = repo.worktree_path().join("command.out");
    write_file(&repo.root_path().join(".env"), "TOKEN=1\n");
    write_file(
        &config,
        &format!(
            "copy = [\".env\"]\ncommands = [{{ program = \"sh\", args = [\"-c\", \"cat .env > {}\"] }}]\n",
            toml_string_path(&marker),
        ),
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("treeboot: copy .env -> .env"))
        .stdout(predicate::str::contains("treeboot: run sh -c"));

    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join(".env"))
            .expect("copied file should be readable"),
        "TOKEN=1\n"
    );
    assert_eq!(
        std::fs::read_to_string(marker).expect("command marker should be readable"),
        "TOKEN=1\n"
    );
}

#[cfg(unix)]
pub(crate) fn run_file_failure_should_prevent_command_execution() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    let marker = repo.worktree_path().join("command.out");
    write_file(&repo.root_path().join(".env"), "TOKEN=1\n");
    std::fs::create_dir_all(repo.worktree_path().join("target"))
        .expect("target dir should be created");
    write_file(
        &config,
        &format!(
            "copy = [{{ source = \".env\", target = \"target\" }}]\ncommands = [{{ program = \"sh\", args = [\"-c\", \"touch {}\"] }}]\n",
            toml_string_path(&marker),
        ),
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("file operation cannot use"));

    assert!(!marker.exists());
}

pub(crate) fn run_sync_config_should_copy_then_sync() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("sync source should be created");
    write_file(&repo.root_path().join(".env"), "TOKEN=1\n");
    write_file(&repo.root_path().join("shared/config"), "value\n");
    write_file(&config, "copy = [\".env\"]\nsync = [\"shared\"]\n");

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("treeboot: copy .env -> .env"))
        .stdout(predicate::str::contains(
            "treeboot: sync shared -> shared (2 changed)",
        ));

    let copied = std::fs::read_to_string(repo.worktree_path().join(".env"))
        .expect("copied file should be readable");
    let synced = std::fs::read_to_string(repo.worktree_path().join("shared/config"))
        .expect("synced file should be readable");
    assert_eq!(copied, "TOKEN=1\n");
    assert_eq!(synced, "value\n");
}

pub(crate) fn run_verbose_sync_should_report_concrete_file_actions() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("sync source should be created");
    write_file(&repo.root_path().join("shared/config"), "value\n");
    write_file(&config, "sync = [\"shared\"]\n");

    treeboot()
        .args(["run", "--verbose"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains(format!(
            "treeboot: sync {} -> {}",
            display_path("shared/config"),
            display_path("shared/config")
        )));
}

pub(crate) fn run_sync_delete_should_remove_target_only_file() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("sync source should be created");
    std::fs::create_dir_all(repo.worktree_path().join("shared"))
        .expect("sync target should be created");
    write_file(&repo.root_path().join("shared/config"), "value\n");
    write_file(&repo.worktree_path().join("shared/old"), "remove\n");
    write_file(
        &config,
        r#"sync = [{ source = "shared", target = "shared", delete = true }]"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "treeboot: sync shared -> shared (1 changed, 1 deleted)",
        ));

    assert!(!repo.worktree_path().join("shared/old").exists());
}

pub(crate) fn run_sync_delete_should_preserve_default_ignored_target_only_file() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("sync source should be created");
    std::fs::create_dir_all(repo.worktree_path().join("shared"))
        .expect("sync target should be created");
    write_file(&repo.root_path().join("shared/config"), "value\n");
    write_file(&repo.worktree_path().join("shared/old"), "remove\n");
    write_file(&repo.worktree_path().join("shared/.DS_Store"), "keep\n");
    write_file(
        &config,
        r#"
default_ignore = [".DS_Store"]
sync = [{ source = "shared", target = "shared", delete = true }]
"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    assert!(!repo.worktree_path().join("shared/old").exists());
    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join("shared/.DS_Store"))
            .expect("default-ignored target-only file should be readable"),
        "keep\n"
    );
}

pub(crate) fn run_should_reinclude_only_negated_path_below_default_ignored_directory() {
    let repo = git_worktree();
    write_tree(
        &repo.root_path().join("shared"),
        &[
            ("vendor/drop", "root\n"),
            ("vendor/keep", "root\n"),
            ("vendor/nested/drop", "root\n"),
        ],
    );
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"
default_ignore = ["vendor"]
copy = [{ source = "shared", target = "copied", ignore = ["!vendor/keep"] }]
sync = [{ source = "shared", target = "synced", ignore = ["!vendor/keep"] }]
"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    for target in ["copied", "synced"] {
        assert_tree(
            &repo.worktree_path().join(target),
            &[("vendor/", ""), ("vendor/keep", "root\n")],
        );
    }
}

pub(crate) fn run_sync_delete_should_delete_only_negated_path_below_default_ignored_directory() {
    let repo = git_worktree();
    write_tree(&repo.root_path().join("shared"), &[("config", "root\n")]);
    write_tree(
        &repo.worktree_path().join("shared"),
        &[
            ("vendor/keep", "remove\n"),
            ("vendor/mine", "local\n"),
            ("vendor/nested/mine", "local\n"),
        ],
    );
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"
default_ignore = ["vendor"]
sync = [{ source = "shared", delete = true, ignore = ["!vendor/keep"] }]
"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    assert_tree(
        &repo.worktree_path().join("shared"),
        &[
            ("config", "root\n"),
            ("vendor/", ""),
            ("vendor/mine", "local\n"),
            ("vendor/nested/", ""),
            ("vendor/nested/mine", "local\n"),
        ],
    );
}

pub(crate) fn run_include_should_not_select_ignored_directory_contents_with_unrelated_negation() {
    let repo = git_worktree();
    write_tree(
        &repo.root_path().join("shared"),
        &[
            ("app/config.toml", "root\n"),
            ("package/vendor/config.toml", "root\n"),
            ("vendor/config.toml", "root\n"),
        ],
    );
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"
[[file]]
operation = "copy"
source = "shared"
target = "copied"
include = ["**/*.toml"]
ignore = ["vendor", "!keep"]

[[file]]
operation = "sync"
source = "shared"
target = "synced"
include = ["**/*.toml"]
ignore = ["vendor", "!keep"]
"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    for target in ["copied", "synced"] {
        assert_tree(
            &repo.worktree_path().join(target),
            &[("app/", ""), ("app/config.toml", "root\n")],
        );
    }
}

pub(crate) fn run_include_should_select_only_included_paths_below_ignored_directory() {
    let repo = git_worktree();
    write_tree(
        &repo.root_path().join("shared"),
        &[
            ("vendor/drop.toml", "root\n"),
            ("vendor/keep/config.toml", "root\n"),
            ("vendor/keep/notes.txt", "root\n"),
        ],
    );
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"
default_ignore = ["vendor"]
copy = [{ source = "shared", target = "copied", include = ["**/*.toml"], ignore = ["!vendor/keep"] }]
sync = [{ source = "shared", target = "synced", include = ["**/*.toml"], ignore = ["!vendor/keep"] }]
"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    for target in ["copied", "synced"] {
        assert_tree(
            &repo.worktree_path().join(target),
            &[
                ("vendor/", ""),
                ("vendor/keep/", ""),
                ("vendor/keep/config.toml", "root\n"),
            ],
        );
    }
}

pub(crate) fn run_sync_delete_should_reject_unsupported_bracket_patterns_before_side_effects() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("sync source should be created");
    std::fs::create_dir_all(repo.worktree_path().join("shared"))
        .expect("sync target should be created");
    write_file(&repo.root_path().join(".env"), "TOKEN=1\n");
    write_file(&repo.root_path().join("shared/config"), "value\n");
    write_file(&repo.worktree_path().join("shared/old"), "keep\n");
    // Git reads `[[:digit:]-a]` as a digit, `-`, or `a`, so it protects this file.
    write_file(&repo.worktree_path().join("shared/file-.txt"), "keep\n");

    for pattern in [
        "[[:bogus:]]",
        "/file[[:digit:]-a].txt",
        "/file[a-c-e].txt",
        r"/file[\-].txt",
    ] {
        write_file(
            &config,
            &format!(
                "copy = [\".env\"]\n\
                 sync = [{{ source = \"shared\", target = \"shared\", delete = true, \
                 ignore = ['{pattern}'] }}]\n"
            ),
        );

        treeboot()
            .arg("run")
            .current_dir(repo.worktree_path())
            .assert()
            .code(1)
            .stderr(predicate::str::contains(pattern));

        assert!(!repo.worktree_path().join(".env").exists());
        let mut target_entries = std::fs::read_dir(repo.worktree_path().join("shared"))
            .expect("sync target should be readable")
            .map(|entry| entry.expect("target entry should be readable").file_name())
            .collect::<Vec<_>>();
        target_entries.sort();
        assert_eq!(target_entries, ["file-.txt", "old"], "`{pattern}`");
        for name in ["file-.txt", "old"] {
            assert_eq!(
                std::fs::read_to_string(repo.worktree_path().join("shared").join(name))
                    .expect("target-only file should remain readable"),
                "keep\n"
            );
        }
    }
}

pub(crate) fn run_sync_delete_should_reject_unsupported_slash_and_brace_patterns_before_side_effects()
 {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("sync source should be created");
    std::fs::create_dir_all(repo.worktree_path().join("shared/keep"))
        .expect("target-only directory should be created");
    write_file(&repo.root_path().join(".env"), "TOKEN=1\n");
    write_file(&repo.root_path().join("shared/config"), "value\n");
    write_file(&repo.worktree_path().join("shared/keep/file"), "keep\n");

    // Git matches nothing with these entries, so none may protect `keep/`.
    // The error must name each entry, except `\/` and `/`, which other
    // output may contain.
    for pattern in [r"keep\/", r"\/", r"**\/", "/", "**//", "{keep}", "{keep,}"] {
        write_file(
            &config,
            &format!(
                "copy = [\".env\"]\n\
                 sync = [{{ source = \"shared\", target = \"shared\", delete = true, \
                 ignore = ['{pattern}'] }}]\n"
            ),
        );

        let assert = treeboot()
            .arg("run")
            .current_dir(repo.worktree_path())
            .assert()
            .code(1);
        if !matches!(pattern, r"\/" | "/") {
            assert.stderr(predicate::str::contains(pattern));
        }

        assert!(!repo.worktree_path().join(".env").exists(), "`{pattern}`");
        assert!(
            !repo.worktree_path().join("shared/config").exists(),
            "`{pattern}`"
        );
        assert_eq!(
            std::fs::read_to_string(repo.worktree_path().join("shared/keep/file"))
                .expect("target-only file should remain readable"),
            "keep\n",
            "`{pattern}`"
        );
    }
}

pub(crate) fn run_copy_should_apply_brace_group_ignore() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared/nested"))
        .expect("source directory should be created");
    for name in ["app.log", "nested/app.tmp", "app.txt", "{x,y}", "x"] {
        write_file(&repo.root_path().join("shared").join(name), "data\n");
    }
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"copy = [{ source = "shared", ignore = ["*.{log,tmp}", '\{x,y\}'] }]"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    let target = repo.worktree_path().join("shared");
    assert!(!target.join("app.log").exists());
    assert!(!target.join("nested/app.tmp").exists());
    assert!(!target.join("{x,y}").exists());
    assert!(target.join("app.txt").is_file());
    assert!(target.join("x").is_file());
}

pub(crate) fn run_copy_should_read_brace_alternative_prefixes_literally() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("source directory should be created");
    for name in ["!a", "#b", "a", "b"] {
        write_file(&repo.root_path().join("shared").join(name), "data\n");
    }
    // A leading `!` or `#` that an alternative supplies is literal text.
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"copy = [{ source = "shared", ignore = ["{!a,#b}"] }]"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    let target = repo.worktree_path().join("shared");
    assert!(!target.join("!a").exists());
    assert!(!target.join("#b").exists());
    assert!(target.join("a").is_file());
    assert!(target.join("b").is_file());
}

#[cfg(unix)]
pub(crate) fn run_copy_should_keep_brace_alternative_trailing_spaces() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("source directory should be created");
    for name in ["a", "b ", "b"] {
        write_file(&repo.root_path().join("shared").join(name), "data\n");
    }
    // A trailing space that an alternative supplies stays part of the pattern.
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"copy = [{ source = "shared", ignore = ["{a,b }"] }]"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    let target = repo.worktree_path().join("shared");
    assert!(!target.join("a").exists());
    assert!(!target.join("b ").exists());
    assert!(target.join("b").is_file());
}

pub(crate) fn run_copy_should_anchor_patterns_with_bracket_or_escaped_slashes() {
    let repo = git_worktree();
    for name in ["ab", "deep/ab", "x/a", "deep/x/a"] {
        let path = repo.root_path().join("shared").join(name);
        std::fs::create_dir_all(path.parent().expect("source file should have a parent"))
            .expect("source directory should be created");
        write_file(&path, "data\n");
    }
    // A `/` inside a bracket expression, or escaped as `\/`, anchors the
    // pattern to the operation source although it is not a plain separator.
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"copy = [{ source = "shared", ignore = ["[a/]b", 'x\/a'] }]"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    let target = repo.worktree_path().join("shared");
    assert!(!target.join("ab").exists());
    assert!(!target.join("x/a").exists());
    assert!(target.join("deep/ab").is_file());
    assert!(target.join("deep/x/a").is_file());
}

pub(crate) fn run_copy_include_should_not_prune_bracket_slash_directories() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared/a/mid/deep"))
        .expect("source directory should be created");
    write_file(&repo.root_path().join("shared/a/mid/deep/file"), "deep\n");
    write_file(&repo.root_path().join("shared/a/other"), "other\n");
    // A bracket expression never matches `/`, so `[a/]` matches the `a`
    // directory and its `/` does not start a new path segment.
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"copy = [{ source = "shared", include = ["/[a/]/mid/deep/file"] }]"#,
    );

    treeboot()
        .arg("check")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("warning").not());

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join("shared/a/mid/deep/file"))
            .expect("included file should be copied"),
        "deep\n"
    );
    assert!(!repo.worktree_path().join("shared/a/other").exists());
}

pub(crate) fn run_copy_should_skip_paths_matching_posix_class_ignore() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("source directory should be created");
    write_file(&repo.root_path().join("shared/item7.txt"), "digit\n");
    write_file(&repo.root_path().join("shared/itemx.txt"), "letter\n");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"copy = [{ source = "shared", ignore = ["item[[:digit:]].txt"] }]"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    assert!(!repo.worktree_path().join("shared/item7.txt").exists());
    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join("shared/itemx.txt"))
            .expect("non-matching target should be readable"),
        "letter\n"
    );
}

pub(crate) fn run_copy_bracket_ignore_should_not_match_path_separator() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared/a"))
        .expect("source directory should be created");
    write_file(&repo.root_path().join("shared/abc"), "ignored\n");
    write_file(&repo.root_path().join("shared/a/c"), "nested\n");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"copy = [{ source = "shared", ignore = ["/a[!x]c"] }]"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    assert!(!repo.worktree_path().join("shared/abc").exists());
    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join("shared/a/c"))
            .expect("nested target should be readable"),
        "nested\n"
    );
}

pub(crate) fn run_sync_delete_bracket_ignore_should_not_protect_path_separator() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("sync source should be created");
    std::fs::create_dir_all(repo.worktree_path().join("shared/a"))
        .expect("sync target should be created");
    write_file(&repo.root_path().join("shared/config"), "value\n");
    write_file(&repo.worktree_path().join("shared/abc"), "keep\n");
    write_file(&repo.worktree_path().join("shared/a/c"), "remove\n");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"sync = [{ source = "shared", target = "shared", delete = true, ignore = ["/a[!x]c"] }]"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join("shared/abc"))
            .expect("ignored target-only file should be readable"),
        "keep\n"
    );
    assert!(!repo.worktree_path().join("shared/a/c").exists());
    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join("shared/config"))
            .expect("synced target should be readable"),
        "value\n"
    );
}

pub(crate) fn run_sync_delete_trailing_tab_ignore_should_not_protect_untabbed_name() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("sync source should be created");
    std::fs::create_dir_all(repo.worktree_path().join("shared"))
        .expect("sync target should be created");
    write_file(&repo.root_path().join("shared/config"), "value\n");
    write_file(&repo.worktree_path().join("shared/guard"), "remove\n");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"sync = [{ source = "shared", target = "shared", delete = true, ignore = ["guard\t"] }]"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    assert!(!repo.worktree_path().join("shared/guard").exists());
    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join("shared/config"))
            .expect("synced target should be readable"),
        "value\n"
    );
}

pub(crate) fn run_sync_delete_trailing_space_ignore_should_protect_trimmed_name() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("sync source should be created");
    std::fs::create_dir_all(repo.worktree_path().join("shared"))
        .expect("sync target should be created");
    write_file(&repo.root_path().join("shared/config"), "value\n");
    write_file(&repo.worktree_path().join("shared/guard"), "keep\n");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"sync = [{ source = "shared", target = "shared", delete = true, ignore = ["guard "] }]"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join("shared/guard"))
            .expect("ignored target-only file should be readable"),
        "keep\n"
    );
    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join("shared/config"))
            .expect("synced target should be readable"),
        "value\n"
    );
}

pub(crate) fn run_copy_bare_negation_ignore_should_not_reinclude_paths() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("source directory should be created");
    write_file(&repo.root_path().join("shared/app.log"), "log\n");
    write_file(&repo.root_path().join("shared/config"), "value\n");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"copy = [{ source = "shared", ignore = ["*.log", "!"] }]"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    assert!(!repo.worktree_path().join("shared/app.log").exists());
    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join("shared/config"))
            .expect("copied target should be readable"),
        "value\n"
    );
}

pub(crate) fn run_copy_question_mark_ignore_should_match_one_utf8_byte() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("source directory should be created");
    // `\u{df}` is `ß`, two UTF-8 bytes with no canonical decomposition, so
    // filesystems that normalize names to NFD still store the same bytes.
    write_file(&repo.root_path().join("shared/d\u{df}"), "two marks\n");
    write_file(&repo.root_path().join("shared/b\u{df}"), "one mark\n");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"copy = [{ source = "shared", ignore = ["/d??", "/b?"] }]"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    assert!(!repo.worktree_path().join("shared/d\u{df}").exists());
    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join("shared/b\u{df}"))
            .expect("non-matching target should be readable"),
        "one mark\n"
    );
}

pub(crate) fn run_sync_should_preserve_target_only_file_by_default() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("sync source should be created");
    std::fs::create_dir_all(repo.worktree_path().join("shared"))
        .expect("sync target should be created");
    write_file(&repo.root_path().join("shared/config"), "value\n");
    write_file(&repo.worktree_path().join("shared/old"), "keep\n");
    write_file(
        &config,
        r#"sync = [{ source = "shared", target = "shared" }]"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("treeboot: delete").not());

    let extra = std::fs::read_to_string(repo.worktree_path().join("shared/old"))
        .expect("target-only file should remain readable");
    assert_eq!(extra, "keep\n");
}

pub(crate) fn run_dry_run_sync_delete_should_not_remove_target_only_file() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("sync source should be created");
    std::fs::create_dir_all(repo.worktree_path().join("shared"))
        .expect("sync target should be created");
    write_file(&repo.worktree_path().join("shared/old"), "keep\n");
    write_file(
        &config,
        r#"sync = [{ source = "shared", target = "shared", delete = true }]"#,
    );

    treeboot()
        .args(["run", "--dry-run"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "treeboot: would sync shared -> shared (1 delete)",
        ));

    let extra = std::fs::read_to_string(repo.worktree_path().join("shared/old"))
        .expect("target-only file should remain readable");
    assert_eq!(extra, "keep\n");
}

#[cfg(unix)]
pub(crate) fn run_dry_run_sync_metadata_should_not_mutate_directory_permissions() {
    use std::os::unix::fs::PermissionsExt;

    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    let source = repo.root_path().join("shared");
    let target = repo.worktree_path().join("shared");
    std::fs::create_dir_all(&source).expect("sync source should be created");
    std::fs::create_dir_all(&target).expect("sync target should be created");
    let mut source_permissions = std::fs::metadata(&source)
        .expect("source metadata should be readable")
        .permissions();
    source_permissions.set_mode(0o700);
    std::fs::set_permissions(&source, source_permissions).expect("source mode should be set");
    let mut target_permissions = std::fs::metadata(&target)
        .expect("target metadata should be readable")
        .permissions();
    target_permissions.set_mode(0o755);
    std::fs::set_permissions(&target, target_permissions).expect("target mode should be set");
    write_file(
        &config,
        r#"sync = [{ source = "shared", target = "shared" }]"#,
    );

    treeboot()
        .args(["run", "--dry-run"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "treeboot: would sync metadata shared -> shared",
        ));

    let mode = std::fs::metadata(&target)
        .expect("target metadata should be readable")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o755);
}

pub(crate) fn run_checksum_sync_should_update_when_metadata_matches() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    let source = repo.root_path().join("shared/config");
    let target = repo.worktree_path().join("shared/config");
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("sync source should be created");
    std::fs::create_dir_all(repo.worktree_path().join("shared"))
        .expect("sync target should be created");
    write_file(&source, "new\n");
    write_file(&target, "old\n");
    let modified = std::fs::metadata(&source)
        .expect("source metadata should be readable")
        .modified()
        .expect("source mtime should be readable");
    let times = std::fs::FileTimes::new().set_modified(modified);
    std::fs::File::options()
        .write(true)
        .open(&target)
        .expect("target should be opened")
        .set_times(times)
        .expect("target mtime should match source");
    write_file(
        &config,
        r#"sync = [{ source = "shared/config", target = "shared/config", compare = "checksum" }]"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "treeboot: sync shared/config -> shared/config",
        ));

    let synced = std::fs::read_to_string(target).expect("target should be readable");
    assert_eq!(synced, "new\n");
}

pub(crate) fn run_config_with_commands_and_skip_commands_should_copy_file() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(&repo.root_path().join(".env"), "TOKEN=1\n");
    write_file(
        &config,
        "copy = [\".env\"]\ncommands = [\"mise install\"]\n",
    );

    treeboot()
        .args(["run", "--skip-commands"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("treeboot: copy .env -> .env"));

    let copied = std::fs::read_to_string(repo.worktree_path().join(".env"))
        .expect("copied file should be readable");
    assert_eq!(copied, "TOKEN=1\n");
}

#[cfg(unix)]
pub(crate) fn run_skip_commands_should_not_spawn_failing_command() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(&repo.root_path().join(".env"), "TOKEN=1\n");
    write_file(
        &config,
        r#"copy = [".env"]
commands = [{ name = "missing", program = "treeboot-missing-program-for-test" }]
"#,
    );

    treeboot()
        .args(["run", "--skip-commands"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("treeboot: copy .env -> .env"))
        .stdout(predicate::str::contains("treeboot: run missing").not())
        .stderr(predicate::str::contains("failed to run command").not());

    assert!(repo.worktree_path().join(".env").exists());
}

#[cfg(unix)]
pub(crate) fn run_dry_run_should_report_files_and_commands_without_side_effects() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    let marker = repo.worktree_path().join("command.out");
    write_file(&repo.root_path().join(".env"), "TOKEN=1\n");
    write_file(
        &config,
        &format!(
            "copy = [\".env\"]\ncommands = [{{ name = \"mark\", program = \"sh\", args = [\"-c\", \"touch {}\"] }}]\n",
            toml_string_path(&marker),
        ),
    );

    treeboot()
        .args(["run", "--dry-run"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "treeboot: would copy .env -> .env",
        ))
        .stdout(predicate::str::contains("treeboot: would run mark: sh -c"));

    assert!(!repo.worktree_path().join(".env").exists());
    assert!(!marker.exists());
}

#[cfg(unix)]
pub(crate) fn run_commands_should_isolate_env_and_honor_cwd() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    let app = repo.worktree_path().join("app");
    let first = repo.worktree_path().join("first.out");
    let second = repo.worktree_path().join("second.out");
    std::fs::create_dir_all(&app).expect("app dir should be created");
    write_file(
        &config,
        &format!(
            r#"
[[command]]
name = "env one"
program = "sh"
args = ["-c", "printf '%s\n%s\n%s\n%s\n' \"$LOCAL_VALUE\" \"$TREEBOOT_ROOT_PATH\" \"$TREEBOOT_WORKTREE_PATH\" \"$(pwd)\" > {}"]
cwd = "app"
env = {{ LOCAL_VALUE = "local" }}

[[command]]
name = "env two"
program = "sh"
args = ["-c", "printf '%s\n' \"$LOCAL_VALUE\" > {}"]
"#,
            toml_string_path(&first),
            toml_string_path(&second),
        ),
    );

    treeboot()
        .env("LOCAL_VALUE", "outer")
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    let first = std::fs::read_to_string(first).expect("first marker should be readable");
    let lines = first.lines().collect::<Vec<_>>();
    assert_eq!(lines[0], "local");
    let root = canonical_path(repo.root_path()).display().to_string();
    let worktree = canonical_path(repo.worktree_path()).display().to_string();
    let app = canonical_path(&app).display().to_string();
    assert_eq!(lines[1], root);
    assert_eq!(lines[2], worktree);
    assert_eq!(lines[3], app);
    assert_eq!(
        std::fs::read_to_string(second).expect("second marker should be readable"),
        "outer\n"
    );
}

#[cfg(unix)]
pub(crate) fn run_direct_program_args_should_preserve_argument_boundaries() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    let marker = repo.worktree_path().join("args.out");
    write_file(
        &config,
        &format!(
            r#"
commands = [{{
  program = "sh",
  args = ["-c", "printf '%s\n%s\n' \"$1\" \"$2\" > {}", "helper", "one two", "three"]
}}]
"#,
            toml_string_path(&marker),
        ),
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    assert_eq!(
        std::fs::read_to_string(marker).expect("args marker should be readable"),
        "one two\nthree\n"
    );
}

#[cfg(unix)]
pub(crate) fn run_should_reject_async_command_field() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(
        &config,
        r#"
commands = [{ run = "npm install", async = true }]
"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("unknown field"));
}

#[cfg(unix)]
pub(crate) fn run_fatal_command_failure_should_keep_file_side_effects_and_stop_later_commands() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    let marker = repo.worktree_path().join("later.out");
    write_file(&repo.root_path().join(".env"), "TOKEN=1\n");
    write_file(
        &config,
        &format!(
            r#"
copy = [".env"]

[[command]]
name = "fail"
run = "exit 9"

[[command]]
name = "later"
run = "touch {}"
"#,
            toml_string_path(&marker),
        ),
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stdout(predicate::str::contains("treeboot: copy .env -> .env"))
        .stderr(predicate::str::contains(
            "treeboot: command fail: exit 9 failed with exit status: 9",
        ));

    assert!(repo.worktree_path().join(".env").exists());
    assert!(!marker.exists());
}

#[cfg(unix)]
pub(crate) fn run_allowed_command_failure_should_warn_and_continue() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    let marker = repo.worktree_path().join("later.out");
    write_file(
        &config,
        &format!(
            r#"
[[command]]
name = "optional"
program = "treeboot-missing-program-for-test"
allow_failure = true

[[command]]
name = "later"
run = "touch {}"
"#,
            toml_string_path(&marker),
        ),
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "treeboot: warning: command optional: treeboot-missing-program-for-test failed to start:",
        ))
        .stdout(predicate::str::contains("treeboot: run later:"));

    assert!(marker.exists());
}

#[cfg(unix)]
pub(crate) fn run_fatal_spawn_failure_should_exit_nonzero() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(
        &config,
        r#"commands = [{ name = "missing", program = "treeboot-missing-program-for-test" }]"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stdout(predicate::str::contains(
            "treeboot: run missing: treeboot-missing-program-for-test",
        ))
        .stderr(predicate::str::contains(
            "treeboot: failed to run command missing: treeboot-missing-program-for-test",
        ));
}

pub(crate) fn run_sync_config_with_commands_and_skip_commands_should_sync_file() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("sync source should be created");
    write_file(&repo.root_path().join("shared/config"), "value\n");
    write_file(
        &config,
        "sync = [\"shared\"]\ncommands = [\"mise install\"]\n",
    );

    treeboot()
        .args(["run", "--skip-commands"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "treeboot: sync shared -> shared (2 changed)",
        ));

    let synced = std::fs::read_to_string(repo.worktree_path().join("shared/config"))
        .expect("synced file should be readable");
    assert_eq!(synced, "value\n");
}

pub(crate) fn run_strict_existing_copy_target_should_fail_before_mutation() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(&repo.root_path().join(".env"), "new\n");
    write_file(&repo.worktree_path().join(".env"), "old\n");
    write_file(&config, r#"copy = [".env"]"#);

    treeboot()
        .args(["run", "--strict"])
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("target exists"));

    let existing = std::fs::read_to_string(repo.worktree_path().join(".env"))
        .expect("existing target should be readable");
    assert_eq!(existing, "old\n");
}

pub(crate) fn run_force_copy_should_replace_existing_target() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(&repo.root_path().join(".env"), "new\n");
    write_file(&repo.worktree_path().join(".env"), "old\n");
    write_file(&config, r#"copy = [".env"]"#);

    treeboot()
        .args(["run", "--force"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("treeboot: copy .env -> .env"));

    let replaced = std::fs::read_to_string(repo.worktree_path().join(".env"))
        .expect("replaced target should be readable");
    assert_eq!(replaced, "new\n");
}

pub(crate) fn run_dry_run_copy_should_not_mutate_target() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(&repo.root_path().join(".env"), "TOKEN=1\n");
    write_file(&config, r#"copy = [".env"]"#);

    treeboot()
        .args(["run", "--dry-run"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "treeboot: would copy .env -> .env",
        ));

    assert!(!repo.worktree_path().join(".env").exists());
}

pub(crate) fn run_default_copy_should_skip_existing_target() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(&repo.root_path().join(".env"), "new\n");
    write_file(&repo.worktree_path().join(".env"), "old\n");
    write_file(&config, r#"copy = [".env"]"#);

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "treeboot: skip copy .env; target exists",
        ));

    let existing = std::fs::read_to_string(repo.worktree_path().join(".env"))
        .expect("existing target should be readable");
    assert_eq!(existing, "old\n");
}

pub(crate) fn run_copied_symlink_should_warn_when_final_target_is_missing() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    std::fs::create_dir_all(repo.root_path().join("shared")).expect("source dir should be created");
    write_file(&repo.root_path().join("shared/config"), "value\n");
    symlink_file("config", repo.root_path().join("shared/link"));
    write_file(
        &config,
        r#"copy = [{ source = "shared/link", target = "shared/link" }]"#,
    );

    let stdout = treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    assert_single_warning_line(&stdout, "run stdout");

    let link = std::fs::read_link(repo.worktree_path().join("shared/link"))
        .expect("copied symlink should exist");
    assert_eq!(link, std::path::PathBuf::from("config"));
}

pub(crate) fn run_symlink_should_create_relative_symlink() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    let source = repo.root_path().join("tool");
    let target = repo.worktree_path().join(".tool");
    write_file(&source, "tool\n");
    write_file(
        &config,
        r#"symlink = [{ source = "tool", target = ".tool" }]"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("treeboot: symlink tool -> .tool"));

    let link = std::fs::read_link(&target).expect("target should be a symlink");
    let resolved = canonical_path(&target.parent().unwrap().join(&link));
    let expected = canonical_path(&source);
    assert!(!link.is_absolute());
    assert_eq!(resolved, expected);
}

pub(crate) fn run_symlink_should_allow_existing_link_to_root_source_in_subdirectory() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    let source = repo.root_path().join("config/master.key");
    let target = repo.worktree_path().join("config/master.key");
    std::fs::create_dir_all(source.parent().unwrap()).expect("source dir should be created");
    std::fs::create_dir_all(target.parent().unwrap()).expect("target dir should be created");
    write_file(&source, "secret\n");
    symlink_file(&source, &target);
    write_file(&config, r#"symlink = ["config/master.key"]"#);

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "treeboot: skip symlink config/master.key; target exists",
        ));

    assert!(
        std::fs::symlink_metadata(&target)
            .expect("target metadata should be readable")
            .file_type()
            .is_symlink()
    );
    assert_eq!(canonical_path(&target), canonical_path(&source));
}

pub(crate) fn run_file_operations_should_apply_sources_in_subdirectories() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    let copy_source = repo.root_path().join("templates/env.local");
    let symlink_source = repo.root_path().join("config/master.key");
    let sync_source = repo.root_path().join("shared/config");
    std::fs::create_dir_all(copy_source.parent().unwrap())
        .expect("copy source dir should be created");
    std::fs::create_dir_all(symlink_source.parent().unwrap())
        .expect("symlink source dir should be created");
    std::fs::create_dir_all(sync_source.parent().unwrap())
        .expect("sync source dir should be created");
    write_file(&copy_source, "TOKEN=1\n");
    write_file(&symlink_source, "secret\n");
    write_file(&sync_source, "value\n");
    write_file(
        &config,
        r#"
copy = [{ source = "templates/env.local", target = ".env.local" }]
symlink = ["config/master.key"]
sync = ["shared/config"]
"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "treeboot: copy templates/env.local -> .env.local",
        ))
        .stdout(predicate::str::contains(
            "treeboot: symlink config/master.key -> config/master.key",
        ))
        .stdout(predicate::str::contains(
            "treeboot: sync shared/config -> shared/config",
        ));

    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join(".env.local"))
            .expect("copied file should be readable"),
        "TOKEN=1\n"
    );
    assert_eq!(
        canonical_path(&repo.worktree_path().join("config/master.key")),
        canonical_path(&symlink_source)
    );
    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join("shared/config"))
            .expect("synced file should be readable"),
        "value\n"
    );
}

#[cfg(unix)]
pub(crate) fn root_option_should_set_configured_command_root_env() {
    let repo = git_worktree();
    let root = TempDir::new().expect("root tempdir should be created");
    let output = repo.worktree_path().join("root.out");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        &format!(
            r#"
[[command]]
program = "sh"
args = ["-c", "printf '%s\n' \"$TREEBOOT_ROOT_PATH\" > {}"]
"#,
            toml_string_path(&output)
        ),
    );

    treeboot()
        .arg("-r")
        .arg(root.path())
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    let command_output = std::fs::read_to_string(output).expect("command output should exist");
    let root_path = canonical_path(root.path());
    assert_eq!(command_output, format!("{}\n", root_path.display()));
}

#[cfg(unix)]
pub(crate) fn conductor_default_branch_env_should_set_configured_command_branch_env() {
    let repo = git_worktree();
    let output = repo.worktree_path().join("branch.out");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        &format!(
            r#"
[[command]]
program = "sh"
args = ["-c", "printf '%s\n' \"$TREEBOOT_DEFAULT_BRANCH\" > {}"]
"#,
            toml_string_path(&output)
        ),
    );

    treeboot()
        .env("CONDUCTOR_DEFAULT_BRANCH", "series-1.2")
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    let command_output = std::fs::read_to_string(output).expect("command output should exist");
    assert_eq!(command_output, "series-1.2\n");
}

#[cfg(unix)]
pub(crate) fn executable_legacy_scripts_should_not_run_or_override_config() {
    let repo = git_worktree();
    let script_output = repo.worktree_path().join("script.out");
    let command_output = repo.worktree_path().join("command.out");
    for relative in [".treeboot.sh", ".treebootrc", ".config/treeboot/init"] {
        let script = repo.worktree_path().join(relative);
        let parent = script.parent().expect("legacy script should have a parent");
        std::fs::create_dir_all(parent).expect("legacy script parent should be created");
        write_executable_script(
            &script,
            &format!(
                "#!/bin/sh\nprintf 'script\\n' > {}\n",
                script_output.display()
            ),
        );
    }
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        &format!(
            "commands = [{{ run = \"printf 'command\\n' > {}\" }}]\n",
            toml_string_path(&command_output)
        ),
    );

    treeboot()
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("treeboot: config detected"))
        .stdout(predicate::str::contains(".treeboot.sh").not());

    assert!(!script_output.exists());
    assert_eq!(
        std::fs::read_to_string(command_output).expect("command output should exist"),
        "command\n"
    );
}

#[cfg(unix)]
pub(crate) fn executable_legacy_script_only_repo_should_follow_missing_config_behavior() {
    let repo = git_worktree();
    let script = repo.worktree_path().join(".treeboot.sh");
    let output = repo.worktree_path().join("script.out");
    write_executable_script(
        &script,
        &format!("#!/bin/sh\nprintf 'ran\\n' > {}\n", output.display()),
    );

    treeboot()
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("treeboot: no config detected"))
        .stdout(predicate::str::contains(".treeboot.sh").not());

    assert!(!output.exists());
}

#[cfg(unix)]
pub(crate) fn executable_legacy_script_only_repo_should_fail_in_strict_mode() {
    let repo = git_worktree();
    let script = repo.worktree_path().join(".treeboot.sh");
    let output = repo.worktree_path().join("script.out");
    write_executable_script(
        &script,
        &format!("#!/bin/sh\nprintf 'ran\\n' > {}\n", output.display()),
    );

    treeboot()
        .arg("--strict")
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("no config detected"));

    assert!(!output.exists());
}

#[cfg(unix)]
pub(crate) fn config_option_should_ignore_executable_legacy_script() {
    let repo = git_worktree();
    let config = repo.worktree_path().join("custom.treeboot.toml");
    let script = repo.worktree_path().join(".treeboot.sh");
    let marker = repo.worktree_path().join("script.out");
    write_file(&config, "commands = []\n");
    write_executable_script(
        &script,
        &format!("#!/bin/sh\nprintf 'ran\\n' > {}\n", marker.display()),
    );

    treeboot()
        .args(["-c", "custom.treeboot.toml"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("treeboot: config detected"));

    assert!(!marker.exists());
}

pub(crate) fn no_init_script_top_level_flag_should_be_usage_error() {
    let repo = git_worktree();
    treeboot()
        .args(["--no-init-script"])
        .current_dir(repo.worktree_path())
        .assert()
        .code(2)
        .stderr(predicate::str::is_empty().not());
}

pub(crate) fn no_init_script_run_flag_should_be_usage_error() {
    let repo = git_worktree();

    treeboot()
        .args(["run", "--no-init-script"])
        .current_dir(repo.worktree_path())
        .assert()
        .code(2)
        .stderr(predicate::str::is_empty().not());
}

pub(crate) fn run_should_apply_config_include_filters() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared/docs")).expect("docs should be created");
    std::fs::create_dir_all(repo.root_path().join("shared/src")).expect("src should be created");
    write_file(&repo.root_path().join("shared/docs/guide.md"), "guide\n");
    write_file(
        &repo.root_path().join("shared/src/main.rs"),
        "fn main() {}\n",
    );
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"copy = [{ source = "shared", include = ["docs/**"] }]"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success();

    assert!(repo.worktree_path().join("shared/docs/guide.md").exists());
    assert!(
        !repo.worktree_path().join("shared/src").exists(),
        "non-included directory should not be created"
    );
}

pub(crate) fn run_should_stay_silent_on_zero_match_include() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared")).expect("source should be created");
    write_file(&repo.root_path().join("shared/file.txt"), "data\n");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"copy = [{ source = "shared", include = ["docs/**"] }]"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("warning").not())
        .stderr(predicate::str::contains("warning").not());
}

pub(crate) fn run_should_reject_include_with_sync_delete_before_side_effects() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared/docs"))
        .expect("source should be created");
    write_file(&repo.root_path().join("shared/docs/guide.md"), "guide\n");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"sync = [{ source = "shared", include = ["docs/**"], delete = true }]"#,
    );

    treeboot()
        .arg("run")
        .current_dir(repo.worktree_path())
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "`include` cannot be combined with `delete = true`",
        ));

    assert!(
        !repo.worktree_path().join("shared").exists(),
        "validation failure should not create targets"
    );
}

pub(crate) fn plan_json_should_report_pending_files_without_mutation() {
    let repo = git_worktree();
    write_file(&repo.root_path().join("shared.txt"), "root\n");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        "copy = [{ source = \"shared.txt\", target = \"shared.txt\" }]\n\
         commands = [{ run = \"exit 42\" }]\n",
    );

    let output = treeboot()
        .args(["plan", "--skip-commands", "--json"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .get_output()
        .stdout
        .clone();
    let report: serde_json::Value =
        serde_json::from_slice(&output).expect("plan JSON should parse");

    assert_eq!(report["mode"], "plan");
    assert_eq!(report["has_file_changes"], true);
    assert_eq!(report["file_summary"]["changed"], 1);
    assert_eq!(report["commands_skipped"], true);
    assert_eq!(report["commands"], serde_json::json!([]));
    assert!(!repo.worktree_path().join("shared.txt").exists());
}

pub(crate) fn plan_yaml_should_match_json_shape() {
    let repo = git_worktree();
    write_file(&repo.root_path().join("shared.txt"), "root\n");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        "copy = [{ source = \"shared.txt\", target = \"shared.txt\" }]\n",
    );

    let output = treeboot()
        .args(["plan", "--yaml"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .get_output()
        .stdout
        .clone();
    let report: serde_json::Value =
        yaml_serde::from_slice(&output).expect("plan YAML should parse");

    assert_eq!(report["mode"], "plan");
    assert_eq!(report["has_file_changes"], true);
    assert_eq!(report["files"][0]["operation"], "copy");
    assert_eq!(report["execution_warnings"], serde_json::json!([]));
    assert!(!repo.worktree_path().join("shared.txt").exists());
}

pub(crate) fn structured_file_only_run_should_apply_without_spawning_commands() {
    let repo = git_worktree();
    write_file(&repo.root_path().join("shared.txt"), "root\n");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        "copy = [{ source = \"shared.txt\", target = \"shared.txt\" }]\n\
         commands = [{ run = \"exit 42\" }]\n",
    );

    let output = treeboot()
        .args(["run", "--skip-commands", "--json"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .get_output()
        .stdout
        .clone();
    let report: serde_json::Value = serde_json::from_slice(&output).expect("run JSON should parse");

    assert_eq!(report["mode"], "execute");
    assert_eq!(report["has_file_changes"], true);
    assert_eq!(report["commands_skipped"], true);
    assert_eq!(report["execution_warnings"], serde_json::json!([]));
    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join("shared.txt"))
            .expect("copied target should be readable"),
        "root\n"
    );
}

pub(crate) fn implicit_structured_dry_run_should_include_commands_without_effects() {
    let repo = git_worktree();
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        "commands = [{ name = \"fail\", run = \"exit 42\", allow_failure = true }]\n",
    );

    let output = treeboot()
        .args(["--dry-run", "--json"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .get_output()
        .stdout
        .clone();
    let report: serde_json::Value =
        serde_json::from_slice(&output).expect("dry-run JSON should parse");

    assert_eq!(report["mode"], "dry_run");
    assert_eq!(report["commands_skipped"], false);
    assert_eq!(report["commands"][0]["label"], "fail: exit 42");
    assert_eq!(report["commands"][0]["allow_failure"], true);
}

pub(crate) fn structured_output_validation_should_precede_discovery() {
    let dir = TempDir::new().expect("tempdir should be created");

    for args in [
        &["run", "--json"][..],
        &["plan", "--json", "--verbose"][..],
        &["--json", "status"][..],
    ] {
        treeboot()
            .args(args)
            .current_dir(dir.path())
            .assert()
            .code(2)
            .stdout(predicate::str::is_empty())
            .stderr(predicate::str::is_empty().not());
    }
}

pub(crate) fn implicit_run_option_before_explicit_plan_should_be_usage_error() {
    let repo = git_worktree();
    write_file(&repo.root_path().join("shared.txt"), "root\n");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"copy = [{ source = "shared.txt", target = "shared.txt" }]"#,
    );

    treeboot()
        .args(["--config", "alternate.toml", "plan"])
        .current_dir(repo.worktree_path())
        .assert()
        .code(2)
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::contains(
            "implicit run options placed before an explicit subcommand are not allowed",
        ));

    assert!(!repo.worktree_path().join("shared.txt").exists());
}

pub(crate) fn implicit_run_option_before_explicit_run_should_be_usage_error() {
    let repo = git_worktree();
    write_file(&repo.root_path().join("shared.txt"), "root\n");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"copy = [{ source = "shared.txt", target = "shared.txt" }]"#,
    );

    treeboot()
        .args(["--force", "run", "--dry-run", "--skip-commands"])
        .current_dir(repo.worktree_path())
        .assert()
        .code(2)
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::contains(
            "implicit run options placed before an explicit subcommand are not allowed",
        ));

    assert!(!repo.worktree_path().join("shared.txt").exists());
}

pub(crate) fn structured_run_planning_error_should_leave_stdout_empty_and_files_unmodified() {
    let repo = git_worktree();
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        "copy = [{ source = \"missing.txt\", required = true }]\n",
    );

    treeboot()
        .args(["run", "--skip-commands", "--json"])
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::is_empty().not());

    assert!(!repo.worktree_path().join("missing.txt").exists());
}

pub(crate) fn structured_views_should_share_mixed_file_decisions() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("sync"))
        .expect("root sync directory should be created");
    std::fs::create_dir_all(repo.worktree_path().join("sync"))
        .expect("worktree sync directory should be created");
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("root shared directory should be created");
    write_file(&repo.root_path().join("existing.txt"), "root\n");
    write_file(&repo.worktree_path().join("existing.txt"), "worktree\n");
    write_file(&repo.root_path().join("sync/update.txt"), "new\n");
    write_file(&repo.worktree_path().join("sync/update.txt"), "old\n");
    write_file(&repo.worktree_path().join("sync/delete.txt"), "delete\n");
    write_file(&repo.root_path().join("shared/config"), "value\n");
    symlink_file("config", repo.root_path().join("shared/link"));
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"
copy = [
  { source = "existing.txt", target = "existing.txt" },
  { source = "shared/link", target = "links/link" },
]
sync = [{ source = "sync", target = "sync", compare = "checksum", delete = true }]
commands = [{ run = "exit 42" }]
"#,
    );

    let plan_output = treeboot()
        .args(["plan", "--json"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .get_output()
        .stdout
        .clone();
    let plan: serde_json::Value =
        serde_json::from_slice(&plan_output).expect("plan JSON should parse");
    let dry_run_output = treeboot()
        .args(["run", "--dry-run", "--json"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .get_output()
        .stdout
        .clone();
    let dry_run: serde_json::Value =
        serde_json::from_slice(&dry_run_output).expect("dry-run JSON should parse");

    assert_eq!(plan["mode"], "plan");
    assert_eq!(dry_run["mode"], "dry_run");
    assert_eq!(plan["file_summary"], dry_run["file_summary"]);
    assert_eq!(plan["files"], dry_run["files"]);
    assert_eq!(plan["file_warnings"], dry_run["file_warnings"]);
    assert_eq!(plan["has_file_changes"], true);
    assert_eq!(plan["file_summary"]["skipped"], 1);
    assert_eq!(plan["file_summary"]["deleted"], 1);
    assert_eq!(plan["file_summary"]["file_warnings"], 1);
    assert_eq!(plan["files"][0]["summary"]["expanded"], false);
    assert_eq!(plan["files"][0]["summary"]["skip_reason"], "target exists");
    assert_eq!(plan["files"][2]["summary"]["expanded"], true);
    assert_eq!(
        plan["files"][2]["summary"]["skip_reason"],
        serde_json::Value::Null
    );
    assert_eq!(plan["commands"][0]["label"], "exit 42");
    assert_eq!(plan["execution_warnings"], serde_json::json!([]));
    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join("sync/update.txt"))
            .expect("dry-run target should remain readable"),
        "old\n"
    );
    assert!(repo.worktree_path().join("sync/delete.txt").exists());
    assert!(!repo.worktree_path().join("links/link").exists());

    let execute_output = treeboot()
        .args(["run", "--skip-commands", "--json"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .get_output()
        .stdout
        .clone();
    let execute: serde_json::Value =
        serde_json::from_slice(&execute_output).expect("execute JSON should parse");
    assert_eq!(execute["mode"], "execute");
    assert_eq!(execute["file_summary"], plan["file_summary"]);
    assert_eq!(execute["files"], plan["files"]);
    assert_eq!(execute["commands_skipped"], true);
    assert_eq!(execute["commands"], serde_json::json!([]));
    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join("sync/update.txt"))
            .expect("executed target should be readable"),
        "new\n"
    );
    assert!(!repo.worktree_path().join("sync/delete.txt").exists());
    assert!(std::fs::symlink_metadata(repo.worktree_path().join("links/link")).is_ok());

    let follow_up_output = treeboot()
        .args(["plan", "--skip-commands", "--json"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .get_output()
        .stdout
        .clone();
    let follow_up: serde_json::Value =
        serde_json::from_slice(&follow_up_output).expect("follow-up plan JSON should parse");
    assert_eq!(follow_up["has_file_changes"], false);
}

pub(crate) fn plan_structured_noops_and_validation_warnings_should_be_explicit() {
    let repo = git_worktree();

    let missing_output = treeboot()
        .args(["plan", "--json"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let missing: serde_json::Value =
        serde_json::from_slice(&missing_output).expect("missing-config report should parse");
    assert_eq!(missing["action"]["kind"], "missing_config");
    assert_eq!(missing["has_file_changes"], false);
    assert_eq!(missing["files"], serde_json::json!([]));

    let root_output = treeboot()
        .args(["plan", "--json"])
        .current_dir(repo.root_path())
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let root: serde_json::Value =
        serde_json::from_slice(&root_output).expect("root-worktree report should parse");
    assert_eq!(root["action"]["kind"], "root_worktree_skipped");
    assert_eq!(root["has_file_changes"], false);

    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("source directory should be created");
    std::fs::create_dir_all(repo.worktree_path().join("shared"))
        .expect("target directory should be created");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"copy = [{ source = "shared", include = ["missing/**"], ignore_metadata = ["ownership", "permissions"] }]"#,
    );
    let warning_output = treeboot()
        .args(["plan", "--json"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .get_output()
        .stdout
        .clone();
    let warning: serde_json::Value =
        serde_json::from_slice(&warning_output).expect("warning report should parse");
    assert_eq!(warning["has_file_changes"], false);
    assert_eq!(warning["files"].as_array().map(Vec::len), Some(1));
    assert_eq!(warning["files"][0]["operation"], "copy");
    assert_eq!(
        warning["files"][0]["summary"],
        serde_json::json!({
            "changed": 0,
            "skipped": 0,
            "deleted": 0,
            "metadata_changed": 0,
            "file_warnings": 0,
            "expanded": true,
            "skip_reason": null,
        })
    );
    assert_single_warning_string(&warning["validation_warnings"]);

    let text_output = treeboot()
        .arg("plan")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .get_output()
        .stdout
        .clone();
    assert_single_warning_line(&text_output, "plan stdout");
}

pub(crate) fn structured_mode_combinations_and_text_verbose_plan_should_be_supported() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("source directory should be created");
    write_file(&repo.root_path().join("shared/file.txt"), "value\n");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        "copy = [{ source = \"shared\", target = \"shared\" }]\n\
         commands = [{ run = \"exit 42\" }]\n",
    );

    treeboot()
        .args(["plan", "--format", "text", "--verbose"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains(format!(
            "treeboot: would copy {} -> {}",
            display_path("shared/file.txt"),
            display_path("shared/file.txt")
        )));

    let output = treeboot()
        .args(["run", "--dry-run", "--skip-commands", "--yaml"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .get_output()
        .stdout
        .clone();
    let report: serde_json::Value =
        yaml_serde::from_slice(&output).expect("combined-mode YAML should parse");
    assert_eq!(report["mode"], "dry_run");
    assert_eq!(report["commands_skipped"], true);
    assert_eq!(report["commands"], serde_json::json!([]));
    assert!(!repo.worktree_path().join("shared/file.txt").exists());
}

#[cfg(target_os = "linux")]
pub(crate) fn plan_text_should_support_non_utf8_worktrees_while_structured_output_fails_atomically()
{
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let repo = git_worktree();
    let parent = TempDir::new().expect("non-UTF-8 parent should be created");
    let path = parent
        .path()
        .join(OsString::from_vec(b"treeboot-plan-\xff".to_vec()));
    let output = crate::cases::support::host_process("git")
        .args(["worktree", "add", "-b", "treeboot-plan-non-utf8"])
        .arg(&path)
        .current_dir(repo.root_path())
        .output()
        .expect("git should run");
    crate::cases::support::assert_fixture_process_success("git worktree add", &output);
    write_file(&repo.root_path().join("shared.txt"), "root\n");
    write_file(
        &path.join(".treeboot.toml"),
        r#"copy = [{ source = "shared.txt", target = "shared.txt" }]"#,
    );

    treeboot()
        .arg("plan")
        .current_dir(&path)
        .assert()
        .success()
        .stderr(predicate::str::is_empty());
    assert!(!path.join("shared.txt").exists());

    for args in [
        &["plan", "--json"][..],
        &["run", "--skip-commands", "--json"][..],
    ] {
        treeboot()
            .args(args)
            .current_dir(&path)
            .assert()
            .code(1)
            .stdout(predicate::str::is_empty())
            .stderr(predicate::str::is_empty().not());
        assert!(!path.join("shared.txt").exists());
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn structured_run_should_preflight_non_utf8_expanded_child_before_mutation() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let repo = git_worktree();
    let source = repo.root_path().join("shared");
    std::fs::create_dir_all(&source).expect("source directory should be created");
    let child = OsString::from_vec(b"child-\xff.txt".to_vec());
    let child_path = source.join(child);
    write_file(&child_path, "value\n");
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(
        &config,
        r#"copy = [{ source = "shared", target = "copied" }]"#,
    );
    assert!(repo.root_path().to_str().is_some());
    assert!(repo.worktree_path().to_str().is_some());
    assert!(config.to_str().is_some());
    assert!(source.to_str().is_some());
    assert!(child_path.to_str().is_none());

    treeboot()
        .args(["run", "--skip-commands", "--json"])
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::is_empty().not());

    assert!(
        !repo.worktree_path().join("copied").exists(),
        "structured child-path preflight should finish before creating the target directory"
    );
}

#[cfg(target_os = "linux")]
pub(crate) fn structured_execute_failure_should_keep_stdout_empty_and_prior_effects_only() {
    let repo = git_worktree();
    let unreadable_source = unreadable_file();
    write_file(&repo.root_path().join("first.txt"), "first\n");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        &format!(
            r#"
dangerously_allow_sources_outside_root = true
copy = [
  {{ source = "first.txt", target = "first.txt", required = true }},
  {{ source = "{}", target = "second.txt", required = true }},
]
"#,
            toml_string_path(unreadable_source)
        ),
    );

    treeboot()
        .args(["run", "--skip-commands", "--json"])
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::is_empty().not());

    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join("first.txt"))
            .expect("the earlier action should remain applied"),
        "first\n"
    );
    assert!(
        !repo.worktree_path().join("second.txt").exists(),
        "the failing copy should not leave its created target"
    );
}
