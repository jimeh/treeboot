use std::cell::Cell;
use std::fs::File;

use tempfile::TempDir;

use super::*;
use crate::Error;
use crate::file_system::test_support::{
    CONTENT_LEN, COPY, Fixture, Target, assert_io_error, source,
};
use crate::test_support::{case_aliases, symlink_dir, symlink_file, unicode_aliases};

impl Fixture {
    fn stage_file(&self, content: &str) -> StagedEntry {
        StagedEntry::create(&self.target(), |path| {
            File::create_new(path)?;
            fs::write(path, content)
        })
        .expect("entry should be staged")
        .0
    }
}

/// A rename that fails on the given calls, counted from 1.
fn failing_rename(failing: &'static [usize]) -> impl Fn(&Path, &Path) -> io::Result<()> {
    let calls = Cell::new(0);
    move |from, to| {
        calls.set(calls.get() + 1);
        if failing.contains(&calls.get()) {
            return Err(io::Error::other(format!("rename {} failed", calls.get())));
        }
        fs::rename(from, to)
    }
}

#[track_caller]
fn assert_conflict<T: std::fmt::Debug>(
    result: Result<T>,
    expected_path: &Path,
    expected_message: &str,
) {
    match result {
        Err(Error::FileOperationConflict { path, message, .. }) => {
            assert_eq!(path, expected_path);
            assert_eq!(message, expected_message);
        }
        other => panic!("expected a conflict, got {other:?}"),
    }
}

#[test]
fn failed_copy_should_keep_the_target() {
    for target in [Target::File, Target::FileLink] {
        for fails_while_reading in [true, false] {
            let fixture = Fixture::new(target);
            let before = fixture.state();
            let written = Cell::new(None);
            let end = || {
                if let Some(staged) = fixture.staged() {
                    written.set(Some(fs::metadata(&staged)?.len()));
                    if !fails_while_reading {
                        // Publishing the finished file then fails.
                        fs::remove_file(&staged)?;
                    }
                }
                if fails_while_reading {
                    return Err(io::Error::other("read failed"));
                }
                Ok(0)
            };

            let result = replace_file(
                COPY,
                source(end, fixture.source_metadata()),
                &fixture.target(),
                &fixture.worktree(),
                MetadataPolicy::default(),
                None,
            );

            assert_eq!(fixture.state(), before, "{target:?}, {fails_while_reading}");
            assert_io_error(result, &fixture.target());
            assert_eq!(written.get(), Some(CONTENT_LEN));
        }
    }
}

#[test]
fn failed_link_or_publish_should_keep_the_target() {
    for target in [Target::File, Target::FileLink] {
        let fixture = Fixture::new(target);
        let before = fixture.state();

        let result = replace_with_symlink(
            COPY,
            Path::new("not\0allowed"),
            false,
            &fixture.target(),
            &fixture.worktree(),
        );
        assert_io_error(result, &fixture.target());
        assert_eq!(fixture.state(), before, "{target:?}");

        let staged = fixture.stage_file("new");
        let result = publish(
            COPY,
            staged,
            &fixture.target(),
            &fixture.worktree(),
            &failing_rename(&[1, 2]),
        );
        assert_io_error(result, &fixture.target());
        assert_eq!(fixture.state(), before, "{target:?}");
    }
}

#[test]
fn staged_entry_should_not_take_an_existing_name() {
    let fixture = Fixture::new(Target::File);
    let [file, link, free] = ["file", "link", "free"].map(|name| fixture.worktree().join(name));
    fs::write(&file, "mine").expect("file should be written");
    symlink_file("missing", &link).expect("link should be created");
    let options = new_file_options(&fixture.source_metadata(), MetadataPolicy::default());
    let create_file = |path: &Path| options.open(path).map(drop);
    let create_link = |path: &Path| create_symlink_impl(Path::new("new"), path, false);

    for create in [
        &create_file as &dyn Fn(&Path) -> io::Result<()>,
        &create_link,
    ] {
        let create_named = |names: &[&str]| {
            create_with_free_name(&fixture.target(), names.iter().map(Into::into), create)
        };

        let (path, ()) = create_named(&["file", "link", "free"]).expect("a name should be free");
        assert_eq!(path, free);
        fs::remove_file(&free).expect("new entry should exist");
        let error = create_named(&["file", "link"]).expect_err("no name should be free");
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);

        assert_eq!(
            fs::read_to_string(&file).expect("file should exist"),
            "mine"
        );
        assert_eq!(
            fs::read_link(&link).expect("link should exist"),
            Path::new("missing")
        );
        assert_eq!(fixture.names().len(), 3);
    }

    let names = temporary_names().collect::<std::collections::HashSet<_>>();
    assert_eq!(names.len(), NAME_ATTEMPTS);
}

