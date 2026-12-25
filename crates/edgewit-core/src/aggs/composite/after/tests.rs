use rstest::rstest;
use serde_json::{Value, json};

use super::read;
use crate::{
    aggs::{composite::Composite, request::AggKind, values::Typed},
    json_tree,
};

/// What the source `source` of a `composite`, on values of the type `typed`, reads for `value`, or why not.
fn after(source: &Value, typed: &Typed, value: &Value) -> String {
    let body = json!({"sources": [{"s": source}]}).to_string();
    let node = json_tree::parse(&body).unwrap();
    let AggKind::Composite(composite) = super::super::parse(&node).unwrap() else {
        panic!("a composite");
    };
    let Composite { sources, .. } = *composite;
    match read(&sources[0], typed, value) {
        Ok(value) => value.to_string(),
        Err(error) => format!("! {}", error.reason),
    }
}

/// Recorded on OpenSearch 3.10.1, of which a page shows only what the value is above.
#[rstest]
#[case::text(&Typed::Keyword, json!("1"), r#""1""#)]
#[case::number_for_a_text(&Typed::Keyword, json!(1), "! invalid value, expected string, got Integer")]
#[case::long_for_a_text(&Typed::Keyword, json!(3_000_000_000_i64), "! invalid value, expected string, got Long")]
#[case::fraction_for_no_field(&Typed::Unmapped, json!(1.5), "! invalid value, expected string, got Double")]
#[case::none(&Typed::Keyword, json!(null), "null")]
#[case::address(&Typed::Ip, json!("10.0.0.1"), &json!(crate::ip::encode("10.0.0.1")).to_string())]
#[case::no_address(&Typed::Ip, json!("x"), "! 'x' is not an IP string literal.")]
#[case::boolean_for_an_address(&Typed::Ip, json!(true), "! invalid value, expected string, got Boolean")]
#[case::boolean(&Typed::Bool, json!(true), "true")]
#[case::boolean_as_text(&Typed::Bool, json!("false"), "false")]
#[case::no_boolean(&Typed::Bool, json!(1), "! Cannot parse boolean [1], expected either [true] or [false]")]
#[case::long(&Typed::Integer, json!("7"), "7")]
#[case::large_long(&Typed::Integer, json!("9223372036854775807"), "9223372036854775807")]
#[case::fraction_of_a_long(&Typed::Integer, json!(-1.5), "-2")]
#[case::long_with_blanks(&Typed::Integer, json!(" 1"), "1")]
#[case::boolean_for_a_long(&Typed::Integer, json!(true), "! For input string: \"true\"")]
#[case::two_points(&Typed::Integer, json!("1.2.3"), "! multiple points")]
#[case::empty(&Typed::Integer, json!(""), "! empty String")]
#[case::date(&Typed::Date("yyyy".to_owned()), json!("2024"), "2024")]
#[case::date_as_text(&Typed::Date("yyyy".to_owned()), json!("2024-01-01"), "! For input string: \"2024-01-01\"")]
#[case::unsigned(&Typed::Unsigned, json!("18446744073709551615"), "18446744073709551615")]
#[case::fraction_of_an_unsigned(&Typed::Unsigned, json!(1.5), "! Value [1.5] has a decimal part")]
#[case::word_for_an_unsigned(&Typed::Unsigned, json!("x"), "! For input string: \"x\"")]
#[case::double(&Typed::Double, json!("1.5"), "1.5")]
#[case::float(&Typed::Float, json!(0.5), "0.5")]
#[case::whole_double(&Typed::Double, json!(2), "2")]
#[case::not_a_number(&Typed::Double, json!("NaN"), "1.7976931348623157e+308")]
#[case::below_all(&Typed::Double, json!("-Infinity"), "-1.7976931348623157e+308")]
#[case::word_for_a_double(&Typed::Double, json!("x"), "! For input string: \"x\"")]
fn a_terms_source_reads_values_of_its_field(
    #[case] typed: &Typed,
    #[case] value: Value,
    #[case] expected: &str,
) {
    assert_eq!(
        after(&json!({"terms": {"field": "f"}}), typed, &value),
        expected
    );
}

#[rstest]
#[case::histogram(json!({"histogram": {"field": "f", "interval": 1}}), json!("1.5"), "1.5")]
#[case::no_format(json!({"date_histogram": {"field": "f", "fixed_interval": "1d"}}), json!("86400000"), "86400000")]
#[case::date_without_a_format(
    json!({"date_histogram": {"field": "f", "fixed_interval": "1d"}}), json!("2024-01-01"), "! For input string: \"2024-01-01\"")]
fn a_histogram_reads_numbers(#[case] source: Value, #[case] value: Value, #[case] expected: &str) {
    assert_eq!(after(&source, &Typed::Unmapped, &value), expected);
}

/// Recorded on OpenSearch 3.10.1. The tile 3/2/3 has the number below; a number stands for itself.
#[rstest]
#[case::tile(json!("3/2/3"), "864691129528877059")]
#[case::number(json!(5), "5")]
#[case::text(json!("x"), "! Invalid geotile_grid hash string of x. Must be three integers in a form \"zoom/x/y\".")]
fn a_map_reads_tiles(#[case] value: Value, #[case] expected: &str) {
    let source = json!({"geotile_grid": {"field": "f"}});
    assert_eq!(after(&source, &Typed::Unmapped, &value), expected);
}

#[rstest]
#[case::text(json!("02.01.1970"), "82800000")]
#[case::math(json!("01.01.1970||+1d"), "82800000")]
#[case::number(json!(1), "! failed to parse date field [1] with format [dd.MM.yyyy]: [failed to parse date field [1] with format [dd.MM.yyyy]]")]
#[case::now(json!("now/d"), "! could not read the current timestamp")]
#[case::empty(json!(""), "! cannot parse empty date")]
fn a_format_reads_dates(
    #[values(Typed::Unmapped, Typed::Date("dd.MM.yyyy".to_owned()))] typed: Typed,
    #[case] value: Value,
    #[case] expected: &str,
) {
    let days = json!({"field": "f", "calendar_interval": "day", "format": "dd.MM.yyyy", "time_zone": "+01:00"});
    assert_eq!(
        after(&json!({ "date_histogram": days }), &typed, &value),
        expected
    );
}

/// The format of a field in another language has its name before it, which the source does not give.
#[rstest]
fn the_format_is_that_of_the_field() {
    let days = json!({"field": "f", "calendar_interval": "day", "format": "dd MMM yyyy"});
    let typed = Typed::Date("{de}dd MMM yyyy".to_owned());
    let read = after(
        &json!({ "date_histogram": days }),
        &typed,
        &json!("01 Mai 1970"),
    );
    assert_eq!(read, "10368000000");
}
