//! Fixtures for tests that create or replace a target.

use std::ffi::OsString;
use std::fs::{self, File, FileTimes, Metadata, Permissions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tempfile::TempDir;

use super::{SourceFile, create_file, replace_file};
use crate::file_actions::MetadataPolicy;
use crate::test_support::{symlink_dir, symlink_file};
use crate::{BootstrapWarning, Error, FileOperationKind, Reporter, Result};

pub(super) const COPY: FileOperationKind = FileOperationKind::Copy;

/// Longer than the buffer of `io::copy`, so that a write is under way when the
/// reader behind it is asked for more.
pub(super) const CONTENT_LEN: u64 = 20_000;

/// Runs a function each time it is read from.
struct ReadWith<F>(F);

impl<F: FnMut() -> io::Result<usize>> Read for ReadWith<F> {
    fn read(&mut self, _buffer: &mut [u8]) -> io::Result<usize> {
        (self.0)()
    }
}

/// A source with content whose end is read from `end`.
pub(super) fn source(
    end: impl FnMut() -> io::Result<usize>,
    metadata: Metadata,
) -> SourceFile<impl Read> {
    SourceFile {
        file: io::repeat(b'x').take(CONTENT_LEN).chain(ReadWith(end)),
        metadata,
    }
}

pub(super) struct Fixture {
    pub(super) temp: TempDir,
}

impl Fixture {
    /// Has a source file, a directory `linked` outside the worktree, and a
    /// worktree with at most one entry, named `target`.
    pub(super) fn new(target: Target) -> Self {
        let fixture = Self {
            temp: TempDir::new().expect("tempdir should be created"),
        };
        let base = fixture.temp.path();
        fs::create_dir_all(base.join("linked")).expect("directory should be created");
        fs::create_dir(fixture.worktree()).expect("worktree should be created");
        for file in ["source", "linked/file"] {
            fs::write(base.join(file), file).expect("file should be written");
        }
        fixture.place(target);

        fixture
    }

    /// Puts an entry at the target path, which must be free.
    pub(super) fn place(&self, target: Target) {
        let base = self.temp.path();
        let path = self.target();
        match target {
            Target::Missing => {}
            Target::File | Target::ReadOnlyFile => {
                fs::write(&path, "old").expect("target should be written");
                let old = UNIX_EPOCH + Duration::from_secs(1_100_000_000);
                File::options()
                    .write(true)
                    .open(&path)
                    .and_then(|file| file.set_times(FileTimes::new().set_modified(old)))
                    .expect("target mtime should be set");
                if matches!(target, Target::ReadOnlyFile) {
                    let mut permissions = self.source_metadata().permissions();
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
    }

    pub(super) fn worktree(&self) -> PathBuf {
        self.temp.path().join("worktree")
    }

    pub(super) fn target(&self) -> PathBuf {
        self.worktree().join("target")
    }

    pub(super) fn source_metadata(&self) -> Metadata {
        fs::metadata(self.temp.path().join("source")).expect("source metadata should be readable")
    }

    pub(super) fn names(&self) -> Vec<OsString> {
        fs::read_dir(self.worktree())
            .expect("worktree should be readable")
            .map(|entry| entry.expect("entry should be readable").file_name())
            .collect()
    }

    /// The path of an entry other than the target.
    pub(super) fn staged(&self) -> Option<PathBuf> {
        let staged = self.names().into_iter().find(|name| name != "target")?;
        Some(self.worktree().join(staged))
    }

    /// The path that content is written to while [`Fixture::write`] runs.
    #[cfg(unix)]
    pub(super) fn unfinished(&self) -> PathBuf {
        self.staged().unwrap_or_else(|| self.target())
    }

    /// Copies `source` to the target, which is replaced if it exists.
    pub(super) fn write(
        &self,
        source: SourceFile<impl Read>,
        metadata_policy: MetadataPolicy,
        reporter: Option<&mut dyn Reporter>,
    ) -> Result<Option<BootstrapWarning>> {
        let write = if fs::symlink_metadata(self.target()).is_ok() {
            replace_file
        } else {
            create_file
        };
        write(
            COPY,
            source,
            &self.target(),
            &self.worktree(),
            metadata_policy,
            reporter,
        )
    }

    pub(super) fn state(&self) -> State {
        let metadata = fs::symlink_metadata(self.target()).ok();
        State {
            names: self.names(),
            link: fs::read_link(self.target()).ok(),
            content: fs::read_to_string(self.target()).ok(),
            modified: metadata
                .as_ref()
                .map(|metadata| metadata.modified().expect("mtime should be readable")),
            permissions: metadata.map(|metadata| metadata.permissions()),
        }
    }

    pub(super) fn assert_only_target_with(&self, content: &str) {
        let state = self.state();
        assert_eq!(state.names, ["target"]);
        assert_eq!(state.link, None);
        assert_eq!(state.content.as_deref(), Some(content));
        self.assert_linked_untouched();
    }

    pub(super) fn assert_linked_untouched(&self) {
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
pub(super) enum Target {
    Missing,
    File,
    ReadOnlyFile,
    FileLink,
    DirectoryLink,
    Directory,
}

/// What a failure has to leave as it was. The content of a link is that of its
/// referent.
#[derive(Debug, PartialEq)]
pub(super) struct State {
    pub(super) names: Vec<OsString>,
    pub(super) link: Option<PathBuf>,
    pub(super) content: Option<String>,
    modified: Option<SystemTime>,
    permissions: Option<Permissions>,
}

#[track_caller]
pub(super) fn assert_io_error<T: std::fmt::Debug>(
    result: Result<T>,
    expected_path: &Path,
) -> String {
    match result {
        Err(Error::FileOperationIo { path, source, .. }) => {
            assert_eq!(path, expected_path);
            source.to_string()
        }
        other => panic!("expected an I/O error, got {other:?}"),
    }
}
