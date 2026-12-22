//! The names target entries really have when a source name reaches them under
//! another spelling, as case- and normalization-insensitive file systems allow.

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs::{self, Metadata};
use std::io;
use std::path::{Path, PathBuf};

use crate::file_system::{conflict, maybe_metadata};
use crate::path_filter::PathIgnoreRules;
use crate::{Error, FileOperationKind, Result};

/// A path relative to the operation in one spelling, with the ignore state that
/// spelling has on its own. The default is the operation root, which is never
/// ignored.
#[derive(Debug, Clone, Default)]
pub(crate) struct SpelledPath {
    relative: PathBuf,
    ignored: bool,
}

impl SpelledPath {
    pub(crate) fn new(relative: &Path, ignored: bool) -> Self {
        Self {
            relative: relative.to_path_buf(),
            ignored,
        }
    }

    pub(crate) fn child(
        &self,
        name: &OsStr,
        is_dir: bool,
        rules: Option<&PathIgnoreRules>,
    ) -> Self {
        let relative = self.relative.join(name);
        let ignored = rules.is_some_and(|rules| rules.is_ignored(&relative, is_dir, self.ignored));
        Self { relative, ignored }
    }

    pub(crate) const fn is_ignored(&self) -> bool {
        self.ignored
    }
}

/// Judges the paths of one directory operation by the names their target
/// entries have.
///
/// Callers pass source-spelled paths relative to the operation. A path without
/// a target entry keeps its source name below the target spelling of its
/// parent, because that is the name copy or sync would create.
#[derive(Debug)]
pub(crate) struct TargetNames<'a> {
    operation: FileOperationKind,
    root: &'a Path,
    rules: &'a PathIgnoreRules,
    /// Resolved directories by source-spelled relative path.
    directories: HashMap<PathBuf, ResolvedDirectory>,
}

#[derive(Debug)]
struct ResolvedDirectory {
    spelled: SpelledPath,
    path: PathBuf,
    /// Whether this and every directory above it, up to the operation target,
    /// is a real directory. Nothing is looked up below any other path, so a
    /// lookup never follows a symlink.
    live: bool,
    listed: Option<ListedNames>,
}

impl<'a> TargetNames<'a> {
    pub(crate) fn new(
        operation: FileOperationKind,
        root: &'a Path,
        rules: &'a PathIgnoreRules,
    ) -> Self {
        Self {
            operation,
            root,
            rules,
            directories: HashMap::new(),
        }
    }

    /// Returns whether the source-spelled `relative` path is ignored under its
    /// target spelling.
    pub(crate) fn is_ignored(&mut self, relative: &Path, is_dir: bool) -> Result<bool> {
        self.spelled(relative, is_dir)
            .map(|spelled| spelled.ignored)
    }

    /// Returns the target spelling of the source-spelled `relative` path.
    pub(crate) fn spelled(&mut self, relative: &Path, is_dir: bool) -> Result<SpelledPath> {
        let (Some(parent), Some(name)) = (relative.parent(), relative.file_name()) else {
            return Ok(SpelledPath::default());
        };
        let (operation, rules) = (self.operation, self.rules);
        let parent = self.directory(parent)?;
        let name = parent.target_name(operation, name)?;

        Ok(parent.spelled.child(&name, is_dir, Some(rules)))
    }

    fn directory(&mut self, relative: &Path) -> Result<&mut ResolvedDirectory> {
        let directory = match self.directories.remove(relative) {
            Some(directory) => directory,
            None => self.resolve_directory(relative)?,
        };

        Ok(self
            .directories
            .entry(relative.to_path_buf())
            .or_insert(directory))
    }

    fn resolve_directory(&mut self, relative: &Path) -> Result<ResolvedDirectory> {
        let (operation, rules) = (self.operation, self.rules);
        let (spelled, path, parent_live) = match (relative.parent(), relative.file_name()) {
            (Some(parent), Some(name)) => {
                let parent = self.directory(parent)?;
                let name = parent.target_name(operation, name)?;
                (
                    parent.spelled.child(&name, true, Some(rules)),
                    parent.path.join(&name),
                    parent.live,
                )
            }
            _ => (SpelledPath::default(), self.root.to_path_buf(), true),
        };
        let live = parent_live
            && maybe_metadata(&path, operation)?.is_some_and(|metadata| metadata.is_dir());

        Ok(ResolvedDirectory {
            spelled,
            path,
            live,
            listed: None,
        })
    }
}

impl ResolvedDirectory {
    /// Returns the name of the target entry that `name` reaches, or `name`
    /// itself when there is no such entry.
    fn target_name(&mut self, operation: FileOperationKind, name: &OsStr) -> Result<OsString> {
        if !self.live {
            return Ok(name.to_owned());
        }
        let Some(metadata) = maybe_metadata(&self.path.join(name), operation)? else {
            return Ok(name.to_owned());
        };
        let listed = match &mut self.listed {
            Some(listed) => listed,
            None => {
                let names = list_names(&self.path, operation)?;
                self.listed.insert(ListedNames::new(names))
            }
        };

        listed.name_reached_by(operation, &self.path, name, &metadata)
    }
}

