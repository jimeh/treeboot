use predicates::prelude::*;
use std::path::PathBuf;
use std::time::Duration;
use tempfile::TempDir;

#[cfg(unix)]
use super::support::symlink_file;
use super::support::{git_worktree, host_process, runner_capabilities, skip, treeboot, write_file};
use crate::case::{CaseDefinition, CaseMetadata};

const SYMLINK_SPEC: &[&str] = &["#symlinks-inside-copy-and-sync"];
const MANUAL_DIAGNOSTIC_SPEC: &[&str] = &["#operator-experience-output-and-exit-codes"];
const TEARDOWN_SPEC: &[&str] = &["#treeboot-teardown"];
const COMPLETION_SPEC: &[&str] = &["#manual-operation-source-completion"];
const CLI_SPEC: &[&str] = &["#cli-surface-subcommands-and-one-default-path"];
const SCHEMA_SPEC: &[&str] = &["#treeboot-schema"];
const VERSION_SPEC: &[&str] = &["#treeboot-version"];
const WORKTREE_SPEC: &[&str] = &["#treeboot-worktree"];

/// Minimum timeout for the PowerShell preflight, which runs no candidate code.
/// The first launch of PowerShell on a fresh host is slow: on fresh GitHub ARM
/// Linux runners, it took 2 to 5 seconds and later launches under 0.5 seconds,
/// even after dropping the page cache, and the whole completion case including
/// this preflight took up to about 10 seconds. Paying that cost in the
/// preflight keeps it out of the completion invocation, which runs the
/// candidate and keeps the suite timeout.
const POWERSHELL_PREFLIGHT_TIMEOUT: Duration = Duration::from_secs(60);

/// Checks that PowerShell supports native argument completers, then warms the
/// code the installed completion script uses: a native completer that calls
/// `Invoke-Expression`, a native command, and `Remove-Item`. Loading that code
/// on a cold host took seconds beyond the first launch itself.
const POWERSHELL_PREFLIGHT: &str = concat!(
    "if (-not (Get-Command Register-ArgumentCompleter -ErrorAction SilentlyContinue)) { exit 1 }; ",
    "try { ",
    "Register-ArgumentCompleter -Native -CommandName treeboot-spec-warmup -ScriptBlock { ",
    "$env:TREEBOOT_SPEC_WARMUP = 'powershell'; ",
    "$results = Invoke-Expression '& git --version'; ",
    "Remove-Item Env:\\TREEBOOT_SPEC_WARMUP; ",
    "$results | ForEach-Object { [System.Management.Automation.CompletionResult]::new($_, $_, 'ParameterValue', $_) } ",
    "}; ",
    "$line = 'treeboot-spec-warmup x'; ",
    "$null = [System.Management.Automation.CommandCompletion]::CompleteInput($line, $line.Length, $null) ",
    "} catch { }; ",
    "exit 0",
);

