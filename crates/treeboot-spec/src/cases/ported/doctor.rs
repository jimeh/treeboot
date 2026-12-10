use predicates::prelude::*;

use crate::cases::support::{
    assert_context_shape, assert_diagnostic_names, assert_json_object_keys, git_repo, git_worktree,
    parse_json, treeboot, write_file,
};

#[cfg(unix)]
use crate::cases::support::write_executable_script;

pub(crate) fn assert_doctor_report_shape(json: &serde_json::Value) {
    assert_json_object_keys(json, &["context", "diagnostics", "fatal"]);
    assert!(json["fatal"].is_boolean());

    if !json["context"].is_null() {
        assert_context_shape(&json["context"]);
    }

    let diagnostics = json["diagnostics"]
        .as_array()
        .expect("diagnostics should be an array");
    assert!(!diagnostics.is_empty());

    for diagnostic in diagnostics {
        assert_json_object_keys(diagnostic, &["message", "name", "status"]);
        assert!(diagnostic["name"].is_string());
        assert!(
            diagnostic["message"]
                .as_str()
                .is_some_and(|message| !message.trim().is_empty()),
            "diagnostic message should be a non-empty string"
        );
        assert!(
            matches!(
                diagnostic["status"].as_str(),
                Some("ok" | "warning" | "error")
            ),
            "diagnostic status should be ok, warning, or error"
        );
    }
}

pub(crate) fn has_diagnostic(
    json: &serde_json::Value,
    name: &str,
    status: &str,
    message: &str,
) -> bool {
    json["diagnostics"]
        .as_array()
        .expect("diagnostics should be an array")
        .iter()
        .any(|diagnostic| {
            diagnostic["name"] == name
                && diagnostic["status"] == status
                && diagnostic["message"]
                    .as_str()
                    .is_some_and(|actual| actual.contains(message))
        })
}

/// Asserts that a doctor text report names every diagnostic in a structured
/// report for the same state. The spec fixes diagnostic names but not the text
/// layout or message wording.
fn assert_text_names_diagnostics(text: &[u8], report: &serde_json::Value) {
    let text = std::str::from_utf8(text).expect("doctor text should be UTF-8");
    for diagnostic in report["diagnostics"]
        .as_array()
        .expect("diagnostics should be an array")
    {
        let name = diagnostic["name"]
            .as_str()
            .expect("diagnostic name should be a string");
        assert!(
            text.contains(name),
            "doctor text should name the {name} diagnostic:\n{text}"
        );
    }
}

