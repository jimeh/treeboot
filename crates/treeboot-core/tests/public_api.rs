use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;
use treeboot_core::{
    ActionPlan, ActionPlanOptions, BootstrapAction, CheckAction, CommandKind, CommandOperation,
    Config, ConfigOptions, ConfigRuntimeOptions, DiagnosticStatus, EnvOptions, Environment,
    EnvironmentInput, Error, ExecuteOptions, Executor, FileOperation, FileOperationAction,
    FileOperationCompletionOptions, FileOperationKind, FileOperationOptions, FileOperationSummary,
    InitOptions, LoadedConfig, ManualFileOperationOptions, MetadataField, OutputEvent, PlanOptions,
    PlanOrigin, PlannedFileStatus, Reporter, RunAction, RunOptions, SourceSpan, StatusOptions,
    SymlinkMode, SyncCompare, TeardownOptions, Worktree, WorktreeIdConfig, WorktreeIdentityOptions,
    WorktreeInspectionOptions, WorktreeOptions, WorktreeSlugConfig, check, config_schema_json,
    diagnose, file_operation_source_candidates, init, inspect_config, inspect_env, inspect_status,
    inspect_status_snapshot, inspect_worktree_id, inspect_worktree_list, inspect_worktree_path,
    inspect_worktree_slug, plan, prepare_teardown, run, run_detailed, run_file_operation,
    treeboot_version_info, version_info,
};

#[derive(Default)]
struct VecReporter {
    events: Vec<OutputEvent>,
    summaries: Vec<(FileOperationKind, PathBuf, PathBuf, FileOperationSummary)>,
}

impl Reporter for VecReporter {
    fn report(&mut self, event: OutputEvent) -> std::io::Result<()> {
        if let OutputEvent::FileOperationFinished {
            operation,
            source,
            target,
            summary,
            dry_run,
        } = &event
            && !dry_run
        {
            self.summaries
                .push((*operation, source.clone(), target.clone(), summary.clone()));
        }

        self.events.push(event);
        Ok(())
    }
}

#[test]
fn public_open_enums_should_support_forward_compatible_matches() {
    fn error_kind(error: &Error) -> &'static str {
        match error {
            Error::NotGitWorktree => "git",
            _ => "other",
        }
    }

    fn event_kind(event: &OutputEvent) -> &'static str {
        match event {
            OutputEvent::NoConfigDetected => "missing",
            _ => "other",
        }
    }

    fn run_kind(action: &RunAction) -> &'static str {
        match action {
            RunAction::MissingConfig => "missing",
            _ => "other",
        }
    }

    fn check_kind(action: &CheckAction) -> &'static str {
        match action {
            CheckAction::MissingConfig => "missing",
            _ => "other",
        }
    }

    fn file_operation_kind(action: FileOperationAction) -> &'static str {
        match action {
            FileOperationAction::Applied => "applied",
            _ => "other",
        }
    }

    assert_eq!(error_kind(&Error::NotGitWorktree), "git");
    assert_eq!(event_kind(&OutputEvent::NoConfigDetected), "missing");
    assert_eq!(run_kind(&RunAction::MissingConfig), "missing");
    assert_eq!(check_kind(&CheckAction::MissingConfig), "missing");
    assert_eq!(file_operation_kind(FileOperationAction::Applied), "applied");
}

#[test]
fn public_enum_policy_should_keep_open_enums_non_exhaustive() {
    fn assert_non_exhaustive(source: &str, name: &str) {
        let declaration = format!("pub enum {name}");
        let mut lines = source.lines();
        let mut previous = lines.next();
        let found = lines.any(|line| {
            let matches = previous == Some("#[non_exhaustive]") && line.starts_with(&declaration);
            previous = Some(line);
            matches
        });
        assert!(found, "expected {name} to remain non-exhaustive");
    }

    assert_non_exhaustive("#[non_exhaustive]\r\npub enum Windows {}", "Windows");
    assert_non_exhaustive(include_str!("../src/error.rs"), "Error");
    assert_non_exhaustive(include_str!("../src/output.rs"), "OutputEvent");
    assert_non_exhaustive(include_str!("../src/run.rs"), "RunAction");
    assert_non_exhaustive(include_str!("../src/check.rs"), "CheckAction");
    assert_non_exhaustive(include_str!("../src/manual.rs"), "FileOperationAction");
    assert_non_exhaustive(include_str!("../src/validation.rs"), "PlanWarning");
    assert_non_exhaustive(include_str!("../src/plan.rs"), "BootstrapAction");
}

#[test]
fn public_struct_policy_should_keep_selected_types_non_exhaustive() {
    fn assert_non_exhaustive(source: &str, name: &str) {
        let declaration = format!("pub struct {name}");
        let mut lines = source.lines();
        let mut previous = lines.next();
        let found = lines.any(|line| {
            let matches = previous == Some("#[non_exhaustive]") && line.starts_with(&declaration);
            previous = Some(line);
            matches
        });
        assert!(found, "expected {name} to remain non-exhaustive");
    }

    let config = include_str!("../src/config.rs");
    assert_non_exhaustive(config, "LoadedConfig");
    assert_non_exhaustive(config, "Config");
    assert_non_exhaustive(config, "ConfigRuntimeOptions");
    assert_non_exhaustive(config, "WorktreeIdConfig");
    assert_non_exhaustive(config, "WorktreeSlugConfig");
    assert_non_exhaustive(config, "FileOperation");
    assert_non_exhaustive(config, "CommandOperation");
    assert_non_exhaustive(config, "SourceSpan");
    assert_non_exhaustive(include_str!("../src/context.rs"), "Worktree");
    assert_non_exhaustive(include_str!("../src/env.rs"), "EnvOptions");
    assert_non_exhaustive(
        include_str!("../src/worktree.rs"),
        "WorktreeInspectionOptions",
    );
    assert_non_exhaustive(
        include_str!("../src/worktree.rs"),
        "WorktreeIdentityOptions",
    );
    assert_non_exhaustive(include_str!("../src/worktree.rs"), "WorktreeIdReport");
    assert_non_exhaustive(include_str!("../src/worktree.rs"), "WorktreeSlugReport");
    assert_non_exhaustive(include_str!("../src/worktree.rs"), "WorktreeEntry");
    assert_non_exhaustive(include_str!("../src/worktree.rs"), "WorktreePathReport");
    assert_non_exhaustive(include_str!("../src/worktree.rs"), "WorktreeListReport");
    let plan = include_str!("../src/plan.rs");
    assert_non_exhaustive(plan, "PlanOptions");
    assert_non_exhaustive(plan, "BootstrapReport");
    assert_non_exhaustive(plan, "BootstrapFileSummary");
    assert_non_exhaustive(plan, "BootstrapFileOperation");
    assert_non_exhaustive(plan, "BootstrapFileOperationSummary");
    assert_non_exhaustive(plan, "BootstrapCommand");
    assert_non_exhaustive(plan, "BootstrapWarning");
}

