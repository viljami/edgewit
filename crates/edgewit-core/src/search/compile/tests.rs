//! Helpers of the query compiler.

use rstest::rstest;
use serde_json::{Value, json};

use super::{exists::column_root, text};
use crate::{
    mapping::{FieldType, TextField},
    store::{FIELDS, NORMS},
};

#[rstest]
#[case::string(json!("a b"), "a b")]
#[case::number(json!(12), "12")]
#[case::boolean(json!(true), "true")]
fn query_values_read_as_java_text(#[case] value: Value, #[case] expected: &str) {
    assert_eq!(text(&value), expected);
}

#[rstest]
#[case::text(FieldType::Text(TextField::default()), NORMS)]
#[case::keyword(FieldType::Keyword, FIELDS)]
#[case::long(FieldType::Long, FIELDS)]
fn exists_reads_the_column_that_holds_the_field(#[case] field: FieldType, #[case] root: &str) {
    assert_eq!(column_root(&field), root);
}
