//! Creates a file so that a failure does not leave an incomplete one behind.

use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read};
use std::path::Path;

use super::{
    SourceFile, TargetFile, apply_ownership, apply_times_and_permissions,
    ensure_anchored_parent_exists, io_error, matching_target_anchor,
};
use crate::file_actions::{MetadataPolicy, MetadataTarget};
use crate::file_identity::{open_file_identity, path_identity};
use crate::{Error, FileOperationKind, Reporter, Result};

/// Copies an open source to a target that does not exist yet.
pub(crate) fn create_file<R: Read>(
    operation: FileOperationKind,
    source_file: SourceFile<R>,
    target_path: &Path,
    worktree_path: &Path,
    metadata_policy: MetadataPolicy,
    reporter: Option<&mut dyn Reporter>,
) -> Result<Option<crate::BootstrapWarning>> {
    let options = new_file_options(&source_file.metadata, metadata_policy);
    create_and_fill(operation, &options, target_path, worktree_path, |file| {
        fill_file(
            operation,
            source_file,
            file,
            target_path,
            metadata_policy,
            reporter,
        )
    })
}

/// Creates the target with `options` and removes it again if `fill` fails.
/// `options` must refuse an existing entry.
fn create_and_fill<T>(
    operation: FileOperationKind,
    options: &OpenOptions,
    target_path: &Path,
    worktree_path: &Path,
    fill: impl FnOnce(&File) -> Result<T>,
) -> Result<T> {
    let anchor = matching_target_anchor(target_path, worktree_path);
    ensure_anchored_parent_exists(operation, target_path, anchor.as_deref())?;
    let file = options
        .open(target_path)
        .map_err(|source| io_error(operation, target_path, source))?;

    fill(&file).map_err(|error| {
        // Without an anchor, the ancestors are not checked. The worktree's path may
        // have resolved only then or only now, so either result is used.
        let anchor = anchor.or_else(|| matching_target_anchor(target_path, worktree_path));
        match remove_created_file(operation, &file, target_path, anchor.as_deref()) {
            Ok(()) => error,
            Err(reason) => with_removal_failure(error, target_path, &reason.to_string()),
        }
    })
}

/// Removes the target if it still is `file`. The file must be open, so that no
/// other file can have its identity.
fn remove_created_file(
    operation: FileOperationKind,
    file: &File,
    target_path: &Path,
    anchor: Option<&Path>,
) -> std::result::Result<(), Box<dyn std::error::Error>> {
    // A parent that became a link can lead out of the worktree.
    match ensure_anchored_parent_exists(operation, target_path, anchor) {
        // The file is gone from the target together with its parent.
        Err(Error::FileOperationIo { source, .. }) if source.kind() == io::ErrorKind::NotFound => {
            return Ok(());
        }
        checked => checked?,
    }
    let created = open_file_identity(file, &file.metadata()?)?;
    let removed = fs::symlink_metadata(target_path)
        .and_then(|metadata| path_identity(target_path, &metadata))
        .and_then(|found| {
            if found == created {
                fs::remove_file(target_path)
            } else {
                Ok(())
            }
        });

    match removed {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        removed => Ok(removed?),
    }
}

/// Adds to an error of [`fill_file`] that the incomplete file is still there.
fn with_removal_failure(error: Error, target_path: &Path, reason: &str) -> Error {
    let extend = |source: io::Error, file: &str| {
        io::Error::new(
            source.kind(),
            format!(
                "{source}; {file} could not be removed, remove it before trying again: {reason}"
            ),
        )
    };

    match error {
        Error::FileOperationIo {
            operation,
            path,
            source,
        } => Error::FileOperationIo {
            operation,
            path,
            source: extend(source, "the incomplete file"),
        },
        // This one does not name the target itself.
        Error::Output { source } => Error::Output {
            source: extend(source, &format!("the incomplete file {target_path:?}")),
        },
        error => error,
    }
}

/// Options that create a file for a copy of a source with the given metadata,
/// and fail if the entry exists.
pub(super) fn new_file_options(source: &Metadata, metadata_policy: MetadataPolicy) -> OpenOptions {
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

/// Writes the content and metadata of a source to a new, open file. Errors and
/// warnings name `target_path`.
///
/// The metadata goes through the open file, so it never lands on another entry
/// that took the file's path. On Windows, closing a file after its times were
/// set through another handle can also change them again.
pub(super) fn fill_file<R: Read>(
    operation: FileOperationKind,
    mut source_file: SourceFile<R>,
    mut file: &File,
    target_path: &Path,
    metadata_policy: MetadataPolicy,
    reporter: Option<&mut dyn Reporter>,
) -> Result<Option<crate::BootstrapWarning>> {
    let target = TargetFile::open(file, target_path);
    let metadata = &source_file.metadata;
    // Before the content, because with permissions ignored the group that the
    // file was created with may be able to read it.
    let warning = apply_ownership(operation, target, metadata, metadata_policy, reporter)?;
    io::copy(&mut source_file.file, &mut file)
        .map_err(|source| target.io_error(operation, source))?;
    apply_times_and_permissions(
        operation,
        target,
        metadata,
        metadata_policy,
        MetadataTarget::File,
    )?;

    Ok(warning)
}

#[cfg(test)]
mod tests;
