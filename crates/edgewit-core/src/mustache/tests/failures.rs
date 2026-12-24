//! Templates that OpenSearch 3.10.1 refuses, with its reasons, and those that only Edgewit stops.

use rstest::rstest;
use serde_json::json;

use super::{super::*, model, rendered};
use crate::error::ErrorKind;

const REFUSED: &[(&str, &str)] = &[
    (
        "{{#toJson}}{{/toJson}}",
        "Mustache function [toJson] must contain one and only one identifier",
    ),
    (
        "{{#toJson}}l{{n}}{{/toJson}}",
        "Mustache function [toJson] must contain one and only one identifier",
    ),
    (
        "{{#join delimiter='||'}}l{{/join}}",
        "Mismatched start/end tags: join delimiter='||' != join in query-template:1 @[query-template:1]",
    ),
    (
        "{{>part}}",
        "Partial templates are not supported in OpenSearch Mustache scripts: [part]",
    ),
    (
        "{{<p}}x{{/p}}",
        "Partial templates are not supported in OpenSearch Mustache scripts: [p]",
    ),
    ("{{", "Empty mustache @[query-template:1]"),
    ("{{n", "Improperly closed variable @[query-template:1]"),
    (
        "{{{n}}",
        "Improperly closed variable: n in query-template:1@6 @[query-template:1]",
    ),
    ("{{}}", "Empty mustache @[query-template:1]"),
    ("{{#n}}", "Failed to close 'n' tag @[query-template:1]"),
    (
        "{{/n}}",
        "Mismatched start/end tags: null != n in query-template:1 @[query-template:1]",
    ),
    (
        "{{#n}}{{/t}}",
        "Mismatched start/end tags: n != t in query-template:1 @[query-template:1]",
    ),
    (
        "{{#n}}{{#t}}{{/n}}{{/t}}",
        "Mismatched start/end tags: t != n in query-template:1 @[query-template:1]",
    ),
    (
        "{{ # t }}y{{/t}}",
        "Mismatched start/end tags: null != t in query-template:1 @[query-template:1]",
    ),
    (
        "{{#n}}{{>p}}",
        "Failed to close 'n' tag @[query-template:1]",
    ),
    (
        "{{>a}}{{>b}}",
        "Partial templates are not supported in OpenSearch Mustache scripts: [a]",
    ),
    ("{{#t", "Failed to close 't' tag @[query-template:1]"),
    (
        "{{=a}}",
        "Invalid delimiter string: a}} @[query-template:1]",
    ),
    (
        "{{=a b c=}}",
        "Invalid delimiter string: a b c @[query-template:1]",
    ),
    (
        "{{{",
        "Improperly closed variable:  in query-template:1@3 @[query-template:1]",
    ),
    (
        "{{{n",
        "Improperly closed variable: n in query-template:1@4 @[query-template:1]",
    ),
    (
        "{{{n}",
        "Improperly closed variable: n} in query-template:1@4 @[query-template:1]",
    ),
    (
        "{{/",
        "Mismatched start/end tags: null !=  in query-template:1 @[query-template:1]",
    ),
    (
        "{{#t}}{{/",
        "Mismatched start/end tags: t !=  in query-template:1 @[query-template:1]",
    ),
    (
        "{{#toJson}}n{{/tojson}}",
        "Mismatched start/end tags: toJson != tojson in query-template:1 @[query-template:1]",
    ),
    (
        "{{{n}}x",
        "Improperly closed variable: n in query-template:1@6 @[query-template:1]",
    ),
];

#[test]
fn a_template_that_does_not_parse_is_refused_as_in_opensearch() {
    let wrong: Vec<_> = REFUSED
        .iter()
        .map(|&(source, expected)| (source, rendered(source), expected))
        .filter(|(source, found, expected)| {
            found.as_ref().err() != Some(&refused(source, (*expected).to_owned()))
        })
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The reasons of an error and those that caused it.
fn reasons(error: &IndexError) -> Vec<(ErrorKind, &str)> {
    let cause = error
        .detail
        .as_ref()
        .and_then(|detail| detail.caused_by.as_ref());
    let mut all = vec![(error.kind, error.reason.as_str())];
    all.extend(cause.into_iter().flat_map(reasons));
    all
}

#[rstest]
#[case::after_the_end(
    "{{n}}\n{{l.9}}",
    "Failed to get value for l.9",
    2,
    ErrorKind::IndexOutOfBoundsException,
    "9"
)]
#[case::within_it(
    "{{l.7.x}}",
    "Failed to get value for l.7.x",
    1,
    ErrorKind::IndexOutOfBoundsException,
    "7"
)]
#[case::below_zero(
    "{{l.-1}}",
    "Failed to get value for l.-1",
    1,
    ErrorKind::IllegalArgumentException,
    "position >= 0"
)]
fn a_position_that_a_list_does_not_have_fails(
    #[case] source: &str,
    #[case] reason: &str,
    #[case] line: u32,
    #[case] kind: ErrorKind,
    #[case] cause: &str,
) {
    let error = rendered(source).unwrap_err();
    assert_eq!(
        reasons(&error),
        [
            (ErrorKind::MustacheException, at_line(reason, line).as_str()),
            (ErrorKind::MustacheException, at_line(cause, line).as_str()),
            (kind, cause),
        ]
    );
}