#[test]
fn public_worktree_inspection_api_should_resolve_current_list_and_path() {
    let repo = git_worktree();
    let mut identity_options = WorktreeIdentityOptions::default();
    identity_options.cwd = Some(repo.worktree_path().to_path_buf());
    let mut inspection_options = WorktreeInspectionOptions::default();
    inspection_options.cwd = Some(repo.worktree_path().to_path_buf());

    let current = inspect_worktree_id(identity_options.clone()).expect("current ID should resolve");
    let slug = inspect_worktree_slug(identity_options).expect("current slug should resolve");
    let list =
        inspect_worktree_list(inspection_options.clone()).expect("worktree list should resolve");
    let resolved =
        inspect_worktree_path(&current.id, inspection_options).expect("ID should reverse resolve");

    assert_eq!(resolved.id, current.id);
    assert_eq!(resolved.path, canonical_path(repo.worktree_path()));
    assert_eq!(list.worktrees.len(), 2);
    let entry = list
        .worktrees
        .iter()
        .find(|entry| entry.path == resolved.path)
        .expect("resolved worktree should be listed");
    assert_eq!(entry.id, resolved.id);
    assert_eq!(entry.slug, slug.slug);
}

#[test]
fn public_worktree_identity_api_should_support_an_explicit_non_git_target() {
    let temp = TempDir::new().expect("tempdir should be created");
    let target = temp.path().join("Feature Target");
    std::fs::create_dir(&target).expect("target should be created");
    write_file(
        &target.join(".treeboot.toml"),
        "worktree_id = { length = 8 }\n\
         worktree_slug = { max_length = 24, separator = \"_\" }\n",
    );
    let mut options = WorktreeIdentityOptions::default();
    options.cwd = Some(temp.path().to_path_buf());
    options.path = Some(PathBuf::from("Feature Target"));

    let id = inspect_worktree_id(options.clone()).expect("explicit ID should resolve");
    let slug = inspect_worktree_slug(options).expect("explicit slug should resolve");

    assert_eq!(id.id.len(), 8);
    assert!(slug.slug.starts_with("feature_target_"));
    assert!(slug.slug.ends_with(&id.id));
}

#[cfg(windows)]
#[test]
fn public_worktree_identity_api_should_type_unsupported_windows_paths() {
    for (path, expected_reason) in [
        (PathBuf::from(r"C:relative"), "drive-relative paths"),
        (PathBuf::from(r"\relative"), "root-relative paths"),
    ] {
        let mut options = WorktreeIdentityOptions::default();
        options.cwd = Some(PathBuf::from(r"C:\repo"));
        options.path = Some(path.clone());

        let error = inspect_worktree_id(options).expect_err("special path should fail");
        match error {
            Error::WorktreeIdentityUnsupportedPath {
                path: actual,
                reason,
            } => {
                assert_eq!(actual, path);
                assert!(reason.contains(expected_reason), "{reason}");
            }
            other => panic!("expected typed unsupported-path error, got {other:?}"),
        }
    }
}

#[test]
fn public_worktree_path_lookup_should_be_case_sensitive_and_typed() {
    let repo = git_worktree();
    let parent = TempDir::new().expect("candidate parent should be created");
    // An all-digit ID has no other case, so use a path whose ID has a letter.
    let (name, id) = (0..64)
        .find_map(|index| {
            let name = format!("candidate-{index}");
            let mut options = WorktreeIdentityOptions::default();
            options.path = Some(parent.path().join(&name));
            let id = inspect_worktree_id(options)
                .expect("candidate ID should resolve")
                .id;
            id.contains(|character: char| character.is_ascii_lowercase())
                .then_some((name, id))
        })
        .expect("a candidate ID should contain a letter");
    let path = add_git_worktree(repo.root_path(), parent.path(), &name);
    let changed = id.to_ascii_uppercase();

    let mut inspection_options = WorktreeInspectionOptions::default();
    inspection_options.cwd = Some(repo.worktree_path().to_path_buf());
    let resolved = inspect_worktree_path(&id, inspection_options.clone())
        .expect("ID in its original case should match");
    assert_eq!(resolved.path, canonical_path(&path));
    let error = inspect_worktree_path(&changed, inspection_options)
        .expect_err("case-changed ID should not match");

    match error {
        Error::WorktreeIdNotFound { id } => assert_eq!(id, changed),
        other => panic!("expected typed missing-ID error, got {other:?}"),
    }
}

