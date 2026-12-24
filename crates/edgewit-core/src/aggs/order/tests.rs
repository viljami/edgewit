use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::{
    aggs::request::AggKind,
    aggs::tests::{cause, kind_of},
};

fn of(order: &Value) -> Result<AggKind, IndexError> {
    kind_of(
        "histogram",
        &json!({"field": "n", "interval": 1, "order": order}),
    )
}

#[rstest]
#[case::key(json!({"_key": "desc"}), &[Order::Key { ascending: false }])]
#[case::old_name_in_terms(json!({"_term": "asc"}), &[Order::Key { ascending: true }])]
#[case::old_name_in_dates(json!({"_time": "Desc"}), &[Order::Key { ascending: false }])]
#[case::count(json!({"_count": "ASC"}), &[Order::Count { ascending: true }])]
#[case::several(json!([{"m.avg": "asc"}, {"_key": "desc"}]), &[
    Order::Metric { path: "m.avg".into(), ascending: true },
    Order::Key { ascending: false },
])]
#[case::the_last_of_an_entry(json!({"a": "asc", "b": "desc"}), &[Order::Metric { path: "b".into(), ascending: false }])]
fn an_order_is_an_entry_or_a_list(#[case] order: Value, #[case] expected: &[Order]) {
    let AggKind::Histogram { frame, .. } = of(&order).unwrap() else {
        panic!("no histogram")
    };
    assert_eq!(frame.order, expected);
}

#[rstest]
#[case::no_entries(json!([]), "Index 0 out of bounds for length 0")]
#[case::empty(json!({}), "Must specify at least one field for [order]")]
#[case::direction(json!({"_key": "up"}), "Unknown order direction [up]")]
#[case::number(json!({"_key": 1}), "Unexpected token [VALUE_NUMBER] for [order]")]
#[case::text_in_a_list(json!(["x"]), "Unexpected token [VALUE_STRING] for [order]")]
fn others_are_refused(#[case] order: Value, #[case] why: &str) {
    assert_eq!(cause(of(&order)), why);
}

#[test]
fn a_text_is_no_order() {
    let error = of(&json!("_key")).unwrap_err();
    assert!(
        error
            .reason
            .ends_with("[histogram] order doesn't support values of type: VALUE_STRING"),
        "{}",
        error.reason
    );
}
