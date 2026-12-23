use std::cell::{Cell, RefCell};
use std::fs::FileTimes;
use std::io::Write;
use std::time::{Duration, UNIX_EPOCH};

#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, PermissionsExt};
#[cfg(unix)]
use std::path::PathBuf;

use super::*;
use crate::file_system::test_support::{
    CONTENT_LEN, COPY, Fixture, Target, assert_io_error, source,
};
#[cfg(unix)]
use crate::test_support::{FOREIGN_FILE, foreign_owner_error, symlink_dir};

/// One of each error that [`fill_file`] returns, and its message.
fn fill_errors(target_path: &Path) -> [(Error, String); 2] {
    let source = || io::Error::new(io::ErrorKind::BrokenPipe, "failed");
    [
        (
            io_error(COPY, target_path, source()),
            format!("copy file operation failed at {target_path:?}: failed"),
        ),
        (
            Error::Output { source: source() },
            "failed to write output: failed".to_owned(),
        ),
    ]
}

/// Creates the target, writes to it, and then fails with `error`.
fn fail_after_creation(fixture: &Fixture, error: Error, before_failing: impl FnOnce()) -> Error {
    fail_in_worktree(fixture, &fixture.worktree(), error, before_failing)
}

fn fail_in_worktree(
    fixture: &Fixture,
    worktree_path: &Path,
    error: Error,
    before_failing: impl FnOnce(),
) -> Error {
    let options = new_file_options(&fixture.source_metadata(), MetadataPolicy::default());
    create_and_fill(
        COPY,
        &options,
        &fixture.target(),
        worktree_path,
        |mut file| {
            file.write_all(b"partial").expect("file should be written");
            before_failing();
            Err::<(), _>(error)
        },
    )
    .expect_err("creation should fail")
}

#[test]
fn failed_creation_should_remove_the_file() {
    let fixture = Fixture::new(Target::Missing);
    let written = Cell::new(None);
    let end = || {
        written.set(Some(fs::metadata(fixture.target())?.len()));
        Err(io::Error::other("read failed"))
    };

    let result = fixture.write(
        source(end, fixture.source_metadata()),
        MetadataPolicy::default(),
        None,
    );

    assert_eq!(assert_io_error(result, &fixture.target()), "read failed");
    assert_eq!(written.get(), Some(CONTENT_LEN));
    assert!(fixture.names().is_empty());

    for (error, message) in fill_errors(&fixture.target()) {
        let error = fail_after_creation(&fixture, error, || {
            assert_eq!(fixture.names(), ["target"]);
        });

        assert_eq!(error.to_string(), message);
        assert!(fixture.names().is_empty(), "{message}");
    }
}

#[test]
fn existing_entry_should_be_refused_and_kept() {
    for target in [
        Target::File,
        Target::FileLink,
        Target::DirectoryLink,
        Target::Directory,
    ] {
        let fixture = Fixture::new(target);
        let before = fixture.state();

        let result = create_file(
            COPY,
            source(|| Ok(0), fixture.source_metadata()),
            &fixture.target(),
            &fixture.worktree(),
            MetadataPolicy::default(),
            None,
        );

        assert_io_error(result, &fixture.target());
        assert_eq!(fixture.state(), before, "{target:?}");
        fixture.assert_linked_untouched();
    }
}

#[test]
fn entry_that_took_the_path_should_be_left_alone() {
    for target in [
        Target::Missing,
        Target::File,
        Target::ReadOnlyFile,
        Target::FileLink,
        Target::DirectoryLink,
        Target::Directory,
    ] {
        for fails in [true, false] {
            let fixture = Fixture::new(Target::Missing);
            // `FileLink` then leads to the file that is being written.
            let moved = fixture.temp.path().join("linked/file");
            let before = RefCell::new(None);
            let end = || {
                fs::rename(fixture.target(), &moved)?;
                fixture.place(target);
                before.replace(Some(fixture.state()));
                if fails {
                    return Err(io::Error::other("read failed"));
                }
                Ok(0)
            };

            let result = fixture.write(
                source(end, fixture.source_metadata()),
                MetadataPolicy::default(),
                None,
            );

            assert_eq!(
                Some(fixture.state()),
                before.take(),
                "{target:?}, fails: {fails}"
            );
            let content = fs::read(&moved).expect("moved file should be kept");
            assert_eq!(content.len() as u64, CONTENT_LEN);
            if fails {
                assert_eq!(assert_io_error(result, &fixture.target()), "read failed");
            } else {
                result.expect("copy should succeed");
                let modified = |metadata: Metadata| metadata.modified().ok();
                assert_eq!(
                    fs::metadata(&moved).ok().and_then(modified),
                    modified(fixture.source_metadata())
                );
            }
        }
    }
}

