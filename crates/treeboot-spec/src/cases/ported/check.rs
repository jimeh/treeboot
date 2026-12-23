use predicates::prelude::*;

use crate::cases::support::{
    assert_context_shape, assert_diagnostic_names, assert_json_object_keys,
    assert_single_warning_line, assert_single_warning_string, canonical_path, git_repo,
    git_worktree, parse_json, symlink_dir, symlink_file, toml_string_path, treeboot, write_file,
};

#[cfg(unix)]
use crate::cases::support::write_executable_script;

pub(crate) fn check_should_validate_config_without_side_effects() {
    let repo = git_worktree();
    write_file(&repo.root_path().join(".env"), "TOKEN=1\n");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"copy = [".env"]"#,
    );

    treeboot()
        .arg("check")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .stdout("treeboot: check ok\n");

    assert!(!repo.worktree_path().join(".env").exists());

    let yaml = treeboot()
        .args(["check", "--format", "yaml"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .get_output()
        .stdout
        .clone();
    let yaml: serde_json::Value = yaml_serde::from_slice(&yaml).expect("check YAML should parse");
    assert_json_object_keys(&yaml, &["action", "context", "warnings"]);
    assert_eq!(yaml["action"]["kind"], "config");
}

pub(crate) fn check_should_support_json_yaml_and_text_formats() {
    let repo = git_worktree();
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"commands = [{ run = "printf ok" }]"#,
    );

    let json = treeboot()
        .args(["check", "--json"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .get_output()
        .stdout
        .clone();
    let json = parse_json(json, "check");
    assert_json_object_keys(&json, &["action", "context", "warnings"]);
    assert_context_shape(&json["context"]);
    assert_json_object_keys(&json["action"], &["kind", "path"]);
    assert_eq!(json["action"]["kind"], "config");
    assert!(json["action"]["path"].is_string());

    let yaml = treeboot()
        .args(["check", "--yaml"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .get_output()
        .stdout
        .clone();
    let yaml: serde_json::Value = yaml_serde::from_slice(&yaml).expect("check YAML should parse");
    assert_eq!(yaml, json);

    treeboot()
        .args(["check", "--format", "text"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .stdout("treeboot: check ok\n");
}

pub(crate) fn check_should_fail_when_run_validation_fails() {
    let repo = git_worktree();
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"copy = [
  { source = ".env", target = ".env" },
  { source = ".env.local", target = ".env" },
]"#,
    );

    treeboot()
        .arg("check")
        .current_dir(repo.worktree_path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("duplicate configured target"));
}

pub(crate) fn check_should_fail_when_teardown_validation_fails() {
    let repo = git_worktree();
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"teardown_commands = [{ run = "echo teardown", cwd = ".." }]"#,
    );

    treeboot()
        .arg("check")
        .current_dir(repo.worktree_path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("teardown:"))
        .stderr(predicate::str::contains(
            "command cwd resolves outside worktree",
        ));
}

pub(crate) fn check_should_report_all_phase_validation_failures_in_order() {
    let repo = git_worktree();
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        "commands = [{ run = \"echo bootstrap\", cwd = \"..\" }]\n\
         teardown_commands = [{ run = \"echo teardown\", cwd = \"..\" }]\n",
    );

    let output = treeboot()
        .arg("check")
        .current_dir(repo.worktree_path())
        .assert()
        .failure()
        .get_output()
        .stderr
        .clone();
    let stderr = String::from_utf8(output).expect("stderr should be UTF-8");
    let bootstrap = stderr
        .find("bootstrap:")
        .expect("bootstrap failure should be reported");
    let teardown = stderr
        .find("teardown:")
        .expect("teardown failure should be reported");
    assert!(bootstrap < teardown);
}

pub(crate) fn check_should_fail_for_invalid_ignore_patterns() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("source directory should be created");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"copy = [{ source = "shared", ignore = ["{a,b"] }]"#,
    );

    treeboot()
        .arg("check")
        .current_dir(repo.worktree_path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("invalid ignore pattern"));
}

pub(crate) fn check_should_fail_for_invalid_default_ignore_patterns() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("source directory should be created");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"
default_ignore = ["{a,b"]
copy = ["shared"]
"#,
    );

    let assert = treeboot()
        .arg("check")
        .current_dir(repo.worktree_path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("{a,b"));
    assert_diagnostic_names(
        &String::from_utf8_lossy(&assert.get_output().stderr),
        &[repo.root_path(), repo.worktree_path()],
        &["default_ignore"],
    );
}

