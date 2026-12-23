use std::borrow::Cow;
use std::fs::{self, File, FileTimes, Metadata};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use crate::file_actions::{MetadataPolicy, MetadataTarget};
use crate::file_identity::{FileIdentity, open_file_identity, path_identity};
use crate::paths::{self, normalize_lexical};
use crate::{
    ActionPlan, Error, FileOperationKind, PlannedFileOperation, Reporter, Result, SyncCompare,
};

#[cfg(unix)]
use crate::OutputEvent;
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, PermissionsExt};
#[cfg(windows)]
use std::os::windows::fs::{FileTypeExt, OpenOptionsExt};

mod creation;
mod replacement;

pub(crate) use creation::create_file;
pub(crate) use replacement::{replace_file, replace_with_symlink};

/// Identifies which side of a checksum comparison produced a read error so the
/// caller can attribute it to the right path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContentInput {
    Source,
    Target,
}

/// A read error from one side of a checksum comparison, tagged with the side
/// it came from. The comparison itself is path-agnostic; the caller resolves
/// `input` back to a concrete path when building the public error.
#[derive(Debug)]
pub(crate) struct ContentReadError {
    pub(crate) input: ContentInput,
    pub(crate) source: io::Error,
}

#[derive(Debug)]
pub(crate) enum TargetAncestorIssue {
    OutsideWorktree { path: PathBuf },
    Symlink { path: PathBuf },
    NotDirectory { path: PathBuf },
    Io { path: PathBuf, source: io::Error },
}

pub(crate) fn file_sync_changed(
    operation: &PlannedFileOperation,
    source_path: &Path,
    target_path: &Path,
    target_metadata: &Metadata,
) -> Result<bool> {
    if target_metadata.file_type().is_symlink() {
        return Ok(true);
    }

    match operation.compare().unwrap_or(SyncCompare::Metadata) {
        SyncCompare::Metadata => {
            metadata_changed(operation, source_path, target_path, target_metadata)
        }
        SyncCompare::Checksum => contents_changed(operation, source_path, target_path),
    }
}

fn metadata_changed(
    operation: &PlannedFileOperation,
    source_path: &Path,
    target_path: &Path,
    target_metadata: &Metadata,
) -> Result<bool> {
    let source_metadata = metadata(source_path, operation.operation())?;
    if source_metadata.len() != target_metadata.len() {
        return Ok(true);
    }

    let source_modified = source_metadata
        .modified()
        .map_err(|source| Error::FileOperationIo {
            operation: operation.operation().as_str(),
            path: source_path.to_path_buf(),
            source,
        })?;
    let target_modified = target_metadata
        .modified()
        .map_err(|source| Error::FileOperationIo {
            operation: operation.operation().as_str(),
            path: target_path.to_path_buf(),
            source,
        })?;

    Ok(source_modified != target_modified)
}

fn contents_changed(
    operation: &PlannedFileOperation,
    source_path: &Path,
    target_path: &Path,
) -> Result<bool> {
    let source_metadata = metadata(source_path, operation.operation())?;
    let target_metadata = metadata(target_path, operation.operation())?;
    if source_metadata.len() != target_metadata.len() {
        return Ok(true);
    }

    let mut source_file = File::open(source_path).map_err(|source| Error::FileOperationIo {
        operation: operation.operation().as_str(),
        path: source_path.to_path_buf(),
        source,
    })?;
    let mut target_file = File::open(target_path).map_err(|source| Error::FileOperationIo {
        operation: operation.operation().as_str(),
        path: target_path.to_path_buf(),
        source,
    })?;

    reader_contents_changed(&mut source_file, &mut target_file).map_err(|error| {
        let path = match error.input {
            ContentInput::Source => source_path,
            ContentInput::Target => target_path,
        };
        Error::FileOperationIo {
            operation: operation.operation().as_str(),
            path: path.to_path_buf(),
            source: error.source,
        }
    })
}

