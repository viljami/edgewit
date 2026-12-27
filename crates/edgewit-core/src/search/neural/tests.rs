//! Which `neural` queries are read, what is said of the others, and what takes their place. The texts are those of
//! OpenSearch 3.10.1.

use rstest::rstest;

use super::*;
use crate::{json_tree, search::query};

/// The reason why the query `{"neural": <body>}` is refused.
fn refused(body: &Value) -> String {
    let node = json_tree::parse(&json!({"neural": body}).to_string()).unwrap();
    query::parse(&node).unwrap_err().reason
}

/// A query of `v` with `params`.
fn read(params: &Value) -> Neural {
    let node = json_tree::parse(&json!({"v": params}).to_string()).unwrap();
    Neural::read(&node).unwrap()
}

#[test]
fn a_query_says_what_a_model_gets() {
    let neural = read(&json!({"query_text": 5, "query_image": "aGk=", "model_id": "m", "k": "2"}));
    let expected = Neural {
        field: "v".to_owned(),
        text: Some("5".to_owned()),
        image: Some("aGk=".to_owned()),
        model: Some("m".to_owned()),
        limits: 1,
        ..Neural::default()
    };
    assert_eq!(neural, expected);
    assert_eq!(neural.check(), Ok(()));
}

const DENSE: &str = "is not supported since it is for the sparse model.";

#[rstest]
#[case::text(json!("x"), "[neural] query malformed, no start_object after query name")]
#[case::no_field(json!({}), "[neural] query doesn't support multiple fields, found [neural] and [null]")]
#[case::two_fields(json!({"v": {}, "w": {}}), "[neural] query doesn't support multiple fields, found [v] and [w]")]
#[case::no_object(json!({"v": "x"}), "[neural] query malformed, no start_object after query name")]
#[case::unknown(json!({"v": {"zork": 1}}), "[neural] query does not support [zork]")]
#[case::object_for_value(json!({"v": {"k": {}}}), "[neural] query does not support [k]")]
#[case::value_for_object(json!({"v": {"filter": 1}}), "[neural] query does not support [filter]")]
#[case::list(json!({"v": {"query_text": ["x"]}}), "[neural] unknown token [START_ARRAY] after [query_text]")]
#[case::null(json!({"v": {"query_text": null}}), "[neural] unknown token [VALUE_NULL] after [query_text]")]
#[case::no_text(json!({"v": {"model_id": "m"}}), "Invalid neural query: Either query_text or query_image must be provided.")]
#[case::blank_text(json!({"v": {"query_text": " ", "model_id": "m"}}), "Invalid neural query: Either query_text or query_image must be provided.")]
#[case::no_model(json!({"v": {"query_text": "x"}}), "Invalid neural query: model_id must be provided.")]
#[case::empty_model(json!({"v": {"query_text": "x", "model_id": ""}}), "Invalid neural query: model_id field can not be empty")]
#[case::two_limits(json!({"v": {"query_text": "x", "model_id": "m", "k": 3, "min_score": 0.2}}), "Invalid neural query: Only one of k, max_distance, or min_score can be provided")]
#[case::outside(json!({"v": {"query_text": "x", "model_id": "m", "boost": 2, "max_distance": 2}}), "neural is not supported here by Edgewit")]
fn a_query_that_cannot_run_is_refused(#[case] body: Value, #[case] expected: &str) {
    assert_eq!(refused(&body), expected);
}

#[test]
fn all_that_is_wrong_is_said_at_once() {
    let body = json!({"v": {"query_tokens": {"a": 1}, "semantic_field_search_analyzer": "x"}});
    let expected = format!(
        "Invalid neural query: Either query_text or query_image must be provided.; model_id must be provided.; Target \
         field is a KNN field using a dense model. semantic_field_search_analyzer {DENSE}; Target field is a KNN field \
         using a dense model. query_tokens {DENSE}"
    );
    assert_eq!(refused(&body), expected);
}

#[rstest]
#[case::ten_unless_told(json!({}), json!({"k": 10}))]
#[case::k(json!({"k": 2, "boost": 2, "_name": "n", "filter": {"match_all": {}}}), json!({"k": 2, "boost": 2, "_name": "n", "filter": {"match_all": {}}}))]
#[case::distance(json!({"max_distance": 2, "expand_nested_docs": true}), json!({"max_distance": 2, "expand_nested_docs": true}))]
#[case::score(json!({"min_score": 0.5, "rescore": {}, "method_parameters": {}}), json!({"min_score": 0.5, "rescore": {}, "method_parameters": {}}))]
fn the_nearest_vectors_take_its_place(#[case] params: Value, #[case] mut expected: Value) {
    let mut params = params;
    params["query_text"] = json!("x");
    params["model_id"] = json!("m");
    let mut query = json!({"neural": {"v": params}})
        .as_object()
        .unwrap()
        .clone();
    read(&params).nearest(&mut query, json!([1, 2]));
    expected["vector"] = json!([1, 2]);
    assert_eq!(Value::Object(query), json!({"knn": {"v": expected}}));
}

#[rstest]
#[case::argument("illegal_argument_exception", ErrorKind::IllegalArgumentException)]
#[case::state("illegal_state_exception", ErrorKind::IllegalStateException)]
#[case::security("security_exception", ErrorKind::SecurityException)]
#[case::other("status_exception", ErrorKind::RemoteStatusException(404))]
fn a_refused_query_fails_the_search(#[case] kind: &str, #[case] expected: ErrorKind) {
    let mut query = json!({"neural": {"v": {}}}).as_object().unwrap().clone();
    refuse(&mut query, (kind, "why", 404));
    let node = json_tree::parse(&Value::Object(query).to_string()).unwrap();
    let error = query::parse(&node).unwrap_err();
    assert_eq!((error.kind, error.reason.as_str()), (expected, "why"));
}