#[test]
fn a_section_over_a_position_that_a_list_does_not_have_fails() {
    let error = rendered("{{#l.9}}x{{/l.9}}").unwrap_err();
    assert_eq!(
        reasons(&error),
        [
            (ErrorKind::MustacheException, "9 @[query-template:1]"),
            (ErrorKind::IndexOutOfBoundsException, "9"),
        ]
    );
}

#[test]
fn join_fails_on_null() {
    let error = rendered("{{#join}}nl{{/join}}").unwrap_err();
    assert_eq!(
        reasons(&error),
        [
            (
                ErrorKind::MustacheException,
                "Function failure @[query-template:1]"
            ),
            (
                ErrorKind::NullPointerException,
                "Cannot invoke \"Object.toString()\" because \"object\" is null"
            ),
        ]
    );
}

#[rstest]
#[case::plain(Escape::Plain, "a \"q\" \n é</")]
#[case::form(Escape::Url, "a+%22q%22+%0A+%C3%A9%3C%2F")]
fn values_are_escaped_as_asked(#[case] escape: Escape, #[case] expected: &str) {
    let template = Template::parse("{{s}}", escape).unwrap();
    assert_eq!(template.render(&model(), Limits::SEARCH).unwrap(), expected);
}

#[rstest]
#[case::all_its_parts("{{#l}}a{{/l}}", 5, 9, None)]
#[case::one_part_more(
    "{{#l}}a{{/l}}",
    4,
    9,
    Some("the template writes more than 4 parts or 9 bytes")
)]
#[case::parts_that_write_nothing(
    "{{#l}}{{no}}{{/l}}",
    4,
    9,
    Some("the template writes more than 4 parts or 9 bytes")
)]
#[case::all_its_bytes("{{#l}}a{{/l}}", 9, 4, None)]
#[case::one_byte_more(
    "{{#l}}a{{/l}}",
    9,
    3,
    Some("the template writes more than 9 parts or 3 bytes")
)]
#[case::a_value(
    "{{s}}",
    9,
    3,
    Some("the template writes more than 9 parts or 3 bytes")
)]
#[case::a_list(
    "{{#join}}l{{/join}}",
    9,
    6,
    Some("the template writes more than 9 parts or 6 bytes")
)]
#[case::json(
    "{{#toJson}}l{{/toJson}}",
    9,
    8,
    Some("the template writes more than 9 parts or 8 bytes")
)]
#[case::encoded(
    "{{#url}}éé{{/url}}",
    9,
    11,
    Some("the template writes more than 9 parts or 11 bytes")
)]
fn a_template_that_writes_too_much_is_stopped(
    #[case] source: &str,
    #[case] parts: u32,
    #[case] bytes: usize,
    #[case] expected: Option<&str>,
) {
    let model = json!({"l": [1, 2, 3, 4], "s": "text"});
    let template = Template::parse(source, Escape::Json).unwrap();
    let refused = template.render(&model, Limits { parts, bytes }).err();
    assert_eq!(refused.map(|error| error.reason).as_deref(), expected);
}

#[rstest]
#[case::deep(100, true)]
#[case::too_deep(101, false)]
fn sections_stand_in_each_other_up_to_a_limit(#[case] depth: usize, #[case] is_parsed: bool) {
    let source = "{{#n}}".repeat(depth) + "{{/n}}".repeat(depth).as_str();
    assert_eq!(Template::parse(&source, Escape::Json).is_ok(), is_parsed);
}

/// Every tag looks for the ends of its line, which must not take longer the longer the line is.
#[test]
fn a_long_line_of_tags_is_read_at_once() {
    let source = "{{#a}}{{/a}}".repeat(100_000);
    let start = std::time::Instant::now();
    assert!(Template::parse(&source, Escape::Json).is_ok());
    assert!(start.elapsed().as_secs() < 5);
}
