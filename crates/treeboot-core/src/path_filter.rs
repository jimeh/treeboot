use std::borrow::Cow;
use std::fmt;
use std::path::Path;

use ignore::Match;
use ignore::gitignore::{Gitignore, GitignoreBuilder};

/// A pattern list that failed to compile, tagged with the entry that failed.
///
/// The error knows only the list it was given; callers name the list and
/// operation it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PatternListError {
    /// The failing entry as written, with NUL shown escaped.
    entry: String,
    kind: PatternListErrorKind,
}

/// Why a pattern list failed to compile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PatternListErrorKind {
    /// The entry is invalid on its own.
    InvalidEntry(String),
    /// The entry passes the per-entry checks, but the list fails to compile
    /// once it is added: either the entry is too large to compile even alone,
    /// or the combined patterns through it are. Holds the compiler's detail.
    BuildFailed(String),
}

impl PatternListError {
    fn invalid_entry(entry: &str, reason: String) -> Self {
        Self {
            entry: displayed_pattern(entry).into_owned(),
            kind: PatternListErrorKind::InvalidEntry(reason),
        }
    }

    /// Returns the failing entry as written, with NUL shown as `\u0000`.
    pub(crate) fn entry(&self) -> &str {
        &self.entry
    }

    /// Returns why the list failed at this entry.
    pub(crate) const fn kind(&self) -> &PatternListErrorKind {
        &self.kind
    }
}

impl fmt::Display for PatternListErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidEntry(reason) => f.write_str(reason),
            Self::BuildFailed(detail) => write!(
                f,
                "the pattern list fails to compile at this entry: {detail}"
            ),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct PathIgnoreRules {
    matcher: Gitignore,
    has_negation: bool,
}

impl PathIgnoreRules {
    pub(crate) fn new(root: &Path, patterns: &[String]) -> Result<Self, PatternListError> {
        let (matcher, _) = compile_pattern_list(root, patterns)?;
        let has_negation = matcher.num_whitelists() > 0;

        Ok(Self {
            matcher,
            has_negation,
        })
    }

    pub(crate) const fn has_negation(&self) -> bool {
        self.has_negation
    }

    /// Returns whether `relative` is ignored. Without a pattern that matches the
    /// path itself, it is ignored exactly when its parent directory is, so every
    /// walk has to pass down what it learned about the directory it is in.
    pub(crate) fn is_ignored(&self, relative: &Path, is_dir: bool, parent_ignored: bool) -> bool {
        match self.matcher.matched(relative, is_dir) {
            Match::Ignore(_) => true,
            Match::Whitelist(_) => false,
            Match::None => parent_ignored,
        }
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

/// The most patterns one entry's brace groups may expand to.
const MAX_BRACE_EXPANSIONS: usize = 256;

/// One gitignore line produced from a pattern entry.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PreparedLine {
    /// The line handed to the gitignore builder.
    line: String,
    /// The pattern body without the negation marker or trimmed trailing
    /// spaces, as Git would read it.
    body: String,
}

/// Validates one pattern entry and returns the gitignore lines it stands for.
///
/// An entry without brace groups yields itself unchanged. An entry with brace
/// groups yields one line per combination of alternatives; the entry's
/// comment, negation, anchoring, trailing-space, and directory-only meaning
/// carry over to every expansion, while text an alternative supplies is
/// literal. Comments, blank entries, and a bare `!` yield no lines. An error
/// gives the reason the entry is rejected.
fn prepare_pattern(entry: &str) -> Result<Vec<PreparedLine>, String> {
    if entry.contains('\0') {
        return Err("NUL (U+0000) is not supported in a path pattern".to_owned());
    }
    // Comment lines are not patterns.
    if entry.starts_with('#') {
        return Ok(Vec::new());
    }

    let trimmed = trim_trailing_unescaped_spaces(entry);
    let (negated, body) = match trimmed.strip_prefix('!') {
        Some(body) => (true, body),
        None => (false, trimmed),
    };
    if body.is_empty() {
        return Ok(Vec::new());
    }
    if body.bytes().all(|byte| byte == b'/') {
        return Err("a pattern made only of `/` matches nothing".to_owned());
    }

    let segments = scan_pattern_body(body)?;
    let has_groups = segments
        .iter()
        .any(|segment| matches!(segment, BodySegment::Group(_)));
    let expansions = if has_groups {
        expand_segments(&segments)
    } else {
        vec![body.to_owned()]
    };

    expansions
        .into_iter()
        .map(|expansion| {
            check_expansion(&expansion)?;
            let line = if has_groups {
                expansion_line(negated, &expansion)
            } else {
                entry.to_owned()
            };
            Ok(PreparedLine {
                line,
                body: expansion,
            })
        })
        .collect()
}

/// Validates and compiles a pattern list, returning the matcher and every
/// prepared line in list order.
///
/// An entry the scanner or the glob compiler's per-line parse rejects is
/// reported as [`PatternListErrorKind::InvalidEntry`]. When every entry
/// passes those checks but the whole list fails to compile, for example
/// because one entry or the combined patterns exceed the glob compiler's size
/// limit, the error is [`PatternListErrorKind::BuildFailed`] and names the
/// entry whose addition makes the list fail.
fn compile_pattern_list(
    root: &Path,
    patterns: &[String],
) -> Result<(Gitignore, Vec<PreparedLine>), PatternListError> {
    // Each entry is scanned and added before the next one, so the first
    // invalid entry in list order is reported whichever check rejects it.
    let mut builder = GitignoreBuilder::new(root);
    let mut entries = Vec::with_capacity(patterns.len());
    for pattern in patterns {
        let lines = prepare_pattern(pattern)
            .map_err(|reason| PatternListError::invalid_entry(pattern, reason))?;
        for line in &lines {
            builder.add_line(None, &line.line).map_err(|error| {
                PatternListError::invalid_entry(pattern, glob_error_reason(error))
            })?;
        }
        entries.push(lines);
    }

    match builder.build() {
        Ok(matcher) => Ok((matcher, entries.into_iter().flatten().collect())),
        Err(error) => {
            let (failing, detail) = first_failing_prefix(root, &entries, glob_error_reason(error));
            Err(PatternListError {
                entry: displayed_pattern(&patterns[failing - 1]).into_owned(),
                kind: PatternListErrorKind::BuildFailed(detail),
            })
        }
    }
}

/// Returns the length of the shortest failing prefix of `entries`, given that
/// the whole list fails with `detail`, and the compiler's detail for that
/// prefix.
///
/// Binary search keeps `known_ok` as a prefix length known to compile (the
/// empty list always does) and `known_failing` as one known to fail, so the
/// result always names a prefix that fails while the prefix one entry shorter
/// compiles. With globset 0.4.22, failure grows with the prefix in practice:
/// each added glob only adds to the combined regex sets, and a glob that fails
/// to compile alone fails in every list that holds it. The reported prefix is
/// a valid boundary even if that ever stopped holding.
fn first_failing_prefix(
    root: &Path,
    entries: &[Vec<PreparedLine>],
    detail: String,
) -> (usize, String) {
    let mut known_ok = 0;
    let mut known_failing = entries.len();
    let mut failing_detail = detail;
    while known_failing - known_ok > 1 {
        let mid = known_ok + (known_failing - known_ok) / 2;
        match build_prefix(root, &entries[..mid]) {
            Ok(()) => known_ok = mid,
            Err(detail) => {
                known_failing = mid;
                failing_detail = detail;
            }
        }
    }

    (known_failing, failing_detail)
}

/// Compiles the lines of `entries`, returning the compiler's detail on
/// failure.
fn build_prefix(root: &Path, entries: &[Vec<PreparedLine>]) -> Result<(), String> {
    let mut builder = GitignoreBuilder::new(root);
    for line in entries.iter().flatten() {
        builder
            .add_line(None, &line.line)
            .map_err(glob_error_reason)?;
    }
    builder.build().map(drop).map_err(glob_error_reason)
}

/// Returns the compiler's reason without the glob library's
/// `error parsing glob` wrapper, which names an expanded line rather than the
/// entry as written.
fn glob_error_reason(error: ignore::Error) -> String {
    match error {
        ignore::Error::Glob { err, .. } => err,
        other => other.to_string(),
    }
}

/// Returns `pattern` without its trailing spaces, unless a `\` escapes them,
/// as Git trims a `.gitignore` line.
fn trim_trailing_unescaped_spaces(pattern: &str) -> &str {
    let bytes = pattern.as_bytes();
    let mut last_space = None;
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' if index + 1 >= bytes.len() => return pattern,
            b'\\' => {
                index += 2;
                last_space = None;
            }
            b' ' => {
                last_space.get_or_insert(index);
                index += 1;
            }
            _ => {
                last_space = None;
                index += 1;
            }
        }
    }

    &pattern[..last_space.unwrap_or(bytes.len())]
}