pub(crate) const DEFINITIONS: &[CaseDefinition] = &[
    CaseDefinition::new(
        CaseMetadata::exact(
            "closure.exact.cli.version-flags-declare-suite-spec",
            CLI_SPEC,
        ),
        super::ported::cli::version_flags_should_declare_suite_spec,
    ),
    CaseDefinition::new(
        CaseMetadata::exact(
            "closure.exact.schema.stdout-matches-canonical-bytes",
            SCHEMA_SPEC,
        ),
        super::ported::schema::schema_stdout_should_match_canonical_bytes,
    ),
    CaseDefinition::new(
        CaseMetadata::exact(
            "closure.exact.schema.short-output-matches-canonical-bytes",
            SCHEMA_SPEC,
        ),
        super::ported::schema::schema_short_output_should_match_canonical_bytes,
    ),
    CaseDefinition::new(
        CaseMetadata::exact(
            "closure.exact.version.text-declares-suite-spec",
            VERSION_SPEC,
        ),
        super::ported::version::version_text_should_declare_suite_spec,
    ),
    CaseDefinition::new(
        CaseMetadata::exact(
            "closure.exact.version.formats-declare-suite-spec",
            VERSION_SPEC,
        ),
        super::ported::version::version_formats_should_declare_suite_spec,
    ),
    CaseDefinition::new(
        CaseMetadata::exact(
            "closure.exact.worktree.version-flags-declare-suite-spec",
            WORKTREE_SPEC,
        ),
        super::ported::worktree::worktree_version_flags_should_declare_suite_spec,
    ),
    #[cfg(unix)]
    CaseDefinition::new(
        CaseMetadata::closure(
            "closure.copy.reject-top-level-dangling-source-symlink",
            SYMLINK_SPEC,
        ),
        reject_top_level_dangling_source_symlink,
    ),
    #[cfg(not(unix))]
    CaseDefinition::skipped(
        CaseMetadata::closure(
            "closure.copy.reject-top-level-dangling-source-symlink",
            SYMLINK_SPEC,
        ),
        "requires a Unix host with unprivileged symbolic-link creation",
    ),
    #[cfg(unix)]
    CaseDefinition::new(
        CaseMetadata::closure(
            "closure.copy.reject-nested-dangling-source-symlink",
            SYMLINK_SPEC,
        ),
        reject_nested_dangling_source_symlink,
    ),
    #[cfg(not(unix))]
    CaseDefinition::skipped(
        CaseMetadata::closure(
            "closure.copy.reject-nested-dangling-source-symlink",
            SYMLINK_SPEC,
        ),
        "requires a Unix host with unprivileged symbolic-link creation",
    ),
    #[cfg(unix)]
    CaseDefinition::new(
        CaseMetadata::closure(
            "closure.copy.ignore-bypasses-unsafe-source-symlink",
            SYMLINK_SPEC,
        ),
        ignore_bypasses_unsafe_source_symlink,
    ),
    #[cfg(not(unix))]
    CaseDefinition::skipped(
        CaseMetadata::closure(
            "closure.copy.ignore-bypasses-unsafe-source-symlink",
            SYMLINK_SPEC,
        ),
        "requires a Unix host with unprivileged symbolic-link creation",
    ),
    #[cfg(unix)]
    CaseDefinition::new(
        CaseMetadata::closure(
            "closure.copy.include-bypasses-unsafe-source-symlink",
            SYMLINK_SPEC,
        ),
        include_bypasses_unsafe_source_symlink,
    ),
    #[cfg(not(unix))]
    CaseDefinition::skipped(
        CaseMetadata::closure(
            "closure.copy.include-bypasses-unsafe-source-symlink",
            SYMLINK_SPEC,
        ),
        "requires a Unix host with unprivileged symbolic-link creation",
    ),
    CaseDefinition::new(
        CaseMetadata::closure(
            "closure.manual.command-wide-input-diagnostic",
            MANUAL_DIAGNOSTIC_SPEC,
        ),
        command_wide_input_diagnostic,
    ),
    CaseDefinition::new(
        CaseMetadata::closure(
            "closure.manual.normalized-mapping-diagnostic",
            MANUAL_DIAGNOSTIC_SPEC,
        ),
        normalized_mapping_diagnostic,
    ),
    CaseDefinition::new(
        CaseMetadata::closure(
            "closure.manual.post-normalization-path-conflict-diagnostic",
            MANUAL_DIAGNOSTIC_SPEC,
        ),
        post_normalization_path_conflict_diagnostic,
    ),
    #[cfg(unix)]
    CaseDefinition::new(
        CaseMetadata::closure(
            "closure.manual.recursive-source-diagnostic",
            MANUAL_DIAGNOSTIC_SPEC,
        ),
        recursive_source_diagnostic,
    ),
    #[cfg(not(unix))]
    CaseDefinition::skipped(
        CaseMetadata::closure(
            "closure.manual.recursive-source-diagnostic",
            MANUAL_DIAGNOSTIC_SPEC,
        ),
        "requires a Unix host with unprivileged symbolic-link creation",
    ),
    CaseDefinition::new(
        CaseMetadata::closure(
            "closure.teardown.confirm-through-terminal-input",
            TEARDOWN_SPEC,
        ),
        confirm_teardown_through_terminal_input,
    ),
    CaseDefinition::skipped(
        CaseMetadata::closure(
            "closure.completions.installed-bash-script-lists-root-sources",
            COMPLETION_SPEC,
        ),
        "requires a terminal-backed Bash Readline harness because Bash has no portable non-interactive public completion API",
    ),
    CaseDefinition::skipped(
        CaseMetadata::closure(
            "closure.completions.installed-zsh-script-lists-root-sources",
            COMPLETION_SPEC,
        ),
        "requires a terminal-backed Zsh ZLE harness because Zsh has no portable non-interactive public completion API",
    ),
    CaseDefinition::new(
        CaseMetadata::closure(
            "closure.completions.installed-fish-script-lists-root-sources",
            COMPLETION_SPEC,
        ),
        installed_fish_script_lists_root_sources,
    ),
    CaseDefinition::new(
        CaseMetadata::closure(
            "closure.completions.installed-powershell-script-lists-root-sources",
            COMPLETION_SPEC,
        ),
        installed_powershell_script_lists_root_sources,
    ),
    CaseDefinition::new(
        CaseMetadata::closure(
            "closure.completions.installed-elvish-script-lists-root-sources",
            COMPLETION_SPEC,
        ),
        installed_elvish_script_lists_root_sources,
    ),
];

