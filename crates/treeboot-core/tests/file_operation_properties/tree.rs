//! File trees: the values cases are made of, their on-disk fixture, and
//! snapshots of what is really there.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::fs::{self, File, FileTimes, FileType};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

use tempfile::TempDir;

/// Operation source below the fixture base.
pub const SOURCE: &str = "root/src";
/// Operation target below the fixture base. It is deeper than the source, so a
/// preserved link always needs a rewrite, and its parent is missing whenever
/// the target is.
pub const TARGET: &str = "worktree/out/deep/dst";
pub const TARGET_PARENT: &str = "worktree/out/deep";

const FROZEN_DIRECTORY_TIME: u64 = 900_000_000;

/// Nodes by path below the operation source or target. The empty path is the
/// source or target itself, and an empty tree means that it is missing.
pub type Tree = BTreeMap<PathBuf, Node>;

/// A mode of `None` is only used in predictions, for "not specified".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Node {
    File {
        content: &'static str,
        modified: u64,
        mode: Option<u32>,
    },
    Directory {
        mode: Option<u32>,
    },
    Link(Referent),
}

impl Node {
    pub const fn is_directory(self) -> bool {
        matches!(self, Self::Directory { .. })
    }
}

/// What a link points at. All but the last are in the root checkout for a
/// source link, and at the same path in the worktree for a target link. The
/// last is outside both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Referent {
    File,
    Directory,
    /// The file, by a text with a trailing separator. Such a link is broken.
    SlashedFile,
    /// The directory, by a text with a trailing separator.
    SlashedDirectory,
    /// The directory, by a text with `..` after a link. Only the platform's way
    /// to read `..` leads there. The other one leads to a decoy.
    DirectoryPastLink,
    Missing,
    Elsewhere,
}

/// A directory link below a checkout, and its text. From the link, `../dir` leads
/// to `ref/dir` the way this platform reads it, and to `ref/decoy/dir` the other
/// way: Windows removes the link's name together with `..`, and Unix follows it.
const DETOUR: (&str, &str) = if cfg!(windows) {
    ("ref/detour", "decoy/sub")
} else {
    ("ref/decoy/detour", "../sub")
};

/// Returns the text of a link at `path` below `side`, which is [`SOURCE`] or
/// [`TARGET`].
pub fn link_text(side: &str, path: &Path, referent: Referent) -> PathBuf {
    let link = Path::new(side).join(path);
    let checkout = link.iter().next().expect("side should name a checkout");
    let destination: PathBuf = match referent {
        Referent::File | Referent::SlashedFile => [checkout, OsStr::new("ref"), OsStr::new("file")]
            .iter()
            .collect(),
        Referent::Directory | Referent::SlashedDirectory => {
            [checkout, OsStr::new("ref"), OsStr::new("dir")]
                .iter()
                .collect()
        }
        Referent::DirectoryPastLink => Path::new(checkout).join(DETOUR.0).join("../dir"),
        Referent::Missing => [checkout, OsStr::new("ref"), OsStr::new("missing")]
            .iter()
            .collect(),
        Referent::Elsewhere => PathBuf::from("elsewhere"),
    };
    let from: Vec<_> = link
        .parent()
        .expect("link should have a parent")
        .iter()
        .collect();
    let to: Vec<_> = destination.iter().collect();
    let shared = from
        .iter()
        .zip(&to)
        .take_while(|(from, to)| from == to)
        .count();

    let mut text: PathBuf = std::iter::repeat_n(OsStr::new(".."), from.len() - shared)
        .chain(to[shared..].iter().copied())
        .collect();
    if matches!(referent, Referent::SlashedFile | Referent::SlashedDirectory) {
        text.push("");
    }
    text
}

/// One path on disk, or a prediction of it in which `None` matches anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    kind: Kind,
    mode: Option<u32>,
    owner: Option<(u32, u32)>,
    modified: Option<SystemTime>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Kind {
    File(Vec<u8>),
    Directory,
    /// Not a path, because paths compare equal with and without a trailing
    /// separator, which breaks a link to a file.
    Link(OsString),
}

