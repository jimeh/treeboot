//! Random cases: an operation, its path patterns, and a source and target tree.

use std::fmt;
use std::path::{Path, PathBuf};

use proptest::collection::vec;
use proptest::prelude::*;
use proptest::sample::select;
use treeboot_core::{ManualFileOperationOptions, MetadataField, SyncCompare};

use crate::tree::{Node, Referent, SOURCE, TARGET, Tree, below, link_text};

/// Every name in a tree and in a pattern, so that patterns often match.
const NAMES: [&str; 4] = ["a", "keep", "vendor", "x.log"];
const DEPTH: u32 = 3;
const WRITABLE: u32 = 0o755;

#[derive(Clone)]
pub struct Case {
    pub operation: Operation,
    pub ignore: Vec<Rule>,
    pub include: Vec<Pattern>,
    pub ignore_permissions: bool,
    pub ignore_ownership: bool,
    pub source: Tree,
    pub target: Tree,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Sync {
        compare: SyncCompare,
        delete: bool,
        force: bool,
    },
    Copy(CopyMode),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyMode {
    Default,
    Force,
    Strict,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub negated: bool,
    pub pattern: Pattern,
}

/// A path pattern kept as a value, so that the tests decide what it matches
/// without parsing it or asking treeboot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pattern {
    /// `name` or `name/`
    Name {
        name: &'static str,
        directory_only: bool,
    },
    /// `/a/keep` or `/a/keep/`
    Anchored {
        names: Vec<&'static str>,
        directory_only: bool,
    },
    /// `*.log`
    LogSuffix,
    /// `name/**`
    Inside(&'static str),
    /// `**/name/**`
    InsideAnywhere(&'static str),
}

impl Pattern {
    /// Matches the path itself, not an ancestor of it.
    pub fn matches(&self, path: &Path, is_directory: bool) -> bool {
        let names: Vec<_> = path.iter().filter_map(|name| name.to_str()).collect();
        let Some((last, ancestors)) = names.split_last() else {
            return false;
        };
        match self {
            Self::Name {
                name,
                directory_only,
            } => last == name && (is_directory || !directory_only),
            Self::Anchored {
                names: anchored,
                directory_only,
            } => names == *anchored && (is_directory || !directory_only),
            Self::LogSuffix => last.ends_with(".log"),
            Self::Inside(name) => ancestors.first() == Some(name),
            Self::InsideAnywhere(name) => ancestors.contains(name),
        }
    }
}

impl fmt::Display for Pattern {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let slash = |directory_only: &bool| if *directory_only { "/" } else { "" };
        match self {
            Self::Name {
                name,
                directory_only,
            } => write!(formatter, "{name}{}", slash(directory_only)),
            Self::Anchored {
                names,
                directory_only,
            } => write!(formatter, "/{}{}", names.join("/"), slash(directory_only)),
            Self::LogSuffix => formatter.write_str("*.log"),
            Self::Inside(name) => write!(formatter, "{name}/**"),
            Self::InsideAnywhere(name) => write!(formatter, "**/{name}/**"),
        }
    }
}

impl fmt::Display for Rule {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let negation = if self.negated { "!" } else { "" };
        write!(formatter, "{negation}{}", self.pattern)
    }
}

impl Case {
    /// Returns the case for a machine that cannot create symlinks.
    pub fn without_links(mut self) -> Self {
        for tree in [&mut self.source, &mut self.target] {
            tree.retain(|_, node| !matches!(node, Node::Link(_)));
        }
        self
    }

    pub const fn is_sync(&self) -> bool {
        matches!(self.operation, Operation::Sync { .. })
    }

    pub const fn deletes(&self) -> bool {
        matches!(self.operation, Operation::Sync { delete: true, .. })
    }

    pub const fn strict(&self) -> bool {
        matches!(self.operation, Operation::Copy(CopyMode::Strict))
    }

    pub const fn force(&self) -> bool {
        matches!(
            self.operation,
            Operation::Copy(CopyMode::Force) | Operation::Sync { force: true, .. }
        )
    }