/// Compare two readers byte-for-byte, treating any divergence as changed.
///
/// The caller guarantees the underlying sources are the same length, so a
/// difference in read counts can only come from a concurrent truncation and is
/// reported as changed. Each chunk is filled with [`read_full_chunk`] so a
/// short read on one side cannot masquerade as a content difference. The error
/// carries which side failed via [`ContentInput`]; the caller maps it back to
/// a path.
pub(crate) fn reader_contents_changed(
    source: &mut impl Read,
    target: &mut impl Read,
) -> std::result::Result<bool, ContentReadError> {
    let mut source_buf = [0; 8192];
    let mut target_buf = [0; 8192];

    loop {
        let source_read = read_full_chunk(source, &mut source_buf, ContentInput::Source)?;
        let target_read = read_full_chunk(target, &mut target_buf, ContentInput::Target)?;

        if source_read != target_read {
            return Ok(true);
        }
        if source_read == 0 {
            return Ok(false);
        }
        if source_buf[..source_read] != target_buf[..target_read] {
            return Ok(true);
        }
    }
}

/// Read into `buffer` until it is full or end of file is reached.
///
/// [`Read::read`] may return fewer bytes than requested even when more data
/// remains, so a single call is not a reliable chunk boundary. This retries
/// until `buffer` is completely filled or the reader reports EOF, and returns
/// the number of bytes read; a count below `buffer.len()` means EOF was
/// reached. [`io::ErrorKind::Interrupted`] is retried to match the standard
/// library's own read helpers. Read errors are tagged with `input` so the
/// caller can attribute them to the correct file.
pub(crate) fn read_full_chunk(
    reader: &mut impl Read,
    buffer: &mut [u8],
    input: ContentInput,
) -> std::result::Result<usize, ContentReadError> {
    let mut filled = 0;
    while filled < buffer.len() {
        match reader.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(source) => return Err(ContentReadError { input, source }),
        }
    }
    Ok(filled)
}

pub(crate) fn metadata_drifted(
    operation: FileOperationKind,
    source_path: &Path,
    target_path: &Path,
    target_metadata: &Metadata,
    target_kind: MetadataTarget,
    policy: MetadataPolicy,
) -> Result<bool> {
    let source_metadata = metadata(source_path, operation)?;
    if policy.permissions && !permissions_match(&source_metadata, target_metadata) {
        return Ok(true);
    }
    if target_kind == MetadataTarget::File {
        let source_modified =
            source_metadata
                .modified()
                .map_err(|source| Error::FileOperationIo {
                    operation: operation.as_str(),
                    path: source_path.to_path_buf(),
                    source,
                })?;
        let target_modified =
            target_metadata
                .modified()
                .map_err(|source| Error::FileOperationIo {
                    operation: operation.as_str(),
                    path: target_path.to_path_buf(),
                    source,
                })?;
        if source_modified != target_modified {
            return Ok(true);
        }
    }
    Ok(ownership_drifted(&source_metadata, target_metadata, policy))
}

#[cfg(unix)]
fn permissions_match(source: &Metadata, target: &Metadata) -> bool {
    source.mode() == target.mode()
}

#[cfg(not(unix))]
fn permissions_match(source: &Metadata, target: &Metadata) -> bool {
    source.permissions().readonly() == target.permissions().readonly()
}

#[cfg(unix)]
fn ownership_drifted(source: &Metadata, target: &Metadata, policy: MetadataPolicy) -> bool {
    (policy.owner && source.uid() != target.uid()) || (policy.group && source.gid() != target.gid())
}

#[cfg(not(unix))]
fn ownership_drifted(_source: &Metadata, _target: &Metadata, _policy: MetadataPolicy) -> bool {
    false
}

pub(crate) fn with_writable_parent<F>(
    operation: FileOperationKind,
    target_path: &Path,
    worktree_path: &Path,
    action: F,
) -> Result<()>
where
    F: FnOnce() -> Result<()>,
{
    if let Some(anchor) = matching_target_anchor(target_path, worktree_path) {
        ensure_target_ancestors(
            operation,
            target_parent(target_path, anchor.as_ref()),
            anchor.as_ref(),
            false,
        )?;
    }
    let restore = prepare_parent_for_writes(operation, target_path, worktree_path)?;
    let result = action();
    let restore_result = if let Some((path, permissions)) = restore {
        fs::set_permissions(&path, permissions).map_err(|source| Error::FileOperationIo {
            operation: operation.as_str(),
            path,
            source,
        })
    } else {
        Ok(())
    };

    match (result, restore_result) {
        (Err(error), _) => Err(error),
        (Ok(()), Ok(())) => Ok(()),
        (Ok(()), Err(error)) => Err(error),
    }
}