#[test]
fn public_worktree_path_lookup_should_report_every_ambiguous_path() {
    let repo = git_worktree();
    let parent = TempDir::new().expect("collision parent should be created");
    let mut by_id = std::collections::BTreeMap::<String, Vec<PathBuf>>::new();
    let (collision_id, mut expected_paths) = (0..33)
        .find_map(|index| {
            let name = format!("collision-{index}");
            let path = add_git_worktree(repo.root_path(), parent.path(), &name);
            write_file(
                &path.join(".treeboot.toml"),
                "worktree_id = { length = 1 }\nworktree_slug = { max_length = 3 }\n",
            );
            let mut options = WorktreeIdentityOptions::default();
            options.cwd = Some(path.clone());
            let id = inspect_worktree_id(options)
                .expect("collision candidate ID should resolve")
                .id;
            let paths = by_id.entry(id.clone()).or_default();
            paths.push(canonical_path(&path));
            (paths.len() > 1).then(|| (id, paths.clone()))
        })
        .expect("33 one-character hashes with one prefix must collide");
    expected_paths.sort();

    let mut options = WorktreeInspectionOptions::default();
    options.cwd = Some(repo.worktree_path().to_path_buf());
    let error = inspect_worktree_path(&collision_id, options)
        .expect_err("colliding complete IDs should be ambiguous");

    match error {
        Error::WorktreeIdAmbiguous { id, mut paths } => {
            paths.sort();
            assert_eq!(id, collision_id);
            assert_eq!(paths, expected_paths);
        }
        other => panic!("expected typed ambiguous-ID error, got {other:?}"),
    }
}

#[test]
fn public_worktree_list_should_attribute_malformed_candidate_config() {
    let repo = git_worktree();
    let parent = TempDir::new().expect("malformed parent should be created");
    let malformed = add_git_worktree(repo.root_path(), parent.path(), "malformed");
    write_file(
        &malformed.join(".treeboot.toml"),
        "worktree_id = { length = 0 }\n",
    );
    let malformed = canonical_path(&malformed);
    let mut options = WorktreeInspectionOptions::default();
    options.cwd = Some(repo.worktree_path().to_path_buf());

    let error =
        inspect_worktree_list(options).expect_err("malformed candidate config should fail listing");

    match error {
        Error::WorktreeInspection { path, source } => {
            assert_eq!(path, malformed);
            assert!(
                matches!(*source, Error::ConfigInvalid { .. }),
                "candidate source should retain its typed config error"
            );
        }
        other => panic!("expected attributed candidate error, got {other:?}"),
    }
}

#[test]
fn public_worktree_constructor_should_preserve_parts_and_detect_root() {
    let root = PathBuf::from("/repo");
    let root_worktree = Worktree::from_parts(
        root.clone(),
        root.clone(),
        "main".to_owned(),
        Environment::new(),
    );

    assert_eq!(root_worktree.root_path, root);
    assert!(root_worktree.is_root());

    let linked_path = PathBuf::from("/repo-linked");
    let linked_worktree = Worktree::from_parts(
        root.clone(),
        linked_path.clone(),
        "main".to_owned(),
        Environment::new(),
    );

    assert_eq!(linked_worktree.root_path, root);
    assert_eq!(linked_worktree.worktree_path, linked_path);
    assert!(!linked_worktree.is_root());
}

#[test]
fn public_worktree_discovery_should_keep_main_identity_with_root_overrides() {
    let repo = git_worktree();
    let alternate_root = TempDir::new().expect("alternate root should be created");
    let cwd = Some(repo.root_path().to_path_buf());
    let expected_main = canonical_path(repo.root_path());
    let expected_source_root = canonical_path(alternate_root.path());

    let explicit = Worktree::discover(WorktreeOptions {
        cwd: cwd.clone(),
        root: Some(alternate_root.path().to_path_buf()),
        environment: EnvironmentInput::empty(),
    })
    .expect("worktree should resolve with explicit root");
    assert!(explicit.is_root());
    assert_eq!(explicit.worktree_path, expected_main);
    assert_eq!(explicit.root_path, expected_source_root);

    for environment in [
        EnvironmentInput {
            treeboot_root_path: Some(OsString::from(alternate_root.path())),
            ..EnvironmentInput::empty()
        },
        EnvironmentInput {
            codex_source_tree_path: Some(OsString::from(alternate_root.path())),
            ..EnvironmentInput::empty()
        },
        EnvironmentInput {
            conductor_root_path: Some(OsString::from(alternate_root.path())),
            ..EnvironmentInput::empty()
        },
        EnvironmentInput {
            superset_root_path: Some(OsString::from(alternate_root.path())),
            ..EnvironmentInput::empty()
        },
    ] {
        let discovered = Worktree::discover(WorktreeOptions {
            cwd: cwd.clone(),
            root: None,
            environment,
        })
        .expect("worktree should resolve with environment root");
        assert!(discovered.is_root());
        assert_eq!(discovered.worktree_path, expected_main);
        assert_eq!(discovered.root_path, expected_source_root);
    }
}

#[test]
fn public_non_exhaustive_config_types_should_support_rest_destructuring() {
    let (temp, context) = temp_worktree("rest-destructuring");
    let config_path = temp.path().join(".treeboot.toml");
    std::fs::write(&config_path, "").expect("config should be written");
    let loaded = Config::load_discovered(&context, Some(&config_path))
        .expect("config should load")
        .expect("requested config should exist");

    let LoadedConfig {
        context: loaded_context,
        config,
        ..
    } = loaded;
    let Config {
        options,
        teardown_commands,
        ..
    } = config;
    let ConfigRuntimeOptions { strict, .. } = options;
    let Worktree { root_path, .. } = loaded_context;
    assert!(!strict);
    assert!(teardown_commands.is_empty());
    assert_eq!(root_path, context.root_path);

    let operation = FileOperation::copy(&context, "source", "target", SourceSpan::new(0, 0, 1, 1))
        .expect("operation should normalize");
    let FileOperation {
        operation: kind, ..
    } = operation;
    assert_eq!(kind, FileOperationKind::Copy);

    let command = CommandOperation::shell("true", SourceSpan::new(0, 0, 1, 1));
    let CommandOperation { allow_failure, .. } = command;
    assert!(!allow_failure);

    let span = SourceSpan::new(0, 1, 1, 1);
    let SourceSpan { end, .. } = span;
    assert_eq!(end, 1);
}

