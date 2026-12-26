use rstest::rstest;
use serde_json::{Value, json};

use super::{FieldSpec, render};
use crate::mapping::Mappings;

fn mappings() -> Mappings {
    Mappings::parse(&json!({"properties": {
        "@timestamp": {"type": "date"},
        "level": {"type": "keyword"},
        "ratio": {"type": "float"},
        "half": {"type": "half_float"},
        "tenths": {"type": "scaled_float", "scaling_factor": 10},
        "message": {"type": "text", "fields": {"raw": {"type": "keyword"}}},
    }}))
    .unwrap()
}

fn spec(field: &str, format: Option<&str>) -> FieldSpec {
    FieldSpec {
        field: field.to_owned(),
        format: format.map(str::to_owned),
    }
}

const SOURCE: &str = r#"{"@timestamp":1700000000123,"level":["warn","error","warn"],"ratio":1.1,"message":"disk full"}"#;

#[test]
fn fields_show_source_values_as_mapped() {
    let shown = render(
        (&mappings(), ""),
        ("1", SOURCE),
        &[
            spec("@timestamp", Some("strict_date_optional_time_nanos")),
            spec("message*", None),
            spec("ratio", None),
        ],
        &[],
    )
    .unwrap();
    assert_eq!(
        Value::Object(shown),
        json!({
            "@timestamp": ["2023-11-14T22:13:20.123Z"],
            "message": ["disk full"],
            "message.raw": ["disk full"],
            "ratio": [1.1],
        })
    );
}

#[test]
fn docvalue_fields_sort_and_dedup_keywords() {
    let shown = render(
        (&mappings(), ""),
        ("1", SOURCE),
        &[],
        &[spec("level", None), spec("@timestamp", None)],
    )
    .unwrap();
    assert_eq!(shown["level"], json!(["error", "warn"]));
    assert_eq!(shown["@timestamp"], json!(["2023-11-14T22:13:20.123Z"]));
}

#[test]
fn docvalue_fields_refuse_text() {
    let err = render(
        (&mappings(), ""),
        ("1", SOURCE),
        &[],
        &[spec("message", None)],
    )
    .unwrap_err();
    assert!(
        err.reason.contains("Text fields are not optimised"),
        "{}",
        err.reason
    );
}

#[test]
fn unmapped_or_missing_fields_are_left_out() {
    let shown = render(
        (&mappings(), ""),
        ("1", r#"{"level":"info"}"#),
        &[spec("nope", None), spec("ratio", None)],
        &[],
    )
    .unwrap();
    assert!(shown.is_empty());
}

/// `fields` leaves out a field that skipped any of its values; its doc values have the others.
#[test]
fn a_field_that_skipped_a_value_is_left_out() {
    let mut mappings = mappings();
    mappings.skips.malformed = true;
    let source = r#"{"ratio":[1.5,"x"],"level":"warn"}"#;
    let show = |requested: &[FieldSpec], docvalue: &[FieldSpec]| {
        Value::Object(render((&mappings, ""), ("1", source), requested, docvalue).unwrap())
    };

    assert_eq!(show(&[spec("*", None)], &[]), json!({"level": ["warn"]}));
    assert_eq!(show(&[], &[spec("ratio", None)]), json!({"ratio": [1.5]}));
    assert_eq!(
        show(&[spec("level", None)], &[spec("ratio", None)]),
        json!({"level": ["warn"], "ratio": [1.5]})
    );
}

/// `fields` shows the digits as they were written, doc values the number that is kept.
#[test]
fn decimals_show_in_two_ways() {
    let source = r#"{"half": 79.99, "tenths": 0.31}"#;
    let specs = [spec("half", None), spec("tenths", None)];

    let fields = render((&mappings(), ""), ("1", source), &specs, &[]).unwrap();
    let docvalues = render((&mappings(), ""), ("1", source), &[], &specs).unwrap();

    assert_eq!(
        Value::Object(fields),
        json!({"half": [79.99], "tenths": [0.3]})
    );
    assert_eq!(
        Value::Object(docvalues),
        json!({"half": [80.0], "tenths": [0.300_000_000_000_000_04]})
    );
}

#[test]
fn dates_show_in_the_locale_of_their_field() {
    let mappings = Mappings::parse(&json!({"properties": {
        "d": {"type": "date", "format": "d MMMM yyyy", "locale": "fr"},
        "n": {"type": "date_nanos", "locale": "de"},
    }}))
    .unwrap();
    let specs = [spec("d", None), spec("n", Some("EEEE d MMMM"))];
    let source = r#"{"d": "15 août 2024", "n": "2024-03-02"}"#;
    let shown = render((&mappings, ""), ("1", source), &specs, &[]).unwrap();
    assert_eq!(
        Value::Object(shown),
        json!({"d": ["15 août 2024"], "n": ["Samstag 2 März"]})
    );
    let shown = render(
        (&mappings, ""),
        ("1", source),
        &[spec("d", Some("MMM"))],
        &[],
    )
    .unwrap();
    assert_eq!(shown["d"], json!(["août"]));
}

/// Numbers of each type, a word count, and an alias.
fn numbers() -> Mappings {
    Mappings::parse(&json!({"properties": {
        "l": {"type": "long"},
        "h": {"type": "half_float"},
        "f": {"type": "float"},
        "s": {"type": "scaled_float", "scaling_factor": 100},
        "words": {"type": "token_count", "analyzer": "standard"},
        "other": {"type": "alias", "path": "f"},
        "k": {"type": "keyword"},
        "at": {"type": "date"},
        "ages": {"type": "integer_range"},
        "u": {"type": "unsigned_long"},
        "place": {"type": "geo_point"},
        "bytes": {"type": "binary", "doc_values": true},
        "clicks": {"type": "rank_feature"},
    }}))
    .unwrap()
}

#[rstest]
#[case::long("l", "0", json!(["9007199254740993"]))]
#[case::long_in_percent("l", "0%", json!(["900719925474099300%"]))]
#[case::half_float("h", "", json!([".0999755859375"]))]
#[case::float("f", "", json!([".10000000149011612"]))]
#[case::scaled_float("s", "0.000", json!(["12.340"]))]
#[case::words("words", "0.0", json!(["3.0"]))]
#[case::alias("other", "0.0", json!(["0.1"]))]
#[case::date("at", "yyyy", json!(["2024"]))]
#[case::unsigned_long("u", "0.0", json!([18_446_744_073_709_551_615_u64]))]
#[case::binary("bytes", "0.0", json!(["AQID"]))]
fn doc_values_show_in_a_format(#[case] field: &str, #[case] format: &str, #[case] shown: Value) {
    let source = r#"{"l": 9007199254740993, "h": 0.1, "f": 0.1, "s": 12.344, "words": "a b c", "at": "2024-01-02",
        "u": 18446744073709551615, "bytes": "AQID"}"#;
    let specs = [spec(field, Some(format))];

    let found = render((&numbers(), ""), ("1", source), &[], &specs).unwrap();

    assert_eq!(found[field], shown);
}