pub(crate) fn check_should_fail_for_invalid_default_ignore_without_file_operations() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    for (value, shown) in [
        ("'***/b'", "***/b"),
        (r"'x7\/'", r"x7\/"),
        ("'{a,b'", "{a,b"),
        ("'x[z-a]'", "x[z-a]"),
    ] {
        write_file(
            &config,
            &format!("default_ignore = ['.DS_Store', {value}]\ncommands = ['echo ok']\n"),
        );

        let assert = treeboot()
            .arg("check")
            .current_dir(repo.worktree_path())
            .assert()
            .code(1)
            .stderr(predicate::str::contains(shown));
        assert_diagnostic_names(
            &String::from_utf8_lossy(&assert.get_output().stderr),
            &[repo.root_path(), repo.worktree_path()],
            &["default_ignore"],
        );
    }
}

pub(crate) fn check_should_accept_valid_default_ignore_without_file_operations() {
    let repo = git_worktree();
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r##"default_ignore = [".DS_Store", "*.{log,tmp}", "!keep.log", "# comment"]"##,
    );

    treeboot()
        .arg("check")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .stdout("treeboot: check ok\n");
}

pub(crate) fn check_should_fail_for_unsupported_path_patterns() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("source directory should be created");
    let config = repo.worktree_path().join(".treeboot.toml");
    // Each row is a TOML string and text that the error must contain, or
    // `None` when the entry is not a distinguishing substring of the output.
    let patterns = [
        ("'x[[:bogus:]]'", Some("x[[:bogus:]]")),
        (r"'x[\[:digit:]]'", Some(r"x[\[:digit:]]")),
        ("'x[[:digit:]-z]'", Some("x[[:digit:]-z]")),
        ("'x[a-c-e]'", Some("x[a-c-e]")),
        ("'x[abc'", Some("x[abc")),
        ("'x[^[:space:]]'", Some("x[^[:space:]]")),
        ("'x?[é-é]'", Some("x?[é-é]")),
        ("'x[z-a]'", Some("x[z-a]")),
        (r"'x\'", Some(r"x\")),
        // The marker identifies the pattern however the error shows the NUL.
        (r#""nul-marker\u0000x""#, Some("nul-marker")),
        // Brace groups that are not a flat list of two or more non-empty
        // alternatives without `/` or `**`.
        ("'{a,b'", Some("{a,b")),
        ("'a}'", Some("a}")),
        ("'{}'", Some("{}")),
        ("'{a}'", Some("{a}")),
        ("'{a,}'", Some("{a,}")),
        ("'{,a}'", Some("{,a}")),
        ("'{a,{b,c}}'", Some("{a,{b,c}}")),
        ("'{a/b,c}'", Some("{a/b,c}")),
        ("'{[/],c}'", Some("{[/],c}")),
        ("'{**,a}'", Some("{**,a}")),
        ("'*{*,b}/x'", Some("*{*,b}/x")),
        (
            "'{a,b}{a,b}{a,b}{a,b}{a,b}{a,b}{a,b}{a,b}{a,b}'",
            Some("{a,b}{a,b}{a,b}{a,b}{a,b}{a,b}{a,b}{a,b}{a,b}"),
        ),
        // Runs of `*` that Git reads as matching across directories in a
        // form the pattern compiler reads differently.
        ("'***/b'", Some("***/b")),
        ("'a**/b'", Some("a**/b")),
        ("'x/a**'", Some("x/a**")),
        ("'x/{a,b}**/c'", Some("x/{a,b}**/c")),
        // Runs of `*` next to `\`.
        (r"'x/**\q'", Some(r"x/**\q")),
        (r"'**\/b'", Some(r"**\/b")),
        // A final `/` after `\`, a `//` ending, and entries made only of `/`.
        (r"'x7\/'", Some(r"x7\/")),
        (r"'x\\/'", Some(r"x\\/")),
        ("'**//'", Some("**//")),
        ("'/'", None),
        ("'//'", None),
    ];

    for (value, shown) in patterns {
        // Each row also names the list the entry came from.
        for (contents, list) in [
            (
                format!("copy = [{{ source = \"shared\", ignore = [{value}] }}]"),
                "ignore",
            ),
            (
                format!("default_ignore = [{value}]\ncopy = [\"shared\"]"),
                "default_ignore",
            ),
            (
                format!("copy = [{{ source = \"shared\", include = [{value}] }}]"),
                "include",
            ),
        ] {
            write_file(&config, &contents);

            let assert = treeboot()
                .arg("check")
                .current_dir(repo.worktree_path())
                .assert()
                .code(1);
            assert_diagnostic_names(
                &String::from_utf8_lossy(&assert.get_output().stderr),
                &[repo.root_path(), repo.worktree_path()],
                &[list],
            );
            if let Some(shown) = shown {
                assert.stderr(predicate::str::contains(shown));
            }
        }
    }
}

pub(crate) fn check_should_accept_git_compatible_path_patterns() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared/x/b"))
        .expect("source directory should be created");
    write_file(&repo.root_path().join("shared/x/b/app.ts"), "ts\n");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"
default_ignore = ["**/b", "x/**/b", 'a\/**/b', "x/**", "**.log", "x/a**b", "*.{log,tmp}"]
copy = [
  { source = "shared", ignore = ["!keep/", '\{a,b\}', "/{a,b}/", "{!a,#b}"] },
  { source = "shared", target = "other", include = ["x/**/*.{js,ts}", "{x,y}/b/"] },
]
"#,
    );

    treeboot()
        .arg("check")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("treeboot: check ok"))
        .stdout(predicate::str::contains("warning").not())
        .stderr(predicate::str::is_empty());
}

