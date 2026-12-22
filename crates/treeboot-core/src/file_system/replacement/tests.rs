use std::cell::Cell;
use std::fs::{FileTimes, Metadata, Permissions};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tempfile::TempDir;

use super::*;
use crate::Error;
use crate::test_support::{case_aliases, symlink_dir, symlink_file, unicode_aliases};

const COPY: FileOperationKind = FileOperationKind::Copy;

/// Longer than the buffer of `io::copy`, so that a write is under way when the
/// reader behind it is asked for more.
const CONTENT_LEN: u64 = 20_000;

/// Runs a function each time it is read from.
struct ReadWith<F>(F);

impl<F: FnMut() -> io::Result<usize>> Read for ReadWith<F> {
    fn read(&mut self, _buffer: &mut [u8]) -> io::Result<usize> {
        (self.0)()
    }
}

/// A source with content whose end is read from `end`.
fn source(end: impl FnMut() -> io::Result<usize>, metadata: Metadata) -> SourceFile<impl Read> {
    SourceFile {
        file: io::repeat(b'x').take(CONTENT_LEN).chain(ReadWith(end)),
        metadata,
    }
}

struct Fixture {
    temp: TempDir,
}

impl Fixture {
    /// Has a source file, a directory `linked` outside the worktree, and a
    /// worktree with one entry named `target`.
    fn new(target: Target) -> Self {
        let fixture = Self {
            temp: TempDir::new().expect("tempdir should be created"),
        };
        let base = fixture.temp.path();
        fs::create_dir_all(base.join("linked")).expect("directory should be created");
        fs::create_dir(fixture.worktree()).expect("worktree should be created");
        for file in ["source", "linked/file"] {
            fs::write(base.join(file), file).expect("file should be written");
        }

        let path = fixture.target();
        match target {
            Target::File | Target::ReadOnlyFile => {
                fs::write(&path, "old").expect("target should be written");
                let old = UNIX_EPOCH + Duration::from_secs(1_100_000_000);
                File::options()
                    .write(true)
                    .open(&path)
                    .and_then(|file| file.set_times(FileTimes::new().set_modified(old)))
                    .expect("target mtime should be set");
                if matches!(target, Target::ReadOnlyFile) {
                    let mut permissions = fixture.source_metadata().permissions();
                    permissions.set_readonly(true);
                    fs::set_permissions(&path, permissions).expect("target mode should be set");
                }
            }
            Target::FileLink => {
                symlink_file(base.join("linked/file"), &path).expect("link should be created");
            }
            Target::DirectoryLink => {
                symlink_dir(base.join("linked"), &path).expect("link should be created");
            }
            Target::Directory => {
                fs::create_dir(&path).expect("directory should be created");
                fs::write(path.join("file"), "kept").expect("file should be written");
            }
        }

        fixture
    }

    fn worktree(&self) -> PathBuf {
        self.temp.path().join("worktree")
    }

    fn target(&self) -> PathBuf {
        self.worktree().join("target")
    }

    fn source_metadata(&self) -> Metadata {
        fs::metadata(self.temp.path().join("source")).expect("source metadata should be readable")
    }

    fn names(&self) -> Vec<OsString> {
        fs::read_dir(self.worktree())
            .expect("worktree should be readable")
            .map(|entry| entry.expect("entry should be readable").file_name())
            .collect()
    }

    /// The path of an entry other than the target.
    fn staged(&self) -> Option<PathBuf> {
        let staged = self.names().into_iter().find(|name| name != "target")?;
        Some(self.worktree().join(staged))
    }

    fn state(&self) -> State {
        let metadata = fs::symlink_metadata(self.target()).expect("target should exist");
        State {
            names: self.names(),
            link: fs::read_link(self.target()).ok(),
            content: fs::read_to_string(self.target()).ok(),
            modified: metadata.modified().expect("mtime should be readable"),
            permissions: metadata.permissions(),
        }
    }

    fn stage_file(&self, content: &str) -> StagedEntry {
        StagedEntry::create(&self.target(), |path| {
            File::create_new(path)?;
            fs::write(path, content)
        })
        .expect("entry should be staged")
        .0
    }

    fn assert_replaced_with(&self, content: &str) {
        let state = self.state();
        assert_eq!(state.names, ["target"]);
        assert_eq!(state.link, None);
        assert_eq!(state.content.as_deref(), Some(content));
        self.assert_linked_untouched();
    }

    fn assert_linked_untouched(&self) {
        let linked = self.temp.path().join("linked");
        assert_eq!(
            fs::read_to_string(linked.join("file")).expect("linked file should be readable"),
            "linked/file"
        );
        let entries = fs::read_dir(linked).expect("linked directory should be readable");
        assert_eq!(entries.count(), 1);
    }
}

