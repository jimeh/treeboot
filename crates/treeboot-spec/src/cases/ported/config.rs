use predicates::prelude::*;
use tempfile::TempDir;

use crate::cases::support::{
    assert_diagnostic_names, assert_json_object_keys, assert_single_warning_line, canonical_path,
    git_repo, git_worktree, parse_json, treeboot, write_file,
};

pub(crate) fn config_command_should_print_normalized_config() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(
        &config,
        r#"
default_ignore = [".DS_Store"]
copy = [{ source = ".env.local", ignore = ["**/vendor/**"] }]
sync = ["shared/config"]
commands = ["mise install"]
"#,
    );

    treeboot()
        .arg("config")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("treeboot: config"))
        .stdout(predicate::str::contains("worktree id:"))
        .stdout(predicate::str::contains("length: 6"))
        .stdout(predicate::str::contains("worktree slug:"))
        .stdout(predicate::str::contains("max_length: 48"))
        .stdout(predicate::str::contains("separator: \"-\""))
        .stdout(predicate::str::contains(concat!(
            "copy .env.local -> .env.local symlinks=preserve ",
            "ignore=[\".DS_Store\",\"**/vendor/**\"]"
        )))
        .stdout(predicate::str::contains(concat!(
            "sync shared/config -> shared/config compare=metadata ",
            "delete=false symlinks=preserve ignore=[\".DS_Store\"]"
        )))
        .stdout(predicate::str::contains("run \"mise install\""));
}

pub(crate) fn config_command_should_show_effective_identity_in_root_checkout() {
    let repo = git_repo();
    write_file(
        &repo.path().join(".treeboot.toml"),
        "worktree_id = { length = 9 }\n\
         worktree_slug = { max_length = 24, separator = \"_\" }\n",
    );
    let env = treeboot()
        .args(["env", "--json"])
        .current_dir(repo.path())
        .output()
        .expect("env command should run");
    assert!(env.status.success(), "env command should succeed");
    let env = parse_json(env.stdout, "root-checkout env");
    let id = env["TREEBOOT_WORKTREE_ID"]
        .as_str()
        .expect("ID should be a string");
    let slug = env["TREEBOOT_WORKTREE_SLUG"]
        .as_str()
        .expect("slug should be a string");
    assert_eq!(id.len(), 9);
    let basename = repo
        .path()
        .file_name()
        .expect("root checkout should have a basename")
        .to_string_lossy()
        .trim_start_matches(|character: char| !character.is_ascii_alphanumeric())
        .to_ascii_lowercase();
    assert!(slug.starts_with(&format!("{basename}_")));
    assert!(slug.ends_with(id));
    assert!(slug.len() <= 24);

    treeboot()
        .arg("config")
        .current_dir(repo.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("worktree id:"))
        .stdout(predicate::str::contains(format!("  value: {id}")))
        .stdout(predicate::str::contains("length: 9"))
        .stdout(predicate::str::contains("worktree slug:"))
        .stdout(predicate::str::contains(format!("  value: {slug}")))
        .stdout(predicate::str::contains("max_length: 24"))
        .stdout(predicate::str::contains("separator: \"_\""));
}

pub(crate) fn config_command_should_reject_incompatible_identity_lengths() {
    let repo = git_worktree();
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        "\nstrict = true\n\n\
         worktree_id = { length = 10 }\n\n\
         worktree_slug = { max_length = 11 }\n",
    );

    treeboot()
        .arg("config")
        .current_dir(repo.worktree_path())
        .assert()
        .failure()
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::contains(
            "worktree_slug.max_length` 11 cannot hold `worktree_id.length` 10",
        ))
        .stderr(predicate::str::contains("max_length must be at least 12"))
        .stderr(predicate::str::contains("line 6, column 1"));
}

pub(crate) fn config_command_should_print_teardown_commands() {
    let repo = git_worktree();
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"teardown_commands = [{ name = "Cleanup", run = "mise run clean" }]"#,
    );

    treeboot()
        .arg("config")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("teardown commands:"))
        .stdout(predicate::str::contains("run \"mise run clean\""));
}