/// Makes removing the target fail, in the way that `cause` names. The returned
/// handle has to stay open for that.
#[cfg(unix)]
fn prevent_removal(fixture: &Fixture, cause: &str) -> Option<File> {
    let set_mode = |mode| {
        fs::set_permissions(fixture.worktree(), fs::Permissions::from_mode(mode))
            .expect("worktree mode should be set");
    };
    match cause {
        "removal" => set_mode(0o555),
        "identity" => set_mode(0o444),
        "ancestors" => {
            let moved = fixture.temp.path().join("moved");
            fs::rename(fixture.worktree(), &moved).expect("worktree should move");
            symlink_dir(&moved, fixture.worktree()).expect("worktree should become a link");
        }
        _ => unreachable!("unknown cause"),
    }
    None
}

#[cfg(windows)]
fn prevent_removal(fixture: &Fixture, _cause: &str) -> Option<File> {
    use std::os::windows::fs::OpenOptionsExt;

    const FILE_SHARE_READ_AND_WRITE: u32 = 3;
    let file = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ_AND_WRITE)
        .open(fixture.target())
        .expect("target should open");
    Some(file)
}

#[test]
fn failed_removal_should_be_added_to_the_original_error() {
    #[cfg(unix)]
    let causes = [
        ("removal", "Permission denied"),
        ("identity", "Permission denied"),
        ("ancestors", "target parent is a symlink"),
    ];
    #[cfg(windows)]
    let causes = [("removal", "os error 32")];

    for (cause, reason) in causes {
        for variant in 0..2 {
            let fixture = Fixture::new(Target::Missing);
            #[cfg(unix)]
            if cause != "ancestors" && fixture.source_metadata().uid() == 0 {
                // Modes do not stop root.
                continue;
            }
            let target = fixture.target();
            let [io, output] = fill_errors(&target);
            let ((error, message), file) = if variant == 0 {
                (io, "the incomplete file".to_owned())
            } else {
                (output, format!("the incomplete file {target:?}"))
            };
            let held = Cell::new(None);

            let error = fail_after_creation(&fixture, error, || {
                held.set(prevent_removal(&fixture, cause));
            });

            #[cfg(unix)]
            fs::set_permissions(fixture.worktree(), fs::Permissions::from_mode(0o755))
                .expect("worktree mode should be restored");
            assert_eq!(
                fs::read_to_string(&target).expect("file should be left"),
                "partial"
            );
            let shown = error.to_string();
            let start =
                format!("{message}; {file} could not be removed, remove it before trying again: ");
            assert!(shown.starts_with(&start), "{cause}: {shown}");
            assert!(shown[start.len()..].contains(reason), "{cause}: {shown}");
            match error {
                Error::FileOperationIo { source, .. } | Error::Output { source } => {
                    assert_eq!(source.kind(), io::ErrorKind::BrokenPipe);
                }
                other => panic!("unexpected error: {other:?}"),
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn file_that_moved_with_its_parent_should_be_left_alone() {
    // Whether the worktree's alias exists when the file is created and when it is
    // removed, and whether a link to the moved parent takes its place.
    for (alias_before, alias_after, linked) in [
        (true, true, false),
        (true, false, true),
        (false, true, true),
    ] {
        let fixture = Fixture::new(Target::Missing);
        let moved = fixture.temp.path().join("moved");
        let alias = fixture.temp.path().join("alias");
        let resolved = fs::canonicalize(fixture.worktree()).expect("worktree should resolve");
        if alias_before {
            symlink_dir(&resolved, &alias).expect("alias should be created");
        }
        let (error, message) = fill_errors(&fixture.target()).into_iter().next().unwrap();

        let error = fail_in_worktree(&fixture, &alias, error, || {
            if alias_before && !alias_after {
                fs::remove_file(&alias).expect("alias should be removed");
            } else if !alias_before && alias_after {
                symlink_dir(&resolved, &alias).expect("alias should be created");
            }
            fs::rename(fixture.worktree(), &moved).expect("worktree should move");
            if linked {
                symlink_dir(&moved, fixture.worktree()).expect("worktree should become a link");
            }
        });

        let shown = error.to_string();
        if linked {
            assert!(shown.contains("target parent is a symlink"), "{shown}");
        } else {
            assert_eq!(shown, message);
        }
        assert_eq!(
            fs::read_to_string(moved.join("target")).expect("file should be left"),
            "partial"
        );
    }
}

#[test]
fn new_file_should_get_content_times_and_read_only_state() {
    let modified = UNIX_EPOCH + Duration::from_secs(1_200_000_000);

    for target in [Target::Missing, Target::File] {
        let fixture = Fixture::new(target);
        let source_path = fixture.temp.path().join("source");
        let mut permissions = fixture.source_metadata().permissions();
        permissions.set_readonly(true);
        File::options()
            .write(true)
            .open(&source_path)
            .and_then(|file| file.set_times(FileTimes::new().set_modified(modified)))
            .and_then(|()| fs::set_permissions(&source_path, permissions))
            .expect("source metadata should be set");

        fixture
            .write(
                source(|| Ok(0), fixture.source_metadata()),
                MetadataPolicy::default(),
                None,
            )
            .expect("source should be copied");

        fixture.assert_only_target_with(&"x".repeat(CONTENT_LEN as usize));
        let metadata = fs::metadata(fixture.target()).expect("target should exist");
        assert_eq!(metadata.modified().ok(), Some(modified), "{target:?}");
        assert!(metadata.permissions().readonly(), "{target:?}");
    }
}

/// Compression and sparseness are attributes too, but cannot be set like them.
#[cfg(windows)]
#[test]
fn copy_should_accept_attributes_that_it_cannot_set() {
    use std::os::windows::fs::MetadataExt;
    use std::process::Command;

    const HIDDEN: u32 = 0x2;
    const SPARSE: u32 = 0x200;
    const COMPRESSED: u32 = 0x800;

    for target in [Target::Missing, Target::File] {
        let fixture = Fixture::new(target);
        let source_path = fixture.temp.path().join("source");
        for command in [
            &["fsutil", "sparse", "setflag"][..],
            &["compact", "/c"],
            &["attrib", "+h"],
        ] {
            let output = Command::new(command[0])
                .args(&command[1..])
                .arg(&source_path)
                .output()
                .expect("command should run");
            assert!(output.status.success(), "{command:?}: {output:?}");
        }
        let source_metadata = fixture.source_metadata();
        let expected = HIDDEN | SPARSE | COMPRESSED;
        assert_eq!(source_metadata.file_attributes() & expected, expected);

        fixture
            .write(
                source(|| Ok(0), source_metadata),
                MetadataPolicy::default(),
                None,
            )
            .expect("source should be copied");

        let copied = fs::metadata(fixture.target()).expect("target should exist");
        assert_ne!(copied.file_attributes() & HIDDEN, 0, "{target:?}");
    }
}

#[cfg(unix)]
#[test]
fn unfinished_file_should_not_be_readable_more_widely_than_the_target() {
    let mode = |path: &Path| {
        let metadata = fs::metadata(path).expect("metadata should be readable");
        metadata.permissions().mode() & 0o7777
    };

    for target in [Target::Missing, Target::File] {
        for (source_mode, preserved) in [(0o604, true), (0o004, true), (0o604, false)] {
            let fixture = Fixture::new(target);
            let source_path = fixture.temp.path().join("source");
            fs::set_permissions(&source_path, fs::Permissions::from_mode(source_mode))
                .expect("source mode should be set");
            let sibling = fixture.temp.path().join("sibling");
            fs::write(&sibling, "").expect("sibling should be written");
            let (unfinished_mode, final_mode) = if preserved {
                (0o200 | (source_mode & 0o400), source_mode)
            } else {
                (mode(&sibling), mode(&sibling))
            };
            let end = || {
                assert_eq!(mode(&fixture.unfinished()), unfinished_mode, "{target:?}");
                Ok(0)
            };

            fixture
                .write(
                    source(end, fixture.source_metadata()),
                    MetadataPolicy {
                        permissions: preserved,
                        ..MetadataPolicy::default()
                    },
                    None,
                )
                .expect("source should be copied");

            assert_eq!(mode(&fixture.target()), final_mode, "{target:?}");
        }
    }
}

/// With permissions ignored, the group can read the unfinished file.
#[cfg(unix)]
#[test]
fn unfinished_file_should_have_its_group_before_its_content() {
    use std::os::unix::fs::chown;

    for target in [Target::Missing, Target::File] {
        let fixture = Fixture::new(target);
        let groups = std::process::Command::new("id")
            .arg("-G")
            .output()
            .expect("id should run");
        let own_group = fixture.source_metadata().gid();
        let source_path = fixture.temp.path().join("source");
        let Some(other_group) = String::from_utf8_lossy(&groups.stdout)
            .split_whitespace()
            .filter_map(|group| group.parse().ok())
            .find(|group| *group != own_group && chown(&source_path, None, Some(*group)).is_ok())
        else {
            // This user cannot give the source another group.
            return;
        };
        let unfinished_group = Cell::new(None);
        let end = || {
            unfinished_group.set(Some(fs::metadata(fixture.unfinished())?.gid()));
            Ok(0)
        };

        fixture
            .write(
                source(end, fixture.source_metadata()),
                MetadataPolicy {
                    permissions: false,
                    ..MetadataPolicy::default()
                },
                None,
            )
            .expect("source should be copied");

        assert_eq!(unfinished_group.get(), Some(other_group), "{target:?}");
    }
}

/// A denied owner is a warning. Any other failure, including one to report the
/// warning, leaves things as they were.
#[cfg(unix)]
#[test]
fn only_a_denied_owner_should_keep_the_new_file() {
    use crate::OutputEvent;

    struct OwnershipReporter {
        warned: Vec<PathBuf>,
        fail: bool,
    }

    impl Reporter for OwnershipReporter {
        fn report(&mut self, event: OutputEvent) -> io::Result<()> {
            if let OutputEvent::OwnershipWarning { path, .. } = event {
                self.warned.push(path);
            }
            if self.fail {
                return Err(io::Error::other("report failed"));
            }
            Ok(())
        }
    }

    let foreign = fs::metadata(FOREIGN_FILE).expect("foreign file should exist");
    for target in [Target::Missing, Target::File] {
        for fail in [true, false] {
            let fixture = Fixture::new(target);
            let Some(owner_error) = foreign_owner_error(fixture.temp.path()) else {
                // This user can give files away, so there is no warning.
                return;
            };
            let denied = owner_error == io::ErrorKind::PermissionDenied;
            let before = fixture.state();
            let mut reporter = OwnershipReporter {
                warned: Vec::new(),
                fail,
            };

            let result = fixture.write(
                source(|| Ok(0), foreign.clone()),
                MetadataPolicy::default(),
                Some(&mut reporter),
            );

            if !denied {
                assert_io_error(result, &fixture.target());
                assert_eq!(fixture.state(), before);
                continue;
            }
            assert_eq!(reporter.warned, [fixture.target()]);
            if fail {
                assert!(matches!(result, Err(Error::Output { .. })), "{result:?}");
                assert_eq!(fixture.state(), before);
            } else {
                let warning = result.expect("source should be copied");
                assert_eq!(warning.map(|warning| warning.path), Some(fixture.target()));
                fixture.assert_only_target_with(&"x".repeat(CONTENT_LEN as usize));
            }
        }
    }
}
