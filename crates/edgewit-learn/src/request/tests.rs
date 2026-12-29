use rstest::rstest;
use serde_json::{Value, json};

use super::{Input, Request};
use crate::{
    Fault,
    algorithm::{Algorithm, Parameters},
};

fn read(body: &Value) -> Result<Request, Fault> {
    Request::read(Algorithm::Kmeans, body)
}

fn rows() -> Value {
    json!({
        "column_metas": [{"name": "a", "column_type": "DOUBLE"}],
        "rows": [{"values": [{"column_type": "DOUBLE", "value": 1.5}]}],
    })
}

#[test]
fn a_search_has_its_indices() {
    let query = json!({"size": 10_000});
    let body = json!({"input_query": query, "input_index": ["a", "b-*", 5]});
    let input = read(&body).unwrap().input;
    assert_eq!(input.kind(), "SEARCH_QUERY");
    let indices = ["a", "b-*", "5"].map(str::to_owned).to_vec();
    assert_eq!(input, Input::Search { indices, query });
}

#[test]
fn rows_win_over_a_search() {
    let body = json!({"input_query": {}, "input_index": ["a"], "input_data": rows()});
    let input = read(&body).unwrap().input;
    assert_eq!(input.kind(), "DATA_FRAME");
    let Input::Rows(frame) = input else {
        panic!("{input:?}")
    };
    assert_eq!(frame.rows.len(), 1);
}

#[test]
fn the_parameters_are_read() {
    let body = json!({"parameters": {"centroids": 3}, "input_data": rows()});
    let given = Parameters::read(Algorithm::Kmeans, Some(&json!({"centroids": 3})));
    assert_eq!(read(&body).unwrap().parameters, given.unwrap());
    let without = read(&json!({"input_data": rows()})).unwrap().parameters;
    assert_ne!(read(&body).unwrap().parameters, without);
}

const NO_INPUT: &str = "Validation Failed: 1: input data can't be null;";

#[rstest]
#[case::nothing(json!({}), "action_request_validation_exception", NO_INPUT)]
#[case::no_query(json!({"input_index": ["a"]}), "action_request_validation_exception", NO_INPUT)]
#[case::no_index(json!({"input_query": {}}), "illegal_argument_exception", "indices can't be empty")]
#[case::empty_index(
    json!({"input_query": {}, "input_index": []}),
    "illegal_argument_exception",
    "indices can't be empty"
)]
#[case::index_text(
    json!({"input_query": {}, "input_index": "a"}),
    "parsing_exception",
    "Failed to parse object: expecting token of type [START_ARRAY] but found [VALUE_STRING]"
)]
#[case::query_list(
    json!({"input_query": [], "input_index": ["a"]}),
    "parsing_exception",
    "Failed to parse object: expecting token of type [START_OBJECT] but found [START_ARRAY]"
)]
#[case::body_list(
    json!([]),
    "parsing_exception",
    "Failed to parse object: expecting token of type [START_OBJECT] but found [START_ARRAY]"
)]
fn what_cannot_be_read(#[case] body: Value, #[case] kind: &str, #[case] reason: &str) {
    let fault = read(&body).unwrap_err();
    assert_eq!(
        (fault.status, fault.kind, fault.reason.as_str()),
        (400, kind, reason)
    );
}