#[test]
fn parent_swapped_for_a_link_before_publishing_should_be_refused() {
    let fixture = Fixture::new(Target::File);
    let staged = fixture.stage_file("new");
    let moved = fixture.temp.path().join("moved");
    fs::rename(fixture.worktree(), &moved).expect("worktree should move");
    symlink_dir(fixture.temp.path().join("linked"), fixture.worktree())
        .expect("worktree should become a link");

    let result = publish(
        COPY,
        staged,
        &fixture.target(),
        &fixture.worktree(),
        &rename_entry,
    );

    assert_conflict(result, &fixture.worktree(), "target parent is a symlink");
    fixture.assert_linked_untouched();
    assert_eq!(
        fs::read_to_string(moved.join("target")).expect("target should be kept"),
        "old"
    );
}

#[test]
fn target_directory_should_be_refused_and_kept() {
    let fixture = Fixture::new(Target::Directory);
    let (target, worktree) = (fixture.target(), fixture.worktree());

    let copied = replace_file(
        COPY,
        source(|| Ok(0), fixture.source_metadata()),
        &target,
        &worktree,
        MetadataPolicy::default(),
        None,
    );
    assert_conflict(copied, &target, "target is a directory");
    let linked = replace_with_symlink(COPY, Path::new("new"), false, &target, &worktree);
    assert_conflict(linked, &target, "target is a directory");
    let staged = fixture.stage_file("new");
    let exchanged = publish_by_exchange(COPY, staged, &target, &rename_entry);
    assert_conflict(exchanged, &target, "target is a directory");

    assert_eq!(fixture.names(), ["target"]);
    assert_eq!(
        fs::read_to_string(target.join("file")).expect("directory should be kept"),
        "kept"
    );
}

/// On Windows, most of these cannot be replaced with a plain rename.
#[test]
fn replacement_should_accept_read_only_files_and_links() {
    for target in [
        Target::File,
        Target::ReadOnlyFile,
        Target::FileLink,
        Target::DirectoryLink,
    ] {
        let fixture = Fixture::new(target);
        replace_file(
            COPY,
            source(|| Ok(0), fixture.source_metadata()),
            &fixture.target(),
            &fixture.worktree(),
            MetadataPolicy::default(),
            None,
        )
        .unwrap_or_else(|error| panic!("{target:?} should be replaced: {error}"));
        fixture.assert_only_target_with(&"x".repeat(CONTENT_LEN as usize));

        let fixture = Fixture::new(target);
        let directory = fixture.temp.path().join("directory");
        fs::create_dir(&directory).expect("directory should be created");
        replace_with_symlink(
            COPY,
            &directory,
            true,
            &fixture.target(),
            &fixture.worktree(),
        )
        .unwrap_or_else(|error| panic!("{target:?} should be replaced: {error}"));
        assert_eq!(fixture.names(), ["target"]);
        assert_eq!(fs::read_link(fixture.target()).ok(), Some(directory));
        assert!(fixture.target().is_dir());
        fixture.assert_linked_untouched();

        let fixture = Fixture::new(target);
        let staged = fixture.stage_file("new");
        publish_by_exchange(COPY, staged, &fixture.target(), &rename_entry)
            .unwrap_or_else(|error| panic!("{target:?} should be exchanged: {error}"));
        fixture.assert_only_target_with("new");
    }
}

#[test]
fn failed_exchange_should_restore_the_target() {
    for target in [Target::ReadOnlyFile, Target::DirectoryLink] {
        for (failing, reason) in [(&[1][..], "rename 1 failed"), (&[2][..], "rename 2 failed")] {
            let fixture = Fixture::new(target);
            let before = fixture.state();
            let staged = fixture.stage_file("new");

            let result =
                publish_by_exchange(COPY, staged, &fixture.target(), &failing_rename(failing));

            assert_eq!(assert_io_error(result, &fixture.target()), reason);
            assert_eq!(fixture.state(), before, "{target:?}");
        }
    }
}

