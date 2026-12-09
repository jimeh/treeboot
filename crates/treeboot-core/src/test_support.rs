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
