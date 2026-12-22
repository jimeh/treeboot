//! Compares accepted path patterns with a real Git.
//!
//! `SPEC.md` promises that an accepted pattern matches a path exactly when Git
//! matches it. This module generates every short pattern from small token sets
//! and compares treeboot with `git check-ignore` for each one treeboot accepts.
//!
//! These differences from Git are documented in the spec and not compared
//! directly:
//!
//! - Brace groups are a treeboot extension. An entry is compared with the union
//!   of Git's answers for its expansions, which this module computes itself.
//! - treeboot reports the pattern forms it rejects as validation errors, so
//!   there is no answer to compare. The pinned counts detect a change in which
//!   patterns are accepted.
//! - treeboot can re-include a path below an ignored directory. That takes a
//!   list of patterns, and every comparison here uses a single pattern.
//! - Git strips a trailing carriage return from a line. No pattern has one.
//! - treeboot ignores `core.ignoreCase`, so Git runs with it off.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;

use super::{PathIgnoreRules, PathIncludeRules};

/// The most failures one panic message lists.
const MAX_LISTED_FAILURES: usize = 20;

// Each path list names a directory before the paths below it.

const CORE_TOKENS: [&str; 7] = ["a", "b", "*", "?", "/", r"\/", "[ab]"];
// A final `/` followed by a space comes from the `/` token. Adding it as an
// ending would cost the most time, as directory-only patterns need directories.
const CORE_ENDINGS: [&str; 4] = ["", "/", " ", r"\ "];
const CORE_PATHS: &[&str] = &[
    " ", "a", "a ", "a/a", "a/a/a", "a/a/a/b", "a/ab", "a/b", "a/b ", "a/c", r"a\", r"a\/b", "aa",
    "ab", "ab ", "ab/a", "ab/a/b", "aba", "b", "b/a", "b/a/b", "b/ab", "ba", "c", "c/a",
];

/// Whole path segments with the separator after them. They reach patterns such
/// as `a/**/b`, which take more tokens than the core family allows.
const LEADING_SEGMENTS: [&str; 7] = ["a/", "b/", "*/", "**/", r"a\/", r"b\/", r"*\/"];
const FINAL_SEGMENTS: [&str; 4] = ["a", "b", "*", "**"];

/// `[` also assembles bracket expressions from the tokens after it. `[/a/]`
/// has a whole path segment between its slashes, which pruning must not read
/// as one.
const SYNTAX_TOKENS: [&str; 20] = [
    "a",
    "*",
    "**",
    "/",
    r"\a",
    r"\*",
    r"\\",
    r"\[",
    r"\#",
    "[!a]",
    "[/a/]",
    "[a-c]",
    "[]a]",
    "[[:alpha:]]",
    "-",
    "]",
    " ",
    "é",
    "?",
    "[",
];
const BRACKET_MEMBERS: [&str; 10] = ["a", "c", "-", "]", "!", "^", "[", ":", "/", "[:digit:]"];
const SYNTAX_PATHS: &[&str] = &[
    " ", " a", "!", "#", "#a", "*", "*a", "-", "-a", "1", ":", "A", "[", "[a", "[a]", r"\", r"\a",
    "]", "]a", "^", "a", "a ", "a a", "a*", "a-", "a/*", "a/-", "a/[", r"a/\", "a/]", "a/a", "a/b",
    "a/b/a", "a/é", "a[", r"a\", "a]", "aa", "aaa", "ab", "aé", "b", "b/a", "b/b", "ba", "c", "é",
    "é/a", "éa",
];

const BRACE_GROUPS: [&[&str]; 11] = [
    &["a", "b"],
    &["a", "b", "ab"],
    &["?", "ab"],
    &["*", "b"],
    &["a*", "b"],
    &["[ab]", "c"],
    &["[,}]", "a"],
    &[r"a\,b", r"\*"],
    &["!a", "b"],
    &["#a", "b"],
    &["a", "b "],
];
const BRACE_PREFIXES: [&str; 8] = ["", "a", "/", "a/", "*", "**/", "*/", "[ab]"];
const BRACE_SUFFIXES: [&str; 9] = ["", "b", "/", "/b", "*", "/*", "/**", " ", "/ "];
const BRACE_PATHS: &[&str] = &[
    "!a", "!a/b", "#a", "#a/b", "*", ",", "a", "a,b", "a/!a", "a/#a", "a/a", "a/a,b", "a/a/b",
    "a/ab", "a/b", "a/b ", "a/b/a", "a/b/b", "a/c", "a}", "aa", "ab", "ab ", "ab/a", "ab/b", "abb",
    "ac", "b", "b ", "b /b", "b/a", "b/a/b", "b/b", "b/b ", "ba", "bb", "c", "c/b", "x", "x/a",
    "x/a/b", "x/x", "x/x/b",
];