pub(crate) fn check_should_succeed_for_missing_config_unless_strict() {
    let repo = git_worktree();

    let json = treeboot()
        .args(["check", "--json"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .get_output()
        .stdout
        .clone();
    let json = parse_json(json, "check");
    assert_json_object_keys(&json, &["action", "context", "warnings"]);
    assert_context_shape(&json["context"]);
    assert_json_object_keys(&json["action"], &["kind"]);
    assert_eq!(json["action"]["kind"], "missing_config");

    treeboot()
        .args(["check", "--strict"])
        .current_dir(repo.worktree_path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("no config detected"));
}

pub(crate) fn check_should_skip_root_checkout_unless_strict() {
    let repo = git_repo();

    let json = treeboot()
        .args(["check", "--json"])
        .current_dir(repo.path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .get_output()
        .stdout
        .clone();
    let json = parse_json(json, "check");
    assert_json_object_keys(&json, &["action", "context", "warnings"]);
    assert_context_shape(&json["context"]);
    assert_json_object_keys(&json["action"], &["kind"]);
    assert_eq!(json["action"]["kind"], "root_worktree_skipped");

    treeboot()
        .args(["check", "--strict"])
        .current_dir(repo.path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("This is not a work tree"));
}

pub(crate) fn check_output_shortcuts_should_conflict_with_format() {
    let repo = git_worktree();

    treeboot()
        .args(["check", "--json", "--format", "yaml"])
        .current_dir(repo.worktree_path())
        .assert()
        .code(2)
        .stderr(predicate::str::is_empty().not());

    treeboot()
        .args(["check", "--json", "--yaml"])
        .current_dir(repo.worktree_path())
        .assert()
        .code(2)
        .stderr(predicate::str::is_empty().not());
}

pub(crate) fn check_should_fail_before_side_effects_for_invalid_env_override() {
    let repo = git_worktree();
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"commands = [{ run = "touch marker" }]"#,
    );

    treeboot()
        .arg("check")
        .env("TREEBOOT_STRICT", "not-a-bool")
        .current_dir(repo.worktree_path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("invalid boolean"));

    assert!(!repo.worktree_path().join("marker").exists());
}

pub(crate) fn check_should_reject_invalid_source_boundary_env_override() {
    let repo = git_worktree();
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"commands = [{ run = "touch marker" }]"#,
    );

    treeboot()
        .arg("check")
        .env(
            "TREEBOOT_DANGEROUSLY_ALLOW_SOURCES_OUTSIDE_ROOT",
            "not-a-bool",
        )
        .current_dir(repo.worktree_path())
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "TREEBOOT_DANGEROUSLY_ALLOW_SOURCES_OUTSIDE_ROOT",
        ))
        .stderr(predicate::str::contains("invalid boolean"));

    assert!(!repo.worktree_path().join("marker").exists());
}

pub(crate) fn check_should_reject_invalid_target_boundary_env_override() {
    let repo = git_worktree();
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"commands = [{ run = "touch marker" }]"#,
    );

    treeboot()
        .arg("check")
        .env(
            "TREEBOOT_DANGEROUSLY_ALLOW_TARGETS_OUTSIDE_WORKTREE",
            "not-a-bool",
        )
        .current_dir(repo.worktree_path())
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "TREEBOOT_DANGEROUSLY_ALLOW_TARGETS_OUTSIDE_WORKTREE",
        ))
        .stderr(predicate::str::contains("invalid boolean"));

    assert!(!repo.worktree_path().join("marker").exists());
}

