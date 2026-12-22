//! Replaces an existing file or link so that a failure leaves it as it was.
//!
//! The new entry is completed under a temporary name in the target's directory
//! and then renamed over the target.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

#[cfg(windows)]
use std::os::windows::fs::FileTypeExt;

use super::{
    SourceFile, TargetFile, apply_ownership, apply_times_and_permissions, conflict,
    create_symlink_impl, ensure_target_parent_exists, io_error, maybe_metadata,
    remove_file_or_link,
};
use crate::file_actions::{MetadataPolicy, MetadataTarget};
use crate::{FileOperationKind, Reporter, Result};

const NAME_ATTEMPTS: usize = 16;

/// Renames an entry. Tests pass one that fails at a given step.
type Rename<'a> = &'a dyn Fn(&Path, &Path) -> io::Result<()>;

fn rename_entry(from: &Path, to: &Path) -> io::Result<()> {
    fs::rename(from, to)
}

/// Replaces the target with a copy of an open source.
pub(crate) fn replace_file<R: Read>(
    operation: FileOperationKind,
    mut source_file: SourceFile<R>,
    target_path: &Path,
    worktree_path: &Path,
    metadata_policy: MetadataPolicy,
    reporter: Option<&mut dyn Reporter>,
) -> Result<Option<crate::BootstrapWarning>> {
    let options = staged_file_options(&source_file.metadata, metadata_policy);
    let (staged, mut file) = StagedEntry::create(target_path, |path| options.open(path))
        .map_err(|source| io_error(operation, target_path, source))?;
    let target = TargetFile {
        path: &staged.path,
        reported_path: target_path,
    };
    let metadata = &source_file.metadata;
    // Before the content, because with permissions ignored the group that the
    // file was created with may be able to read it.
    let warning = apply_ownership(operation, target, metadata, metadata_policy, reporter)?;
    io::copy(&mut source_file.file, &mut file)
        .map_err(|source| target.io_error(operation, source))?;
    drop(file);
    apply_times_and_permissions(
        operation,
        target,
        metadata,
        metadata_policy,
        MetadataTarget::File,
    )?;
    publish(operation, staged, target_path, worktree_path, &rename_entry)?;

    Ok(warning)
}

/// Replaces the target with a new link that reads `link_target`.
pub(crate) fn replace_with_symlink(
    operation: FileOperationKind,
    link_target: &Path,
    link_target_is_dir: bool,
    target_path: &Path,
    worktree_path: &Path,
) -> Result<()> {
    let (staged, ()) = StagedEntry::create(target_path, |path| {
        create_symlink_impl(link_target, path, link_target_is_dir)
    })
    .map_err(|source| io_error(operation, target_path, source))?;

    publish(operation, staged, target_path, worktree_path, &rename_entry)
}

/// A new entry under a temporary name, removed on drop unless it was published.
struct StagedEntry {
    path: PathBuf,
    published: bool,
}

impl StagedEntry {
    fn create<T>(
        target_path: &Path,
        create: impl FnMut(&Path) -> io::Result<T>,
    ) -> io::Result<(Self, T)> {
        let (path, created) = create_with_free_name(target_path, temporary_names(), create)?;
        let published = false;
        Ok((Self { path, published }, created))
    }
}

impl Drop for StagedEntry {
    fn drop(&mut self) {
        if !self.published {
            // The error that prevented publishing is the one to report.
            let _ = remove_file_or_link(&self.path);
        }
    }
}

fn temporary_names() -> impl Iterator<Item = OsString> {
    std::iter::repeat_with(|| {
        // Each state has its own random keys.
        let random = RandomState::new().build_hasher().finish();
        format!(".treeboot-{random:016x}.tmp").into()
    })
    .take(NAME_ATTEMPTS)
}

