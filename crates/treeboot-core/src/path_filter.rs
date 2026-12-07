use std::borrow::Cow;
use std::path::Path;

use ignore::gitignore::Gitignore;

#[derive(Debug, Clone)]
pub(crate) struct PathIgnoreRules {
    matcher: Gitignore,
    has_negation: bool,
}

impl PathIgnoreRules {
    pub(crate) fn new(root: &Path, patterns: &[String]) -> Result<Self, ignore::Error> {
        let mut builder = ignore::gitignore::GitignoreBuilder::new(root);
        for pattern in patterns {
            reject_unsupported_pattern_syntax(pattern)?;
            builder.add_line(None, pattern)?;
        }
        let matcher = builder.build()?;
        let has_negation = matcher.num_whitelists() > 0;

        Ok(Self {
            matcher,
            has_negation,
        })
    }

    pub(crate) const fn has_negation(&self) -> bool {
        self.has_negation
    }

    pub(crate) fn is_ignored(&self, relative: &Path, is_dir: bool) -> bool {
        self.matcher.matched(relative, is_dir).is_ignore()
    }
}

/// POSIX character class names whose members match the same bytes as Git.
const POSIX_CLASS_NAMES: [&str; 11] = [
    "alnum", "alpha", "blank", "cntrl", "digit", "graph", "lower", "print", "punct", "upper",
    "xdigit",
];

/// POSIX character class names the glob compiler accepts with different
/// members than Git: its `space` adds vertical tab and form feed.
const DIVERGENT_POSIX_CLASS_NAMES: [&str; 1] = ["space"];

/// Rejects pattern syntax that the glob compiler and Git's wildmatch read
/// differently, so every accepted pattern matches as Git does.
///
/// A NUL anywhere in an entry, even a comment, is rejected because Git ends a
/// pattern at its first NUL. Inside a bracket expression, the glob compiler
/// reads `\` as a literal member where Git reads an escape, extends a range or
/// named class through a following `-x` where Git reads the members `-` and
/// `x`, reads the `[` of an unknown `[:name:]` as a literal where Git matches
/// nothing, and ranges over non-ASCII characters where Git ranges over single
/// UTF-8 bytes, so non-ASCII characters and the divergent named classes are
/// rejected there as well. The scan follows wildmatch: outside a bracket
/// expression `\` escapes the next character; inside, a leading `!` or `^`
/// negates, a `]` right after the opening (and any negation) is a member, a
/// `[` that ends a range is a member, and `[:` starts a named class only when
/// the first `]` after it directly follows a `:` other than the one in `[:`.
fn reject_unsupported_pattern_syntax(pattern: &str) -> Result<(), ignore::Error> {
    if pattern.contains('\0') {
        return Err(ignore::Error::Glob {
            glob: Some(displayed_pattern(pattern).into_owned()),
            err: "NUL (U+0000) is not supported in a path pattern".to_owned(),
        });
    }

    // Comment lines are not patterns; the gitignore builder skips them.
    if pattern.starts_with('#') {
        return Ok(());
    }

    let bytes = pattern.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        index = match bytes[index] {
            b'\\' => index + 2,
            b'[' => scan_bracket_expression(pattern, index + 1)?,
            _ => index + 1,
        };
    }

    Ok(())
}

/// The previous member of a bracket expression, which decides how a `-` reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PreviousMember {
    /// No member yet, so a `-` is a literal member.
    None,
    /// A single character, so a `-` before anything but `]` forms a range.
    Single,
    /// A range or named class, so a `-` is valid only as the last member.
    Set,
}