#[derive(Debug, Clone, Copy)]
enum Target {
    File,
    ReadOnlyFile,
    FileLink,
    DirectoryLink,
    Directory,
}

/// What a failed replacement has to leave as it was. The content of a link is
/// that of its referent.
#[derive(Debug, PartialEq)]
struct State {
    names: Vec<OsString>,
    link: Option<PathBuf>,
    content: Option<String>,
    modified: SystemTime,
    permissions: Permissions,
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
fn assert_io_error<T: std::fmt::Debug>(result: Result<T>, expected_path: &Path) -> String {
    match result {
        Err(Error::FileOperationIo { path, source, .. }) => {
            assert_eq!(path, expected_path);
            source.to_string()
        }
        other => panic!("expected an I/O error, got {other:?}"),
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
                        // Applying the metadata then fails.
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
    let options = staged_file_options(&fixture.source_metadata(), MetadataPolicy::default());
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

#[cfg(unix)]
#[test]
fn staged_file_should_not_be_readable_more_widely_than_the_target() {
    use std::os::unix::fs::PermissionsExt;

    let mode = |path: &Path| {
        let metadata = fs::metadata(path).expect("metadata should be readable");
        metadata.permissions().mode() & 0o7777
    };

    for (source_mode, preserved) in [(0o604, true), (0o004, true), (0o604, false)] {
        let fixture = Fixture::new(Target::File);
        let source_path = fixture.temp.path().join("source");
        fs::set_permissions(&source_path, Permissions::from_mode(source_mode))
            .expect("source mode should be set");
        let sibling = fixture.temp.path().join("sibling");
        fs::write(&sibling, "").expect("sibling should be written");
        let (staged_mode, final_mode) = if preserved {
            (0o200 | (source_mode & 0o400), source_mode)
        } else {
            (mode(&sibling), mode(&sibling))
        };
        let end = || {
            let staged = fixture.staged().expect("file should be staged");
            assert_eq!(mode(&staged), staged_mode);
            Ok(0)
        };

        replace_file(
            COPY,
            source(end, fixture.source_metadata()),
            &fixture.target(),
            &fixture.worktree(),
            MetadataPolicy {
                permissions: preserved,
                ..MetadataPolicy::default()
            },
            None,
        )
        .expect("target should be replaced");

        assert_eq!(mode(&fixture.target()), final_mode);
    }
}

/// With permissions ignored, the group can read the staged file.
#[cfg(unix)]
#[test]
fn staged_file_should_have_its_group_before_its_content() {
    use std::os::unix::fs::{MetadataExt, chown};

    let fixture = Fixture::new(Target::File);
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
    let staged_group = Cell::new(None);
    let end = || {
        let staged = fixture.staged().expect("file should be staged");
        staged_group.set(Some(fs::metadata(staged)?.gid()));
        Ok(0)
    };

    replace_file(
        COPY,
        source(end, fixture.source_metadata()),
        &fixture.target(),
        &fixture.worktree(),
        MetadataPolicy {
            permissions: false,
            ..MetadataPolicy::default()
        },
        None,
    )
    .expect("target should be replaced");

    assert_eq!(staged_group.get(), Some(other_group));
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

#[cfg(unix)]
#[test]
fn ownership_warning_should_name_the_target() {
    use std::os::unix::fs::MetadataExt;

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

    let foreign = fs::metadata("/etc/passwd").expect("a file of root should exist");
    for fail in [true, false] {
        let fixture = Fixture::new(Target::File);
        if fixture.source_metadata().uid() == foreign.uid() {
            // Root can give files away, so there is no warning.
            return;
        }
        let before = fixture.state();
        let mut reporter = OwnershipReporter {
            warned: Vec::new(),
            fail,
        };

        let result = replace_file(
            COPY,
            source(|| Ok(0), foreign.clone()),
            &fixture.target(),
            &fixture.worktree(),
            MetadataPolicy::default(),
            Some(&mut reporter),
        );

        assert_eq!(reporter.warned, [fixture.target()]);
        if fail {
            assert!(matches!(result, Err(Error::Output { .. })), "{result:?}");
            assert_eq!(fixture.state(), before);
        } else {
            let warning = result.expect("target should be replaced");
            assert_eq!(warning.map(|warning| warning.path), Some(fixture.target()));
            fixture.assert_replaced_with(&"x".repeat(CONTENT_LEN as usize));
        }
    }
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
        fixture.assert_replaced_with(&"x".repeat(CONTENT_LEN as usize));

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
        fixture.assert_replaced_with("new");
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