/// How many patterns a family holds. Pinning both numbers detects a change in
/// which patterns treeboot accepts, which the comparison alone would skip.
#[derive(Debug, PartialEq, Eq)]
struct Counts {
    generated: usize,
    accepted: usize,
}

struct Family {
    name: &'static str,
    paths: &'static [&'static str],
    cases: Vec<Case>,
    expected: Counts,
}

struct Case {
    /// The entry given to treeboot.
    entry: String,
    /// The patterns whose matches in Git, taken together, the entry must have.
    git_patterns: Vec<String>,
}

/// Whether a pattern matches a path as a file, and as a directory.
type Matches = [bool; 2];

struct TreebootAnswer {
    included: Matches,
    ignored: Matches,
    may_contain_matches: bool,
}

fn core_family(max_tokens: usize, expected: Counts) -> Family {
    let patterns = sequences(&CORE_TOKENS, max_tokens)
        .into_iter()
        .flat_map(|sequence| CORE_ENDINGS.map(|ending| format!("{sequence}{ending}")));

    Family {
        name: "core",
        paths: CORE_PATHS,
        cases: plain_cases(patterns),
        expected,
    }
}

fn segment_family(expected: Counts) -> Family {
    let patterns = sequences(&LEADING_SEGMENTS, 2)
        .into_iter()
        .flat_map(|leading| FINAL_SEGMENTS.map(|last| format!("{leading}{last}")))
        .flat_map(|pattern| {
            [("", ""), ("/", ""), ("", "/"), ("/", "/")]
                .map(|(anchor, ending)| format!("{anchor}{pattern}{ending}"))
        });

    Family {
        name: "segment",
        paths: CORE_PATHS,
        cases: plain_cases(patterns),
        expected,
    }
}

fn syntax_family(expected: Counts) -> Family {
    let brackets = sequences(&BRACKET_MEMBERS, 3)
        .into_iter()
        .map(|members| format!("[{members}]"));

    Family {
        name: "syntax",
        paths: SYNTAX_PATHS,
        cases: plain_cases(sequences(&SYNTAX_TOKENS, 3).into_iter().chain(brackets)),
        expected,
    }
}

fn brace_family(expected: Counts) -> Family {
    let mut cases = Vec::new();
    for group in BRACE_GROUPS {
        for prefix in BRACE_PREFIXES {
            for suffix in BRACE_SUFFIXES {
                cases.push(brace_case(&[&[prefix], group, &[suffix]]));
            }
        }
        for second in BRACE_GROUPS {
            for between in ["", "/", "*", "a"] {
                for suffix in ["", "/"] {
                    cases.push(brace_case(&[group, &[between], second, &[suffix]]));
                }
            }
        }
    }

    Family {
        name: "brace",
        paths: BRACE_PATHS,
        cases,
        expected,
    }
}

/// Returns every sequence of up to `max_tokens` tokens, including the empty
/// one.
fn sequences(tokens: &[&str], max_tokens: usize) -> Vec<String> {
    let mut all = vec![String::new()];
    let mut longest = 0..1;
    for _ in 0..max_tokens {
        let end = all.len();
        for index in longest {
            for token in tokens {
                all.push(format!("{}{token}", all[index]));
            }
        }
        longest = end..all.len();
    }

    all
}

fn plain_cases(patterns: impl Iterator<Item = String>) -> Vec<Case> {
    let mut seen = HashSet::new();
    patterns
        .filter(|pattern| seen.insert(pattern.clone()))
        .map(|pattern| Case {
            git_patterns: vec![pattern.clone()],
            entry: pattern,
        })
        .collect()
}

