//! What a call that compares texts brings, and what it gets. `predict/tests.rs` has what is refused.

use serde_json::json;

use super::*;
use crate::tensor::answer;

#[test]
fn every_text_gets_its_numbers() {
    let call = Call::read(&json!({"query_text": "q", "text_docs": ["a", 5]})).unwrap();
    let expected = Call {
        query: "q".to_owned(),
        texts: vec!["a".to_owned(), "5".to_owned()],
    };
    assert_eq!(call, expected);
    let tensor = |data: &[f64]| json!({"output": [{"name": "similarity", "data_type": "FLOAT32", "shape": [data.len()], "data": data}]});
    assert_eq!(
        answer(&[output(&[0.1]), output(&[-11.25, 2.0])]),
        json!({"inference_results": [tensor(&[0.1]), tensor(&[-11.25, 2.0])]})
    );
}
