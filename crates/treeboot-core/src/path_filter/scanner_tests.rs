//! Checks the pattern scanners on every short text, valid pattern or not.
//!
//! `git_parity.rs` compares the patterns treeboot accepts with Git. These tests
//! cover the texts it rejects as well: no scanner may panic, and each keeps its
//! own rules.

use super::{
    BodySegment, check_expansion, scan_bracket_expression, scan_pattern_body, split_path_segments,
    trim_trailing_unescaped_spaces,
};
use crate::test_support::sequences;

const CHARACTERS: [&str; 14] = [
    "[", "]", "{", "}", ",", "*", r"\", "/", ":", "-", "!", " ", "a", "é",
];
/// Starting texts that put a scanner past or inside a construct too long for
/// the characters after them to form.
const PREFIXES: [&str; 5] = ["", "{a,", "{a,b}", "[[:", "[[:alpha:]"];

fn assert_holds(check: impl Fn(&str) -> bool) {
    let suffixes = sequences(&CHARACTERS, 4);
    let failures: Vec<_> = PREFIXES
        .iter()
        .flat_map(|prefix| {
            suffixes
                .iter()
                .map(move |suffix| format!("{prefix}{suffix}"))
        })
        .filter(|text| !check(text))
        .collect();

    assert!(
        failures.is_empty(),
        "{} failures, first: {:#?}",
        failures.len(),
        &failures[..failures.len().min(20)]
    );
}

#[test]
fn trimming_should_remove_exactly_the_unescaped_trailing_spaces() {
    assert_holds(|text| {
        let trimmed = trim_trailing_unescaped_spaces(text);
        let removed = &text[trimmed.len()..];
        let kept_space_is_escaped = trimmed.strip_suffix(' ').is_none_or(|before| {
            let backslashes = before.len() - before.trim_end_matches('\\').len();
            backslashes % 2 == 1
        });

        removed.bytes().all(|byte| byte == b' ') && kept_space_is_escaped
    });
}

#[test]
fn split_segments_should_rebuild_the_pattern() {
    assert_holds(|text| split_path_segments(text).join("/") == text);
}

#[test]
fn bracket_scan_should_end_just_past_a_closing_bracket() {
    assert_holds(|text| {
        (0..=text.len()).all(|start| {
            scan_bracket_expression(text, start)
                .map_or(true, |end| end > start && text.as_bytes()[end - 1] == b']')
        })
    });
}

#[test]
fn body_segments_should_rebuild_the_pattern() {
    assert_holds(|text| {
        let Ok(segments) = scan_pattern_body(text) else {
            return true;
        };
        let rebuilt: String = segments
            .iter()
            .map(|segment| match segment {
                BodySegment::Literal(text) => (*text).to_owned(),
                BodySegment::Group(alternatives) => format!("{{{}}}", alternatives.join(",")),
            })
            .collect();

        rebuilt == text
    });
}

#[test]
fn expansion_check_should_not_panic() {
    assert_holds(|text| {
        let _ = check_expansion(text);
        true
    });
}