#[cfg(unix)]
fn reject_top_level_dangling_source_symlink() {
    let repo = git_worktree();
    symlink_file("missing", repo.root_path().join("shared"));
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        "copy = [\"shared\"]\n",
    );

    treeboot()
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("shared"));
    assert!(!repo.worktree_path().join("shared").exists());
}

#[cfg(unix)]
fn reject_nested_dangling_source_symlink() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared/nested"))
        .expect("source directory should be created");
    write_file(&repo.root_path().join("shared/safe.txt"), "safe\n");
    symlink_file("missing", repo.root_path().join("shared/nested/dangling"));
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        "copy = [\"shared\"]\n",
    );

    treeboot()
        .current_dir(repo.worktree_path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("shared/nested/dangling"));
    assert!(!repo.worktree_path().join("shared").exists());
}

#[cfg(unix)]
fn ignore_bypasses_unsafe_source_symlink() {
    let repo = git_worktree();
    let outside = TempDir::new().expect("outside directory should be created");
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("source directory should be created");
    write_file(&repo.root_path().join("shared/safe.txt"), "safe\n");
    write_file(&outside.path().join("secret"), "secret\n");
    symlink_file(
        outside.path().join("secret"),
        repo.root_path().join("shared/unsafe"),
    );
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        "copy = [{ source = \"shared\", ignore = [\"unsafe\"] }]\n",
    );

    treeboot()
        .current_dir(repo.worktree_path())
        .assert()
        .success();
    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join("shared/safe.txt")).unwrap(),
        "safe\n"
    );
    assert!(!repo.worktree_path().join("shared/unsafe").exists());
}

#[cfg(unix)]
fn include_bypasses_unsafe_source_symlink() {
    let repo = git_worktree();
    let outside = TempDir::new().expect("outside directory should be created");
    std::fs::create_dir_all(repo.root_path().join("shared"))
        .expect("source directory should be created");
    write_file(&repo.root_path().join("shared/safe.txt"), "safe\n");
    write_file(&outside.path().join("secret"), "secret\n");
    symlink_file(
        outside.path().join("secret"),
        repo.root_path().join("shared/unsafe"),
    );
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        "copy = [{ source = \"shared\", include = [\"safe.txt\"] }]\n",
    );

    treeboot()
        .current_dir(repo.worktree_path())
        .assert()
        .success();
    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join("shared/safe.txt")).unwrap(),
        "safe\n"
    );
    assert!(!repo.worktree_path().join("shared/unsafe").exists());
}