pub(crate) fn check_should_honor_source_boundary_environment_override() {
    let repo = git_worktree();
    let outside = tempfile::TempDir::new().expect("outside dir should be created");
    write_file(&outside.path().join("secret"), "TOKEN=1\n");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        &format!(
            "copy = [{{ source = \"{}\", target = \"secret\" }}]\n",
            toml_string_path(&outside.path().join("secret"))
        ),
    );

    treeboot()
        .arg("check")
        .current_dir(repo.worktree_path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("outside root"));

    treeboot()
        .arg("check")
        .env("TREEBOOT_DANGEROUSLY_ALLOW_SOURCES_OUTSIDE_ROOT", "true")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .stdout("treeboot: check ok\n");

    assert!(!repo.worktree_path().join("secret").exists());
}

pub(crate) fn check_should_validate_existing_symlink_to_root_source_in_subdirectory() {
    let repo = git_worktree();
    let source = repo.root_path().join("config/master.key");
    let target = repo.worktree_path().join("config/master.key");
    std::fs::create_dir_all(source.parent().unwrap()).expect("source dir should be created");
    std::fs::create_dir_all(target.parent().unwrap()).expect("target dir should be created");
    write_file(&source, "secret\n");
    symlink_file(&source, &target);
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"symlink = ["config/master.key"]"#,
    );

    treeboot()
        .arg("check")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .stdout("treeboot: check ok\n");

    assert_eq!(canonical_path(&target), canonical_path(&source));
}

pub(crate) fn check_should_honor_source_boundary_environment_override_for_symlink() {
    let repo = git_worktree();
    let outside = tempfile::NamedTempFile::new().expect("outside source should be created");
    write_file(outside.path(), "TOKEN=1\n");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        &format!(
            "symlink = [{{ source = \"{}\", target = \"secret\" }}]\n",
            toml_string_path(outside.path())
        ),
    );

    treeboot()
        .arg("check")
        .current_dir(repo.worktree_path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("outside root"));

    treeboot()
        .arg("check")
        .env("TREEBOOT_DANGEROUSLY_ALLOW_SOURCES_OUTSIDE_ROOT", "true")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .stdout("treeboot: check ok\n");

    assert!(!repo.worktree_path().join("secret").exists());
}

pub(crate) fn check_should_honor_target_boundary_environment_override_for_symlink() {
    let repo = git_worktree();
    let outside = tempfile::TempDir::new().expect("outside target dir should be created");
    let outside_target = outside.path().join("target");
    write_file(&repo.root_path().join(".env"), "TOKEN=1\n");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        &format!(
            "symlink = [{{ source = \".env\", target = \"{}\" }}]\n",
            toml_string_path(&outside_target)
        ),
    );

    treeboot()
        .arg("check")
        .current_dir(repo.worktree_path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("outside worktree"));

    treeboot()
        .arg("check")
        .env(
            "TREEBOOT_DANGEROUSLY_ALLOW_TARGETS_OUTSIDE_WORKTREE",
            "true",
        )
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .stdout("treeboot: check ok\n");

    assert!(!outside_target.exists());
}

pub(crate) fn check_should_accept_absolute_paths_inside_root_and_worktree() {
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
commands = [{{ program = "git", args = ["--version"], cwd = "{}" }}]
"#,
            toml_string_path(&source),
            toml_string_path(&target),
            toml_string_path(&app),
        ),
    );

    treeboot()
        .arg("check")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .stdout("treeboot: check ok\n");
}

pub(crate) fn check_env_target_override_should_beat_config_target_override() {
    let repo = git_worktree();
    let outside = tempfile::TempDir::new().expect("outside target dir should be created");
    let outside_target = outside.path().join("target");
    write_file(&repo.root_path().join(".env"), "TOKEN=1\n");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        &format!(
            "dangerously_allow_targets_outside_worktree = true\n\
             copy = [{{ source = \".env\", target = \"{}\" }}]\n",
            toml_string_path(&outside_target)
        ),
    );

    treeboot()
        .arg("check")
        .env(
            "TREEBOOT_DANGEROUSLY_ALLOW_TARGETS_OUTSIDE_WORKTREE",
            "false",
        )
        .current_dir(repo.worktree_path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("outside worktree"));
}

