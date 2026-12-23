use rstest::rstest;
use serde_json::json;

use super::*;
use crate::{error::ErrorKind, json_tree};

fn parsed(sort: &str) -> Result<Vec<SortSpec>, IndexError> {
    let node = json_tree::parse(&format!(r#"{{"sort": {sort}}}"#)).unwrap();
    parse(&node.fields().unwrap()[0])
}

#[rstest]
#[case::a_name(r#""k""#, vec![SortSpec::new("k", false)])]
#[case::best_score_first(r#""_score""#, vec![SortSpec::new("_score", true)])]
#[case::a_number("3", vec![SortSpec::new("3", false)])]
#[case::names_and_objects(
    r#"["k", {"at": "DESC"}, {"_score": {}}]"#,
    vec![
        SortSpec::new("k", false),
        SortSpec::new("at", true),
        SortSpec::new("_score", true)
    ]
)]
#[case::several_fields_in_one_object(
    r#"{"n": "asc", "i": {"order": "desc"}}"#,
    vec![SortSpec::new("n", false), SortSpec::new("i", true)]
)]
#[case::nothing("{}", vec![])]
fn entries_are_names_and_objects(#[case] sort: &str, #[case] expected: Vec<SortSpec>) {
    assert_eq!(parsed(sort).unwrap(), expected);
}

#[test]
fn an_entry_takes_every_parameter() {
    let specs = parsed(
        r#"{"n": {"order": "desc", "mode": "AVG", "missing": 3, "unmapped_type": "long", "numeric_type": "Double"}}"#,
    )
    .unwrap();
    assert_eq!(
        specs,
        [SortSpec {
            field: "n".to_owned(),
            descending: true,
            missing: Missing::As(json!(3)),
            mode: Some(SortMode::Avg),
            unmapped_type: Some("long".to_owned()),
            numeric_type: Some(NumericType::Double),
        }]
    );
}

#[rstest]
#[case::first(r#""_first""#, Missing::First)]
#[case::last(r#""_last""#, Missing::Last)]
#[case::null("null", Missing::Last)]
#[case::other_text(r#""_LAST""#, Missing::As(json!("_LAST")))]
#[case::boolean("true", Missing::As(json!(true)))]
fn missing_is_a_place_or_a_value(#[case] missing: &str, #[case] expected: Missing) {
    let specs = parsed(&format!(r#"{{"n": {{"missing": {missing}}}}}"#)).unwrap();
    assert_eq!(specs[0].missing, expected);
}

#[rstest]
#[case::min("min", SortMode::Min)]
#[case::max("max", SortMode::Max)]
#[case::sum("sum", SortMode::Sum)]
#[case::median("median", SortMode::Median)]
fn modes(#[case] name: &str, #[case] expected: SortMode) {
    let specs = parsed(&format!(r#"{{"n": {{"mode": "{name}"}}}}"#)).unwrap();
    assert_eq!(specs[0].mode, Some(expected));
}

#[rstest]
#[case::long("long", NumericType::Long)]
#[case::date("date", NumericType::Date)]
#[case::date_nanos("date_nanos", NumericType::DateNanos)]
fn numeric_types(#[case] name: &str, #[case] expected: NumericType) {
    let specs = parsed(&format!(r#"{{"n": {{"numeric_type": "{name}"}}}}"#)).unwrap();
    assert_eq!(specs[0].numeric_type, Some(expected));
}

#[rstest]
#[case::unknown(
    r#"{"n": {"ordr": "asc"}}"#,
    "[1:17] [field_sort] unknown field [ordr] did you mean [order]?"
)]
#[case::unknown_of_the_score(
    r#"{"_score": {"mode": "min"}}"#,
    "[1:22] [_score] unknown field [mode]"
)]
#[case::wrong_type(
    r#"{"n": {"mode": 3}}"#,
    "[1:25] [field_sort] mode doesn't support values of type: VALUE_NUMBER"
)]
#[case::missing_list(
    r#"{"n": {"missing": []}}"#,
    "[1:28] [field_sort] missing doesn't support values of type: START_ARRAY"
)]
#[case::bad_mode(
    r#"{"n": {"mode": "x"}}"#,
    "[1:25] [field_sort] failed to parse field [mode]"
)]
#[case::bad_order(
    r#"{"n": {"order": "up"}}"#,
    "[1:26] [field_sort] failed to parse field [order]"
)]
#[case::bad_numeric_type(
    r#"{"n": {"numeric_type": "x"}}"#,
    "[1:33] [field_sort] failed to parse field [numeric_type]"
)]
#[case::null(
    r#"{"n": null}"#,
    "[1:20] [field_sort] Expected START_OBJECT but was: END_OBJECT"
)]
#[case::null_before_another(
    r#"{"n": null, "i": "asc"}"#,
    "[1:22] [field_sort] Expected START_OBJECT but was: FIELD_NAME"
)]
#[case::list(
    r#"{"n": [1]}"#,
    "[1:17] [field_sort] Expected START_OBJECT but was: VALUE_NUMBER"
)]
#[case::empty_list(
    r#"{"n": []}"#,
    "[1:17] [field_sort] Expected START_OBJECT but was: END_ARRAY"
)]
fn a_malformed_entry_is_refused(#[case] sort: &str, #[case] reason: &str) {
    let err = parsed(sort).unwrap_err();
    assert_eq!(
        (err.kind, err.reason.as_str()),
        (ErrorKind::XContentParseException, reason)
    );
}

#[rstest]
#[case::item(
    "[3]",
    "malformed sort format, within the sort array, an object, or an actual string are allowed"
)]
#[case::order(
    r#"{"n": "up"}"#,
    "No enum constant org.opensearch.search.sort.SortOrder.UP"
)]
#[case::nested(
    r#"{"n": {"nested": {"path": "o"}}}"#,
    "[nested] in [sort] is not supported by Edgewit yet"
)]
#[case::nested_path(
    r#"{"n": {"nested_path": "o"}}"#,
    "[nested_path] in [sort] is not supported by Edgewit yet"
)]
#[case::geo_distance(
    r#"{"_geo_distance": {"g": "1,2"}}"#,
    "[_geo_distance] in [sort] is not supported by Edgewit yet"
)]
#[case::script(
    r#"{"_script": {}}"#,
    "[_script] in [sort] is not supported by Edgewit yet"
)]
fn what_cannot_be_sorted_by_is_refused(#[case] sort: &str, #[case] reason: &str) {
    let err = parsed(sort).unwrap_err();
    assert_eq!(
        (err.kind, err.reason.as_str()),
        (ErrorKind::IllegalArgumentException, reason)
    );
}

#[test]
fn null_is_no_sort() {
    let err = parsed("null").unwrap_err();
    assert_eq!(err.reason, "Unknown key for a VALUE_NULL in [sort].");
}
