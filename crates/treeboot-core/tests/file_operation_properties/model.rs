//! Predicts what an operation does, from `crates/treeboot-spec/SPEC.md`.
//!
//! Nothing here may be derived from the implementation. When the two disagree,
//! the spec decides which one is wrong.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use treeboot_core::SyncCompare;

use crate::case::{Case, CopyMode, Operation, Pattern, Rule};
use crate::tree::{Node, Referent, Tree};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The operation succeeds and leaves this target tree.
    Success(Tree),
    /// The operation fails before it changes anything.
    Failure,
}

pub fn predict(case: &Case) -> Outcome {
    if case.source.is_empty() {
        return Outcome::Success(case.target.clone());
    }

    let mut result = case.target.clone();
    for (path, scope) in case.scopes() {
        let node = match scope {
            Scope::Applied => apply(case, case.source[path], result.get(path).copied()),
            Scope::Traversed => bare_parent(result.get(path).copied()),
            Scope::Skipped => continue,
        };
        let Some(node) = node else {
            return Outcome::Failure;
        };
        result.insert(path.to_path_buf(), node);
    }

    if case.deletes() && case.source[Path::new("")].is_directory() {
        delete_target_only(case, &mut result);
    }
    Outcome::Success(result)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Copied or reconciled, including the parents of such paths.
    Applied,
    /// An ignored directory that is only the parent of an applied path.
    Traversed,
    Skipped,
}

impl Case {
    /// Returns what the operation does with each source path.
    pub fn scopes(&self) -> BTreeMap<&Path, Scope> {
        let mut scopes = BTreeMap::new();
        let mut parents = BTreeSet::new();
        // Children come after their parent in path order.
        for path in self.source.keys().rev().map(PathBuf::as_path) {
            let ignored = self.is_ignored(&self.source, path);
            // Filters never apply to the source itself.
            let in_scope = path == Path::new("") || (!ignored && self.is_included(path));
            let scope = match (in_scope, parents.contains(path)) {
                (true, _) => Scope::Applied,
                (false, true) if ignored => Scope::Traversed,
                (false, true) => Scope::Applied,
                (false, false) => Scope::Skipped,
            };
            if scope != Scope::Skipped {
                parents.extend(path.parent());
            }
            scopes.insert(path, scope);
        }
        scopes
    }

    /// The last matching rule decides. Without one, a path is ignored exactly
    /// when its parent is.
    pub fn is_ignored(&self, tree: &Tree, path: &Path) -> bool {
        path.ancestors()
            .find_map(|path| self.matching_rule(tree, path))
            .is_some_and(|rule| !rule.negated)
    }

    /// Returns the rule that decides for this path itself, if any matches it.
    pub fn matching_rule(&self, tree: &Tree, path: &Path) -> Option<&Rule> {
        self.ignore
            .iter()
            .rfind(|rule| matches(&rule.pattern, tree, path))
    }

    /// Includes are a plain union, and a matched directory includes everything
    /// below it.
    pub fn is_included(&self, path: &Path) -> bool {
        let included = |path| {
            self.include
                .iter()
                .any(|include| matches(include, &self.source, path))
        };
        self.include.is_empty() || path.ancestors().any(included)
    }

    /// Returns whether sync may delete a target path, if nothing below it has
    /// to stay. Ignored paths that exist in the source are not target-only.
    pub fn is_deletable(&self, path: &Path) -> bool {
        !self.source.contains_key(path) && !self.is_ignored(&self.target, path)
    }
}

fn matches(pattern: &Pattern, tree: &Tree, path: &Path) -> bool {
    pattern.matches(path, tree.get(path).is_some_and(|node| node.is_directory()))
}

/// Returns the target of an ignored directory that leads to an in-scope path,
/// or `None` if the operation fails because it is not a real directory.
const fn bare_parent(target: Option<Node>) -> Option<Node> {
    match target {
        None => Some(Node::Directory { mode: None }),
        Some(Node::Directory { .. }) => target,
        Some(_) => None,
    }
}

