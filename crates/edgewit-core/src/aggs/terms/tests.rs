use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::{aggs::request, json_tree};

fn read(body: &Value) -> Result<AggKind, IndexError> {
    let node = json_tree::parse(&body.to_string()).unwrap();
    let fields: Vec<&Field> = node.fields().unwrap().iter().collect();
    parse(&fields)
}

#[rstest]
#[case::none(json!({}), false, None)]
#[case::errors_shown(json!({"show_term_doc_count_error": true}), true, None)]
#[case::hint(json!({"execution_hint": "map"}), false, Some("map"))]
#[case::no_effect_deep(
    json!({"collect_mode": "depth_first", "shard_size": 5, "value_type": "long", "shard_min_doc_count": 0}),
    false,
    None
)]
#[case::no_effect_wide(json!({"collect_mode": "breadth_first"}), false, None)]
fn options_are_read(#[case] body: Value, #[case] shows_error: bool, #[case] hint: Option<&str>) {
    let AggKind::Terms { options, .. } = read(&body).unwrap() else {
        panic!("no terms");
    };
    let expected = Options {
        picks: None,
        shows_error,
        hint: hint.map(str::to_owned),
    };
    assert_eq!(*options, expected);
}

#[rstest]
#[case::mode(json!({"collect_mode": "x"}), "[1:17] [terms] failed to parse field [collect_mode]")]
#[case::count(json!({"shard_min_doc_count": -1}), "[1:24] [terms] failed to parse field [shard_min_doc_count]")]
#[case::unknown(json!({"x": 1}), "[1:2] [terms] unknown field [x]")]
fn options_that_do_not_fit_are_refused(#[case] body: Value, #[case] reason: &str) {
    assert_eq!(read(&body).unwrap_err().reason, reason);
}

#[test]
fn limits_count_at_any_depth() {
    let agg = |body: &Value| {
        let node = json_tree::parse(&json!({"aggs": {"a": body}}).to_string()).unwrap();
        request::parse(&node.fields().unwrap()[0]).unwrap()
    };
    let limits = Limits::default();
    let hint = json!({"terms": {"field": "k", "execution_hint": "x"}});
    let inside = json!({"global": {}, "aggs": {"b": hint}});
    let long = json!({"terms": {"field": "k", "include": "a".repeat(1001)}});

    for body in [&hint, &inside] {
        let error = check(&agg(body), &limits).unwrap_err();
        assert_eq!(
            error.reason,
            "Unknown `execution_hint`: [x], expected any of [map, global_ordinals]"
        );
    }
    assert!(check(&agg(&long), &limits).is_err());
    let good =
        json!({"terms": {"field": "k", "execution_hint": "global_ordinals", "include": "a.*"}});
    assert_eq!(check(&agg(&good), &limits), Ok(()));
}