/// Builds an entry, and the patterns it stands for, from `parts`: one string is
/// literal text and several are a brace group.
///
/// The expansions are computed here rather than with `expand_segments`, so a
/// mistake there shows up as a difference from Git.
fn brace_case(parts: &[&[&str]]) -> Case {
    let mut entry = String::new();
    let mut expansions = vec![String::new()];
    for (index, part) in parts.iter().enumerate() {
        let mut texts = part.to_vec();
        if let [literal] = part {
            entry.push_str(literal);
            if index + 1 == parts.len() {
                // The entry's own trailing spaces are removed before expansion.
                texts = vec![literal.trim_end_matches(' ')];
            }
        } else {
            entry.push_str(&format!("{{{}}}", part.join(",")));
        }
        expansions = expansions
            .iter()
            .flat_map(|prefix| texts.iter().map(move |text| format!("{prefix}{text}")))
            .collect();
    }
    // A final space now comes from an alternative and is literal, so Git needs
    // it escaped. A leading `!` or `#` is literal too, but needs no escape
    // after the `!` that `write_files` puts first.
    for expansion in &mut expansions {
        if expansion.ends_with(' ') {
            expansion.insert(expansion.len() - 1, '\\');
        }
    }

    Case {
        entry,
        git_patterns: expansions,
    }
}

/// Maps `items` in order on up to four threads.
fn parallel_map<T: Sync, R: Send>(items: &[T], map: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let threads = thread::available_parallelism().map_or(1, |count| count.get().min(4));
    let chunk_len = items.len().div_ceil(threads).max(1);
    thread::scope(|scope| {
        let workers: Vec<_> = items
            .chunks(chunk_len)
            .map(|chunk| scope.spawn(|| chunk.iter().map(&map).collect::<Vec<_>>()))
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().expect("worker should not panic"))
            .collect()
    })
}

/// Returns treeboot's answer for each path, or `None` when it rejects `entry`.
fn ask_treeboot(entry: &str, paths: &[&str]) -> Option<Vec<TreebootAnswer>> {
    let entries = [entry.to_owned()];
    let include = PathIncludeRules::new(Path::new(""), &entries).ok()?;
    let ignore = PathIgnoreRules::new(Path::new(""), &entries)
        .expect("ignore rules should accept what include rules accept");
    let answer = |path: &&str| {
        let path = Path::new(path);
        TreebootAnswer {
            included: [false, true].map(|is_dir| include.is_included(path, is_dir)),
            ignored: [false, true].map(|is_dir| ignore.is_ignored(path, is_dir, false)),
            may_contain_matches: include.dir_may_contain_matches(path),
        }
    };

    Some(paths.iter().map(answer).collect())
}

/// One pattern to ask Git about. Its number names its directories.
struct Question<'a> {
    number: usize,
    pattern: &'a str,
    paths: &'a [&'a str],
}

impl Question<'_> {
    fn is_directory_only(&self) -> bool {
        self.pattern.trim_end_matches(' ').ends_with('/')
    }

    /// Returns the trees to query, in the order of [`Matches`]. No queried path
    /// exists in `files`, which Git reads as not being a directory. Every one
    /// is a directory in `dirs`.
    fn trees(&self) -> &'static [&'static str] {
        if self.is_directory_only() {
            &["files", "dirs"]
        } else {
            &["files"]
        }
    }

    fn write_files(&self, repo: &Path) {
        for tree in self.trees() {
            let dir = repo.join(tree).join(self.number.to_string());
            fs::create_dir(&dir).expect("pattern directory should be created");
            fs::write(dir.join(".gitignore"), format!("!{}\n", self.pattern))
                .expect(".gitignore should be written");
            if *tree == "dirs" {
                for path in self.paths {
                    fs::create_dir(dir.join(path)).expect("path directory should be created");
                }
            }
        }
    }

    fn remove_files(&self, repo: &Path) {
        for tree in self.trees() {
            let dir = repo.join(tree).join(self.number.to_string());
            if *tree == "dirs" {
                for path in self.paths.iter().rev() {
                    fs::remove_dir(dir.join(path)).expect("path directory should be removed");
                }
            }
            fs::remove_file(dir.join(".gitignore")).expect(".gitignore should be removed");
            fs::remove_dir(&dir).expect("pattern directory should be removed");
        }
    }
}

/// Runs Git without configuration or environment from the host, and requires
/// success with nothing on stderr.
fn run_git(home: &Path, repo: &Path, args: &[&str], stdin: Stdio) -> String {
    let output = Command::new("git")
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", home)
        .env("LC_ALL", "C")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        // Git otherwise flushes its output after every path.
        .env("GIT_FLUSH", "0")
        .args(["-c", "core.excludesFile=/dev/null"])
        .args(["-c", "core.ignoreCase=false"])
        .args(args)
        .current_dir(repo)
        .stdin(stdin)
        .output()
        .expect("git should start; this test needs `git` on PATH");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success() && stderr.is_empty(),
        "git {args:?} failed with {}: {stderr}",
        output.status
    );

    String::from_utf8(output.stdout).expect("git should print UTF-8")
}

