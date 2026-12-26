use rstest::rstest;

use super::*;

#[rstest]
#[case::none("$.data[*].embedding", "FLOAT32")]
#[case::float("$.embeddings.float", "FLOAT32")]
#[case::int8("$.embeddings.int8", "INT8")]
#[case::uint8("$.embeddings.uint8", "UINT8")]
#[case::binary("$.embeddings.binary", "BINARY")]
#[case::ubinary("$.embeddings.ubinary", "UBINARY")]
fn a_path_names_the_type_of_its_numbers(#[case] path: &str, #[case] expected: &str) {
    assert_eq!(data_type(path), expected);
}

#[test]
fn an_answer_has_the_parts_of_each_request() {
    let numbers = Tensor::numbers("sentence_embedding", "FLOAT32", vec![json!(5), json!(0.5)]);
    let outputs = [
        Output {
            tensors: vec![numbers, Tensor::response(json!({"a": 1}))],
            status: Some(200),
        },
        Output {
            tensors: vec![Tensor::response(json!("text"))],
            status: Some(201),
        },
        Output {
            tensors: Vec::new(),
            status: Some(200),
        },
    ];
    let expected = json!({"inference_results": [
        {
            "output": [
                {"name": "sentence_embedding", "data_type": "FLOAT32", "shape": [2], "data": [5, 0.5]},
                {"name": "response", "dataAsMap": {"a": 1}},
            ],
            "status_code": 200,
        },
        {"output": [{"name": "response", "dataAsMap": {"response": "text"}}], "status_code": 201},
        {"status_code": 200},
    ]});
    assert_eq!(answer(&outputs), expected);
}