pub(crate) fn config_command_json_should_print_normalized_config() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(&repo.root_path().join(".env"), "TOKEN=1\n");
    std::fs::create_dir_all(repo.root_path().join("shared")).expect("shared dir should be created");
    write_file(&repo.root_path().join("shared/config"), "value\n");
    write_file(
        &config,
        r#"
default_ignore = [".DS_Store"]
copy = [{ source = ".env", target = ".env", required = true, ignore = ["**/vendor/**"] }]
sync = [{ source = "shared", target = ".config/shared", compare = "checksum", delete = true, ignore = ["cache/", "!cache/keep"] }]
commands = [
  { name = "Install packages", run = "mise install", cwd = ".", env = { FOO = "bar" }, allow_failure = true },
  { program = "npm", args = ["install"] },
]
"#,
    );

    let env = treeboot()
        .args(["env", "--json"])
        .current_dir(repo.worktree_path())
        .output()
        .expect("env command should run");
    assert!(env.status.success(), "env command should succeed");
    let env = parse_json(env.stdout, "worktree env");
    let id = env["TREEBOOT_WORKTREE_ID"]
        .as_str()
        .expect("ID should be a string");
    let slug = env["TREEBOOT_WORKTREE_SLUG"]
        .as_str()
        .expect("slug should be a string");
    assert!(!id.is_empty(), "ID should not be empty");
    assert!(slug.ends_with(id));

    let json = treeboot()
        .args(["config", "--format", "json"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .get_output()
        .stdout
        .clone();
    let json = parse_json(json, "config");
    assert_json_object_keys(&json, &["config", "path", "worktree_id", "worktree_slug"]);
    assert!(json["path"].is_string());
    assert_eq!(json["worktree_id"], id);
    assert_eq!(json["worktree_slug"], slug);

    let config = &json["config"];
    assert_json_object_keys(
        config,
        &[
            "commands",
            "dangerously_allow_sources_outside_root",
            "dangerously_allow_targets_outside_worktree",
            "default_ignore",
            "files",
            "strict",
            "teardown_commands",
            "worktree_id",
            "worktree_slug",
        ],
    );
    assert_eq!(config["strict"], false);
    assert_eq!(config["default_ignore"], serde_json::json!([".DS_Store"]));
    assert_eq!(config["dangerously_allow_sources_outside_root"], false);
    assert_eq!(config["dangerously_allow_targets_outside_worktree"], false);
    assert_eq!(config["teardown_commands"], serde_json::json!([]));
    assert_eq!(config["worktree_id"], serde_json::json!({ "length": 6 }));
    assert_eq!(
        config["worktree_slug"],
        serde_json::json!({ "max_length": 48, "separator": "-" })
    );

    let files = config["files"]
        .as_array()
        .expect("files should be an array");
    assert_eq!(files.len(), 2);
    for file in files {
        assert_json_object_keys(
            file,
            &[
                "compare",
                "declaration",
                "delete",
                "include",
                "ignore",
                "ignore_metadata",
                "operation",
                "required",
                "source",
                "source_path",
                "symlinks",
                "target",
                "target_path",
            ],
        );
        assert_json_object_keys(&file["declaration"], &["column", "end", "line", "start"]);
    }
    assert_eq!(files[0]["operation"], "copy");
    assert_eq!(files[0]["source"], ".env");
    assert_eq!(files[0]["target"], ".env");
    assert_eq!(files[0]["required"], true);
    assert_eq!(files[0]["compare"], serde_json::Value::Null);
    assert_eq!(files[0]["delete"], serde_json::Value::Null);
    assert_eq!(files[0]["symlinks"], "preserve");
    assert_eq!(
        files[0]["ignore"],
        serde_json::json!([".DS_Store", "**/vendor/**"])
    );
    assert_eq!(files[0]["ignore_metadata"], serde_json::json!([]));
    assert!(files[0]["source_path"].is_string());
    assert!(files[0]["target_path"].is_string());

    assert_eq!(files[1]["operation"], "sync");
    assert_eq!(files[1]["source"], "shared");
    assert_eq!(files[1]["target"], ".config/shared");
    assert_eq!(files[1]["required"], false);
    assert_eq!(files[1]["compare"], "checksum");
    assert_eq!(files[1]["delete"], true);
    assert_eq!(files[1]["symlinks"], "preserve");
    assert_eq!(
        files[1]["ignore"],
        serde_json::json!([".DS_Store", "cache/", "!cache/keep"])
    );
    assert_eq!(files[1]["ignore_metadata"], serde_json::json!([]));

    let commands = config["commands"]
        .as_array()
        .expect("commands should be an array");
    assert_eq!(commands.len(), 2);
    for command in commands {
        assert_json_object_keys(
            command,
            &[
                "allow_failure",
                "command",
                "cwd",
                "cwd_path",
                "declaration",
                "env",
                "name",
            ],
        );
        assert_json_object_keys(&command["declaration"], &["column", "end", "line", "start"]);
    }
    assert_eq!(commands[0]["name"], "Install packages");
    assert_json_object_keys(&commands[0]["command"], &["kind", "run"]);
    assert_eq!(commands[0]["command"]["kind"], "shell");
    assert_eq!(commands[0]["command"]["run"], "mise install");
    assert_eq!(commands[0]["cwd"], ".");
    assert!(commands[0]["cwd_path"].is_string());
    assert_eq!(commands[0]["env"]["FOO"], "bar");
    assert_eq!(commands[0]["allow_failure"], true);

    assert_eq!(commands[1]["name"], serde_json::Value::Null);
    assert_json_object_keys(&commands[1]["command"], &["args", "kind", "program"]);
    assert_eq!(commands[1]["command"]["kind"], "direct");
    assert_eq!(commands[1]["command"]["program"], "npm");
    assert_eq!(commands[1]["command"]["args"][0], "install");
    assert_eq!(commands[1]["cwd"], serde_json::Value::Null);
    assert_eq!(commands[1]["cwd_path"], serde_json::Value::Null);
    assert_eq!(
        commands[1]["env"],
        serde_json::Value::Object(serde_json::Map::new())
    );
    assert_eq!(commands[1]["allow_failure"], false);
}

pub(crate) fn config_command_json_shortcut_should_print_normalized_config() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(&config, "commands = [\"mise install\"]\n");

    treeboot()
        .args(["config", "--json"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("\"commands\""))
        .stdout(predicate::str::contains("\"run\": \"mise install\""));
}

pub(crate) fn config_command_yaml_should_print_normalized_config() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(&config, "commands = [\"mise install\"]\n");
    let env = treeboot()
        .args(["env", "--json"])
        .current_dir(repo.worktree_path())
        .output()
        .expect("env command should run");
    assert!(env.status.success(), "env command should succeed");
    let env = parse_json(env.stdout, "worktree env");
    let id = env["TREEBOOT_WORKTREE_ID"]
        .as_str()
        .expect("ID should be a string");
    let slug = env["TREEBOOT_WORKTREE_SLUG"]
        .as_str()
        .expect("slug should be a string");
    assert!(!id.is_empty(), "ID should not be empty");

    // Compare parsed values: YAML quotes string scalars that would otherwise
    // resolve to another type, such as an all-digit worktree ID.
    let yaml = treeboot()
        .args(["config", "--format", "yaml"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let yaml: serde_json::Value = yaml_serde::from_slice(&yaml).expect("config YAML should parse");
    assert_eq!(yaml["worktree_id"], id);
    assert_eq!(yaml["worktree_slug"], slug);
    assert_eq!(
        yaml["config"]["commands"][0]["command"]["run"],
        "mise install"
    );
}

pub(crate) fn config_command_yaml_shortcut_should_print_normalized_config() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(&config, "commands = [\"mise install\"]\n");

    let yaml = treeboot()
        .args(["config", "--yaml"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let yaml: serde_json::Value = yaml_serde::from_slice(&yaml).expect("config YAML should parse");
    assert_eq!(
        yaml["config"]["commands"][0]["command"]["run"],
        "mise install"
    );
}

pub(crate) fn config_command_text_format_should_print_normalized_config() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(&config, "commands = [\"mise install\"]\n");

    treeboot()
        .args(["config", "--format", "text"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("treeboot: config"))
        .stdout(predicate::str::contains("run \"mise install\""));
}

pub(crate) fn config_command_output_shortcuts_should_conflict_with_each_other() {
    let repo = git_worktree();

    treeboot()
        .args(["config", "--json", "--yaml"])
        .current_dir(repo.worktree_path())
        .assert()
        .code(2)
        .stderr(predicate::str::is_empty().not());
}

pub(crate) fn config_command_json_should_conflict_with_format() {
    let repo = git_worktree();

    treeboot()
        .args(["config", "--json", "--format", "json"])
        .current_dir(repo.worktree_path())
        .assert()
        .code(2)
        .stderr(predicate::str::is_empty().not());
}

pub(crate) fn config_command_yaml_should_conflict_with_format() {
    let repo = git_worktree();

    treeboot()
        .args(["config", "--yaml", "--format", "yaml"])
        .current_dir(repo.worktree_path())
        .assert()
        .code(2)
        .stderr(predicate::str::is_empty().not());
}

pub(crate) fn config_command_missing_config_should_exit_with_runtime_failure() {
    let repo = git_worktree();

    treeboot()
        .arg("config")
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("treeboot: no config detected"));
}

pub(crate) fn config_command_config_option_should_use_requested_file() {
    let repo = git_worktree();
    let default_config = repo.worktree_path().join(".treeboot.toml");
    let requested_config = repo.worktree_path().join("custom.treeboot.toml");
    write_file(&default_config, "commands = [\"default\"]\n");
    write_file(
        &requested_config,
        "commands = [{ program = \"npm\", args = [\"install\"] }]\n",
    );

    treeboot()
        .args(["config", "-c", "custom.treeboot.toml"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("custom.treeboot.toml"))
        .stdout(predicate::str::contains("exec npm install"))
        .stdout(predicate::str::contains("default").not());
}

pub(crate) fn config_command_should_print_file_and_command_options() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    let shared_dir = repo.root_path().join("shared");
    std::fs::create_dir_all(&shared_dir).expect("shared dir should be created");
    std::fs::write(repo.root_path().join(".env.required"), "TOKEN=1\n")
        .expect("required source should be written");
    std::fs::write(shared_dir.join("tool"), "tool\n").expect("symlink source should be written");
    std::fs::create_dir_all(repo.worktree_path().join("app"))
        .expect("command cwd should be created");
    write_file(
        &config,
        r#"
copy = [{ source = ".env.required", required = true, ignore_metadata = ["ownership"] }]
symlink = ["shared/tool"]
commands = [{
  program = "npm",
  args = ["install"],
  cwd = "app",
  allow_failure = true,
  env = { NODE_ENV = "development" },
}]
"#,
    );

    treeboot()
        .arg("config")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains(concat!(
            "copy .env.required -> .env.required required=true ",
            "symlinks=preserve ignore_metadata=[owner,group]"
        )))
        .stdout(predicate::str::contains(
            "symlink shared/tool -> shared/tool",
        ))
        .stdout(predicate::str::contains(concat!(
            "exec npm install allow_failure=true cwd=app ",
            "env={NODE_ENV=\"development\"}"
        )));
}

pub(crate) fn config_command_should_reject_async_command_field() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(
        &config,
        r#"
commands = [{ run = "npm install", async = true }]
"#,
    );

    treeboot()
        .arg("config")
        .current_dir(repo.worktree_path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("unknown field"));
}