/// The names a target directory lists.
#[derive(Debug)]
struct ListedNames {
    names: HashSet<OsString>,
    /// The listed names by identity, read once a name that is not listed
    /// reaches an entry.
    by_identity: Option<HashMap<FileIdentity, Vec<OsString>>>,
}

impl ListedNames {
    fn new(names: impl IntoIterator<Item = OsString>) -> Self {
        Self {
            names: names.into_iter().collect(),
            by_identity: None,
        }
    }

    /// Returns the listed name of the entry that `name` reaches in `directory`,
    /// whose metadata is `metadata`.
    fn name_reached_by(
        &mut self,
        operation: FileOperationKind,
        directory: &Path,
        name: &OsStr,
        metadata: &Metadata,
    ) -> Result<OsString> {
        if self.names.contains(name) {
            return Ok(name.to_owned());
        }

        let path = directory.join(name);
        let identity = identity(&path, metadata, operation)?;
        let by_identity = match &mut self.by_identity {
            Some(by_identity) => by_identity,
            None => {
                let by_identity = names_by_identity(&self.names, directory, operation)?;
                self.by_identity.insert(by_identity)
            }
        };
        match single_name(by_identity, identity) {
            Ok(name) => Ok(name.to_owned()),
            Err(message) => conflict(operation, path, message),
        }
    }
}

/// Returns the names in the directory at `path`, in listing order.
pub(crate) fn list_names(path: &Path, operation: FileOperationKind) -> Result<Vec<OsString>> {
    fs::read_dir(path)
        .and_then(|entries| {
            entries
                .map(|entry| entry.map(|entry| entry.file_name()))
                .collect()
        })
        .map_err(|source| io_error(operation, path, source))
}

/// Returns the source name for each entry of `target_path` that a name in
/// `source_path` reaches only under another spelling, keyed by the entry's own
/// name in `target_names`.
///
/// An entry whose own name is in `source_path` too belongs to that name.
pub(crate) fn aliased_source_names(
    operation: FileOperationKind,
    source_path: &Path,
    target_path: &Path,
    target_names: &[OsString],
) -> Result<HashMap<OsString, OsString>> {
    let mut aliases = HashMap::new();
    let source_names = list_names(source_path, operation)?;
    let own_names = source_names.iter().collect::<HashSet<_>>();
    if target_names.iter().all(|name| own_names.contains(name)) {
        return Ok(aliases);
    }

    let mut listed = ListedNames::new(target_names.iter().cloned());
    for name in &source_names {
        if listed.names.contains(name) {
            continue;
        }
        let Some(metadata) = maybe_metadata(&target_path.join(name), operation)? else {
            continue;
        };
        let reached = listed.name_reached_by(operation, target_path, name, &metadata)?;
        if !own_names.contains(&reached) {
            aliases.entry(reached).or_insert_with(|| name.clone());
        }
    }

    Ok(aliases)
}

/// Identifies a file system entry whatever name reaches it: the volume and the
/// file's number on it. Hard links to one file share an identity.
type FileIdentity = (u64, u64);

fn names_by_identity(
    names: &HashSet<OsString>,
    directory: &Path,
    operation: FileOperationKind,
) -> Result<HashMap<FileIdentity, Vec<OsString>>> {
    let mut by_identity = HashMap::<_, Vec<_>>::new();
    for name in names {
        let path = directory.join(name);
        if let Some(metadata) = maybe_metadata(&path, operation)? {
            let identity = identity(&path, &metadata, operation)?;
            by_identity.entry(identity).or_default().push(name.clone());
        }
    }

    Ok(by_identity)
}

/// Returns the only name with `identity`, or why there is none.
fn single_name(
    by_identity: &HashMap<FileIdentity, Vec<OsString>>,
    identity: FileIdentity,
) -> std::result::Result<&OsStr, &'static str> {
    match by_identity.get(&identity).map(Vec::as_slice) {
        Some([name]) => Ok(name),
        Some([_, _, ..]) => Err("target name is ambiguous between several hard links"),
        Some([]) | None => Err("target name cannot be determined from its directory"),
    }
}

fn identity(
    path: &Path,
    metadata: &Metadata,
    operation: FileOperationKind,
) -> Result<FileIdentity> {
    file_identity(path, metadata).map_err(|source| io_error(operation, path, source))
}

#[cfg(unix)]
fn file_identity(_path: &Path, metadata: &Metadata) -> io::Result<FileIdentity> {
    use std::os::unix::fs::MetadataExt;

    Ok((metadata.dev(), metadata.ino()))
}

#[cfg(windows)]
fn file_identity(path: &Path, _metadata: &Metadata) -> io::Result<FileIdentity> {
    use std::os::windows::fs::OpenOptionsExt;

    // Both flags are needed to open a directory, and a link itself rather than
    // what it points to.
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;

    // Access mode 0 reads attributes only, so files that are locked or not
    // readable can still be identified.
    let file = fs::File::options()
        .access_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let information = winapi_util::file::information(&file)?;

    Ok((information.volume_serial_number(), information.file_index()))
}

fn io_error(operation: FileOperationKind, path: &Path, source: io::Error) -> Error {
    Error::FileOperationIo {
        operation: operation.as_str(),
        path: path.to_path_buf(),
        source,
    }
}

#[cfg(test)]
mod tests;
