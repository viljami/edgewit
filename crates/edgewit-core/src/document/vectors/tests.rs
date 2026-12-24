//! How many vectors a document may have for a field, and what is said of a value that is none.

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    catalog::IndexMeta,
    document::{Rules, check},
    error::IndexError,
    mapping::Mappings,
};

fn checked(document: &Value) -> Result<(), IndexError> {
    let vector = json!({"type": "knn_vector", "dimension": 2});
    let mut meta = IndexMeta::new("a").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "v": vector,
        "o": {"properties": {"v": vector}},
        "n": {"type": "nested", "properties": {"v": vector, "o": {"properties": {"v": vector}}}},
    }}))
    .unwrap();
    check(&Rules::of(&meta), "1", document.as_object().unwrap())
}

#[rstest]
#[case::one_for_each_field(json!({"v": [1, 2], "o": {"v": [1, 2]}}))]
#[case::none(json!({"v": null, "o": [{"v": null}, {"v": [1, 2]}]}))]
#[case::many_in_nested_objects(json!({"n": [{"v": [1, 2], "o": {"v": [1, 2]}}, {"v": [1, 2], "o": {"v": [1, 2]}}]}))]
fn a_document_with_vectors(#[case] document: Value) {
    assert_eq!(checked(&document), Ok(()));
}

#[test]
fn a_field_has_one_vector_in_a_document() {
    let refused = checked(&json!({"o": [{"v": [1, 2]}, {"v": [3, 4]}]})).unwrap_err();

    assert_eq!(
        refused.reason,
        "[NativeEngineKNNVectorWriter]VectorValuesField \"o.v\" appears more than once in this document (only one value is \
         allowed per field)"
    );
}

#[rstest]
#[case::number(json!({"v": [1, "x"]}), "'x'")]
#[case::list(json!({"v": [1]}), "'null'")]
#[case::in_an_object(json!({"n": {"v": [1]}}), "'null'")]
fn a_value_that_is_no_vector_is_shown(#[case] document: Value, #[case] shown: &str) {
    let refused = checked(&document).unwrap_err();

    assert!(
        refused.reason.contains("of type [knn_vector] in document"),
        "{refused:?}"
    );
    assert!(refused.reason.ends_with(shown), "{refused:?}");
}
