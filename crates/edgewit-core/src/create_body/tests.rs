//! The create body: `settings` in its three accepted forms, `mappings`, and each refusal.

use rstest::rstest;

use super::CreateBody;
use crate::{error::ErrorKind, mapping::Mappings, settings::IndexSettings};

fn parsed(body: &str) -> IndexSettings {
    parsed_body(body).settings
}

fn parsed_body(body: &str) -> CreateBody {
    CreateBody::parse(body.as_bytes()).expect("accepted body")
}

#[rstest]
#[case::empty("")]
#[case::empty_object("{}")]
#[case::empty_aliases(r#"{"aliases":{}}"#)]
#[case::empty_mappings(r#"{"mappings":{}}"#)]
fn defaults(#[case] body: &str) {
    assert_eq!(parsed_body(body), CreateBody::default());
}

#[test]
fn mappings_are_parsed() {
    let body = r#"{"mappings":{"properties":{"lvl":{"type":"keyword"}}}}"#;
    let expected = Mappings::parse(&serde_json::json!({"properties":{"lvl":{"type":"keyword"}}}));
    assert_eq!(Ok(parsed_body(body).mappings), expected);
}

/// OpenSearch wraps the mapper's message; the message itself is the root cause.
#[test]
fn mapping_error_is_wrapped() {
    let body = r#"{"mappings":{"properties":{"f":{"type":"nope"}}}}"#;
    let err = CreateBody::parse(body.as_bytes()).expect_err("refused body");
    assert_eq!(err.kind, ErrorKind::MapperParsingException);
    let cause = "No handler for type [nope] declared on field [f]";
    assert_eq!(
        err.reason,
        format!("Failed to parse mapping [_doc]: {cause}")
    );
    assert_eq!(err.root_cause.as_deref(), Some(cause));
}

#[rstest]
#[case::plain(r#"{"settings":{"number_of_shards":1,"number_of_replicas":0}}"#)]
#[case::nested(r#"{"settings":{"index":{"number_of_shards":"1","number_of_replicas":"0"}}}"#)]
#[case::prefixed(r#"{"settings":{"index.number_of_replicas":0}}"#)]
fn replicas_in_each_form(#[case] body: &str) {
    assert_eq!(parsed(body).number_of_replicas, 0);
}

#[rstest]
#[case::default("{}", 1, 1)]
#[case::many(r#"{"settings":{"number_of_shards":3,"number_of_replicas":2}}"#, 3, 2)]
#[case::most(r#"{"settings":{"index.number_of_shards":"1024"}}"#, 1024, 1)]
fn shards_and_replicas(#[case] body: &str, #[case] shards: u32, #[case] replicas: u32) {
    let settings = parsed(body);
    assert_eq!(
        (settings.number_of_shards, settings.number_of_replicas),
        (shards, replicas)
    );
}

#[test]
fn refresh_interval_is_stored() {
    let settings = parsed(r#"{"settings":{"index.refresh_interval":"5s"}}"#);
    assert_eq!(settings.refresh_interval.as_deref(), Some("5s"));
}

#[rstest]
#[case::invalid_json("{not json", ErrorKind::ParseException, "")]
#[case::not_an_object("[]", ErrorKind::ParseException, "")]
#[case::unknown_key(
    r#"{"foo":{}}"#,
    ErrorKind::ParseException,
    "unknown key [foo] for create index"
)]
#[case::unknown_setting(
    r#"{"settings":{"foo":1}}"#,
    ErrorKind::SettingsException,
    "unknown setting [index.foo]"
)]
#[case::zero_shards(
    r#"{"settings":{"number_of_shards":0}}"#,
    ErrorKind::IllegalArgumentException,
    "Failed to parse value [0] for setting [index.number_of_shards] must be >= 1"
)]
#[case::too_many_shards(
    r#"{"settings":{"number_of_shards":1025}}"#,
    ErrorKind::IllegalArgumentException,
    "Failed to parse value [1025] for setting [index.number_of_shards] must be <= 1024"
)]
#[case::non_numeric_replicas(
    r#"{"settings":{"number_of_replicas":"x"}}"#,
    ErrorKind::IllegalArgumentException,
    "Failed to parse value [x] for setting [index.number_of_replicas]"
)]
#[case::alias_routing(
    r#"{"aliases":{"a":{"routing":"1"}}}"#,
    ErrorKind::IllegalArgumentException,
    "alias setting [routing] is not supported by Edgewit"
)]
#[case::alias_name(
    r#"{"aliases":{"_a":{}}}"#,
    ErrorKind::InvalidAliasNameException,
    "Invalid alias name [_a]: must not start with '_', '-', or '+'"
)]
fn refused(#[case] body: &str, #[case] kind: ErrorKind, #[case] reason_prefix: &str) {
    let err = CreateBody::parse(body.as_bytes()).expect_err("refused body");
    assert_eq!(err.kind, kind, "{body}: {}", err.reason);
    assert!(
        err.reason.starts_with(reason_prefix),
        "{body}: {}",
        err.reason
    );
}

/// An illegal argument under the mapping is a plain Java exception, so the wrapper is the root cause.
#[test]
fn illegal_mapping_argument_is_the_wrapped_root_cause() {
    let body = r#"{"mappings":{"properties":{"f":{"type":"text","analyzer":"nope"}}}}"#;
    let err = CreateBody::parse(body.as_bytes()).expect_err("refused body");
    let reason =
        "Failed to parse mapping [_doc]: analyzer [nope] has not been configured in mappings";
    assert_eq!(err.kind, ErrorKind::MapperParsingException);
    assert_eq!(err.reason, reason);
    assert_eq!(err.root_cause, None);
}

#[test]
fn retention_needs_its_timestamp_field_in_the_same_body() {
    let body = r#"{"settings":{"index.data.retention":"7"},"mappings":{"properties":{"@timestamp":{"type":"date"}}}}"#;
    assert_eq!(parsed(body).retention_days, Some(7));
    let body = r#"{"settings":{"index.data.retention":"7"},"mappings":{"properties":{"t":{"type":"date"}}}}"#;
    let err = CreateBody::parse(body.as_bytes()).expect_err("refused body");
    assert_eq!(err.kind, ErrorKind::IllegalArgumentException);
}

#[rstest::rstest]
#[case::strict(r#"{"mappings": {"dynamic": "strict"}}"#, true)]
#[case::boolean(r#"{"mappings": {"dynamic": false, "properties": {}}}"#, true)]
#[case::no_dynamic(r#"{"mappings": {"properties": {"a": {"type": "long"}}}}"#, false)]
#[case::nested_dynamic_only(
    r#"{"mappings": {"properties": {"o": {"type": "object", "dynamic": true}}}}"#,
    false
)]
#[case::empty_body("", false)]
fn a_body_names_dynamic_only_at_the_mappings_root(#[case] body: &str, #[case] names: bool) {
    assert_eq!(super::names_dynamic(body.as_bytes()), names);
}