#[test]
fn public_closed_enums_should_support_exhaustive_matches() {
    fn file_operation(value: FileOperationKind) {
        match value {
            FileOperationKind::Copy | FileOperationKind::Symlink | FileOperationKind::Sync => {}
        }
    }

    fn sync_compare(value: SyncCompare) {
        match value {
            SyncCompare::Metadata | SyncCompare::Checksum => {}
        }
    }

    fn symlink_mode(value: SymlinkMode) {
        match value {
            SymlinkMode::Preserve => {}
        }
    }

    fn metadata_field(value: MetadataField) {
        match value {
            MetadataField::Permissions | MetadataField::Owner | MetadataField::Group => {}
        }
    }

    fn command_kind(value: CommandKind) {
        match value {
            CommandKind::Shell { .. } | CommandKind::Direct { .. } => {}
        }
    }

    fn diagnostic_status(value: DiagnosticStatus) {
        match value {
            DiagnosticStatus::Ok | DiagnosticStatus::Warning | DiagnosticStatus::Error => {}
        }
    }

    fn plan_origin(value: PlanOrigin) {
        match value {
            PlanOrigin::Manifest { .. } | PlanOrigin::Manual { .. } => {}
        }
    }

    fn planned_file_status(value: PlannedFileStatus) {
        match value {
            PlannedFileStatus::Ready | PlannedFileStatus::SkippedMissingSource => {}
        }
    }

    file_operation(FileOperationKind::Copy);
    sync_compare(SyncCompare::Metadata);
    symlink_mode(SymlinkMode::Preserve);
    metadata_field(MetadataField::Permissions);
    command_kind(CommandKind::Shell { run: String::new() });
    diagnostic_status(DiagnosticStatus::Ok);
    plan_origin(PlanOrigin::Manifest {
        path: PathBuf::new(),
    });
    planned_file_status(PlannedFileStatus::Ready);
}

struct GitWorktree {
    root: TempDir,
    _worktree_parent: TempDir,
    worktree_path: PathBuf,
}

impl GitWorktree {
    fn root_path(&self) -> &Path {
        self.root.path()
    }

    fn worktree_path(&self) -> &Path {
        &self.worktree_path
    }
}

fn git(args: &[&str], cwd: &Path) {
    let output = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("git should run");

    assert!(
        output.status.success(),
        "git {args:?} should succeed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn git_worktree() -> GitWorktree {
    let root = TempDir::new().expect("root should be created");
    git(&["init"], root.path());
    git(&["config", "user.name", "treeboot"], root.path());
    git(
        &["config", "user.email", "treeboot@example.invalid"],
        root.path(),
    );
    git(&["config", "commit.gpgsign", "false"], root.path());
    write_file(&root.path().join("README.md"), "treeboot test repo\n");
    git(&["add", "README.md"], root.path());
    git(&["commit", "-m", "Initial commit"], root.path());

    let worktree_parent = TempDir::new().expect("worktree parent should be created");
    let worktree_path = worktree_parent.path().join("linked");
    let worktree = worktree_path
        .to_str()
        .expect("worktree path should be valid UTF-8");
    git(
        &["worktree", "add", "-b", "treeboot-core-test", worktree],
        root.path(),
    );

    GitWorktree {
        root,
        _worktree_parent: worktree_parent,
        worktree_path,
    }
}

fn add_git_worktree(root: &Path, parent: &Path, name: &str) -> PathBuf {
    let path = parent.join(name);
    git(
        &[
            "worktree",
            "add",
            "-b",
            &format!("treeboot-core-{name}"),
            path.to_str().expect("worktree path should be valid UTF-8"),
        ],
        root,
    );
    path
}

fn temp_worktree(name: &str) -> (TempDir, Worktree) {
    let temp = TempDir::new().expect("tempdir should be created");
    let root = temp.path().join(format!("{name}-root"));
    let worktree = temp.path().join(format!("{name}-worktree"));
    std::fs::create_dir_all(&root).expect("root should be created");
    std::fs::create_dir_all(&worktree).expect("worktree should be created");
    let root_env = root.as_os_str().to_os_string();

    let context = Worktree::from_parts(
        root,
        worktree,
        "main".to_owned(),
        Environment::from([("TREEBOOT_ROOT_PATH".to_owned(), root_env)]),
    );

    (temp, context)
}

fn write_file(path: &Path, content: &str) {
    std::fs::write(path, content).expect("file should be written");
}

fn canonical_path(path: &Path) -> PathBuf {
    dunce::canonicalize(path).expect("path should canonicalize")
}

#[cfg(target_os = "linux")]
#[test]
fn public_api_worktree_discover_should_preserve_non_utf8_git_paths() {
    use std::os::unix::ffi::OsStringExt;

    let temp = TempDir::new().expect("tempdir should be created");
    let root_path = temp.path().join(OsString::from_vec(b"main-\xff".to_vec()));
    std::fs::create_dir(&root_path).expect("root should be created");
    git(&["init"], &root_path);
    git(&["config", "user.name", "treeboot"], &root_path);
    git(
        &["config", "user.email", "treeboot@example.invalid"],
        &root_path,
    );
    git(&["config", "commit.gpgsign", "false"], &root_path);
    write_file(&root_path.join("README.md"), "treeboot test repo\n");
    git(&["add", "README.md"], &root_path);
    git(&["commit", "-m", "Initial commit"], &root_path);

    let linked_path = temp
        .path()
        .join(OsString::from_vec(b"linked-\xfe".to_vec()));
    let output = Command::new("git")
        .args(["worktree", "add", "-b", "non-utf8-path-test"])
        .arg(&linked_path)
        .current_dir(&root_path)
        .output()
        .expect("git should run");
    assert!(
        output.status.success(),
        "git worktree add should succeed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let worktree = Worktree::discover(WorktreeOptions {
        cwd: Some(linked_path.clone()),
        root: None,
        environment: EnvironmentInput::empty(),
    })
    .expect("worktree should be discovered");

    assert_eq!(worktree.root_path, canonical_path(&root_path));
    assert_eq!(worktree.worktree_path, canonical_path(&linked_path));
}