impl Entry {
    fn expected(path: &Path, node: Node) -> Self {
        let (kind, mode, modified) = match node {
            Node::File {
                content,
                modified,
                mode,
            } => (
                Kind::File(content.into()),
                mode.map(visible_file_mode),
                Some(at(modified)),
            ),
            Node::Directory { mode } => (Kind::Directory, mode.filter(|_| cfg!(unix)), None),
            Node::Link(referent) => (
                Kind::Link(link_text(TARGET, path, referent).into_os_string()),
                None,
                None,
            ),
        };
        Self {
            kind,
            mode,
            owner: None,
            modified,
        }
    }

    fn read(path: &Path) -> Self {
        let metadata = fs::symlink_metadata(path).expect("snapshot path should be readable");
        let modified = metadata
            .modified()
            .expect("modified time should be readable");
        let (kind, mode, modified) = if metadata.is_symlink() {
            (
                Kind::Link(
                    fs::read_link(path)
                        .expect("link should be readable")
                        .into_os_string(),
                ),
                None,
                None,
            )
        } else if metadata.is_dir() {
            (Kind::Directory, directory_mode(&metadata), Some(modified))
        } else {
            (
                Kind::File(fs::read(path).expect("file should be readable")),
                Some(file_mode(&metadata)),
                Some(modified),
            )
        };
        Self {
            kind,
            mode,
            owner: owner(&metadata),
            modified,
        }
    }

    fn agrees_with(&self, actual: &Self) -> bool {
        fn matches<T: PartialEq>(expected: &Option<T>, actual: &Option<T>) -> bool {
            expected.is_none() || expected == actual
        }

        self.kind == actual.kind
            && matches(&self.mode, &actual.mode)
            && matches(&self.owner, &actual.owner)
            && matches(&self.modified, &actual.modified)
    }

    fn describe(&self) -> String {
        let mut text = match &self.kind {
            Kind::File(content) => format!("file {:?}", String::from_utf8_lossy(content)),
            Kind::Directory => "directory".to_owned(),
            Kind::Link(target) => format!("link to {}", Path::new(target).display()),
        };
        if let Some(mode) = self.mode {
            write!(text, " {mode:04o}").expect("writing to a string should succeed");
        }
        if let Some(modified) = self.modified {
            let seconds = modified
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default();
            write!(text, " modified {}", seconds.as_secs_f64())
                .expect("writing to a string should succeed");
        }
        if let Some((uid, gid)) = self.owner {
            write!(text, " owner {uid}:{gid}").expect("writing to a string should succeed");
        }
        text
    }
}

/// Everything below some directory, by path below the fixture base.
#[derive(Debug, Clone)]
pub struct Snapshot(BTreeMap<PathBuf, Entry>);

impl Snapshot {
    pub fn expected_target(tree: &Tree) -> Self {
        Self(
            tree.iter()
                .map(|(path, node)| (below(TARGET, path), Entry::expected(path, *node)))
                .collect(),
        )
    }

    pub fn retain(mut self, keep: impl Fn(&Path) -> bool) -> Self {
        self.0.retain(|path, _| keep(path));
        self
    }

    pub fn contains(&self, path: &str) -> bool {
        self.0.contains_key(Path::new(path))
    }

    pub fn without_directory_times(mut self, below: &str) -> Self {
        for (path, entry) in &mut self.0 {
            if path.starts_with(below) && entry.kind == Kind::Directory {
                entry.modified = None;
            }
        }
        self
    }

    /// Compares an actual snapshot with this expected one.
    pub fn expect(&self, actual: &Self, what: &str) -> Result<(), String> {
        let mut lines = String::new();
        let paths = self
            .0
            .keys()
            .chain(actual.0.keys().filter(|path| !self.0.contains_key(*path)));
        for path in paths {
            let (expected, actual) = (self.0.get(path), actual.0.get(path));
            if let (Some(expected), Some(actual)) = (expected, actual)
                && expected.agrees_with(actual)
            {
                continue;
            }
            let describe = |entry: Option<&Entry>| entry.map_or("nothing".into(), Entry::describe);
            write!(
                lines,
                "\n  {}\n    - expected {}\n    + actual   {}",
                path.display(),
                describe(expected),
                describe(actual)
            )
            .expect("writing to a string should succeed");
        }

        if lines.is_empty() {
            Ok(())
        } else {
            Err(format!("{what}:{lines}"))
        }
    }
}

/// Joins without the trailing separator that `Path::join` adds for an empty
/// path.
pub fn below(side: &str, path: &Path) -> PathBuf {
    Path::new(side).iter().chain(path).collect()
}

