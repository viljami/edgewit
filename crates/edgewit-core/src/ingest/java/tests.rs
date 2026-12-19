//! Java's names and prints of JSON values.

use rstest::rstest;
use serde_json::{Value, json};

use super::{double_string, parse_double, to_string, type_name};

#[rstest]
#[case(json!(1), "java.lang.Integer")]
#[case(json!(12_345_678_901_i64), "java.lang.Long")]
#[case(json!(u64::MAX), "java.math.BigInteger")]
#[case(json!(1.5), "java.lang.Double")]
#[case(json!(true), "java.lang.Boolean")]
#[case(json!("a"), "java.lang.String")]
#[case(json!([1]), "java.util.ArrayList")]
#[case(json!({"a": 1}), "java.util.HashMap")]
fn types_are_named_as_java_names_them(#[case] value: Value, #[case] name: &str) {
    assert_eq!(type_name(&value), name);
}

#[rstest]
#[case(1.5, "1.5")]
#[case(1.0, "1.0")]
#[case(0.0, "0.0")]
#[case(1e20, "1.0E20")]
#[case(1.25e-5, "1.25E-5")]
#[case(-1234.5, "-1234.5")]
#[case(1e7, "1.0E7")]
fn doubles_print_as_java_prints_them(#[case] double: f64, #[case] text: &str) {
    assert_eq!(double_string(double), text);
}

#[test]
fn lists_and_maps_print_as_java_collections() {
    assert_eq!(to_string(&json!(["x", 1, 2.0])), "[x, 1, 2.0]");
    assert_eq!(to_string(&json!({"k": "v"})), "{k=v}");
}

#[rstest]
#[case("1.5", Ok(1.5))]
#[case(" 2e3d ", Ok(2000.0))]
#[case(".5", Ok(0.5))]
#[case("", Err("empty String"))]
#[case("abc", Err("For input string: \"abc\""))]
#[case("inf", Err("For input string: \"inf\""))]
fn decimals_parse_as_java_parses_them(#[case] text: &str, #[case] expected: Result<f64, &str>) {
    assert_eq!(
        parse_double(text).map_err(|error| error.reason),
        expected.map_err(str::to_owned)
    );
}