/// A piece of a pattern body: literal text, or a brace group's alternatives.
#[derive(Debug, Clone, PartialEq, Eq)]
enum BodySegment<'a> {
    Literal(&'a str),
    Group(Vec<&'a str>),
}

/// An open brace group during [`scan_pattern_body`].
struct OpenGroup<'a> {
    alternatives: Vec<&'a str>,
    alternative_start: usize,
    /// Whether the text before the group can end with an unescaped `*`.
    star_before: bool,
    /// Whether any finished alternative ends with an unescaped `*`.
    star_after: bool,
}

/// Scans a pattern body from left to right, rejecting bracket-expression
/// constructs Git reads differently and splitting brace groups from literal
/// text. The scan follows wildmatch: outside a bracket expression `\` escapes
/// the next character and an unescaped `[` opens a bracket expression, so
/// `{`, `}`, and `,` inside a bracket expression or after a `\` are literal.
///
/// Groups must not nest or contain `/`, need at least two non-empty
/// alternatives, and must not create a run of `*` that the entry does not
/// contain as written: no alternative may contain two adjacent unescaped `*`,
/// and an unescaped `*` at either end of an alternative must not touch one
/// directly outside the group.
fn scan_pattern_body(body: &str) -> Result<Vec<BodySegment<'_>>, String> {
    let bytes = body.as_bytes();
    let mut segments = Vec::new();
    let mut literal_start = 0;
    let mut group: Option<OpenGroup<'_>> = None;
    // Whether the previous token is an unescaped `*`, or a group with an
    // alternative ending in one.
    let mut previous_star = false;
    // Whether the previous token closed a group.
    let mut previous_group_end = false;
    let mut expansions: usize = 1;
    let mut index = 0;

    while index < bytes.len() {
        let mut star = false;
        let mut group_end = false;
        match bytes[index] {
            b'\\' => {
                if group.is_some() && bytes.get(index + 1) == Some(&b'/') {
                    return Err(slash_in_group_reason());
                }
                index += 2;
            }
            b'[' => {
                let end = scan_bracket_expression(body, index + 1)?;
                if group.is_some() && bytes[index..end].contains(&b'/') {
                    return Err(slash_in_group_reason());
                }
                index = end;
            }
            b'*' => {
                if let Some(open) = &group {
                    if previous_star {
                        return Err(
                            "a run of two or more `*` is not supported inside a brace group"
                                .to_owned(),
                        );
                    }
                    if index == open.alternative_start && open.star_before {
                        return Err(star_touch_reason());
                    }
                } else if previous_star && previous_group_end {
                    return Err(star_touch_reason());
                }
                star = true;
                index += 1;
            }
            b'{' => {
                if group.is_some() {
                    return Err("nested brace groups are not supported".to_owned());
                }
                if literal_start < index {
                    segments.push(BodySegment::Literal(&body[literal_start..index]));
                }
                group = Some(OpenGroup {
                    alternatives: Vec::new(),
                    alternative_start: index + 1,
                    star_before: previous_star,
                    star_after: false,
                });
                index += 1;
            }
            b',' if group.is_some() => {
                if let Some(open) = &mut group {
                    open.alternatives.push(&body[open.alternative_start..index]);
                    open.star_after |= previous_star;
                    open.alternative_start = index + 1;
                }
                index += 1;
            }
            b'}' => {
                let Some(mut open) = group.take() else {
                    return Err("unmatched `}`; escape a literal `}` as `\\}`".to_owned());
                };
                open.alternatives.push(&body[open.alternative_start..index]);
                open.star_after |= previous_star;
                if open.alternatives.len() < 2 {
                    return Err(
                        "a brace group needs at least two alternatives; escape literal \
                                braces as `\\{` and `\\}`"
                            .to_owned(),
                    );
                }
                if open
                    .alternatives
                    .iter()
                    .any(|alternative| alternative.is_empty())
                {
                    return Err("empty brace group alternatives are not supported".to_owned());
                }
                expansions = expansions.saturating_mul(open.alternatives.len());
                if expansions > MAX_BRACE_EXPANSIONS {
                    return Err(format!(
                        "brace groups expand to more than {MAX_BRACE_EXPANSIONS} patterns"
                    ));
                }
                star = open.star_after;
                group_end = true;
                segments.push(BodySegment::Group(open.alternatives));
                literal_start = index + 1;
                index += 1;
            }
            b'/' if group.is_some() => return Err(slash_in_group_reason()),
            _ => index += 1,
        }
        // A group opener or separator starts a new alternative, so it leaves
        // both flags clear.
        previous_star = star;
        previous_group_end = group_end;
    }

    if group.is_some() {
        return Err("unclosed brace group; escape a literal `{` as `\\{`".to_owned());
    }
    if literal_start < bytes.len() {
        segments.push(BodySegment::Literal(&body[literal_start..]));
    }

    Ok(segments)
}

