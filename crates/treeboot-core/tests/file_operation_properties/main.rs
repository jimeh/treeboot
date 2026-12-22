//! Property tests for `sync` and `copy` on small random file trees.
//!
//! See "File operation properties" in `docs/agents/validation.md` for how to
//! reproduce a failure and what to do with it.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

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
use model::{Outcome, predict, reported_deletions};
use tree::{Fixture, Snapshot, TARGET, TARGET_PARENT, below, symlinks_supported};

/// Takes about a second on Linux, and about ten times as long on the slowest CI
/// runners.
const CASES: u32 = 96;
/// Reaches every situation in `labels.rs`.
const SEED: u64 = 319;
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
    let property = |case: &Case| {
        let fixture = Fixture::new(&case.source, &case.target);
        let before = fixture.snapshot();

        let result = run(&fixture, case, true);

        before.expect(&fixture.snapshot(), "the dry run changed something")?;
        match (predict(case), result) {
            (Outcome::Success(_), Err(error)) => Err(format!("the dry run failed: {error}")),
            (Outcome::Failure, Ok(_)) => Err("the dry run missed a failure".into()),
            _ => Ok(()),
        }
    };
    // The cases that the coverage test counts. A failure that a real run finds
    // too late may leave no trace there, depending on the directory order.
    check_all("a_dry_run_should_touch_nothing", sync_case(), property);
    check_all("a_dry_run_should_touch_nothing", copy_case(), property);
}

#[test]
fn a_dry_run_should_report_what_the_run_does() {
    check(
        "a_dry_run_should_report_what_the_run_does",
        any_case(),
        |case| {
            let fixture = Fixture::new(&case.source, &case.target);
            let dry_run = run(&fixture, case, true);

            let Ok(applied) = run(&fixture, case, false) else {
                return Ok(());
            };

            let planned = dry_run.map_err(|error| format!("only the dry run failed: {error}"))?;
            let planned: Vec<_> = planned.into_iter().map(as_applied).collect();
            if planned == applied {
                Ok(())
            } else {
                Err(format!(
                    "the dry run reported {planned:#?}\n\nbut the run reported {applied:#?}"
                ))
            }
        },
    );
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
        (Outcome::Success(tree), Ok(events)) => {
            if case.source.is_empty() {
                return before.expect(&after, "a missing source changed something");
            }
            let actual = after.retain(|path| path.starts_with(TARGET));
            Snapshot::expected_target(&tree)
                .expect(&actual, "the target differs from the model")?;
            expect_deletions(&reported_deletions(&case.target, &tree), &events)
        }
        (Outcome::Success(_), Err(error)) => Err(format!(
            "expected success, but the operation failed: {error}"
        )),
        (Outcome::Failure, Ok(_)) => {
            let changes = before.expect(&after, "changes").err().unwrap_or_default();
            Err(format!(
                "expected a failure, but the operation succeeded; {changes}"
            ))
        }
        (Outcome::Failure, Err(error)) => {
            before.expect(&after, &format!("changes before the failure \"{error}\""))
        }
    }
}

fn expect_deletions(expected: &[PathBuf], events: &[OutputEvent]) -> Result<(), String> {
    let expected: Vec<_> = expected
        .iter()
        .map(|path| {
            below(TARGET, path)
                .strip_prefix("worktree")
                .expect("target should be in the worktree")
                .to_path_buf()
        })
        .collect();
    let mut reported: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            OutputEvent::FileDeleted { path } => Some(path.clone()),
            _ => None,
        })
        .collect();
    reported.sort();
    if reported == expected {
        Ok(())
    } else {
        Err(format!(
            "expected the reported deletions {expected:?}, but got {reported:?}"
        ))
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
///
/// Skips the cases that a known bug keeps from succeeding.
fn check(
    test: &str,
    cases: impl Strategy<Value = Case>,
    property: impl Fn(&Case) -> Result<(), String>,
) {
    check_except(test, cases, known_bug, property);
}

/// Like [`check`], for properties that no known bug affects.
fn check_all(
    test: &str,
    cases: impl Strategy<Value = Case>,
    property: impl Fn(&Case) -> Result<(), String>,
) {
    check_except(test, cases, |_| None, property);
}

fn check_except(
    test: &str,
    cases: impl Strategy<Value = Case>,
    skip: impl Fn(&Case) -> Option<&'static str>,
    property: impl Fn(&Case) -> Result<(), String>,
) {
    let cases = cases.prop_map(|case| {
        if symlinks_supported() {
            case
        } else {
            case.without_links()
        }
    });
    let config = contextualize_config(default_config());
    let (seed, count) = (config.rng_seed, config.cases);
    let skipped = RefCell::new(BTreeMap::<_, u32>::new());

    let result = TestRunner::new(config).run(&cases, |case| {
        if let Some(bug) = skip(&case) {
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
            "{reason}\n\nsmallest failing case:\n{case:?}\n\nreproduce in a POSIX shell with:\n\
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

/// Returns the event that a real run reports for a planned change.
fn as_applied(event: OutputEvent) -> OutputEvent {
    match event {
        OutputEvent::FileWouldApply {
            operation,
            source,
            target,
        } => OutputEvent::FileApplied {
            operation,
            source,
            target,
        },
        OutputEvent::FileMetadataWouldApply { source, target } => {
            OutputEvent::FileMetadataApplied { source, target }
        }
        OutputEvent::FileWouldDelete { path } => OutputEvent::FileDeleted { path },
        OutputEvent::FileWouldSkip {
            operation,
            target,
            reason,
        } => OutputEvent::FileSkipped {
            operation,
            target,
            reason,
        },
        event => event,
    }
}

/// Everything but the target. Directory times stay in the comparison except in
/// the worktree, where creating the target changes its parents.
fn outside_target(snapshot: Snapshot) -> Snapshot {
    snapshot
        .without_directory_times("worktree")
        .retain(|path| !path.starts_with(TARGET))
}