pub(crate) fn config_command_should_reject_args_with_shell_run() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(
        &config,
        r#"commands = [{ run = "npm install", args = ["--silent"] }]"#,
    );

    treeboot()
        .arg("config")
        .current_dir(repo.worktree_path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("invalid config"))
        .stderr(predicate::str::contains("`args` requires `program`"));
}

pub(crate) fn config_command_should_reject_missing_operation_in_mixed_file_entry() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(&config, r#"files = [{ source = ".env" }]"#);

    treeboot()
        .arg("config")
        .current_dir(repo.worktree_path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("invalid config"))
        .stderr(predicate::str::contains("missing required `operation`"));
}

pub(crate) fn config_command_root_option_should_resolve_json_source_paths() {
    let repo = git_worktree();
    let root = TempDir::new().expect("root tempdir should be created");
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(&config, "copy = [\"shared/.env\"]\n");

    let root_path = canonical_path(root.path());
    let source_path = root_path.join("shared").join(".env").display().to_string();

    let json = treeboot()
        .args(["config", "-r"])
        .arg(root.path())
        .arg("-J")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let json = parse_json(json, "config");

    assert_eq!(
        json["config"]["files"][0]["source_path"],
        serde_json::json!(source_path)
    );
}

pub(crate) fn config_command_invalid_config_should_exit_with_config_error() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(
        &config,
        "commands = [{ run = \"npm\", program = \"npm\" }]\n",
    );

    treeboot()
        .arg("config")
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("invalid config"))
        .stderr(predicate::str::contains("mutually exclusive"));
}