pub(crate) fn doctor_should_report_diagnostics_as_text_json_and_yaml() {
    let repo = git_worktree();

    let text = treeboot()
        .arg("doctor")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .get_output()
        .stdout
        .clone();

    let json = treeboot()
        .args(["doctor", "--json"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .get_output()
        .stdout
        .clone();
    let json = parse_json(json, "doctor");
    assert_doctor_report_shape(&json);
    assert_eq!(json["fatal"], false);
    assert_text_names_diagnostics(&text, &json);

    let yaml = treeboot()
        .args(["doctor", "--format", "yaml"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .get_output()
        .stdout
        .clone();
    let yaml: serde_json::Value = yaml_serde::from_slice(&yaml).expect("doctor YAML should parse");
    assert_doctor_report_shape(&yaml);
    // Diagnostic messages are free-form, so compare only the values the spec
    // fixes across the two invocations.
    assert_eq!(yaml["context"], json["context"]);
    assert_eq!(yaml["fatal"], json["fatal"]);
    assert_eq!(diagnostic_statuses(&yaml), diagnostic_statuses(&json));
}

fn diagnostic_statuses(
    report: &serde_json::Value,
) -> Vec<(&serde_json::Value, &serde_json::Value)> {
    report["diagnostics"]
        .as_array()
        .expect("diagnostics should be an array")
        .iter()
        .map(|diagnostic| (&diagnostic["name"], &diagnostic["status"]))
        .collect()
}

pub(crate) fn doctor_strict_should_treat_missing_config_as_fatal() {
    let repo = git_worktree();

    let json = treeboot()
        .args(["doctor", "--strict", "--json"])
        .current_dir(repo.worktree_path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("doctor found fatal issues"))
        .get_output()
        .stdout
        .clone();

    let json = parse_json(json, "doctor");
    assert_doctor_report_shape(&json);
    assert_eq!(json["fatal"], true);
    assert!(has_diagnostic(
        &json,
        "config",
        "error",
        "no config detected under strict mode"
    ));
}

pub(crate) fn doctor_should_apply_environment_strict_to_missing_config() {
    let repo = git_worktree();

    let json = treeboot()
        .args(["doctor", "--json"])
        .env("TREEBOOT_STRICT", "true")
        .current_dir(repo.worktree_path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("doctor found fatal issues"))
        .get_output()
        .stdout
        .clone();

    let json = parse_json(json, "doctor");
    assert_doctor_report_shape(&json);
    assert_eq!(json["fatal"], true);
    assert!(has_diagnostic(
        &json,
        "config",
        "error",
        "no config detected under strict mode"
    ));
}

pub(crate) fn doctor_strict_should_report_root_checkout_as_fatal_diagnostic() {
    let repo = git_repo();

    let json = treeboot()
        .args(["doctor", "--strict", "--json"])
        .current_dir(repo.path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("doctor found fatal issues"))
        .get_output()
        .stdout
        .clone();

    let json = parse_json(json, "doctor");
    assert_doctor_report_shape(&json);
    assert_eq!(json["fatal"], true);
    assert!(has_diagnostic(
        &json,
        "root_worktree",
        "error",
        "root checkout is not a worktree under strict mode"
    ));
}

pub(crate) fn doctor_should_apply_environment_strict_to_root_checkout() {
    let repo = git_repo();

    let json = treeboot()
        .args(["doctor", "--json"])
        .env("TREEBOOT_STRICT", "true")
        .current_dir(repo.path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("doctor found fatal issues"))
        .get_output()
        .stdout
        .clone();

    let json = parse_json(json, "doctor");
    assert_doctor_report_shape(&json);
    assert_eq!(json["fatal"], true);
    assert!(has_diagnostic(
        &json,
        "root_worktree",
        "error",
        "root checkout is not a worktree under strict mode"
    ));
}

pub(crate) fn doctor_strict_should_validate_config_with_strict_policy() {
    let repo = git_worktree();
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"sync = ["shared"]"#,
    );

    let json = treeboot()
        .args(["doctor", "--strict", "--json"])
        .current_dir(repo.worktree_path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("doctor found fatal issues"))
        .get_output()
        .stdout
        .clone();

    let json = parse_json(json, "doctor");
    assert_doctor_report_shape(&json);
    assert_eq!(json["fatal"], true);
    assert!(has_diagnostic(
        &json,
        "config_validation",
        "error",
        "strict mode cannot be used with sync"
    ));
}

pub(crate) fn doctor_strict_should_report_missing_requested_config() {
    let repo = git_worktree();

    let json = treeboot()
        .args([
            "doctor",
            "--strict",
            "--config",
            "missing.treeboot.toml",
            "--json",
        ])
        .current_dir(repo.worktree_path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("doctor found fatal issues"))
        .get_output()
        .stdout
        .clone();

    let json = parse_json(json, "doctor");
    assert_doctor_report_shape(&json);
    assert_eq!(json["fatal"], true);
    assert!(has_diagnostic(
        &json,
        "config",
        "error",
        "config file not found"
    ));
}

pub(crate) fn doctor_should_apply_environment_strict_to_config_validation() {
    let repo = git_worktree();
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"sync = ["shared"]"#,
    );

    let json = treeboot()
        .args(["doctor", "--json"])
        .env("TREEBOOT_STRICT", "true")
        .current_dir(repo.worktree_path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("doctor found fatal issues"))
        .get_output()
        .stdout
        .clone();

    let json = parse_json(json, "doctor");
    assert_doctor_report_shape(&json);
    assert_eq!(json["fatal"], true);
    assert!(has_diagnostic(
        &json,
        "config_validation",
        "error",
        "strict mode cannot be used with sync"
    ));
}

pub(crate) fn doctor_should_report_invalid_default_ignore_as_bootstrap_failure() {
    let repo = git_worktree();
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        "default_ignore = ['***/b']\n",
    );

    let json = treeboot()
        .args(["doctor", "--json"])
        .current_dir(repo.worktree_path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("doctor found fatal issues"))
        .get_output()
        .stdout
        .clone();

    let json = parse_json(json, "doctor");
    assert_doctor_report_shape(&json);
    assert_eq!(json["fatal"], true);
    assert!(has_diagnostic(&json, "config_validation", "error", "***/b"));
    let message = json["diagnostics"]
        .as_array()
        .expect("diagnostics should be an array")
        .iter()
        .find(|diagnostic| {
            diagnostic["name"] == "config_validation" && diagnostic["status"] == "error"
        })
        .and_then(|diagnostic| diagnostic["message"].as_str())
        .expect("config validation should report an error message");
    assert_diagnostic_names(
        message,
        &[repo.root_path(), repo.worktree_path()],
        &["default_ignore"],
    );
    assert!(has_diagnostic(&json, "teardown_validation", "ok", ""));
}

pub(crate) fn doctor_should_report_teardown_validation_errors_separately() {
    let repo = git_worktree();
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"teardown_commands = [{ run = "echo teardown", cwd = ".." }]"#,
    );

    let json = treeboot()
        .args(["doctor", "--json"])
        .current_dir(repo.worktree_path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("doctor found fatal issues"))
        .get_output()
        .stdout
        .clone();

    let json = parse_json(json, "doctor");
    assert!(has_diagnostic(&json, "config", "ok", "config is valid:"));
    assert!(has_diagnostic(
        &json,
        "teardown_validation",
        "error",
        "command cwd resolves outside worktree"
    ));
}

