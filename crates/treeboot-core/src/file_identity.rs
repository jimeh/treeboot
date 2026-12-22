//! Tells file system entries apart whatever name or handle reaches them.

use std::fs::{File, Metadata};
use std::io;
use std::path::Path;

/// The volume and the file's number on it. Hard links to one file share an
/// identity.
pub(crate) type FileIdentity = (u64, u64);

/// Identifies the entry at `path`, whose own metadata is `metadata`. A link is
/// not followed.
#[cfg(unix)]
pub(crate) fn path_identity(_path: &Path, metadata: &Metadata) -> io::Result<FileIdentity> {
    Ok(metadata_identity(metadata))
}

/// Identifies an open file, whose metadata is `metadata`.
#[cfg(unix)]
pub(crate) fn open_file_identity(_file: &File, metadata: &Metadata) -> io::Result<FileIdentity> {
    Ok(metadata_identity(metadata))
}

#[cfg(unix)]
fn metadata_identity(metadata: &Metadata) -> FileIdentity {
    use std::os::unix::fs::MetadataExt;

    (metadata.dev(), metadata.ino())
}

/// Identifies the entry at `path`, whose own metadata is `metadata`. A link is
/// not followed.
#[cfg(windows)]
pub(crate) fn path_identity(path: &Path, metadata: &Metadata) -> io::Result<FileIdentity> {
    use std::os::windows::fs::OpenOptionsExt;

    // Both flags are needed to open a directory, and a link itself rather than
    // what it points to.
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;

    // Access mode 0 reads attributes only, so files that are locked or not
    // readable can still be identified.
    let file = File::options()
        .access_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    open_file_identity(&file, metadata)
}

/// Identifies an open file, whose metadata is `metadata`.
#[cfg(windows)]
pub(crate) fn open_file_identity(file: &File, _metadata: &Metadata) -> io::Result<FileIdentity> {
    let information = winapi_util::file::information(file)?;

    Ok((information.volume_serial_number(), information.file_index()))
}
