use std::path::{Component, Path, PathBuf};

pub(crate) fn canonicalize(path: &Path) -> std::io::Result<PathBuf> {
    // `realpath` on macOS accepts a path or link text that ends in a separator
    // even when it leads to a regular file, although nothing can open that.
    if cfg!(target_os = "macos") {
        std::fs::metadata(path)?;
    }
    dunce::canonicalize(path)
}

pub(crate) fn normalize_maybe_existing(path: &Path) -> std::io::Result<PathBuf> {
    match canonicalize(path) {
        Ok(path) => return Ok(path),
        Err(source) if source.kind() != std::io::ErrorKind::NotFound => {
            return Err(source);
        }
        Err(_) => {}
    }

    let mut ancestor = path;

    loop {
        match ancestor.try_exists() {
            Ok(true) => break,
            Ok(false) => {}
            Err(source) => return Err(source),
        }

        let Some(parent) = ancestor.parent() else {
            return Ok(normalize_lexical(path));
        };
        if parent == ancestor {
            return Ok(normalize_lexical(path));
        }
        ancestor = parent;
    }

    let suffix = path
        .strip_prefix(ancestor)
        .map_err(|source| std::io::Error::new(std::io::ErrorKind::InvalidInput, source))?;
    let mut normalized = canonicalize(ancestor)?;
    normalized.push(suffix);
    let normalized = normalize_lexical(&normalized);

    // Without the missing name and its `..`, the rest can exist and lead through
    // links that nothing has followed yet.
    if suffix.components().any(|part| part == Component::ParentDir) {
        return normalize_maybe_existing(&normalized);
    }
    Ok(normalized)
}

/// Returns where `path` leads from a directory, without following a link that
/// `path` itself names.
///
/// `directory` is what the platform resolves `path` from, and `spelling` is
/// another path to it. The result is `spelling` and `path` joined and
/// normalized lexically where that leads to the same place. It does not when
/// the platform follows a link before it applies a later `..`. The result is
/// then spelled through the canonical path instead.
pub(crate) fn follow_links_before_parents(
    directory: &Path,
    spelling: &Path,
    path: &Path,
) -> std::io::Result<PathBuf> {
    let opened = directory.join(path);
    let spelled = or_current_dir(&normalize_lexical(&spelling.join(path))).to_path_buf();
    // A path such as `child/..` has no final name to leave alone.
    let name = path.file_name();
    let (opened, spelled_place) = if name.is_some() {
        (parent_dir(&opened), parent_dir(&spelled))
    } else {
        (opened.as_path(), spelled.as_path())
    };

    let real = normalize_maybe_existing(opened)?;
    // An error here, such as a link loop, only rules out this spelling.
    if normalize_maybe_existing(spelled_place).is_ok_and(|place| place == real) {
        return Ok(spelled);
    }
    Ok(match name {
        Some(name) => real.join(name),
        None => real,
    })
}

pub(crate) fn parent_dir(path: &Path) -> &Path {
    or_current_dir(path.parent().unwrap_or(path))
}

/// Joining and splitting relative paths gives an empty path for the current
/// directory, which no file system function accepts.
pub(crate) fn or_current_dir(path: &Path) -> &Path {
    if path.as_os_str().is_empty() {
        Path::new(".")
    } else {
        path
    }
}

pub(crate) fn normalize_lexical(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();

    for component in path.components() {
        match component {
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            Component::RootDir => normalized.push(component.as_os_str()),
            Component::CurDir => {}
            // `pop` would also remove an earlier `..`, so only pop a name.
            Component::ParentDir => match normalized.components().next_back() {
                Some(Component::Normal(_)) => {
                    normalized.pop();
                }
                _ if normalized.has_root() => {}
                _ => normalized.push(component.as_os_str()),
            },
            Component::Normal(part) => normalized.push(part),
        }
    }

    normalized
}

pub(crate) fn is_within(path: &Path, boundary: &Path) -> bool {
    path == boundary || path.starts_with(boundary)
}