#[cfg(unix)]
pub(crate) fn check_should_ignore_executable_legacy_script_and_validate_config() {
    let repo = git_worktree();
    let script = repo.worktree_path().join(".treeboot.sh");
    let marker = repo.worktree_path().join("script.out");
    write_executable_script(
        &script,
        &format!("#!/bin/sh\nprintf 'ran\\n' > {}\n", marker.display()),
    );
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        "commands = []\n",
    );

    let json = treeboot()
        .args(["check", "--json"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .get_output()
        .stdout
        .clone();
    let json = parse_json(json, "check");
    assert_json_object_keys(&json["action"], &["kind", "path"]);
    assert_eq!(json["action"]["kind"], "config");
    assert!(json["action"]["path"].is_string());

    assert!(!marker.exists());
}

#[cfg(unix)]
pub(crate) fn check_config_option_should_ignore_legacy_script_and_validate_requested_config() {
    let repo = git_worktree();
    let script = repo.worktree_path().join(".treeboot.sh");
    let marker = repo.worktree_path().join("script.out");
    let config = repo.worktree_path().join("custom.treeboot.toml");
    write_executable_script(
        &script,
        &format!("#!/bin/sh\nprintf 'ran\\n' > {}\n", marker.display()),
    );
    write_file(&config, r#"commands = [{ run = "printf ok" }]"#);

    let json = treeboot()
        .args(["check", "--config", "custom.treeboot.toml", "--json"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .get_output()
        .stdout
        .clone();
    let json = parse_json(json, "check");
    assert_json_object_keys(&json["action"], &["kind", "path"]);
    assert_eq!(json["action"]["kind"], "config");
    assert!(json["action"]["path"].is_string());

    assert!(!marker.exists());
}

pub(crate) fn check_no_init_script_flag_should_be_usage_error() {
    let repo = git_worktree();

    treeboot()
        .args(["check", "--no-init-script"])
        .current_dir(repo.worktree_path())
        .assert()
        .code(2)
        .stderr(predicate::str::is_empty().not());
}

pub(crate) fn check_should_warn_on_zero_match_include_and_stay_ok() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared")).expect("source should be created");
    write_file(&repo.root_path().join("shared/file.txt"), "data\n");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"copy = [{ source = "shared", include = ["docs/**"] }]"#,
    );

    let stdout = treeboot()
        .arg("check")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();

    let warning_index = assert_single_warning_line(&stdout, "check stdout");
    let stdout = String::from_utf8_lossy(&stdout);
    let lines = stdout.lines().collect::<Vec<_>>();
    assert_eq!(
        lines.last(),
        Some(&"treeboot: check ok"),
        "check ok should be the final line:\n{stdout}"
    );
    assert!(
        warning_index < lines.len() - 1,
        "the warning should precede the check ok line:\n{stdout}"
    );
}

pub(crate) fn check_json_should_carry_zero_match_include_warnings() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared")).expect("source should be created");
    write_file(&repo.root_path().join("shared/file.txt"), "data\n");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"copy = [{ source = "shared", include = ["docs/**"] }]"#,
    );

    let json = treeboot()
        .args(["check", "--json"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let json = parse_json(json, "check");

    assert_json_object_keys(&json, &["action", "context", "warnings"]);
    assert_single_warning_string(&json["warnings"]);
}

pub(crate) fn check_should_not_look_behind_a_source_symlink() {
    let repo = git_worktree();
    let outside = tempfile::NamedTempFile::new().expect("outside file should be created");
    std::fs::create_dir_all(repo.root_path().join("shared")).expect("source should be created");
    write_file(&repo.root_path().join("shared/file.txt"), "data\n");
    symlink_file(outside.path(), repo.root_path().join("shared/unsafe"));
    symlink_dir("shared", repo.root_path().join("link"));
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"copy = ["link", { source = "link", target = "filtered", include = ["docs/**"] }]"#,
    );

    let json = treeboot()
        .args(["check", "--json"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let json = parse_json(json, "check");

    assert_eq!(json["warnings"], serde_json::json!([]));
}

pub(crate) fn check_should_reject_include_with_sync_delete() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared")).expect("source should be created");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"sync = [{ source = "shared", include = ["docs/**"], delete = true }]"#,
    );

    treeboot()
        .arg("check")
        .current_dir(repo.worktree_path())
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "`include` cannot be combined with `delete = true`",
        ));
}

pub(crate) fn check_yaml_should_carry_zero_match_include_warnings() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared")).expect("source should be created");
    write_file(&repo.root_path().join("shared/file.txt"), "data\n");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"copy = [{ source = "shared", include = ["docs/**"] }]"#,
    );

    let yaml = treeboot()
        .args(["check", "--yaml"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let yaml: serde_json::Value = yaml_serde::from_slice(&yaml).expect("check YAML should parse");
    assert_single_warning_string(&yaml["warnings"]);
}