/// Returns Git's version and, for each question, its answer for each path.
///
/// Each pattern is the only line of a `.gitignore` in a directory of its own,
/// so one Git process answers every question. The line is negated because a
/// positive pattern that matches a directory makes Git report every path below
/// it, which would hide what the pattern does there. With the negated line, Git
/// names the line for exactly the paths the pattern itself matches.
///
/// Git reads a path's file type only for directory-only patterns. Any other
/// pattern gets one query per path, and the answer holds for a file and a
/// directory. No query ends in `/`, because Git does not report a directory
/// queried that way under a negated line.
fn ask_git(questions: &[Question<'_>]) -> (String, Vec<Vec<Matches>>) {
    let temp = tempfile::tempdir().expect("temp dir should be created");
    let home = temp.path().join("home");
    let repo = temp.path().join("repo");
    for dir in [&home, &repo, &repo.join("files"), &repo.join("dirs")] {
        fs::create_dir(dir).expect("directory should be created");
    }
    let init = ["init", "--quiet", "--template=", "--initial-branch=main"];
    let version = run_git(&home, &repo, &["--version"], Stdio::null());
    // The test runner shows this for any later failure.
    println!("comparing with {}", version.trim());
    run_git(&home, &repo, &init, Stdio::null());
    parallel_map(questions, |question| question.write_files(&repo));

    let mut queries = String::new();
    for question in questions {
        for tree in question.trees() {
            for path in question.paths {
                queries.push_str(&format!("{tree}/{}/{path}\0", question.number));
            }
        }
    }
    // Reading queries from a file cannot deadlock on a full pipe.
    let queries_path = temp.path().join("queries");
    fs::write(&queries_path, &queries).expect("queries should be written");
    let stdin = File::open(&queries_path).expect("queries should open");
    let check_ignore = ["check-ignore", "--no-index", "-z", "-v", "-n", "--stdin"];
    let output = run_git(&home, &repo, &check_ignore, stdin.into());

    // A record is a source file, line number, pattern, and path. All but the
    // path are empty when no line matches.
    let mut queries = queries.split_terminator('\0');
    let mut fields = output.split_terminator('\0');
    assert_eq!(
        fields.clone().count(),
        queries.clone().count() * 4,
        "git should print one record of four fields per query"
    );
    let read_answers = |question: &Question<'_>| {
        let mut answers = vec![[false; 2]; question.paths.len()];
        for (kind, tree) in question.trees().iter().enumerate() {
            let own_source = format!("{tree}/{}/.gitignore", question.number);
            for answer in &mut answers {
                let [source, line, _, path] = [(); 4].map(|()| fields.next().unwrap_or_default());
                assert_eq!(Some(path), queries.next(), "git should answer in order");
                let matches = !source.is_empty();
                assert!(
                    !matches || (source == own_source && line == "1"),
                    "git matched {path:?} with line {line:?} of {source:?}"
                );
                if question.is_directory_only() {
                    answer[kind] = matches;
                } else {
                    *answer = [matches; 2];
                }
            }
        }
        answers
    };

    let answers = questions.iter().map(read_answers).collect();
    // Dropping `temp` alone would remove the many directories on one thread.
    parallel_map(questions, |question| question.remove_files(&repo));

    (version.trim().to_owned(), answers)
}

