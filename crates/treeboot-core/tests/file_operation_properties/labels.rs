//! Checks that generated cases contain every situation worth testing.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use proptest::strategy::Strategy;
use proptest::test_runner::{Config, TestRunner};
use treeboot_core::SyncCompare;

use crate::case::{Case, Operation};
use crate::model::{Outcome, Scope, differs, predict, rewritten};
use crate::tree::{Node, Referent};

/// More failures than this leave too few cases that change something.
const MAXIMUM_FAILURE_PERCENT: usize = 40;

struct Situation {
    label: &'static str,
    /// The fewest sync and copy cases that have to be in it, or zero when the
    /// operation does not need it.
    minimum: (usize, usize),
    needs_links: bool,
    occurs: fn(&Facts) -> bool,
}

const fn situation(
    label: &'static str,
    minimum: (usize, usize),
    occurs: fn(&Facts) -> bool,
) -> Situation {
    Situation {
        label,
        minimum,
        needs_links: false,
        occurs,
    }
}

const fn link_situation(
    label: &'static str,
    minimum: (usize, usize),
    occurs: fn(&Facts) -> bool,
) -> Situation {
    Situation {
        needs_links: true,
        ..situation(label, minimum, occurs)
    }
}

const SITUATIONS: &[Situation] = &[
    situation("missing source", (1, 1), |facts| {
        facts.case.source.is_empty()
    }),
    situation("source that is a file or link", (3, 1), |facts| {
        facts.top().0.is_some_and(|node| !node.is_directory())
    }),
    situation("missing target", (5, 9), |facts| {
        facts.case.target.is_empty()
    }),
    situation("nested directory", (37, 37), |facts| {
        facts.pairs.iter().any(|(path, source, target)| {
            path.iter().count() > 1 && (is_directory(*source) || is_directory(*target))
        })
    }),
    situation("empty source directory", (30, 30), |facts| {
        facts.any_source(|path| facts.case.source[path].is_directory() && facts.is_leaf(path))
    }),
    situation("file or link on a directory", (5, 3), |facts| {
        facts.any_applied(|source, target| !source.is_directory() && is_directory(target))
    }),
    situation("directory on a file or link", (5, 3), |facts| {
        facts.any_applied(|source, target| {
            source.is_directory() && target.is_some_and(|target| !target.is_directory())
        })
    }),
    situation("equal files", (11, 5), |facts| {
        facts.any_files(|source, target| source == target)
    }),
    situation("files with different content", (5, 3), |facts| {
        facts.any_files(|source, target| source.content != target.content)
    }),
    situation("content hidden by equal size and time", (1, 1), |facts| {
        facts.any_files(|source, target| {
            source.content != target.content
                && source.content.len() == target.content.len()
                && source.modified == target.modified
        })
    }),
    situation("files with only another mode or time", (5, 3), |facts| {
        facts.any_files(|source, target| source.content == target.content && source != target)
    }),
    situation("sync that only a time reveals", (1, 0), |facts| {
        facts.any_synced_file(SyncCompare::Metadata, |source, target| {
            source.content != target.content
                && source.content.len() == target.content.len()
                && source.modified != target.modified
        })
    }),
    situation("sync that only a size reveals", (1, 0), |facts| {
        facts.any_synced_file(SyncCompare::Metadata, |source, target| {
            source.content.len() != target.content.len() && source.modified == target.modified
        })
    }),
    situation("sync that only a checksum reveals", (1, 0), |facts| {
        facts.any_synced_file(SyncCompare::Checksum, |source, target| {
            source.content != target.content
                && source.content.len() == target.content.len()
                && source.modified == target.modified
        })
    }),
    situation("repair that keeps an ignored mode", (1, 0), |facts| {
        facts.case.ignore_permissions
            && facts.any_synced_file(SyncCompare::Checksum, |source, target| {
                source.content == target.content
                    && source.modified != target.modified
                    && source.mode != target.mode
            })
    }),
    situation("change in a read-only target directory", (3, 2), |facts| {
        facts.result().is_some_and(|result| {
            let paths = result.keys().chain(facts.case.target.keys());
            paths
                .filter(|path| result.get(*path) != facts.case.target.get(*path))
                .any(|path| {
                    let parent = path
                        .parent()
                        .and_then(|parent| facts.case.target.get(parent));
                    parent == Some(&Node::Directory { mode: Some(0o555) })
                })
        })
    }),
    link_situation("source link to a file", (11, 11), |facts| {
        facts.source_link(Referent::File)
    }),
    link_situation("source link to a directory", (11, 11), |facts| {
        facts.source_link(Referent::Directory)
    }),
    link_situation("link written without its separator", (1, 1), |facts| {
        facts.result().is_some_and(|result| {
            facts.pairs.iter().any(|(path, source, target)| {
                facts.is_applied(path)
                    && *source == Some(Node::Link(Referent::SlashedDirectory))
                    && result.get(*path) != target.as_ref()
            })
        })
    }),
    link_situation("source link that passes a link", (1, 1), |facts| {
        facts.result().is_some()
            && facts.pairs.iter().any(|(path, source, _)| {
                facts.is_applied(path) && *source == Some(Node::Link(Referent::DirectoryPastLink))
            })
    }),
    link_situation("only a dangling source link fails", (1, 1), |facts| {
        facts.fails_only_for_source_link(Referent::Missing)
    }),
    link_situation("only a separator breaks a source link", (1, 1), |facts| {
        facts.fails_only_for_source_link(Referent::SlashedFile)
    }),
    link_situation("only a link out of the root fails", (1, 1), |facts| {
        facts.fails_only_for_source_link(Referent::Elsewhere)
    }),
    link_situation("target link to elsewhere", (11, 11), |facts| {
        facts.any_link(|_, target| target == Some(Node::Link(Referent::Elsewhere)))
    }),
    link_situation("target link that dangles", (5, 5), |facts| {
        facts.any_link(|_, target| target == Some(Node::Link(Referent::Missing)))
    }),
    link_situation("target link that is already right", (1, 1), |facts| {
        facts.result().is_some()
            && facts.any_applied(|source, target| {
                matches!(source, Node::Link(_)) && Some(rewritten(source)) == target
            })
    }),
    link_situation("only a separator differs", (1, 1), |facts| {
        facts.result().is_some()
            && facts.any_applied(|source, target| {
                matches!(
                    (rewritten(source), target),
                    (
                        Node::Link(Referent::File),
                        Some(Node::Link(Referent::SlashedFile))
                    ) | (
                        Node::Link(Referent::Directory),
                        Some(Node::Link(Referent::SlashedDirectory))
                    )
                )
            })
    }),
    situation("ignored path", (18, 18), |facts| {
        facts.any_source(|path| facts.case.is_ignored(&facts.case.source, path))
    }),
    situation("path ignored only through a parent", (9, 9), |facts| {
        facts.any_source(|path| {
            facts.case.is_ignored(&facts.case.source, path)
                && facts.case.matching_rule(&facts.case.source, path).is_none()
        })
    }),
    situation("re-inclusion below an ignored directory", (5, 5), |facts| {
        facts.any_source(|path| facts.scopes[path] == Scope::Traversed)
    }),
    situation("included path", (5, 15), |facts| {
        !facts.case.include.is_empty() && facts.any_source(|path| facts.case.is_included(path))
    }),
    situation("path not included", (9, 26), |facts| {
        facts.any_source(|path| !facts.case.is_included(path))
    }),
    situation("target-only path", (30, 30), |facts| {
        facts.any_target_only(|_| true)
    }),
    situation(
        "ignored target-only path during a delete",
        (7, 0),
        |facts| facts.deletes() && facts.any_target_only(|path| !facts.case.is_deletable(path)),
    ),
    situation("deletion", (11, 0), |facts| {
        facts.any_target_only(|path| facts.is_deleted(path))
    }),
    situation("directory kept for an ignored path", (3, 0), |facts| {
        facts.deletes()
            && facts
                .any_target_only(|path| facts.case.is_deletable(path) && !facts.is_deleted(path))
    }),
    situation("deletion below an ignored directory", (1, 0), |facts| {
        facts.any_target_only(|path| {
            let parent = path
                .parent()
                .expect("a target-only path should have a parent");
            facts.is_deleted(path) && facts.case.is_ignored(&facts.case.target, parent)
        })
    }),
    situation("predicted failure", (11, 11), |facts| {
        facts.result().is_none()
    }),
    situation("re-inclusion below a file or link", (1, 1), |facts| {
        facts.blocked_re_inclusions().next().is_some()
    }),
    situation("only such a re-inclusion fails", (1, 1), |facts| {
        facts.fails_only_for_blocked_re_inclusion()
    }),
    // Below a file, or a link to one, every access fails anyway. Below another
    // link, only a check of the parents prevents a write through the link.
    link_situation("only a re-inclusion below a link fails", (1, 1), |facts| {
        facts.fails_only_for_blocked_re_inclusion()
            && facts.blocked_re_inclusions().all(|path| {
                matches!(
                    facts.case.target[path],
                    Node::Link(referent)
                        if !matches!(referent, Referent::File | Referent::SlashedFile)
                )
            })
    }),
    situation("success with changes", (26, 16), |facts| {
        facts
            .result()
            .is_some_and(|result| *result != facts.case.target)
    }),
    situation("unchanged file", (7, 2), |facts| {
        facts.any_kept_file(|source, before, after| source == before && before == after)
    }),
    situation("metadata-only repair", (3, 0), |facts| {
        facts.any_kept_file(|source, before, after| {
            before != after
                && facts
                    .compare()
                    .is_some_and(|compare| !differs(compare, source.node(), before.node()))
        })
    }),
    situation("repair of a read-only file", (1, 0), |facts| {
        facts.any_kept_file(|source, before, after| {
            before != after
                && before.mode == Some(0o444)
                && facts
                    .compare()
                    .is_some_and(|compare| !differs(compare, source.node(), before.node()))
        })
    }),
    situation("different content left alone", (1, 1), |facts| {
        facts.any_kept_file(|source, _, after| source.content != after.content)
    }),
    situation("checksum comparison", (22, 0), |facts| {
        facts.compare() == Some(SyncCompare::Checksum)
    }),
    situation("ignored permissions", (11, 11), |facts| {
        facts.case.ignore_permissions
    }),
];

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileNode {
    content: &'static str,
    modified: u64,
    mode: Option<u32>,
}

