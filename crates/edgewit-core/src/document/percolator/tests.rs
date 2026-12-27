use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    catalog::IndexMeta,
    document::{Rules, check},
    error::{ErrorKind, IndexError},
    mapping::Mappings,
};

fn saved(query: &Value) -> Result<(), IndexError> {
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "q": {"type": "percolator"}, "k": {"type": "keyword"}, "n": {"type": "integer"},
        "o": {"type": "nested", "properties": {"k": {"type": "keyword"}}},
    }}))
    .unwrap();
    let document = json!({ "q": query });
    check(&Rules::of(&meta), "1", document.as_object().unwrap())
}

#[rstest]
#[case::one(json!({"term": {"k": "a"}}))]
#[case::one_in_a_list(json!([{"term": {"k": "a"}}]))]
#[case::none(json!([]))]
#[case::metadata(json!({"term": {"_id": "a"}}))]
#[case::object(json!({"nested": {"path": "o", "query": {"term": {"o.k": "a"}}}}))]
#[case::text(json!({"query_string": {"query": "k:a AND n:[1 TO 5]"}}))]
#[case::script(json!({"function_score": {"query": {"term": {"k": "a"}}, "field_value_factor": {"field": "n"}}}))]
fn a_query_that_runs_is_taken(#[case] query: Value) {
    saved(&query).unwrap();
}

fn unmapped(field: &str) -> String {
    format!("No field mapping can be found for the field with name [{field}]")
}

#[rstest]
#[case::unknown(json!({"foo": {}}), "unknown query [foo]".to_owned())]
#[case::unmapped(json!({"term": {"x": 1}}), unmapped("x"))]
#[case::exists(json!({"exists": {"field": "x"}}), unmapped("x"))]
#[case::unmapped_words(json!({"match": {"x": {"query": "a", "fuzziness": 1}}}), unmapped("x"))]
#[case::like_a_word(json!({"fuzzy": {"x": "a"}}), unmapped("x"))]
#[case::in_a_clause(json!({"bool": {"must_not": [{"term": {"x": 1}}]}}), unmapped("x"))]
#[case::in_the_best(json!({"dis_max": {"queries": [{"term": {"k": 1}}, {"term": {"x": 1}}]}}), unmapped("x"))]
#[case::in_a_filter(json!({"constant_score": {"filter": {"term": {"x": 1}}}}), unmapped("x"))]
#[case::in_the_lowered(json!({"boosting": {"positive": {"term": {"k": 1}}, "negative": {"term": {"x": 1}}, "negative_boost": 0.5}}), unmapped("x"))]
#[case::in_an_object(json!({"nested": {"path": "o", "query": {"term": {"o.x": 1}}}}), unmapped("o.x"))]
#[case::in_a_text(json!({"query_string": {"query": "k:a OR x:1"}}), unmapped("x"))]
#[case::a_syntax(
    json!({"query_string": {"query": "k:*a", "allow_leading_wildcard": false}}),
    "Failed to parse query [k:*a]".to_owned(),
)]
#[case::scored(json!({"function_score": {"query": {"term": {"x": 1}}, "weight": 2}}), unmapped("x"))]
#[case::a_factor(json!({"function_score": {"field_value_factor": {"field": "x"}}}), unmapped("x"))]
fn a_query_that_does_not_run_is_the_root_cause(#[case] query: Value, #[case] reason: String) {
    let error = saved(&query).unwrap_err();
    assert_eq!(error.reason, "failed to parse");
    assert_eq!(error.detail.unwrap().cause.unwrap().reason, reason);
}

#[rstest]
#[case::two(json!([{"term": {"k": "a"}}, {"term": {"k": "b"}}]), ErrorKind::IllegalArgumentException, "a document can only contain one percolator query")]
#[case::children(json!({"has_child": {"type": "c", "query": {"match_all": {}}}}), ErrorKind::IllegalArgumentException, "the [has_child] query is unsupported inside a percolator query")]
#[case::parents(json!({"bool": {"should": [{"has_parent": {"parent_type": "p", "query": {"match_all": {}}}}]}}), ErrorKind::IllegalArgumentException, "the [has_parent] query is unsupported inside a percolator query")]
#[case::no_number(json!({"term": {"n": "x"}}), ErrorKind::NumberFormatException, "For input string: \"x\"")]
#[case::no_object(json!({"nested": {"path": "k", "query": {"match_all": {}}}}), ErrorKind::IllegalStateException, "[nested] failed to find nested object under path [k]")]
fn a_value_that_java_refuses_is_the_cause(
    #[case] query: Value,
    #[case] kind: ErrorKind,
    #[case] reason: &str,
) {
    let error = saved(&query).unwrap_err();
    assert_eq!(error.reason, "failed to parse");
    let cause = error.detail.unwrap().caused_by.unwrap();
    assert_eq!((cause.kind, &*cause.reason), (kind, reason));
}