/// A case's trees on disk, with a root checkout, a worktree, and a directory
/// outside both. Each holds files that no operation may touch.
pub struct Fixture {
    base: PathBuf,
    _temp: TempDir,
}

impl Fixture {
    pub fn new(source: &Tree, target: &Tree) -> Self {
        let temp = TempDir::new().expect("tempdir should be created");
        // Temp paths are aliases on macOS and Windows.
        let base = dunce::canonicalize(temp.path()).expect("tempdir should canonicalize");
        let fixture = Self { base, _temp: temp };

        // The names below each referent also occur in generated trees, so
        // following a link finds something to read, replace, or delete.
        for referent in [
            "root/ref/dir",
            "root/ref/decoy/dir",
            "worktree/ref/dir",
            "worktree/ref/decoy/dir",
            "elsewhere",
        ] {
            fixture.write_bystander(&format!("{referent}/keep"));
            fixture.write_bystander(&format!("{referent}/a/keep"));
        }
        for bystander in [
            "root/ref/file",
            "root/ref/sub/file",
            "root/ref/decoy/sub/file",
            "worktree/ref/file",
            "worktree/ref/sub/file",
            "worktree/ref/decoy/sub/file",
            "root/other",
            "worktree/out/other",
        ] {
            fixture.write_bystander(bystander);
        }
        if symlinks_supported() {
            let text: PathBuf = Path::new(DETOUR.1).iter().collect();
            for checkout in ["root", "worktree"] {
                symlink(&text, &fixture.path(checkout).join(DETOUR.0), true)
                    .expect("symlink should be created");
            }
        }
        fixture.write_tree(SOURCE, source);
        if !target.is_empty() {
            fixture.write_bystander("worktree/out/deep/other");
            fixture.write_tree(TARGET, target);
        }
        fixture.freeze_directory_times();
        fixture
    }

    pub fn path(&self, path: &str) -> PathBuf {
        below_base(&self.base, path)
    }

    pub fn snapshot(&self) -> Snapshot {
        let entries = walk(&self.base).into_iter().map(|(path, _)| {
            let relative = path
                .strip_prefix(&self.base)
                .expect("path should be in base");
            (relative.to_path_buf(), Entry::read(&path))
        });
        Snapshot(entries.collect())
    }

    /// Gives every directory an old modified time, so that adding, removing,
    /// or replacing an entry shows even when the entry ends up identical.
    /// Windows cannot open a directory to set its time this way.
    pub fn freeze_directory_times(&self) {
        if cfg!(unix) {
            for (path, _) in walk(&self.base)
                .iter()
                .filter(|(_, file_type)| file_type.is_dir())
            {
                set_modified(path, FROZEN_DIRECTORY_TIME);
            }
        }
    }

    fn write_bystander(&self, path: &str) {
        let path = self.path(path);
        let parent = path.parent().expect("bystander should have a parent");
        fs::create_dir_all(parent).expect("bystander parent should be created");
        write_file(&path, "bystander", 1_000_000_000, 0o644);
    }