impl FileNode {
    const fn node(self) -> Node {
        Node::File {
            content: self.content,
            modified: self.modified,
            mode: self.mode,
        }
    }
}

struct Facts<'a> {
    case: &'a Case,
    outcome: Outcome,
    scopes: BTreeMap<&'a Path, Scope>,
    /// Every path with its source and target nodes.
    pairs: Vec<(&'a PathBuf, Option<Node>, Option<Node>)>,
}

impl<'a> Facts<'a> {
    fn new(case: &'a Case) -> Self {
        let target_only = case
            .target
            .keys()
            .filter(|path| !case.source.contains_key(*path));
        Self {
            case,
            outcome: predict(case),
            scopes: case.scopes(),
            pairs: case
                .source
                .keys()
                .chain(target_only)
                .map(|path| {
                    (
                        path,
                        case.source.get(path).copied(),
                        case.target.get(path).copied(),
                    )
                })
                .collect(),
        }
    }

    fn top(&self) -> (Option<Node>, Option<Node>) {
        let top = Path::new("");
        (
            self.case.source.get(top).copied(),
            self.case.target.get(top).copied(),
        )
    }

    const fn result(&self) -> Option<&crate::tree::Tree> {
        match &self.outcome {
            Outcome::Success(tree) => Some(tree),
            Outcome::Failure => None,
        }
    }