fn command_wide_input_diagnostic() {
    let repo = git_worktree();
    let output = treeboot()
        .args(["copy", "shared", "--include", "!docs"])
        .current_dir(repo.worktree_path())
        .output()
        .expect("candidate should run");
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert_eq!(output.status.code(), Some(1));
    assert!(stderr.contains("copy"), "{stderr}");
    assert!(stderr.contains("!docs"), "{stderr}");
    assert!(!stderr.contains("invalid config"), "{stderr}");
    assert!(!stderr.contains("line 1"), "{stderr}");
}

fn normalized_mapping_diagnostic() {
    let repo = git_worktree();
    let output = treeboot()
        .args(["copy", "missing", "--target", "mapped", "--required"])
        .current_dir(repo.worktree_path())
        .output()
        .expect("candidate should run");
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert_eq!(output.status.code(), Some(1));
    assert!(stderr.contains("copy"), "{stderr}");
    assert!(stderr.contains("missing"), "{stderr}");
    assert!(stderr.contains("mapped"), "{stderr}");
    assert!(!stderr.contains("invalid config"), "{stderr}");
}

fn post_normalization_path_conflict_diagnostic() {
    let repo = git_worktree();
    write_file(&repo.root_path().join("source"), "value\n");
    write_file(&repo.worktree_path().join("blocked"), "file\n");
    let output = treeboot()
        .args(["copy", "source", "--target", "blocked/target"])
        .current_dir(repo.worktree_path())
        .output()
        .expect("candidate should run");
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert_eq!(output.status.code(), Some(1));
    assert!(stderr.contains("copy"), "{stderr}");
    assert!(stderr.contains("blocked"), "{stderr}");
    assert!(stderr.contains("file"), "{stderr}");
    assert!(!repo.worktree_path().join("blocked/target").exists());
}

#[cfg(unix)]
fn recursive_source_diagnostic() {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared/nested"))
        .expect("source directory should be created");
    symlink_file("missing", repo.root_path().join("shared/nested/dangling"));
    let output = treeboot()
        .args(["copy", "shared"])
        .current_dir(repo.worktree_path())
        .output()
        .expect("candidate should run");
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert_eq!(output.status.code(), Some(1));
    assert!(stderr.contains("copy"), "{stderr}");
    assert!(stderr.contains("shared/nested/dangling"), "{stderr}");
    assert!(!stderr.contains("invalid config"), "{stderr}");
}

fn confirm_teardown_through_terminal_input() {
    let repo = git_worktree();
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        "teardown_commands = [\"echo terminal-confirmed\"]\n",
    );

    treeboot()
        .arg("teardown")
        .write_terminal("y\n")
        .current_dir(repo.worktree_path())
        .assert()
        .success()
        .stdout(predicate::str::contains("terminal-confirmed"));
}

fn installed_fish_script_lists_root_sources() {
    require_completion_execution();
    let fish = require_shell(&["fish"], "Fish", &["-c", "type -q complete"], None);
    let (repo, _temp, script_path) = completion_fixture("fish", "fish");
    let completion = host_process(fish)
        .args([
            "-c",
            "source $argv[1]; complete --do-complete 'treeboot copy sh'",
        ])
        .arg(&script_path)
        .current_dir(repo.worktree_path())
        .output()
        .expect("installed Fish completion script should run");
    assert_completion(&completion);
}

