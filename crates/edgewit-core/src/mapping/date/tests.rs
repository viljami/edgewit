//! The `locale` of dates, as OpenSearch 3.10.1 takes, shows and keeps it.

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    error::ErrorKind,
    fields,
    mapping::{MappingUpdate, Mappings},
};

fn mapped(field: &Value) -> Mappings {
    Mappings::parse(&json!({"properties": {"d": field}})).unwrap()
}

#[rstest]
#[case::alone(json!({"type": "date", "locale": "fr-ca"}), json!({"type": "date", "locale": "fr_CA"}), "{fr_CA}strict_date_optional_time||epoch_millis")]
#[case::with_a_format(json!({"type": "date", "format": "d MMM", "locale": "fr"}), json!({"type": "date", "format": "d MMM", "locale": "fr"}), "{fr}d MMM")]
#[case::nanos(json!({"type": "date_nanos", "locale": "fr"}), json!({"type": "date_nanos", "locale": "fr"}), "{fr}strict_date_optional_time||epoch_millis")]
#[case::root(json!({"type": "date", "locale": "ROOT"}), json!({"type": "date"}), "strict_date_optional_time||epoch_millis")]
fn a_locale_is_shown_and_goes_with_the_format(
    #[case] field: Value,
    #[case] shown: Value,
    #[case] format: &str,
) {
    let mappings = mapped(&field);
    assert_eq!(mappings.render()["properties"]["d"], shown);
    assert_eq!(
        fields::date_format(fields::lookup(&mappings, "d").unwrap()),
        format
    );
    assert_eq!(mapped(&shown), mappings);
}

#[rstest]
#[case::unknown(json!({"type": "date", "locale": "zz"}), "Unknown language: zz")]
#[case::number(json!({"type": "date", "locale": 5}), "Ill-formed language: 5 [at index 0]")]
#[case::null(json!({"type": "date", "locale": null}), "[locale] on mapper [d] of type [date] must not have a [null] value")]
#[case::other_type(json!({"type": "long", "locale": "fr"}), "unknown parameter [locale] on mapper [d] of type [long]")]
fn locales_that_are_refused(#[case] field: Value, #[case] reason: &str) {
    let refused = Mappings::parse(&json!({"properties": {"d": field}})).unwrap_err();
    assert!(refused.reason.ends_with(reason), "{}", refused.reason);
}

#[rstest]
#[case::same(json!({"locale": "FR"}), None)]
#[case::other(json!({"locale": "de"}), Some("\n\tCannot update parameter [locale] from [fr] to [de]"))]
#[case::left_out(json!({}), Some("\n\tCannot update parameter [locale] from [fr] to []"))]
#[case::format(json!({"locale": "fr", "format": "yyyy"}), Some("\n\tCannot update parameter [format] from [strict_date_optional_time||epoch_millis] to [yyyy]"))]
#[case::both(json!({"format": "yyyy"}), Some("\n\tCannot update parameter [format] from [strict_date_optional_time||epoch_millis] to [yyyy]\n\tCannot update parameter [locale] from [fr] to []"))]
fn a_locale_stays(#[case] params: Value, #[case] conflict: Option<&str>) {
    let mut mappings = mapped(&json!({"type": "date", "locale": "fr"}));
    let mut field = params;
    field["type"] = json!("date");
    let update = MappingUpdate::parse(&json!({"properties": {"d": field}})).unwrap();
    let merged = mappings.merge(&update).map_err(|error| {
        assert_eq!(error.kind, ErrorKind::IllegalArgumentException);
        error.reason
    });
    let expected =
        conflict.map(|why| format!("Mapper for [d] conflicts with existing mapper:{why}"));
    assert_eq!(merged.err(), expected);
}