/// Returns the new target of an in-scope path, or `None` for a conflict or an
/// unsafe source symlink.
fn apply(case: &Case, source: Node, target: Option<Node>) -> Option<Node> {
    // An in-scope link that dangles or leaves the root is a validation error.
    if matches!(
        source,
        Node::Link(Referent::Missing | Referent::SlashedFile | Referent::Elsewhere)
    ) {
        return None;
    }
    let source = rewritten(source);

    let applied = match (source, target) {
        (_, None) => created(case, source),
        (Node::Directory { .. }, Some(target @ Node::Directory { .. })) => match case.operation {
            Operation::Sync { .. } => repaired(case, source, target),
            Operation::Copy(CopyMode::Strict) => return None,
            Operation::Copy(_) => target,
        },
        (Node::Directory { .. }, Some(_)) | (_, Some(Node::Directory { .. })) => return None,
        (_, Some(target)) => match case.operation {
            Operation::Copy(CopyMode::Strict) => return None,
            Operation::Copy(CopyMode::Default) => target,
            Operation::Copy(CopyMode::Force) => created(case, source),
            Operation::Sync { compare, .. } if differs(compare, source, target) => {
                created(case, source)
            }
            Operation::Sync { .. } => repaired(case, source, target),
        },
    };
    Some(applied)
}

/// Returns what a source link becomes in the target. The target is deeper than
/// the source, so the text is always rewritten, without a trailing separator and
/// without steps through a link and back.
pub const fn rewritten(source: Node) -> Node {
    match source {
        Node::Link(Referent::SlashedDirectory | Referent::DirectoryPastLink) => {
            Node::Link(Referent::Directory)
        }
        source => source,
    }
}

/// Returns whether sync has to write the target entry again.
pub fn differs(compare: SyncCompare, source: Node, target: Node) -> bool {
    match (source, target) {
        (
            Node::File {
                content, modified, ..
            },
            Node::File {
                content: old_content,
                modified: old_modified,
                ..
            },
        ) => match compare {
            SyncCompare::Metadata => content.len() != old_content.len() || modified != old_modified,
            SyncCompare::Checksum => content != old_content,
        },
        // A link on either side: only a link with the same text stays.
        _ => source != target,
    }
}

/// A new or rewritten entry. Its mode is unspecified when it is not preserved.
fn created(case: &Case, source: Node) -> Node {
    with_mode(source, |mode| mode.filter(|_| !case.ignore_permissions))
}

/// An entry that sync keeps but gives the source's metadata. A file keeps its
/// content, which can differ when only metadata is compared.
fn repaired(case: &Case, source: Node, target: Node) -> Node {
    let (mode, old_mode) = (mode(source), mode(target));
    let repaired = match (source, target) {
        (Node::File { modified, .. }, Node::File { content, mode, .. }) => Node::File {
            content,
            modified,
            mode,
        },
        _ => target,
    };
    with_mode(repaired, |_| {
        if case.ignore_permissions {
            old_mode
        } else {
            mode
        }
    })
}

const fn mode(node: Node) -> Option<u32> {
    match node {
        Node::File { mode, .. } | Node::Directory { mode } => mode,
        Node::Link(_) => None,
    }
}

fn with_mode(node: Node, change: impl Fn(Option<u32>) -> Option<u32>) -> Node {
    match node {
        Node::File {
            content,
            modified,
            mode,
        } => Node::File {
            content,
            modified,
            mode: change(mode),
        },
        Node::Directory { mode } => Node::Directory { mode: change(mode) },
        Node::Link(_) => node,
    }
}

/// Returns the paths that sync reports as deleted. A directory that goes as a
/// whole is one deletion.
pub fn reported_deletions(before: &Tree, after: &Tree) -> Vec<PathBuf> {
    let deleted = |path: &Path| before.contains_key(path) && !after.contains_key(path);
    before
        .keys()
        .filter(|path| deleted(path) && !path.parent().is_some_and(deleted))
        .cloned()
        .collect()
}

fn delete_target_only(case: &Case, result: &mut Tree) {
    // Children come after their parent in path order, so going backwards
    // decides about them first.
    for path in case.target.keys().rev() {
        let keeps_child = result
            .keys()
            .any(|other| other != path && other.starts_with(path));
        if case.is_deletable(path) && !keeps_child {
            result.remove(path);
        }
    }
}