/// Scans a bracket expression whose members start at `start` and returns the
/// index just past its closing `]`. An unclosed expression is rejected: the
/// glob compiler reads its `[` as a literal, while Git matches nothing.
fn scan_bracket_expression(pattern: &str, start: usize) -> Result<usize, ignore::Error> {
    let bytes = pattern.as_bytes();
    let mut index = start;
    if matches!(bytes.get(index), Some(b'!' | b'^')) {
        index += 1;
    }
    let first = index;
    let mut previous = PreviousMember::None;
    // The first `]` at or after the latest `[:` lookup, or the pattern length
    // when there is none. Lookups only move forward, so reusing it keeps a run
    // of `[:` candidates linear.
    let mut next_close: Option<usize> = None;

    while let Some(&byte) = bytes.get(index) {
        match byte {
            b']' if index != first => return Ok(index + 1),
            b'\\' => return Err(backslash_in_bracket_error(pattern)),
            b'-' if bytes.get(index + 1).is_some_and(|&next| next != b']') => match previous {
                PreviousMember::None => {
                    index += 1;
                    previous = PreviousMember::Single;
                }
                PreviousMember::Single => {
                    // The next character ends the range, even a `[`.
                    let end = index + 1;
                    if bytes[end] == b'\\' {
                        return Err(backslash_in_bracket_error(pattern));
                    }
                    if !bytes[end].is_ascii() {
                        return Err(non_ascii_in_bracket_error(pattern));
                    }
                    index = end + 1;
                    previous = PreviousMember::Set;
                }
                PreviousMember::Set => {
                    return Err(pattern_syntax_error(
                        pattern,
                        "`-` after a range or POSIX class must be the last member".to_owned(),
                    ));
                }
            },
            b'[' if bytes.get(index + 1) == Some(&b':') => {
                let name_start = index + 2;
                let close = match next_close {
                    Some(close) if close >= name_start => close,
                    _ => {
                        let close = bytes[name_start..]
                            .iter()
                            .position(|&next| next == b']')
                            .map_or(bytes.len(), |offset| name_start + offset);
                        next_close = Some(close);
                        close
                    }
                };
                if close < bytes.len() && close > name_start && bytes[close - 1] == b':' {
                    let name = &pattern[name_start..close - 1];
                    if DIVERGENT_POSIX_CLASS_NAMES.contains(&name) {
                        return Err(pattern_syntax_error(
                            pattern,
                            format!(
                                "POSIX character class `[:{name}:]` is not supported because \
                                 it does not match as Git does; list the characters instead"
                            ),
                        ));
                    }
                    if !POSIX_CLASS_NAMES.contains(&name) {
                        return Err(pattern_syntax_error(
                            pattern,
                            format!("unknown POSIX character class `[:{name}:]`"),
                        ));
                    }
                    index = close + 1;
                    previous = PreviousMember::Set;
                } else {
                    index += 1;
                    previous = PreviousMember::Single;
                }
            }
            byte if !byte.is_ascii() => return Err(non_ascii_in_bracket_error(pattern)),
            _ => {
                index += 1;
                previous = PreviousMember::Single;
            }
        }
    }

    Err(pattern_syntax_error(
        pattern,
        "unclosed bracket expression; escape a literal `[` as `\\[`".to_owned(),
    ))
}

/// Returns `pattern` with each NUL shown as `\u0000`, the TOML escape, so
/// error messages never write a raw NUL.
fn displayed_pattern(pattern: &str) -> Cow<'_, str> {
    if pattern.contains('\0') {
        Cow::Owned(pattern.replace('\0', "\\u0000"))
    } else {
        Cow::Borrowed(pattern)
    }
}

fn backslash_in_bracket_error(pattern: &str) -> ignore::Error {
    pattern_syntax_error(
        pattern,
        "`\\` is not supported inside a bracket expression".to_owned(),
    )
}

fn non_ascii_in_bracket_error(pattern: &str) -> ignore::Error {
    pattern_syntax_error(
        pattern,
        "non-ASCII characters are not supported inside a bracket expression".to_owned(),
    )
}

fn pattern_syntax_error(pattern: &str, reason: String) -> ignore::Error {
    ignore::Error::Glob {
        glob: Some(pattern.to_owned()),
        err: reason,
    }
}

/// Why an include pattern is rejected during validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IncludePatternIssue {
    Negation,
    Blank,
    Comment,
}

impl IncludePatternIssue {
    pub(crate) fn message(self, pattern: &str) -> String {
        let pattern = displayed_pattern(pattern);
        match self {
            Self::Negation => format!(
                "include pattern `{pattern}` uses `!` negation; \
                 use `ignore` to exclude paths"
            ),
            Self::Blank => "include patterns cannot be blank".to_owned(),
            Self::Comment => format!(
                "include pattern `{pattern}` is a gitignore comment; \
                 escape a literal leading `#` as `\\#`"
            ),
        }
    }
}

/// Returns why an include pattern is invalid, or `None` when it is an
/// effective positive pattern. Unlike ignore lists, include lists reject `!`
/// negation, blank entries, and `#` comment lines.
pub(crate) fn invalid_include_pattern(pattern: &str) -> Option<IncludePatternIssue> {
    if pattern.trim().is_empty() {
        return Some(IncludePatternIssue::Blank);
    }
    if pattern.starts_with('!') {
        return Some(IncludePatternIssue::Negation);
    }
    if pattern.starts_with('#') {
        return Some(IncludePatternIssue::Comment);
    }

    None
}

/// Operation-local include rules for copy and sync tree traversal.
///
/// A path is included when it matches any pattern (a plain union); exclusion
/// belongs to ignore rules. Patterns are pre-validated as effective positive
/// patterns via [`invalid_include_pattern`].
#[derive(Debug, Clone)]
pub(crate) struct PathIncludeRules {
    matcher: Gitignore,
    viability: Vec<PatternViability>,
}

