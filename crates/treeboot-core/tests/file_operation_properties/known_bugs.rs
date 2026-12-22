//! Cases that hit reported bugs, which the properties skip.
//!
//! Remove a bug's part together with its fix. Once none is left, remove this
//! module and its one call in `main.rs`.

use std::path::{Path, PathBuf};

use crate::case::{Case, Operation};
use crate::model::{Outcome, Scope, differs, predict};
use crate::tree::{Node, Referent, Tree};

const EXPOSED: &str = "1: with any `!` rule, contents of ignored directories lose protection";
const PLANNED_TWICE: &str = "2: a deletion below an ignored directory is planned twice";
const SOURCE_NOT_DIRECTORY: &str = "3: a deletion fails where the source has an ignored file";
const NOT_VISITED: &str = "4: a deletion is missed below a directory re-included with `!name/`";
const FOUND_THROUGH_LINK: &str = "5: a deletion is missed where an ignored source link leads";
const TARGET_NOT_DIRECTORY: &str = "6: delete fails where the target has an ignored file";
const SUCCESS_THROUGH_LINK: &str = "7: a path counts as existing behind a link in the target";
const DELETION_BEHIND_LINK: &str = "8: a deletion is planned behind a link in the target";
const READ_ONLY_REPAIR: &str = "9: repairing a read-only target file fails on Windows";

/// Returns the reported bug that keeps this case from behaving as the spec
/// says, if any.
pub fn known_bug(case: &Case) -> Option<&'static str> {
    let top = case.source.get(Path::new(""))?;
    let outcome = predict(case);
    if outcome
        == (Outcome::Failure {
            before_changes: true,
        })
    {
        return None;
    }
    if cfg!(windows) && repairs_read_only_file(case) {
        return Some(READ_ONLY_REPAIR);
    }

    // The other bugs need a directory source, because filters do not apply to
    // any other, and a `!` rule.
    if !top.is_directory() || !case.ignore.iter().any(|rule| rule.negated) {
        return None;
    }
    if exposes_ignored_paths(case) {
        return Some(EXPOSED);
    }
    let Outcome::Success(result) = outcome else {
        return found_through_target_link(case).then_some(SUCCESS_THROUGH_LINK);
    };
    if !case.deletes() {
        return None;
    }
    let mut deletable = case.target.keys().filter(|path| case.is_deletable(path));
    if let Some(bug) = deletable.find_map(|path| deletion_bug(case, &result, path)) {
        return Some(bug);
    }
    let mut directories = case.source.iter().filter(|(_, node)| node.is_directory());
    directories.find_map(|(path, _)| visited_directory_bug(case, path))
}

/// Treeboot asks only which rule matches a path itself once a `!` rule exists,
/// and forgets that the path is below an ignored directory.
fn exposes_ignored_paths(case: &Case) -> bool {
    let ignored_by_parent = |tree: &Tree, path: &Path| {
        case.is_ignored(tree, path) && case.matching_rule(tree, path).is_none()
    };
    let source_exposed = case.scopes().into_iter().any(|(path, scope)| {
        let acted_on = match scope {
            Scope::Applied => false,
            // An existing directory gets the source's metadata.
            Scope::Traversed => case.target.contains_key(path),
            Scope::Skipped => case.is_included(path),
        };
        acted_on && ignored_by_parent(&case.source, path)
    });
    let target_exposed = || {
        case.target
            .keys()
            .any(|path| !case.source.contains_key(path) && ignored_by_parent(&case.target, path))
    };
    source_exposed || (case.deletes() && target_exposed())
}

/// The operation has to fail for a re-included path when the target has a link
/// in place of its ignored parent, but not when the link leads to that path.
fn found_through_target_link(case: &Case) -> bool {
    case.scopes().into_iter().any(|(path, scope)| {
        let (_, node, below) = closest_parent(&case.target, path);
        scope == Scope::Applied
            && node.is_some_and(|node| look_up(node, &below) == Found::Something)
    })
}

