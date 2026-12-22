//! Cases that hit reported bugs, which the properties skip.
//!
//! Remove a bug's part together with its fix. Once none is left, remove this
//! module and its one call in `main.rs`.

use crate::case::{Case, Operation};
use crate::model::{Outcome, Scope, differs, predict};
use crate::tree::Node;

/// Returns the reported bug that makes this case fail when it should succeed,
/// if any.
pub fn known_bug(case: &Case) -> Option<&'static str> {
    (cfg!(windows) && predict(case) != Outcome::Failure && repairs_read_only_file(case))
        .then_some("sync fails to repair the metadata of a read-only target file")
}

/// Treeboot opens a file for reading or for writing to set its modified time.
/// Windows needs write access for that and refuses it for a read-only file.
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