    pub fn options(&self) -> ManualFileOperationOptions {
        let sources = vec!["src".into()];
        let mut options = match self.operation {
            Operation::Sync {
                compare, delete, ..
            } => ManualFileOperationOptions {
                compare: Some(compare),
                delete: Some(delete),
                ..ManualFileOperationOptions::sync(sources)
            },
            Operation::Copy(_) => ManualFileOperationOptions::copy(sources),
        };
        options.target = Some(Path::new(TARGET).iter().skip(1).collect());
        options.ignore = self.ignore.iter().map(Rule::to_string).collect();
        options.include = self.include.iter().map(Pattern::to_string).collect();
        if self.ignore_permissions {
            options.ignore_metadata.push(MetadataField::Permissions);
        }
        if self.ignore_ownership {
            options
                .ignore_metadata
                .extend([MetadataField::Owner, MetadataField::Group]);
        }
        options
    }
}

/// Shows the case as the command it stands for, and both trees.
impl fmt::Debug for Case {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let command = if self.is_sync() { "sync" } else { "copy" };
        write!(formatter, "treeboot {command} src --target out/deep/dst")?;
        if let Operation::Sync {
            compare: SyncCompare::Checksum,
            ..
        } = self.operation
        {
            formatter.write_str(" --compare checksum")?;
        }
        for (flag, enabled) in [
            (" --delete", self.deletes()),
            (" --force", self.force()),
            (" --strict", self.strict()),
            (" --ignore-metadata permissions", self.ignore_permissions),
            (" --ignore-metadata ownership", self.ignore_ownership),
        ] {
            if enabled {
                formatter.write_str(flag)?;
            }
        }
        for rule in &self.ignore {
            write!(formatter, " --ignore '{rule}'")?;
        }
        for pattern in &self.include {
            write!(formatter, " --include '{pattern}'")?;
        }
        for (side, tree) in [(SOURCE, &self.source), (TARGET, &self.target)] {
            if tree.is_empty() {
                write!(formatter, "\n  {side} is missing")?;
            }
            for (path, node) in tree {
                write!(formatter, "\n  {} ", below(side, path).display())?;
                match node {
                    Node::File {
                        content,
                        modified,
                        mode,
                    } => write!(
                        formatter,
                        "file {content:?} {:04o} modified {modified}",
                        mode.unwrap_or_default()
                    )?,
                    Node::Directory { mode } => {
                        write!(formatter, "directory {:04o}", mode.unwrap_or_default())?;
                    }
                    Node::Link(referent) => {
                        write!(
                            formatter,
                            "link to {}",
                            link_text(side, path, *referent).display()
                        )?;
                    }
                }
            }
        }
        Ok(())
    }
}

// Large strategies are boxed. Nested by value, they overflow the stack of a test
// thread in a debug build.

pub fn any_case() -> impl Strategy<Value = Case> {
    prop_oneof![sync_case(), copy_case()]
}

pub fn sync_case() -> impl Strategy<Value = Case> {
    let compare = select(vec![SyncCompare::Metadata, SyncCompare::Checksum]);
    // Validation rejects an include list together with delete.
    let include_or_delete = prop_oneof![
        1 => includes().prop_map(|include| (include, false)),
        2 => Just((Vec::new(), true)),
    ];
    (
        compare,
        include_or_delete,
        any::<bool>(),
        filters_and_trees(),
    )
        .prop_map(|(compare, (include, delete), force, (filters, trees))| {
            let operation = Operation::Sync {
                compare,
                delete,
                force,
            };
            case(operation, include, filters, trees)
        })
}

pub fn copy_case() -> impl Strategy<Value = Case> {
    let mode = prop_oneof![
        4 => Just((CopyMode::Default, false)),
        4 => Just((CopyMode::Force, false)),
        // A strict copy can only succeed when the target is missing.
        1 => Just((CopyMode::Strict, true)),
        1 => Just((CopyMode::Strict, false)),
    ];
    (mode, includes(), filters_and_trees()).prop_map(
        |((mode, target_missing), include, (filters, (source, target)))| {
            let target = if target_missing { Tree::new() } else { target };
            case(Operation::Copy(mode), include, filters, (source, target))
        },
    )
}

type Filters = (Vec<Rule>, bool, bool);
type Trees = (Tree, Tree);

fn case(
    operation: Operation,
    include: Vec<Pattern>,
    (ignore, ignore_permissions, ignore_ownership): Filters,
    (source, target): Trees,
) -> Case {
    Case {
        operation,
        ignore,
        include,
        ignore_permissions,
        ignore_ownership,
        source,
        target,
    }
}