fn deletion_bug(case: &Case, result: &Tree, path: &Path) -> Option<&'static str> {
    let deleted = !result.contains_key(path);
    let (parent, node, below) = closest_parent(&case.source, path);
    let node = node?;
    if !node.is_directory() {
        if !case.is_ignored(&case.target, parent) {
            return deleted.then_some(NOT_VISITED);
        }
        match look_up(node, &below) {
            Found::Nothing => {}
            Found::Something => return deleted.then_some(FOUND_THROUGH_LINK),
            Found::NotDirectory => return Some(SOURCE_NOT_DIRECTORY),
        }
    }

    // An ignored directory on both sides is visited for its parent and for
    // itself, and leads to everything below that is ignored or target-only.
    let visited_twice = path
        .ancestors()
        .skip(1)
        .take_while(|parent| {
            !case.source.contains_key(*parent) || case.is_ignored(&case.target, parent)
        })
        .any(|parent| {
            case.source
                .get(parent)
                .is_some_and(|node| node.is_directory())
        });
    (deleted && visited_twice).then_some(PLANNED_TWICE)
}

/// Treeboot also visits the target of every ignored source directory to look for
/// deletions, and reaches it through whatever the target has as its parent.
fn visited_directory_bug(case: &Case, path: &Path) -> Option<&'static str> {
    let (_, node, below) = closest_parent(&case.target, path);
    match look_up(node?, &below) {
        Found::NotDirectory => Some(TARGET_NOT_DIRECTORY),
        Found::Something if below == Path::new("a") => {
            // The only entry of that directory. Because of bug 1, only its own
            // rule protects it.
            let entry = path.join("keep");
            let protected = case
                .matching_rule(&case.source, &entry)
                .is_some_and(|rule| !rule.negated);
            (!protected && !case.source.contains_key(&entry)).then_some(DELETION_BEHIND_LINK)
        }
        Found::Something | Found::Nothing => None,
    }
}

/// Returns the closest parent of a path that a tree has, and the rest of the
/// path below it.
fn closest_parent<'a>(tree: &Tree, path: &'a Path) -> (&'a Path, Option<Node>, PathBuf) {
    let parent = path
        .ancestors()
        .skip(1)
        .find(|parent| tree.contains_key(*parent))
        .unwrap_or(Path::new(""));
    let below = path
        .strip_prefix(parent)
        .expect("a parent should be a prefix");
    (parent, tree.get(parent).copied(), below.to_path_buf())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Found {
    Nothing,
    Something,
    NotDirectory,
}

/// Returns what the file system finds at a path below a node, following links
/// into the bystanders of a fixture.
fn look_up(node: Node, below: &Path) -> Found {
    let is_file = |path: &Path| path == Path::new("keep") || path == Path::new("a/keep");
    match node {
        Node::Directory { .. } | Node::Link(Referent::Missing) => Found::Nothing,
        Node::File { .. } | Node::Link(Referent::File) => Found::NotDirectory,
        Node::Link(Referent::Directory | Referent::Elsewhere) => {
            if below.ancestors().skip(1).any(is_file) {
                Found::NotDirectory
            } else if is_file(below) || below == Path::new("a") {
                Found::Something
            } else {
                Found::Nothing
            }
        }
    }
}

/// Treeboot opens a file for reading or for writing to set its modified time.
/// Windows needs write access for that and refuses it for a read-only file. This
/// follows from the source and has not been reproduced on Windows yet.
fn repairs_read_only_file(case: &Case) -> bool {
    let Operation::Sync { compare, .. } = case.operation else {
        return false;
    };
    let is_read_only = |mode: Option<u32>| mode.is_some_and(|mode| mode & 0o222 == 0);
    case.scopes().into_iter().any(|(path, scope)| {
        let (source, target) = (case.source[path], case.target.get(path).copied());
        let (
            Node::File { modified, mode, .. },
            Some(Node::File {
                modified: old_modified,
                mode: old_mode,
                ..
            }),
        ) = (source, target)
        else {
            return false;
        };
        let drifted = modified != old_modified || (!case.ignore_permissions && !is_read_only(mode));
        scope == Scope::Applied
            && is_read_only(old_mode)
            && drifted
            && target.is_some_and(|target| !differs(compare, source, target))
    })
}
