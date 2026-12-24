use serde_json::json;
use tantivy::query::Weight;

use super::{super::tests::segment, Among};

#[test]
fn only_a_document_that_matches_is_explained() {
    let reader = segment([json!({"k": "a"}), json!({"k": "b"})].into_iter());
    let among = Among {
        path: "k".to_owned(),
        texts: ["b".to_owned(), "c".to_owned()].into(),
    };
    assert!(among.explain(&reader, 1).is_ok());
    let error = among.explain(&reader, 0).unwrap_err().to_string();
    assert!(error.contains("document 0 does not match"), "{error}");
}