fn span() -> SourceSpan {
    SourceSpan::new(0, 0, 1, 1)
}

fn copy_spec(context: &Worktree, source: &str, target: &str) -> FileOperation {
    FileOperation::copy(context, source, target, span()).expect("copy operation should normalize")
}

#[test]
fn public_api_should_discover_load_plan_and_execute_manifest() {
    let repo = git_worktree();
    write_file(&repo.root_path().join(".env"), "TOKEN=1\n");
    let config_path = repo.worktree_path().join(".treeboot.toml");
    write_file(&config_path, r#"copy = [".env"]"#);

    let worktree = Worktree::discover(WorktreeOptions {
        cwd: Some(repo.worktree_path().to_path_buf()),
        root: None,
        environment: EnvironmentInput::empty(),
    })
    .expect("worktree should be discovered");
    let config = Config::load(&config_path, &worktree).expect("config should load");
    let plan = ActionPlan::from_manifest(
        &config_path,
        &config,
        &worktree,
        ActionPlanOptions::default(),
    )
    .expect("manifest plan should build");

    assert_eq!(plan.context(), &worktree);
    assert_eq!(plan.config_path(), Some(config_path.as_path()));
    assert!(matches!(plan.origin(), PlanOrigin::Manifest { path } if path == &config_path));
    assert_eq!(plan.files().len(), 1);
    assert!(plan.commands().is_empty());

    let mut reporter = VecReporter::default();
    let report = Executor::new(ExecuteOptions::default())
        .execute(&plan, &mut reporter)
        .expect("plan should execute");

    assert_eq!(report.file_action_count, 1);
    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join(".env"))
            .expect("copied file should be readable"),
        "TOKEN=1\n"
    );
    assert!(
        reporter
            .summaries
            .iter()
            .any(|(operation, source, target, summary)| {
                *operation == FileOperationKind::Copy
                    && source == Path::new(".env")
                    && target == Path::new(".env")
                    && summary.changed == 1
            })
    );
}

#[test]
fn public_api_worktree_discover_should_use_explicit_environment_input() {
    let repo = git_worktree();
    let alternate_root = TempDir::new().expect("alternate root should be created");
    let expected_root = canonical_path(alternate_root.path());

    let worktree = Worktree::discover(WorktreeOptions {
        cwd: Some(repo.worktree_path().to_path_buf()),
        root: None,
        environment: EnvironmentInput {
            treeboot_root_path: Some(OsString::from(alternate_root.path())),
            conductor_default_branch: Some(OsString::from("trunk")),
            ..EnvironmentInput::empty()
        },
    })
    .expect("worktree should be discovered");

    assert_eq!(worktree.root_path, expected_root);
    assert_eq!(worktree.default_branch, "trunk");
    assert_eq!(
        worktree.environment.get("CONDUCTOR_DEFAULT_BRANCH"),
        Some(&OsString::from("trunk"))
    );
}

#[test]
fn public_api_worktree_discover_should_use_next_non_empty_environment_alias() {
    let repo = git_worktree();
    let alternate_root = TempDir::new().expect("alternate root should be created");
    let expected_root = canonical_path(alternate_root.path());

    let worktree = Worktree::discover(WorktreeOptions {
        cwd: Some(repo.worktree_path().to_path_buf()),
        root: None,
        environment: EnvironmentInput {
            treeboot_root_path: Some(OsString::new()),
            codex_source_tree_path: Some(OsString::from(alternate_root.path())),
            ..EnvironmentInput::empty()
        },
    })
    .expect("worktree should be discovered");

    assert_eq!(worktree.root_path, expected_root);
}

#[test]
fn public_api_check_should_use_explicit_runtime_environment_input() {
    let repo = git_worktree();

    let error = check(treeboot_core::CheckOptions {
        cwd: Some(repo.root_path().to_path_buf()),
        environment: EnvironmentInput {
            treeboot_strict: Some(OsString::from("yes")),
            ..EnvironmentInput::empty()
        },
        ..treeboot_core::CheckOptions::default()
    })
    .expect_err("strict root checkout should fail");

    assert!(matches!(error, Error::RootWorktreeStrict));
}

#[test]
fn public_api_diagnose_should_report_explicit_default_branch_as_resolved() {
    let repo = git_worktree();

    let report = diagnose(treeboot_core::DoctorOptions {
        cwd: Some(repo.worktree_path().to_path_buf()),
        environment: EnvironmentInput {
            conductor_default_branch: Some(OsString::from("stable")),
            ..EnvironmentInput::empty()
        },
        ..treeboot_core::DoctorOptions::default()
    });
    let diagnostic = report
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.name == "default_branch")
        .expect("default_branch diagnostic should be present");

    assert_eq!(diagnostic.status, DiagnosticStatus::Ok);
    assert_eq!(
        report
            .context
            .as_ref()
            .expect("context should resolve")
            .default_branch,
        "stable"
    );
}

