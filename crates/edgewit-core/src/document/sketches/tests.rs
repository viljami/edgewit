use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    catalog::IndexMeta,
    document::{Rules, check},
    error::told::told,
    mapping::Mappings,
};

/// The codes 2 and 4 of precision 4.
const FEW: &str = "BAACAAAAAgAAAAQ=";

fn refused(document: &Value) -> Option<String> {
    let mut meta = IndexMeta::new("items").unwrap();
    let field = json!({"type": "hll", "precision": 4});
    meta.mappings = Mappings::parse(&json!({"properties": {
        "h": field,
        "k": {"type": "keyword", "fields": {"h": field}},
        "n": {"type": "nested", "properties": {"h": field}},
    }}))
    .unwrap();
    let refused = check(&Rules::of(&meta), "1", document.as_object().unwrap());
    refused.err().map(|error| told(&error))
}

#[rstest]
#[case::codes(json!({"h": FEW}))]
#[case::registers(json!({"h": "BAEBAQEBAQEBAQEBAQEBAQEB"}))]
#[case::nothing(json!({"h": null}))]
#[case::no_items(json!({"h": []}))]
#[case::one_beside_nothing(json!({"h": [null, FEW]}))]
#[case::one_for_each_object(json!({"n": [{"h": FEW}, {"h": FEW}]}))]
#[case::of_a_keyword(json!({"k": FEW}))]
fn sketches_fit(#[case] document: Value) {
    assert_eq!(refused(&document), None);
}

const FAILED: &str = "mapper_parsing_exception failed to parse field [h] of type [hll] in document with id '1'. Preview of field's value: ";

#[rstest]
#[case::no_text(json!(5), "'5'", "")]
#[case::object(json!({"a": 1}), "'{a=1}'", "")]
#[case::no_base64(json!("abc"), "'abc'", "")]
#[case::empty(json!(""), "''", " <- mapper_parsing_exception Invalid HLL++ sketch data for field [h]")]
#[case::another_precision(json!("BQABAAAAAg=="), "'BQABAAAAAg=='",
    " <- mapper_parsing_exception HLL++ sketch precision mismatch for field [h]: expected 4, got 5")]
#[case::too_rough(json!("AgABAAAAAg=="), "'AgABAAAAAg=='",
    " <- mapper_parsing_exception Invalid HLL++ sketch data for field [h] <- illegal_argument_exception precision must be >= 4")]
fn other_values_do_not(#[case] value: Value, #[case] preview: &str, #[case] cause: &str) {
    let expected = format!("{FAILED}{preview}{cause}");
    assert_eq!(refused(&json!({ "h": value })), Some(expected));
}

#[test]
fn a_document_has_one() {
    assert_eq!(
        refused(&json!({"h": [FEW, FEW]})).as_deref(),
        Some(
            "illegal_argument_exception DocValuesField \"h\" appears more than once in this document (only one value is \
             allowed per field)"
        )
    );
}
