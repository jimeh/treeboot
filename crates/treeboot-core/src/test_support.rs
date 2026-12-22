use std::path::Path;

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
