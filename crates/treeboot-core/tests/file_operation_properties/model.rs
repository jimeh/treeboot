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
    /// The operation fails, and changes nothing if `before_changes` is set.
    Failure { before_changes: bool },
}

pub fn predict(case: &Case) -> Outcome {
    if case.source.is_empty() {
        return Outcome::Success(case.target.clone());
    }

    let mut result = case.target.clone();
    let mut failures = Vec::new();
    for (path, scope) in case.scopes() {
        let applied = match scope {
            Scope::Applied => apply(case, path, case.source[path], &mut result),
            Scope::Traversed => create_bare_parent(path, &mut result),
            Scope::Skipped => Ok(()),
        };
        failures.extend(applied.err());
    }
    if !failures.is_empty() {
        return Outcome::Failure {
            before_changes: failures.contains(&Failure::Conflict),
        };
    }

    if case.deletes() && case.source[Path::new("")].is_directory() {
        delete_target_only(case, &mut result);
    }
    Outcome::Success(result)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Failure {
    /// A case of the conflict table or an unsafe source symlink, which fail
    /// before any change.
    Conflict,
    /// An ignored directory leads to a re-included path, but the target has a
    /// file or link in its place. The spec requires a real directory there and
    /// checks that again before each change, so earlier changes may remain.
    Ancestor,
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

fn create_bare_parent(path: &Path, result: &mut Tree) -> Result<(), Failure> {
    match result.get(path) {
        Some(Node::Directory { .. }) => Ok(()),
        // Unix finds the file while planning, because nothing can be below it.
        Some(Node::File { .. }) if cfg!(unix) => Err(Failure::Conflict),
        Some(_) => Err(Failure::Ancestor),
        None => {
            result.insert(path.to_path_buf(), Node::Directory { mode: None });
            Ok(())
        }
    }
}

fn apply(case: &Case, path: &Path, source: Node, result: &mut Tree) -> Result<(), Failure> {
    // A dangling link in scope is a validation error.
    if source == Node::Link(Referent::Missing) {
        return Err(Failure::Conflict);
    }

    let target = result.get(path).copied();
    let applied = match (source, target) {
        (_, None) => created(case, source),
        (Node::Directory { .. }, Some(target @ Node::Directory { .. })) => match case.operation {
            Operation::Sync { .. } => repaired(case, source, target),
            Operation::Copy(CopyMode::Strict) => return Err(Failure::Conflict),
            Operation::Copy(_) => target,
        },
        (Node::Directory { .. }, Some(_)) | (_, Some(Node::Directory { .. })) => {
            return Err(Failure::Conflict);
        }
        (_, Some(target)) => match case.operation {
            Operation::Copy(CopyMode::Strict) => return Err(Failure::Conflict),
            Operation::Copy(CopyMode::Default) => target,
            Operation::Copy(CopyMode::Force) => created(case, source),
            Operation::Sync { compare, .. } if differs(compare, source, target) => {
                created(case, source)
            }
            Operation::Sync { .. } => repaired(case, source, target),
        },
    };
    result.insert(path.to_path_buf(), applied);
    Ok(())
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
        // A link on either side: only an identical link stays.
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
