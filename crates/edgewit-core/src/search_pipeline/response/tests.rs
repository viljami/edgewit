use rstest::rstest;

use super::*;
use crate::{
    ingest::models::Models,
    search_pipeline::{State, Watch},
};

/// Changes `answer` by `step`, for a search without a body.
fn run(step: &dyn Step, answer: &mut Value) -> Result<(), IndexError> {
    let mut context = Context {
        state: &State::default(),
        search: &Map::new(),
        models: &mut Models::default(),
        used: &mut Vec::new(),
        watch: &mut Watch::default(),
    };
    step.run(answer, &mut context)
}

/// The `hits` after the processor `kind`.
fn after(kind: &str, options: &Value, hits: &Value) -> Result<Value, IndexError> {
    let mut config = Config::new(kind, None, options.as_object().unwrap().clone());
    let step = parse(&mut config)?;
    let mut answer = json!({"hits": {"hits": hits}});
    run(step.as_ref(), &mut answer)?;
    Ok(answer["hits"]["hits"].take())
}

/// The value `value` of the field `a` in the source after the processor `kind`.
fn in_source(kind: &str, options: &Value, value: &Value) -> Result<Value, IndexError> {
    let mut hits = after(kind, options, &json!([{"_source": {"a": value}}]))?;
    Ok(hits[0]["_source"].take())
}

#[rstest]
#[case::numbers(json!([3, 1.5, 2]), json!([1.5, 2, 3]))]
#[case::texts(json!(["b", "a", "C"]), json!(["C", "a", "b"]))]
#[case::nothing(json!([]), json!([]))]
#[case::no_list(json!("b"), json!("b"))]
#[case::null(json!(null), json!(null))]
fn a_list_is_sorted(#[case] value: Value, #[case] expected: Value) {
    let sorted = in_source("sort", &json!({"field": "a"}), &value).unwrap();
    assert_eq!(sorted, json!({"a": expected}));
}

#[rstest]
#[case::null(json!([1, null]), "field [a] contains a null value.]")]
#[case::object(json!([{"b": 1}]), "field [a] of type [java.util.HashMap] is not comparable.]")]
#[case::list(json!([[1]]), "field [a] of type [java.util.ArrayList] is not comparable.]")]
#[case::mixed(json!([1, "b"]), "field [a] holds values of different types, which cannot be sorted")]
fn a_list_without_an_order_is_refused(#[case] value: Value, #[case] reason: &str) {
    let refused = in_source("sort", &json!({"field": "a"}), &value).unwrap_err();
    assert_eq!(refused.reason, reason);
}

#[test]
fn hits_are_the_same_by_the_field_shown_or_else_that_of_the_source() {
    let hits = json!([
        {"_id": "1", "_source": {"a": 1}},
        {"_id": "2", "_source": {"a": 2}, "fields": {"a": [1]}},
        {"_id": "3", "_source": {"a": 2}},
        {"_id": "4", "_source": {}},
        {"_id": "5", "_source": {"a": null}},
        {"_id": "6"},
    ]);
    let kept = after("collapse", &json!({"field": "a"}), &hits).unwrap();
    let ids: Vec<&str> = kept
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|hit| hit["_id"].as_str())
        .collect();
    assert_eq!(ids, ["1", "3", "4"]);
}

#[test]
fn a_profile_that_was_asked_for_stays() {
    let mut config = Config::new(
        "truncate_hits",
        None,
        Map::from_iter([("target_size".to_owned(), json!(1))]),
    );
    let step = parse(&mut config).unwrap();
    let mut answer = json!({"hits": {"hits": [1, 2]}, "profile": {"shards": [3]}});
    run(step.as_ref(), &mut answer).unwrap();
    assert_eq!(
        answer,
        json!({"hits": {"hits": [1]}, "profile": {"shards": [3]}})
    );
}

#[test]
fn a_separator_that_is_no_pattern_is_refused_when_it_is_stored() {
    let refused = in_source(
        "split",
        &json!({"field": "a", "separator": "("}),
        &json!("b"),
    );
    assert_eq!(refused.unwrap_err().kind, ErrorKind::ParseException);
}
