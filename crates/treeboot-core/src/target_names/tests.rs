use tempfile::TempDir;

use super::*;
use crate::test_support::{case_aliases, unicode_aliases};

const SYNC: FileOperationKind = FileOperationKind::Sync;

fn temp_dir() -> TempDir {
    tempfile::tempdir().expect("temp directory should be created")
}

fn no_rules(root: &Path) -> PathIgnoreRules {
    PathIgnoreRules::new(root, &[]).expect("rules should build")
}

fn target_spelling(root: &Path, relative: &str) -> Result<PathBuf> {
    let rules = no_rules(root);
    TargetNames::new(SYNC, root, &rules)
        .spelled(Path::new(relative), false)
        .map(|spelled| spelled.relative)
}

#[test]
fn target_names_should_find_the_names_of_aliased_entries() {
    let root = temp_dir();
    if !case_aliases(root.path()) {
        return;
    }
    fs::create_dir_all(root.path().join("vendor/nested")).expect("directory should be created");
    fs::write(root.path().join("vendor/nested/file"), "").expect("file should be written");

    for (source, target) in [
        ("Vendor", "vendor"),
        ("VENDOR/Nested", "vendor/nested"),
        ("Vendor/nested/File", "vendor/nested/file"),
        ("Vendor/Nested/New", "vendor/nested/New"),
        ("Vendor/New/Nested", "vendor/New/Nested"),
    ] {
        assert_eq!(
            target_spelling(root.path(), source).expect("name should resolve"),
            Path::new(target),
            "{source}"
        );
    }
}

#[test]
fn target_names_should_find_a_name_in_another_unicode_form() {
    let root = temp_dir();
    if !unicode_aliases(root.path()) {
        return;
    }
    fs::write(root.path().join("cafe\u{301}"), "").expect("file should be written");

    assert_eq!(
        target_spelling(root.path(), "caf\u{e9}").expect("name should resolve"),
        Path::new("cafe\u{301}")
    );
}

#[cfg(unix)]
#[test]
fn target_names_should_name_an_aliased_symlink_rather_than_its_target() {
    use crate::test_support::symlink_dir;

    let root = temp_dir();
    if !case_aliases(root.path()) {
        return;
    }
    fs::write(root.path().join("file"), "").expect("file should be written");
    symlink_dir("file", root.path().join("link")).expect("symlink should be created");
    symlink_dir("missing", root.path().join("dangling")).expect("symlink should be created");

    for (source, target) in [("Link", "link"), ("Dangling", "dangling")] {
        assert_eq!(
            target_spelling(root.path(), source).expect("name should resolve"),
            Path::new(target)
        );
    }
}

#[test]
fn target_names_should_judge_each_directory_by_its_target_spelling() {
    let root = temp_dir();
    if !case_aliases(root.path()) {
        return;
    }
    fs::create_dir_all(root.path().join("vendor/keep")).expect("directory should be created");
    let rules = PathIgnoreRules::new(
        root.path(),
        &["vendor/".to_owned(), "!/vendor/keep".to_owned()],
    )
    .expect("rules should build");
    let mut names = TargetNames::new(SYNC, root.path(), &rules);

    for (source, ignored) in [
        ("Vendor", true),
        ("Vendor/new", true),
        ("Vendor/Keep", false),
        ("Vendor/Keep/new", false),
    ] {
        assert_eq!(
            names
                .is_ignored(Path::new(source), source == "Vendor")
                .expect("name should resolve"),
            ignored,
            "{source}"
        );
    }
}

#[test]
fn target_names_should_keep_a_listed_name_that_has_hard_links() {
    let root = temp_dir();
    fs::write(root.path().join("first"), "").expect("file should be written");
    fs::hard_link(root.path().join("first"), root.path().join("second"))
        .expect("hard link should be created");

    assert_eq!(
        target_spelling(root.path(), "first").expect("name should resolve"),
        Path::new("first")
    );
}

#[cfg(unix)]
#[test]
fn target_names_should_not_list_a_directory_for_a_missing_name() {
    use std::os::unix::fs::PermissionsExt;

    let root = temp_dir();
    let unlistable = root.path().join("unlistable");
    fs::create_dir(&unlistable).expect("directory should be created");
    fs::write(unlistable.join("present"), "").expect("file should be written");
    fs::set_permissions(&unlistable, fs::Permissions::from_mode(0o300))
        .expect("permissions should change");
    // Root can list it anyway.
    let privileged = fs::read_dir(&unlistable).is_ok();

    let missing = target_spelling(root.path(), "unlistable/missing");
    let present = target_spelling(root.path(), "unlistable/present");

    fs::set_permissions(&unlistable, fs::Permissions::from_mode(0o700))
        .expect("permissions should restore");
    if privileged {
        return;
    }
    assert_eq!(
        missing.expect("missing name should need no listing"),
        Path::new("unlistable/missing")
    );
    assert!(
        matches!(
            &present,
            Err(Error::FileOperationIo { path, .. }) if path == &unlistable
        ),
        "{present:?}"
    );
}

#[test]
fn aliased_source_names_should_pair_only_differently_spelled_names() {
    let (source, target) = (temp_dir(), temp_dir());
    let aliased = case_aliases(target.path());
    for name in ["same", "Vendor", "source-only"] {
        fs::write(source.path().join(name), "").expect("file should be written");
    }
    let target_names = ["same", "vendor", "target-only"].map(OsString::from);
    for name in &target_names {
        fs::write(target.path().join(name), "").expect("file should be written");
    }

    let names = aliased_source_names(SYNC, source.path(), target.path(), &target_names)
        .expect("names should resolve");

    let expected = if aliased {
        HashMap::from([(OsString::from("vendor"), OsString::from("Vendor"))])
    } else {
        HashMap::new()
    };
    assert_eq!(names, expected);
}

#[test]
fn single_name_should_need_exactly_one_match() {
    let by_identity = HashMap::from([
        ((1, 1), vec![OsString::from("only")]),
        ((1, 2), vec![OsString::from("one"), OsString::from("two")]),
    ]);

    assert_eq!(single_name(&by_identity, (1, 1)), Ok(OsStr::new("only")));
    assert_eq!(
        single_name(&by_identity, (1, 2)),
        Err("target name is ambiguous between several hard links")
    );
    assert_eq!(
        single_name(&by_identity, (2, 1)),
        Err("target name cannot be determined from its directory")
    );
}