#[derive(Debug, Clone)]
enum PatternViability {
    /// The pattern can match at any depth; every directory stays viable.
    Always,
    /// The pattern is anchored; viability walks its path segments.
    Segments(Vec<ViabilitySegment>),
}

#[derive(Debug, Clone)]
enum ViabilitySegment {
    DoubleStar,
    Wildcard,
    Literal(String),
}

impl PathIncludeRules {
    pub(crate) fn new(root: &Path, patterns: &[String]) -> Result<Self, ignore::Error> {
        let mut builder = ignore::gitignore::GitignoreBuilder::new(root);
        for pattern in patterns {
            reject_unsupported_pattern_syntax(pattern)?;
            builder.add_line(None, pattern)?;
        }
        let matcher = builder.build()?;
        let viability = patterns
            .iter()
            .map(|pattern| pattern_viability(pattern))
            .collect();

        Ok(Self { matcher, viability })
    }

    /// Returns whether the source-relative path matches any include pattern.
    pub(crate) fn is_included(&self, relative: &Path, is_dir: bool) -> bool {
        self.matcher.matched(relative, is_dir).is_ignore()
    }

    /// Returns whether a descendant of the source-relative directory could
    /// match an include pattern.
    ///
    /// The answer over-approximates when unsure, so `true` does not guarantee
    /// a match exists, but `false` guarantees no descendant can match and the
    /// directory is safe to prune.
    pub(crate) fn dir_may_contain_matches(&self, relative: &Path) -> bool {
        let Some(components) = utf8_components(relative) else {
            return true;
        };

        self.viability.iter().any(|pattern| match pattern {
            PatternViability::Always => true,
            PatternViability::Segments(segments) => dir_viable(&components, segments),
        })
    }
}

fn pattern_viability(pattern: &str) -> PatternViability {
    let trimmed = pattern.strip_suffix('/').unwrap_or(pattern);
    // Only a leading or middle separator anchors a gitignore pattern; a
    // slash-free pattern matches at any depth and disables pruning.
    if !trimmed.contains('/') {
        return PatternViability::Always;
    }

    let anchored = trimmed.strip_prefix('/').unwrap_or(trimmed);
    let segments = anchored
        .split('/')
        .map(|segment| {
            if segment == "**" {
                ViabilitySegment::DoubleStar
            } else if segment.contains(['*', '?', '[', ']', '{', '}', '\\']) {
                // Non-literal segments are conservatively viable so pruning
                // never under-approximates.
                ViabilitySegment::Wildcard
            } else {
                ViabilitySegment::Literal(segment.to_owned())
            }
        })
        .collect();

    PatternViability::Segments(segments)
}

fn dir_viable(components: &[&str], segments: &[ViabilitySegment]) -> bool {
    let mut segments = segments.iter();
    for component in components {
        match segments.next() {
            // The directory is deeper than the pattern, so the pattern can
            // only match the directory itself or an ancestor, never a strict
            // descendant.
            None => return false,
            Some(ViabilitySegment::DoubleStar) => return true,
            Some(ViabilitySegment::Wildcard) => {}
            Some(ViabilitySegment::Literal(literal)) => {
                if literal != component {
                    return false;
                }
            }
        }
    }

    true
}

fn utf8_components(relative: &Path) -> Option<Vec<&str>> {
    relative
        .components()
        .map(|component| component.as_os_str().to_str())
        .collect()
}

/// Returns whether any planning-reachable entry under `dir_path` is in scope:
/// included, directly or through an included ancestor, and not ignored.
///
/// This keys lazy directory materialization, so it mirrors planning gates
/// exactly. Reachability mirrors tree planning: ignored directories are only
/// entered when the ignore rules use negation, and directories that cannot
/// contain include matches are pruned. Entries that match include but are
/// ignored do not count; they produce no actions, so materializing their
/// ancestors would leave empty scaffold directories. Read errors are
/// conservatively treated as containing matches so planning surfaces them
/// with proper operation context.
pub(crate) fn subtree_contains_included(
    source_root: &Path,
    dir_path: &Path,
    include: &PathIncludeRules,
    ignore: Option<&PathIgnoreRules>,
) -> bool {
    subtree_contains_in_scope(source_root, dir_path, include, ignore, false)
}

