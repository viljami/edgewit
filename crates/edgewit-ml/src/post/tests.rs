use rstest::rstest;

use super::*;

fn read(name: &str, filter: Option<&str>, answer: &Value) -> Result<Value, Refusal> {
    run(&format!("connector.post_process.{name}"), filter, answer).map(|tensors| json!(tensors))
}

fn embedding(kind: &str, numbers: &Value) -> Value {
    let size = numbers.as_array().map(Vec::len);
    json!({"name": "sentence_embedding", "data_type": kind, "shape": [size], "data": numbers})
}

#[rstest]
#[case::openai("openai.embedding", json!({"data": [{"embedding": [5, 0.5]}, {"embedding": [1]}]}), "FLOAT32")]
#[case::cohere("cohere.embedding", json!({"embeddings": [[5, 0.5], [1]]}), "FLOAT32")]
#[case::cohere_float("cohere_v2.embedding.float", json!({"embeddings": {"float": [[5, 0.5], [1]]}}), "FLOAT32")]
#[case::cohere_int8("cohere_v2.embedding.int8", json!({"embeddings": {"int8": [[5, 0.5], [1]]}}), "INT8")]
#[case::cohere_uint8("cohere_v2.embedding.uint8", json!({"embeddings": {"uint8": [[5, 0.5], [1]]}}), "UINT8")]
#[case::cohere_binary("cohere_v2.embedding.binary", json!({"embeddings": {"binary": [[5, 0.5], [1]]}}), "BINARY")]
#[case::cohere_ubinary(
    "cohere_v2.embedding.ubinary", json!({"embeddings": {"ubinary": [[5, 0.5], [1]]}}), "UBINARY"
)]
#[case::default("default.embedding", json!([[5, 0.5], [1]]), "FLOAT32")]
#[case::nova(
    "bedrock.nova.embedding", json!({"embeddings": [{"embedding": [5, 0.5]}, {"embedding": [1]}]}), "FLOAT32"
)]
fn an_embedding_for_each_text(#[case] name: &str, #[case] answer: Value, #[case] kind: &str) {
    let expected = json!([
        embedding(kind, &json!([5, 0.5])),
        embedding(kind, &json!([1]))
    ]);
    assert_eq!(read(name, None, &answer), Ok(expected));
}

#[rstest]
#[case::bedrock("bedrock.embedding", json!({"embedding": [1, 2]}), "FLOAT32")]
#[case::bedrock_float("bedrock_v2.embedding.float", json!({"embeddingsByType": {"float": [1, 2]}}), "FLOAT32")]
#[case::bedrock_binary(
    "bedrock_v2.embedding.binary", json!({"embeddingsByType": {"binary": [1, 2]}}), "BINARY"
)]
fn one_embedding(#[case] name: &str, #[case] answer: Value, #[case] kind: &str) {
    let expected = json!([embedding(kind, &json!([1, 2]))]);
    assert_eq!(read(name, None, &answer), Ok(expected));
}

#[test]
fn a_filter_says_where_to_look() {
    let answer = json!({"result": {"int8": [[1]]}});
    let found = read("openai.embedding", Some("$.result.int8"), &answer);
    assert_eq!(found, Ok(json!([embedding("INT8", &json!([1]))])));
    let answer = json!({"data": [{"embedding": [2]}]});
    let found = read("openai.embedding", Some(" "), &answer);
    assert_eq!(found, Ok(json!([embedding("FLOAT32", &json!([2]))])));
}

#[rstest]
#[case::cohere("cohere.rerank", json!({"results": [
    {"index": 1, "relevance_score": 0.9}, {"index": 0, "relevance_score": 1}]}))]
#[case::bedrock("bedrock.rerank", json!({"results": [
    {"index": 1, "relevanceScore": 0.9}, {"index": 0, "relevanceScore": 1}]}))]
#[case::default("default.rerank", json!([
    {"index": 1, "relevance_score": 0.9}, {"index": 0, "relevance_score": 1}]))]
fn scores_come_in_the_order_of_the_texts(#[case] name: &str, #[case] answer: Value) {
    let score = |score: f64| json!({"name": "similarity", "data_type": "FLOAT32", "shape": [1], "data": [score]});
    let expected = json!([score(1.0), score(0.9)]);
    assert_eq!(read(name, None, &answer), Ok(expected));
}

#[test]
fn the_answer_of_another_predict_is_passed_on() {
    let tensor = json!({"name": "e", "data_type": "INT8", "shape": [2], "data": [1, 2], "result": "r", "dataAsMap": {"a": 1}});
    let answer = json!({"inference_results": [{"output": [tensor, {}, {"shape": []}]}, {"status_code": 200}]});
    let expected = json!([tensor, {"name": "output", "shape": []}]);
    assert_eq!(read("mlcommons.passthrough", None, &answer), Ok(expected));
    let other = json!([{"name": "response", "dataAsMap": {"a": 1}}]);
    assert_eq!(
        read("mlcommons.passthrough", None, &json!({"a": 1})),
        Ok(other)
    );
}

#[rstest]
#[case::no_list("cohere.embedding", json!({"embeddings": 1}), "Post process function input is not a List.")]
#[case::no_list_alone("bedrock.embedding", json!({"embedding": 1}), "Post process function input is not a List.")]
#[case::numbers_alone(
    "cohere.embedding", json!({"embeddings": [1]}),
    "The embedding should be a non-empty List containing List of Float values."
)]
#[case::empty(
    "cohere.embedding", json!({"embeddings": [[]]}),
    "The embedding should be a non-empty List containing List of Float values."
)]
#[case::texts(
    "cohere.embedding", json!({"embeddings": [["a"]]}),
    "The embedding should be a non-empty List containing Float values."
)]
#[case::no_score(
    "cohere.rerank", json!({"results": [{"index": 0}]}),
    "The rerank result should contain index and relevance_score."
)]
#[case::far_place(
    "cohere.rerank", json!({"results": [{"index": 1, "relevance_score": 1}]}), "Index 1 out of bounds for length 1"
)]
fn other_answers_are_refused(#[case] name: &str, #[case] answer: Value, #[case] reason: &str) {
    assert_eq!(read(name, None, &answer), Err(Refusal::bad(reason)));
}

#[test]
fn an_answer_without_the_path_says_so() {
    let refusal = read("openai.embedding", Some("$.data"), &json!({})).unwrap_err();
    assert_eq!((refusal.status, refusal.kind), (500, "m_l_exception"));
    let cause = (
        "path_not_found_exception",
        "No results for path: $['data']".to_owned(),
    );
    assert_eq!(refusal.cause, Some(cause));
}