fn filters_and_trees() -> BoxedStrategy<(Filters, Trees)> {
    prop_oneof![
        10 => (filters(), trees()),
        3 => (filters(), lone_conflict()).prop_map(|(filters, (ignore, trees))| {
            let (_, ignore_permissions, ignore_ownership) = filters;
            ((ignore, ignore_permissions, ignore_ownership), trees)
        }),
    ]
    .boxed()
}

/// A path that has to fail, beside a file that nothing blocks. Such a case has
/// to fail before it changes anything, and random trees rarely contain one
/// without another conflict.
fn lone_conflict() -> BoxedStrategy<(Vec<Rule>, Trees)> {
    let directory = Node::Directory {
        mode: Some(WRITABLE),
    };
    let rule = |negated, name| Rule {
        negated,
        pattern: Pattern::Name {
            name,
            directory_only: false,
        },
    };
    // A re-included file whose ignored parent is a file or link in the target.
    let blocker = prop_oneof![1 => file(), 2 => target_link()];
    let blocked_re_inclusion = (file(), blocker).prop_map(move |(file, blocker)| {
        (
            vec![rule(false, "vendor"), rule(true, "keep")],
            vec![("vendor", directory), ("vendor/keep", file)],
            vec![("vendor", blocker)],
        )
    });
    let unsafe_link = select(vec![
        Referent::Missing,
        Referent::SlashedFile,
        Referent::Elsewhere,
    ])
    .prop_map(|referent| (vec![], vec![("vendor", Node::Link(referent))], vec![]));

    (
        file(),
        prop_oneof![2 => blocked_re_inclusion, 3 => unsafe_link],
    )
        .prop_map(move |(free, (ignore, mut source, mut target))| {
            source.extend([("", directory), ("a", free)]);
            target.push(("", directory));
            let tree = |nodes: Vec<(&str, Node)>| -> Tree {
                nodes
                    .into_iter()
                    .map(|(path, node)| (PathBuf::from(path), node))
                    .collect()
            };
            (ignore, (tree(source), tree(target)))
        })
        .boxed()
}

fn filters() -> BoxedStrategy<Filters> {
    let any_rule = || {
        (prop::bool::weighted(0.35), pattern())
            .prop_map(|(negated, pattern)| Rule { negated, pattern })
    };
    // Re-inclusion needs an earlier rule that ignores something.
    let re_inclusion = (pattern(), name_pattern(), vec(any_rule(), 0..=2)).prop_map(
        |(ignored, re_included, rest)| {
            let mut rules = vec![
                Rule {
                    negated: false,
                    pattern: ignored,
                },
                Rule {
                    negated: true,
                    pattern: re_included,
                },
            ];
            rules.extend(rest);
            rules
        },
    );
    let ignore = prop_oneof![1 => vec(any_rule(), 0..=4), 2 => re_inclusion];
    (
        ignore,
        prop::bool::weighted(0.35),
        prop::bool::weighted(0.15),
    )
        .boxed()
}

fn includes() -> impl Strategy<Value = Vec<Pattern>> {
    vec(pattern(), 0..=2)
}

fn pattern() -> impl Strategy<Value = Pattern> {
    let name = || select(NAMES.to_vec());
    prop_oneof![
        6 => name_pattern(),
        3 => (vec(name(), 1..=2), any::<bool>())
            .prop_map(|(names, directory_only)| Pattern::Anchored { names, directory_only }),
        1 => Just(Pattern::LogSuffix),
        2 => name().prop_map(Pattern::Inside),
        2 => name().prop_map(Pattern::InsideAnywhere),
    ]
}

fn name_pattern() -> impl Strategy<Value = Pattern> {
    (select(NAMES.to_vec()), any::<bool>()).prop_map(|(name, directory_only)| Pattern::Name {
        name,
        directory_only,
    })
}

/// One name on both sides. Generating the sides together makes them overlap,
/// and lets shrinking drop a name from both at once.
#[derive(Debug, Clone)]
struct Slot {
    source: Option<Node>,
    target: Option<Node>,
    children: Children,
}

