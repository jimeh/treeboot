//! Property tests for `sync` and `copy` on small random file trees.
//!
//! See "File operation properties" in `docs/agents/validation.md` for how to
//! reproduce a failure and what to do with it.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;

use proptest::strategy::Strategy;
use proptest::test_runner::{
    Config, RngSeed, TestCaseError, TestError, TestRunner, contextualize_config,
};
use treeboot_core::{
    ActionPlan, ActionPlanOptions, Environment, ExecuteOptions, Executor, FileOperation,
    OutputEvent, PlanOrigin, Reporter, Worktree,
};

mod case;
mod known_bugs;
mod labels;
mod model;
mod tree;

use case::{Case, any_case, copy_case, sync_case};
use known_bugs::known_bug;
use model::{Outcome, predict};
use tree::{Fixture, Snapshot, TARGET, TARGET_PARENT};

const CASES: u32 = 256;
/// Reaches every situation in `labels.rs`, and also bugs 1, 2, 3, and 8 in
/// `known_bugs.rs`.
const SEED: u64 = 5;
/// Bounds the search for a smaller failing case, so that a failure on a slow
/// machine is reported instead of running into the time limit of a CI job.
const MAX_SHRINK_MILLISECONDS: u32 = 60_000;

#[test]
fn a_second_identical_run_should_change_nothing() {
    check(
        "a_second_identical_run_should_change_nothing",
        any_case(),
        |case| {
            let fixture = Fixture::new(&case.source, &case.target);
            if run(&fixture, case, false).is_err() {
                return Ok(());
            }
            fixture.freeze_directory_times();
            // A forced copy writes every file again.
            let rewrites = !case.is_sync() && case.force();
            let snapshot = || {
                let snapshot = fixture.snapshot();
                if rewrites {
                    snapshot.without_directory_times("")
                } else {
                    snapshot
                }
            };
            let before = snapshot();

            let second = run(&fixture, case, false);

            before.expect(&snapshot(), "the second run changed something")?;
            let expect_failure = case.strict() && !case.source.is_empty();
            match second {
                Err(_) if expect_failure => Ok(()),
                Err(error) => Err(format!("the second run failed: {error}")),
                Ok(_) if expect_failure => Err("the second strict copy succeeded".into()),
                Ok(_) if rewrites => Ok(()),
                Ok(events) => match events.iter().find(|event| reports_change(event)) {
                    Some(event) => Err(format!("the second run reported a change: {event:?}")),
                    None => Ok(()),
                },
            }
        },
    );
}

#[test]
fn a_dry_run_should_touch_nothing() {
    check("a_dry_run_should_touch_nothing", any_case(), |case| {
        let fixture = Fixture::new(&case.source, &case.target);
        let before = fixture.snapshot();

        let _ = run(&fixture, case, true);

        before.expect(&fixture.snapshot(), "the dry run changed something")
    });
}

#[test]
fn sync_should_never_change_an_ignored_path() {
    check(
        "sync_should_never_change_an_ignored_path",
        sync_case(),
        |case| {
            let fixture = Fixture::new(&case.source, &case.target);
            let ignored = |snapshot: Snapshot| {
                snapshot.without_directory_times("").retain(|path| {
                    path.strip_prefix(TARGET).is_ok_and(|path| {
                        case.target.contains_key(path) && case.is_ignored(&case.target, path)
                    })
                })
            };
            let before = ignored(fixture.snapshot());

            let _ = run(&fixture, case, false);

            before.expect(
                &ignored(fixture.snapshot()),
                "sync changed an ignored target path",
            )
        },
    );
}

#[test]
fn nothing_outside_the_target_should_change() {
    check(
        "nothing_outside_the_target_should_change",
        any_case(),
        |case| {
            let fixture = Fixture::new(&case.source, &case.target);
            let before = outside_target(fixture.snapshot());
            // Applying the operation creates the target's missing parent.
            let had_parent = before.contains(TARGET_PARENT);

            let _ = run(&fixture, case, false);

            let after = outside_target(fixture.snapshot())
                .retain(|path| had_parent || path != Path::new(TARGET_PARENT));
            before.expect(&after, "a path outside the target changed")
        },
    );
}

#[test]
fn sync_should_match_the_spec_model() {
    check(
        "sync_should_match_the_spec_model",
        sync_case(),
        matches_model,
    );
}

#[test]
fn copy_should_match_the_spec_model() {
    check(
        "copy_should_match_the_spec_model",
        copy_case(),
        matches_model,
    );
}