#[rstest]
#[case::keyword(
    true,
    "k",
    "0",
    "Field [k] of type [keyword] does not support custom formats"
)]
#[case::pattern(true, "l", "0.0.0", "Multiple decimal separators in pattern \"0.0.0\"")]
#[case::date(true, "at", "foo", "Invalid format: [foo]: Unknown pattern letter: f")]
#[case::doc_count(
    true,
    "_doc_count",
    "0",
    "Field [_doc_count] of type [_doc_count] does not support custom formats"
)]
#[case::place(false, "place", "foo", "Unrecognized geometry format [foo].")]
#[case::place_of_doc_values(
    true,
    "place",
    "foo",
    "Field [place] of type [geo_point] does not support custom formats"
)]
#[case::number_of_fields(false, "l", "0", "Field [l] of type [long] doesn't support formats.")]
#[case::date_of_fields(false, "at", "", "No date pattern provided")]
#[case::range(
    false,
    "ages",
    "0",
    "Field [ages] of type [integer_range] doesn't support formats."
)]
fn formats_that_a_field_does_not_take(
    #[case] docvalues: bool,
    #[case] field: &str,
    #[case] format: &str,
    #[case] reason: &str,
) {
    let specs = [spec(field, Some(format))];
    let (fields, docvalue_fields): (&[_], &[_]) = if docvalues {
        (&[], &specs)
    } else {
        (&specs, &[])
    };
    let refused = render((&numbers(), ""), ("1", "{}"), fields, docvalue_fields).unwrap_err();
    assert_eq!(refused.reason, reason);
}

#[test]
fn the_document_count_has_no_doc_values() {
    let specs = [spec("_doc_count", None)];
    let refused = render((&numbers(), ""), ("1", "{}"), &[], &specs).unwrap_err();
    assert_eq!(
        refused.reason,
        "Fielddata is not supported on field [_doc_count] of type [_doc_count]"
    );
}

/// `docvalue_fields` shows a field for each time that it is named, `fields` as the last one says.
#[test]
fn a_field_named_twice() {
    let specs = [spec("at", Some("yyyy")), spec("a*", Some("MM"))];
    let mut mappings = numbers();
    mappings.properties.remove("ages");
    let source = r#"{"at": "2024-01-02"}"#;

    let docvalues = render((&mappings, ""), ("1", source), &[], &specs).unwrap();
    let fields = render((&mappings, ""), ("1", source), &specs, &[]).unwrap();

    assert_eq!(docvalues["at"], json!(["2024", "01"]));
    assert_eq!(fields["at"], json!(["01"]));
}

#[rstest]
#[case::words("words", Some("0.0"), json!(["3.0"]))]
#[case::words_as_number("words", None, json!([3]))]
#[case::text("place", Some("wkt"), json!(["POINT (2.0 1.0)"]))]
#[case::geo_json("place", Some("geojson"), json!([{"type": "Point", "coordinates": [2.0, 1.0]}]))]
#[case::float("f", None, json!([0.1]))]
fn fields_show_in_a_format(
    #[case] field: &str,
    #[case] format: Option<&str>,
    #[case] shown: Value,
) {
    let source = r#"{"words": "a b c", "place": "1,2", "f": 0.1}"#;
    let found = render((&numbers(), ""), ("1", source), &[spec(field, format)], &[]).unwrap();
    assert_eq!(found[field], shown);
}

/// Without a format, a `float` shows the double that it stands for.
#[test]
fn a_float_among_doc_values() {
    let specs = [spec("f", None)];
    let found = render((&numbers(), ""), ("1", r#"{"f": 0.1}"#), &[], &specs).unwrap();
    assert_eq!(found["f"], json!([0.100_000_001_490_116_12]));
}