/// Calls `create` with a path next to the target for each of `names`, until one
/// is not taken. `create` must fail if the entry exists.
fn create_with_free_name<T>(
    target_path: &Path,
    names: impl IntoIterator<Item = OsString>,
    mut create: impl FnMut(&Path) -> io::Result<T>,
) -> io::Result<(PathBuf, T)> {
    for name in names {
        let path = target_path.with_file_name(name);
        match create(&path) {
            Ok(created) => return Ok((path, created)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }

    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no free name for a temporary entry next to the target",
    ))
}

fn staged_file_options(source: &fs::Metadata, metadata_policy: MetadataPolicy) -> OpenOptions {
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if metadata_policy.permissions {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

        // Only the owner may read the content before the final permissions apply,
        // and only if those allow it. Without them, the mode that creation gives
        // is the final one.
        options.mode(0o200 | (source.mode() & 0o400));
    }
    #[cfg(not(unix))]
    let _ = (source, metadata_policy);

    options
}

fn publish(
    operation: FileOperationKind,
    mut staged: StagedEntry,
    target_path: &Path,
    worktree_path: &Path,
    rename: Rename<'_>,
) -> Result<()> {
    ensure_target_parent_exists(operation, target_path, worktree_path)?;
    refuse_directory(operation, target_path)?;
    if let Err(error) = rename(&staged.path, target_path) {
        #[cfg(windows)]
        if rename_cannot_replace(&staged.path, target_path) {
            return publish_by_exchange(operation, staged, target_path, rename);
        }
        return Err(io_error(operation, target_path, error));
    }
    staged.published = true;

    Ok(())
}

fn refuse_directory(operation: FileOperationKind, target_path: &Path) -> Result<()> {
    if maybe_metadata(target_path, operation)?.is_some_and(|metadata| metadata.is_dir()) {
        return conflict(
            operation,
            target_path.to_path_buf(),
            "target is a directory",
        );
    }

    Ok(())
}

/// Returns whether these are entries that a Windows rename refuses to replace
/// or to replace with: directory links, and a target that is read-only.
#[cfg(windows)]
fn rename_cannot_replace(staged_path: &Path, target_path: &Path) -> bool {
    let is_directory_link = |metadata: &fs::Metadata| metadata.file_type().is_symlink_dir();

    fs::symlink_metadata(staged_path).is_ok_and(|metadata| is_directory_link(&metadata))
        || fs::symlink_metadata(target_path)
            .is_ok_and(|metadata| is_directory_link(&metadata) || metadata.permissions().readonly())
}

/// Moves the target aside, publishes the staged entry, and removes the old
/// entry. If the staged entry cannot be published, the old one moves back,
/// unless something else has taken the target's place.
#[cfg(any(windows, test))]
fn publish_by_exchange(
    operation: FileOperationKind,
    mut staged: StagedEntry,
    target_path: &Path,
    rename: Rename<'_>,
) -> Result<()> {
    let target_error = |source| io_error(operation, target_path, source);

    // A directory can carry the read-only attribute too.
    refuse_directory(operation, target_path)?;
    let (aside, ()) =
        create_with_free_name(target_path, temporary_names(), |path| fs::create_dir(path))
            .map_err(target_error)?;
    let old_path = aside.join(target_path.file_name().unwrap_or("old".as_ref()));
    if let Err(error) = rename(target_path, &old_path) {
        let _ = fs::remove_dir(&aside);
        return Err(target_error(error));
    }

    if let Err(error) = rename(&staged.path, target_path) {
        let restored = if fs::symlink_metadata(target_path).is_ok() {
            Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "another entry took its place",
            ))
        } else {
            rename(&old_path, target_path)
        };
        if let Err(restore_error) = restored {
            return Err(target_error(io::Error::new(
                error.kind(),
                format!(
                    "{error}; the old entry could not be restored and is kept at {old_path:?}: \
                     {restore_error}"
                ),
            )));
        }
        let _ = fs::remove_dir(&aside);
        return Err(target_error(error));
    }
    staged.published = true;

    remove_file_or_link(&old_path).map_err(|source| io_error(operation, &old_path, source))?;
    fs::remove_dir(&aside).map_err(|source| io_error(operation, &aside, source))
}

#[cfg(test)]
mod tests;