pub(crate) fn config_command_should_reject_ignore_metadata_on_symlink() {
    let repo = git_worktree();
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(
        &config,
        r#"symlink = [{ source = "shared/tool", ignore_metadata = ["ownership"] }]"#,
    );

    treeboot()
        .arg("config")
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("invalid config"))
        .stderr(predicate::str::contains(
            "`ignore_metadata` is only valid for copy and sync",
        ));
}

pub(crate) fn config_command_should_warn_when_run_validation_would_fail() {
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
        .arg("config")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("treeboot: config"))
        .stderr(predicate::str::contains("treeboot: warning"))
        .stderr(predicate::str::contains("duplicate configured target"));
}

pub(crate) fn config_command_should_warn_when_teardown_validation_would_fail() {
    let repo = git_worktree();
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"teardown_commands = [{ run = "echo teardown", cwd = ".." }]"#,
    );

    let stderr = treeboot()
        .arg("config")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::contains(
            "command cwd resolves outside worktree",
        ))
        .get_output()
        .stderr
        .clone();
    // The spec requires a phase-labelled warning but does not fix its wording.
    let index = assert_single_warning_line(&stderr, "config stderr");
    let stderr = String::from_utf8_lossy(&stderr);
    let warning = stderr.lines().nth(index).unwrap_or_default();
    assert!(
        warning.contains("teardown"),
        "the warning should name the teardown phase: {warning}"
    );
}