fn slash_in_group_reason() -> String {
    "`/` is not supported inside a brace group".to_owned()
}

fn star_touch_reason() -> String {
    "a `*` at the edge of a brace group alternative must not touch a `*` outside the group"
        .to_owned()
}

/// Returns every combination of group alternatives, earlier groups varying
/// slowest.
fn expand_segments(segments: &[BodySegment<'_>]) -> Vec<String> {
    let mut expansions = vec![String::new()];
    for segment in segments {
        expansions = match segment {
            BodySegment::Literal(text) => expansions
                .into_iter()
                .map(|mut expansion| {
                    expansion.push_str(text);
                    expansion
                })
                .collect(),
            BodySegment::Group(alternatives) => expansions
                .iter()
                .flat_map(|prefix| {
                    alternatives
                        .iter()
                        .map(move |alternative| format!("{prefix}{alternative}"))
                })
                .collect(),
        };
    }

    expansions
}

/// Builds the gitignore line for an expansion so the builder reads only the
/// entry's own prefix and trailing spaces as syntax: a leading `!` or `#` that
/// an alternative supplies is escaped, and trailing spaces it supplies are
/// kept by writing the last one as the bracket expression `[ ]`.
///
/// The last space is not escaped as `\ `: after a run of `*`, the glob
/// compiler would read that `\` as a path separator on Windows and make the
/// run match across directories. The `\` before a leading `!` or `#` never
/// touches a `*`.
fn expansion_line(negated: bool, expansion: &str) -> String {
    let mut line = String::with_capacity(expansion.len() + 4);
    if negated {
        line.push('!');
    }
    if expansion.starts_with(['!', '#']) {
        line.push('\\');
    }
    if trim_trailing_unescaped_spaces(expansion).len() < expansion.len() {
        // Protecting the last space keeps every space before it as well.
        line.push_str(&expansion[..expansion.len() - 1]);
        line.push_str("[ ]");
    } else {
        line.push_str(expansion);
    }

    line
}

/// Rejects a pattern body, after brace expansion, whose final `/` or `*` runs
/// the glob compiler reads differently from Git.
///
/// A final `/` directly after `\` is rejected: Git removes the `/` before it
/// reads escapes, so after an odd number of `\` the pattern ends in a dangling
/// `\` that matches nothing, and after an even number it matches a directory
/// whose name ends in `\`, while the glob compiler drops the `\` as if it
/// escaped the `/`. A body ending in `//` is rejected because Git matches
/// nothing with it, while the glob compiler reads `**//` as matching every
/// directory. A run of two or more unescaped `*` next to a `\` is
/// rejected everywhere, since the glob compiler reads `\` there as a
/// separator on Windows. In a pattern with a `/` other than a final one, Git
/// reads a run of two or more `*` as matching across directories when the run
/// starts the pattern (after an anchoring `/`), follows a `/`, or is the first
/// of `*`, `?`, `[`, or `\` in the pattern, and ends the pattern or precedes a
/// `/`; such a run must be exactly `**` that starts the pattern or follows a
/// `/`, the only form the glob compiler also reads as recursive.
fn check_expansion(body: &str) -> Result<(), String> {
    if body.ends_with("\\/") {
        return Err("a final `/` directly after `\\` is not supported".to_owned());
    }

    if body.ends_with("//") {
        return Err("a pattern ending in `//` matches nothing; remove the extra `/`".to_owned());
    }

    let pattern = body.strip_suffix('/').unwrap_or(body);
    let pathname = pattern.contains('/');
    let pattern = pattern.strip_prefix('/').unwrap_or(pattern);
    let bytes = pattern.as_bytes();
    let first_wildcard = bytes
        .iter()
        .position(|byte| matches!(byte, b'*' | b'?' | b'[' | b'\\'));
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 2,
            b'[' => index = scan_bracket_expression(pattern, index + 1)?,
            b'*' => {
                let start = index;
                while bytes.get(index) == Some(&b'*') {
                    index += 1;
                }
                if index - start < 2 {
                    continue;
                }
                let before = start.checked_sub(1).map(|position| bytes[position]);
                let after = bytes.get(index).copied();
                if before == Some(b'\\') || after == Some(b'\\') {
                    return Err("a run of two or more `*` next to `\\` is not supported".to_owned());
                }
                let starts_segment = start == 0 || before == Some(b'/');
                // Git also reads a run before `\/` as recursive; the check
                // above already rejects every run next to `\`.
                let ends_segment = after.is_none_or(|byte| byte == b'/');
                let git_recursive =
                    (starts_segment || Some(start) == first_wildcard) && ends_segment;
                if pathname && git_recursive && !(index - start == 2 && starts_segment) {
                    return Err(
                        "a run of `*` that Git reads as matching across directories \
                                must be exactly `**` as a whole path segment"
                            .to_owned(),
                    );
                }
            }
            _ => index += 1,
        }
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
fn scan_bracket_expression(pattern: &str, start: usize) -> Result<usize, String> {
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
            b'\\' => return Err(backslash_in_bracket_reason()),
            b'-' if bytes.get(index + 1).is_some_and(|&next| next != b']') => match previous {
                PreviousMember::None => {
                    index += 1;
                    previous = PreviousMember::Single;
                }
                PreviousMember::Single => {
                    // The next character ends the range, even a `[`.
                    let end = index + 1;
                    if bytes[end] == b'\\' {
                        return Err(backslash_in_bracket_reason());
                    }
                    if !bytes[end].is_ascii() {
                        return Err(non_ascii_in_bracket_reason());
                    }
                    index = end + 1;
                    previous = PreviousMember::Set;
                }
                PreviousMember::Set => {
                    return Err(
                        "`-` after a range or POSIX class must be the last member".to_owned()
                    );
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
                        return Err(format!(
                            "POSIX character class `[:{name}:]` is not supported because it \
                             does not match as Git does; list the characters instead"
                        ));
                    }
                    if !POSIX_CLASS_NAMES.contains(&name) {
                        return Err(format!("unknown POSIX character class `[:{name}:]`"));
                    }
                    index = close + 1;
                    previous = PreviousMember::Set;
                } else {
                    index += 1;
                    previous = PreviousMember::Single;
                }
            }
            byte if !byte.is_ascii() => return Err(non_ascii_in_bracket_reason()),
            _ => {
                index += 1;
                previous = PreviousMember::Single;
            }
        }
    }

    Err("unclosed bracket expression; escape a literal `[` as `\\[`".to_owned())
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

fn backslash_in_bracket_reason() -> String {
    "`\\` is not supported inside a bracket expression".to_owned()
}

fn non_ascii_in_bracket_reason() -> String {
    "non-ASCII characters are not supported inside a bracket expression".to_owned()
}