#[test]
fn public_api_should_expose_metadata_env_check_and_doctor() {
    let repo = git_worktree();
    write_file(&repo.root_path().join(".env"), "TOKEN=1\n");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"copy = [".env"]"#,
    );

    let version = version_info("treeboot", "0.4.1");
    assert_eq!(version.spec_version, treeboot_core::SPEC_VERSION);
    let treeboot_version = treeboot_version_info();
    assert_eq!(treeboot_version.package, "treeboot");
    assert_eq!(treeboot_version.version, treeboot_core::TREEBOOT_VERSION);
    assert_eq!(treeboot_version.spec_version, treeboot_core::SPEC_VERSION);
    assert!(config_schema_json().contains("\"$defs\""));

    let mut env_options = EnvOptions::default();
    env_options.cwd = Some(repo.worktree_path().to_path_buf());
    env_options.environment = EnvironmentInput::empty();
    let env = inspect_env(env_options).expect("environment should inspect");
    assert!(env.environment.contains_key("TREEBOOT_ROOT_PATH"));
    let env_json = serde_json::to_value(&env).expect("env should serialize");
    assert!(env_json.get("environment").is_none());
    assert!(env_json.get("TREEBOOT_ROOT_PATH").is_some());

    let checked = check(treeboot_core::CheckOptions {
        cwd: Some(repo.worktree_path().to_path_buf()),
        root: None,
        environment: EnvironmentInput::empty(),
        config: None,
        strict: false,
    })
    .expect("config should validate");
    assert!(matches!(
        checked.action,
        treeboot_core::CheckAction::Config { .. }
    ));

    let doctor = diagnose(treeboot_core::DoctorOptions {
        cwd: Some(repo.worktree_path().to_path_buf()),
        root: None,
        environment: EnvironmentInput::empty(),
        config: None,
        strict: false,
    });
    assert!(!doctor.has_fatal());
}

#[test]
fn public_api_should_load_discovered_manifest() {
    let repo = git_worktree();
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        r#"copy = ["README.md"]"#,
    );
    let worktree = Worktree::discover(WorktreeOptions {
        cwd: Some(repo.worktree_path().to_path_buf()),
        root: None,
        environment: EnvironmentInput::empty(),
    })
    .expect("worktree should be discovered");
    let config_path = worktree.worktree_path.join(".treeboot.toml");

    let report: LoadedConfig = Config::load_discovered(&worktree, None)
        .expect("config discovery should succeed")
        .expect("config should be found");

    assert_eq!(report.path, config_path);
    assert_eq!(report.context, worktree);
    assert_eq!(report.config.files.len(), 1);
}

#[test]
fn public_api_should_return_none_when_manifest_is_not_discovered() {
    let (_temp, worktree) = temp_worktree("missing-discovered-config");

    let report =
        Config::load_discovered(&worktree, None).expect("optional config discovery should succeed");

    assert_eq!(report, None);
}

#[test]
fn public_api_should_error_when_requested_manifest_is_missing() {
    let (_temp, worktree) = temp_worktree("missing-requested-config");
    let requested = Path::new("missing.toml");
    let error =
        Config::discover_path(&worktree, Some(requested)).expect_err("missing config should fail");

    match error {
        Error::ConfigNotFound(path) => {
            assert_eq!(path, worktree.worktree_path.join(requested));
        }
        other => panic!("expected missing config error, got {other:?}"),
    }
}

#[test]
fn public_api_init_should_create_config_without_a_kind_selector() {
    let dir = TempDir::new().expect("tempdir should be created");
    let mut reporter = VecReporter::default();

    let report = init(
        InitOptions {
            cwd: Some(dir.path().to_path_buf()),
            path: None,
        },
        &mut reporter,
    )
    .expect("starter config should be created");

    assert_eq!(report.path, dir.path().join(".treeboot.toml"));
}

#[test]
fn public_api_run_should_apply_discovered_config() {
    let repo = git_worktree();
    let config_path = repo.worktree_path().join(".treeboot.toml");
    write_file(
        &config_path,
        "worktree_id = { length = 9 }\n\
         worktree_slug = { separator = \"_\" }\n\
         commands = []\n",
    );
    let mut reporter = VecReporter::default();

    let report = run(
        RunOptions {
            cwd: Some(repo.worktree_path().to_path_buf()),
            ..RunOptions::default()
        },
        &mut reporter,
    )
    .expect("discovered config should run");

    assert_eq!(
        report.action,
        RunAction::ConfigApplied {
            path: canonical_path(&config_path),
        }
    );
    let id = report
        .context
        .environment
        .get("TREEBOOT_WORKTREE_ID")
        .expect("run report should carry effective ID")
        .to_string_lossy();
    let slug = report
        .context
        .environment
        .get("TREEBOOT_WORKTREE_SLUG")
        .expect("run report should carry effective slug")
        .to_string_lossy();
    assert_eq!(id.len(), 9);
    assert!(slug.ends_with(id.as_ref()));
}

#[test]
fn public_api_plan_should_report_file_changes_without_mutation() {
    let repo = git_worktree();
    write_file(&repo.root_path().join("shared.txt"), "root\n");
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        "copy = [{ source = \"shared.txt\", target = \"shared.txt\" }]\n",
    );
    let mut options = PlanOptions::default();
    options.cwd = Some(repo.worktree_path().to_path_buf());
    options.skip_commands = true;
    let mut reporter = VecReporter::default();

    let report = plan(options, &mut reporter).expect("bootstrap should plan");

    assert!(report.has_file_changes);
    assert_eq!(report.file_summary.changed, 1);
    assert_eq!(report.files.len(), 1);
    assert!(!repo.worktree_path().join("shared.txt").exists());
}

#[test]
fn public_api_run_detailed_should_preserve_run_report_compatibility() {
    let repo = git_worktree();
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        "commands = []\n",
    );
    let mut reporter = VecReporter::default();

    let report = run_detailed(
        RunOptions {
            cwd: Some(repo.worktree_path().to_path_buf()),
            dry_run: true,
            ..RunOptions::default()
        },
        &mut reporter,
    )
    .expect("detailed dry run should succeed");

    assert!(matches!(report.action, BootstrapAction::Config { .. }));
    assert!(!report.has_file_changes);
    assert!(report.execution_warnings.is_empty());
}

