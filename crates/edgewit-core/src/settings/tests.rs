//! The create body's `settings` and `aliases` (T-52): the three accepted forms and each refusal.

use rstest::rstest;

use super::IndexSettings;
use crate::error::ErrorKind;

fn parsed(body: &str) -> IndexSettings {
    IndexSettings::from_create_body(body.as_bytes()).expect("accepted body")
}

#[rstest]
#[case::empty("")]
#[case::empty_object("{}")]
#[case::empty_aliases(r#"{"aliases":{}}"#)]
fn defaults(#[case] body: &str) {
    assert_eq!(parsed(body), IndexSettings::default());
}

#[rstest]
#[case::plain(r#"{"settings":{"number_of_shards":1,"number_of_replicas":0}}"#)]
#[case::nested(r#"{"settings":{"index":{"number_of_shards":"1","number_of_replicas":"0"}}}"#)]
#[case::prefixed(r#"{"settings":{"index.number_of_replicas":0}}"#)]
fn replicas_in_each_form(#[case] body: &str) {
    assert_eq!(parsed(body).number_of_replicas, 0);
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
#[case::mappings_until_t053(
    r#"{"mappings":{}}"#,
    ErrorKind::ParseException,
    "unknown key [mappings]"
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
#[case::two_shards(
    r#"{"settings":{"number_of_shards":2}}"#,
    ErrorKind::IllegalArgumentException,
    "Edgewit supports exactly one shard per index"
)]
#[case::two_replicas(
    r#"{"settings":{"number_of_replicas":"2"}}"#,
    ErrorKind::IllegalArgumentException,
    "Edgewit supports [index.number_of_replicas] 0 or 1, got [2]"
)]
#[case::non_numeric_replicas(
    r#"{"settings":{"number_of_replicas":"x"}}"#,
    ErrorKind::IllegalArgumentException,
    "Failed to parse value [x] for setting [index.number_of_replicas]"
)]
#[case::aliases(
    r#"{"aliases":{"a":{}}}"#,
    ErrorKind::IllegalArgumentException,
    "aliases are not supported by Edgewit"
)]
fn refused(#[case] body: &str, #[case] kind: ErrorKind, #[case] reason_prefix: &str) {
    let err = IndexSettings::from_create_body(body.as_bytes()).expect_err("refused body");
    assert_eq!(err.kind, kind, "{body}: {}", err.reason);
    assert!(
        err.reason.starts_with(reason_prefix),
        "{body}: {}",
        err.reason
    );
}