fn prepare_parent_for_writes(
    operation: FileOperationKind,
    target_path: &Path,
    worktree_path: &Path,
) -> Result<Option<(PathBuf, fs::Permissions)>> {
    let Some(anchor) = matching_target_anchor(target_path, worktree_path) else {
        return Ok(None);
    };

    let Some(parent) = nearest_existing_parent(
        operation,
        target_parent(target_path, anchor.as_ref()),
        anchor.as_ref(),
    )?
    else {
        return Ok(None);
    };
    let metadata = fs::symlink_metadata(&parent).map_err(|source| Error::FileOperationIo {
        operation: operation.as_str(),
        path: parent.clone(),
        source,
    })?;
    if !metadata.is_dir() {
        return Ok(None);
    }
    let permissions = metadata.permissions();
    if directory_permissions_allow_writes(&permissions) {
        return Ok(None);
    }

    let mut writable = permissions.clone();
    make_directory_permissions_writable(&mut writable);
    fs::set_permissions(&parent, writable).map_err(|source| Error::FileOperationIo {
        operation: operation.as_str(),
        path: parent.clone(),
        source,
    })?;
    Ok(Some((parent, permissions)))
}

fn nearest_existing_parent(
    operation: FileOperationKind,
    path: &Path,
    worktree_path: &Path,
) -> Result<Option<PathBuf>> {
    let mut current = path;
    loop {
        match fs::symlink_metadata(current) {
            Ok(_) => return Ok(Some(current.to_path_buf())),
            Err(source) if source.kind() == std::io::ErrorKind::NotFound => {
                if current == worktree_path {
                    return Ok(None);
                }
                let Some(parent) = current.parent() else {
                    return Ok(None);
                };
                current = parent;
            }
            Err(source) => {
                return Err(Error::FileOperationIo {
                    operation: operation.as_str(),
                    path: current.to_path_buf(),
                    source,
                });
            }
        }
    }
}

#[cfg(unix)]
fn directory_permissions_allow_writes(permissions: &fs::Permissions) -> bool {
    permissions.mode() & 0o222 != 0
}

#[cfg(not(unix))]
fn directory_permissions_allow_writes(permissions: &fs::Permissions) -> bool {
    !permissions.readonly()
}

#[cfg(unix)]
fn make_directory_permissions_writable(permissions: &mut fs::Permissions) {
    permissions.set_mode(permissions.mode() | 0o200);
}

#[cfg(not(unix))]
fn make_directory_permissions_writable(permissions: &mut fs::Permissions) {
    permissions.set_readonly(false);
}

pub(crate) fn create_parent_dir(
    operation: FileOperationKind,
    target_path: &Path,
    worktree_path: &Path,
) -> Result<()> {
    let anchor = matching_target_anchor(target_path, worktree_path);
    let parent = anchor.as_ref().map_or_else(
        || target_parent(target_path, worktree_path),
        |anchor| target_parent(target_path, anchor.as_ref()),
    );

    if let Some(anchor) = anchor.as_ref() {
        ensure_target_ancestors(operation, parent, anchor.as_ref(), false)?;
    }
    fs::create_dir_all(parent).map_err(|source| Error::FileOperationIo {
        operation: operation.as_str(),
        path: parent.to_path_buf(),
        source,
    })?;
    if let Some(anchor) = anchor.as_ref() {
        ensure_target_ancestors(operation, parent, anchor.as_ref(), true)?;
    }

    Ok(())
}

pub(crate) fn create_target_dir(
    operation: FileOperationKind,
    target_path: &Path,
    worktree_path: &Path,
) -> Result<()> {
    let anchor = matching_target_anchor(target_path, worktree_path);
    if let Some(anchor) = anchor.as_ref() {
        ensure_target_ancestors(operation, target_path, anchor.as_ref(), false)?;
    }
    fs::create_dir_all(target_path).map_err(|source| Error::FileOperationIo {
        operation: operation.as_str(),
        path: target_path.to_path_buf(),
        source,
    })?;
    if let Some(anchor) = anchor.as_ref() {
        ensure_target_ancestors(operation, target_path, anchor.as_ref(), true)?;
    }

    Ok(())
}