pub(crate) fn doctor_should_support_text_format_and_yaml_shortcut() {
    let repo = git_worktree();

    let text = treeboot()
        .args(["doctor", "--format", "text"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .get_output()
        .stdout
        .clone();

    let yaml = treeboot()
        .args(["doctor", "--yaml"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .get_output()
        .stdout
        .clone();
    let yaml: serde_json::Value = yaml_serde::from_slice(&yaml).expect("doctor YAML should parse");
    assert_doctor_report_shape(&yaml);
    assert_text_names_diagnostics(&text, &yaml);
}

pub(crate) fn doctor_should_warn_when_default_branch_is_unknown() {
    let repo = git_repo();

    let json = treeboot()
        .args(["doctor", "--json"])
        .current_dir(repo.path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .get_output()
        .stdout
        .clone();

    let json = parse_json(json, "doctor");
    assert_doctor_report_shape(&json);
    assert_eq!(json["fatal"], false);
    assert_eq!(json["context"]["default_branch"], "");
    assert!(
        json["diagnostics"]
            .as_array()
            .expect("diagnostics should be an array")
            .iter()
            .any(|diagnostic| {
                diagnostic["name"] == "default_branch" && diagnostic["status"] == "warning"
            })
    );

    let text = treeboot()
        .arg("doctor")
        .current_dir(repo.path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .get_output()
        .stdout
        .clone();
    assert_text_names_diagnostics(&text, &json);
}

pub(crate) fn doctor_should_exit_nonzero_for_invalid_config_after_printing_report() {
    let repo = git_worktree();
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        "invalid toml = [\n",
    );

    let json = treeboot()
        .args(["doctor", "--json"])
        .current_dir(repo.worktree_path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("doctor found fatal issues"))
        .get_output()
        .stdout
        .clone();
    let json = parse_json(json, "doctor");
    assert_doctor_report_shape(&json);
    assert_eq!(json["fatal"], true);
    assert!(
        json["diagnostics"]
            .as_array()
            .expect("diagnostics should be an array")
            .iter()
            .any(|diagnostic| diagnostic["name"] == "config")
    );
}

pub(crate) fn doctor_text_should_report_fatal_config_diagnostics() {
    let repo = git_worktree();
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        "invalid toml = [\n",
    );

    let text = treeboot()
        .arg("doctor")
        .current_dir(repo.worktree_path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("doctor found fatal issues"))
        .get_output()
        .stdout
        .clone();

    let json = treeboot()
        .args(["doctor", "--json"])
        .current_dir(repo.worktree_path())
        .assert()
        .failure()
        .get_output()
        .stdout
        .clone();
    let json = parse_json(json, "doctor");
    assert_eq!(json["fatal"], true);
    assert_text_names_diagnostics(&text, &json);
}

pub(crate) fn doctor_should_report_invalid_env_override_as_fatal() {
    let repo = git_worktree();

    let json = treeboot()
        .args(["doctor", "--json"])
        .env("TREEBOOT_STRICT", "not-a-bool")
        .current_dir(repo.worktree_path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("doctor found fatal issues"))
        .get_output()
        .stdout
        .clone();
    let json = parse_json(json, "doctor");
    assert_doctor_report_shape(&json);
    assert_eq!(json["fatal"], true);
    assert_eq!(json["context"], serde_json::Value::Null);
    assert_eq!(json["diagnostics"][0]["name"], "environment_options");
}

pub(crate) fn doctor_output_shortcuts_should_conflict_with_format() {
    let repo = git_worktree();

    treeboot()
        .args(["doctor", "--json", "--format", "yaml"])
        .current_dir(repo.worktree_path())
        .assert()
        .code(2)
        .stderr(predicate::str::is_empty().not());

    treeboot()
        .args(["doctor", "--json", "--yaml"])
        .current_dir(repo.worktree_path())
        .assert()
        .code(2)
        .stderr(predicate::str::is_empty().not());
}

pub(crate) fn doctor_should_fail_outside_git_worktree() {
    let dir = tempfile::TempDir::new().expect("tempdir should be created");

    let json = treeboot()
        .args(["doctor", "--json"])
        .current_dir(dir.path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("doctor found fatal issues"))
        .get_output()
        .stdout
        .clone();
    let json = parse_json(json, "doctor");
    assert_doctor_report_shape(&json);
    assert_eq!(json["fatal"], true);
    assert_eq!(json["context"], serde_json::Value::Null);
}

#[cfg(unix)]
pub(crate) fn doctor_should_ignore_legacy_script_and_omit_script_diagnostic() {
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
        .args(["doctor", "--json"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .get_output()
        .stdout
        .clone();
    let json = parse_json(json, "doctor");
    let has_init_script_diagnostic = json["diagnostics"]
        .as_array()
        .expect("diagnostics should be an array")
        .iter()
        .any(|diagnostic| diagnostic["name"] == "init_script");

    assert!(!marker.exists());
    assert!(!has_init_script_diagnostic);
}

#[cfg(unix)]
pub(crate) fn doctor_strict_should_fail_for_legacy_script_only_repo() {
    let repo = git_worktree();
    let script = repo.worktree_path().join(".treeboot.sh");
    write_executable_script(&script, "#!/bin/sh\n");

    let json = treeboot()
        .args(["doctor", "--strict", "--json"])
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("doctor found fatal issues"))
        .get_output()
        .stdout
        .clone();

    let json = parse_json(json, "doctor");
    assert_doctor_report_shape(&json);
    assert_eq!(json["fatal"], true);
    assert!(has_diagnostic(
        &json,
        "config",
        "error",
        "no config detected under strict mode"
    ));
}

pub(crate) fn doctor_no_init_script_flag_should_be_usage_error() {
    let repo = git_worktree();

    treeboot()
        .args(["doctor", "--no-init-script"])
        .current_dir(repo.worktree_path())
        .assert()
        .code(2)
        .stderr(predicate::str::is_empty().not());
}

#[cfg(unix)]
pub(crate) fn doctor_config_option_should_ignore_legacy_script_and_validate_requested_config() {
    let repo = git_worktree();
    let script = repo.worktree_path().join(".treeboot.sh");
    let marker = repo.worktree_path().join("script.out");
    let config = repo.worktree_path().join("custom.treeboot.toml");
    write_executable_script(
        &script,
        &format!("#!/bin/sh\nprintf 'ran\\n' > {}\n", marker.display()),
    );
    write_file(&config, r#"commands = [{ run = "printf ok" }]"#);

    treeboot()
        .args(["doctor", "--config", "custom.treeboot.toml"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .stdout(predicate::function(|stdout: &str| {
            stdout.lines().any(|line| {
                line.split_once("config is valid:")
                    .is_some_and(|(_, path)| path.contains("custom.treeboot.toml"))
            })
        }));

    assert!(!marker.exists());
}