fn matches_model(case: &Case) -> Result<(), String> {
    let fixture = Fixture::new(&case.source, &case.target);
    let before = fixture.snapshot();

    let result = run(&fixture, case, false);

    let after = fixture.snapshot();
    match (predict(case), result) {
        (Outcome::Success(tree), Ok(_)) => {
            if case.source.is_empty() {
                return before.expect(&after, "a missing source changed something");
            }
            let actual = after.retain(|path| path.starts_with(TARGET));
            Snapshot::expected_target(&tree).expect(&actual, "the target differs from the model")
        }
        (Outcome::Success(_), Err(error)) => Err(format!(
            "expected success, but the operation failed: {error}"
        )),
        (Outcome::Failure { .. }, Ok(_)) => {
            let changes = before.expect(&after, "changes").err().unwrap_or_default();
            Err(format!(
                "expected a failure, but the operation succeeded; {changes}"
            ))
        }
        (Outcome::Failure { before_changes }, Err(error)) => {
            if before_changes {
                before.expect(&after, &format!("changes before the failure \"{error}\""))
            } else {
                Ok(())
            }
        }
    }
}

/// Checks the generator instead of treeboot: the cases that the two model tests
/// run by default have to contain every interesting situation.
#[test]
fn generated_cases_should_cover_every_situation() {
    labels::check_coverage(&default_config(), sync_case(), copy_case());
}

fn default_config() -> Config {
    Config {
        cases: CASES,
        rng_seed: RngSeed::Fixed(SEED),
        failure_persistence: None,
        max_shrink_iters: 20_000,
        max_shrink_time: MAX_SHRINK_MILLISECONDS,
        ..Config::default()
    }
}

/// Runs a property on random cases and reports the smallest failing one.
fn check(
    test: &str,
    cases: impl Strategy<Value = Case>,
    property: impl Fn(&Case) -> Result<(), String>,
) {
    let config = contextualize_config(default_config());
    let (seed, count) = (config.rng_seed, config.cases);
    let skipped = RefCell::new(BTreeMap::<_, u32>::new());

    let result = TestRunner::new(config).run(&cases, |case| {
        if let Some(bug) = known_bug(&case) {
            *skipped.borrow_mut().entry(bug).or_default() += 1;
            return Ok(());
        }
        property(&case).map_err(TestCaseError::fail)
    });

    for (bug, skipped) in skipped.into_inner() {
        println!("{test}: skipped {skipped} of {count} cases for known bug {bug}");
    }
    match result {
        Ok(()) => {}
        Err(TestError::Abort(reason)) => panic!("could not generate cases: {reason}"),
        Err(TestError::Fail(reason, case)) => panic!(
            "{reason}\n\nsmallest failing case:\n{case:?}\n\nreproduce with:\n\
             PROPTEST_RNG_SEED={seed} PROPTEST_CASES={count} cargo test -p treeboot-core \
             --test file_operation_properties --locked -- --exact {test}\n"
        ),
    }
}

/// Runs the case's operation and returns its verbose events.
fn run(fixture: &Fixture, case: &Case, dry_run: bool) -> treeboot_core::Result<Vec<OutputEvent>> {
    let context = Worktree::from_parts(
        fixture.path("root"),
        fixture.path("worktree"),
        "main".to_owned(),
        Environment::default(),
    );
    let options = case.options();
    let origin = PlanOrigin::Manual {
        operation: options.operation,
    };
    let files = FileOperation::from_manual_options(&context, options)?;
    let plan_options = ActionPlanOptions {
        strict: case.strict(),
        ..ActionPlanOptions::default()
    };
    let plan = ActionPlan::from_file_operations(&context, origin, &files, plan_options)?;
    let mut events = Events::default();
    Executor::new(ExecuteOptions {
        strict: case.strict(),
        force: case.force(),
        dry_run,
        verbose: true,
        skip_commands: true,
    })
    .execute_files(&plan, &mut events)?;
    Ok(events.0)
}

#[derive(Default)]
struct Events(Vec<OutputEvent>);

impl Reporter for Events {
    fn report(&mut self, event: OutputEvent) -> std::io::Result<()> {
        self.0.push(event);
        Ok(())
    }
}

const fn reports_change(event: &OutputEvent) -> bool {
    matches!(
        event,
        OutputEvent::FileApplied { .. }
            | OutputEvent::FileMetadataApplied { .. }
            | OutputEvent::FileDeleted { .. }
    )
}

/// Everything but the target. Directory times stay in the comparison except in
/// the worktree, where creating the target changes its parents.
fn outside_target(snapshot: Snapshot) -> Snapshot {
    snapshot
        .without_directory_times("worktree")
        .retain(|path| !path.starts_with(TARGET))
}