pub(crate) fn ensure_target_ancestors(
    operation: FileOperationKind,
    path: &Path,
    worktree_path: &Path,
    require_exists: bool,
) -> Result<()> {
    match inspect_target_ancestors(path, worktree_path, require_exists) {
        Ok(()) => Ok(()),
        Err(TargetAncestorIssue::OutsideWorktree { path }) => conflict(
            operation,
            path,
            "target resolves outside worktree during apply",
        ),
        Err(TargetAncestorIssue::Symlink { path }) => {
            conflict(operation, path, "target parent is a symlink")
        }
        Err(TargetAncestorIssue::NotDirectory { path }) => {
            conflict(operation, path, "target parent is not a directory")
        }
        Err(TargetAncestorIssue::Io { path, source }) => Err(Error::FileOperationIo {
            operation: operation.as_str(),
            path,
            source,
        }),
    }
}

pub(crate) fn inspect_target_ancestors(
    path: &Path,
    worktree_path: &Path,
    require_exists: bool,
) -> std::result::Result<(), TargetAncestorIssue> {
    if !path.starts_with(worktree_path) {
        return Err(TargetAncestorIssue::OutsideWorktree {
            path: path.to_path_buf(),
        });
    }

    let mut chain = Vec::new();
    let mut current = path;
    loop {
        chain.push(current.to_path_buf());
        if current == worktree_path {
            break;
        }
        let Some(parent) = current.parent() else {
            return Err(TargetAncestorIssue::OutsideWorktree {
                path: path.to_path_buf(),
            });
        };
        current = parent;
    }

    for ancestor in chain.iter().rev() {
        match fs::symlink_metadata(ancestor) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(TargetAncestorIssue::Symlink {
                    path: ancestor.clone(),
                });
            }
            Ok(metadata) if !metadata.is_dir() => {
                return Err(TargetAncestorIssue::NotDirectory {
                    path: ancestor.clone(),
                });
            }
            Ok(_) => {}
            Err(source) if source.kind() == std::io::ErrorKind::NotFound && !require_exists => {
                return Ok(());
            }
            Err(source) => {
                return Err(TargetAncestorIssue::Io {
                    path: ancestor.clone(),
                    source,
                });
            }
        }
    }

    Ok(())
}

pub(crate) fn matching_target_anchor<'a>(
    path: &Path,
    worktree_path: &'a Path,
) -> Option<Cow<'a, Path>> {
    if path.starts_with(worktree_path) {
        return Some(Cow::Borrowed(worktree_path));
    }

    let Ok(canonical_worktree_path) = paths::canonicalize(worktree_path) else {
        return None;
    };

    if path.starts_with(&canonical_worktree_path) {
        return Some(Cow::Owned(canonical_worktree_path));
    }

    let mut current = path;
    loop {
        if paths::canonicalize(current).is_ok_and(|path| path == canonical_worktree_path) {
            return Some(Cow::Owned(current.to_path_buf()));
        }

        let parent = current.parent()?;
        if parent == current {
            return None;
        }
        current = parent;
    }
}

#[cfg(test)]
pub(crate) fn copy_file_with_metadata(
    operation: FileOperationKind,
    source_path: &Path,
    target_path: &Path,
    root_path: &Path,
    worktree_path: &Path,
) -> Result<()> {
    let source_file = open_source_file(operation, source_path, Some(root_path))?;
    create_file(
        operation,
        source_file,
        target_path,
        worktree_path,
        MetadataPolicy::default(),
        None,
    )
    .map(|_| ())
}

/// A checked source file that is open for copying.
pub(crate) struct SourceFile<R = File> {
    file: R,
    metadata: Metadata,
}

/// How to reach the entry that metadata is written to.
#[derive(Clone, Copy)]
enum TargetAccess<'a> {
    Path(&'a Path),
    /// Stays with the file when another entry takes its path.
    Open(&'a File),
}

/// An entry to write metadata to, and the path that errors and warnings name
/// for it.
#[derive(Clone, Copy)]
struct TargetFile<'a> {
    access: TargetAccess<'a>,
    reported_path: &'a Path,
}

impl<'a> TargetFile<'a> {
    fn at(path: &'a Path) -> Self {
        Self {
            access: TargetAccess::Path(path),
            reported_path: path,
        }
    }

    fn open(file: &'a File, reported_path: &'a Path) -> Self {
        Self {
            access: TargetAccess::Open(file),
            reported_path,
        }
    }

    fn set_times(self, times: FileTimes) -> io::Result<()> {
        match self.access {
            TargetAccess::Path(path) => set_file_times(path, times),
            TargetAccess::Open(file) => file.set_times(times),
        }
    }

    fn set_permissions(self, permissions: fs::Permissions) -> io::Result<()> {
        match self.access {
            TargetAccess::Path(path) => fs::set_permissions(path, permissions),
            TargetAccess::Open(file) => file.set_permissions(permissions),
        }
    }