fn subtree_contains_in_scope(
    source_root: &Path,
    dir_path: &Path,
    include: &PathIncludeRules,
    ignore: Option<&PathIgnoreRules>,
    ancestor_included: bool,
) -> bool {
    let Ok(entries) = std::fs::read_dir(dir_path) else {
        return true;
    };

    for entry in entries {
        let Ok(entry) = entry else {
            return true;
        };
        let path = entry.path();
        let Ok(relative) = path.strip_prefix(source_root) else {
            continue;
        };
        let Ok(file_type) = entry.file_type() else {
            return true;
        };
        let is_dir = file_type.is_dir();
        let included = ancestor_included || include.is_included(relative, is_dir);
        let ignored = ignore.is_some_and(|rules| rules.is_ignored(relative, is_dir));

        if included && !ignored {
            return true;
        }

        if !is_dir {
            continue;
        }

        let unreachable_ignored_dir = ignored && !ignore.is_some_and(PathIgnoreRules::has_negation);
        if unreachable_ignored_dir || (!included && !include.dir_may_contain_matches(relative)) {
            continue;
        }

        if subtree_contains_in_scope(source_root, &path, include, ignore, included) {
            return true;
        }
    }

    false
}

/// Returns whether any source path below `source_root` matches the include
/// rules, before ignore filtering.
///
/// This feeds the zero-match include warning. Without ignore rules, the
/// in-scope subtree scan reduces to a plain include-match walk, so the same
/// traversal serves both. Read errors conservatively count as a match so the
/// warning heuristic never introduces new failures.
pub(crate) fn include_matches_any_source_path(
    source_root: &Path,
    include: &PathIncludeRules,
) -> bool {
    subtree_contains_included(source_root, source_root, include, None)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn rules(patterns: &[&str]) -> PathIgnoreRules {
        PathIgnoreRules::new(
            Path::new("shared"),
            &patterns.iter().map(ToString::to_string).collect::<Vec<_>>(),
        )
        .expect("patterns should build")
    }

    fn include_rules(patterns: &[&str]) -> PathIncludeRules {
        PathIncludeRules::new(
            Path::new("shared"),
            &patterns.iter().map(ToString::to_string).collect::<Vec<_>>(),
        )
        .expect("patterns should build")
    }

    #[test]
    fn path_ignore_rules_should_match_nested_vendor_descendants() {
        let rules = rules(&["**/vendor/**"]);

        assert!(rules.is_ignored(Path::new("packages/vendor/file"), false));
        assert!(!rules.is_ignored(Path::new("packages/src/file"), false));
    }

    #[test]
    fn path_ignore_rules_should_allow_later_negation() {
        let rules = rules(&["**/vendor/**", "!**/vendor/keep/**"]);

        assert!(rules.has_negation());
        assert!(rules.is_ignored(Path::new("vendor/drop/file"), false));
        assert!(!rules.is_ignored(Path::new("vendor/keep/file"), false));
    }

    #[test]
    fn path_ignore_rules_should_allow_later_ignore_after_negation() {
        let rules = rules(&[
            "**/vendor/**",
            "!**/vendor/keep/**",
            "**/vendor/keep/tmp/**",
        ]);

        assert!(!rules.is_ignored(Path::new("vendor/keep/file"), false));
        assert!(rules.is_ignored(Path::new("vendor/keep/tmp/file"), false));
    }

    #[test]
    fn path_ignore_rules_should_respect_directory_only_patterns() {
        let rules = rules(&["cache/"]);

        assert!(rules.is_ignored(Path::new("cache"), true));
        assert!(!rules.is_ignored(Path::new("cache"), false));
    }

    #[test]
    fn path_ignore_rules_should_accept_comments_and_blank_patterns() {
        let rules = rules(&["# comment", "", "tmp"]);

        assert!(!rules.is_ignored(Path::new("comment"), false));
        assert!(rules.is_ignored(Path::new("tmp"), false));
    }

    #[test]
    fn path_ignore_rules_should_match_escaped_comment_and_negation_prefixes() {
        let rules = rules(&[r"\#literal", r"\!literal"]);

        assert!(rules.is_ignored(Path::new("#literal"), false));
        assert!(rules.is_ignored(Path::new("!literal"), false));
        assert!(!rules.has_negation());
    }

    #[test]
    fn path_ignore_rules_should_reject_invalid_globs() {
        let error = PathIgnoreRules::new(Path::new("shared"), &[String::from("{a,b")])
            .expect_err("invalid glob should fail");

        assert!(error.to_string().contains("{a,b"));
    }

    #[test]
    fn pattern_scan_should_accept_constructs_git_reads_the_same_way() {
        let accepted = [
            // Every supported class name, alone and negated with either marker.
            "x[[:alnum:]]",
            "x[[:alpha:]]",
            "x[[:blank:]]",
            "x[[:cntrl:]]",
            "x[[:digit:]]",
            "x[[:graph:]]",
            "x[[:lower:]]",
            "x[[:print:]]",
            "x[[:punct:]]",
            "x[[:upper:]]",
            "x[[:xdigit:]]",
            "x[![:digit:]]",
            "x[^[:digit:]]",
            "x[[:digit:]a-f]",
            "x[[:alpha:][:digit:]]",
            // An escaped `[` never opens a bracket expression or a class.
            r"\[[:bogus:]]",
            // A class only exists inside a bracket expression.
            "[:digit:]",
            // `[:` without a closing `:]` is an ordinary member.
            "x[[:]",
            "x[[:a]b:]]",
            "x[[:-a]",
            // A `[` that ends a range is a member, not a class start.
            "x[A-[:digit:]]",
            "x[A-[:bogus:]]",
            "x[[-a]",
            // A leading `]` is a member, so the class sits inside the bracket.
            "x[][:digit:]]",
            "x[]-a]",
            "x[^]]",
            "x[!]-a]",
            // `[]]` closes before `[:bogus:]`, which is a top-level bracket.
            "x[]][:bogus:]]",
            // A `-` is a literal member first, last, or after a single member.
            "x[-a]",
            "x[!-a]",
            "x[--a]",
            "x[a-]",
            "x[a-c]",
            "x[a-c-]",
            "x[[:digit:]-]",
            // Non-ASCII characters outside a bracket expression.
            "/é[a-c]é?",
            r"\[é]",
            // Comment lines are not patterns.
            "#[[:bogus:]]",
            "#[é][[:space:]]",
        ];
        for pattern in accepted {
            assert!(
                reject_unsupported_pattern_syntax(pattern).is_ok(),
                "`{pattern}` should be accepted"
            );
        }
    }

    #[test]
    fn pattern_scan_should_reject_constructs_git_reads_differently() {
        const UNKNOWN_BOGUS: &str = "unknown POSIX character class `[:bogus:]`";
        const SPACE: &str = "POSIX character class `[:space:]` is not supported because it \
                             does not match as Git does; list the characters instead";
        const BACKSLASH: &str = "`\\` is not supported inside a bracket expression";
        const NON_ASCII: &str =
            "non-ASCII characters are not supported inside a bracket expression";
        const DASH: &str = "`-` after a range or POSIX class must be the last member";
        const UNCLOSED: &str = "unclosed bracket expression; escape a literal `[` as `\\[`";
        let rejected = [
            ("[[::]]", "unknown POSIX character class `[::]`"),
            ("[[:DIGIT:]]", "unknown POSIX character class `[:DIGIT:]`"),
            ("[[:bogus:]]", UNKNOWN_BOGUS),
            ("![[:bogus:]]", UNKNOWN_BOGUS),
            ("[![:bogus:]]", UNKNOWN_BOGUS),
            ("x[a[:bogus:]b]", UNKNOWN_BOGUS),
            ("[[:bogus:]", UNKNOWN_BOGUS),
            ("[][:bogus:]]", UNKNOWN_BOGUS),
            (
                "ok[[:digit:]]/[[:nope:]]",
                "unknown POSIX character class `[:nope:]`",
            ),
            (r"x[\[:bogus:]]", BACKSLASH),
            (r"x[\[:digit:]]", BACKSLASH),
            (r"x[A-\[:bogus:]]", BACKSLASH),
            (r"[\][:bogus:]]", BACKSLASH),
            (r"x[!\a]", BACKSLASH),
            (r"x[a\]", BACKSLASH),
            (r"x[a-\]]", BACKSLASH),
            (r"x[[:a\]", BACKSLASH),
            (r"x[\", BACKSLASH),
            ("x[[:digit:]-z]", DASH),
            ("x[[:digit:]--]", DASH),
            ("[[:digit:]-[:bogus:]]", DASH),
            ("x[a-c-e]", DASH),
            ("x[a-c-[:digit:]]", DASH),
            ("x[A-[-x]", DASH),
            ("x[a-c-e", DASH),
            ("x[[:space:]]", SPACE),
            ("x[^[:space:]]", SPACE),
            ("x[a[:space:]]", SPACE),
            ("x[é]", NON_ASCII),
            ("x[^é]", NON_ASCII),
            ("x[]é]", NON_ASCII),
            ("x[a-é]", NON_ASCII),
            ("x[é-ê]", NON_ASCII),
            ("x[é-]", NON_ASCII),
            ("x[[:é]", NON_ASCII),
            ("x[a-c-é]", DASH),
            ("x[abc", UNCLOSED),
            ("x[[:digit:]", UNCLOSED),
            ("x[", UNCLOSED),
            ("x[]", UNCLOSED),
            ("x[!]", UNCLOSED),
            ("![abc", UNCLOSED),
        ];
        for (pattern, reason) in rejected {
            let error = reject_unsupported_pattern_syntax(pattern)
                .expect_err(&format!("`{pattern}` should be rejected"));
            assert_eq!(
                error.to_string(),
                format!("error parsing glob '{pattern}': {reason}"),
                "`{pattern}` error should name the pattern and reason"
            );
        }
    }

    #[test]
    fn pattern_scan_should_reject_nul_anywhere_and_show_it_escaped() {
        for (pattern, shown) in [
            ("a\0b", r"a\u0000b"),
            ("\0", r"\u0000"),
            ("x[\0]", r"x[\u0000]"),
            ("#comment\0", r"#comment\u0000"),
        ] {
            let error = reject_unsupported_pattern_syntax(pattern)
                .expect_err(&format!("`{shown}` should be rejected"));
            assert_eq!(
                error.to_string(),
                format!(
                    "error parsing glob '{shown}': NUL (U+0000) is not supported in a path pattern"
                )
            );
        }
    }

    #[test]
    fn include_issue_messages_should_show_nul_escaped() {
        for (pattern, shown) in [("!n\0", r"!n\u0000"), ("#c\0", r"#c\u0000")] {
            let issue = invalid_include_pattern(pattern).expect("pattern should be invalid");
            let message = issue.message(pattern);
            assert!(!message.contains('\0'), "`{shown}` message has a raw NUL");
            assert!(message.contains(shown), "`{message}` should show `{shown}`");
        }
    }

    #[test]
    fn pattern_scan_should_stay_linear_for_repeated_class_openers() {
        let openers = "[:".repeat(10_000);

        let unclassed = format!("x[{openers}x]");
        assert!(reject_unsupported_pattern_syntax(&unclassed).is_ok());

        let unknown = format!("x[{openers}x:]");
        let error = reject_unsupported_pattern_syntax(&unknown)
            .expect_err("a name ending in `:]` should be an unknown class");
        assert!(error.to_string().contains("unknown POSIX character class"));
    }

    #[test]
    fn path_rules_should_reject_unsupported_pattern_syntax() {
        for (pattern, reason) in [
            ("x[[:bogus:]]", "unknown POSIX character class `[:bogus:]`"),
            (
                r"x[\[:digit:]]",
                "`\\` is not supported inside a bracket expression",
            ),
            (
                "x[[:digit:]-z]",
                "`-` after a range or POSIX class must be the last member",
            ),
            (
                "x[^[:space:]]",
                "POSIX character class `[:space:]` is not supported because it does not match \
                 as Git does; list the characters instead",
            ),
            (
                "x[é-é]",
                "non-ASCII characters are not supported inside a bracket expression",
            ),
            // The glob compiler rejects these, and Git would read them differently.
            ("x[z-a]", "invalid range; 'z' > 'a'"),
            (r"x\", "dangling '\\'"),
        ] {
            let patterns = [String::from("tmp"), String::from(pattern)];
            let ignore_error = PathIgnoreRules::new(Path::new("shared"), &patterns)
                .expect_err("unsupported pattern syntax should fail ignore rules");
            let include_error = PathIncludeRules::new(Path::new("shared"), &patterns)
                .expect_err("unsupported pattern syntax should fail include rules");

            for error in [ignore_error, include_error] {
                assert_eq!(
                    error.to_string(),
                    format!("error parsing glob '{pattern}': {reason}")
                );
            }
        }
    }

    #[test]
    fn path_rules_should_match_posix_classes_without_crossing_separators() {
        let rules = rules(&["item[[:digit:]].txt", "/a[!x]c", "/d[[:punct:]]e"]);

        assert!(rules.is_ignored(Path::new("item7.txt"), false));
        assert!(!rules.is_ignored(Path::new("itemx.txt"), false));
        assert!(rules.is_ignored(Path::new("abc"), false));
        assert!(!rules.is_ignored(Path::new("axc"), false));
        assert!(!rules.is_ignored(Path::new("a/c"), false));
        assert!(rules.is_ignored(Path::new("d-e"), false));
        assert!(!rules.is_ignored(Path::new("d/e"), false));
    }

    #[test]
    fn path_rules_should_read_trailing_dash_members_as_git_does() {
        let rules = rules(&["/x[[:digit:]-]", "/y[a-c-]", "/z[A-[:digit:]]"]);

        assert!(rules.is_ignored(Path::new("x5"), false));
        assert!(rules.is_ignored(Path::new("x-"), false));
        assert!(!rules.is_ignored(Path::new("xa"), false));
        assert!(rules.is_ignored(Path::new("yb"), false));
        assert!(rules.is_ignored(Path::new("y-"), false));
        assert!(!rules.is_ignored(Path::new("yd"), false));
        assert!(rules.is_ignored(Path::new("z:]"), false));
        assert!(!rules.is_ignored(Path::new("z5]"), false));
    }

    #[test]
    fn path_rules_should_match_one_utf8_byte_per_wildcard_or_bracket() {
        let rules = rules(&["/d??", "/b?", "/a[^x]?", "/c[^x]"]);

        assert!(rules.is_ignored(Path::new("dé"), false));
        assert!(!rules.is_ignored(Path::new("bé"), false));
        assert!(rules.is_ignored(Path::new("aé"), false));
        assert!(!rules.is_ignored(Path::new("cé"), false));
    }

    #[cfg(unix)]
    #[test]
    fn path_rules_should_match_raw_bytes_of_non_utf8_unix_paths() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        // A lossy conversion would replace each invalid byte with the three
        // bytes of U+FFFD, and neither pattern would match.
        let rules = rules(&["/n?", "/k[!x]?"]);

        assert!(rules.is_ignored(Path::new(OsStr::from_bytes(b"n\xff")), false));
        assert!(rules.is_ignored(Path::new(OsStr::from_bytes(b"k\xff\xfe")), false));
    }

    #[test]
    fn posix_classes_should_match_the_ascii_bytes_git_matches() {
        let bytes = |ranges: &[(u8, u8)]| -> Vec<u8> {
            ranges
                .iter()
                .flat_map(|&(start, end)| start..=end)
                .collect()
        };
        let classes = [
            ("alnum", bytes(&[(b'0', b'9'), (b'A', b'Z'), (b'a', b'z')])),
            ("alpha", bytes(&[(b'A', b'Z'), (b'a', b'z')])),
            ("blank", vec![b'\t', b' ']),
            ("cntrl", bytes(&[(0x01, 0x1f), (0x7f, 0x7f)])),
            ("digit", bytes(&[(b'0', b'9')])),
            ("graph", bytes(&[(b'!', b'~')])),
            ("lower", bytes(&[(b'a', b'z')])),
            ("print", bytes(&[(b' ', b'~')])),
            (
                "punct",
                bytes(&[(b'!', b'/'), (b':', b'@'), (b'[', b'`'), (b'{', b'~')]),
            ),
            ("upper", bytes(&[(b'A', b'Z')])),
            ("xdigit", bytes(&[(b'0', b'9'), (b'A', b'F'), (b'a', b'f')])),
        ];
        assert_eq!(classes.len(), POSIX_CLASS_NAMES.len());

        for (name, members) in classes {
            assert!(
                POSIX_CLASS_NAMES.contains(&name),
                "`{name}` should be supported"
            );
            let rules = rules(&[format!("/x[[:{name}:]]").as_str()]);
            // Separators never match a bracket expression, and Windows paths
            // read `\` as a separator.
            let is_separator = |byte: u8| byte == b'/' || (cfg!(windows) && byte == b'\\');
            for byte in (0x01..=0x7f_u8).filter(|&byte| !is_separator(byte)) {
                let path = String::from_utf8(vec![b'x', byte]).expect("ASCII is UTF-8");
                assert_eq!(
                    rules.is_ignored(Path::new(&path), false),
                    members.contains(&byte),
                    "`[:{name}:]` membership of byte {byte:#04x}"
                );
            }
        }
    }

    #[test]
    fn path_rules_should_keep_trailing_tabs_and_ignore_bare_negation() {
        let tab = rules(&["guard\t"]);
        assert!(!tab.is_ignored(Path::new("guard"), false));
        assert!(tab.is_ignored(Path::new("guard\t"), false));

        let carriage_return = rules(&["guard\r"]);
        assert!(!carriage_return.is_ignored(Path::new("guard"), false));
        assert!(carriage_return.is_ignored(Path::new("guard\r"), false));

        let space = rules(&["guard "]);
        assert!(space.is_ignored(Path::new("guard"), false));

        let bare_negation = rules(&["*.log", "!"]);
        assert!(bare_negation.is_ignored(Path::new("app.log"), false));
        assert!(!bare_negation.has_negation());
    }

    #[test]
    fn invalid_include_pattern_should_reject_inert_entries() {
        assert_eq!(
            invalid_include_pattern("!docs"),
            Some(IncludePatternIssue::Negation)
        );
        assert_eq!(
            invalid_include_pattern(""),
            Some(IncludePatternIssue::Blank)
        );
        assert_eq!(
            invalid_include_pattern("   "),
            Some(IncludePatternIssue::Blank)
        );
        assert_eq!(
            invalid_include_pattern("# docs only"),
            Some(IncludePatternIssue::Comment)
        );
    }

    #[test]
    fn invalid_include_pattern_should_accept_effective_patterns() {
        assert_eq!(invalid_include_pattern("docs"), None);
        assert_eq!(invalid_include_pattern("**/*.rs"), None);
        assert_eq!(invalid_include_pattern(r"\!literal"), None);
        assert_eq!(invalid_include_pattern(r"\#literal"), None);
    }

    #[test]
    fn path_include_rules_should_match_as_plain_union() {
        let rules = include_rules(&["docs/**", "*.toml"]);

        assert!(rules.is_included(Path::new("docs/guide.md"), false));
        assert!(rules.is_included(Path::new("nested/app.toml"), false));
        assert!(!rules.is_included(Path::new("src/main.rs"), false));
    }

    #[test]
    fn path_include_rules_should_respect_directory_only_patterns() {
        let rules = include_rules(&["docs/"]);

        assert!(rules.is_included(Path::new("docs"), true));
        assert!(!rules.is_included(Path::new("docs"), false));
    }

    #[test]
    fn path_include_rules_should_match_escaped_prefixes() {
        let rules = include_rules(&[r"\!literal", r"\#literal"]);

        assert!(rules.is_included(Path::new("!literal"), false));
        assert!(rules.is_included(Path::new("#literal"), false));
    }

    #[test]
    fn path_include_rules_should_reject_invalid_globs() {
        let error = PathIncludeRules::new(Path::new("shared"), &[String::from("{a,b")])
            .expect_err("invalid glob should fail");

        assert!(error.to_string().contains("{a,b"));
    }

    #[test]
    fn viability_should_walk_anchored_literal_prefixes() {
        let rules = include_rules(&["configs/app/*.toml"]);

        assert!(rules.dir_may_contain_matches(Path::new("configs")));
        assert!(rules.dir_may_contain_matches(Path::new("configs/app")));
        assert!(!rules.dir_may_contain_matches(Path::new("vendor")));
        assert!(!rules.dir_may_contain_matches(Path::new("configs/other")));
        // The `*.toml` segment is a conservative wildcard, so directories at
        // that depth stay viable even though only files can match.
        assert!(rules.dir_may_contain_matches(Path::new("configs/app/deep")));
        assert!(!rules.dir_may_contain_matches(Path::new("configs/app/deep/er")));
    }

    #[test]
    fn viability_should_over_approximate_after_double_star() {
        let rules = include_rules(&["a/**/b/*.toml"]);

        assert!(rules.dir_may_contain_matches(Path::new("a")));
        assert!(rules.dir_may_contain_matches(Path::new("a/x")));
        assert!(rules.dir_may_contain_matches(Path::new("a/x/b")));
        assert!(!rules.dir_may_contain_matches(Path::new("c")));
    }

    #[test]
    fn viability_should_treat_slash_free_patterns_as_always_viable() {
        let rules = include_rules(&["*.rs"]);

        assert!(rules.dir_may_contain_matches(Path::new("anything")));
        assert!(rules.dir_may_contain_matches(Path::new("deep/nested/dir")));
    }

    #[test]
    fn viability_should_treat_trailing_slash_only_patterns_as_unanchored() {
        let rules = include_rules(&["docs/"]);

        assert!(rules.dir_may_contain_matches(Path::new("nested")));
    }

    #[test]
    fn viability_should_treat_wildcard_segments_conservatively() {
        let rules = include_rules(&["a/*/c"]);

        assert!(rules.dir_may_contain_matches(Path::new("a/anything")));
        assert!(!rules.dir_may_contain_matches(Path::new("a/x/y")));
        assert!(!rules.dir_may_contain_matches(Path::new("b")));
    }

    #[test]
    fn viability_should_treat_brace_segments_conservatively() {
        let rules = include_rules(&["configs/{a,b}/app.toml"]);

        assert!(rules.dir_may_contain_matches(Path::new("configs")));
        assert!(rules.dir_may_contain_matches(Path::new("configs/a")));
        assert!(rules.dir_may_contain_matches(Path::new("configs/other")));
        assert!(!rules.dir_may_contain_matches(Path::new("vendor")));
    }

    #[test]
    fn viability_should_stop_below_pattern_depth() {
        let rules = include_rules(&["a/b"]);

        assert!(rules.dir_may_contain_matches(Path::new("a")));
        assert!(rules.dir_may_contain_matches(Path::new("a/b")));
        assert!(!rules.dir_may_contain_matches(Path::new("a/b/c")));
    }

    #[test]
    fn viability_should_union_across_patterns() {
        let rules = include_rules(&["docs/**", "configs/app.toml"]);

        assert!(rules.dir_may_contain_matches(Path::new("docs")));
        assert!(rules.dir_may_contain_matches(Path::new("configs")));
        assert!(!rules.dir_may_contain_matches(Path::new("vendor")));
    }
}
