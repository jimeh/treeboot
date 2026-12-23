use std::ffi::OsStr;
use std::path::{Component, Path};

pub(crate) fn symlink_file(
    target: impl AsRef<Path>,
    link: impl AsRef<Path>,
) -> std::io::Result<()> {
    let target = target.as_ref();
    let link = link.as_ref();

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link)
    }
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_file(target, link)
    }
}

pub(crate) fn symlink_dir(target: impl AsRef<Path>, link: impl AsRef<Path>) -> std::io::Result<()> {
    let target = target.as_ref();
    let link = link.as_ref();

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link)
    }
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_dir(target, link)
    }
}

/// Returns `count` distinct path pattern entries that each compile alone but
/// together exceed the glob compiler's size limit at about 25 entries.
///
/// Each entry expands to 256 brace combinations with several wildcards, so
/// the combined regex set grows quickly.
pub(crate) fn oversized_pattern_entries(count: usize) -> Vec<String> {
    (0..count)
        .map(|n| {
            format!("x/*{n}*?a*?b*?c*[ab]*{{a,b}}{{c,d}}{{e,f}}{{g,h}}{{i,j}}{{k,l}}{{m,n}}{{o,p}}")
        })
        .collect()
}

/// Returns whether `directory`'s file system reaches one entry through names
/// that differ only in case.
///
/// Tests that need this return early elsewhere. CI on macOS and Windows must
/// have it, so that those tests cannot pass there without running.
pub(crate) fn case_aliases(directory: &Path) -> bool {
    let aliased = names_alias(directory, "probe", "PROBE");
    assert!(
        aliased || !(cfg!(any(target_os = "macos", windows)) && std::env::var_os("CI").is_some()),
        "the temp directory should be case-insensitive in CI"
    );
    aliased
}

/// Like [`case_aliases`], for names that differ only in Unicode normalization.
/// Only macOS CI must have it.
pub(crate) fn unicode_aliases(directory: &Path) -> bool {
    let aliased = names_alias(directory, "probe-e\u{301}", "probe-\u{e9}");
    assert!(
        aliased || !(cfg!(target_os = "macos") && std::env::var_os("CI").is_some()),
        "the temp directory should be normalization-insensitive in CI"
    );
    aliased
}

fn names_alias(directory: &Path, first: &str, second: &str) -> bool {
    let probe = directory.join(first);
    std::fs::write(&probe, "").expect("probe should be written");
    let aliased = directory
        .join(second)
        .try_exists()
        .expect("probe should be readable");
    std::fs::remove_file(probe).expect("probe should be removed");
    aliased
}

/// Returns every sequence of up to `max_tokens` tokens, including the empty
/// one.
pub(crate) fn sequences(tokens: &[&str], max_tokens: usize) -> Vec<String> {
    let mut all = vec![String::new()];
    let mut longest = 0..1;
    for _ in 0..max_tokens {
        let end = all.len();
        for index in longest {
            for token in tokens {
                all.push(format!("{}{token}", all[index]));
            }
        }
        longest = end..all.len();
    }

    all
}

/// Where a path leads, worked out without looking at the file system.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Destination<'a> {
    pub(crate) absolute: bool,
    /// How many levels the path climbs above its start.
    pub(crate) climbs: usize,
    /// The names it then descends through.
    pub(crate) names: Vec<&'a OsStr>,
}

/// Follows `path` one component at a time. `..` undoes the last descent; with
/// none left it climbs, except at the root, which is its own parent. Prefixes
/// are not modelled.
pub(crate) fn destination(path: &Path) -> Destination<'_> {
    let absolute = path.has_root();
    let mut climbs = 0;
    let mut names = Vec::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                if names.pop().is_none() && !absolute {
                    climbs += 1;
                }
            }
            Component::Normal(name) => names.push(name),
            Component::Prefix(_) | Component::RootDir | Component::CurDir => {}
        }
    }

    Destination {
        absolute,
        climbs,
        names,
    }
}

/// Returns every path of up to `max_len` characters over `/`, `.`, `a`, and
/// `b`, except those Windows reads as having a prefix, such as `//a/b`.
pub(crate) fn short_paths(max_len: usize) -> Vec<String> {
    let mut paths = sequences(&["/", ".", "a", "b"], max_len);
    paths.retain(|path| {
        !matches!(
            Path::new(path).components().next(),
            Some(Component::Prefix(_))
        )
    });
    paths
}

/// A file that another user owns, unless root runs the tests.
#[cfg(unix)]
pub(crate) const FOREIGN_FILE: &str = "/etc/passwd";

/// Returns why this user cannot give a file in `directory` the owner of
/// [`FOREIGN_FILE`], or `None` for a user who can.
///
/// The permission is normally denied. In a user namespace that does not map the
/// owner, the error is a different one.
#[cfg(unix)]
pub(crate) fn foreign_owner_error(directory: &Path) -> Option<std::io::ErrorKind> {
    use std::os::unix::fs::{MetadataExt, chown};

    let foreign = std::fs::metadata(FOREIGN_FILE).expect("foreign file should exist");
    let probe = directory.join("probe");
    std::fs::write(&probe, "").expect("probe should be written");
    let own = std::fs::metadata(&probe).expect("probe metadata should be readable");
    // Like a copy, which leaves an owner or group that already matches alone.
    let uid = (own.uid() != foreign.uid()).then_some(foreign.uid());
    let gid = (own.gid() != foreign.gid()).then_some(foreign.gid());
    let given = chown(&probe, uid, gid);
    std::fs::remove_file(probe).expect("probe should be removed");
    given.err().map(|error| error.kind())
}