/// Requires treeboot to agree with Git on every accepted pattern and path, to
/// never prune a directory above a path Git matches, and to accept as many
/// patterns as pinned.
fn assert_families_match_git(families: &[Family]) {
    let mut questions = Vec::new();
    let mut accepted_families = Vec::new();
    for family in families {
        let answers = parallel_map(&family.cases, |case| {
            ask_treeboot(&case.entry, family.paths)
        });
        let accepted: Vec<_> = family
            .cases
            .iter()
            .zip(answers)
            .filter_map(|(case, answers)| Some((case, answers?)))
            .collect();
        // Different brace entries often share an expansion.
        let mut numbers = HashMap::new();
        for pattern in accepted.iter().flat_map(|(case, _)| &case.git_patterns) {
            numbers.entry(pattern.as_str()).or_insert_with(|| {
                let number = questions.len();
                questions.push(Question {
                    number,
                    pattern,
                    paths: family.paths,
                });
                number
            });
        }
        accepted_families.push((family, accepted, numbers));
    }

    let (version, git_answers) = ask_git(&questions);

    let mut failures = Vec::new();
    let mut other_problems = Vec::new();
    for (family, accepted, numbers) in &accepted_families {
        let mut pruned = 0;
        for (case, answers) in accepted {
            let mut git = vec![[false; 2]; family.paths.len()];
            for pattern in &case.git_patterns {
                let pattern_matches = &git_answers[numbers[pattern.as_str()]];
                for (any, matches) in git.iter_mut().zip(pattern_matches) {
                    *any = [any[0] || matches[0], any[1] || matches[1]];
                }
            }
            pruned += answers
                .iter()
                .filter(|answer| !answer.may_contain_matches)
                .count();
            collect_failures(&case.entry, family.paths, answers, &git, &mut failures);
        }

        if pruned == 0 {
            other_problems.push(format!(
                "{}: no directory was pruned, so the pruning check tested nothing",
                family.name
            ));
        }
        let counts = Counts {
            generated: family.cases.len(),
            accepted: accepted.len(),
        };
        if counts != family.expected {
            other_problems.push(format!(
                "{}: expected {:?}, got {counts:?}; update the pinned counts only for a deliberate \
                 change to the generated patterns or to which patterns treeboot accepts",
                family.name, family.expected
            ));
        }
    }

    let total = failures.len();
    failures.truncate(MAX_LISTED_FAILURES);
    failures.extend(other_problems);
    assert!(
        failures.is_empty(),
        "compared with {version}: {total} mismatches (at most {MAX_LISTED_FAILURES} listed)\n{}",
        failures.join("\n")
    );
}

fn collect_failures(
    entry: &str,
    paths: &[&str],
    treeboot: &[TreebootAnswer],
    git: &[Matches],
    failures: &mut Vec<String>,
) {
    for ((path, answer), git_matches) in paths.iter().zip(treeboot).zip(git) {
        for (kind, name) in ["file", "directory"].into_iter().enumerate() {
            let expected = git_matches[kind];
            let (included, ignored) = (answer.included[kind], answer.ignored[kind]);
            if included != expected || ignored != expected {
                failures.push(format!(
                    "pattern {entry:?}, {name} {path:?}: git matches: {expected}, \
                     treeboot includes: {included}, ignores: {ignored}"
                ));
            }
        }
        if answer.may_contain_matches {
            continue;
        }
        let below = format!("{path}/");
        for (other, matches) in paths.iter().zip(git) {
            if matches.contains(&true) && other.starts_with(&below) {
                failures.push(format!(
                    "pattern {entry:?}: treeboot prunes directory {path:?}, but git matches \
                     {other:?} below it"
                ));
            }
        }
    }
}

/// Guards the harness itself: answers known in advance show that Git was asked
/// the intended question.
#[test]
fn git_harness_should_return_known_answers() {
    let paths = ["a", "b", "b/a"];
    let known = [
        ("a", [[true, true], [false, false], [true, true]]),
        ("a/", [[false, true], [false, false], [false, true]]),
        ("a/ ", [[false, true], [false, false], [false, true]]),
        ("/a", [[true, true], [false, false], [false, false]]),
        ("b", [[false, false], [true, true], [false, false]]),
    ];
    let questions: Vec<_> = known
        .iter()
        .enumerate()
        .map(|(number, (pattern, _))| Question {
            number,
            pattern,
            paths: &paths,
        })
        .collect();

    let (_, answers) = ask_git(&questions);

    assert_eq!(answers, known.map(|(_, matches)| matches.to_vec()));
}

#[test]
fn path_patterns_should_match_as_git_does() {
    assert_families_match_git(&[
        core_family(
            4,
            Counts {
                generated: 10_804,
                accepted: 8_986,
            },
        ),
        segment_family(Counts {
            generated: 912,
            accepted: 912,
        }),
        syntax_family(Counts {
            generated: 9_438,
            accepted: 8_179,
        }),
        brace_family(Counts {
            generated: 1_760,
            accepted: 1_670,
        }),
    ]);
}

#[test]
#[ignore = "slow; run with `mise run test:git-parity`"]
fn longer_path_patterns_should_match_as_git_does() {
    assert_families_match_git(&[core_family(
        5,
        Counts {
            generated: 75_631,
            accepted: 62_654,
        },
    )]);
}