    #[cfg(unix)]
    fn metadata(self) -> io::Result<Metadata> {
        match self.access {
            TargetAccess::Path(path) => fs::symlink_metadata(path),
            TargetAccess::Open(file) => file.metadata(),
        }
    }

    #[cfg(unix)]
    fn set_owner(self, uid: Option<u32>, gid: Option<u32>) -> io::Result<()> {
        match self.access {
            TargetAccess::Path(path) => std::os::unix::fs::chown(path, uid, gid),
            TargetAccess::Open(file) => std::os::unix::fs::fchown(file, uid, gid),
        }
    }

    fn io_error(self, operation: FileOperationKind, source: io::Error) -> Error {
        io_error(operation, self.reported_path, source)
    }
}

/// Checks a source and opens it. When `required_root` is set, the source must
/// still resolve inside it.
pub(crate) fn open_source_file(
    operation: FileOperationKind,
    source_path: &Path,
    required_root: Option<&Path>,
) -> Result<SourceFile> {
    let checked = ensure_source_file_safe(operation, source_path, required_root)?;
    open_checked_source_file(operation, source_path, checked)
}

/// Opens a source and refuses it unless it is the file that was checked, because
/// another file can take the path between the two.
fn open_checked_source_file(
    operation: FileOperationKind,
    source_path: &Path,
    checked: FileIdentity,
) -> Result<SourceFile> {
    let path_error = |source| io_error(operation, source_path, source);
    let file = File::open(source_path).map_err(path_error)?;
    let metadata = file.metadata().map_err(path_error)?;
    if !metadata.is_file() || open_file_identity(&file, &metadata).map_err(path_error)? != checked {
        return conflict(
            operation,
            source_path.to_path_buf(),
            "source changed before apply",
        );
    }

    Ok(SourceFile { file, metadata })
}

pub(crate) fn apply_metadata(
    operation: FileOperationKind,
    source_path: &Path,
    target_path: &Path,
    policy: MetadataPolicy,
    target_kind: MetadataTarget,
    reporter: Option<&mut dyn Reporter>,
) -> Result<Option<crate::BootstrapWarning>> {
    let metadata = metadata(source_path, operation)?;
    apply_metadata_from_source(
        operation,
        TargetFile::at(target_path),
        &metadata,
        policy,
        target_kind,
        reporter,
    )
}

fn apply_metadata_from_source(
    operation: FileOperationKind,
    target: TargetFile<'_>,
    metadata: &Metadata,
    policy: MetadataPolicy,
    target_kind: MetadataTarget,
    reporter: Option<&mut dyn Reporter>,
) -> Result<Option<crate::BootstrapWarning>> {
    let ownership_warning = apply_ownership(operation, target, metadata, policy, reporter)?;
    apply_times_and_permissions(operation, target, metadata, policy, target_kind)?;
    Ok(ownership_warning)
}

fn apply_times_and_permissions(
    operation: FileOperationKind,
    target: TargetFile<'_>,
    metadata: &Metadata,
    policy: MetadataPolicy,
    target_kind: MetadataTarget,
) -> Result<()> {
    if target_kind == MetadataTarget::File {
        apply_file_times(operation, target, metadata)?;
    }
    if policy.permissions {
        target
            .set_permissions(metadata.permissions())
            .map_err(|source| target.io_error(operation, source))?;
    }
    Ok(())
}

fn apply_file_times(
    operation: FileOperationKind,
    target: TargetFile<'_>,
    metadata: &Metadata,
) -> Result<()> {
    let mut times = FileTimes::new();
    if let Ok(accessed) = metadata.accessed() {
        times = times.set_accessed(accessed);
    }
    if let Ok(modified) = metadata.modified() {
        times = times.set_modified(modified);
    }
    target
        .set_times(times)
        .map_err(|source| target.io_error(operation, source))
}

#[cfg(windows)]
fn set_file_times(path: &Path, times: FileTimes) -> io::Result<()> {
    // Unlike write access, Windows grants this on a read-only file.
    const FILE_WRITE_ATTRIBUTES: u32 = 0x100;

    File::options()
        .access_mode(FILE_WRITE_ATTRIBUTES)
        .open(path)?
        .set_times(times)
}

