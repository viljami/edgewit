use rstest::rstest;
use serde_json::{Value, json};

use super::of;
use crate::mapping::{FieldType, Mappings};

fn field(definition: &Value) -> FieldType {
    let mappings = Mappings::parse(&json!({"properties": {"f": definition}})).unwrap();
    crate::fields::lookup(&mappings, "f").unwrap().clone()
}

fn why(kind: &str, value: &Value) -> String {
    let mut definition = json!({ "type": kind });
    if kind == "scaled_float" {
        definition["scaling_factor"] = 10.into();
    }
    let error = of(&field(&definition), value).unwrap();
    format!("{}: {}", error.kind.as_str(), error.reason)
}

#[rstest]
#[case::long_text("long", json!("x"), "illegal_argument_exception: For input string: \"x\"")]
#[case::unsigned_nan("unsigned_long", json!("NaN"), "illegal_argument_exception: For input string: \"NaN\"")]
#[case::integer_text("integer", json!("x"), "number_format_exception: For input string: \"x\"")]
#[case::large_text("long", json!("1e400"), "illegal_argument_exception: Value [1e400] is out of range for a long")]
#[case::short_text("short", json!("70000"), "illegal_argument_exception: Value [70000] is out of range for a short")]
#[case::byte_text("byte", json!("300"), "illegal_argument_exception: Value [300] is out of range for a byte")]
#[case::larger_byte_text("byte", json!("1e400"), "illegal_argument_exception: Value [1e400] is out of range for an integer")]
#[case::unsigned("unsigned_long", json!(-1), "illegal_argument_exception: Value [-1] is out of range for an unsigned long")]
#[case::long("long", json!(u64::MAX), "input_coercion_exception: Numeric value (18446744073709551615) out of range of `long` (-9223372036854775808 - 9223372036854775807)")]
#[case::integer("integer", json!(3_000_000_000_u32), "input_coercion_exception: Numeric value (3000000000) out of range of `int` (-2147483648 - 2147483647)")]
#[case::short("short", json!(70000), "input_coercion_exception: Numeric value (70000) out of range of `short` (-32768 - 32767)")]
#[case::larger_short("short", json!(2_147_483_648_u32), "input_coercion_exception: Numeric value (2147483648) out of range of `int` (-2147483648 - 2147483647)")]
#[case::byte("byte", json!(-2_147_483_648), "illegal_argument_exception: Value [-2147483648] is out of range for a byte")]
#[case::endless("double", json!("1e400"), "illegal_argument_exception: [double] supports only finite values, but got [Infinity]")]
#[case::scaled("scaled_float", json!("NaN"), "illegal_argument_exception: [scaled_float] only supports finite values, but got [NaN]")]
#[case::flag("float", json!(false), "input_coercion_exception: Current token (VALUE_FALSE) not numeric, cannot use numeric value accessors")]
#[case::no_flag("boolean", json!("x"), "illegal_argument_exception: Failed to parse value [x] as only [true] or [false] are allowed.")]
#[case::number_for_flag("boolean", json!(1.5), "input_coercion_exception: Current token (VALUE_NUMBER_FLOAT) not of boolean type")]
#[case::integer_for_flag("boolean", json!(1), "input_coercion_exception: Current token (VALUE_NUMBER_INT) not of boolean type")]
#[case::object("ip", json!({"a": 1}), "illegal_state_exception: Can't get text on a START_OBJECT")]
#[case::address("ip", json!(5), "illegal_argument_exception: '5' is not an IP string literal.")]
#[case::empty_date("date", json!(""), "illegal_argument_exception: cannot parse empty date")]
#[case::date("date", json!("x"), "illegal_argument_exception: failed to parse date field [x] with format [strict_date_optional_time||epoch_millis]")]
#[case::early("date_nanos", json!(-1), "illegal_argument_exception: date[1969-12-31T23:59:59.999Z] is before the epoch in 1970 and cannot be stored in nanosecond resolution")]
fn what_the_cause_says(#[case] kind: &str, #[case] value: Value, #[case] expected: &str) {
    assert_eq!(why(kind, &value), expected);
}

#[test]
fn a_binary_field_gives_no_cause() {
    let field = field(&json!({"type": "binary", "doc_values": true}));
    assert_eq!(of(&field, &json!("x")), None);
}