pub(crate) fn config_command_json_should_warn_when_run_validation_would_fail() {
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
        .args(["config", "--format", "json"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("\"config\""))
        .stdout(predicate::str::contains("\"files\""))
        .stderr(predicate::str::contains("treeboot: warning"))
        .stderr(predicate::str::contains("duplicate configured target"));
}

pub(crate) fn config_command_json_should_warn_for_invalid_default_ignore() {
    let repo = git_worktree();
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        "default_ignore = ['***/b']\n",
    );

    let assert = treeboot()
        .args(["config", "--json"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::contains("treeboot: warning:"))
        .stderr(predicate::str::contains("***/b"));
    let output = assert.get_output();
    assert_diagnostic_names(
        &String::from_utf8_lossy(&output.stderr),
        &[repo.root_path(), repo.worktree_path()],
        &["bootstrap", "default_ignore"],
    );

    let json = parse_json(output.stdout.clone(), "config");
    assert_eq!(
        json["config"]["default_ignore"],
        serde_json::json!(["***/b"])
    );
}

pub(crate) fn config_command_should_warn_when_config_strict_would_fail() {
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
        .arg("config")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("treeboot: config"))
        .stderr(predicate::str::contains("treeboot: warning"))
        .stderr(predicate::str::contains("cannot be used with sync"));
}

pub(crate) fn config_command_should_warn_when_env_strict_would_fail() {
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
        .arg("config")
        .env("TREEBOOT_STRICT", "true")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("treeboot: config"))
        .stderr(predicate::str::contains("treeboot: warning"))
        .stderr(predicate::str::contains("cannot be used with sync"));
}

pub(crate) fn config_command_should_print_include_and_warn_on_zero_match() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared")).expect("source should be created");
    write_file(&repo.root_path().join("shared/file.txt"), "data\n");
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(
        &config,
        r#"copy = [{ source = "shared", include = ["docs/**"] }]"#,
    );

    let stderr = treeboot()
        .arg("config")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains(r#"include=["docs/**"]"#))
        .get_output()
        .stderr
        .clone();
    assert_single_warning_line(&stderr, "config stderr");
}

pub(crate) fn config_command_json_should_stay_parseable_with_include_warnings() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared")).expect("source should be created");
    write_file(&repo.root_path().join("shared/file.txt"), "data\n");
    let config = repo.worktree_path().join(".treeboot.toml");
    write_file(
        &config,
        r#"copy = [{ source = "shared", include = ["docs/**"] }]"#,
    );

    let assert = treeboot()
        .args(["config", "--json"])
        .current_dir(repo.worktree_path())
        .assert()
        .success();
    let output = assert.get_output();
    assert_single_warning_line(&output.stderr, "config stderr");
    let json = parse_json(output.stdout.clone(), "config");

    assert_json_object_keys(&json, &["config", "path", "worktree_id", "worktree_slug"]);
    assert_eq!(json["config"]["files"][0]["include"][0], "docs/**");
}

pub(crate) fn config_command_json_should_keep_brace_patterns_unexpanded() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared")).expect("source should be created");
    write_file(&repo.root_path().join("shared/app.js"), "js\n");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"
default_ignore = ["*.{log,tmp}"]
copy = [{ source = "shared", ignore = ["{a,b}/"], include = ["*.{js,ts}"] }]
"#,
    );

    let output = treeboot()
        .args(["config", "--json"])
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .get_output()
        .stdout
        .clone();
    let json = parse_json(output, "config");

    assert_eq!(
        json["config"]["default_ignore"],
        serde_json::json!(["*.{log,tmp}"])
    );
    assert_eq!(
        json["config"]["files"][0]["ignore"],
        serde_json::json!(["*.{log,tmp}", "{a,b}/"])
    );
    assert_eq!(
        json["config"]["files"][0]["include"],
        serde_json::json!(["*.{js,ts}"])
    );
}