fn installed_powershell_script_lists_root_sources() {
    require_completion_execution();
    let powershell = require_shell(
        &["pwsh", "powershell"],
        "PowerShell",
        &[
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            POWERSHELL_PREFLIGHT,
        ],
        Some(POWERSHELL_PREFLIGHT_TIMEOUT),
    );
    let (repo, _temp, script_path) = completion_fixture("powershell", "ps1");
    let completion = host_process(powershell)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            ". $env:TREEBOOT_SPEC_COMPLETION_SCRIPT; $line = 'treeboot copy sh'; [System.Management.Automation.CommandCompletion]::CompleteInput($line, $line.Length, $null).CompletionMatches | ForEach-Object CompletionText",
        ])
        .env("TREEBOOT_SPEC_COMPLETION_SCRIPT", &script_path)
        .current_dir(repo.worktree_path())
        .output()
        .expect("installed PowerShell completion script should run");
    assert_completion(&completion);
}

fn installed_elvish_script_lists_root_sources() {
    require_completion_execution();
    let elvish = require_shell(
        &["elvish"],
        "Elvish",
        &[
            "-norc",
            "-c",
            "has-key $edit:completion:arg-completer treeboot",
        ],
        None,
    );
    let (repo, _temp, script_path) = completion_fixture("elvish", "elv");
    let completion = host_process(elvish)
        .args([
            "-norc",
            "-c",
            "source $args[0]; $edit:completion:arg-completer[treeboot] treeboot copy sh",
        ])
        .arg(&script_path)
        .current_dir(repo.worktree_path())
        .output()
        .expect("installed Elvish completion script should run");
    assert_completion(&completion);
}

fn require_completion_execution() {
    if !runner_capabilities().completion_script_execution {
        skip("runner cannot execute generated completion scripts on the fixture host");
    }
}

fn completion_fixture(
    shell: &str,
    extension: &str,
) -> (super::support::GitWorktree, TempDir, PathBuf) {
    let repo = git_worktree();
    std::fs::create_dir_all(repo.root_path().join("shared-source"))
        .expect("root source directory should be created");
    let output = treeboot()
        .args(["completions", shell])
        .current_dir(repo.worktree_path())
        .output()
        .expect("candidate should generate completion script");
    assert!(
        output.status.success(),
        "candidate failed to generate {shell} completion script with status {:?}\nstdout:\n{}\nstderr:\n{}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let script = String::from_utf8(output.stdout).expect("completion script should be UTF-8");
    let temp = TempDir::new().expect("completion script directory should be created");
    let script_path = temp.path().join(format!("completion-test.{extension}"));
    write_file(&script_path, &script);
    (repo, temp, script_path)
}

/// Finds a completion shell and runs its preflight, skipping the case when the
/// shell or its completion runtime is unavailable. `preflight_timeout` raises
/// the preflight's timeout to at least that value.
fn require_shell(
    names: &[&str],
    label: &str,
    preflight_args: &[&str],
    preflight_timeout: Option<Duration>,
) -> PathBuf {
    let Some(executable) = find_executable(names) else {
        skip(format!(
            "requires the {label} executable on the fixture host; none was found in PATH"
        ));
    };
    let mut preflight = host_process(&executable);
    preflight.args(preflight_args);
    if let Some(timeout) = preflight_timeout {
        preflight.timeout_at_least(timeout);
    }
    let preflight = preflight
        .output()
        .expect("located completion shell should launch");
    if !preflight.status.success() {
        skip(format!(
            "{label} is installed but its required completion runtime is unavailable"
        ));
    }
    executable
}

fn find_executable(names: &[&str]) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for directory in std::env::split_paths(&path) {
        for name in names {
            let candidate = directory.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
            #[cfg(windows)]
            {
                let candidate = directory.join(format!("{name}.exe"));
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

fn assert_completion(completion: &std::process::Output) {
    assert!(
        completion.status.success(),
        "completion shell failed with status {:?}\nstdout:\n{}\nstderr:\n{}",
        completion.status.code(),
        String::from_utf8_lossy(&completion.stdout),
        String::from_utf8_lossy(&completion.stderr)
    );
    assert!(
        String::from_utf8_lossy(&completion.stdout).contains("shared-source"),
        "completion output did not contain shared-source\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&completion.stdout),
        String::from_utf8_lossy(&completion.stderr)
    );
}
