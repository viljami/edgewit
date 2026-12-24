//! The parameters of fields of ranges (ADR 0224); those of the other types are in `mapping/tests.rs`.

use rstest::rstest;
use serde_json::{Value, json};

use crate::mapping::{MappingUpdate, Mappings};

fn mapped(field: &Value) -> Result<Value, String> {
    let mappings = Mappings::parse(&json!({"properties": {"r": field}}));
    let mappings = mappings.map_err(|refused| refused.reason)?;
    Ok(mappings.render()["properties"]["r"].clone())
}

#[rstest]
#[case::integers(json!({"type": "integer_range", "coerce": false}))]
#[case::longs(json!({"type": "long_range"}))]
#[case::floats(json!({"type": "float_range"}))]
#[case::doubles(json!({"type": "double_range"}))]
#[case::dates(json!({"type": "date_range", "format": "MMMM yyyy", "locale": "fi"}))]
#[case::addresses(json!({"type": "ip_range", "doc_values": false}))]
fn ranges_are_shown_as_given(#[case] field: Value) {
    assert_eq!(mapped(&field), Ok(field));
}

#[test]
fn a_locale_on_ranges_of_numbers_is_forgotten() {
    let shown = mapped(&json!({"type": "long_range", "locale": "fi"}));
    assert_eq!(shown, Ok(json!({"type": "long_range"})));
}

#[rstest]
#[case::format_of_numbers(json!({"type": "long_range", "format": "yyyy"}), "field [r] of type [range] should not define a dateTimeFormatter unless it is a DATE type")]
#[case::bad_format(json!({"type": "date_range", "format": "bb"}), "Invalid format: [bb]: Unknown pattern letter: b")]
#[case::length(json!({"type": "ip_range", "ignore_above": 3}), "unknown parameter [ignore_above] on mapper [r] of type [ip_range]")]
fn other_parameters_are_refused(#[case] field: Value, #[case] why: &str) {
    assert_eq!(mapped(&field), Err(why.to_owned()));
}

#[rstest]
#[case::same("long_range", "long_range", None)]
#[case::other_numbers(
    "integer_range",
    "long_range",
    Some("mapper [r] cannot be changed from type [integer_range] to [long_range]")
)]
#[case::dates(
    "date_range",
    "date",
    Some("mapper [r] cannot be changed from type [date_range] to [date]")
)]
fn a_range_keeps_its_type(#[case] from: &str, #[case] to: &str, #[case] expected: Option<&str>) {
    let mut mappings = Mappings::parse(&json!({"properties": {"r": {"type": from}}})).unwrap();
    let update = MappingUpdate::parse(&json!({"properties": {"r": {"type": to}}})).unwrap();
    let refused = mappings.merge(&update).err().map(|error| error.reason);
    assert_eq!(refused.as_deref(), expected);
}

#[test]
fn a_range_of_dates_keeps_its_format() {
    let update = |field: Value| MappingUpdate::parse(&json!({"properties": {"r": field}})).unwrap();
    let dates = json!({"properties": {"r": {"type": "date_range"}}});
    let mut mappings = Mappings::parse(&dates).unwrap();
    let refused = mappings
        .merge(&update(json!({"type": "date_range", "format": "yyyy"})))
        .unwrap_err();
    assert_eq!(
        refused.reason,
        "Mapper for [r] conflicts with existing mapper:\n\tCannot update parameter [format] from \
         [strict_date_optional_time||epoch_millis] to [yyyy]"
    );
}