#[cfg(not(windows))]
fn set_file_times(path: &Path, times: FileTimes) -> io::Result<()> {
    File::open(path)
        .and_then(|file| file.set_times(times))
        .or_else(|error| {
            if error.kind() == io::ErrorKind::PermissionDenied {
                File::options().write(true).open(path)?.set_times(times)
            } else {
                Err(error)
            }
        })
}

#[cfg(unix)]
fn apply_ownership(
    operation: FileOperationKind,
    target: TargetFile<'_>,
    metadata: &Metadata,
    policy: MetadataPolicy,
    reporter: Option<&mut dyn Reporter>,
) -> Result<Option<crate::BootstrapWarning>> {
    if !policy.owner && !policy.group {
        return Ok(None);
    }

    let target_metadata = target
        .metadata()
        .map_err(|source| target.io_error(operation, source))?;
    let uid = (policy.owner && metadata.uid() != target_metadata.uid()).then_some(metadata.uid());
    let gid = (policy.group && metadata.gid() != target_metadata.gid()).then_some(metadata.gid());
    if uid.is_none() && gid.is_none() {
        return Ok(None);
    }

    match target.set_owner(uid, gid) {
        Ok(()) => Ok(None),
        Err(source) if source.kind() == std::io::ErrorKind::PermissionDenied => {
            let warning = crate::BootstrapWarning {
                path: target.reported_path.to_path_buf(),
                reason: source.to_string(),
            };
            if let Some(reporter) = reporter {
                report(
                    reporter,
                    OutputEvent::OwnershipWarning {
                        path: warning.path.clone(),
                        reason: warning.reason.clone(),
                    },
                )?;
            }
            Ok(Some(warning))
        }
        Err(source) => Err(target.io_error(operation, source)),
    }
}

#[cfg(not(unix))]
fn apply_ownership(
    _operation: FileOperationKind,
    _target: TargetFile<'_>,
    _metadata: &Metadata,
    _policy: MetadataPolicy,
    _reporter: Option<&mut dyn Reporter>,
) -> Result<Option<crate::BootstrapWarning>> {
    Ok(None)
}

/// Checks that a source is a regular file inside `required_root`, and returns its
/// identity.
fn ensure_source_file_safe(
    operation: FileOperationKind,
    source_path: &Path,
    required_root: Option<&Path>,
) -> Result<FileIdentity> {
    let metadata = metadata(source_path, operation)?;
    if metadata.file_type().is_symlink() {
        return conflict(
            operation,
            source_path.to_path_buf(),
            "source changed to a symlink before apply",
        );
    }
    if !metadata.is_file() {
        return conflict(
            operation,
            source_path.to_path_buf(),
            "source file type changed before apply",
        );
    }
    let identity = path_identity(source_path, &metadata)
        .map_err(|source| io_error(operation, source_path, source))?;

    let source_path =
        paths::canonicalize(source_path).map_err(|source| Error::FileOperationIo {
            operation: operation.as_str(),
            path: source_path.to_path_buf(),
            source,
        })?;
    if let Some(root_path) = required_root {
        let root_path =
            paths::canonicalize(root_path).map_err(|source| Error::FileOperationIo {
                operation: operation.as_str(),
                path: root_path.to_path_buf(),
                source,
            })?;
        if !paths::is_within(&source_path, &root_path) {
            return conflict(
                operation,
                source_path,
                "source resolves outside root during apply",
            );
        }
    }

    Ok(identity)
}

pub(crate) fn ensure_preserved_source_symlink_safe(
    plan: &ActionPlan,
    operation: FileOperationKind,
    source_path: &Path,
    target_path: &Path,
    link_target: &Path,
    final_target: &Path,
    target_is_dir: bool,
) -> Result<()> {
    let metadata = metadata(source_path, operation)?;
    if !metadata.file_type().is_symlink() {
        return conflict(
            operation,
            source_path.to_path_buf(),
            "source changed from a symlink before apply",
        );
    }

    let source_target = paths::canonicalize(source_path).map_err(|source| {
        if source.kind() == std::io::ErrorKind::NotFound {
            return Error::FileOperationConflict {
                operation: operation.as_str(),
                path: source_path.to_path_buf(),
                message: "source symlink changed before apply".to_owned(),
            };
        }
        Error::FileOperationIo {
            operation: operation.as_str(),
            path: source_path.to_path_buf(),
            source,
        }
    })?;
    let root_path = paths::canonicalize(&plan.context().root_path).map_err(|source| {
        Error::FileOperationIo {
            operation: operation.as_str(),
            path: plan.context().root_path.clone(),
            source,
        }
    })?;
    if !source_target.starts_with(&root_path) {
        return conflict(
            operation,
            source_target,
            "source symlink resolves outside root during apply",
        );
    }

    let (current_link_target, current_final_target, current_target_is_dir) =
        preserved_source_link(plan, operation, source_path, target_path)?;
    if current_link_target.as_os_str() != link_target.as_os_str()
        || current_final_target != final_target
        || current_target_is_dir != target_is_dir
    {
        return conflict(
            operation,
            source_path.to_path_buf(),
            "source symlink changed before apply",
        );
    }

    Ok(())
}