#[test]
fn failed_restore_should_keep_and_name_the_old_entry() {
    let fixture = Fixture::new(Target::File);
    let staged = fixture.stage_file("new");

    let result = publish_by_exchange(COPY, staged, &fixture.target(), &failing_rename(&[2, 3]));

    let message = assert_io_error(result, &fixture.target());
    let kept = fixture
        .staged()
        .expect("old entry should be kept")
        .join("target");
    for part in ["rename 2 failed", "rename 3 failed", &format!("{kept:?}")] {
        assert!(message.contains(part), "{part} is missing in: {message}");
    }
    assert_eq!(
        fs::read_to_string(kept).expect("old entry should be kept"),
        "old"
    );
}

#[test]
fn failed_exchange_should_not_overwrite_an_entry_that_took_the_place() {
    let fixture = Fixture::new(Target::File);
    let staged = fixture.stage_file("new");
    let staged_path = staged.path.clone();
    // Moving the old entry back would succeed.
    let rename = |from: &Path, to: &Path| {
        if from == staged_path {
            fs::write(to, "other")?;
            return Err(io::Error::other("rename failed"));
        }
        fs::rename(from, to)
    };

    let result = publish_by_exchange(COPY, staged, &fixture.target(), &rename);

    let message = assert_io_error(result, &fixture.target());
    let kept = fixture
        .staged()
        .expect("old entry should be kept")
        .join("target");
    assert!(message.contains(&format!("{kept:?}")), "{message}");
    let content = |path: &Path| fs::read_to_string(path).expect("entry should be kept");
    assert_eq!(content(&kept), "old");
    assert_eq!(content(&fixture.target()), "other");
}

#[test]
fn failed_cleanup_should_name_what_is_left() {
    for old_entry_is_left in [true, false] {
        let fixture = Fixture::new(Target::File);
        let staged = fixture.stage_file("new");
        let aside = Cell::new(None);
        let rename = |from: &Path, to: &Path| {
            fs::rename(from, to)?;
            if from == fixture.target() {
                let directory = to.parent().expect("old entry should be in a directory");
                if old_entry_is_left {
                    // A real directory is never removed.
                    fs::remove_file(to)?;
                    fs::create_dir(to)?;
                    aside.set(Some(to.to_path_buf()));
                } else {
                    fs::write(directory.join("other"), "")?;
                    aside.set(Some(directory.to_path_buf()));
                }
            }
            Ok(())
        };

        let result = publish_by_exchange(COPY, staged, &fixture.target(), &rename);

        let left = aside.take().expect("target should have been moved");
        assert_io_error(result, &left);
        assert!(left.exists());
        assert_eq!(
            fs::read_to_string(fixture.target()).expect("target should be replaced"),
            "new"
        );
    }
}

#[test]
fn replacement_under_another_spelling_should_leave_one_entry() {
    let temp = TempDir::new().expect("tempdir should be created");
    let mut spellings = Vec::new();
    if case_aliases(temp.path()) {
        spellings.push(("target", "TARGET"));
    }
    if unicode_aliases(temp.path()) {
        spellings.push(("e\u{301}", "\u{e9}"));
    }

    for (old, new) in spellings {
        for read_only in [false, true] {
            let fixture = Fixture::new(if read_only {
                Target::ReadOnlyFile
            } else {
                Target::File
            });
            fs::rename(fixture.target(), fixture.worktree().join(old))
                .expect("target should be renamed");

            replace_file(
                COPY,
                source(|| Ok(0), fixture.source_metadata()),
                &fixture.worktree().join(new),
                &fixture.worktree(),
                MetadataPolicy::default(),
                None,
            )
            .expect("target should be replaced");

            // APFS keeps the old name, NTFS takes the new one.
            let names = fixture.names();
            assert!(
                names == [new] || names == [old],
                "{old}, read-only: {read_only}: {names:?}"
            );
            assert_eq!(
                fs::read_to_string(fixture.worktree().join(new)).ok(),
                Some("x".repeat(CONTENT_LEN as usize))
            );
        }
    }
}
