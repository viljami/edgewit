//! Which values of a document are vectors, and what is said of the others. The texts are those of OpenSearch 3.10.1.

use rstest::rstest;
use serde_json::{Value, json};

use super::{DataType, document, encode};

#[rstest]
#[case::list(DataType::Float, json!([1, -2.5]), &[1.0, -2.5])]
#[case::texts(DataType::Float, json!(["1", "2e1"]), &[1.0, 20.0])]
#[case::base64(DataType::Float, json!("AACAPwAAAEA="), &[1.0, 2.0])]
#[case::base64_without_padding(DataType::Float, json!("AACAPwAAAEA"), &[1.0, 2.0])]
#[case::rounded_to_a_half(DataType::HalfFloat, json!([1.0001, 1e-9]), &[1.0, 0.0])]
#[case::largest_half(DataType::HalfFloat, json!([65504, -65504]), &[65504.0, -65504.0])]
#[case::halves_in_base64(DataType::HalfFloat, json!("AACAPwAAAEA="), &[1.0, 2.0])]
#[case::bytes(DataType::Byte, json!([-128, 127]), &[-128.0, 127.0])]
#[case::bytes_in_base64(DataType::Byte, json!("Af8="), &[1.0, -1.0])]
fn a_vector_of_two_dimensions(
    #[case] data_type: DataType,
    #[case] value: Value,
    #[case] vector: &[f32],
) {
    assert_eq!(document("v", (data_type, 2), &value).unwrap(), vector);
}

#[test]
fn a_number_alone_is_a_vector_of_one_dimension() {
    assert_eq!(
        document("v", (DataType::Float, 1), &json!(5)).unwrap(),
        [5.0]
    );
}

#[test]
fn eight_bits_are_given_as_one_number() {
    assert_eq!(
        document("v", (DataType::Binary, 16), &json!([7, -1])).unwrap(),
        [7.0, -1.0]
    );
}

const BYTES: &str =
    "[data_type] field was set as [byte] in index mapping. But, KNN vector values are ";

#[rstest]
#[case::short(DataType::Float, json!([1]), None, "Vector dimension mismatch. Expected: 2, Given: 1")]
#[case::long(DataType::Float, json!([1, 2, 3]), None, "Vector dimension mismatch. Expected: 2, Given: 3")]
#[case::alone(DataType::Float, json!(5), None, "Vector dimension mismatch. Expected: 2, Given: 1")]
#[case::object(DataType::Float, json!({}), Some("{}"), "Vector dimension mismatch. Expected: 2, Given: 0")]
#[case::short_base64(
    DataType::Float, json!("AACAPw=="), Some("AACAPw=="), "Vector dimension mismatch. Expected: 2, Given: 1"
)]
#[case::uneven_base64(
    DataType::Float, json!("AAA="), Some("AAA="),
    "Base64 encoded vector for field [v] has invalid byte length [2], must be a multiple of 4 (float size)"
)]
#[case::word(DataType::Float, json!([1, "x"]), Some("x"), r#"For input string: "x""#)]
#[case::null(
    DataType::Float, json!([null, 1]), Some("null"),
    "Current token (VALUE_NULL) not numeric, cannot use numeric value accessors"
)]
#[case::nan(DataType::Float, json!(["NaN", 1]), Some("NaN"), "KNN vector values cannot be NaN")]
#[case::too_large(DataType::Float, json!([-1e39, 1]), Some("-Infinity"), "KNN vector values cannot be infinity")]
#[case::infinite(DataType::Float, json!([1e39, 1]), Some("Infinity"), "KNN vector values cannot be infinity")]
#[case::above_a_half(
    DataType::HalfFloat, json!([65505, 1]), Some("65505"),
    "[data_type] field was set as HALF_FLOAT in index mapping. But, KNN vector values are not within in the half_float \
     range [-65504.000000, 65504.000000]"
)]
#[case::part_of_a_byte(
    DataType::Byte, json!([1, 2.5]), Some("2.5"), &format!("{BYTES}floats instead of byte integers")
)]
#[case::above_a_byte(
    DataType::Byte, json!([1, 128]), Some("128"), &format!("{BYTES}not within in the byte range [-128, 127]")
)]
#[case::below_a_byte(
    DataType::Byte, json!([1, -129]), Some("-129"), &format!("{BYTES}not within in the byte range [-128, 127]")
)]
fn a_value_that_is_no_vector(
    #[case] data_type: DataType,
    #[case] value: Value,
    #[case] shown: Option<&str>,
    #[case] why: &str,
) {
    let refusal = document("v", (data_type, 2), &value).unwrap_err();

    assert_eq!(refusal.cause.reason, why);
    assert_eq!(refusal.shown.as_deref(), shown);
}

#[test]
fn bits_are_counted_in_eights() {
    let refusal = document("v", (DataType::Binary, 8), &json!([1, 2])).unwrap_err();

    assert_eq!(
        refusal.cause.reason,
        "The dimension of the binary vector must be 8 times the length of the provided vector. Expected: 8, Given: 16"
    );
}

#[rstest]
#[case::floats(DataType::Float, &[1.0, 1.0], "AACAPwAAgD8=")]
#[case::bytes(DataType::Byte, &[1.0, -1.0], "Af8=")]
fn a_vector_is_shown_in_base64(
    #[case] data_type: DataType,
    #[case] vector: &[f32],
    #[case] text: &str,
) {
    assert_eq!(encode(data_type, vector), text);
}