/// Why an include pattern is rejected during validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IncludePatternIssue {
    Negation,
    Blank,
    Comment,
}

impl IncludePatternIssue {
    /// Returns the issue's message for `pattern`. The caller names the include
    /// list as `include` and the ignore list the negation hint points to as
    /// `ignore`.
    pub(crate) fn message(self, pattern: &str, include: &str, ignore: &str) -> String {
        match self {
            Self::Negation => format!(
                "{include} pattern `{}` uses `!` negation; \
                 use `{ignore}` to exclude paths",
                displayed_pattern(pattern)
            ),
            // The quoted form shows the whitespace and escapes tabs and
            // newlines.
            Self::Blank => format!("{include} pattern {pattern:?} is blank"),
            Self::Comment => format!(
                "{include} pattern `{}` is a gitignore comment; \
                 escape a literal leading `#` as `\\#`",
                displayed_pattern(pattern)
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
    pub(crate) fn new(root: &Path, patterns: &[String]) -> Result<Self, PatternListError> {
        let (matcher, lines) = compile_pattern_list(root, patterns)?;
        let viability = lines
            .iter()
            .map(|line| pattern_viability(&line.body))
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

/// Returns the viability of a pattern body without its negation marker or
/// trimmed trailing spaces.
fn pattern_viability(body: &str) -> PatternViability {
    let trimmed = body.strip_suffix('/').unwrap_or(body);
    // Only a leading or middle separator anchors a gitignore pattern, even one
    // inside a bracket expression; a slash-free pattern matches at any depth
    // and disables pruning.
    if !trimmed.contains('/') {
        return PatternViability::Always;
    }

    let anchored = trimmed.strip_prefix('/').unwrap_or(trimmed);
    let segments = split_path_segments(anchored)
        .into_iter()
        .map(|segment| {
            if segment == "**" {
                ViabilitySegment::DoubleStar
            } else if segment.contains(['*', '?', '[', ']', '\\']) {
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

/// Splits a validated pattern at each `/` outside a bracket expression. A
/// bracket expression never matches `/`, so its `/` members do not separate
/// path components. An escaped `/` still matches a separator, so it splits
/// too, leaving the escaping `\\` in a conservatively wildcard segment.
fn split_path_segments(pattern: &str) -> Vec<&str> {
    let bytes = pattern.as_bytes();
    let mut segments = Vec::new();
    let mut segment_start = 0;
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' if bytes.get(index + 1) == Some(&b'/') => index += 1,
            b'\\' => index += 2,
            // Patterns are validated before viability, so the expression
            // closes; the fallback keeps the rest in one wildcard segment.
            b'[' => {
                index = scan_bracket_expression(pattern, index + 1).unwrap_or(bytes.len());
            }
            b'/' => {
                segments.push(&pattern[segment_start..index]);
                segment_start = index + 1;
                index += 1;
            }
            _ => index += 1,
        }
    }
    segments.push(&pattern[segment_start..]);

    segments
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
///
/// `ignore` judges the source spelling of each path. `target_ignored` is asked
/// about a source-relative path, and whether it is a directory, when the source
/// spelling does not settle whether the path is in scope or has to be entered.
/// It returns whether the target spelling is ignored.
///
/// `dir_path` itself must not be ignored under its source spelling.
pub(crate) fn subtree_contains_included(
    source_root: &Path,
    dir_path: &Path,
    include: &PathIncludeRules,
    ignore: Option<&PathIgnoreRules>,
    target_ignored: &mut dyn FnMut(&Path, bool) -> bool,
) -> bool {
    subtree_contains_in_scope(
        source_root,
        dir_path,
        include,
        ignore,
        target_ignored,
        false,
        false,
    )
}

fn subtree_contains_in_scope(
    source_root: &Path,
    dir_path: &Path,
    include: &PathIncludeRules,
    ignore: Option<&PathIgnoreRules>,
    target_ignored: &mut dyn FnMut(&Path, bool) -> bool,
    ancestor_included: bool,
    dir_ignored: bool,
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
        let source_ignored =
            ignore.is_some_and(|rules| rules.is_ignored(relative, is_dir, dir_ignored));

        if included && !source_ignored && !target_ignored(relative, is_dir) {
            return true;
        }

        if !is_dir {
            continue;
        }

        if !included && !include.dir_may_contain_matches(relative) {
            continue;
        }
        // Planning never enters an ignored directory without a negation. An
        // included directory only gets here when it is ignored.
        if !ignore.is_some_and(PathIgnoreRules::has_negation)
            && (source_ignored || included || target_ignored(relative, true))
        {
            continue;
        }

        if subtree_contains_in_scope(
            source_root,
            &path,
            include,
            ignore,
            target_ignored,
            included,
            source_ignored,
        ) {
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
    subtree_contains_included(source_root, source_root, include, None, &mut |_, _| false)
}

#[cfg(all(test, target_os = "linux"))]
mod git_parity;
#[cfg(test)]
mod scanner_tests;

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::test_support::oversized_pattern_entries;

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

    fn entry_error(entry: &str, reason: &str) -> PatternListError {
        PatternListError {
            entry: entry.to_owned(),
            kind: PatternListErrorKind::InvalidEntry(reason.to_owned()),
        }
    }

    #[test]
    fn path_ignore_rules_should_match_nested_vendor_descendants() {
        let rules = rules(&["**/vendor/**"]);

        assert!(rules.is_ignored(Path::new("packages/vendor/file"), false, false));
        assert!(!rules.is_ignored(Path::new("packages/src/file"), false, false));
    }

    #[test]
    fn path_ignore_rules_should_allow_later_negation() {
        let rules = rules(&["**/vendor/**", "!**/vendor/keep/**"]);

        assert!(rules.has_negation());
        assert!(rules.is_ignored(Path::new("vendor/drop/file"), false, false));
        assert!(!rules.is_ignored(Path::new("vendor/keep/file"), false, false));
    }

    #[test]
    fn path_ignore_rules_should_inherit_from_parent_without_matching_pattern() {
        let rules = rules(&["vendor", "!vendor/keep", "vendor/keep/tmp", "!last", "last"]);

        for (path, parent_ignored, expected) in [
            ("other", false, false),
            ("other", true, true),
            // A match decides whatever the parent is.
            ("vendor", false, true),
            ("vendor/keep", true, false),
            ("vendor/keep/tmp", false, true),
            // The later of two matching patterns wins.
            ("last", false, true),
        ] {
            assert_eq!(
                rules.is_ignored(Path::new(path), false, parent_ignored),
                expected,
                "`{path}` with parent_ignored={parent_ignored}"
            );
        }

        // Passed down one directory at a time, as every walk does.
        for (path, expected) in [
            ("vendor/drop/file", true),
            ("vendor/keep/nested/file", false),
            ("vendor/keep/tmp/file", true),
        ] {
            let path = Path::new(path);
            let mut parents = path.ancestors().collect::<Vec<_>>();
            parents.pop();
            let ignored = parents.iter().rev().fold(false, |ignored, parent| {
                rules.is_ignored(parent, *parent != path, ignored)
            });
            assert_eq!(ignored, expected, "`{}`", path.display());
        }
    }

    #[test]
    fn path_ignore_rules_should_allow_later_ignore_after_negation() {
        let rules = rules(&[
            "**/vendor/**",
            "!**/vendor/keep/**",
            "**/vendor/keep/tmp/**",
        ]);

        assert!(!rules.is_ignored(Path::new("vendor/keep/file"), false, false));
        assert!(rules.is_ignored(Path::new("vendor/keep/tmp/file"), false, false));
    }

    #[test]
    fn path_ignore_rules_should_respect_directory_only_patterns() {
        let rules = rules(&["cache/"]);

        assert!(rules.is_ignored(Path::new("cache"), true, false));
        assert!(!rules.is_ignored(Path::new("cache"), false, false));
    }

    #[test]
    fn path_ignore_rules_should_accept_comments_and_blank_patterns() {
        let rules = rules(&["# comment", "", "tmp"]);

        assert!(!rules.is_ignored(Path::new("comment"), false, false));
        assert!(rules.is_ignored(Path::new("tmp"), false, false));
    }

    #[test]
    fn path_ignore_rules_should_match_escaped_comment_and_negation_prefixes() {
        let rules = rules(&[r"\#literal", r"\!literal"]);

        assert!(rules.is_ignored(Path::new("#literal"), false, false));
        assert!(rules.is_ignored(Path::new("!literal"), false, false));
        assert!(!rules.has_negation());
    }

    #[test]
    fn path_ignore_rules_should_reject_invalid_globs() {
        let error = PathIgnoreRules::new(Path::new("shared"), &[String::from("{a,b")])
            .expect_err("invalid glob should fail");

        assert_eq!(error.entry(), "{a,b");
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
                prepare_pattern(pattern).is_ok(),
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
            let error =
                prepare_pattern(pattern).expect_err(&format!("`{pattern}` should be rejected"));
            assert_eq!(error, reason, "`{pattern}` error should give the reason");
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
            let error = PathIgnoreRules::new(Path::new("shared"), &[String::from(pattern)])
                .expect_err(&format!("`{shown}` should be rejected"));
            assert_eq!(
                error,
                entry_error(shown, "NUL (U+0000) is not supported in a path pattern")
            );
        }
    }

    #[test]
    fn include_issue_messages_should_show_nul_escaped() {
        for (pattern, shown) in [("!n\0", r"!n\u0000"), ("#c\0", r"#c\u0000")] {
            let issue = invalid_include_pattern(pattern).expect("pattern should be invalid");
            let message = issue.message(pattern, "include", "ignore");
            assert!(!message.contains('\0'), "`{shown}` message has a raw NUL");
            assert!(message.contains(shown), "`{message}` should show `{shown}`");
        }
    }

    #[test]
    fn include_issue_messages_should_name_the_given_lists() {
        for (pattern, expected) in [
            (
                "!docs",
                "--include pattern `!docs` uses `!` negation; use `--ignore` to exclude paths",
            ),
            (
                "# docs",
                "--include pattern `# docs` is a gitignore comment; \
                 escape a literal leading `#` as `\\#`",
            ),
            ("", r#"--include pattern "" is blank"#),
            (" \t\n", r#"--include pattern " \t\n" is blank"#),
        ] {
            let issue = invalid_include_pattern(pattern).expect("pattern should be invalid");
            assert_eq!(issue.message(pattern, "--include", "--ignore"), expected);
        }
    }

    #[test]
    fn pattern_scan_should_stay_linear_for_repeated_class_openers() {
        let openers = "[:".repeat(10_000);

        let unclassed = format!("x[{openers}x]");
        assert!(prepare_pattern(&unclassed).is_ok());

        let unknown = format!("x[{openers}x:]");
        let error = prepare_pattern(&unknown)
            .expect_err("a name ending in `:]` should be an unknown class");
        assert!(error.contains("unknown POSIX character class"));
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
                assert_eq!(error, entry_error(pattern, reason));
            }
        }
    }

    #[test]
    fn path_rules_should_match_posix_classes_without_crossing_separators() {
        let rules = rules(&["item[[:digit:]].txt", "/a[!x]c", "/d[[:punct:]]e"]);

        assert!(rules.is_ignored(Path::new("item7.txt"), false, false));
        assert!(!rules.is_ignored(Path::new("itemx.txt"), false, false));
        assert!(rules.is_ignored(Path::new("abc"), false, false));
        assert!(!rules.is_ignored(Path::new("axc"), false, false));
        assert!(!rules.is_ignored(Path::new("a/c"), false, false));
        assert!(rules.is_ignored(Path::new("d-e"), false, false));
        assert!(!rules.is_ignored(Path::new("d/e"), false, false));
    }

    #[test]
    fn path_rules_should_read_trailing_dash_members_as_git_does() {
        let rules = rules(&["/x[[:digit:]-]", "/y[a-c-]", "/z[A-[:digit:]]"]);

        assert!(rules.is_ignored(Path::new("x5"), false, false));
        assert!(rules.is_ignored(Path::new("x-"), false, false));
        assert!(!rules.is_ignored(Path::new("xa"), false, false));
        assert!(rules.is_ignored(Path::new("yb"), false, false));
        assert!(rules.is_ignored(Path::new("y-"), false, false));
        assert!(!rules.is_ignored(Path::new("yd"), false, false));
        assert!(rules.is_ignored(Path::new("z:]"), false, false));
        assert!(!rules.is_ignored(Path::new("z5]"), false, false));
    }

    #[test]
    fn path_rules_should_match_one_utf8_byte_per_wildcard_or_bracket() {
        let rules = rules(&["/d??", "/b?", "/a[^x]?", "/c[^x]"]);

        assert!(rules.is_ignored(Path::new("dé"), false, false));
        assert!(!rules.is_ignored(Path::new("bé"), false, false));
        assert!(rules.is_ignored(Path::new("aé"), false, false));
        assert!(!rules.is_ignored(Path::new("cé"), false, false));
    }

    #[cfg(unix)]
    #[test]
    fn path_rules_should_match_raw_bytes_of_non_utf8_unix_paths() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        // A lossy conversion would replace each invalid byte with the three
        // bytes of U+FFFD, and neither pattern would match.
        let rules = rules(&["/n?", "/k[!x]?"]);

        assert!(rules.is_ignored(Path::new(OsStr::from_bytes(b"n\xff")), false, false));
        assert!(rules.is_ignored(Path::new(OsStr::from_bytes(b"k\xff\xfe")), false, false));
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
                    rules.is_ignored(Path::new(&path), false, false),
                    members.contains(&byte),
                    "`[:{name}:]` membership of byte {byte:#04x}"
                );
            }
        }
    }

    #[test]
    fn path_rules_should_keep_trailing_tabs_and_ignore_bare_negation() {
        let tab = rules(&["guard\t"]);
        assert!(!tab.is_ignored(Path::new("guard"), false, false));
        assert!(tab.is_ignored(Path::new("guard\t"), false, false));

        let carriage_return = rules(&["guard\r"]);
        assert!(!carriage_return.is_ignored(Path::new("guard"), false, false));
        assert!(carriage_return.is_ignored(Path::new("guard\r"), false, false));

        let space = rules(&["guard "]);
        assert!(space.is_ignored(Path::new("guard"), false, false));

        let bare_negation = rules(&["*.log", "!"]);
        assert!(bare_negation.is_ignored(Path::new("app.log"), false, false));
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

        assert_eq!(error.entry(), "{a,b");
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
    fn viability_should_walk_each_brace_expansion() {
        let rules = include_rules(&["configs/{a,b}/app.toml"]);

        assert!(rules.dir_may_contain_matches(Path::new("configs")));
        assert!(rules.dir_may_contain_matches(Path::new("configs/a")));
        assert!(rules.dir_may_contain_matches(Path::new("configs/b")));
        assert!(!rules.dir_may_contain_matches(Path::new("configs/other")));
        assert!(!rules.dir_may_contain_matches(Path::new("vendor")));
    }

    #[test]
    fn viability_should_read_trimmed_unanchored_patterns() {
        // Without its trailing space, `a7/` is a directory-only pattern that
        // matches at any depth.
        let rules = include_rules(&["a7/ "]);

        assert!(rules.is_included(Path::new("x/a7"), true));
        assert!(rules.dir_may_contain_matches(Path::new("x")));
    }

    #[test]
    fn viability_should_not_split_inside_bracket_expressions() {
        let rules = include_rules(&["/[a/]/mid/deep/file"]);

        assert!(rules.is_included(Path::new("a/mid/deep/file"), false));
        assert!(rules.dir_may_contain_matches(Path::new("a")));
        assert!(rules.dir_may_contain_matches(Path::new("a/mid")));
        assert!(rules.dir_may_contain_matches(Path::new("a/mid/deep")));
        assert!(!rules.dir_may_contain_matches(Path::new("a/other")));
    }

    #[test]
    fn viability_should_split_escaped_slashes_conservatively() {
        let rules = include_rules(&[r"a\/b/c"]);

        assert!(rules.is_included(Path::new("a/b/c"), false));
        assert!(rules.dir_may_contain_matches(Path::new("a")));
        assert!(rules.dir_may_contain_matches(Path::new("a/b")));
    }

    fn prepared_lines(entry: &str) -> Vec<String> {
        prepare_pattern(entry)
            .unwrap_or_else(|error| panic!("`{entry}` should be accepted: {error}"))
            .into_iter()
            .map(|line| line.line)
            .collect()
    }

    #[test]
    fn prepare_pattern_should_pass_entries_without_groups_unchanged() {
        for entry in ["tmp ", "!keep", r"\{a,b\}", "a,b", "[{,}]x", "!!x", r"\!x"] {
            assert_eq!(prepared_lines(entry), [entry]);
        }
        for entry in ["# comment {", "", "   ", "!", "! "] {
            assert!(prepared_lines(entry).is_empty(), "`{entry}` is inert");
        }
    }

    #[test]
    fn prepare_pattern_should_expand_groups_in_order() {
        assert_eq!(prepared_lines("{a,b}{c,d}"), ["ac", "ad", "bc", "bd"]);
        assert_eq!(prepared_lines("!/x/{a,b}/ "), ["!/x/a/", "!/x/b/"]);
        assert_eq!(prepared_lines(r"{a\,b,c}"), [r"a\,b", "c"]);
        assert_eq!(prepared_lines("{[,}]x,y}"), ["[,}]x", "y"]);
    }

    #[test]
    fn brace_groups_should_match_as_their_expansions() {
        let expanded = rules(&["*.{log,tmp}", "/{a,b}/", "x[{,]{c,d}"]);
        assert!(expanded.is_ignored(Path::new("app.log"), false, false));
        assert!(expanded.is_ignored(Path::new("nested/app.tmp"), false, false));
        assert!(!expanded.is_ignored(Path::new("app.txt"), false, false));
        assert!(!expanded.is_ignored(Path::new("app.{log,tmp}"), false, false));
        assert!(expanded.is_ignored(Path::new("a"), true, false));
        assert!(!expanded.is_ignored(Path::new("a"), false, false));
        assert!(!expanded.is_ignored(Path::new("nested/b"), true, false));
        assert!(expanded.is_ignored(Path::new("x{c"), false, false));
        assert!(expanded.is_ignored(Path::new("x,d"), false, false));
        assert!(!expanded.is_ignored(Path::new("xc"), false, false));

        let escaped = rules(&[r"\{a\,b\}"]);
        assert!(escaped.is_ignored(Path::new("{a,b}"), false, false));
        assert!(!escaped.is_ignored(Path::new("a"), false, false));

        let literal_comma = rules(&[r"{a\,b,c}"]);
        assert!(literal_comma.is_ignored(Path::new("a,b"), false, false));
        assert!(literal_comma.is_ignored(Path::new("c"), false, false));
        assert!(!literal_comma.is_ignored(Path::new("a"), false, false));

        let negated = rules(&["*", "!{a,ab}"]);
        assert!(negated.has_negation());
        assert!(!negated.is_ignored(Path::new("a"), false, false));
        assert!(!negated.is_ignored(Path::new("ab"), false, false));
        assert!(negated.is_ignored(Path::new("b"), false, false));
    }

    #[test]
    fn brace_alternatives_should_keep_prefixes_and_trailing_spaces_literal() {
        assert_eq!(prepared_lines("{!a,#b,c  }"), [r"\!a", r"\#b", "c [ ]"]);
        assert_eq!(prepared_lines("!{a ,b}"), ["!a[ ]", "!b"]);
        assert_eq!(prepared_lines("!{!a,b}"), [r"!\!a", "!b"]);

        let literal = rules(&["{!a,#b,c  }"]);
        assert!(!literal.has_negation());
        assert!(literal.is_ignored(Path::new("!a"), false, false));
        assert!(literal.is_ignored(Path::new("#b"), false, false));
        assert!(literal.is_ignored(Path::new("c  "), false, false));
        assert!(!literal.is_ignored(Path::new("a"), false, false));
        assert!(!literal.is_ignored(Path::new("c"), false, false));
        assert!(!literal.is_ignored(Path::new("c "), false, false));

        // The entry's own trailing spaces are trimmed before expansion.
        let trimmed = rules(&["{a,b}  "]);
        assert!(trimmed.is_ignored(Path::new("a"), false, false));
        assert!(!trimmed.is_ignored(Path::new("a  "), false, false));
    }

    /// Returns whether a `\` in `line` directly precedes or follows a `*`.
    fn backslash_touches_star(line: &str) -> bool {
        line.as_bytes()
            .windows(2)
            .any(|pair| matches!(pair, [b'\\', b'*'] | [b'*', b'\\']))
    }

    #[test]
    fn prepared_lines_should_not_put_generated_backslashes_next_to_stars() {
        // Alternatives that supply a trailing space, `!`, or `#` next to a
        // run of `*`. A `\` there would read as a separator on Windows.
        for entry in [
            "/x/**{ ,z}",
            "x/**{  ,z}",
            "!/x/**{ ,z}",
            "**{ ,z}",
            "a**{b ,c}",
            "*{ ,z}",
            "{!,#}**",
            "!{!,#}*",
            "{!a,#b}/**",
            "**/{!a,#b}",
        ] {
            for line in prepared_lines(entry) {
                assert!(
                    !backslash_touches_star(&line),
                    "`{entry}` produced the builder line `{line}`"
                );
            }
        }
    }

    #[test]
    fn brace_alternative_trailing_space_should_not_make_star_runs_recursive() {
        let rules = rules(&["/x/**{ ,z}"]);
        assert!(rules.is_ignored(Path::new("x/keep "), false, false));
        assert!(rules.is_ignored(Path::new("x/z"), false, false));
        assert!(!rules.is_ignored(Path::new("x/dir/ "), false, false));
        assert!(!rules.is_ignored(Path::new("x/dir/z"), false, false));
        assert!(!rules.is_ignored(Path::new("x/keep"), false, false));
    }

    #[test]
    fn brace_groups_should_cap_expansions() {
        let groups = |count: usize| "{a,b}".repeat(count);
        // 2^8 = 256 expansions are accepted; 2^9 = 512 are not.
        assert_eq!(prepared_lines(&groups(8)).len(), 256);
        assert_eq!(
            prepared_lines("{a,b,c,d}{a,b,c,d}{a,b,c,d}{a,b,c,d}").len(),
            256
        );

        let error = PathIgnoreRules::new(Path::new("shared"), &[groups(9)])
            .expect_err("512 expansions should fail");
        assert_eq!(
            error,
            entry_error(&groups(9), "brace groups expand to more than 256 patterns")
        );
        // One group of 257 alternatives is one expansion over the cap.
        let alternatives = |count: usize| {
            let names = (0..count).map(|n| format!("a{n}")).collect::<Vec<_>>();
            format!("{{{}}}", names.join(","))
        };
        assert_eq!(prepared_lines(&alternatives(256)).len(), 256);
        let error = prepare_pattern(&alternatives(257)).expect_err("257 expansions should fail");
        assert!(error.contains("more than 256 patterns"));
        // 256 * 3 = 768 with a trailing three-way group: rejected before
        // materializing.
        let error = prepare_pattern(&format!("{}{{x,y,z}}", groups(8)))
            .expect_err("768 expansions should fail");
        assert!(error.contains("more than 256 patterns"));
    }

    #[test]
    fn path_patterns_should_reject_forms_git_reads_differently() {
        const UNCLOSED: &str = "unclosed brace group; escape a literal `{` as `\\{`";
        const UNMATCHED: &str = "unmatched `}`; escape a literal `}` as `\\}`";
        const NESTED: &str = "nested brace groups are not supported";
        const FEW: &str = "a brace group needs at least two alternatives; escape literal \
                           braces as `\\{` and `\\}`";
        const EMPTY: &str = "empty brace group alternatives are not supported";
        const SLASH: &str = "`/` is not supported inside a brace group";
        const GROUP_RUN: &str = "a run of two or more `*` is not supported inside a brace group";
        const TOUCH: &str =
            "a `*` at the edge of a brace group alternative must not touch a `*` outside the group";
        const RECURSIVE: &str = "a run of `*` that Git reads as matching across directories \
                                 must be exactly `**` as a whole path segment";
        const BACKSLASH_RUN: &str = "a run of two or more `*` next to `\\` is not supported";
        const ESCAPED_SLASH: &str = "a final `/` directly after `\\` is not supported";
        const DOUBLE_SLASH: &str = "a pattern ending in `//` matches nothing; remove the extra `/`";
        const SLASH_ONLY: &str = "a pattern made only of `/` matches nothing";
        let rejected = [
            ("{a,b", UNCLOSED),
            ("x{a,b}{c", UNCLOSED),
            (r"{a,b\}", UNCLOSED),
            ("a}", UNMATCHED),
            ("{a,b}}", UNMATCHED),
            ("{a,{b,c}}", NESTED),
            ("{}", FEW),
            ("{a}", FEW),
            (r"{a\,b}", FEW),
            ("{a,}", EMPTY),
            ("{,a}", EMPTY),
            ("{a,,b}", EMPTY),
            ("{,}", EMPTY),
            ("{a/b,c}", SLASH),
            (r"{a\/b,c}", SLASH),
            ("{[/],c}", SLASH),
            ("{**,a}", GROUP_RUN),
            ("{a,b**c}", GROUP_RUN),
            ("*{*,b}/x", TOUCH),
            ("{a,b*}*", TOUCH),
            ("{a,b*}{*,c}", TOUCH),
            ("x/{a*,b}*", TOUCH),
            ("***/b", RECURSIVE),
            ("x/***/b", RECURSIVE),
            ("/***/b", RECURSIVE),
            ("a**/b", RECURSIVE),
            ("x/a**/b", RECURSIVE),
            ("x/a**", RECURSIVE),
            ("x**/b", RECURSIVE),
            ("x/***", RECURSIVE),
            ("!x/***", RECURSIVE),
            ("x/{a,b}**/c", RECURSIVE),
            (r"**\/b", BACKSLASH_RUN),
            (r"x/**\/b", BACKSLASH_RUN),
            (r"x/**\q", BACKSLASH_RUN),
            (r"\\**/q", BACKSLASH_RUN),
            (r"a**\.log", BACKSLASH_RUN),
            (r"**\ ", BACKSLASH_RUN),
            (r"x7\/", ESCAPED_SLASH),
            (r"!x7\/", ESCAPED_SLASH),
            (r"x\\/", ESCAPED_SLASH),
            (r"\/", ESCAPED_SLASH),
            (r"x7\/  ", ESCAPED_SLASH),
            ("**//", DOUBLE_SLASH),
            ("/**//", DOUBLE_SLASH),
            ("a//", DOUBLE_SLASH),
            ("!a// ", DOUBLE_SLASH),
            ("/", SLASH_ONLY),
            ("//", SLASH_ONLY),
            ("/ ", SLASH_ONLY),
            ("!/", SLASH_ONLY),
            ("!//  ", SLASH_ONLY),
        ];
        for (pattern, reason) in rejected {
            let expected = entry_error(pattern, reason);
            for error in [
                PathIgnoreRules::new(Path::new("shared"), &[String::from(pattern)])
                    .expect_err(&format!("`{pattern}` should fail ignore rules")),
                PathIncludeRules::new(Path::new("shared"), &[String::from(pattern)])
                    .expect_err(&format!("`{pattern}` should fail include rules")),
            ] {
                assert_eq!(error, expected, "`{pattern}`");
            }
        }
    }

    #[test]
    fn path_patterns_should_accept_star_runs_git_reads_the_same_way() {
        for pattern in [
            "**/b",
            "/**/b",
            "x/**/b",
            "x/**",
            "x/**/",
            r"a\/**/b",
            r"\a**/b",
            "**",
            "***",
            "a**",
            "**.log",
            "x/*.log",
            "x/a**b",
            "x/**c",
            "x/a*/**",
            r"x/\***",
            "*{a,b}*",
            "{a*,b}/x",
            "x/{a,b}/**",
        ] {
            assert!(
                prepare_pattern(pattern).is_ok(),
                "`{pattern}` should be accepted"
            );
        }
    }

    #[test]
    fn path_patterns_should_match_accepted_star_runs_as_git_does() {
        let rules = rules(&["x/**/b", "**.log", "/y/a**b"]);
        assert!(rules.is_ignored(Path::new("x/b"), false, false));
        assert!(rules.is_ignored(Path::new("x/a/c/b"), false, false));
        assert!(rules.is_ignored(Path::new("nested/app.log"), false, false));
        assert!(rules.is_ignored(Path::new("y/ab"), false, false));
        assert!(rules.is_ignored(Path::new("y/aXb"), false, false));
        assert!(!rules.is_ignored(Path::new("y/a/b"), false, false));
    }

    #[test]
    fn path_rules_should_name_an_invalid_entry_in_the_middle_of_a_list() {
        for (entry, reason) in [
            (
                "{a,b",
                "unclosed brace group; escape a literal `{` as `\\{`",
            ),
            ("x[z-a]", "invalid range; 'z' > 'a'"),
        ] {
            let patterns = ["tmp", entry, "*.log"].map(String::from);
            for error in [
                PathIgnoreRules::new(Path::new("shared"), &patterns)
                    .expect_err(&format!("`{entry}` should fail ignore rules")),
                PathIncludeRules::new(Path::new("shared"), &patterns)
                    .expect_err(&format!("`{entry}` should fail include rules")),
            ] {
                assert_eq!(error, entry_error(entry, reason));
            }
        }
    }

    #[test]
    fn path_rules_should_name_the_first_invalid_entry_in_list_order() {
        // `x[z-a]` fails in the glob compiler; `***/b` and `{a,b` fail in the
        // pattern scanner. Whichever comes first in the list is named.
        for (first, second) in [
            ("x[z-a]", "***/b"),
            ("***/b", "x[z-a]"),
            ("x[z-a]", "{a,b"),
            ("{a,b", "x[z-a]"),
        ] {
            let patterns = ["tmp", first, second].map(String::from);
            for error in [
                PathIgnoreRules::new(Path::new("shared"), &patterns)
                    .expect_err("ignore rules should fail"),
                PathIncludeRules::new(Path::new("shared"), &patterns)
                    .expect_err("include rules should fail"),
            ] {
                assert_eq!(
                    error.entry(),
                    first,
                    "`{first}` precedes `{second}` and should be named"
                );
                assert!(matches!(
                    error.kind(),
                    PatternListErrorKind::InvalidEntry(_)
                ));
            }
        }
    }

    /// Asserts that `error` reports a list build failure at the first entry
    /// of `entries` whose addition makes the list fail to compile.
    fn assert_first_failing_entry(error: &PatternListError, entries: &[String]) {
        let root = Path::new("shared");
        let PatternListErrorKind::BuildFailed(detail) = error.kind() else {
            panic!("expected a list build failure, got {error:?}");
        };
        assert_eq!(
            error.kind().to_string(),
            format!("the pattern list fails to compile at this entry: {detail}")
        );
        let failing = entries
            .iter()
            .position(|entry| entry == error.entry())
            .expect("the error should name an entry of the list")
            + 1;
        assert!(
            failing < entries.len(),
            "the error should name the first failing entry, not the last"
        );
        assert!(PathIgnoreRules::new(root, &entries[..failing - 1]).is_ok());
        assert!(PathIgnoreRules::new(root, &entries[..failing]).is_err());
        assert!(PathIgnoreRules::new(root, &entries[failing - 1..failing]).is_ok());
    }

    #[test]
    fn path_ignore_rules_should_name_the_entry_where_the_list_fails_to_compile() {
        let entries = oversized_pattern_entries(30);
        let error = PathIgnoreRules::new(Path::new("shared"), &entries)
            .expect_err("oversized ignore list should fail");

        assert_first_failing_entry(&error, &entries);
    }

    #[test]
    fn path_include_rules_should_name_the_entry_where_the_list_fails_to_compile() {
        let entries = oversized_pattern_entries(30);
        let error = PathIncludeRules::new(Path::new("shared"), &entries)
            .expect_err("oversized include list should fail");

        assert_first_failing_entry(&error, &entries);
    }

    #[test]
    fn path_rules_should_name_a_single_entry_too_large_to_compile() {
        // 256 brace expansions of a long wildcard run pass the scanner and the
        // per-line parse, but together exceed the compiler's size limit.
        let entry = format!("x/{}{}", "*?a".repeat(200), "{a,b}".repeat(8));
        let patterns = ["tmp".to_owned(), entry.clone()];
        for error in [
            PathIgnoreRules::new(Path::new("shared"), &patterns)
                .expect_err("oversized entry should fail ignore rules"),
            PathIncludeRules::new(Path::new("shared"), &patterns)
                .expect_err("oversized entry should fail include rules"),
        ] {
            assert_eq!(error.entry(), entry);
            let PatternListErrorKind::BuildFailed(detail) = error.kind() else {
                panic!("expected a list build failure, got {error:?}");
            };
            assert_eq!(
                error.kind().to_string(),
                format!("the pattern list fails to compile at this entry: {detail}")
            );
        }
        assert!(PathIgnoreRules::new(Path::new("shared"), &[entry]).is_err());
    }

    #[test]
    fn path_rules_should_name_the_entry_in_compiler_errors() {
        for (entry, reason) in [
            ("{x[z-a],b}", "invalid range; 'z' > 'a'"),
            ("x[z-a]  ", "invalid range; 'z' > 'a'"),
        ] {
            let error = PathIgnoreRules::new(Path::new("shared"), &[String::from(entry)])
                .expect_err("compiler errors should fail");
            assert_eq!(error, entry_error(entry, reason));
        }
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
