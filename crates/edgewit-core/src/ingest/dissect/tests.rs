//! Dissect patterns read and applied as OpenSearch 3.10.1 does.

use rstest::rstest;

use super::Dissect;
use crate::error::ErrorKind;

fn dissect(pattern: &str, separator: &str, input: &str) -> Result<Vec<(String, String)>, String> {
    let parsed = Dissect::new(pattern, separator).map_err(|error| error.reason)?;
    let mut fields = parsed.parse(input).map_err(|error| error.reason)?;
    fields.sort();
    Ok(fields)
}

fn fields(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    let mut fields: Vec<(String, String)> = pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect();
    fields.sort();
    fields
}

#[rstest]
#[case("%{a} %{b} %{c}", "", "1 2 3 4", &[("a", "1"), ("b", "2"), ("c", "3 4")])]
#[case("%{a} %{} %{->c}x", "", "1 2 3   x", &[("a", "1"), ("->c", "3   ")])]
#[case("%{+a} %{+a/2} %{+a/1}", "-", "x y z", &[("a", "x-z-y")])]
#[case("%{+a/2} %{+a/1} %{+a}", "", "x y z", &[("a", "zyx")])]
#[case("%{a} %{+a} %{?b}", "", "x y z", &[("a", "xy")])]
#[case("%{*k} %{&k}", "", "key val", &[("key", "val")])]
#[case("%{?skip} %{a.b}", "", "s t", &[("a.b", "t")])]
#[case("%{a} %{a}", "", "x y", &[("a", "y")])]
#[case("%{a}-%{b}", "", "x-", &[("a", "x"), ("b", "")])]
#[case("%{a->} %{b}", "", "x    y", &[("a", "x"), ("b", "y")])]
#[case("%{a} %{b}", "", "x    y", &[("a", "x"), ("b", "")])]
#[case("%{a} %{b} %{c}", "", "x  y", &[("a", "x"), ("b", ""), ("c", "y")])]
#[case("%{a},%{b},%{c},%{d}", "", "a,,,d", &[("a", "a"), ("b", ""), ("c", ""), ("d", "d")])]
#[case("[%{a}] %{b}", "", "[x] y", &[("a", "x"), ("b", "y")])]
#[case("%{a}é%{b}", "", "xéy", &[("a", "x"), ("b", "y")])]
fn patterns_dissect_as_opensearch_does(
    #[case] pattern: &str,
    #[case] separator: &str,
    #[case] input: &str,
    #[case] expected: &[(&str, &str)],
) {
    assert_eq!(dissect(pattern, separator, input), Ok(fields(expected)));
}

#[rstest]
#[case("[%{a}] %{b}", "nope")]
#[case("%{a}", "")]
#[case("%{a}%{b}", "xy")]
#[case("%{a} %{b}", "x")]
fn input_that_does_not_fit_fails(#[case] pattern: &str, #[case] input: &str) {
    let error = Dissect::new(pattern, "").unwrap().parse(input).unwrap_err();
    assert_eq!(error.kind, ErrorKind::FindMatch);
    assert_eq!(
        error.reason,
        format!("Unable to find match for dissect pattern: {pattern} against source: {input}")
    );
}

#[rstest]
#[case(
    "nokeys",
    "PatternParse: Unable to parse pattern: nokeys Reason: Unable to find any keys or delimiters."
)]
#[case(
    "%{a",
    "PatternParse: Unable to parse pattern: %{a Reason: Unable to find any keys or delimiters."
)]
#[case(
    "%{*a} %{&b}",
    "PatternParse: Unable to parse pattern: %{*a} %{&b} Reason: Found invalid key/reference associations: 'a' Please ensure each '*<key>' is matched with a matching '&<key>"
)]
#[case(
    "%{a/1}",
    "KeyParse: Unable to parse key: a/1 Reason: The key name could be determined"
)]
#[case(
    "%{+a/x} %{b}",
    "KeyParse: Unable to parse key: +a/x Reason: The key name could be determined"
)]
#[case(
    "%{?a+}",
    "KeyParse: Unable to parse key: ?a+ Reason: multiple modifiers are not allowed."
)]
fn patterns_that_do_not_parse_are_refused(#[case] pattern: &str, #[case] reason: &str) {
    let error = Dissect::new(pattern, "").unwrap_err();
    assert_eq!(error.kind, ErrorKind::Exception);
    assert_eq!(
        error.reason,
        format!("org.opensearch.dissect.DissectException${reason}")
    );
    let caused_by = error.detail.and_then(|detail| detail.caused_by).unwrap();
    assert_eq!(
        Some(caused_by.reason.as_str()),
        reason.split_once(": ").map(|(_, rest)| rest)
    );
}