    fn write_tree(&self, side: &str, tree: &Tree) {
        for (path, node) in tree {
            let link_target = |referent| link_text(side, path, referent);
            let path = below_base(&self.base, below(side, path));
            match *node {
                Node::File {
                    content,
                    modified,
                    mode,
                } => write_file(&path, content, modified, mode.expect("mode should be set")),
                Node::Directory { .. } => {
                    fs::create_dir_all(&path).expect("directory should be created");
                }
                Node::Link(referent) => {
                    let to_directory = matches!(
                        referent,
                        Referent::Directory
                            | Referent::SlashedDirectory
                            | Referent::DirectoryPastLink
                            | Referent::Elsewhere
                    );
                    symlink(&link_target(referent), &path, to_directory)
                        .expect("symlink should be created");
                }
            }
        }
        // Modes come last, because children cannot be added to a read-only
        // directory.
        for (path, node) in tree {
            if let Node::Directory { mode: Some(mode) } = node {
                set_mode(&below_base(&self.base, below(side, path)), *mode);
            }
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        for (path, _) in walk(&self.base)
            .iter()
            .filter(|(_, file_type)| !file_type.is_symlink())
        {
            make_removable(path);
        }
    }
}

fn below_base(base: &Path, path: impl AsRef<Path>) -> PathBuf {
    base.iter().chain(path.as_ref()).collect()
}

/// Returns every path below a directory, without following links.
fn walk(directory: &Path) -> Vec<(PathBuf, FileType)> {
    let mut found = Vec::new();
    let mut directories = vec![directory.to_path_buf()];
    while let Some(directory) = directories.pop() {
        for entry in fs::read_dir(directory).expect("directory should be readable") {
            let entry = entry.expect("directory entry should be readable");
            let file_type = entry.file_type().expect("file type should be readable");
            if file_type.is_dir() {
                directories.push(entry.path());
            }
            found.push((entry.path(), file_type));
        }
    }
    found
}

fn at(seconds: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(seconds)
}

fn write_file(path: &Path, content: &str, modified: u64, mode: u32) {
    let mut file = File::create(path).expect("file should be created");
    file.write_all(content.as_bytes())
        .expect("file should be written");
    file.set_times(FileTimes::new().set_modified(at(modified)))
        .expect("modified time should be set");
    set_mode(path, mode);
}

fn set_modified(path: &Path, seconds: u64) {
    File::open(path)
        .and_then(|file| file.set_times(FileTimes::new().set_modified(at(seconds))))
        .expect("modified time should be set");
}

/// Returns whether this process can create symlinks, which Windows allows only
/// with extra privileges.
pub fn symlinks_supported() -> bool {
    static SUPPORTED: OnceLock<bool> = OnceLock::new();
    *SUPPORTED.get_or_init(|| {
        let temp = TempDir::new().expect("tempdir should be created");
        symlink(Path::new("missing"), &temp.path().join("link"), false).is_ok()
    })
}

#[cfg(unix)]
fn symlink(target: &Path, link: &Path, _to_directory: bool) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(windows)]
fn symlink(target: &Path, link: &Path, to_directory: bool) -> std::io::Result<()> {
    if to_directory {
        std::os::windows::fs::symlink_dir(target, link)
    } else {
        std::os::windows::fs::symlink_file(target, link)
    }
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;

    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("mode should be set");
}

/// Windows only has a read-only flag, and only files use it here.
#[cfg(windows)]
fn set_mode(path: &Path, mode: u32) {
    if mode & 0o222 == 0 && path.is_file() {
        let mut permissions = fs::metadata(path)
            .expect("file should be readable")
            .permissions();
        permissions.set_readonly(true);
        fs::set_permissions(path, permissions).expect("read-only flag should be set");
    }
}

#[cfg(unix)]
fn make_removable(path: &Path) {
    if path.is_dir() {
        set_mode(path, 0o755);
    }
}

#[cfg(windows)]
#[expect(
    clippy::permissions_set_readonly_false,
    reason = "Windows has no mode bits to widen"
)]
fn make_removable(path: &Path) {
    let mut permissions = fs::metadata(path)
        .expect("path should be readable")
        .permissions();
    permissions.set_readonly(false);
    fs::set_permissions(path, permissions).expect("read-only flag should be cleared");
}

/// Reduces a file mode to what this platform can store.
const fn visible_file_mode(mode: u32) -> u32 {
    if cfg!(unix) {
        mode
    } else if mode & 0o222 == 0 {
        0o444
    } else {
        0o644
    }
}

#[cfg(unix)]
fn file_mode(metadata: &fs::Metadata) -> u32 {
    use std::os::unix::fs::MetadataExt;

    metadata.mode() & 0o7777
}

#[cfg(windows)]
fn file_mode(metadata: &fs::Metadata) -> u32 {
    visible_file_mode(if metadata.permissions().readonly() {
        0o444
    } else {
        0o644
    })
}

#[cfg(unix)]
fn directory_mode(metadata: &fs::Metadata) -> Option<u32> {
    Some(file_mode(metadata))
}

#[cfg(windows)]
fn directory_mode(_metadata: &fs::Metadata) -> Option<u32> {
    None
}

#[cfg(unix)]
fn owner(metadata: &fs::Metadata) -> Option<(u32, u32)> {
    use std::os::unix::fs::MetadataExt;

    Some((metadata.uid(), metadata.gid()))
}

#[cfg(windows)]
fn owner(_metadata: &fs::Metadata) -> Option<(u32, u32)> {
    None
}
