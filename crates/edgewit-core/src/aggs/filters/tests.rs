use super::{Filters, parse};
use crate::{aggs::request::AggKind, json_tree};

fn filters(body: &str) -> Filters {
    match parse("by_level", &json_tree::parse(body).unwrap()).unwrap() {
        AggKind::Filters(filters) => filters,
        other => panic!("not filters: {other:?}"),
    }
}

#[test]
fn named_filters_sort_by_key() {
    let parsed = filters(r#"{"filters":{"warn":{"match_all":{}},"error":{"match_all":{}}}}"#);
    let keys: Vec<&str> = parsed.filters.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(keys, ["error", "warn"]);
    assert!(parsed.keyed);
    assert_eq!(parsed.other, None);
}

#[test]
fn anonymous_filters_keep_their_order_and_an_other_key_shows_the_other_bucket() {
    let parsed = filters(
        r#"{"filters":[{"match_all":{}},{"term":{"level":"error"}}],"other_bucket_key":"rest"}"#,
    );
    let keys: Vec<&str> = parsed.filters.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(keys, ["0", "1"]);
    assert!(!parsed.keyed);
    assert_eq!(parsed.other.as_deref(), Some("rest"));
    assert_eq!(
        filters(r#"{"filters":[{"match_all":{}}],"other_bucket":true}"#)
            .other
            .as_deref(),
        Some("_other_")
    );
}

#[test]
fn empty_or_unknown_keys_are_refused() {
    let err = parse("f", &json_tree::parse(r#"{"filters":{}}"#).unwrap()).unwrap_err();
    assert_eq!(err.reason, "[filters] cannot be empty.");
    let err = parse(
        "f",
        &json_tree::parse(r#"{"filters":[{"match_all":{}}],"keyed":true}"#).unwrap(),
    )
    .unwrap_err();
    assert_eq!(
        err.reason,
        "Unknown key for a VALUE_BOOLEAN in [f]: [keyed]."
    );
}