    fn deletes(&self) -> bool {
        self.case.deletes() && self.result().is_some() && is_directory(self.top().0)
    }

    fn is_deleted(&self, path: &Path) -> bool {
        self.result()
            .is_some_and(|result| !result.contains_key(path))
    }

    fn is_leaf(&self, path: &Path) -> bool {
        !self.any_source(|other| other != path && other.starts_with(path))
    }

    fn is_applied(&self, path: &Path) -> bool {
        self.scopes.get(path) == Some(&Scope::Applied)
    }

    fn any_source(&self, test: impl Fn(&Path) -> bool) -> bool {
        self.case.source.keys().any(|path| test(path))
    }

    fn any_target_only(&self, test: impl Fn(&Path) -> bool) -> bool {
        is_directory(self.top().0)
            && self
                .pairs
                .iter()
                .any(|(path, source, _)| source.is_none() && test(path))
    }

    fn any_applied(&self, test: impl Fn(Node, Option<Node>) -> bool) -> bool {
        self.pairs.iter().any(|(path, source, target)| {
            source.is_some_and(|source| self.is_applied(path) && test(source, *target))
        })
    }

    fn any_link(&self, test: impl Fn(Option<Node>, Option<Node>) -> bool) -> bool {
        self.pairs.iter().any(|(_, source, target)| {
            [source, target]
                .iter()
                .any(|node| matches!(node, Some(Node::Link(_))))
                && test(*source, *target)
        })
    }