#[test]
fn public_api_prepared_teardown_should_carry_effective_identifier_without_commands() {
    let repo = git_worktree();
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        "worktree_id = { length = 10 }\nworktree_slug = { separator = \"_\" }\n",
    );
    let mut reporter = VecReporter::default();

    let prepared = prepare_teardown(
        TeardownOptions {
            cwd: Some(repo.worktree_path().to_path_buf()),
            ..TeardownOptions::default()
        },
        &mut reporter,
    )
    .expect("teardown should prepare");
    let id = prepared
        .context()
        .environment
        .get("TREEBOOT_WORKTREE_ID")
        .expect("prepared teardown should carry effective ID")
        .to_string_lossy();
    let slug = prepared
        .context()
        .environment
        .get("TREEBOOT_WORKTREE_SLUG")
        .expect("prepared teardown should carry effective slug")
        .to_string_lossy();
    assert_eq!(id.len(), 10);
    assert!(slug.ends_with(id.as_ref()));
}

#[test]
fn public_api_should_parse_manifest_and_dry_run_commands() {
    let (_temp, context) = temp_worktree("dry-run-command");
    let config = Config::parse(
        Path::new(".treeboot.toml"),
        r#"commands = ["echo planned"]"#,
        &context,
    )
    .expect("config should parse");
    let plan = ActionPlan::from_manifest(
        Path::new(".treeboot.toml"),
        &config,
        &context,
        ActionPlanOptions::default(),
    )
    .expect("manifest plan should build");

    let mut reporter = VecReporter::default();
    let report = Executor::new(ExecuteOptions {
        dry_run: true,
        ..ExecuteOptions::default()
    })
    .execute(&plan, &mut reporter)
    .expect("dry-run command plan should execute");

    assert_eq!(report.file_action_count, 0);
    assert!(reporter.events.iter().any(|event| {
        matches!(
            event,
            OutputEvent::CommandWouldRun { label } if label == "echo planned"
        )
    }));
}

#[test]
fn public_api_inspect_status_should_report_context_and_config_without_parsing() {
    let repo = git_worktree();
    let config_path = repo.worktree_path().join(".treeboot.toml");
    write_file(&config_path, "invalid toml = [\n");
    let expected_worktree = canonical_path(repo.worktree_path());
    let expected_root = canonical_path(repo.root_path());
    let expected_config = canonical_path(&config_path);

    let report = inspect_status(StatusOptions {
        cwd: Some(repo.worktree_path().to_path_buf()),
        ..StatusOptions::default()
    })
    .expect("status should inspect without parsing config");

    assert_eq!(report.context.worktree_path, expected_worktree);
    assert_eq!(report.context.root_path, expected_root);
    assert_eq!(report.config.as_deref(), Some(expected_config.as_path()));
    let snapshot = inspect_status_snapshot(StatusOptions {
        cwd: Some(repo.worktree_path().to_path_buf()),
        ..StatusOptions::default()
    })
    .expect("status snapshot should inspect without parsing config");
    assert_eq!(snapshot.context.worktree_path, expected_worktree);
    assert_eq!(snapshot.context.root_path, expected_root);
    assert_eq!(snapshot.config.as_deref(), Some(expected_config.as_path()));
}

#[test]
fn public_api_inspect_status_should_use_explicit_environment_input() {
    let repo = git_worktree();
    let alternate_root = TempDir::new().expect("alternate root should be created");
    let expected_root = canonical_path(alternate_root.path());

    let report = inspect_status(StatusOptions {
        cwd: Some(repo.worktree_path().to_path_buf()),
        environment: EnvironmentInput {
            treeboot_root_path: Some(OsString::from(alternate_root.path())),
            conductor_default_branch: Some(OsString::from("release")),
            ..EnvironmentInput::empty()
        },
        ..StatusOptions::default()
    })
    .expect("status should inspect with explicit environment");

    assert_eq!(report.context.root_path, expected_root);
    assert_eq!(report.context.default_branch, "release");
}

#[test]
fn public_api_executor_should_skip_commands_when_requested() {
    let (_temp, context) = temp_worktree("skip-command");
    let config = Config::parse(
        Path::new(".treeboot.toml"),
        r#"commands = ["echo skipped"]"#,
        &context,
    )
    .expect("config should parse");
    let plan = ActionPlan::from_manifest(
        Path::new(".treeboot.toml"),
        &config,
        &context,
        ActionPlanOptions::default(),
    )
    .expect("manifest plan should build");

    let mut reporter = VecReporter::default();
    let report = Executor::new(ExecuteOptions {
        dry_run: true,
        skip_commands: true,
        ..ExecuteOptions::default()
    })
    .execute(&plan, &mut reporter)
    .expect("plan should execute without commands");

    assert_eq!(report.file_action_count, 0);
    assert!(reporter.events.is_empty());
}

#[test]
fn public_api_should_build_manual_file_plan_without_config_path() {
    let (_temp, context) = temp_worktree("manual-plan");
    write_file(&context.root_path.join(".env"), "TOKEN=1\n");
    let mut options = ManualFileOperationOptions::copy(vec![PathBuf::from(".env")]);
    options.target = Some(PathBuf::from("local.env"));
    options.symlinks = Some(SymlinkMode::Preserve);

    let files = FileOperation::from_manual_options(&context, options)
        .expect("manual file specs should build");

    let plan = ActionPlan::from_file_operations(
        &context,
        PlanOrigin::Manual {
            operation: FileOperationKind::Copy,
        },
        &files,
        ActionPlanOptions::default(),
    )
    .expect("manual file plan should build");

    assert_eq!(plan.context(), &context);
    assert!(matches!(
        plan.origin(),
        PlanOrigin::Manual {
            operation: FileOperationKind::Copy
        }
    ));
    assert_eq!(plan.config_path(), None);
    assert_eq!(plan.files().len(), 1);
    assert!(plan.commands().is_empty());
}