fn ensure_target_parent_exists(
    operation: FileOperationKind,
    path: &Path,
    worktree_path: &Path,
) -> Result<()> {
    let anchor = matching_target_anchor(path, worktree_path);
    ensure_anchored_parent_exists(operation, path, anchor.as_deref())
}

/// Checks the ancestors of a target up to `anchor`. Without one, the target is
/// outside the worktree on purpose.
fn ensure_anchored_parent_exists(
    operation: FileOperationKind,
    path: &Path,
    anchor: Option<&Path>,
) -> Result<()> {
    anchor.map_or(Ok(()), |anchor| {
        ensure_target_ancestors(operation, target_parent(path, anchor), anchor, true)
    })
}

fn remove_file(operation: FileOperationKind, path: &Path) -> Result<()> {
    remove_file_or_link(path).map_err(|source| io_error(operation, path, source))
}

/// Removes a file or a link of any kind, but never a real directory.
fn remove_file_or_link(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    if fs::symlink_metadata(path)?.file_type().is_symlink_dir() {
        return fs::remove_dir(path);
    }

    fs::remove_file(path)
}

pub(crate) fn remove_any(
    operation: FileOperationKind,
    path: &Path,
    worktree_path: &Path,
) -> Result<()> {
    if let Some(anchor) = matching_target_anchor(path, worktree_path) {
        ensure_target_ancestors(
            operation,
            target_parent(path, anchor.as_ref()),
            anchor.as_ref(),
            true,
        )?;
    }

    let metadata = metadata(path, operation)?;
    if metadata.is_dir() {
        fs::remove_dir_all(path).map_err(|source| Error::FileOperationIo {
            operation: operation.as_str(),
            path: path.to_path_buf(),
            source,
        })
    } else {
        remove_file(operation, path)
    }
}

fn target_parent<'a>(path: &'a Path, worktree_path: &'a Path) -> &'a Path {
    if path == worktree_path {
        return worktree_path;
    }

    path.parent().unwrap_or(worktree_path)
}

pub(crate) fn create_symlink(
    operation: FileOperationKind,
    source: &Path,
    target_is_dir: bool,
    target: &Path,
    worktree_path: &Path,
) -> Result<()> {
    ensure_target_parent_exists(operation, target, worktree_path)?;
    create_symlink_impl(source, target, target_is_dir).map_err(|source| Error::FileOperationIo {
        operation: operation.as_str(),
        path: target.to_path_buf(),
        source,
    })
}

#[cfg(unix)]
fn create_symlink_impl(source: &Path, target: &Path, _target_is_dir: bool) -> std::io::Result<()> {
    std::os::unix::fs::symlink(source, target)
}

#[cfg(windows)]
fn create_symlink_impl(source: &Path, target: &Path, target_is_dir: bool) -> std::io::Result<()> {
    if target_is_dir {
        std::os::windows::fs::symlink_dir(source, target)
    } else {
        std::os::windows::fs::symlink_file(source, target)
    }
}

pub(crate) fn preserved_source_link(
    plan: &ActionPlan,
    operation: FileOperationKind,
    source_path: &Path,
    target_path: &Path,
) -> Result<(PathBuf, PathBuf, bool)> {
    let raw_target = fs::read_link(source_path).map_err(|source| Error::FileOperationIo {
        operation: operation.as_str(),
        path: source_path.to_path_buf(),
        source,
    })?;
    if raw_target.as_os_str().is_empty() {
        return conflict(
            operation,
            source_path.to_path_buf(),
            "source symlink target is empty",
        );
    }

    // The text applies to the directory that holds the link, however the link
    // is reached.
    let source_parent = paths::parent_dir(source_path);
    let resolved_target = paths::canonicalize(source_parent)
        .and_then(|directory| {
            paths::follow_links_before_parents(&directory, source_parent, &raw_target)
        })
        .map_err(|source| io_error(operation, source_path, source))?;
    let target_is_dir = fs::metadata(&resolved_target)
        .map(|metadata| metadata.is_dir())
        .unwrap_or(false);
    let final_target = path_in_root(&resolved_target, &plan.context().root_path)
        .map(|relative| plan.context().worktree_path.join(relative))
        .unwrap_or(resolved_target);
    let target_parent = target_path.parent().unwrap_or_else(|| Path::new("."));
    let link_target = match relative_path(target_parent, &final_target) {
        Some(relative) if !has_same_steps(&relative, &raw_target) => relative,
        _ => raw_target,
    };

    Ok((link_target, final_target, target_is_dir))
}

