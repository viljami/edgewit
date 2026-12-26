use rstest::rstest;
use serde_json::{Value, json};

use crate::{error::told::told, settings::IndexSettings};

fn refusal(settings: &Value) -> String {
    IndexSettings::parse(settings).map_or_else(|err| told(&err), |_| String::new())
}

/// Settings, values and what OpenSearch 3.10.1 says to them: nothing, or the error with its causes. The compat tests ask
/// OpenSearch the same.
#[rstest]
#[case::storage(include_str!("tests/values.json"))]
#[case::slow_logs(include_str!("../slow_logs/tests/values.json"))]
fn values_are_checked_as_in_opensearch(#[case] values: &str) {
    let values: Vec<[String; 3]> = serde_json::from_str(values).unwrap();
    assert!(!values.is_empty());
    for [key, value, expected] in &values {
        assert_eq!(refusal(&json!({key: value})), *expected, "{key}: {value}");
    }
}

/// What OpenSearch refuses only when it makes the index.
#[rstest]
#[case::append_only(
    "index.bulk.adaptive_shard_selection.enabled",
    "true",
    "bulk adaptive shard selection is enabled, which is not supported. Please disable bulk adaptive shard selection or \
     set index to append-only index."
)]
#[case::no_store("index.store.type", "", "Unknown store type []")]
fn refused_at_creation(#[case] key: &str, #[case] value: &str, #[case] reason: &str) {
    let refused = refusal(&json!({key: value}));
    assert_eq!(refused, format!("illegal_argument_exception {reason}"));
}
