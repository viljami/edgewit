use rstest::rstest;

use super::*;
use crate::{error::ErrorKind, json_tree};

fn parsed(name: &str, text: &str) -> Result<(AggKind, Source), IndexError> {
    body(name, "x", &json_tree::parse(text).unwrap())
}

#[rstest]
#[case::unknown_field("avg", r#"{"field": "n", "x": 1}"#, "[1:16] [avg] unknown field [x]")]
#[case::zero_interval(
    "histogram",
    r#"{"field": "n", "interval": 0}"#,
    "[1:28] [histogram] failed to parse field [interval]"
)]
#[case::odd_calendar(
    "date_histogram",
    r#"{"field": "at", "calendar_interval": "3d"}"#,
    "[1:38] [date_histogram] failed to parse field [calendar_interval]"
)]
#[case::months_are_not_fixed(
    "date_histogram",
    r#"{"field": "at", "fixed_interval": "1M"}"#,
    "[1:35] [date_histogram] failed to parse field [fixed_interval]"
)]
#[case::empty_terms(
    "terms",
    r#"{"field": "k", "size": 0}"#,
    "[1:24] [terms] failed to parse field [size]"
)]
fn invalid_parameters_name_their_place(
    #[case] name: &str,
    #[case] text: &str,
    #[case] reason: &str,
) {
    let error = parsed(name, text).unwrap_err();
    assert_eq!(
        (error.kind, error.reason.as_str()),
        (ErrorKind::XContentParseException, reason)
    );
}

#[test]
fn a_field_is_required() {
    let error = parsed("avg", "{}").unwrap_err();
    assert_eq!(
        error.reason,
        "Required one of fields [field, script], but none were specified. "
    );
}

#[test]
fn percents_stay_within_a_hundred() {
    let error = parsed("percentiles", r#"{"field": "n", "percents": [101]}"#).unwrap_err();
    assert_eq!(
        error.reason,
        "Failed to build [percentiles] after last required field arrived"
    );
}
