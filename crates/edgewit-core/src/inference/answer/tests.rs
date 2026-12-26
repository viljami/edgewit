//! The parts that a processor finds in an answer. The errors are those of OpenSearch 3.10.1.

use rstest::rstest;
use serde_json::json;

use super::*;

fn of_a_server() -> Value {
    json!({"inference_results": [{"status_code": 200, "output": [
        {"name": "response", "dataAsMap": {"got": {"i": "a", "n": 2}, "a.b": 1, "none": null}},
    ]}]})
}

fn of_a_model() -> Value {
    let tensor = |kind: &str, data: Value| json!({"name": "x", "data_type": kind, "data": data});
    json!({"inference_results": [{"output": [
        tensor("FLOAT32", json!([1, 0.123_456_789, -2.5])),
        tensor("INT32", json!([1, 2, 3])),
    ]}]})
}

fn reason(read: Result<Value, IndexError>) -> Result<Value, String> {
    read.map_err(|refused| refused.reason)
}

#[rstest]
#[case::all(None, Ok(json!({"got": {"i": "a", "n": 2}, "a.b": 1, "none": null})))]
#[case::path(Some("got.i"), Ok(json!("a")))]
#[case::name_with_a_dot(Some("a.b"), Ok(json!(1)))]
#[case::null(Some("none"), Ok(json!(null)))]
#[case::missing(
    Some("got.z"),
    Err("An unexpected error occurred: model inference output cannot find field name: got.z")
)]
#[case::no_path(
    Some("got["),
    Err("An unexpected error occurred: model inference output cannot find field name: got[")
)]
fn a_part_of_what_a_server_said(#[case] part: Option<&str>, #[case] expected: Result<Value, &str>) {
    let read = reason(read(&of_a_server(), part, (false, false)));
    assert_eq!(read, expected.map_err(str::to_owned));
}

#[rstest]
#[case::path(Some("$.inference_results[0].output[0].dataAsMap.got.n"), Ok(json!(2.0)))]
#[case::missing(
    Some("$.x.y"),
    Err("An unexpected error occurred: model inference output cannot find such json path: $.x.y")
)]
#[case::null(
    Some("$.inference_results[0].output[0].dataAsMap.none"),
    Err(
        "An unexpected error occurred: model inference output cannot find such json path: $.inference_results[0].output[0].dataAsMap.none"
    )
)]
fn a_part_of_the_whole_answer(#[case] part: Option<&str>, #[case] expected: Result<Value, &str>) {
    let read = reason(read(&of_a_server(), part, (true, false)));
    assert_eq!(read, expected.map_err(str::to_owned));
}

#[test]
fn numbers_in_the_whole_answer_are_doubles() {
    let all = read(&of_a_server(), None, (true, false)).unwrap();
    assert_eq!(all["inference_results"][0]["status_code"], json!(200.0));
}

#[test]
fn the_whole_stands_for_a_part_that_is_missing_when_that_is_ignored() {
    let got = read(&of_a_server(), Some("got.z"), (false, true)).unwrap();
    assert_eq!(
        got,
        of_a_server()["inference_results"][0]["output"][0]["dataAsMap"]
    );
    let all = read(&of_a_server(), Some("$.x"), (true, true)).unwrap();
    assert_eq!(all, doubles(&of_a_server()));
}

#[test]
fn several_tensors_are_a_list_whatever_the_part_is_called() {
    let read = read(&of_a_model(), Some("any"), (false, false)).unwrap();
    assert_eq!(read, json!([[1.0, 0.123_456_79, -2.5], [1, 2, 3]]));
}

#[rstest]
#[case::truth("BOOLEAN", json!([0, 1, 2]), json!([false, true, true]))]
#[case::text("STRING", json!(["a", 1]), json!(["a", "1"]))]
#[case::double("FLOAT64", json!([2]), json!([2.0]))]
fn data_is_what_its_type_says(#[case] kind: &str, #[case] data: Value, #[case] expected: Value) {
    let answer = json!({"inference_results": [{"output": [{"data_type": kind, "data": data}]}]});
    assert_eq!(read(&answer, Some("x"), (false, false)).unwrap(), expected);
}

#[rstest]
#[case::no_output(json!({"inference_results": []}), "Model outputs are null or empty.")]
#[case::no_tensor(json!({"inference_results": [{"status_code": 200}]}), "Output tensors are null or empty.")]
#[case::no_data(json!({"inference_results": [{"output": [{"name": "x"}]}]}), "unsupported data type in prediction data.")]
#[case::one_of_several(json!({"inference_results": [{"output": [{"dataAsMap": {"x": 1}}, {"dataAsMap": {}}]}]}), "Error accessing tensor data: model inference output cannot find field name: x")]
fn answers_without_anything(#[case] answer: Value, #[case] why: &str) {
    let refused = read(&answer, Some("x"), (false, false)).unwrap_err();
    let expected = format!("An unexpected error occurred: {why}");
    assert_eq!(refused.reason, expected);
}

#[rstest]
#[case::mean("v.meanPooling()", json!([[1, 2, "x"], [2, -5, 4]]), Ok(json!([1.5, -1.5, 2.0])))]
#[case::max("v.maxPooling()", json!([[1, -2, "x"], [2, -5, 4]]), Ok(json!([2.0, -2.0, 4.0])))]
#[case::no_list("v.meanPooling()", json!(1), Err("Mean pooling requires a list input"))]
#[case::no_vectors("v.maxPooling()", json!([1]), Err("Max pooling requires nested array structure"))]
#[case::nothing("v.meanPooling()", json!([]), Err("Mean pooling requires nested array structure"))]
#[case::not_only_vectors("v.meanPooling()", json!([[1], 1]), Err("All elements must be vectors (lists)"))]
#[case::other_sizes("v.maxPooling()", json!([[1], [1, 2]]), Err("All vectors must have the same dimension"))]
fn vectors_become_one(
    #[case] part: &str,
    #[case] vectors: Value,
    #[case] expected: Result<Value, &str>,
) {
    let answer = json!({"inference_results": [{"output": [{"dataAsMap": {"v": vectors}}]}]});
    let read = reason(read(&answer, Some(part), (false, false)));
    assert_eq!(read, expected.map_err(str::to_owned));
}
