use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::aggs::tests::{cause, kind_of};

#[rstest]
#[case::once_by_default(json!({}), 1)]
#[case::as_text(json!({"max_doc_count": "7", "precision": 0.00001}), 7)]
#[case::the_most(json!({"max_doc_count": 100}), 100)]
fn a_rare_value_is_in_few_documents(#[case] body: Value, #[case] expected: u64) {
    match kind_of("rare_terms", &body_on_field(&body)) {
        Ok(AggKind::RareTerms(rare)) => assert_eq!(rare.max_doc_count, expected),
        other => panic!("{other:?}"),
    }
}

fn body_on_field(body: &Value) -> Value {
    let mut all = json!({"field": "tag"});
    all.as_object_mut()
        .unwrap()
        .extend(body.as_object().unwrap().clone());
    all
}

#[rstest]
#[case::none(json!({"max_doc_count": 0}), "[max_doc_count] must be greater than 0. Found [0] in [x]")]
#[case::many(json!({"max_doc_count": 101}), "[max_doc_count] must be smallerthan 100in [x]")]
#[case::word(json!({"max_doc_count": "x"}), "For input string: \"x\"")]
#[case::precision(json!({"precision": 0.000_009}), "[precision] must be greater than 0.00001")]
fn a_bad_count_is_refused(#[case] body: Value, #[case] why: &str) {
    assert_eq!(cause(kind_of("rare_terms", &body_on_field(&body))), why);
}
