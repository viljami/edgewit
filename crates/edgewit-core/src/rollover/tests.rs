use rstest::rstest;

use super::{Condition, next_name, parse};
use crate::error::ErrorKind;

#[rstest]
#[case::padded("logs-000001", "logs-000002")]
#[case::short("logs-9", "logs-000010")]
#[case::long("logs-1234567", "logs-1234568")]
#[case::dashes("a-b-000041", "a-b-000042")]
fn rollover_names_count_up(#[case] old: &str, #[case] next: &str) {
    assert_eq!(next_name(old).unwrap(), next);
}

#[rstest]
#[case::no_dash("logs")]
#[case::no_number("logs-")]
#[case::letters("logs-1a")]
fn rollover_needs_a_trailing_number(#[case] old: &str) {
    let err = next_name(old).unwrap_err();
    assert_eq!(
        err.reason,
        format!("index name [{old}] does not match pattern '^.*-\\d+$'")
    );
}

#[test]
fn conditions_parse_with_their_labels() {
    let request =
        parse(br#"{"conditions":{"max_age":"7d","max_docs":10,"max_size":"1GB"}}"#).unwrap();
    let labels: Vec<String> = request.conditions.iter().map(Condition::label).collect();
    assert_eq!(
        labels,
        ["[max_age: 7d]", "[max_docs: 10]", "[max_size: 1gb]"]
    );
}

#[test]
fn unknown_conditions_are_refused() {
    let err = parse(br#"{"conditions":{"min_docs":1}}"#).unwrap_err();
    assert_eq!(err.kind, ErrorKind::XContentParseException);
    assert_eq!(
        err.reason,
        "[1:27] [rollover] failed to parse field [conditions]"
    );
}