    fn source_link(&self, referent: Referent) -> bool {
        self.any_link(|source, _| source == Some(Node::Link(referent)))
    }

    fn any_files(&self, test: impl Fn(FileNode, FileNode) -> bool) -> bool {
        self.any_applied(|source, target| {
            file(Some(source))
                .zip(file(target))
                .is_some_and(|(source, target)| test(source, target))
        })
    }

    /// Ignored source directories with a re-included path below them, whose
    /// target is a file or link.
    fn blocked_re_inclusions(&self) -> impl Iterator<Item = &Path> {
        self.pairs.iter().filter_map(|(path, _, target)| {
            let blocked = self.scopes.get(path.as_path()) == Some(&Scope::Traversed)
                && target.is_some_and(|target| !target.is_directory());
            blocked.then_some(path.as_path())
        })
    }

    fn fails_only_for_blocked_re_inclusion(&self) -> bool {
        let blocked: Vec<_> = self.blocked_re_inclusions().collect();
        self.fails_only_for(&blocked, |case, path| {
            let directory = Node::Directory { mode: Some(0o755) };
            case.target.insert(path.to_path_buf(), directory);
        })
    }

    fn fails_only_for_source_link(&self, referent: Referent) -> bool {
        let links: Vec<_> = self
            .pairs
            .iter()
            .filter(|(path, source, _)| {
                *source == Some(Node::Link(referent)) && self.is_applied(path)
            })
            .map(|(path, ..)| path.as_path())
            .collect();
        self.fails_only_for(&links, |case, path| {
            case.source
                .insert(path.to_path_buf(), Node::Link(Referent::File));
        })
    }

    /// Returns whether these paths are the only reason for a failure, so that
    /// no other conflict can hide that it is missing. The operation also has to
    /// change something elsewhere, which a late failure can leave behind.
    fn fails_only_for(&self, culprits: &[&Path], repair: impl Fn(&mut Case, &Path)) -> bool {
        let (mut repaired, mut rest) = (self.case.clone(), self.case.clone());
        for culprit in culprits {
            repair(&mut repaired, culprit);
            rest.source.retain(|path, _| !path.starts_with(culprit));
        }
        self.result().is_none()
            && predict(&repaired) != Outcome::Failure
            && matches!(predict(&rest), Outcome::Success(result) if result != rest.target)
    }

