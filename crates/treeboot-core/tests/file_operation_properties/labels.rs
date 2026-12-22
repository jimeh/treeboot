//! Checks that generated cases contain every situation worth testing.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use proptest::strategy::Strategy;
use proptest::test_runner::{Config, TestRunner};
use treeboot_core::SyncCompare;

use crate::case::{Case, Operation};
use crate::model::{Outcome, Scope, predict};
use crate::tree::{Node, Referent, symlinks_supported};

/// More failures than this leave too few cases that change something.
const MAXIMUM_FAILURE_PERCENT: usize = 40;

struct Situation {
    label: &'static str,
    /// The fewest sync and copy cases that have to be in it, or zero when the
    /// operation does not need it.
    minimum: (usize, usize),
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
        occurs,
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
    situation("source link to a file", (11, 11), |facts| {
        facts.source_link(Referent::File)
    }),
    situation("source link to a directory", (11, 11), |facts| {
        facts.source_link(Referent::Directory)
    }),
    situation("source link that dangles", (1, 1), |facts| {
        facts.source_link(Referent::Missing)
    }),
    situation("target link to elsewhere", (11, 11), |facts| {
        facts.any_link(|_, target| target == Some(Node::Link(Referent::Elsewhere)))
    }),
    situation("target link that dangles", (5, 5), |facts| {
        facts.any_link(|_, target| target == Some(Node::Link(Referent::Missing)))
    }),
    situation("target link that is already right", (3, 3), |facts| {
        facts.any_link(|source, target| source == target)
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
        facts.pairs.iter().any(|(path, _, target)| {
            facts.scopes.get(path.as_path()) == Some(&Scope::Traversed)
                && target.is_some_and(|target| !target.is_directory())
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
        facts.any_kept_file(|_, before, after| before.content == after.content && before != after)
    }),
    situation("different content left alone", (1, 1), |facts| {
        facts.any_kept_file(|source, _, after| source.content != after.content)
    }),
    situation("checksum comparison", (22, 0), |facts| {
        matches!(
            facts.case.operation,
            Operation::Sync {
                compare: SyncCompare::Checksum,
                ..
            }
        )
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
    let sync: Vec<_> = sync.iter().map(Facts::new).collect();
    let copy: Vec<_> = copy.iter().map(Facts::new).collect();
    let count = |cases: &[Facts<'_>], situation: &Situation| {
        cases
            .iter()
            .filter(|facts| (situation.occurs)(facts))
            .count()
    };

    let mut rare = Vec::new();
    println!(
        "{:<44} sync copy of {} cases each",
        "situation", config.cases
    );
    for situation in SITUATIONS {
        let label = situation.label;
        let counts = (count(&sync, situation), count(&copy, situation));
        println!("{label:<44} {:>4} {:>4}", counts.0, counts.1);

        let possible = symlinks_supported() || !label.contains("link");
        if possible && (counts.0 < situation.minimum.0 || counts.1 < situation.minimum.1) {
            rare.push(label);
        }
        if label == "predicted failure" {
            let limit = sync.len() * MAXIMUM_FAILURE_PERCENT / 100;
            assert!(
                counts.0 <= limit && counts.1 <= limit,
                "too many cases fail: {counts:?}"
            );
        }
    }
    assert!(rare.is_empty(), "too few generated cases with: {rare:?}");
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
