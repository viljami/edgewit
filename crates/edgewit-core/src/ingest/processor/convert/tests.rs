//! `convert` and `bytes`.

use rstest::rstest;
use serde_json::{Value, json};

use super::super::tests::{refusal, run};

#[rstest]
#[case::hex_integer("integer", json!("0x1F"), Ok(json!(31)))]
#[case::fraction_to_integer("integer", json!("1.5"), Err("unable to convert [1.5] to integer"))]
#[case::spaces_to_integer("integer", json!(" 7 "), Err("unable to convert [ 7 ] to integer"))]
#[case::boolean_to_integer("integer", json!(true), Err("unable to convert [true] to integer"))]
#[case::too_big_for_integer("integer", json!("12345678901"), Err("unable to convert [12345678901] to integer"))]
#[case::long_list("long", json!(["1", "12345678901"]), Ok(json!([1, 12_345_678_901_i64])))]
#[case::float("float", json!("0.1"), Ok(json!(0.1)))]
#[case::float_exponent("float", json!("1e3"), Ok(json!(1000.0)))]
#[case::double("double", json!(5), Ok(json!(5.0)))]
#[case::boolean("boolean", json!("TRUE"), Ok(json!(true)))]
#[case::not_boolean("boolean", json!("yes"), Err("[yes] is not a boolean value, cannot convert to boolean"))]
#[case::string("string", json!(1.5), Ok(json!("1.5")))]
#[case::map_string("string", json!({"x": 1}), Ok(json!("{x=1}")))]
#[case::ip("ip", json!("::1"), Ok(json!("::1")))]
#[case::not_ip("ip", json!("1.2.3.x"), Err("[1.2.3.x] is not a valid ipv4/ipv6 address"))]
#[case::auto("auto", json!(["1", "12345678901", "1.5", "true", "x", 3]), Ok(json!([1, 12_345_678_901_i64, 1.5, true, "x", 3])))]
fn convert_converts_as_opensearch_converts(
    #[case] kind: &str,
    #[case] value: Value,
    #[case] expected: Result<Value, &str>,
) {
    let out = run(
        &json!({"convert": {"field": "a", "type": kind}}),
        &json!({"a": value}),
    );
    assert_eq!(
        out,
        expected
            .map(|value| json!({"a": value}))
            .map_err(str::to_owned)
    );
}

#[test]
fn convert_refuses_an_unknown_type() {
    assert_eq!(
        refusal(&json!({"convert": {"field": "a", "type": "nope"}})),
        "[type] type [nope] not supported, cannot convert field."
    );
}

#[rstest]
#[case::kb(json!("1kb"), Ok(json!(1024)))]
#[case::space(json!("2 gb"), Ok(json!(2_147_483_648_i64)))]
#[case::short_unit(json!("3m"), Ok(json!(3_145_728)))]
#[case::fraction(json!("1.5KB"), Err("Failed to parse bytes value [1.5KB]. Fractional bytes values have been deprecated since Legacy 6.2. Use non-fractional bytes values instead: found for setting [Ingest Field]"))]
#[case::no_unit(json!("12"), Err("failed to parse setting [Ingest Field] with value [12] as a size in bytes: unit is missing or unrecognized"))]
#[case::number(json!(5), Err("field [a] of type [java.lang.Integer] cannot be cast to [java.lang.String]"))]
fn bytes_reads_sizes_as_opensearch_reads_them(
    #[case] value: Value,
    #[case] expected: Result<Value, &str>,
) {
    let out = run(&json!({"bytes": {"field": "a"}}), &json!({"a": value}));
    assert_eq!(
        out,
        expected
            .map(|value| json!({"a": value}))
            .map_err(str::to_owned)
    );
}
