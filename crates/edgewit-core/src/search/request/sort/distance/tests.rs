use rstest::rstest;

use super::*;
use crate::{error::ErrorKind, json_tree};

fn parsed(body: &str) -> Result<SortSpec, IndexError> {
    let node = json_tree::parse(&format!(r#"{{"_geo_distance": {body}}}"#)).unwrap();
    parse(&node.fields().unwrap()[0])
}

fn from(body: &str) -> Vec<(f64, f64)> {
    let away = parsed(body).unwrap().away.unwrap();
    away.from.iter().map(|at| (at.lat, at.lon)).collect()
}

#[rstest]
#[case::object(r#"{"g": {"lat": 1, "lon": 2}}"#, &[(1.0, 2.0)])]
#[case::text(r#"{"g": "1,2"}"#, &[(1.0, 2.0)])]
#[case::numbers(r#"{"g": [2, 1]}"#, &[(1.0, 2.0)])]
#[case::many_numbers(r#"{"g": [2, 1, 4, 3]}"#, &[(1.0, 2.0), (3.0, 4.0)])]
#[case::pairs(r#"{"g": [[2, 1], [4, 3]]}"#, &[(1.0, 2.0), (3.0, 4.0)])]
#[case::mixed(r#"{"g": ["1,2", {"lat": 3, "lon": 4}, 6, 5]}"#, &[(1.0, 2.0), (3.0, 4.0), (5.0, 6.0)])]
fn places_to_measure_from(#[case] body: &str, #[case] expected: &[(f64, f64)]) {
    assert_eq!(from(body), expected);
}

#[test]
fn an_entry_takes_every_parameter() {
    let spec = parsed(
        r#"{"unit": "km", "g": "1,2", "order": "desc", "mode": "avg", "distance_type": "PLANE",
            "validation_method": "coerce", "ignore_unmapped": "true", "nested": null}"#,
    )
    .unwrap();
    let expected = SortSpec {
        mode: Some(SortMode::Avg),
        away: Some(Away {
            from: vec![Point { lat: 1.0, lon: 2.0 }],
            is_plane: true,
            unit: 1000.0,
            validation: Validation::Coerce,
            ignore_unmapped: true,
        }),
        ..SortSpec::new("g", true)
    };
    assert_eq!(spec, expected);
}

#[test]
fn what_an_entry_leaves_out() {
    let spec = parsed(r#"{"g": "1,2"}"#).unwrap();
    let away = Away {
        from: vec![Point { lat: 1.0, lon: 2.0 }],
        is_plane: false,
        unit: 1.0,
        validation: Validation::Strict,
        ignore_unmapped: false,
    };
    assert_eq!(spec.away, Some(away));
    assert_eq!((spec.descending, spec.mode), (false, None));
}

#[rstest]
#[case::set(
    r#"{"g": "1,2", "distance_type": "plane", "ignore_unmapped": true}"#,
    true
)]
#[case::by_default(
    r#"{"g": "1,2", "distance_type": "arc", "ignore_unmapped": false}"#,
    false
)]
fn parameters_are_read(#[case] body: &str, #[case] is_set: bool) {
    let away = parsed(body).unwrap().away.unwrap();
    assert_eq!((away.is_plane, away.ignore_unmapped), (is_set, is_set));
}

#[test]
fn a_validation_method_is_read() {
    let body = r#"{"g": "1,2", "validation_method": "ignore_malformed"}"#;
    let away = parsed(body).unwrap().away.unwrap();
    assert_eq!(away.validation, Validation::IgnoreMalformed);
}

#[rstest]
#[case::no_point(
    r#"{"order": "asc"}"#,
    "Geo distance sorting needs at least one point."
)]
#[case::empty(r#"{"g": []}"#, "Geo distance sorting needs at least one point.")]
#[case::sum(
    r#"{"g": "1,2", "mode": "sum"}"#,
    "sort_mode [sum] isn't supported for sorting by geo distance"
)]
#[case::unit(r#"{"g": "1,2", "unit": "x"}"#, "No distance unit match [x]")]
#[case::distance_type(r#"{"g": "1,2", "distance_type": "x"}"#, "No geo distance for [x]")]
#[case::validation(
    r#"{"g": "1,2", "validation_method": "x"}"#,
    "operator needs to be either [COERCE, IGNORE_MALFORMED, STRICT], but not [x]"
)]
#[case::unmapped(
    r#"{"g": "1,2", "ignore_unmapped": 1}"#,
    "Failed to parse value [1] as only [true] or [false] are allowed."
)]
#[case::both_ways(
    r#"{"g": "1,2", "nested_path": "o", "nested": {"path": "o"}}"#,
    "Setting both nested_path/nested_filter and nested not allowed"
)]
#[case::an_empty_filter(
    r#"{"g": "1,2", "nested_filter": {}}"#,
    "query malformed, empty clause found at [1:50]"
)]
fn a_wrong_value_is_refused(#[case] body: &str, #[case] reason: &str) {
    let err = parsed(body).unwrap_err();
    assert_eq!(
        (err.kind, err.reason.as_str()),
        (ErrorKind::IllegalArgumentException, reason)
    );
}

#[rstest]
#[case::another_field(
    r#"{"g": "1,2", "h": "3,4"}"#,
    "Trying to reset fieldName to [h], already set to [g]."
)]
#[case::another_object(
    r#"{"g": "1,2", "h": {"lat": 1, "lon": 2}}"#,
    "Trying to reset fieldName to [h], already set to [g]."
)]
#[case::a_number(r#"{"g": 1}"#, "[_geo_distance] does not support [g]")]
fn a_second_field_is_refused(#[case] body: &str, #[case] reason: &str) {
    let err = parsed(body).unwrap_err();
    assert_eq!(
        (err.kind, err.reason.as_str()),
        (ErrorKind::ParsingException, reason)
    );
}

#[rstest]
#[case::half_a_pair(
    r#"{"g": [1]}"#,
    "geo point parsing: expected second number but got [END_ARRAY] instead"
)]
#[case::a_text_for_lat(
    r#"{"g": [1, "2"]}"#,
    "geo point parsing: expected second number but got [VALUE_STRING] instead"
)]
#[case::one_dimension(
    r#"{"g": [[1]]}"#,
    "[geo_point] field type should have at least two dimensions"
)]
#[case::height(
    r#"{"g": [[1, 2, 3]]}"#,
    "Exception parsing coordinates: found Z value [3.0] but [ignore_z_value] parameter is [false]"
)]
#[case::text(r#"{"g": "1,x"}"#, "longitude must be a number")]
fn a_point_it_cannot_read_is_refused(#[case] body: &str, #[case] reason: &str) {
    let err = parsed(body).unwrap_err();
    assert_eq!(
        (err.kind, err.reason.as_str()),
        (ErrorKind::ParseException, reason)
    );
}

#[rstest]
#[case::new(r#"{"g": "1,2", "nested": {"path": "o"}}"#, Some("o"))]
#[case::old(r#"{"g": "1,2", "nested_path": "o"}"#, Some("o"))]
#[case::a_number(r#"{"g": "1,2", "nested_path": 7}"#, Some("7"))]
#[case::nothing(r#"{"g": "1,2", "nested_path": null}"#, None)]
fn the_objects_whose_places_count(#[case] body: &str, #[case] path: Option<&str>) {
    let among = parsed(body).unwrap().among;
    let expected = path.map(|path| crate::search::request::Among {
        path: Some(path.to_owned()),
        ..Default::default()
    });
    assert_eq!(among, expected);
}
