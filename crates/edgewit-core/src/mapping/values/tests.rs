use rstest::rstest;
use serde_json::{Value, json};

use super::{null_value, uncoerced};
use crate::{
    fields::{self, Indexed},
    mapping::{FieldType, Mappings},
};

fn named(kind: &str) -> FieldType {
    FieldType::named(kind).unwrap()
}

#[rstest]
#[case::sign("long", json!("+7"), json!(7))]
#[case::least("long", json!(i64::MIN), json!(i64::MIN))]
#[case::exponent("short", json!("3e4"), json!(30000))]
#[case::greatest("unsigned_long", json!(u64::MAX), json!(u64::MAX))]
#[case::single("float", json!("0.12345678901234567"), json!(0.123_456_79))]
#[case::double("double", json!("0.12345678901234567"), json!(0.123_456_789_012_345_67))]
#[case::half("half_float", json!(65519), json!(65519.0))]
fn numbers_are_shown_as_java_reads_them(
    #[case] kind: &str,
    #[case] given: Value,
    #[case] shown: Value,
) {
    assert_eq!(null_value(&named(kind), &given), Ok(Some(shown)));
}

#[rstest]
#[case::long(
    "long",
    "9223372036854775808",
    "Value [9223372036854775808] is out of range for a long"
)]
#[case::huge("long", "1e60", "Value [1e60] is out of range for a long")]
#[case::short("short", "-32769", "Value [-32769] is out of range for a short")]
#[case::byte("byte", "128", "Value [128] is out of range for a byte")]
#[case::infinite(
    "float",
    "1e39",
    "[float] supports only finite values, but got [Infinity]"
)]
#[case::half(
    "half_float",
    "65520",
    "[half_float] supports only finite values, but got [65520.0]"
)]
fn numbers_out_of_range(#[case] kind: &str, #[case] given: &str, #[case] reason: &str) {
    let error = null_value(&named(kind), &given.into()).unwrap_err();
    assert_eq!(error.reason, reason);
}

#[rstest]
#[case::text("byte", json!("1"), Some("Integer value passed as String"))]
#[case::fraction("integer", json!(1.5), Some("1.5 cannot be converted to Integer without data loss"))]
#[case::unsigned("unsigned_long", json!(1.5), Some("1.5 cannot be converted to BigInteger without data loss"))]
#[case::whole("integer", json!(2.0), None)]
#[case::double("double", json!(1.5), None)]
#[case::double_text("scaled_float", json!("1.5"), Some("Double value passed as String"))]
#[case::float_text("half_float", json!("1.5"), Some("Float value passed as String"))]
#[case::flag("long", json!(true), None)]
fn what_a_field_that_does_not_coerce_refuses(
    #[case] kind: &str,
    #[case] value: Value,
    #[case] why: Option<&str>,
) {
    assert_eq!(uncoerced(&named(kind), &value).as_deref(), why);
}

/// `fields` shows a `null_value`, but for these two types, as OpenSearch reads them.
#[test]
fn what_the_fields_of_a_search_show() {
    let mappings = Mappings::parse(&json!({"properties": {
        "l": {"type": "long", "null_value": 7, "copy_to": "copy"},
        "s": {"type": "scaled_float", "scaling_factor": 10, "null_value": 1.5},
        "g": {"type": "geo_point", "null_value": "1,2"},
        "copy": {"type": "long"},
    }}))
    .unwrap();
    let names = |values: Vec<(String, Indexed)>| -> Vec<String> {
        values.into_iter().map(|(path, _)| path).collect()
    };
    let source = r#"{"l": [null, 1], "s": null, "g": null}"#;

    let shown = names(fields::of_source(&mappings, source));
    let indexed = names(fields::extract(&mappings, "1", source));

    assert_eq!(shown, ["l", "l"]);
    assert_eq!(indexed, ["copy", "g", "l", "l", "s"]);
}

#[test]
fn what_an_index_skips_is_named() {
    let mappings = Mappings::parse(&json!({"properties": {
        "l": {"type": "long", "coerce": false, "ignore_malformed": true},
        "s": {"type": "scaled_float", "scaling_factor": 10, "coerce": false, "ignore_malformed": true},
    }}))
    .unwrap();
    let source = r#"{"l": ["1", 2], "s": ["1", 2]}"#;

    assert_eq!(fields::ignored(&mappings, source), ["l"]);
    assert_eq!(
        fields::extract(&mappings, "1", source),
        [
            ("l".to_owned(), Indexed::Long(2)),
            ("s".to_owned(), Indexed::Double(2.0)),
        ]
    );
}