/// Returns the root-relative path of a normalized `path` that leads into the
/// root, even when it does not spell the root like `root_path`.
fn path_in_root(path: &Path, root_path: &Path) -> Option<PathBuf> {
    if let Ok(relative) = path.strip_prefix(root_path)
        && !relative.starts_with("..")
    {
        return Some(relative.to_path_buf());
    }

    let root_path = paths::canonicalize(root_path).ok()?;
    let through = |ancestor: &Path| {
        let rest = path.strip_prefix(ancestor).ok()?;
        let ancestor = paths::canonicalize(paths::or_current_dir(ancestor)).ok()?;
        normalize_lexical(&ancestor.join(rest))
            .strip_prefix(&root_path)
            .ok()
            .map(Path::to_path_buf)
    };
    // The topmost ancestor, so that a link inside the root keeps its name.
    path.ancestors().filter_map(through).last()
}

/// Returns whether two paths differ at most in separators and `.` components.
fn has_same_steps(left: &Path, right: &Path) -> bool {
    let steps = |path: &Path| {
        path.components()
            .filter(|component| *component != Component::CurDir)
            .map(|component| component.as_os_str().to_owned())
            .collect::<Vec<_>>()
    };
    steps(left) == steps(right)
}

pub(crate) fn metadata(path: &Path, operation: FileOperationKind) -> Result<Metadata> {
    fs::symlink_metadata(path).map_err(|source| Error::FileOperationIo {
        operation: operation.as_str(),
        path: path.to_path_buf(),
        source,
    })
}

pub(crate) fn maybe_metadata(
    path: &Path,
    operation: FileOperationKind,
) -> Result<Option<Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(Error::FileOperationIo {
            operation: operation.as_str(),
            path: path.to_path_buf(),
            source,
        }),
    }
}

fn io_error(operation: FileOperationKind, path: &Path, source: io::Error) -> Error {
    Error::FileOperationIo {
        operation: operation.as_str(),
        path: path.to_path_buf(),
        source,
    }
}

pub(crate) fn conflict<T>(
    operation: FileOperationKind,
    path: PathBuf,
    message: impl Into<String>,
) -> Result<T> {
    Err(Error::FileOperationConflict {
        operation: operation.as_str(),
        path,
        message: message.into(),
    })
}

pub(crate) fn relative_path(from: &Path, to: &Path) -> Option<PathBuf> {
    let from_components = comparable_components(from)?;
    let to_components = comparable_components(to)?;

    if from_components.first() != to_components.first() {
        return None;
    }

    let common_len = from_components
        .iter()
        .zip(&to_components)
        .take_while(|(left, right)| left == right)
        .count();
    let mut relative = PathBuf::new();

    for _ in &from_components[common_len..] {
        relative.push("..");
    }
    for component in &to_components[common_len..] {
        relative.push(component);
    }

    if relative.as_os_str().is_empty() {
        relative.push(".");
    }

    Some(relative)
}

fn comparable_components(path: &Path) -> Option<Vec<PathBuf>> {
    let mut components = Vec::new();

    for component in path.components() {
        match component {
            Component::Prefix(prefix) => components.push(PathBuf::from(prefix.as_os_str())),
            Component::RootDir => components.push(PathBuf::from(component.as_os_str())),
            Component::Normal(part) => components.push(PathBuf::from(part)),
            Component::CurDir => {}
            Component::ParentDir => return None,
        }
    }

    Some(components)
}

#[cfg(unix)]
fn report(reporter: &mut dyn Reporter, event: OutputEvent) -> Result<()> {
    reporter
        .report(event)
        .map_err(|source| Error::Output { source })
}

#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;