    /// Tests the files on both sides that a successful sync compares this way.
    fn any_synced_file(
        &self,
        compare: SyncCompare,
        test: impl Fn(FileNode, FileNode) -> bool,
    ) -> bool {
        self.result().is_some() && self.compare() == Some(compare) && self.any_files(test)
    }

    const fn compare(&self) -> Option<SyncCompare> {
        match self.case.operation {
            Operation::Sync { compare, .. } => Some(compare),
            Operation::Copy(_) => None,
        }
    }

    /// Tests the source, old target, and new target of files that keep their
    /// old content, or get the same content again.
    fn any_kept_file(&self, test: impl Fn(FileNode, FileNode, FileNode) -> bool) -> bool {
        self.result().is_some_and(|result| {
            self.pairs.iter().any(|(path, source, target)| {
                let after = file(result.get(*path).copied());
                self.is_applied(path)
                    && file(*source).zip(file(*target)).zip(after).is_some_and(
                        |((source, before), after)| {
                            before.content == after.content && test(source, before, after)
                        },
                    )
            })
        })
    }
}

fn is_directory(node: Option<Node>) -> bool {
    node.is_some_and(Node::is_directory)
}

const fn file(node: Option<Node>) -> Option<FileNode> {
    match node {
        Some(Node::File {
            content,
            modified,
            mode,
        }) => Some(FileNode {
            content,
            modified,
            mode,
        }),
        _ => None,
    }
}

pub fn check_coverage(
    config: &Config,
    sync: impl Strategy<Value = Case>,
    copy: impl Strategy<Value = Case>,
) {
    let (sync, copy) = (generate(config, sync), generate(config, copy));
    let without_links =
        |cases: &[Case]| -> Vec<_> { cases.iter().cloned().map(Case::without_links).collect() };
    let counts = count_situations(&sync, &copy);
    let counts_without_links = count_situations(&without_links(&sync), &without_links(&copy));

    println!(
        "{:<44} sync copy of {} cases each, and without links",
        "situation", config.cases
    );
    let mut rare = Vec::new();
    for ((situation, counts), bare) in SITUATIONS.iter().zip(counts).zip(counts_without_links) {
        let (label, minimum) = (situation.label, situation.minimum);
        println!(
            "{label:<44} {:>4} {:>4} {:>4} {:>4}",
            counts.0, counts.1, bare.0, bare.1
        );
        // A machine without symlinks still has to reach everything else.
        let reached = |minimum: usize, count, bare| {
            count >= minimum && (situation.needs_links || bare >= minimum.min(1))
        };
        if !reached(minimum.0, counts.0, bare.0) || !reached(minimum.1, counts.1, bare.1) {
            rare.push(label);
        }
    }
    assert!(rare.is_empty(), "too few generated cases with: {rare:?}");

    for cases in [&sync, &copy] {
        let failures = cases
            .iter()
            .filter(|case| predict(case) == Outcome::Failure)
            .count();
        assert!(
            failures <= cases.len() * MAXIMUM_FAILURE_PERCENT / 100,
            "too many cases fail: {failures}"
        );
    }
}

/// Returns how many sync and copy cases are in each situation.
fn count_situations(sync: &[Case], copy: &[Case]) -> Vec<(usize, usize)> {
    let sync: Vec<_> = sync.iter().map(Facts::new).collect();
    let copy: Vec<_> = copy.iter().map(Facts::new).collect();
    let count = |cases: &[Facts<'_>], situation: &Situation| {
        cases
            .iter()
            .filter(|facts| (situation.occurs)(facts))
            .count()
    };
    SITUATIONS
        .iter()
        .map(|situation| (count(&sync, situation), count(&copy, situation)))
        .collect()
}

/// Returns exactly the cases that a property with the same configuration gets.
fn generate(config: &Config, cases: impl Strategy<Value = Case>) -> Vec<Case> {
    let generated = RefCell::new(Vec::new());
    TestRunner::new(config.clone())
        .run(&cases, |case| {
            generated.borrow_mut().push(case);
            Ok(())
        })
        .expect("cases should generate");
    generated.into_inner()
}