pub(crate) fn resolve_path(base: &Path, path: &Path) -> Result<PathBuf, UnsupportedPath> {
    reject_unsupported_path(path)?;

    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        Ok(base.join(path))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct UnsupportedPath {
    reason: &'static str,
}

impl UnsupportedPath {
    pub(crate) const fn reason(self) -> &'static str {
        self.reason
    }
}

fn reject_unsupported_path(path: &Path) -> Result<(), UnsupportedPath> {
    if let Some(reason) = unsupported_windows_path_reason(path) {
        return Err(UnsupportedPath { reason });
    }

    Ok(())
}

#[cfg(windows)]
fn unsupported_windows_path_reason(path: &Path) -> Option<&'static str> {
    let mut components = path.components();
    match components.next() {
        Some(Component::Prefix(_)) if !path.is_absolute() => {
            Some("drive-relative paths are not supported")
        }
        Some(Component::RootDir) => {
            Some("root-relative paths without a drive or share are not supported")
        }
        _ => None,
    }
}

#[cfg(not(windows))]
const fn unsupported_windows_path_reason(_path: &Path) -> Option<&'static str> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{destination, short_paths, symlink_dir};

    #[test]
    fn normalize_lexical_should_resolve_parent_components() {
        assert_eq!(
            normalize_lexical(Path::new("/repo/worktree/../outside")),
            PathBuf::from("/repo/outside")
        );
    }

    #[test]
    fn normalize_lexical_should_shorten_every_path_without_moving_it() {
        let failures: Vec<_> = short_paths(8)
            .iter()
            .filter_map(|text| {
                let path = Path::new(text);
                let expected = destination(path);
                let normalized = normalize_lexical(path);
                let shortest =
                    usize::from(expected.absolute) + expected.climbs + expected.names.len();
                (destination(&normalized) != expected
                    || normalized.components().count() != shortest)
                    .then(|| format!("{text:?} -> {normalized:?}"))
            })
            .collect();

        assert!(
            failures.is_empty(),
            "{} failures, first: {:#?}",
            failures.len(),
            &failures[..failures.len().min(8)]
        );
    }

    #[cfg(windows)]
    #[test]
    fn normalize_lexical_should_keep_windows_prefixes_and_roots() {
        for (path, expected) in [
            (r"C:\..\a", r"C:\a"),
            (r"C:\a\..\..\b", r"C:\b"),
            (r"C:a\..\b", r"C:b"),
            (r"C:..\..\a", r"C:..\..\a"),
            (r"\..\a", r"\a"),
            (r"\\server\share\a\..\..\b", r"\\server\share\b"),
            (r"\\?\C:\a\..\..\b", r"\\?\C:\b"),
        ] {
            assert_eq!(
                normalize_lexical(Path::new(path)),
                PathBuf::from(expected),
                "{path}"
            );
        }
    }

    #[test]
    fn normalize_maybe_existing_should_preserve_missing_parent_components() {
        let temp = tempfile::TempDir::new().expect("tempdir should be created");
        let base = temp.path().join("existing");
        std::fs::create_dir_all(&base).expect("existing ancestor should be created");
        let path = base.join("missing").join("..").join("target");

        let normalized =
            normalize_maybe_existing(&path).expect("path should normalize through ancestor");

        assert_eq!(
            normalized,
            canonicalize(&base)
                .expect("base should canonicalize")
                .join("target")
        );
    }

    /// A directory with a link `alias` to `other/sub`, and its canonical path.
    fn linked_directory() -> (tempfile::TempDir, PathBuf) {
        let temp = tempfile::TempDir::new().expect("tempdir should be created");
        let base = canonicalize(temp.path()).expect("tempdir should canonicalize");
        for directory in ["other/sub/child", "other/child"] {
            std::fs::create_dir_all(base.join(directory)).expect("directory should be created");
        }
        symlink_dir(Path::new("other").join("sub"), base.join("alias"))
            .expect("link should be created");
        (temp, base)
    }

    #[test]
    fn normalize_maybe_existing_should_follow_links_after_a_missing_component() {
        let (_temp, base) = linked_directory();
        let place = base.join("other").join("sub");

        for (path, expected) in [
            ("missing/../alias", place.clone()),
            ("missing/../alias/child", place.join("child")),
            ("missing/../alias/new", place.join("new")),
        ] {
            assert_eq!(
                normalize_maybe_existing(&base.join(path)).expect("path should normalize"),
                expected,
                "{path}"
            );
        }
    }

    #[test]
    fn follow_links_before_parents_should_keep_a_spelling_that_leads_to_the_same_place() {
        let (_temp, base) = linked_directory();

        for (path, expected) in [
            ("name", "name"),
            ("alias", "alias"),
            ("./alias/name/", "alias/name"),
            ("other/../name", "name"),
            ("other/../alias", "alias"),
            ("alias/child/../name", "alias/name"),
            ("alias/child/..", "alias"),
            ("missing/../name", "name"),
            ("alias/missing/../name", "alias/name"),
            ("other/missing/..", "other"),
        ] {
            assert_eq!(
                follow_links_before_parents(&base, &base, Path::new(path))
                    .expect("path should resolve"),
                base.join(expected),
                "{path}"
            );
        }
    }

    #[test]
    fn follow_links_before_parents_should_lead_where_the_platform_does() {
        let (_temp, base) = linked_directory();

        for (path, followed, textual) in [
            ("alias/../name", "other/name", "name"),
            ("alias/../alias", "other/alias", "alias"),
            ("alias/..", "other", ""),
        ] {
            let expected = if cfg!(windows) { textual } else { followed };
            assert_eq!(
                follow_links_before_parents(&base, &base, Path::new(path))
                    .expect("path should resolve"),
                normalize_lexical(&base.join(expected)),
                "{path}"
            );
        }
    }

    #[test]
    fn follow_links_before_parents_should_start_from_the_real_directory() {
        let (_temp, base) = linked_directory();
        let (directory, spelling) = (base.join("other").join("sub"), base.join("alias"));

        for (path, expected) in [
            ("name", "alias/name"),
            (".", "alias"),
            ("child/../name", "alias/name"),
            ("../name", "other/name"),
            ("..", "other"),
        ] {
            assert_eq!(
                follow_links_before_parents(&directory, &spelling, Path::new(path))
                    .expect("path should resolve"),
                base.join(expected),
                "{path}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn follow_links_before_parents_should_only_fail_for_the_path_itself() {
        let (_temp, base) = linked_directory();
        symlink_dir("loop", base.join("loop")).expect("link should be created");
        std::fs::write(base.join("file"), "").expect("file should be written");
        std::fs::create_dir(base.join("other/loop")).expect("directory should be created");

        assert_eq!(
            follow_links_before_parents(&base, &base, Path::new("alias/../loop/name"))
                .expect("a loop in the unused spelling should not matter"),
            base.join("other/loop/name")
        );
        for path in ["loop/name", "file/../name"] {
            follow_links_before_parents(&base, &base, Path::new(path))
                .expect_err("a path that the platform cannot follow should fail");
        }
    }

    #[cfg(windows)]
    #[test]
    fn resolve_path_should_reject_drive_relative_windows_paths() {
        let error = resolve_path(Path::new(r"C:\repo"), Path::new(r"C:relative"))
            .expect_err("drive-relative path should fail");

        assert_eq!(error.reason(), "drive-relative paths are not supported");
    }

    #[cfg(windows)]
    #[test]
    fn resolve_path_should_reject_root_relative_windows_paths() {
        let error = resolve_path(Path::new(r"C:\repo"), Path::new(r"\relative"))
            .expect_err("root-relative path should fail");

        assert_eq!(
            error.reason(),
            "root-relative paths without a drive or share are not supported"
        );
    }
}