#[test]
fn public_api_file_operation_option_constructors_should_set_operation_and_sources() {
    for (options, operation) in [
        (
            ManualFileOperationOptions::copy(vec![PathBuf::from("copy")]),
            FileOperationKind::Copy,
        ),
        (
            ManualFileOperationOptions::symlink(vec![PathBuf::from("symlink")]),
            FileOperationKind::Symlink,
        ),
        (
            ManualFileOperationOptions::sync(vec![PathBuf::from("sync")]),
            FileOperationKind::Sync,
        ),
    ] {
        assert_eq!(options.operation, operation);
        assert_eq!(options.sources, vec![PathBuf::from(operation.as_str())]);
        assert_eq!(
            options,
            ManualFileOperationOptions {
                operation,
                sources: vec![PathBuf::from(operation.as_str())],
                ..ManualFileOperationOptions::default()
            }
        );
    }

    for (options, operation) in [
        (
            FileOperationOptions::copy(vec![PathBuf::from("copy")]),
            FileOperationKind::Copy,
        ),
        (
            FileOperationOptions::symlink(vec![PathBuf::from("symlink")]),
            FileOperationKind::Symlink,
        ),
        (
            FileOperationOptions::sync(vec![PathBuf::from("sync")]),
            FileOperationKind::Sync,
        ),
    ] {
        assert_eq!(options.operation, operation);
        assert_eq!(options.sources, vec![PathBuf::from(operation.as_str())]);
        assert_eq!(
            options,
            FileOperationOptions {
                operation,
                sources: vec![PathBuf::from(operation.as_str())],
                environment: EnvironmentInput::empty(),
                ..FileOperationOptions::default()
            }
        );
    }
}

#[test]
fn public_api_run_file_operation_should_apply_manual_copy() {
    let repo = git_worktree();
    write_file(&repo.root_path().join(".env"), "TOKEN=1\n");
    let mut reporter = VecReporter::default();

    let report = run_file_operation(
        {
            let mut options = FileOperationOptions::copy(vec![PathBuf::from(".env")]);
            options.cwd = Some(repo.worktree_path().to_path_buf());
            options
        },
        &mut reporter,
    )
    .expect("manual copy should run");

    assert_eq!(report.action, FileOperationAction::Applied);
    assert_eq!(
        std::fs::read_to_string(repo.worktree_path().join(".env"))
            .expect("copied file should be readable"),
        "TOKEN=1\n"
    );
}

#[test]
fn public_api_file_operation_source_candidates_should_use_explicit_environment_input() {
    let repo = git_worktree();
    let alternate_root = TempDir::new().expect("alternate root should be created");
    write_file(&alternate_root.path().join(".env"), "TOKEN=1\n");
    std::fs::create_dir_all(alternate_root.path().join("shared/nested"))
        .expect("shared directory should be created");

    let candidates = file_operation_source_candidates(FileOperationCompletionOptions {
        cwd: Some(repo.worktree_path().to_path_buf()),
        root: None,
        environment: EnvironmentInput {
            treeboot_root_path: Some(OsString::new()),
            codex_source_tree_path: Some(OsString::from(alternate_root.path())),
            ..EnvironmentInput::empty()
        },
        current: PathBuf::new(),
    });

    assert_eq!(
        candidates,
        vec![
            ".env".to_owned(),
            format!("shared{}", std::path::MAIN_SEPARATOR),
        ]
    );
}

#[test]
fn public_api_inspect_config_should_load_normalized_manifest() {
    let repo = git_worktree();
    write_file(
        &repo.worktree_path().join(".treeboot.toml"),
        "copy = [\"README.md\"]\n",
    );

    let report = inspect_config(ConfigOptions {
        cwd: Some(repo.worktree_path().to_path_buf()),
        root: None,
        environment: EnvironmentInput::empty(),
        config: None,
    })
    .expect("config should inspect");

    assert_eq!(report.config.files.len(), 1);
    assert_eq!(report.config.files[0].source, PathBuf::from("README.md"));
}

#[test]
fn public_api_file_operation_plan_should_preserve_manifest_origin() {
    let (_temp, context) = temp_worktree("manifest-file-plan");
    write_file(&context.root_path.join(".env"), "TOKEN=1\n");
    let config_path = context.worktree_path.join(".treeboot.toml");
    let files = vec![copy_spec(&context, ".env", ".env")];

    let plan = ActionPlan::from_file_operations(
        &context,
        PlanOrigin::Manifest {
            path: config_path.clone(),
        },
        &files,
        ActionPlanOptions::default(),
    )
    .expect("manifest-origin file plan should build");

    assert_eq!(plan.config_path(), Some(config_path.as_path()));
    assert!(matches!(plan.origin(), PlanOrigin::Manifest { path } if path == &config_path));
}

#[test]
fn public_api_config_load_should_report_io_errors() {
    let (_temp, context) = temp_worktree("missing-config");
    let path = context.worktree_path.join("missing.toml");
    let error = Config::load(&path, &context).expect_err("missing config should fail");

    match error {
        Error::ConfigIo {
            path: error_path, ..
        } => assert_eq!(error_path, path),
        other => panic!("expected config I/O error, got {other:?}"),
    }
}

#[test]
fn public_worktree_identity_configs_should_require_checked_construction() {
    let id = WorktreeIdConfig::new(10).expect("ID settings should be valid");
    let slug = WorktreeSlugConfig::new(64, '_').expect("slug settings should be valid");
    let id_error = WorktreeIdConfig::new(53).expect_err("oversized ID should fail");
    let slug_error = WorktreeSlugConfig::new(2, '_').expect_err("short slug should fail");

    assert_eq!(id.length(), 10);
    assert_eq!(slug.max_length(), 64);
    assert_eq!(slug.separator(), '_');
    assert!(id_error.to_string().contains("between 1 and 52"));
    assert!(slug_error.to_string().contains("at least 3"));
}
