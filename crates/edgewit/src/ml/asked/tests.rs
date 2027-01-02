//! What a processor gets of a model's answer.

use edgewit_ml::tensor::Tensor;
use serde_json::json;

use super::*;

fn output(tensors: Vec<Tensor>) -> Output {
    Output {
        tensors,
        status: Some(200),
    }
}

#[test]
fn each_tensor_is_a_vector_of_floats() {
    let tensor = |data| Tensor::numbers("sentence_embedding", "FLOAT32", data);
    let outputs = [
        output(vec![
            tensor(vec![json!(1), json!(0.5)]),
            tensor(vec![json!(-2)]),
        ]),
        output(vec![tensor(vec![json!("x")])]),
    ];
    let vectors = vectors(&outputs).unwrap();
    assert_eq!(json!(vectors).to_string(), r#"[[1.0,0.5],[-2.0],["x"]]"#);
}

#[test]
fn an_answer_without_numbers_is_refused() {
    let outputs = [output(vec![Tensor::response(json!({"a": 1}))])];
    let refused = vectors(&outputs).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::IllegalStateException);
    assert!(
        refused.reason.contains("post_process_function"),
        "{}",
        refused.reason
    );
}

#[test]
fn each_wish_needs_the_right_to_what_it_does() {
    assert_eq!(needed(&Wish::Query), searching::EXECUTE);
    assert_eq!(needed(&Wish::Facts), FACTS);
    assert_eq!(needed(&Wish::Remembered), ADD);
}