fn trees() -> BoxedStrategy<Trees> {
    let children = children(DEPTH);
    let top = prop_oneof![
        1 => entry_pair().prop_map(Slot::leaf),
        16 => directory(directory_pair(), &children),
        2 => directory(source_directory().prop_map(|node| (Some(node), None)), &children),
        1 => directory(any_pair(), &children),
    ];
    top.prop_map(|slot| {
        let (mut source, mut target) = (Tree::new(), Tree::new());
        slot.plant(PathBuf::new(), Some(&mut source), Some(&mut target));
        (source, target)
    })
    .boxed()
}

type Children = Vec<(&'static str, Slot)>;

/// Each name occurs or not on its own, so that shrinking can drop any of them.
fn children(depth: u32) -> BoxedStrategy<Children> {
    if depth == 0 {
        return Just(Children::new()).boxed();
    }

    let children = children(depth - 1);
    let child = prop_oneof![
        18 => entry_pair().prop_map(Slot::leaf),
        20 => directory(directory_pair(), &children),
        4 => directory(source_directory().prop_map(|node| (Some(node), None)), &children),
        8 => directory(target_directory().prop_map(|node| (None, Some(node))), &children),
        3 => directory(any_pair(), &children),
        // Failures, unless a rule ignores this path. Children are then on one
        // side only.
        2 => directory((prop_oneof![file(), source_link()], target_directory()).prop_map(both), &children),
        3 => directory((source_directory(), prop_oneof![file(), target_link()]).prop_map(both), &children),
    ]
    .boxed();
    NAMES
        .map(|name| prop::option::weighted(0.7, child.clone().prop_map(move |slot| (name, slot))))
        .to_vec()
        .prop_map(|children| children.into_iter().flatten().collect())
        .boxed()
}

fn directory(
    pair: impl Strategy<Value = Pair> + 'static,
    children: &BoxedStrategy<Children>,
) -> BoxedStrategy<Slot> {
    (pair, children.clone())
        .prop_map(|((source, target), children)| Slot {
            source,
            target,
            children,
        })
        .boxed()
}

impl Slot {
    const fn leaf((source, target): Pair) -> Self {
        Self {
            source,
            target,
            children: Children::new(),
        }
    }

    /// Adds this slot to each side where its parent is a directory.
    fn plant(self, path: PathBuf, source: Option<&mut Tree>, target: Option<&mut Tree>) {
        fn add<'a>(
            tree: Option<&'a mut Tree>,
            path: &Path,
            node: Option<Node>,
        ) -> Option<&'a mut Tree> {
            let tree = tree?;
            let node = node?;
            tree.insert(path.to_path_buf(), node);
            node.is_directory().then_some(tree)
        }

        let mut source = add(source, &path, self.source);
        // Only root could remove the contents of a read-only directory below
        // another target-only one, and the spec does not cover that.
        let target_node = match self.target {
            Some(Node::Directory { .. }) if source.is_none() => Some(Node::Directory {
                mode: Some(WRITABLE),
            }),
            node => node,
        };
        let mut target = add(target, &path, target_node);
        for (name, child) in self.children {
            child.plant(
                path.join(name),
                source.as_deref_mut(),
                target.as_deref_mut(),
            );
        }
    }
}

type Pair = (Option<Node>, Option<Node>);

const fn both((source, target): (Node, Node)) -> Pair {
    (Some(source), Some(target))
}

/// Files and links that sync and a forced copy can always reconcile, except
/// for a rare unsafe source link.
fn entry_pair() -> BoxedStrategy<Pair> {
    prop_oneof![
        3 => file().prop_map(|node| (Some(node), None)),
        4 => file().prop_map(|node| (None, Some(node))),
        5 => file().prop_map(|node| (Some(node), Some(node))),
        3 => file_and_variation().prop_map(both),
        5 => file_and_rewrite().prop_map(both),
        5 => file_and_drift().prop_map(both),
        1 => (file(), target_link()).prop_map(both),
        1 => target_link().prop_map(|link| (None, Some(link))),
        1 => source_link().prop_map(|link| (Some(link), None)),
        1 => source_link().prop_map(|link| (Some(link), Some(link))),
        1 => (source_link(), target_link()).prop_map(both),
        4 => select(vec![
            (Referent::File, Referent::SlashedFile),
            (Referent::Directory, Referent::SlashedDirectory),
            (Referent::SlashedDirectory, Referent::Directory),
            (Referent::DirectoryPastLink, Referent::Directory),
        ])
        .prop_map(|(source, target)| both((Node::Link(source), Node::Link(target)))),
        1 => (source_link(), file()).prop_map(both),
    ]
    .boxed()
}

