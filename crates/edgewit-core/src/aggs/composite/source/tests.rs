use std::cmp::Ordering;

use rstest::rstest;
use serde_json::{Value, json};

use super::{MissingOrder, SourceSpec, parse};
use crate::{error::IndexError, json_tree};

/// The one source `k` of `sources`.
fn source(body: &Value) -> Result<SourceSpec, IndexError> {
    let text = json!({"sources": [{"k": {"terms": body}}]}).to_string();
    let tree = json_tree::parse(&text).unwrap_or_else(|error| panic!("{error:?}"));
    let sources = &tree.fields().unwrap_or_default()[0];
    let json_tree::Kind::Array(items) = &sources.value.kind else {
        panic!("a list");
    };
    parse(sources, &items[0])
}

#[rstest]
#[case::left_out(json!({"field": "k"}), None)]
#[case::no(json!({"field": "k", "missing_bucket": false}), None)]
#[case::the_default_alone(json!({"field": "k", "missing_order": "default"}), None)]
#[case::yes(json!({"field": "k", "missing_bucket": true}), Some(MissingOrder::Default))]
#[case::as_text(json!({"field": "k", "missing_bucket": "true"}), Some(MissingOrder::Default))]
#[case::first(json!({"field": "k", "missing_bucket": true, "missing_order": "first"}), Some(MissingOrder::First))]
#[case::last(json!({"field": "k", "missing_order": "LAST", "missing_bucket": true}), Some(MissingOrder::Last))]
fn a_source_asks_for_the_documents_without_a_value(
    #[case] body: Value,
    #[case] expected: Option<MissingOrder>,
) {
    let found = source(&body).unwrap_or_else(|error| panic!("{error:?}"));

    assert_eq!(found.missing, expected);
    assert_eq!(found.source.has_missing, expected.is_some());
}

/// Where `null` stands to a value, for each `order` and `missing_order`.
#[rstest]
#[case::up(json!({}), Ordering::Less)]
#[case::down(json!({"order": "desc"}), Ordering::Greater)]
#[case::down_but_first(json!({"order": "desc", "missing_order": "first"}), Ordering::Less)]
#[case::up_but_last(json!({"missing_order": "last"}), Ordering::Greater)]
#[case::down_and_last(json!({"order": "desc", "missing_order": "last"}), Ordering::Greater)]
#[case::up_and_first(json!({"missing_order": "first"}), Ordering::Less)]
fn no_value_stands_where_missing_order_says(#[case] mut body: Value, #[case] expected: Ordering) {
    body["field"] = "k".into();
    body["missing_bucket"] = true.into();
    let found = source(&body).unwrap_or_else(|error| panic!("{error:?}"));

    let (null, value) = (Value::Null, json!("a"));
    assert_eq!(found.compare(Some(&null), Some(&value)), expected);
    assert_eq!(found.compare(Some(&value), Some(&null)), expected.reverse());
    assert_eq!(found.compare(Some(&null), Some(&null)), Ordering::Equal);
    let is_down = body["order"] == "desc";
    let values = found.compare(Some(&value), Some(&json!("b")));
    assert_eq!(values.is_gt(), is_down);
}