fn directory_pair() -> impl Strategy<Value = Pair> {
    (source_directory(), target_directory()).prop_map(both)
}

/// Mostly conflicts that no mode may resolve.
fn any_pair() -> impl Strategy<Value = Pair> {
    let source = prop_oneof![file(), source_directory(), source_link()];
    let target = prop_oneof![file(), target_directory(), target_link()];
    (prop::option::of(source), prop::option::of(target))
}

fn file() -> impl Strategy<Value = Node> {
    (content(), modified(), file_mode()).prop_map(|(content, modified, mode)| Node::File {
        content,
        modified,
        mode: Some(mode),
    })
}

/// A file and a copy of it in which each property may have changed.
fn file_and_variation() -> impl Strategy<Value = (Node, Node)> {
    let sometimes = 0.5;
    (
        (content(), prop::option::weighted(sometimes, content())),
        (modified(), prop::option::weighted(sometimes, modified())),
        (file_mode(), prop::option::weighted(sometimes, file_mode())),
    )
        .prop_map(|(content, modified, mode)| {
            let file = |content, modified, mode| Node::File {
                content,
                modified,
                mode: Some(mode),
            };
            (
                file(content.0, modified.0, mode.0),
                file(
                    content.1.unwrap_or(content.0),
                    modified.1.unwrap_or(modified.0),
                    mode.1.unwrap_or(mode.0),
                ),
            )
        })
}

/// Files with different content, of which often only the size, the time, or a
/// checksum reveals it.
fn file_and_rewrite() -> impl Strategy<Value = (Node, Node)> {
    let contents = select(vec![("one", "two"), ("one", "two"), ("one", "")]);
    (contents, modified(), modified(), file_mode()).prop_map(
        |((content, old_content), modified, old_modified, mode)| {
            let file = |content, modified| Node::File {
                content,
                modified,
                mode: Some(mode),
            };
            (file(content, modified), file(old_content, old_modified))
        },
    )
}

/// A file and one with the same content but another time, which a checksum
/// comparison repairs in place.
fn file_and_drift() -> impl Strategy<Value = (Node, Node)> {
    (content(), file_mode(), select(vec![0o444, 0o644])).prop_map(|(content, mode, old_mode)| {
        let file = |modified, mode| Node::File {
            content,
            modified,
            mode: Some(mode),
        };
        (file(1_200_000_000, mode), file(1_100_000_000, old_mode))
    })
}

fn content() -> impl Strategy<Value = &'static str> {
    // "one" and "two" have the same size.
    prop_oneof![2 => Just("one"), 2 => Just("two"), 1 => Just("")]
}

fn modified() -> impl Strategy<Value = u64> {
    select(vec![1_100_000_000, 1_200_000_000])
}

fn file_mode() -> impl Strategy<Value = u32> {
    select(vec![0o644, 0o600, 0o755, 0o444])
}

fn source_directory() -> impl Strategy<Value = Node> {
    prop_oneof![4 => Just(0o755), 1 => Just(0o700), 1 => Just(0o555)]
        .prop_map(|mode| Node::Directory { mode: Some(mode) })
}

/// Read-only only where the source has a directory too.
fn target_directory() -> impl Strategy<Value = Node> {
    prop_oneof![4 => Just(WRITABLE), 1 => Just(0o700), 1 => Just(0o555)]
        .prop_map(|mode| Node::Directory { mode: Some(mode) })
}

fn source_link() -> impl Strategy<Value = Node> {
    prop_oneof![
        5 => Just(Referent::File),
        4 => Just(Referent::Directory),
        2 => Just(Referent::SlashedDirectory),
        3 => Just(Referent::DirectoryPastLink),
        1 => select(vec![Referent::Missing, Referent::SlashedFile, Referent::Elsewhere]),
    ]
    .prop_map(Node::Link)
}

fn target_link() -> impl Strategy<Value = Node> {
    select(vec![
        Referent::File,
        Referent::Directory,
        Referent::Missing,
        Referent::Elsewhere,
        Referent::Elsewhere,
    ])
    .prop_map(Node::Link)
}
